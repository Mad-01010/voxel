//! The world, as game code sees it: blocks by world position, edits, and questions about
//! what's where. Behind it, and never seen by game code, sit the chunks: storage
//! ([`store`]), generation, lighting and meshing on worker threads, and streaming
//! chunks in and out around a focus point. Game code calls [`World::update`] once a frame
//! and otherwise only uses the methods below.
//!
//! Positions are world block positions, `[x, y, z]`, with y from 0 (TFC's y -64, the
//! bottom of the world) to 383. Chunks never appear in this interface.

pub mod cache;
pub mod calendar;
pub mod chunk;
pub mod climate;
pub mod daylight;
pub mod flow;
pub mod generation;
pub mod light;
pub mod light_scheduler;
pub mod raycast;
pub mod residency;
pub mod save;
pub mod snapshot;
pub mod store;
pub mod terrain;
pub mod visibility;
pub mod weathering;

use crate::{meshing::mesher, world::snapshot::ShapeQuad};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use worldgen::{
    direction::Direction,
    fill::{ChunkGenerator, MIN_Y},
    fluid::Fluid,
    rng::Rng,
    surface::ColumnClimate,
    trees::forest::ForestType,
};

use crate::{
    blocks::BlockId,
    blocks::liquid::{FULL, Liquid, LiquidState},
    meshing::mesher::WATER_SURFACE,
    meshing::{MeshJob, MeshScheduler},
    world::cache::ChunkCache,
    world::calendar::Calendar,
    world::chunk::{Buried, CHUNK_X, CHUNK_Y, CHUNK_Z, Chunk, ChunkChanges, ChunkPos},
    world::climate::{Precipitation, Weather},
    world::flow::{Cell, FlowQueue},
    world::generation::GenScheduler,
    world::light::LightGrid,
    world::light_scheduler::LightScheduler,
    world::raycast::RayHit,
    world::residency::Residency,
    world::save::Saves,
    world::snapshot::MeshUpdate,
    world::store::{ChunkStore, ChunkVisibility},
    world::visibility::{SECTION_HEIGHT, SECTIONS, SectionPos, visible_sections},
};

pub use store::split_world_pos;
pub(crate) use terrain::chunk_from_terrain;
pub use terrain::generate_chunk;

/// Chunks are kept loaded this many chunks out from the focus, on x and z.
pub const LOAD_RADIUS: i32 = 16;
/// Chunks are only unloaded beyond this many chunks. It's one more than
/// `LOAD_RADIUS`, so walking back and forth over a boundary doesn't unload and
/// reload the same chunks every few steps.
const UNLOAD_RADIUS: i32 = LOAD_RADIUS + 1;

/// Mesh jobs running on worker threads at once.
const MAX_IN_FLIGHT: usize = 8;
/// Finished meshes handed to the renderer per frame, so GPU uploads are spread out.
const MAX_UPLOADS_PER_FRAME: usize = 4;
/// Finished chunks inserted per frame: spreads out the relights and meshes each insert
/// sets off.
const MAX_INSERTS_PER_FRAME: usize = 4;
/// The most chunks generating at once. Enough to keep every worker busy, few enough
/// that a fast turn doesn't queue up chunks that are out of range by the time they run.
const MAX_GEN_IN_FLIGHT: usize = 16;
/// A mesh reads light from the 3x3x3 chunks around it, and a relight's region is the
/// same size, so chunks within this many chunks of each other interact.
const LIGHT_INTERACTION_RADIUS: i32 = 2;
/// Main-thread time per frame for starting relights and applying finished ones.
const LIGHT_BUDGET: std::time::Duration = std::time::Duration::from_millis(3);

/// Main-thread time per game tick for flowing water and lava.
const FLOW_BUDGET: std::time::Duration = std::time::Duration::from_millis(3);
/// Main-thread time per game tick for snow, ice and icicles.
const WEATHER_BUDGET: std::time::Duration = std::time::Duration::from_millis(3);
/// How many game ticks flowing liquid waits when light is being worked out round it.
const FLOW_RETRY: u64 = 3;
/// A chunk's size on each axis, in blocks.
const CHUNK_SIZE: [i32; 3] = [CHUNK_X as i32, CHUNK_Y as i32, CHUNK_Z as i32];

/// Why an edit didn't happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// The position isn't in a loaded chunk.
    NotLoaded,
    /// Light is being worked out near it on another thread, and an edit now would be
    /// overwritten when that finishes. Rare and brief: try again next frame.
    Busy,
    /// Water was put into a block that can't hold it (a full block, like stone).
    CantHoldFluid,
}

/// What a point is under the surface of (see [`World::submerged_in`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Submersion {
    /// Fresh, salt or river water.
    Water,
    /// Hot spring water.
    SpringWater,
    /// Lava.
    Lava,
}

/// How much work the world has on, for the debug screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldStats {
    /// Chunks loaded.
    pub loaded: usize,
    /// Chunks generating on worker threads, or generated and waiting to be inserted.
    pub generating: usize,
    /// Relights running on worker threads.
    pub lighting: usize,
    /// Meshes being built on worker threads.
    pub meshing: usize,
    /// Chunks that have changed and are waiting for a mesh job.
    pub waiting_to_mesh: usize,
    /// Cells of water and lava waiting to flow.
    pub flowing: usize,
    /// Sections with a mesh on the GPU.
    pub drawn_sections: usize,
}

/// The world: every loaded block, and the machinery that loads, lights and meshes them.
pub struct World {
    /// The weather, which lays snow and ice on the chunks near the player.
    weather: Weather,
    /// The random numbers the weather's ticks use.
    weather_rng: Rng,
    /// Where the last weather tick ran out of time, among the chunks in reach.
    weather_next: usize,
    /// The chunks, their light, and what needs meshing or lighting.
    store: ChunkStore,
    /// Generates chunks on worker threads. Owns the world generator.
    gen_scheduler: GenScheduler,
    /// Computes chunk light on worker threads.
    light_scheduler: LightScheduler,
    /// Builds chunk meshes on worker threads.
    mesh_scheduler: MeshScheduler,
    /// Which sections the camera might see, and which have meshes: only those are
    /// meshed and sent to the renderer (cave culling).
    residency: Residency,
    /// The time of year plants are drawn at, 0 (the start of January) to 1: set by
    /// [`World::set_plant_season`], stamped on every mesh job.
    plant_season: f32,
    /// The water and lava with somewhere to go, and when.
    flow: FlowQueue,
    /// Water and lava that would run into chunks that aren't loaded, by the chunk it's waiting
    /// for.
    held_back: HashMap<ChunkPos, Vec<Cell>>,
    /// What has changed in every chunk visited since worldgen made it, and where it's written.
    saves: Saves,
}

/// The squared distance between two chunk positions, in chunks. Squared, because it's
/// only used to sort by nearness.
fn chunk_dist2(a: ChunkPos, b: ChunkPos) -> i64 {
    (0..3).map(|i| (a[i] as i64 - b[i] as i64).pow(2)).sum()
}

/// The chunks with a cell within `reach` blocks of a cell, across (some may come more than once).
///
/// * `cell`: The cell.
/// * `reach`: How far, in blocks: less than a chunk.
fn chunks_within([x, y, z]: Cell, reach: i32) -> impl Iterator<Item = ChunkPos> {
    [(-1, -1), (-1, 1), (1, -1), (1, 1)]
        .into_iter()
        .map(move |(dx, dz)| split_world_pos([x + dx * reach, y, z + dz * reach]).0)
}

/// Whether cave culling is off for a camera at `eye`: it's below the world, or inside
/// an opaque block (as a spectator flying through rock is).
///
/// * `store`: The chunks.
/// * `eye`: The camera's position, in blocks.
fn sees_everything(store: &ChunkStore, eye: [f32; 3]) -> bool {
    let cell = eye.map(|c| c.floor() as i32);
    cell[1] < 0 || store.block(cell).is_some_and(|b| b.is_opaque())
}

/// Every section of every loaded chunk within `radius` chunks (across) of the camera:
/// what's wanted with culling off.
///
/// * `store`: The chunks.
/// * `camera`: The camera's section.
/// * `radius`: How far, in chunks.
fn loaded_sections_around(store: &ChunkStore, camera: SectionPos, radius: i32) -> Vec<SectionPos> {
    let [cx, _, cz] = camera;
    let mut sections = Vec::new();
    for z in cz - radius..=cz + radius {
        for x in cx - radius..=cx + radius {
            if store.contains([x, 0, z]) {
                sections.extend((0..SECTIONS as i32).map(|y| [x, y, z]));
            }
        }
    }
    sections
}

/// The section a point is in. Its y is outside the world (below 0 or above the top
/// section) for a point above or below it.
///
/// * `point`: A point in the world, in blocks.
fn section_at(point: [f32; 3]) -> SectionPos {
    let [x, _, z] = chunk_at(point);
    [x, (point[1] / SECTION_HEIGHT as f32).floor() as i32, z]
}

/// The chunk a point is in. Only x and z vary: the world is one chunk high.
///
/// * `point`: A point in the world, in blocks.
fn chunk_at(point: [f32; 3]) -> ChunkPos {
    [
        (point[0] / CHUNK_X as f32).floor() as i32,
        0,
        (point[2] / CHUNK_Z as f32).floor() as i32,
    ]
}

impl World {
    /// A world for a seed, with no chunks loaded yet.
    ///
    /// * `seed`: The world seed.
    /// * `folder`: Where its changes are saved, and (in `cache`) the chunks it generates, or `None`
    ///   to keep the changes in memory and generate chunks every time.
    fn empty(seed: u32, folder: Option<PathBuf>) -> Self {
        let cache = folder
            .as_ref()
            .map(|folder| Arc::new(ChunkCache::new(&folder.join("cache"), seed)));
        Self {
            store: ChunkStore::new(),
            gen_scheduler: GenScheduler::new(Arc::new(ChunkGenerator::new(seed)), cache),
            light_scheduler: LightScheduler::new(),
            mesh_scheduler: MeshScheduler::new(),
            residency: Residency::new(),
            weather: Weather::new(seed),
            weather_rng: Rng::new(u64::from(seed)),
            weather_next: 0,
            plant_season: 0.5,
            flow: FlowQueue::default(),
            held_back: HashMap::new(),
            saves: Saves::new(folder),
        }
    }

    /// A world for a seed, with the chunk at a point already loaded (on this thread, so it's
    /// there to stand on and look at from the first frame). The rest streams in around the focus
    /// passed to [`World::update`].
    ///
    /// * `seed`: The world seed.
    /// * `start`: The point, in blocks.
    /// * `folder`: Where its changes are saved and read from ([`save`]), or `None` to keep them
    ///   in memory, for as long as the world lives.
    pub fn new(seed: u32, start: [f32; 3], folder: Option<PathBuf>) -> Self {
        let mut world = Self::empty(seed, folder);
        let pos = chunk_at(start);
        let mut chunk = generate_chunk(&ChunkGenerator::new(seed), pos);
        let changes = world.saves.changes(pos);
        if let Some(changes) = &changes {
            chunk.restore(changes);
        }
        world.insert(pos, chunk, None, changes);
        world
    }

    /// Puts a chunk in the world, and starts what can flow in it.
    ///
    /// * `pos`: Where it goes.
    /// * `chunk`: Its blocks, with its changes put back.
    /// * `visibility`: Its sections' visibility, if it's been worked out.
    /// * `changes`: Its changes.
    fn insert(
        &mut self,
        pos: ChunkPos,
        chunk: Chunk,
        visibility: Option<ChunkVisibility>,
        changes: Option<Arc<ChunkChanges>>,
    ) {
        match visibility {
            Some(visibility) => self
                .store
                .insert_chunk_with_visibility(pos, chunk, visibility),
            None => self.store.insert_chunk(pos, chunk),
        }
        if let Some(changes) = changes {
            let cells = changes.cells.iter().map(|&(index, ..)| index);
            self.store.changed_before(pos, cells);
        }
        self.wake_fluids(pos);
    }

    /// Saves everything that has changed since the last time. Takes a moment on this thread to
    /// gather it; the files are written on another.
    pub fn save(&mut self) {
        // Water and lava with somewhere to go, by chunk: waiting its turn, or for a chunk.
        let mut waking: HashMap<ChunkPos, Vec<u32>> = HashMap::new();
        for cell in self
            .flow
            .cells()
            .chain(self.held_back.values().flatten().copied())
        {
            let (pos, [x, y, z]) = split_world_pos(cell);
            waking
                .entry(pos)
                .or_default()
                .push(Chunk::index(x, y, z) as u32);
        }
        let changed: HashSet<ChunkPos> = self
            .store
            .changed_chunks()
            .chain(waking.keys().copied())
            .collect();
        for pos in changed {
            let waking = waking.remove(&pos).unwrap_or_default();
            if let Some(changes) = self.store.changes(pos, waking) {
                self.saves.keep(pos, changes);
            }
        }
        self.saves.write();
    }

    /// Saves a small file of the game's own with the world.
    ///
    /// * `name`: The file's name.
    /// * `contents`: What's in it.
    pub fn save_file(&self, name: &str, contents: Vec<u8>) {
        self.saves.write_file(name, contents);
    }

    /// Before chunks are unloaded, keeps how they were left.
    ///
    /// * `leaving`: The chunks.
    fn keep_changes(&mut self, leaving: &[ChunkPos]) {
        if leaving.is_empty() {
            return;
        }
        let mut waking: HashMap<ChunkPos, Vec<u32>> =
            leaving.iter().map(|&pos| (pos, Vec::new())).collect();
        let mut note = |cell: Cell| {
            let (pos, [x, y, z]) = split_world_pos(cell);
            let cells = waking.get_mut(&pos);
            let leaves = cells.is_some();
            if let Some(cells) = cells {
                cells.push(Chunk::index(x, y, z) as u32);
            }
            leaves
        };
        self.flow.cells().for_each(|cell| {
            note(cell);
        });
        // These go with their chunk: they'll be waiting again when it's back.
        self.held_back.retain(|_, cells| {
            cells.retain(|&cell| !note(cell));
            !cells.is_empty()
        });
        for (pos, waking) in waking {
            if let Some(changes) = self.store.changes(pos, waking) {
                self.saves.keep(pos, changes);
            }
        }
    }

    // ---- reading ----

    /// The block at a position, or `None` if it isn't loaded.
    ///
    /// * `pos`: The position, in world blocks.
    pub fn block(&self, pos: [i32; 3]) -> Option<BlockId> {
        self.store.block(pos)
    }

    /// The water at a position: plain water, or water a block there holds (a
    /// waterlogged plant). `None` if there's none, or the position isn't loaded.
    ///
    /// * `pos`: The position, in world blocks.
    pub fn fluid(&self, pos: [i32; 3]) -> Option<Fluid> {
        self.store.fluid(pos)
    }

    /// The faces the block at a position is drawn with, in world space, for the outline and
    /// the cracks.
    ///
    /// * `pos`: The position, in world blocks.
    ///
    /// Returns none for air or an unloaded position.
    pub fn shape(&self, pos: [i32; 3]) -> Vec<ShapeQuad> {
        let Some((mut input, cell)) = self.store.lone_input(pos) else {
            return Vec::new();
        };
        input.set_time_of_year(self.plant_season);
        mesher::block_shape(&input, cell)
    }

    /// Whether a position is loaded.
    ///
    /// * `pos`: The position, in world blocks.
    #[cfg(test)]
    pub fn is_loaded(&self, pos: [i32; 3]) -> bool {
        self.store.contains(split_world_pos(pos).0)
    }

    /// The climate of a column, or `None` if it isn't loaded.
    ///
    /// * `x`, `z`: The column, in world blocks.
    pub fn climate_at(&self, x: i32, z: i32) -> Option<ColumnClimate> {
        let (chunk, [lx, _, lz]) = split_world_pos([x, 0, z]);
        Some(self.store.chunk(chunk)?.climate(lx, lz))
    }

    /// The y of the highest block in a column that isn't air (water and plants count),
    /// or `None` if the column isn't loaded or is empty to the bottom.
    ///
    /// * `x`, `z`: The column, in world blocks.
    pub fn top_block_y(&self, x: i32, z: i32) -> Option<i32> {
        let (chunk, [lx, _, lz]) = split_world_pos([x, 0, z]);
        let chunk = self.store.chunk(chunk)?;
        (0..CHUNK_Y)
            .rev()
            .find(|&y| chunk.get(lx, y, lz) != Some(BlockId::Air))
            .map(|y| y as i32)
    }

    /// The height rain falls to in a column: the top of its highest block that stops it (a full
    /// block, leaves, water or lava: Minecraft's `MOTION_BLOCKING`). Plants don't.
    ///
    /// * `x`, `z`: The column, in world blocks.
    ///
    /// Returns 0 if nothing does, and `None` if it isn't loaded.
    pub fn rain_lands_at(&self, x: i32, z: i32) -> Option<i32> {
        let (chunk, [lx, _, lz]) = split_world_pos([x, 0, z]);
        let chunk = self.store.chunk(chunk)?;
        let stops = |&y: &usize| {
            chunk.row(y, lz)[lx] != BlockId::Air
                && (chunk.dims_sky(lx, y, lz)
                    || chunk.row(y, lz)[lx].is_opaque()
                    || chunk.row(y, lz)[lx].liquid().is_some())
        };
        let top = (0..CHUNK_Y).rev().find(stops);
        Some(top.map_or(0, |y| y as i32 + 1))
    }

    /// What a point is under the surface of: the water or lava of its cell, if the point
    /// is below where that's drawn. Water a block holds (a waterlogged plant) counts.
    ///
    /// * `point`: The point, in world blocks.
    pub fn submerged_in(&self, point: [f32; 3]) -> Option<Submersion> {
        let cell = point.map(|v| v.floor() as i32);
        let [x, y, z] = cell;
        let liquid_at = |cell| {
            let held = || Some(LiquidState::still(Liquid::Water(self.fluid(cell)?)));
            self.block(cell)?.liquid().or_else(held)
        };
        let own = liquid_at(cell)?;
        // Full if it goes on up (or is still lava, a whole block); else its flat surface.
        // The slopes of flowing liquid are only approximated by this.
        let full = own.block() == BlockId::Lava || liquid_at([x, y + 1, z]).is_some();
        let height = if full {
            1.0
        } else {
            f32::from(own.amount()) / f32::from(FULL) * WATER_SURFACE
        };
        (point[1] - (y as f32) < height).then_some(match own.liquid {
            Liquid::Water(Fluid::Spring) => Submersion::SpringWater,
            Liquid::Water(_) => Submersion::Water,
            Liquid::Lava => Submersion::Lava,
        })
    }

    /// The block light at a position, 0 to 15: none if it isn't loaded.
    ///
    /// * `pos`: The position, in world blocks.
    pub fn block_light(&self, pos: [i32; 3]) -> u8 {
        LightGrid::block_light(&self.store, pos)
    }

    /// The sky light at a position, 0 to 15: what the open sky sends there at noon. 0 where
    /// nothing is loaded.
    ///
    /// * `pos`: The position, in world blocks.
    pub fn sky_light(&self, pos: [i32; 3]) -> u8 {
        LightGrid::sky_light(&self.store, pos)
    }

    /// Every loaded block within `radius` blocks of `centre` (a sphere: the distance
    /// between block positions, so radius 1 is the centre and its six neighbours).
    /// Unloaded positions are skipped.
    ///
    /// * `centre`: The middle, in world blocks.
    /// * `radius`: How far out, in blocks.
    #[cfg(test)]
    pub fn blocks_in_radius(
        &self,
        centre: [i32; 3],
        radius: i32,
    ) -> impl Iterator<Item = ([i32; 3], BlockId)> + '_ {
        let r = radius.max(0);
        (-r..=r).flat_map(move |dz| {
            (-r..=r).flat_map(move |dy| {
                (-r..=r).filter_map(move |dx| {
                    if dx * dx + dy * dy + dz * dz > r * r {
                        return None;
                    }
                    let pos = [centre[0] + dx, centre[1] + dy, centre[2] + dz];
                    Some((pos, self.block(pos)?))
                })
            })
        })
    }

    /// The first block that isn't air, water or lava along a ray, within `reach`, and the face
    /// it was hit on. Water and lava are looked through, as Minecraft's block raycast does
    /// (`ClipContext.Fluid.NONE`). Unloaded
    /// space can't be hit.
    ///
    /// * `origin`: Where the ray starts, in world blocks.
    /// * `direction`: Which way it goes. Needn't be normalised.
    /// * `reach`: How far it goes, in blocks.
    pub fn raycast(&self, origin: [f32; 3], direction: [f32; 3], reach: f32) -> Option<RayHit> {
        raycast::raycast(origin, direction, reach, |p| {
            self.block(p)
                .is_some_and(|b| b != BlockId::Air && b.liquid().is_none())
        })
    }

    /// The forest type of the chunk a column is in: how wooded the worldgen made it.
    /// Comes from the world generator, so it's known whether or not the chunk is loaded.
    ///
    /// * `x`, `z`: The column, in world blocks.
    pub fn forest_type_at(&self, x: i32, z: i32) -> ForestType {
        let (chunk, _) = split_world_pos([x, 0, z]);
        self.gen_scheduler
            .generator()
            .forest_type(chunk[0], chunk[2])
    }

    /// How much work the world has on: chunks loaded, and the jobs queued and running.
    pub fn stats(&self) -> WorldStats {
        WorldStats {
            loaded: self.store.chunk_positions().count(),
            generating: self.gen_scheduler.in_flight_count(),
            lighting: self.light_scheduler.in_flight_count(),
            meshing: self.mesh_scheduler.in_flight_count(),
            waiting_to_mesh: self.store.dirty_count(),
            flowing: self.flow.len(),
            drawn_sections: self.residency.drawn_count(),
        }
    }

    /// Every section the renderer has a mesh for, for the game to pick what to draw.
    pub fn drawn_sections(&self) -> impl Iterator<Item = SectionPos> + '_ {
        self.residency.drawn_sections()
    }

    // ---- editing ----

    /// Puts a block at a position. Fixes the light the change affects and redraws
    /// everything it touches; the caller does nothing else.
    ///
    /// * `pos`: The position, in world blocks.
    /// * `block`: What to put there.
    ///
    /// Returns `Err(EditError::NotLoaded)` if the position isn't loaded, or
    /// `Err(EditError::Busy)` if light is being worked out nearby (try again next
    /// frame). Setting a block to what it already is succeeds and changes nothing.
    ///
    /// This replaces the whole cell: any water a block there held goes too. To take a
    /// block away and leave its water, use [`World::remove_block`].
    ///
    /// Half of a tall plant can't stand on its own (TFC's `TFCTallGrassBlock.updateShape`
    /// turns a half whose partner has gone into air): replacing either half takes the
    /// other with it, leaving the water its cell held. Its partner is in the same column,
    /// so in the same chunk, so it's always editable when this cell is.
    pub fn set_block(&mut self, pos: [i32; 3], block: BlockId) -> Result<(), EditError> {
        self.check_editable(pos)?;
        if self.block(pos) != Some(block) {
            self.store.replace_block(pos, block);
            flow::disturbed(&mut self.store, &mut self.flow, pos);
        }
        Ok(())
    }

    /// Takes away the block at a position, leaving whatever water its cell held: a
    /// waterlogged plant leaves water, anything else leaves air (as Minecraft's
    /// `Level.destroyBlock` puts the cell's fluid back). Plain water is taken away too:
    /// it holds itself, so it stays.
    ///
    /// * `pos`: The position, in world blocks.
    ///
    /// Returns the same errors as [`World::set_block`].
    pub fn remove_block(&mut self, pos: [i32; 3]) -> Result<(), EditError> {
        if self.block(pos).is_some_and(BlockId::is_weather_cover) {
            // Snow comes off a layer at a time, and what's buried comes back.
            self.check_editable(pos)?;
            // Digging doesn't ask the time, so any will do.
            let mut ground = Ground::new(&mut self.store, self.weather, Calendar::new(60));
            weathering::dig(&mut ground, pos);
            for cell in ground.edited {
                flow::disturbed(&mut self.store, &mut self.flow, cell);
            }
            return Ok(());
        }
        let left = self.fluid(pos).map_or(BlockId::Air, BlockId::Water);
        self.set_block(pos, left)
    }

    /// Puts water into a cell, or takes it out, keeping the block there: in air it
    /// makes plain water (and taking water out of plain water leaves air), and a block
    /// that can hold water ([`BlockId::can_hold_fluid`]) becomes waterlogged. Fixes
    /// light and redraws, like [`World::set_block`].
    ///
    /// * `pos`: The position, in world blocks.
    /// * `fluid`: The water to put there, or `None` to take it out.
    ///
    /// Returns the same errors as [`World::set_block`], and
    /// `Err(EditError::CantHoldFluid)` if the block there can't hold water.
    #[allow(dead_code)] // Not used by the game yet: buckets, and placing into water.
    pub fn set_fluid(&mut self, pos: [i32; 3], fluid: Option<Fluid>) -> Result<(), EditError> {
        self.check_editable(pos)?;
        match self.store.set_fluid(pos, fluid) {
            Some(true) => {
                flow::disturbed(&mut self.store, &mut self.flow, pos);
                Ok(())
            }
            Some(false) => Err(EditError::CantHoldFluid),
            None => Err(EditError::NotLoaded),
        }
    }

    /// Whether a position can be edited this frame.
    ///
    /// * `pos`: The position, in world blocks.
    ///
    /// Returns `Err(EditError::NotLoaded)` if it isn't loaded, or `Err(EditError::Busy)`
    /// if a relight is in flight near it.
    fn check_editable(&self, pos: [i32; 3]) -> Result<(), EditError> {
        let (chunk, _) = split_world_pos(pos);
        if !self.store.contains(chunk) {
            return Err(EditError::NotLoaded);
        }
        // A relight in flight near the edit would overwrite the edit's light with a
        // snapshot taken before it.
        if self.light_scheduler.conflicts(chunk) {
            return Err(EditError::Busy);
        }
        Ok(())
    }

    // ---- once a frame ----

    /// Sets the time of year plants are drawn at (which stage of its life each is in).
    /// When it changes, every loaded chunk that may hold a plant that looks different
    /// at other times of year is meshed again.
    ///
    /// Meant to move on a day at a time, as TFC's plants change on block ticks rather
    /// than smoothly: each change remeshes those chunks.
    ///
    /// * `time_of_year`: 0 (the start of January) to 1.
    pub fn set_plant_season(&mut self, time_of_year: f32) {
        if time_of_year != self.plant_season {
            self.plant_season = time_of_year;
            self.store.mark_seasonal_dirty();
        }
    }

    /// A game tick (a twentieth of a second) of flowing water and lava: gives every cell whose
    /// turn has come its turn ([`flow::tick`]), in the order they were asked for, for as long as
    /// [`FLOW_BUDGET`] lasts. The rest take theirs next tick, so a great flood slows down, not
    /// the game.
    ///
    /// A cell waits if chunks it might look at aren't loaded ([`World::hold_fluids_back`]), or if
    /// light is being worked out near it, which an edit would upset (as in
    /// [`World::set_block`]).
    pub fn tick_fluids(&mut self) {
        self.flow.advance();
        let start = std::time::Instant::now();
        // Whether light is being worked out round a chunk: the same all tick, and slow to ask.
        let mut busy_chunks: HashMap<ChunkPos, bool> = HashMap::new();
        while start.elapsed() < FLOW_BUDGET {
            let Some(cell) = self.flow.next_due() else {
                break;
            };
            if self.block(cell).is_none() {
                continue; // unloaded since
            }
            if let Some(missing) =
                chunks_within(cell, flow::REACH).find(|&chunk| !self.store.contains(chunk))
            {
                self.held_back.entry(missing).or_default().push(cell);
                continue;
            }
            let busy = chunks_within(cell, flow::CHANGES).any(|chunk| {
                *busy_chunks.entry(chunk).or_insert_with(|| {
                    self.light_scheduler.conflicts(chunk) || self.store.unlit_within(chunk, 1)
                })
            });
            if busy {
                self.flow.schedule(cell, FLOW_RETRY);
                continue;
            }
            flow::tick(&mut self.store, &mut self.flow, cell);
        }
    }

    /// A game tick of weather on the ground: snow, ice and icicles come and go on the
    /// chunks within [`weathering::RADIUS`] of the player ([`weathering::tick_chunk`]), for
    /// as long as [`WEATHER_BUDGET`] lasts. The chunks left over go first next time.
    ///
    /// A chunk waits while it or a neighbour isn't loaded or lit.
    ///
    /// * `eye`: The player's position, in blocks.
    /// * `calendar`: The time, which the weather goes by.
    pub fn tick_weather(&mut self, eye: [f32; 3], calendar: &Calendar) {
        let [cx, _, cz] = chunk_at(eye);
        let start = std::time::Instant::now();
        let radius = weathering::RADIUS;
        let side = (2 * radius + 1) as usize;
        let mut ground = Ground::new(&mut self.store, self.weather, *calendar);
        let mut next = self.weather_next;
        for i in (0..side * side).map(|i| (i + self.weather_next) % (side * side)) {
            if start.elapsed() >= WEATHER_BUDGET {
                next = i;
                break;
            }
            let pos = [
                cx + (i % side) as i32 - radius,
                0,
                cz + (i / side) as i32 - radius,
            ];
            let ready = (-1..=1)
                .all(|dx| (-1..=1).all(|dz| ground.store.contains([pos[0] + dx, 0, pos[2] + dz])));
            if !ready || self.light_scheduler.conflicts(pos) || ground.store.unlit_within(pos, 1) {
                continue;
            }
            weathering::tick_chunk(&mut ground, pos[0], pos[2], &mut self.weather_rng);
        }
        self.weather_next = next;
        for cell in ground.edited {
            flow::disturbed(&mut self.store, &mut self.flow, cell);
            // Ice that thaws to water leaves what lay on it with nothing under it. (Only
            // then: snow settling over a tall plant's foot mustn't take its top.)
            if self.store.block(cell).is_some_and(BlockId::is_water) {
                let above = Direction::Up.step(cell);
                flow::drop_unsupported(&mut self.store, &mut self.flow, above);
            }
        }
    }

    /// Starts the water and lava flowing that a chunk just loaded lets flow: its own springs,
    /// and whatever was waiting to run into it.
    ///
    /// * `pos`: The chunk.
    fn wake_fluids(&mut self, pos: ChunkPos) {
        let springs = self.store.chunk(pos).into_iter();
        let springs = springs.flat_map(|chunk| chunk.waking_fluids());
        for local in springs {
            let cell = std::array::from_fn(|i| pos[i] * CHUNK_SIZE[i] + local[i] as i32);
            self.flow.schedule(cell, 1);
        }
        for cell in self.held_back.remove(&pos).unwrap_or_default() {
            self.flow.schedule(cell, 1);
        }
    }

    /// One frame of upkeep: loads chunks around `focus` and unloads far ones, lights
    /// them, starts meshing the ones that are ready, and collects finished meshes.
    ///
    /// * `focus`: The point to keep the world loaded around (the player), in blocks.
    ///
    /// Returns the mesh changes for the renderer: new meshes, and removals for chunks
    /// that have gone (see [`MeshUpdate`]).
    pub fn update(&mut self, focus: [f32; 3]) -> Vec<MeshUpdate> {
        let eye = focus;
        let focus = chunk_at(focus);
        time_if_slow!("load chunks", 2.0, self.update_loaded_chunks(focus));
        time_if_slow!("lighting", 2.0, self.update_lighting(focus));
        let mut updates = time_if_slow!("cave culling", 2.0, self.update_reachable(eye));
        updates.extend(self.update_meshes(focus));
        updates
    }

    /// Runs the search for what the camera might see again, if the camera has moved
    /// into another section or the world's visibility has changed since the last one.
    ///
    /// Culling is off while the camera is below the world or inside an opaque block:
    /// then every loaded section in reach is wanted, so the world can be seen from
    /// outside (Minecraft turns it off for a spectator inside a solid block:
    /// `LevelRenderer.setupRender` sets `smartCull` false. Below the world it searches
    /// up from the bottom layer instead; this shows everything, as asked for).
    ///
    /// * `eye`: The camera's position, in blocks.
    ///
    /// Returns removals for sections no longer wanted.
    fn update_reachable(&mut self, eye: [f32; 3]) -> Vec<MeshUpdate> {
        let camera = section_at(eye);
        let epoch = self.store.visibility_epoch();
        let see_all = sees_everything(&self.store, eye);
        if !self.residency.search_due(camera, epoch, see_all) {
            return Vec::new();
        }
        let reached = if see_all {
            loaded_sections_around(&self.store, camera, LOAD_RADIUS)
        } else {
            let store = &self.store;
            visible_sections(camera, LOAD_RADIUS, |x, z| {
                store.visibility([x, 0, z]).copied()
            })
        };
        self.residency
            .record_search(camera, epoch, see_all, &reached)
    }

    /// Keeps the square of chunks around the focus loaded: inserts chunks the workers
    /// have finished generating (unlit; `update_lighting` lights them), asks for missing
    /// ones nearest first, and unloads the ones beyond [`UNLOAD_RADIUS`].
    ///
    /// Generation happens on worker threads, so a chunk asked for this frame arrives in
    /// a later one. At most [`MAX_INSERTS_PER_FRAME`] are inserted per call and
    /// [`MAX_GEN_IN_FLIGHT`] generate at once. Only the chunk layer at y = 0 is loaded.
    ///
    /// * `focus`: The chunk to load around.
    fn update_loaded_chunks(&mut self, focus: ChunkPos) {
        let [fx, _, fz] = focus;
        let in_range = |pos: ChunkPos| {
            (pos[0] - fx).abs() <= UNLOAD_RADIUS && (pos[2] - fz).abs() <= UNLOAD_RADIUS
        };

        // Insert what's finished, unless the focus has moved away from it meanwhile.
        for result in self.gen_scheduler.poll(MAX_INSERTS_PER_FRAME) {
            if in_range(result.pos) && !self.store.contains(result.pos) {
                self.insert(
                    result.pos,
                    result.chunk,
                    Some(result.visibility),
                    result.changes,
                );
            }
        }

        // Ask for what's missing, nearest first, skipping anything already on its way.
        let mut missing: Vec<ChunkPos> = Vec::new();
        for dz in -LOAD_RADIUS..=LOAD_RADIUS {
            for dx in -LOAD_RADIUS..=LOAD_RADIUS {
                let pos: ChunkPos = [fx + dx, 0, fz + dz];
                if !self.store.contains(pos) && !self.gen_scheduler.is_in_flight(pos) {
                    missing.push(pos);
                }
            }
        }
        missing.sort_by_key(|p| chunk_dist2(*p, focus));

        let room = MAX_GEN_IN_FLIGHT.saturating_sub(self.gen_scheduler.in_flight_count());
        for pos in missing.into_iter().take(room) {
            let changes = self.saves.changes(pos);
            self.gen_scheduler.submit(pos, changes);
        }

        let to_remove: Vec<ChunkPos> = self
            .store
            .chunk_positions()
            .filter(|&pos| !in_range(pos))
            .collect();
        self.keep_changes(&to_remove);
        for pos in to_remove {
            self.store.remove_chunk(pos);
        }
        self.gen_scheduler.forget(|x, z| {
            (x - fx).abs() <= UNLOAD_RADIUS + 1 && (z - fz).abs() <= UNLOAD_RADIUS + 1
        });
    }

    /// Applies finished relights, then starts new ones for unlit chunks, nearest first.
    /// A relight is only started when no running one overlaps it: overlapping relights
    /// would race, and the light they miss is never recomputed.
    ///
    /// Both halves share [`LIGHT_BUDGET`] of main-thread time per call, checked before
    /// each step, so a frame takes on only as much as fits (one step can still overrun).
    ///
    /// * `focus`: The chunk to light nearest to first.
    fn update_lighting(&mut self, focus: ChunkPos) {
        let start = std::time::Instant::now();

        while start.elapsed() < LIGHT_BUDGET {
            let Some(result) = self.light_scheduler.poll(1).pop() else {
                break; // nothing else has finished
            };
            self.store.apply_light_result(result);
        }

        for pos in self.store.nearest_unlit(focus, usize::MAX) {
            if start.elapsed() >= LIGHT_BUDGET {
                break;
            }
            if self.light_scheduler.conflicts(pos) {
                continue; // stays unlit; tried again next frame
            }
            self.store.clear_unlit(pos);
            let Some(job) = self.store.light_job(pos) else {
                continue; // unloaded since it was queued
            };
            self.light_scheduler.submit(job);
        }
    }

    /// Starts meshing the sections that need it, nearest chunks first, and collects
    /// finished meshes for the renderer.
    ///
    /// A section needs meshing if it's dirty (something in it or one cell away changed) or
    /// if the search has reached it and it isn't meshed yet. Only wanted sections are ever
    /// meshed ([`Residency::to_mesh`]); a chunk whose dirty ones aren't is just marked clean. A chunk is only meshed once the light around it is in.
    ///
    /// Finished sections that have changed or been unloaded since the job started are
    /// dropped (the version check); the rest of their chunk's are still used. A chunk that has been unloaded produces
    /// removals for its sections, so the renderer frees their GPU buffers.
    ///
    /// * `focus`: The chunk to mesh nearest to first.
    fn update_meshes(&mut self, focus: ChunkPos) -> Vec<MeshUpdate> {
        let mut updates = Vec::new();

        let available = MAX_IN_FLIGHT.saturating_sub(self.mesh_scheduler.in_flight_count());
        let mut submitted = 0;
        let mut candidates = self.store.nearest_dirty(focus, usize::MAX, |_| true);
        candidates.extend(
            self.residency
                .needing_meshes()
                .filter(|&p| self.store.dirty_sections(p) == 0),
        );
        candidates.sort_by_key(|&p| chunk_dist2(p, focus));

        for pos in candidates {
            let dirty = self.store.dirty_sections(pos);
            if !self.store.contains(pos) {
                self.store.clear_dirty(pos);
                updates.extend(self.residency.unloaded(pos));
                continue;
            }

            let sections = self.residency.to_mesh(pos, dirty);
            if sections == 0 {
                // Dirty, but none of it is wanted: its next mesh waits until it is.
                self.store.clear_dirty(pos);
                self.residency.submitted(pos, 0, dirty);
                continue;
            }

            // Not ready: a chunk near this one is still waiting for, or having, its
            // light computed. It's tried again next frame.
            if self.store.unlit_within(pos, LIGHT_INTERACTION_RADIUS)
                || self.light_scheduler.conflicts(pos)
            {
                continue;
            }

            if self.mesh_scheduler.is_in_flight(pos) {
                continue;
            }
            if submitted >= available {
                break;
            }

            self.store.clear_dirty(pos);
            self.residency.submitted(pos, sections, dirty);

            let versions = self.store.versions(pos).unwrap();
            let mut input = self.store.mesh_input(pos, sections).unwrap();
            input.set_time_of_year(self.plant_season);
            self.mesh_scheduler.submit(MeshJob {
                pos,
                versions,
                sections,
                input,
            });
            submitted += 1;
        }

        for result in self.mesh_scheduler.poll(MAX_UPLOADS_PER_FRAME) {
            let Some(versions) = self.store.versions(result.pos) else {
                continue; // unloaded since the job started
            };
            // Sections that have changed since are dirty again, and get another job.
            let mut meshes = result.meshes;
            meshes.retain(|&(section, _)| versions[section] == result.versions[section]);
            updates.extend(self.residency.finished(result.pos, meshes));
        }

        updates
    }

    /// A world for tests: no generated chunks, just these.
    #[cfg(test)]
    pub(crate) fn with_chunks(chunks: impl IntoIterator<Item = (ChunkPos, chunk::Chunk)>) -> Self {
        let mut world = Self::empty(42, None);
        for (pos, chunk) in chunks {
            world.store.insert_chunk(pos, chunk);
        }
        world
    }
}

/// What the weather sees and changes ([`weathering::Cells`]): the loaded blocks, and the
/// time it is.
struct Ground<'a> {
    /// The blocks.
    store: &'a mut ChunkStore,
    /// The weather.
    weather: Weather,
    /// The time.
    calendar: Calendar,
    /// The cells edited, for any water beside them to notice.
    edited: Vec<[i32; 3]>,
}

impl<'a> Ground<'a> {
    /// The loaded blocks at a time.
    ///
    /// * `store`: The blocks.
    /// * `weather`: The weather.
    /// * `calendar`: The time.
    fn new(store: &'a mut ChunkStore, weather: Weather, calendar: Calendar) -> Self {
        Self {
            store,
            weather,
            calendar,
            edited: Vec::new(),
        }
    }

    /// A column's climate: mild where it isn't loaded.
    fn column(&self, [x, _, z]: [i32; 3]) -> ColumnClimate {
        let (chunk, [lx, _, lz]) = split_world_pos([x, 0, z]);
        self.store
            .chunk(chunk)
            .map_or(ColumnClimate::MILD, |chunk| chunk.climate(lx, lz))
    }
}

impl weathering::Cells for Ground<'_> {
    fn block(&self, pos: [i32; 3]) -> Option<BlockId> {
        self.store.block(pos)
    }

    fn fluid(&self, pos: [i32; 3]) -> Option<Fluid> {
        self.store.fluid(pos)
    }

    fn buried(&self, pos: [i32; 3]) -> Option<Buried> {
        self.store.buried(pos)
    }

    fn block_light(&self, pos: [i32; 3]) -> u8 {
        LightGrid::block_light(self.store, pos)
    }

    fn surface(&self, x: i32, z: i32) -> Option<i32> {
        let (chunk, [lx, _, lz]) = split_world_pos([x, 0, z]);
        let chunk = self.store.chunk(chunk)?;
        let stops = |&y: &usize| {
            let block = chunk.row(y, lz)[lx];
            block != BlockId::Air && weathering::stops_rain(block, chunk.fluid(lx, y, lz).is_some())
        };
        let top = (0..CHUNK_Y).rev().find(stops);
        Some(top.map_or(0, |y| y as i32 + 1))
    }

    fn set(&mut self, pos: [i32; 3], block: BlockId) {
        self.store.set_block(pos, block);
        self.edited.push(pos);
    }

    fn bury(&mut self, pos: [i32; 3], buried: Buried) {
        self.store.bury(pos, buried);
    }

    fn set_fluid(&mut self, pos: [i32; 3], fluid: Option<Fluid>) {
        self.store.set_fluid(pos, fluid);
    }

    fn temperature(&self, pos: [i32; 3]) -> f32 {
        let column = self.column(pos);
        self.weather
            .temperature(&column, pos[1] + MIN_Y, pos[2], &self.calendar)
    }

    fn precipitating(&self, pos: [i32; 3]) -> bool {
        let column = self.column(pos);
        let falling = self
            .weather
            .precipitation(&column, pos[1] + MIN_Y, pos[2], &self.calendar);
        falling != Precipitation::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::chunk::Chunk;

    const LOAD_SIDE: i32 = 2 * LOAD_RADIUS + 1;

    /// A point in the middle of a chunk's column, for `update`.
    fn over(chunk: ChunkPos) -> [f32; 3] {
        [
            (chunk[0] * CHUNK_X as i32) as f32 + 8.0,
            200.0,
            (chunk[2] * CHUNK_Z as i32) as f32 + 8.0,
        ]
    }

    /// Runs frames until chunk loading has caught up around `focus`: nothing
    /// generating, nothing missing and nothing left to unload. Generation is on worker
    /// threads, so this waits for them (with a generous timeout so a bug fails rather
    /// than hangs).
    fn settle(world: &mut World, focus: ChunkPos) {
        let start = std::time::Instant::now();
        loop {
            world.update_loaded_chunks(focus);
            let [cx, _, cz] = focus;
            let all_in = (-LOAD_RADIUS..=LOAD_RADIUS).all(|dz| {
                (-LOAD_RADIUS..=LOAD_RADIUS).all(|dx| world.store.contains([cx + dx, 0, cz + dz]))
            });
            if all_in && world.gen_scheduler.in_flight_count() == 0 {
                // One more frame, so anything now out of range is unloaded.
                world.update_loaded_chunks(focus);
                return;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(120),
                "chunk loading never settled"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn loaded(world: &World) -> usize {
        world.store.chunk_positions().count()
    }

    #[test]
    fn a_point_is_under_water_only_below_its_surface() {
        let mut world = World::new(1, [8.0, 200.0, 8.0], None);
        let water = BlockId::Water(Fluid::Fresh);
        world.set_block([8, 200, 8], water).unwrap();
        let at = |y| world.submerged_in([8.5, y, 8.5]);
        assert_eq!(at(200.5), Some(Submersion::Water));
        assert_eq!(at(200.95), None, "above the surface, in the same cell");
        assert_eq!(at(201.5), None);
        world.set_block([8, 201, 8], water).unwrap();
        assert_eq!(
            world.submerged_in([8.5, 200.95, 8.5]),
            Some(Submersion::Water),
            "it goes on up"
        );
    }

    #[test]
    fn a_new_plant_season_remeshes_flowers_once() {
        let flower = worldgen::plants::Plant::ALL
            .iter()
            .map(|&p| BlockId::Plant(p))
            .find(|b| b.seasonal())
            .unwrap();
        let mut chunk = Chunk::new();
        chunk.set(4, 130, 4, flower);
        let mut world = World::with_chunks([([0, 0, 0], chunk)]);
        world.store.take_dirty();

        world.set_plant_season(world.plant_season);
        assert_eq!(world.store.dirty_count(), 0, "the same day changes nothing");
        world.set_plant_season(0.1);
        assert_eq!(world.store.dirty_count(), 1);
        world.store.take_dirty();
        world.set_plant_season(0.1);
        assert_eq!(world.store.dirty_count(), 0);
    }

    /// A world of one chunk of flat stone at the origin, y 0 to 49.
    fn flat() -> World {
        let mut chunk = Chunk::new();
        for z in 0..CHUNK_Z {
            for y in 0..50 {
                for x in 0..CHUNK_X {
                    chunk.set(x, y, z, BlockId::Stone);
                }
            }
        }
        World::with_chunks([([0, 0, 0], chunk)])
    }

    /// Runs lighting, the search and meshing (no chunk loading) until nothing is left
    /// to do, for a camera at `eye`.
    fn mesh_everything(world: &mut World, eye: [f32; 3]) {
        let start = std::time::Instant::now();
        loop {
            world.update_lighting(chunk_at(eye));
            world.update_reachable(eye);
            world.update_meshes(chunk_at(eye));
            let idle = world.light_scheduler.in_flight_count() == 0
                && world.mesh_scheduler.in_flight_count() == 0
                && world.store.nearest_unlit(chunk_at(eye), 1).is_empty()
                && world.store.dirty_count() == 0
                && world.residency.needing_meshes().next().is_none();
            if idle {
                return;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(60),
                "meshing never settled"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// The sections drawn, sorted.
    fn drawn(world: &World) -> Vec<SectionPos> {
        let mut drawn: Vec<SectionPos> = world.drawn_sections().collect();
        drawn.sort();
        drawn
    }

    // ---- flowing water ----

    /// Runs lighting and game ticks until no water or lava has anywhere left to go that's
    /// loaded.
    fn run_fluids(world: &mut World) {
        let start = std::time::Instant::now();
        while start.elapsed().as_secs() < 20 {
            world.update_lighting([0, 0, 0]);
            let lit = world.light_scheduler.in_flight_count() == 0
                && world.store.nearest_unlit([0, 0, 0], 1).is_empty();
            if !lit {
                // Relights run on worker threads, and water waits for them.
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            world.tick_fluids();
            if world.flow.len() == 0 {
                return;
            }
        }
        panic!("still flowing");
    }

    /// A chunk of nothing but a stone floor at y 49.
    fn floor() -> Chunk {
        let mut chunk = Chunk::new();
        for z in 0..CHUNK_Z {
            for x in 0..CHUNK_X {
                chunk.set(x, 49, z, BlockId::Stone);
            }
        }
        chunk
    }

    /// The 3x3 chunks round the origin.
    fn around_origin() -> impl Iterator<Item = ChunkPos> {
        (-1..=1).flat_map(|x| (-1..=1).map(move |z| [x, 0, z]))
    }

    #[test]
    fn water_put_in_the_world_flows_and_dries_up_when_taken_out() {
        let mut world = World::with_chunks(around_origin().map(|pos| (pos, floor())));
        run_fluids(&mut world);
        let spring = [8, 50, 8];
        world
            .set_block(spring, BlockId::Water(Fluid::Salt))
            .unwrap();
        world.store.take_dirty();
        run_fluids(&mut world);
        let beside = [10, 50, 8];
        assert_eq!(
            world.block(beside),
            Some(BlockId::FlowingWater(Fluid::Salt, 6))
        );
        assert_eq!(world.fluid(beside), None, "only still water can be held");
        assert!(world.store.dirty_count() > 0, "it's meshed again");
        world.set_block(spring, BlockId::Air).unwrap();
        run_fluids(&mut world);
        assert_eq!(world.block(beside), Some(BlockId::Air));
    }

    #[test]
    fn breaking_a_dam_lets_the_water_out() {
        let mut world = flat();
        world.set_block([8, 49, 8], BlockId::Air).unwrap();
        world
            .set_block([8, 49, 8], BlockId::Water(Fluid::Fresh))
            .unwrap();
        world.set_block([9, 49, 8], BlockId::Air).unwrap();
        run_fluids(&mut world);
        let flowing = Some(BlockId::FlowingWater(Fluid::Fresh, 7));
        assert_eq!(world.block([9, 49, 8]), flowing);
    }

    #[test]
    fn water_waits_at_the_edge_of_the_loaded_world_and_goes_on_when_it_loads() {
        let others = around_origin().filter(|&pos| pos != [1, 0, 0]);
        let mut world = World::with_chunks(others.map(|pos| (pos, floor())));
        world
            .set_block([14, 50, 8], BlockId::Water(Fluid::Fresh))
            .unwrap();
        run_fluids(&mut world);
        assert_eq!(world.block([15, 50, 8]), Some(BlockId::Air));
        let load = |world: &mut World| {
            let changes = world.saves.changes([1, 0, 0]);
            let mut chunk = floor();
            if let Some(changes) = &changes {
                chunk.restore(changes);
            }
            world.insert([1, 0, 0], chunk, None, changes);
        };
        load(&mut world);
        run_fluids(&mut world);
        let over = Some(BlockId::FlowingWater(Fluid::Fresh, 5));
        assert_eq!(world.block([17, 50, 8]), over);
        // Unloaded and loaded again, it's there already, and has nothing more to do.
        world.keep_changes(&[[1, 0, 0]]);
        world.store.remove_chunk([1, 0, 0]);
        run_fluids(&mut world);
        load(&mut world);
        assert_eq!(world.block([17, 50, 8]), over);
        assert_eq!(world.flow.len(), 0);
    }

    #[test]
    fn a_world_comes_back_from_disk_as_it_was_left() {
        let folder = save::tests::Folder::new("world");
        let open = |at: [f32; 3]| World::new(42, at, Some(folder.0.clone()));
        let mut world = open([0.0; 3]);
        let top = world.top_block_y(8, 8).unwrap() + 20;
        world.set_block([8, top, 8], BlockId::Stone).unwrap();
        let water = [8, top + 1, 8];
        world
            .set_block(water, BlockId::Water(Fluid::Fresh))
            .unwrap();
        // It's about to run off the stone, and is saved before it has.
        let waiting = world.flow.len();
        assert!(waiting > 0);
        world.save();
        drop(world); // waits for the files

        let mut world = open([0.0; 3]);
        assert_eq!(world.block([8, top, 8]), Some(BlockId::Stone));
        assert_eq!(world.block(water), Some(BlockId::Water(Fluid::Fresh)));
        assert_eq!(world.flow.len(), waiting, "still about to run");
        // A change to a chunk that was changed before adds to what's saved.
        world.remove_block([8, top, 8]).unwrap();
        world.save();
        drop(world);
        let world = open([0.0; 3]);
        assert_eq!(world.block([8, top, 8]), Some(BlockId::Air));
        assert_eq!(world.block(water), Some(BlockId::Water(Fluid::Fresh)));
    }

    #[test]
    fn springs_flow_when_their_chunk_loads() {
        let mut world = flat();
        let mut chunk = Chunk::filled(BlockId::Stone);
        chunk.set(7, 60, 7, BlockId::Water(Fluid::Fresh));
        chunk.set(8, 60, 7, BlockId::Air);
        let asleep = chunk.clone();
        chunk.wake_fluid(7, 60, 7);
        for (chunk, flows) in [(asleep, false), (chunk, true)] {
            world.store.insert_chunk([0, 0, 0], chunk);
            world.wake_fluids([0, 0, 0]);
            run_fluids(&mut world);
            let wet = world.block([8, 60, 7]) != Some(BlockId::Air);
            assert_eq!(wet, flows);
        }
    }

    /// How long flowing water takes as the world round the origin loads. Run it with
    /// `cargo test --release flowing_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn flowing_cost() {
        let mut world = World::new(42, [0.0; 3], None);
        let (mut worst, mut total, mut most) = (0.0f64, 0.0, 0);
        let start = std::time::Instant::now();
        while start.elapsed().as_secs() < 60 {
            world.update([0.0, 140.0, 0.0]);
            let tick = std::time::Instant::now();
            world.tick_fluids();
            let took = tick.elapsed().as_secs_f64() * 1e3;
            (worst, total) = (worst.max(took), total + took);
            most = most.max(world.flow.len());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let flowing = |pos| {
            let chunk = world.store.chunk(pos).unwrap();
            let cells = (0..CHUNK_X * CHUNK_Y * CHUNK_Z).filter(|i| {
                let (x, y, z) = (i % 16, i / 16 % CHUNK_Y, i / 16 / CHUNK_Y);
                let liquid = chunk.get(x, y, z).and_then(BlockId::liquid);
                liquid.is_some_and(|l| !l.is_still())
            });
            (cells.count(), pos)
        };
        let mut cells: Vec<_> = world.store.chunk_positions().map(flowing).collect();
        cells.sort();
        let all: usize = cells.iter().map(|(n, _)| n).sum();
        println!(
            "{} chunks, {all} flowing cells, most queued {most}, left {}, waiting {}; \
             {total:.0} ms in all, worst tick {worst:.2} ms; fullest {:?}",
            cells.len(),
            world.flow.len(),
            world.held_back.values().map(Vec::len).sum::<usize>(),
            cells.iter().rev().take(5).collect::<Vec<_>>()
        );
    }

    /// How long the world round the origin takes to load at 60 frames a second, the first time
    /// and again from what was saved, with the chunks cached and without. Run it with
    /// `cargo test --release loading_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn loading_cost() {
        use std::time::{Duration, Instant};
        let folder = save::tests::Folder::new("loading");
        let frame = Duration::from_secs_f64(1.0 / 60.0);
        for visit in ["first visit", "from a save", "from a save, nothing cached"] {
            if visit.ends_with("nothing cached") {
                std::fs::remove_dir_all(folder.0.join("cache")).unwrap();
            }
            let start = Instant::now();
            let mut world = World::new(42, [0.0, 140.0, 0.0], Some(folder.0.clone()));
            let all = (2 * LOAD_RADIUS as usize + 1).pow(2);
            let (mut loaded, mut worst, mut busy) = (None, 0.0f64, 0.0);
            let mut flowing = 0.0;
            let mut frames = 0;
            let quiet = |stats: WorldStats| {
                stats.loaded >= all
                    && stats.generating + stats.lighting + stats.meshing + stats.flowing == 0
            };
            let mut still = 0;
            let (mut lit, mut drawn) = (None, 0.0);
            while still < 30 && start.elapsed().as_secs() < 120 {
                let began = Instant::now();
                world.update([0.0, 140.0, 0.0]);
                if frames % 3 == 0 {
                    let tick = Instant::now();
                    world.tick_fluids();
                    flowing += tick.elapsed().as_secs_f64();
                }
                let took = began.elapsed();
                (worst, busy) = (worst.max(took.as_secs_f64()), busy + took.as_secs_f64());
                frames += 1;
                let stats = world.stats();
                let now = start.elapsed().as_secs_f64();
                if loaded.is_none() && stats.loaded >= all {
                    loaded = Some(now);
                }
                if lit.is_none() && loaded.is_some() && stats.lighting + stats.meshing == 0 {
                    lit = Some(now);
                }
                if stats.meshing > 0 {
                    drawn = now;
                }
                still = if quiet(stats) { still + 1 } else { 0 };
                std::thread::sleep(frame.saturating_sub(took));
            }
            let saving = Instant::now();
            world.save();
            let saving = saving.elapsed().as_secs_f64() * 1e3;
            let cells: usize = world
                .store
                .changed_chunks()
                .filter_map(|pos| world.store.changes(pos, Vec::new()))
                .map(|changes| changes.cells.len())
                .sum();
            drop(world);
            let size: u64 = std::fs::read_dir(&folder.0)
                .unwrap()
                .map(|file| file.unwrap().metadata().unwrap())
                .filter(|about| about.is_file())
                .map(|about| about.len())
                .sum();
            println!(
                "{visit}: all chunks in after {loaded:.1?} s, first lit and meshed {lit:.1?}, last \
                 mesh {drawn:.1} s; main thread {busy:.2} s in all ({flowing:.2} flowing), worst \
                 frame {:.1} ms; saving took {saving:.2} ms: {cells} cells, {} KiB",
                worst * 1e3,
                size / 1024
            );
        }
    }

    #[test]
    fn an_edit_dirties_every_section_whose_mesh_it_changes() {
        // Real ground, with water put in and blocks dug out all over it, and a lamp: each time,
        // the sections left clean must mesh the same as before.
        use crate::meshing::{ALL_SECTIONS, mesh_sections, sections_in};
        let generator = worldgen::fill::ChunkGenerator::new(42);
        let near = around_origin().map(|pos| {
            let terrain = generator.generate(pos[0] + 5, pos[2] - 12);
            (pos, chunk_from_terrain(&terrain))
        });
        let mut world = World::with_chunks(near);
        for pos in around_origin() {
            world.store.relight_after_insert(pos);
        }
        world.store.take_dirty();
        let meshes = |world: &World| {
            let input = world.store.mesh_input([0, 0, 0], ALL_SECTIONS).unwrap();
            mesh_sections(&input, ALL_SECTIONS)
                .into_iter()
                .map(|(_, mesh)| {
                    let bytes = |data: &crate::meshing::mesh::MeshData| {
                        bytemuck::cast_slice::<_, u8>(&data.vertices).to_vec()
                    };
                    (bytes(&mesh.opaque), bytes(&mesh.translucent))
                })
                .collect::<Vec<_>>()
        };
        let mut before = meshes(&world);
        let mut changed = 0;
        let blocks = [
            BlockId::Air,
            BlockId::Stone,
            BlockId::Water(Fluid::Fresh),
            BlockId::FlowingWater(Fluid::Fresh, 3),
            BlockId::Lava,
        ];
        for i in 0..60 {
            // Edges of the chunk and of its sections more often than not, near the surface.
            let (x, z) = ([0, 15, 7, 16, -1][i % 5], [15, 3, 0, 8][i % 4]);
            let top = world.top_block_y(x, z).unwrap();
            let section_edge = (top + 8) / 16 * 16;
            let y = [top, top + 1, section_edge, section_edge - 1, top - 1][i / 5 % 5];
            world.store.set_block([x, y, z], blocks[i / 3 % 5]);
            let dirty = world.store.dirty_sections([0, 0, 0]);
            world.store.take_dirty();
            let after = meshes(&world);
            for section in sections_in(ALL_SECTIONS & !dirty) {
                assert!(
                    before[section] == after[section],
                    "edit {i} at {:?} changed section {section}, not dirty ({dirty:#b})",
                    [x, y, z]
                );
            }
            changed += (0..before.len()).filter(|&s| before[s] != after[s]).count();
            before = after;
        }
        assert!(changed > 30, "only {changed} sections changed in all");
    }

    #[test]
    fn a_copy_of_one_section_meshes_as_the_whole_chunk_does() {
        use crate::meshing::{ALL_SECTIONS, mesh_sections, sections_in};
        let generator = worldgen::fill::ChunkGenerator::new(42);
        let mut world = World::with_chunks(
            around_origin()
                .map(|pos| (pos, chunk_from_terrain(&generator.generate(pos[0], pos[2])))),
        );
        world.store.relight_after_insert([0, 0, 0]);
        let whole = world.store.mesh_input([0, 0, 0], ALL_SECTIONS).unwrap();
        let mut drawn = 0;
        for section in sections_in(ALL_SECTIONS) {
            let part = world.store.mesh_input([0, 0, 0], 1 << section).unwrap();
            let (ours, theirs) = (
                mesh_sections(&part, 1 << section).remove(0).1,
                mesh_sections(&whole, 1 << section).remove(0).1,
            );
            for (a, b) in [
                (&ours.opaque, &theirs.opaque),
                (&ours.translucent, &theirs.translucent),
            ] {
                let bytes = bytemuck::cast_slice::<_, u8>;
                assert!(
                    bytes(&a.vertices) == bytes(&b.vertices),
                    "section {section}"
                );
                drawn += a.vertices.len();
            }
        }
        assert!(drawn > 0);
    }

    #[test]
    fn a_change_while_meshing_only_throws_away_its_own_section() {
        let eye = [8.0, 70.0, 8.0];
        let mut world = flat();
        // A tower up through sections 3 and 4.
        for y in 50..75 {
            world.set_block([8, y, 8], BlockId::Stone).unwrap();
        }
        mesh_everything(&mut world, eye);
        // Both sections change, and a job for them is made.
        let pos = [0, 0, 0];
        world.store.set_block([4, 55, 4], BlockId::Stone);
        world.store.set_block([4, 72, 4], BlockId::Stone);
        let dirty = world.store.dirty_sections(pos);
        let sections = world.residency.to_mesh(pos, dirty);
        assert_eq!(sections, 1 << 3 | 1 << 4);
        world.store.clear_dirty(pos);
        world.residency.submitted(pos, sections, dirty);
        let job = MeshJob {
            pos,
            versions: world.store.versions(pos).unwrap(),
            sections,
            input: world.store.mesh_input(pos, sections).unwrap(),
        };
        // The lower one changes again before it's done. (A change in the upper one would cast
        // a shadow on the lower.)
        world.store.set_block([5, 52, 5], BlockId::Stone);
        world.mesh_scheduler.submit(job);
        let mut updates = Vec::new();
        while updates.is_empty() {
            updates = world.update_meshes(pos);
        }
        let sections: Vec<_> = updates.iter().map(|u| u.pos).collect();
        assert!(sections.contains(&[0, 4, 0]), "{sections:?}");
        assert!(!sections.contains(&[0, 3, 0]), "{sections:?}");
    }

    /// What meshing again after one block changes costs: the copy made on the main thread, and
    /// the worker's share. Run it with
    /// `cargo test --release remeshing_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn remeshing_cost() {
        let generator = worldgen::fill::ChunkGenerator::new(42);
        let near = (0..9).map(|i| (i % 3 - 1, i / 3 - 1));
        let world = World::with_chunks(near.map(|(x, z)| {
            let chunk = terrain::chunk_from_terrain(&generator.generate(x, z));
            ([x, 0, z], chunk)
        }));
        let time = |sections: crate::meshing::SectionMask| {
            let (mut copying, mut meshing) = (0.0, 0.0);
            for _ in 0..50 {
                let start = std::time::Instant::now();
                let input = world.store.mesh_input([0, 0, 0], sections).unwrap();
                copying += start.elapsed().as_secs_f64() * 1e3 / 50.0;
                let start = std::time::Instant::now();
                std::hint::black_box(crate::meshing::mesh_sections(&input, sections));
                meshing += start.elapsed().as_secs_f64() * 1e3 / 50.0;
            }
            println!("{sections:#b}: copying {copying:.3} ms, meshing {meshing:.3} ms");
        };
        time(crate::meshing::ALL_SECTIONS);
        time(1 << 7);
    }

    // ---- cave culling ----

    #[test]
    fn section_at_floors_each_axis() {
        assert_eq!(section_at([-0.5, 31.9, 16.0]), [-1, 1, 1]);
        assert_eq!(section_at([3.0, -2.0, 3.0]), [0, -1, 0]);
    }

    #[test]
    fn a_sealed_cave_is_only_meshed_once_it_is_dug_into() {
        // Flat stone to y 49, with a sealed cave in section 1.
        let mut world = flat();
        for z in 4..12 {
            for y in 20..28 {
                for x in 4..12 {
                    world.set_block([x, y, z], BlockId::Air).unwrap();
                }
            }
        }
        let eye = [8.0, 70.0, 8.0]; // section 4, over the ground
        mesh_everything(&mut world, eye);
        // Only the ground's top shows: its faces are in section 3 (y 48 to 63).
        assert_eq!(drawn(&world), vec![[0, 3, 0]]);

        // A shaft from the surface down into the cave opens it to the camera.
        for y in 27..50 {
            world.set_block([8, y, 8], BlockId::Air).unwrap();
        }
        mesh_everything(&mut world, eye);
        assert_eq!(drawn(&world), vec![[0, 1, 0], [0, 2, 0], [0, 3, 0]]);
    }

    #[test]
    fn standing_in_a_sealed_cave_shows_the_cave() {
        let mut world = flat();
        for z in 4..12 {
            for y in 20..28 {
                for x in 4..12 {
                    world.set_block([x, y, z], BlockId::Air).unwrap();
                }
            }
        }
        mesh_everything(&mut world, [8.0, 22.0, 8.0]);
        // The cave's own section, and the ones around it (whose faces could show).
        let drawn = drawn(&world);
        assert!(drawn.contains(&[0, 1, 0]));
        assert!(!drawn.contains(&[0, 3, 0]), "the surface is out of sight");
    }

    #[test]
    fn below_the_world_or_inside_rock_everything_is_drawn() {
        let sealed = || {
            let mut world = flat();
            for z in 4..12 {
                for y in 20..28 {
                    for x in 4..12 {
                        world.set_block([x, y, z], BlockId::Air).unwrap();
                    }
                }
            }
            world
        };
        let everything = vec![[0, 0, 0], [0, 1, 0], [0, 2, 0], [0, 3, 0]];
        // Under the world.
        let mut world = sealed();
        mesh_everything(&mut world, [8.0, -20.0, 8.0]);
        assert_eq!(drawn(&world), everything);
        // Inside the rock, between the cave and the surface.
        let mut world = sealed();
        mesh_everything(&mut world, [8.5, 40.5, 8.5]);
        assert_eq!(drawn(&world), everything);
        // Back up in the air, culling is on again: the cave goes once the camera has
        // moved on far enough.
        for step in 0..=crate::world::residency::KEEP_MOVES {
            mesh_everything(&mut world, [8.0, 70.0 + 16.0 * step as f32, 8.0]);
        }
        assert_eq!(drawn(&world), vec![[0, 3, 0]]);
    }

    // ---- reading and editing ----

    #[test]
    fn chunk_at_floors_negative_positions() {
        // `as i32` alone would truncate -0.5 to chunk 0; it belongs to chunk -1.
        assert_eq!(
            chunk_at([-0.5, 100.0, -(CHUNK_Z as f32) - 0.5]),
            [-1, 0, -2]
        );
        assert_eq!(
            chunk_at([CHUNK_X as f32, 100.0, 0.0]),
            [1, 0, 0],
            "a chunk's lower edge is inside it"
        );
    }

    #[test]
    fn set_block_edits_and_reports_unloaded_space() {
        let mut w = flat();
        assert_eq!(w.set_block([3, 49, 3], BlockId::DIRT), Ok(()));
        assert_eq!(w.block([3, 49, 3]), Some(BlockId::DIRT));
        assert_eq!(
            w.set_block([100, 49, 3], BlockId::DIRT),
            Err(EditError::NotLoaded)
        );
        assert_eq!(w.block([100, 49, 3]), None);
        assert!(w.is_loaded([15, 0, 15]) && !w.is_loaded([16, 0, 15]));
    }

    #[test]
    fn a_plant_in_water_holds_the_water_until_replaced() {
        let mut w = flat();
        let at = [3, 50, 3];
        w.set_block(at, BlockId::TallGrass).unwrap();
        assert_eq!(w.fluid(at), None);
        assert_eq!(w.set_fluid(at, Some(Fluid::Salt)), Ok(()));
        assert_eq!(w.block(at), Some(BlockId::TallGrass), "the plant stays");
        assert_eq!(w.fluid(at), Some(Fluid::Salt));
        w.set_block(at, BlockId::Pinecone).unwrap();
        assert_eq!(w.fluid(at), None, "set_block replaces the whole cell");
    }

    #[test]
    fn removing_a_waterlogged_block_leaves_its_water() {
        let mut w = flat();
        let at = [3, 50, 3];
        w.set_block(at, BlockId::TallGrass).unwrap();
        w.set_fluid(at, Some(Fluid::Fresh)).unwrap();
        assert_eq!(w.remove_block(at), Ok(()));
        assert_eq!(w.block(at), Some(BlockId::Water(Fluid::Fresh)));
        // A block holding no water leaves air.
        assert_eq!(w.remove_block([3, 49, 3]), Ok(()));
        assert_eq!(w.block([3, 49, 3]), Some(BlockId::Air));
        assert_eq!(w.remove_block([100, 49, 3]), Err(EditError::NotLoaded));
    }

    #[test]
    fn breaking_snow_takes_a_layer_and_gives_back_what_it_buried() {
        let mut w = flat();
        let at = [3, 50, 3];
        w.set_block(at, BlockId::SnowLayers(2)).unwrap();
        w.store.bury(
            at,
            Buried {
                block: BlockId::TallGrass,
                fluid: None,
                above: None,
            },
        );
        assert_eq!(w.remove_block(at), Ok(()));
        assert_eq!(w.block(at), Some(BlockId::SnowLayers(1)));
        assert_eq!(w.remove_block(at), Ok(()));
        assert_eq!(w.block(at), Some(BlockId::TallGrass));
    }

    #[test]
    #[ignore = "a measurement, not a check: run it in release with --nocapture"]
    fn weather_cost() {
        // Seed 42: cold land with snowy winters round the stone circles.
        let eye = [-7864.0, 140.0, -7864.0];
        let mut world = World::new(42, eye, None);
        let start = std::time::Instant::now();
        while loaded(&world) < 21 * 21 || start.elapsed().as_secs() < 8 {
            world.update(eye);
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        // The first hour it's snowing hard enough there.
        let mut calendar = Calendar::new(60);
        let column = world.climate_at(-7864, -7864).unwrap();
        let cold_and_snowing = |calendar: &Calendar| {
            world.weather.precipitation(&column, 70, -7864, calendar) == Precipitation::Snow
                && world.weather.temperature(&column, 70, -7864, calendar) < -2.0
        };
        let mut hours = 0;
        while !cold_and_snowing(&calendar) && hours < 24 * 96 * 3 {
            calendar.step(60 * 60 / 1000 * 1000);
            hours += 1;
        }
        println!("snow after {hours} steps: {}", cold_and_snowing(&calendar));
        let (mut worst, mut total) = (0.0f64, 0.0);
        const TICKS: u32 = 2400;
        for _ in 0..TICKS {
            let tick = std::time::Instant::now();
            world.tick_weather(eye, &calendar);
            let ms = tick.elapsed().as_secs_f64() * 1000.0;
            (worst, total) = (worst.max(ms), total + ms);
            world.update(eye);
        }
        let changed: usize = world
            .store
            .changed_chunks()
            .filter_map(|pos| world.store.changes(pos, Vec::new()))
            .map(|c| c.cells.len())
            .sum();
        println!(
            "mean {:.3} ms, worst {worst:.3} ms a tick; {changed} cells changed",
            total / f64::from(TICKS)
        );
    }

    #[test]
    fn breaking_either_half_of_a_tall_plant_takes_both() {
        use worldgen::plants::{Half, TallPlant};
        let lower = BlockId::TallPlant(TallPlant::Lilac, Half::Lower);
        let upper = BlockId::TallPlant(TallPlant::Lilac, Half::Upper);
        let mut w = flat();
        for (broken, other) in [([3, 50, 3], [3, 51, 3]), ([3, 51, 3], [3, 50, 3])] {
            w.set_block([3, 50, 3], lower).unwrap();
            w.set_block([3, 51, 3], upper).unwrap();
            assert_eq!(w.remove_block(broken), Ok(()));
            assert_eq!(w.block(broken), Some(BlockId::Air));
            assert_eq!(
                w.block(other),
                Some(BlockId::Air),
                "its other half goes too"
            );
        }
        // A half that's held water leaves it.
        w.set_block([3, 50, 3], lower).unwrap();
        w.set_block([3, 51, 3], upper).unwrap();
        w.set_fluid([3, 50, 3], Some(Fluid::Fresh)).unwrap();
        w.remove_block([3, 51, 3]).unwrap();
        assert_eq!(w.block([3, 50, 3]), Some(BlockId::Water(Fluid::Fresh)));
    }

    #[test]
    fn replacing_half_a_tall_plant_leaves_other_blocks_alone() {
        use worldgen::plants::{Half, TallPlant};
        let mut w = flat();
        // An upper half with no lower half under it: replacing it touches the stone below.
        w.set_block([3, 50, 3], BlockId::TallPlant(TallPlant::Rose, Half::Upper))
            .unwrap();
        w.set_block([3, 50, 3], BlockId::DIRT).unwrap();
        assert_eq!(w.block([3, 49, 3]), Some(BlockId::Stone));
        // Nor does a lower half whose upper half is some other plant's.
        w.set_block([5, 50, 5], BlockId::TallPlant(TallPlant::Rose, Half::Lower))
            .unwrap();
        w.set_block(
            [5, 51, 5],
            BlockId::TallPlant(TallPlant::Lilac, Half::Upper),
        )
        .unwrap();
        w.remove_block([5, 50, 5]).unwrap();
        assert_eq!(
            w.block([5, 51, 5]),
            Some(BlockId::TallPlant(TallPlant::Lilac, Half::Upper))
        );
        // Setting a half to itself changes nothing.
        w.set_block([7, 50, 7], BlockId::TallPlant(TallPlant::Rose, Half::Lower))
            .unwrap();
        w.set_block([7, 51, 7], BlockId::TallPlant(TallPlant::Rose, Half::Upper))
            .unwrap();
        w.set_block([7, 50, 7], BlockId::TallPlant(TallPlant::Rose, Half::Lower))
            .unwrap();
        assert_eq!(
            w.block([7, 51, 7]),
            Some(BlockId::TallPlant(TallPlant::Rose, Half::Upper))
        );
    }

    #[test]
    fn water_goes_into_air_but_not_into_stone() {
        let mut w = flat();
        assert_eq!(w.set_fluid([3, 60, 3], Some(Fluid::Spring)), Ok(()));
        assert_eq!(w.block([3, 60, 3]), Some(BlockId::Water(Fluid::Spring)));
        assert_eq!(
            w.set_fluid([3, 10, 3], Some(Fluid::Fresh)),
            Err(EditError::CantHoldFluid)
        );
        assert_eq!(w.block([3, 10, 3]), Some(BlockId::Stone));
        assert_eq!(
            w.set_fluid([100, 60, 3], Some(Fluid::Fresh)),
            Err(EditError::NotLoaded)
        );
        assert_eq!(w.fluid([100, 60, 3]), None);
    }

    #[test]
    fn top_block_y_finds_the_highest_block_that_isnt_air() {
        let mut w = flat();
        assert_eq!(w.top_block_y(4, 4), Some(49));
        w.set_block([4, 60, 4], BlockId::Water(Fluid::Fresh))
            .unwrap();
        assert_eq!(w.top_block_y(4, 4), Some(60), "water counts");
        assert_eq!(w.top_block_y(40, 4), None, "not loaded");
    }

    #[test]
    fn blocks_in_radius_is_a_sphere_of_loaded_blocks() {
        let w = flat();
        let around: Vec<_> = w.blocks_in_radius([5, 49, 5], 1).collect();
        assert_eq!(around.len(), 7, "the centre and its six neighbours");
        assert!(around.contains(&([5, 50, 5], BlockId::Air)));
        assert!(around.contains(&([5, 48, 5], BlockId::Stone)));
        // A radius-2 sphere has 33 cells; at the chunk's edge only the loaded ones come.
        assert_eq!(w.blocks_in_radius([8, 49, 8], 2).count(), 33);
        assert!(w.blocks_in_radius([15, 49, 8], 2).count() < 33);
    }

    #[test]
    fn climate_comes_from_the_column() {
        let w = flat();
        assert_eq!(w.climate_at(3, 3), Some(ColumnClimate::MILD));
        assert_eq!(w.climate_at(-1, 3), None);
    }

    #[test]
    fn forest_type_is_the_same_across_a_chunk_and_needs_no_loading() {
        let w = flat();
        // Columns 0 and 15 share chunk 0; the generator is asked by chunk, not column.
        assert_eq!(w.forest_type_at(0, 0), w.forest_type_at(15, 15));
        let generator = w.gen_scheduler.generator();
        assert_eq!(
            w.forest_type_at(-1, 40),
            generator.forest_type(-1, 2),
            "not loaded"
        );
    }

    #[test]
    fn stats_count_loaded_chunks_and_waiting_meshes() {
        let mut w = flat();
        let stats = w.stats();
        assert_eq!(stats.loaded, 1);
        assert_eq!((stats.generating, stats.lighting, stats.meshing), (0, 0, 0));

        w.store.take_dirty();
        w.set_block([3, 49, 3], BlockId::DIRT).unwrap();
        assert!(w.stats().waiting_to_mesh >= 1, "an edit queues a remesh");
    }

    #[test]
    fn a_ray_straight_down_hits_the_top_face() {
        let w = flat();
        let hit = w.raycast([8.5, 52.5, 8.5], [0.0, -1.0, 0.0], 6.0).unwrap();
        assert_eq!((hit.block, hit.normal), ([8, 49, 8], [0, 1, 0]));
        assert!(
            w.raycast([8.5, 60.5, 8.5], [0.0, -1.0, 0.0], 6.0).is_none(),
            "out of reach"
        );
    }

    #[test]
    fn a_ray_passes_through_water_to_what_is_under_it() {
        let mut w = flat();
        for y in 50..=52 {
            w.set_block([8, y, 8], BlockId::Water(Fluid::Fresh))
                .unwrap();
        }
        let hit = w.raycast([8.5, 53.5, 8.5], [0.0, -1.0, 0.0], 6.0).unwrap();
        assert_eq!(hit.block, [8, 49, 8], "the seabed, not the water");
        // A plant standing in water is hit.
        w.set_block([8, 50, 8], BlockId::TallGrass).unwrap();
        w.set_fluid([8, 50, 8], Some(Fluid::Fresh)).unwrap();
        let hit = w.raycast([8.5, 53.5, 8.5], [0.0, -1.0, 0.0], 6.0).unwrap();
        assert_eq!(hit.block, [8, 50, 8]);
    }

    // ---- chunk loading ----

    #[test]
    fn the_first_frame_asks_for_the_nearest_chunks() {
        let mut w = World::new(42, [0.0; 3], None); // only [0, 0, 0] is loaded
        w.update_loaded_chunks([0, 0, 0]);
        // Nothing arrives in the same frame: generation is on worker threads.
        assert_eq!(loaded(&w), 1);
        assert_eq!(w.gen_scheduler.in_flight_count(), MAX_GEN_IN_FLIGHT);
        for pos in [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]] {
            assert!(
                w.gen_scheduler.is_in_flight(pos),
                "neighbour {pos:?} asked for first"
            );
        }
        assert!(
            !w.gen_scheduler.is_in_flight([LOAD_RADIUS, 0, 0]),
            "far chunks wait their turn"
        );
        assert!(!w.gen_scheduler.is_in_flight([0, 0, 0]), "already loaded");
    }

    #[test]
    fn finished_chunks_are_inserted_a_few_per_frame() {
        let mut w = World::new(42, [0.0; 3], None);
        w.update_loaded_chunks([0, 0, 0]);
        // Give the workers time to finish everything they were given.
        let start = std::time::Instant::now();
        while w.gen_scheduler.in_flight_count() > 0 {
            w.update_loaded_chunks([0, 0, 0]);
            assert!(start.elapsed() < std::time::Duration::from_secs(60));
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(loaded(&w) > 1, "finished chunks get inserted");
        assert!(w.store.contains([1, 0, 0]));
    }

    #[test]
    fn loads_a_square_around_the_focus() {
        let mut w = World::new(42, [0.0; 3], None);
        settle(&mut w, [0, 0, 0]);
        assert_eq!(loaded(&w), (LOAD_SIDE * LOAD_SIDE) as usize);
        assert!(
            w.store.contains([LOAD_RADIUS, 0, -LOAD_RADIUS]),
            "corners are in"
        );
        assert!(!w.store.contains([LOAD_RADIUS + 1, 0, 0]));
    }

    #[test]
    fn far_chunks_are_unloaded() {
        let mut w = World::new(42, [0.0; 3], None);
        settle(&mut w, [0, 0, 0]);
        // Far enough that even the nearest old column (x = LOAD_RADIUS) is beyond the
        // unload radius, so only the new square is left.
        let far = [LOAD_RADIUS + UNLOAD_RADIUS + 1, 0, 0];
        settle(&mut w, far);
        assert!(!w.store.contains([0, 0, 0]));
        assert!(
            !w.store.contains([LOAD_RADIUS, 0, 0]),
            "the nearest old column is gone too"
        );
        assert_eq!(loaded(&w), (LOAD_SIDE * LOAD_SIDE) as usize);
    }

    #[test]
    fn chunks_just_outside_the_load_radius_stay_loaded() {
        let mut w = World::new(42, [0.0; 3], None);
        settle(&mut w, [0, 0, 0]);
        settle(&mut w, [1, 0, 0]);
        // The x = -LOAD_RADIUS column is now one past the load radius, but inside
        // the unload radius: still loaded, next to the newly loaded square.
        assert!(w.store.contains([-LOAD_RADIUS, 0, 0]));
        assert_eq!(loaded(&w), ((LOAD_SIDE + 1) * LOAD_SIDE) as usize);
    }

    #[test]
    fn update_takes_a_point_in_blocks() {
        // The same as settling around its chunk: a smoke test that update runs.
        let mut w = World::new(42, [0.0; 3], None);
        w.update(over([3, 0, -2]));
        assert!(
            w.gen_scheduler.is_in_flight([3, 0, -2]),
            "loading starts around its chunk"
        );
    }
}
