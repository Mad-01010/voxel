//! Game-side world storage: owns the chunks and their light, and tracks which need
//! re-meshing and relighting. Knows nothing about wgpu or the renderer.

pub mod chunk;
pub mod generation;
pub mod light;
pub mod light_scheduler;
pub mod raycast;
pub mod calendar;
pub mod daylight;
pub mod snapshot;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[cfg(test)]
use crate::world::light::{DIRS, spread};
use crate::{
    world::chunk::{BlockId, CHUNK_X, CHUNK_Y, CHUNK_Z, Chunk, ChunkPos},
    world::light::{Channel, ChunkLight, LightGrid, MAX_LIGHT, chunks_affected_by, relight_cell},
    world::light_scheduler::{ChunkSnapshot, LightJob, LightResult, neighbour_index},
    meshing::mesh_input::MeshInput,
};
use worldgen::fill::{ChunkGenerator, TerrainBlock, TerrainChunk};

/// Every loaded chunk, with its light, and the bookkeeping that says which chunks
/// need work.
///
/// The bookkeeping is the point of this type. Chunks are *dirty* when their mesh is
/// out of date, and *unlit* when they're waiting for their first relight. The game
/// reads those sets to decide what to mesh and light next, and the world keeps them
/// right as chunks are inserted, removed and edited.
pub struct World {
    /// The blocks of every loaded chunk. Shared, so a relight job can hold a chunk
    /// without copying it: an edit copies it first only if a job is holding it
    /// (`Arc::make_mut`).
    chunks: HashMap<ChunkPos, Arc<Chunk>>,
    /// Block and sky light per chunk, shared in the same way. A chunk has an entry here
    /// exactly when it has one in `chunks`.
    lights: HashMap<ChunkPos, Arc<ChunkLight>>,
    /// Chunks whose mesh is out of date.
    dirty: HashSet<ChunkPos>,
    /// Chunks that have been inserted but not yet handed to a relight job.
    unlit: HashSet<ChunkPos>,
    /// Bumped every time a chunk's mesh inputs change, so a finished mesh job
    /// can tell whether the chunk has changed since it started, and be discarded
    /// if it has.
    versions: HashMap<ChunkPos, u64>,
    /// The next version number to hand out. Shared by all chunks, so versions are
    /// unique across the world, not just per chunk.
    next_version: u64,
}

// ---- coordinates ----

/// Splits a world position into (chunk position, local position inside that chunk).
/// Euclidean division, so negative coordinates land in the right chunk.
///
/// * `p`: The position, in world coordinates.
///
/// Returns the chunk the position is in, and its offset inside that chunk, from 0 up
/// to (but not including) the chunk size on each axis.
pub fn split_world_pos(p: [i32; 3]) -> (ChunkPos, [usize; 3]) {
    let size = [CHUNK_X as i32, CHUNK_Y as i32, CHUNK_Z as i32];
    let mut chunk = [0; 3];
    let mut local = [0usize; 3];
    for i in 0..3 {
        chunk[i] = p[i].div_euclid(size[i]);
        local[i] = p[i].rem_euclid(size[i]) as usize;
    }
    (chunk, local)
}

// ---- generation ----

/// The engine block for a worldgen block.
///
/// * `block`: What worldgen put in the cell.
fn block_from_terrain(block: TerrainBlock) -> BlockId {
    match block {
        TerrainBlock::Air => BlockId::Air,
        TerrainBlock::Stone => BlockId::Stone,
        TerrainBlock::Dirt => BlockId::Dirt,
        TerrainBlock::Grass => BlockId::Grass,
        TerrainBlock::Sand => BlockId::Sand,
        TerrainBlock::Gravel => BlockId::Gravel,
        TerrainBlock::Water => BlockId::Water,
        TerrainBlock::Snow => BlockId::Snow,
        TerrainBlock::Ice => BlockId::Ice,
        TerrainBlock::YellowSand => BlockId::YellowSand,
        TerrainBlock::RedSand => BlockId::RedSand,
        TerrainBlock::BrownSand => BlockId::BrownSand,
        TerrainBlock::WhiteSand => BlockId::WhiteSand,
        TerrainBlock::PinkSand => BlockId::PinkSand,
        TerrainBlock::BlackSand => BlockId::BlackSand,
        TerrainBlock::GreenSand => BlockId::GreenSand,
        TerrainBlock::YellowSandstone => BlockId::YellowSandstone,
        TerrainBlock::RedSandstone => BlockId::RedSandstone,
        TerrainBlock::BrownSandstone => BlockId::BrownSandstone,
        TerrainBlock::WhiteSandstone => BlockId::WhiteSandstone,
        TerrainBlock::PinkSandstone => BlockId::PinkSandstone,
        TerrainBlock::BlackSandstone => BlockId::BlackSandstone,
        TerrainBlock::GreenSandstone => BlockId::GreenSandstone,
        TerrainBlock::Mud => BlockId::Mud,
        TerrainBlock::DryMud => BlockId::DryMud,
        TerrainBlock::SaltedEarth => BlockId::SaltedEarth,
        TerrainBlock::Rock(rock, form) => BlockId::Rock(rock, form),
        TerrainBlock::BituminousCoal => BlockId::BituminousCoal,
        TerrainBlock::Lignite => BlockId::Lignite,
        TerrainBlock::Calcite(spike) => BlockId::Calcite(spike),
        TerrainBlock::Icicle(spike) => BlockId::Icicle(spike),
        TerrainBlock::Wood(wood, part) => BlockId::Wood(wood, part),
        TerrainBlock::FallenLeaves(wood, layers) => BlockId::FallenLeaves(wood, layers),
        TerrainBlock::Stick(shape) => BlockId::Stick(shape),
        TerrainBlock::Pinecone => BlockId::Pinecone,
        TerrainBlock::ShortGrass(species, height) => BlockId::ShortGrass(species, height),
        TerrainBlock::Plant(plant) => BlockId::Plant(plant),
    }
}

/// Copies worldgen's chunk into an engine chunk: its blocks, and each column's
/// climate. Both lay blocks out x fastest, then y, then z, so this walks both in
/// memory order.
///
/// * `terrain`: The generated chunk.
pub(crate) fn chunk_from_terrain(terrain: &TerrainChunk) -> Chunk {
    let mut chunk = Chunk::new();
    for z in 0..CHUNK_Z {
        for y in 0..CHUNK_Y {
            for x in 0..CHUNK_X {
                chunk.set(x, y, z, block_from_terrain(terrain.get(x, y, z)));
            }
        }
        for x in 0..CHUNK_X {
            chunk.set_climate(x, z, terrain.climate(x, z));
        }
    }
    chunk
}

/// Generates one chunk of terrain with the TFC-style world generator.
///
/// The world is one chunk tall, so only chunks at y = 0 have terrain; any other
/// height comes back as all air. Local y 0 is TFC's y = -64 (`worldgen::fill::MIN_Y`),
/// so TFC's sea level of 63 is engine y = 127.
///
/// * `generator`: The world's generator, shared between threads.
/// * `pos`: The chunk to generate.
///
/// Returns the chunk's blocks. Its light isn't computed here: a new chunk starts dark
/// and is lit by a relight after it's inserted.
pub fn generate_chunk(generator: &ChunkGenerator, pos: ChunkPos) -> Chunk {
    if pos[1] != 0 {
        return Chunk::new();
    }
    chunk_from_terrain(&generator.generate(pos[0], pos[2]))
}

// ---- test terrain ----
//
// The old hand-made terrain, kept for the lighting tests: they need fixed shapes (a
// dark tunnel, a lit shaft, a shaded overhang) that don't change with worldgen.

/// Deterministic per-column decision, from world coordinates only, so every chunk
/// agrees about it and regeneration gives the same lamps.
///
/// * `world_x`, `world_z`: The column, in world coordinates.
///
/// Returns whether this column gets a lamp on its surface.
#[cfg(test)]
fn is_lamp_column(world_x: i32, world_z: i32) -> bool {
    // One guaranteed lamp on a chunk border (x = 15 | 16) near spawn.
    if (world_x, world_z) == (15, 8) {
        return true;
    }
    let h = (world_x as u32).wrapping_mul(73856093) ^ (world_z as u32).wrapping_mul(19349663);
    h.is_multiple_of(97) // roughly 1 column in 97: about 2 or 3 lamps per chunk
}

/// The terrain's average height, in blocks.
#[cfg(test)]
const BASE_HEIGHT: f32 = 64.0;
/// Height of the test overhang's slab: above the tallest terrain (about 81).
#[cfg(test)]
const SLAB_Y: usize = 96;

/// Test-only terrain from world coordinates: a sine/cosine heightmap with
/// grass on top, dirt below it, stone deeper, and the occasional lamp on the surface.
///
/// For testing sky light, every chunk also gets the same three features (by local
/// coordinates, so they repeat across the grid):
///  - a tunnel running along x through the terrain, which is dark inside,
///  - a skylight shaft from the tunnel up to open air, where sky light pours in,
///  - a stone slab on a pillar: an overhang with a shaded pocket under it.
///
/// * `_seed`: The world seed. Not used yet: the terrain is a fixed formula.
/// * `pos`: The chunk to generate.
///
/// Returns the chunk's blocks. Its light isn't computed here: a new chunk starts dark
/// and is lit by a relight after it's inserted.
#[cfg(test)]
pub fn test_chunk(_seed: u64, pos: ChunkPos) -> Chunk {
    let mut chunk = Chunk::new();
    for z in 0..CHUNK_Z {
        for x in 0..CHUNK_X {
            let world_x = pos[0] * CHUNK_X as i32 + x as i32;
            let world_z = pos[2] * CHUNK_Z as i32 + z as i32;
            let height = (BASE_HEIGHT
                + 8.0 * (world_x as f32 * 0.05).sin()
                + 6.0 * (world_z as f32 * 0.04).cos()
                + 3.0 * ((world_x + world_z) as f32 * 0.13).sin()) as i32;
            for y in 0..CHUNK_Y {
                let wy = pos[1] * CHUNK_Y as i32 + y as i32;
                let depth = height - 1 - wy; // 0 = the surface block
                let block = match depth {
                    i32::MIN..=-1 => continue, // above the surface: air
                    0 => BlockId::Grass,
                    1..=3 => BlockId::Dirt,
                    _ => BlockId::Stone,
                };
                chunk.set(x, y, z, block);
            }

            // Tunnel: 3 high, 4 wide, running the full width of the chunk along x.
            if (6..=9).contains(&z) {
                for y in 3..=5 {
                    chunk.set(x, y, z, BlockId::Air);
                }
            }
            // Skylight shaft: from the tunnel's roof straight up to the top.
            if (12..=13).contains(&x) && (7..=8).contains(&z) {
                for y in 3..CHUNK_Y {
                    chunk.set(x, y, z, BlockId::Air);
                }
            }

            // A lamp on top of the surface block, if this column has one AND that
            // height falls inside this chunk (it won't for the chunks above/below).
            // Not over a carved-out column, where there's nothing to stand on.
            if is_lamp_column(world_x, world_z) {
                let lamp_y = height - pos[1] * CHUNK_Y as i32; // local y of the air cell
                if (1..CHUNK_Y as i32).contains(&lamp_y)
                    && chunk.get(x, lamp_y as usize - 1, z) != Some(BlockId::Air)
                {
                    chunk.set(x, lamp_y as usize, z, BlockId::Lamp);
                }
            }
        }
    }

    // The overhang: an 8x8 slab at y = 13, held up by a pillar at one corner.
    // Added last so it overwrites whatever terrain is there.
    for z in 2..=9 {
        for x in 2..=9 {
            chunk.set(x, SLAB_Y, z, BlockId::Stone);
        }
    }
    for y in 0..=SLAB_Y {
        chunk.set(2, y, 2, BlockId::Stone);
    }
    chunk
}

// ---- lighting over the whole world ----

/// The flood fill's view of the world. Unloaded space is opaque and dark, so light
/// never tries to enter a chunk that doesn't exist.
///
/// The setters panic if asked to write into an unloaded chunk. That can't happen
/// through the flood fill, which never writes into opaque cells, and unloaded space
/// is opaque.
impl LightGrid for World {
    fn is_opaque(&self, pos: [i32; 3]) -> bool {
        let (chunk_pos, [x, y, z]) = split_world_pos(pos);
        match self.chunks.get(&chunk_pos) {
            Some(chunk) => chunk.get(x, y, z).is_none_or(|b| b.is_opaque()),
            None => true,
        }
    }
    fn dims_sky(&self, pos: [i32; 3]) -> bool {
        let (chunk_pos, [x, y, z]) = split_world_pos(pos);
        self.chunks
            .get(&chunk_pos)
            .and_then(|chunk| chunk.get(x, y, z))
            .is_some_and(|b| b.dims_sky())
    }

    fn block_light(&self, pos: [i32; 3]) -> u8 {
        let (chunk_pos, [x, y, z]) = split_world_pos(pos);
        self.lights
            .get(&chunk_pos)
            .and_then(|l| l.get(x, y, z))
            .unwrap_or(0)
    }

    fn set_block_light(&mut self, pos: [i32; 3], level: u8) {
        let (chunk_pos, [x, y, z]) = split_world_pos(pos);
        let light = self
            .lights
            .get_mut(&chunk_pos)
            .expect("set_block_light in an unloaded chunk: spread should have stopped at it");
        Arc::make_mut(light).set(x, y, z, level);
    }

    fn sky_light(&self, pos: [i32; 3]) -> u8 {
        let (chunk_pos, [x, y, z]) = split_world_pos(pos);
        self.lights
            .get(&chunk_pos)
            .and_then(|l| l.get_sky(x, y, z))
            .unwrap_or(0)
    }

    fn set_sky_light(&mut self, pos: [i32; 3], level: u8) {
        let (chunk_pos, [x, y, z]) = split_world_pos(pos);
        let light = self
            .lights
            .get_mut(&chunk_pos)
            .expect("set_sky_light in an unloaded chunk: spread should have stopped at it");
        Arc::make_mut(light).set_sky(x, y, z, level);
    }
}

/// For one axis and a neighbour offset `d` (-1, 0 or +1): the first padded coordinate
/// that neighbour covers, the first local coordinate to read from it, and how many cells.
///
/// Used to copy a chunk and its one-cell border slab by slab.
///
/// * `d`: Which neighbour along this axis: -1 before, 0 the chunk itself, +1 after.
/// * `size`: The chunk's size along this axis.
///
/// Returns (first padded coordinate, first local coordinate in that neighbour, cell
/// count). A neighbour contributes a single layer, and the chunk itself contributes
/// all of its cells.
fn overlap(d: i32, size: usize) -> (isize, usize, usize) {
    match d {
        -1 => (-1, size - 1, 1), // our -1 border cell is the neighbour's last cell
        0 => (0, 0, size),       // our own chunk
        _ => (size as isize, 0, 1), // our +1 border cell is the neighbour's first cell
    }
}

/// Up to `limit` positions from `set` accepted by `include`, nearest to `near` first.
/// Ties break on position, so the order is deterministic.
///
/// Doesn't sort the whole set: it picks out the `limit` nearest in linear time, then
/// sorts only those.
///
/// * `set`: The chunks to choose from.
/// * `near`: The chunk to measure distance from.
/// * `limit`: The most positions to return.
/// * `include`: Called for each chunk; those it rejects are skipped.
///
/// Returns the chosen positions, nearest first.
fn nearest_in(
    set: &HashSet<ChunkPos>,
    near: ChunkPos,
    limit: usize,
    mut include: impl FnMut(ChunkPos) -> bool,
) -> Vec<ChunkPos> {
    let dist2 = |p: ChunkPos| -> i64 {
        let d = |i: usize| p[i] as i64 - near[i] as i64;
        d(0) * d(0) + d(1) * d(1) + d(2) * d(2)
    };

    let mut candidates: Vec<(i64, ChunkPos)> = set
        .iter()
        .copied()
        .filter(|&p| include(p))
        .map(|p| (dist2(p), p))
        .collect();

    if candidates.len() > limit {
        // Linear-time partition: the `limit` smallest end up in front.
        candidates.select_nth_unstable(limit);
        candidates.truncate(limit);
    }
    candidates.sort_unstable();

    candidates.into_iter().map(|(_, p)| p).collect()
}

impl World {
    // ---- construction and versioning ----

    /// Creates a world with no chunks.
    pub fn new() -> Self {
        Self {
            chunks: HashMap::new(),
            lights: HashMap::new(),
            dirty: HashSet::new(),
            unlit: HashSet::new(),
            versions: HashMap::new(),
            next_version: 1,
        }
    }

    /// Hands out the next version number. Never repeats.
    fn next_version(&mut self) -> u64 {
        let version = self.next_version;
        self.next_version += 1;
        version
    }

    /// The block at a WORLD position, or None if that chunk isn't loaded.
    ///
    /// * `world_pos`: The position, in world coordinates.
    pub fn block(&self, world_pos: [i32; 3]) -> Option<BlockId> {
        let (chunk_pos, [x, y, z]) = split_world_pos(world_pos);
        self.chunks.get(&chunk_pos)?.get(x, y, z)
    }

    /// Queues a chunk for re-meshing and bumps its version, so any mesh job already
    /// in flight for it is discarded as stale when it finishes.
    ///
    /// * `pos`: The chunk whose mesh is out of date.
    fn mark_dirty(&mut self, pos: ChunkPos) {
        let version = self.next_version();
        self.versions.insert(pos, version);
        self.dirty.insert(pos);
    }

    /// Marks every loaded chunk among the 26 around `pos` dirty. A chunk's mesh reads
    /// a one-cell border of its neighbours, so their meshes go stale when `pos` changes.
    ///
    /// * `pos`: The chunk that changed. It isn't marked itself.
    fn mark_neighbours_dirty(&mut self, pos: ChunkPos) {
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if (dx, dy, dz) == (0, 0, 0) {
                        continue;
                    }
                    let n = [pos[0] + dx, pos[1] + dy, pos[2] + dz];
                    if self.chunks.contains_key(&n) {
                        self.mark_dirty(n);
                    }
                }
            }
        }
    }

    /// The version of a chunk's mesh inputs, or None if it isn't loaded.
    ///
    /// A mesh job records this when it starts. If the chunk's version is different
    /// when the job finishes, the mesh is stale.
    ///
    /// * `pos`: The chunk to look up.
    pub fn version(&self, pos: ChunkPos) -> Option<u64> {
        self.versions.get(&pos).copied()
    }

    // ---- chunk storage ----

    /// Adds or replaces a chunk. It starts out dark, dirty and unlit, and its loaded
    /// neighbours are dirtied too, since their border faces change.
    ///
    /// * `pos`: Where the chunk goes.
    /// * `chunk`: The chunk's blocks.
    pub fn insert_chunk(&mut self, pos: ChunkPos, chunk: Chunk) {
        self.chunks.insert(pos, Arc::new(chunk));
        self.lights.insert(pos, Arc::new(ChunkLight::new()));
        self.unlit.insert(pos);
        self.mark_dirty(pos);
        self.mark_neighbours_dirty(pos);
    }

    /// Removes a chunk. Its position stays in the dirty set so the renderer drops the
    /// GPU mesh, and its neighbours re-mesh now that their border faces are exposed.
    /// Does nothing if the chunk isn't loaded.
    ///
    /// Light that this chunk had spread into its neighbours is not taken back.
    ///
    /// * `pos`: The chunk to remove.
    pub fn remove_chunk(&mut self, pos: ChunkPos) {
        if self.chunks.remove(&pos).is_some() {
            self.versions.remove(&pos);
            self.lights.remove(&pos);
            self.unlit.remove(&pos);
            self.dirty.insert(pos);
            self.mark_neighbours_dirty(pos);
        }
    }

    /// A loaded chunk's blocks, or None if it isn't loaded.
    ///
    /// * `pos`: The chunk to look up.
    #[allow(dead_code)]
    pub fn chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        self.chunks.get(&pos).map(Arc::as_ref)
    }

    /// Whether a chunk is loaded.
    ///
    /// * `pos`: The chunk to check.
    pub fn contains(&self, pos: ChunkPos) -> bool {
        self.chunks.contains_key(&pos)
    }

    /// The positions of every loaded chunk, in no particular order.
    pub fn chunk_positions(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.chunks.keys().copied()
    }

    /// Edits one block by WORLD position. Returns false if that chunk isn't loaded.
    /// Fixes the light the edit changed (both channels), then re-meshes every chunk that
    /// reads a changed cell: the edited cell itself, plus anything the light change reached.
    ///
    /// The light is fixed immediately and on the calling thread. The caller must make
    /// sure no relight job is in flight nearby (see `LightScheduler::conflicts`),
    /// or its older snapshot would overwrite the result when it's applied.
    ///
    /// * `world_pos`: The block to change, in world coordinates.
    /// * `block`: What to put there.
    ///
    /// Returns `true` if the chunk is loaded (even if the block was already that, in
    /// which case nothing changes), and `false` if it isn't.
    #[allow(dead_code)]
    pub fn set_block(&mut self, world_pos: [i32; 3], block: BlockId) -> bool {
        let (chunk_pos, [x, y, z]) = split_world_pos(world_pos);

        let Some(chunk) = self.chunks.get_mut(&chunk_pos) else {
            return false;
        };

        // Nothing changed, so nothing needs re-meshing or re-lighting.
        if chunk.get(x, y, z) == Some(block) {
            return true;
        }

        Arc::make_mut(chunk).set(x, y, z, block);

        // An open cell in a chunk's top layer is a sky source (same assumption as
        // relight_region: the chunk reaches the top of the world).
        let sky_emits = if y == CHUNK_Y - 1 && !block.is_opaque() {
            MAX_LIGHT
        } else {
            0
        };

        let mut changed = relight_cell(self, world_pos, Channel::Block, block.emission());
        changed.extend(relight_cell(self, world_pos, Channel::Sky, sky_emits));
        changed.push(world_pos); // the block itself changed even if no light did

        let mut affected: HashSet<ChunkPos> = HashSet::new();
        for p in changed {
            affected.extend(chunks_affected_by(p));
        }
        for p in affected {
            if self.chunks.contains_key(&p) {
                self.mark_dirty(p);
            }
        }
        true
    }

    // ---- dirty tracking ----

    /// Hands back every dirty chunk position and clears the set.
    #[allow(dead_code)]
    pub fn take_dirty(&mut self) -> Vec<ChunkPos> {
        self.dirty.drain().collect()
    }

    /// Up to `limit` dirty chunks accepted by `include`, nearest to `near` first.
    ///
    /// Doesn't clear anything: call [`World::clear_dirty`] for each chunk that's
    /// actually handled.
    ///
    /// * `near`: The chunk to measure distance from, usually the camera's.
    /// * `limit`: The most positions to return.
    /// * `include`: Called for each dirty chunk; those it rejects are skipped.
    pub fn nearest_dirty(
        &self,
        near: ChunkPos,
        limit: usize,
        include: impl FnMut(ChunkPos) -> bool,
    ) -> Vec<ChunkPos> {
        nearest_in(&self.dirty, near, limit, include)
    }

    /// Marks a chunk's mesh as handled (or no longer wanted).
    ///
    /// * `pos`: The chunk to take off the dirty list.
    pub fn clear_dirty(&mut self, pos: ChunkPos) {
        self.dirty.remove(&pos);
    }

    /// How many chunks are waiting to be re-meshed.
    #[allow(dead_code)]
    pub fn dirty_count(&self) -> usize {
        self.dirty.len()
    }

    // ---- unlit tracking ----

    /// Up to `limit` chunks still waiting for a relight job, nearest to `near` first.
    ///
    /// * `near`: The chunk to measure distance from, usually the camera's.
    /// * `limit`: The most positions to return.
    pub fn nearest_unlit(&self, near: ChunkPos, limit: usize) -> Vec<ChunkPos> {
        nearest_in(&self.unlit, near, limit, |_| true)
    }

    /// Marks a chunk's relight as handed off (or no longer wanted).
    ///
    /// * `pos`: The chunk to take off the unlit list.
    pub fn clear_unlit(&mut self, pos: ChunkPos) {
        self.unlit.remove(&pos);
    }

    /// True if any chunk still waiting for a relight is within `radius` chunks of
    /// `pos` on every axis. A mesh reads light from the chunks around it, so it
    /// shouldn't be built until they're lit.
    ///
    /// * `pos`: The chunk about to be meshed.
    /// * `radius`: How many chunks out to look, on each axis.
    pub fn unlit_within(&self, pos: ChunkPos, radius: i32) -> bool {
        self.unlit
            .iter()
            .any(|p| (0..3).all(|i| (p[i] - pos[i]).abs() <= radius))
    }

    // ---- meshing input ----

    /// A copy of this chunk plus a one-cell border of its neighbours, for a meshing job
    /// to own. None if the chunk isn't loaded. Unloaded neighbours read as air and dark.
    ///
    /// Copies slab by slab from the 27 chunks involved, so it costs 27 lookups
    /// rather than one per cell. Also copies each column's climate, the border
    /// included: from the neighbour beside it, or this chunk's own edge column if that
    /// neighbour isn't loaded (so colours don't jump at the edge of the world).
    ///
    /// * `pos`: The chunk to mesh.
    pub fn mesh_input(&self, pos: ChunkPos) -> Option<MeshInput> {
        self.chunks.get(&pos)?;

        let mut input = MeshInput::new();
        input.set_origin([
            pos[0] * CHUNK_X as i32,
            pos[1] * CHUNK_Y as i32,
            pos[2] * CHUNK_Z as i32,
        ]);
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let npos = [pos[0] + dx, pos[1] + dy, pos[2] + dz];
                    let (Some(chunk), Some(light)) =
                        (self.chunks.get(&npos), self.lights.get(&npos))
                    else {
                        continue;
                    };

                    let (x0, sx, nx) = overlap(dx, CHUNK_X);
                    let (y0, sy, ny) = overlap(dy, CHUNK_Y);
                    let (z0, sz, nz) = overlap(dz, CHUNK_Z);

                    for k in 0..nz {
                        for j in 0..ny {
                            for i in 0..nx {
                                let (lx, ly, lz) = (sx + i, sy + j, sz + k);
                                let (px, py, pz) =
                                    (x0 + i as isize, y0 + j as isize, z0 + k as isize);
                                input.set(
                                    px,
                                    py,
                                    pz,
                                    chunk.get(lx, ly, lz).unwrap(),
                                    light.get(lx, ly, lz).unwrap(),
                                );
                                input.set_sky(px, py, pz, light.get_sky(lx, ly, lz).unwrap());
                            }
                        }
                    }
                }
            }
        }

        let own = self.chunks.get(&pos)?;
        for dz in -1..=CHUNK_Z as isize {
            for dx in -1..=CHUNK_X as isize {
                let world = [
                    pos[0] * CHUNK_X as i32 + dx as i32,
                    pos[1] * CHUNK_Y as i32,
                    pos[2] * CHUNK_Z as i32 + dz as i32,
                ];
                let (npos, [lx, _, lz]) = split_world_pos(world);
                let climate = match self.chunks.get(&npos) {
                    Some(neighbour) => neighbour.climate(lx, lz),
                    None => own.climate(
                        dx.clamp(0, CHUNK_X as isize - 1) as usize,
                        dz.clamp(0, CHUNK_Z as isize - 1) as usize,
                    ),
                };
                input.set_climate(dx, dz, climate);
            }
        }
        Some(input)
    }

    // ---- lighting ----

    /// Main thread: what a relight of `pos` needs, so a worker can own it. Clones the
    /// handles to the 3x3 chunks around it (nine pointer copies, not nine chunk
    /// copies). None if the chunk isn't loaded.
    ///
    /// * `pos`: The chunk to light.
    pub fn light_job(&self, pos: ChunkPos) -> Option<LightJob> {
        if !self.chunks.contains_key(&pos) {
            return None;
        }
        let neighbours = std::array::from_fn(|i| {
            let (dx, dz) = (i as i32 % 3 - 1, i as i32 / 3 - 1);
            debug_assert_eq!(neighbour_index(dx, dz), i);
            let npos = [pos[0] + dx, pos[1], pos[2] + dz];
            Some(ChunkSnapshot {
                blocks: Arc::clone(self.chunks.get(&npos)?),
                light: Arc::clone(self.lights.get(&npos)?),
            })
        });
        Some(LightJob { pos, neighbours })
    }

    /// Main thread: stores a finished relight's new light and dirties every chunk whose
    /// mesh read a changed cell. Chunks unloaded since the job started are skipped.
    ///
    /// * `result`: The finished relight, from the light scheduler.
    pub fn apply_light_result(&mut self, result: LightResult) {
        for (pos, light) in result.lights {
            if let Some(slot) = self.lights.get_mut(&pos) {
                *slot = Arc::new(light);
            }
        }
        for pos in result.affected {
            if self.chunks.contains_key(&pos) {
                self.mark_dirty(pos);
            }
        }
    }

    /// The whole relight, synchronously: the same three steps the game runs across
    /// threads, back to back. For tests, and as a reference for the threaded path.
    ///
    /// * `pos`: The chunk to light.
    #[cfg(test)]
    pub fn relight_after_insert(&mut self, pos: ChunkPos) {
        self.unlit.remove(&pos);
        let Some(job) = self.light_job(pos) else {
            return;
        };
        let result = crate::world::light_scheduler::run_light_job(job);
        self.apply_light_result(result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::light::MAX_LIGHT;

    // ---- helpers ----

    fn world_with_chunk_at_origin() -> World {
        let mut w = World::new();
        w.chunks.insert([0, 0, 0], Arc::new(Chunk::new()));
        w
    }

    /// Chunks inserted and left dark: lighting tests set light by hand.
    fn world_with(chunks: &[ChunkPos]) -> World {
        let mut w = World::new();
        for &p in chunks {
            w.insert_chunk(p, Chunk::new()); // all air
        }
        w
    }

    fn lamp_chunk() -> Chunk {
        let mut c = Chunk::new();
        c.set(15, 5, 5, BlockId::Lamp); // last cell of chunk 0
        c
    }

    fn load(w: &mut World, pos: ChunkPos, chunk: Chunk) {
        w.insert_chunk(pos, chunk);
        w.relight_after_insert(pos);
    }

    /// The original relight, running the flood fill directly on the World.
    /// The oracle for the region version.
    fn relight_reference(w: &mut World, pos: ChunkPos) {
        let origin = [
            pos[0] * CHUNK_X as i32,
            pos[1] * CHUNK_Y as i32,
            pos[2] * CHUNK_Z as i32,
        ];
        let max = [CHUNK_X as i32, CHUNK_Y as i32, CHUNK_Z as i32];
        let mut seeds: Vec<[i32; 3]> = Vec::new();

        let mut emitters: Vec<([i32; 3], u8)> = Vec::new();
        if let Some(chunk) = w.chunks.get(&pos) {
            for z in 0..CHUNK_Z {
                for y in 0..CHUNK_Y {
                    for x in 0..CHUNK_X {
                        let level = chunk.get(x, y, z).map_or(0, |b| b.emission());
                        if level > 0 {
                            emitters.push((
                                [
                                    origin[0] + x as i32,
                                    origin[1] + y as i32,
                                    origin[2] + z as i32,
                                ],
                                level,
                            ));
                        }
                    }
                }
            }
        }
        for (p, level) in emitters {
            w.set_block_light(p, level);
            seeds.push(p);
        }
        for dir in DIRS {
            for z in 0..CHUNK_Z as i32 {
                for y in 0..CHUNK_Y as i32 {
                    for x in 0..CHUNK_X as i32 {
                        let local = [x, y, z];
                        let on_edge = (0..3).all(|a| match dir[a] {
                            1 => local[a] == max[a] - 1,
                            -1 => local[a] == 0,
                            _ => true,
                        });
                        if !on_edge {
                            continue;
                        }
                        let outside = [
                            origin[0] + x + dir[0],
                            origin[1] + y + dir[1],
                            origin[2] + z + dir[2],
                        ];
                        if w.block_light(outside) > 1 {
                            seeds.push(outside);
                        }
                    }
                }
            }
        }
        spread(w, &seeds);
    }

    /// The original per-cell mesh input. The oracle for the slab copy.
    fn mesh_input_reference(w: &World, pos: ChunkPos) -> MeshInput {
        let origin = [
            pos[0] * CHUNK_X as i32,
            pos[1] * CHUNK_Y as i32,
            pos[2] * CHUNK_Z as i32,
        ];
        let mut input = MeshInput::new();
        for z in -1..=CHUNK_Z as isize {
            for y in -1..=CHUNK_Y as isize {
                for x in -1..=CHUNK_X as isize {
                    let p = [
                        origin[0] + x as i32,
                        origin[1] + y as i32,
                        origin[2] + z as i32,
                    ];
                    let (cp, [lx, ly, lz]) = split_world_pos(p);
                    let block = w
                        .chunks
                        .get(&cp)
                        .and_then(|c| c.get(lx, ly, lz))
                        .unwrap_or(BlockId::Air);
                    input.set(x, y, z, block, w.block_light(p));
                }
            }
        }
        input
    }

    // ---- coordinates and editing ----

    #[test]
    fn split_handles_negative_coordinates() {
        assert_eq!(split_world_pos([0, 0, 0]), ([0, 0, 0], [0, 0, 0]));
        assert_eq!(split_world_pos([15, 0, 0]), ([0, 0, 0], [15, 0, 0]));
        assert_eq!(split_world_pos([16, 0, 0]), ([1, 0, 0], [0, 0, 0]));
        assert_eq!(split_world_pos([-1, 0, 0]), ([-1, 0, 0], [15, 0, 0]));
        assert_eq!(split_world_pos([-16, 0, 0]), ([-1, 0, 0], [0, 0, 0]));
        assert_eq!(
            split_world_pos([-17, -1, -1]),
            ([-2, -1, -1], [CHUNK_X - 1, CHUNK_Y - 1, CHUNK_Z - 1])
        );
        assert_eq!(
            split_world_pos([0, CHUNK_Y as i32, 0]),
            ([0, 1, 0], [0, 0, 0])
        );
    }

    #[test]
    fn set_block_changes_block_and_marks_chunk_dirty() {
        let mut w = world_with_chunk_at_origin();
        assert!(w.set_block([3, 4, 5], BlockId::Stone));
        assert_eq!(
            w.chunk([0, 0, 0]).unwrap().get(3, 4, 5),
            Some(BlockId::Stone)
        );
        assert!(w.dirty.contains(&[0, 0, 0]));
    }

    #[test]
    fn set_block_in_unloaded_chunk_is_rejected() {
        let mut w = world_with_chunk_at_origin();
        assert!(!w.set_block([100, 0, 0], BlockId::Stone));
        assert!(w.dirty.is_empty());
    }

    #[test]
    fn unchanged_block_does_not_dirty_chunk() {
        let mut w = world_with_chunk_at_origin();
        w.set_block([1, 1, 1], BlockId::Air); // already air
        assert!(w.dirty.is_empty());
    }

    // ---- test terrain ----

    #[test]
    fn the_test_terrains_border_lamp_is_on_the_surface() {
        let c = test_chunk(0, [0, 0, 0]);
        let lamps: Vec<usize> = (0..CHUNK_Y)
            .filter(|&y| c.get(15, y, 8) == Some(BlockId::Lamp))
            .collect();
        assert_eq!(lamps.len(), 1);
        assert_eq!(c.get(15, lamps[0] - 1, 8), Some(BlockId::Grass));
    }

    // ---- the world as a light grid ----

    #[test]
    fn unloaded_space_is_opaque_and_dark() {
        let w = world_with(&[[0, 0, 0]]);
        assert!(w.is_opaque([16, 0, 0]));
        assert_eq!(w.block_light([16, 0, 0]), 0);
        assert!(!w.is_opaque([0, 0, 0]));
    }

    #[test]
    fn light_round_trips_across_negative_world_positions() {
        let mut w = world_with(&[[-1, 0, 0]]);
        w.set_block_light([-1, 0, 0], 7); // local x = 15 of chunk -1
        assert_eq!(w.block_light([-1, 0, 0]), 7);
        assert_eq!(w.block_light([-2, 0, 0]), 0);
    }

    #[test]
    fn spread_crosses_a_chunk_border_in_both_directions() {
        let mut w = world_with(&[[0, 0, 0], [1, 0, 0]]);
        w.set_block_light([15, 5, 5], MAX_LIGHT); // last cell of chunk 0
        spread(&mut w, &[[15, 5, 5]]);
        assert_eq!(w.block_light([14, 5, 5]), 14); // inside chunk 0
        assert_eq!(w.block_light([16, 5, 5]), 14); // first cell of chunk 1
        assert_eq!(w.block_light([29, 5, 5]), 1); // 14 blocks in
    }

    #[test]
    fn spread_stops_at_the_edge_of_loaded_space() {
        let mut w = world_with(&[[0, 0, 0]]);
        w.set_block_light([15, 5, 5], MAX_LIGHT);
        spread(&mut w, &[[15, 5, 5]]); // no chunk 1: must not panic
        assert_eq!(w.block_light([16, 5, 5]), 0);
    }

    #[test]
    fn a_lamp_does_not_light_through_the_chunk_below_it_if_that_chunk_is_solid() {
        let mut w = world_with(&[[0, 0, 0]]);
        w.insert_chunk([0, -1, 0], Chunk::filled(BlockId::Stone));
        w.set_block_light([4, 0, 4], MAX_LIGHT);
        spread(&mut w, &[[4, 0, 4]]);
        assert_eq!(w.block_light([4, -1, 4]), 0);
    }

    // ---- relight on insert ----

    #[test]
    fn light_crosses_the_border_whichever_chunk_arrives_first() {
        for lamp_first in [true, false] {
            let mut w = World::new();
            if lamp_first {
                load(&mut w, [0, 0, 0], lamp_chunk());
                load(&mut w, [1, 0, 0], Chunk::new());
            } else {
                load(&mut w, [1, 0, 0], Chunk::new());
                load(&mut w, [0, 0, 0], lamp_chunk());
            }
            assert_eq!(w.block_light([15, 5, 5]), 15, "lamp_first={lamp_first}");
            assert_eq!(w.block_light([14, 5, 5]), 14, "lamp_first={lamp_first}");
            assert_eq!(w.block_light([16, 5, 5]), 14, "lamp_first={lamp_first}");
            assert_eq!(w.block_light([29, 5, 5]), 1, "lamp_first={lamp_first}");
        }
    }

    #[test]
    fn a_lone_lamp_chunk_lights_itself_without_neighbours() {
        let mut w = World::new();
        load(&mut w, [0, 0, 0], lamp_chunk());
        assert_eq!(w.block_light([10, 5, 5]), 10);
        assert_eq!(w.block_light([16, 5, 5]), 0); // unloaded
    }

    #[test]
    fn solid_neighbour_blocks_pulled_light() {
        let mut w = World::new();
        load(&mut w, [0, 0, 0], lamp_chunk());
        load(&mut w, [1, 0, 0], Chunk::filled(BlockId::Stone));
        assert_eq!(w.block_light([16, 5, 5]), 0);
    }

    #[test]
    fn region_relight_matches_the_world_relight() {
        let build = |reference: bool| {
            let mut w = World::new();
            // A 3x2x3 block of generated terrain, so faces, edges and corners are exercised,
            // plus a far chunk with no neighbours at all.
            let mut positions: Vec<ChunkPos> = Vec::new();
            for z in -1..=1 {
                for y in 0..=1 {
                    for x in -1..=1 {
                        positions.push([x, y, z]);
                    }
                }
            }
            positions.push([5, 0, 5]);
            for p in positions {
                w.insert_chunk(p, test_chunk(0, p));
                if reference {
                    relight_reference(&mut w, p);
                } else {
                    w.relight_after_insert(p);
                }
            }
            w
        };
        let (a, b) = (build(true), build(false));
        // The whole height: the lamps sit on the surface, around y = 64.
        for x in -16..32 {
            for y in 0..2 * CHUNK_Y as i32 {
                for z in -16..32 {
                    assert_eq!(
                        a.block_light([x, y, z]),
                        b.block_light([x, y, z]),
                        "({x},{y},{z})"
                    );
                }
            }
        }
        for x in 80..96 {
            for z in 80..96 {
                assert_eq!(
                    a.block_light([x, 5, z]),
                    b.block_light([x, 5, z]),
                    "far ({x},5,{z})"
                );
            }
        }
    }

    // ---- dirtying ----

    #[test]
    fn inserting_a_chunk_dirties_loaded_neighbours_including_diagonals() {
        let mut w = World::new();
        w.insert_chunk([0, 0, 0], Chunk::new());
        w.insert_chunk([5, 5, 5], Chunk::new()); // far away: must stay clean
        w.take_dirty();

        w.insert_chunk([1, 1, 1], Chunk::new()); // touches [0,0,0] at a corner only
        let dirty: HashSet<_> = w.take_dirty().into_iter().collect();
        assert!(dirty.contains(&[0, 0, 0]));
        assert!(dirty.contains(&[1, 1, 1]));
        assert!(!dirty.contains(&[5, 5, 5]));
    }

    #[test]
    fn editing_a_border_block_dirties_the_chunk_on_the_other_side() {
        let mut w = World::new();
        w.insert_chunk([0, 0, 0], Chunk::new());
        w.insert_chunk([1, 0, 0], Chunk::new());
        w.take_dirty();

        w.set_block([15, 3, 3], BlockId::Stone); // last cell of chunk 0
        let dirty: HashSet<_> = w.take_dirty().into_iter().collect();
        assert!(dirty.contains(&[0, 0, 0]));
        assert!(dirty.contains(&[1, 0, 0]));

        w.set_block([7, 3, 3], BlockId::Stone); // interior: only its own chunk
        assert_eq!(w.take_dirty(), vec![[0, 0, 0]]);
    }

    #[test]
    fn removing_a_chunk_dirties_it_and_its_neighbours() {
        let mut w = World::new();
        w.insert_chunk([0, 0, 0], Chunk::new());
        w.insert_chunk([1, 0, 0], Chunk::new());
        w.take_dirty();

        w.remove_chunk([0, 0, 0]);
        let dirty: HashSet<_> = w.take_dirty().into_iter().collect();
        assert!(dirty.contains(&[0, 0, 0])); // so the renderer drops its mesh
        assert!(dirty.contains(&[1, 0, 0])); // so its border faces are redrawn
        assert!(w.version([0, 0, 0]).is_none());
    }

    #[test]
    fn light_arriving_from_a_neighbour_dirties_the_receiving_chunk_and_the_lit_one() {
        let mut w = World::new();
        load(&mut w, [0, 0, 0], lamp_chunk());
        load(&mut w, [1, 0, 0], Chunk::new());
        let dirty: HashSet<_> = w.take_dirty().into_iter().collect();
        assert!(dirty.contains(&[0, 0, 0]));
        assert!(dirty.contains(&[1, 0, 0]));
    }

    // ---- mesh input ----

    #[test]
    fn mesh_input_sees_neighbours_blocks_and_light() {
        let mut w = World::new();
        let mut left = Chunk::new();
        left.set(15, 3, 3, BlockId::Stone); // world (-1, 3, 3)
        left.set(15, 8, 8, BlockId::Lamp); // world (-1, 8, 8)
        load(&mut w, [-1, 0, 0], left);
        load(&mut w, [0, 0, 0], Chunk::new());

        let i = w.mesh_input([0, 0, 0]).unwrap();
        assert_eq!(i.block(-1, 3, 3), BlockId::Stone);
        assert_eq!(i.light(-1, 8, 8), 15);
        assert_eq!(i.light(0, 8, 8), 14);
        assert_eq!(i.block(16, 3, 3), BlockId::Air); // chunk 1 isn't loaded
        assert_eq!(i.light(16, 3, 3), 0);
    }

    #[test]
    fn mesh_input_carries_climates_from_neighbours_or_the_edge() {
        use worldgen::surface::ColumnClimate;
        let at = |t: f32| ColumnClimate {
            temperature: t,
            rainfall: 200.0,
            rain_variance: 0.0,
        };
        let mut w = World::new();
        let mut middle = Chunk::new();
        middle.set_climate(0, 5, at(1.0));
        middle.set_climate(15, 5, at(2.0));
        let mut west = Chunk::new();
        west.set_climate(15, 5, at(-7.0));
        w.insert_chunk([0, 0, 0], middle);
        w.insert_chunk([-1, 0, 0], west);

        let i = w.mesh_input([0, 0, 0]).unwrap();
        assert_eq!(i.climate(0, 5), at(1.0));
        assert_eq!(
            i.climate(-1, 5),
            at(-7.0),
            "from the loaded chunk to the west"
        );
        assert_eq!(
            i.climate(16, 5),
            at(2.0),
            "no chunk to the east: its own edge"
        );
    }

    #[test]
    fn generated_chunks_keep_worldgens_climate() {
        let generator = ChunkGenerator::new(42);
        let terrain = generator.generate_proto(2, -3);
        let chunk = chunk_from_terrain(&terrain);
        assert_eq!(chunk.climate(4, 11), terrain.climate(4, 11));
    }

    #[test]
    fn mesh_input_for_an_unloaded_chunk_is_none() {
        assert!(World::new().mesh_input([5, 5, 5]).is_none());
    }

    #[test]
    fn slab_copy_matches_the_per_cell_reference_everywhere() {
        let mut w = World::new();
        for z in -1..=1 {
            for y in -1..=1 {
                for x in -1..=1 {
                    load(&mut w, [x, y, z], test_chunk(0, [x, y, z]));
                }
            }
        }
        load(&mut w, [5, 0, 5], test_chunk(0, [5, 0, 5])); // no neighbours

        for pos in [[0, 0, 0], [-1, -1, -1], [1, 1, 1], [5, 0, 5]] {
            let fast = w.mesh_input(pos).unwrap();
            let slow = mesh_input_reference(&w, pos);
            assert_eq!(
                fast.origin(),
                [
                    pos[0] * CHUNK_X as i32,
                    pos[1] * CHUNK_Y as i32,
                    pos[2] * CHUNK_Z as i32
                ]
            );
            for z in -1..=CHUNK_Z as isize {
                for y in -1..=CHUNK_Y as isize {
                    for x in -1..=CHUNK_X as isize {
                        assert_eq!(
                            fast.block(x, y, z),
                            slow.block(x, y, z),
                            "{pos:?} block ({x},{y},{z})"
                        );
                        assert_eq!(
                            fast.light(x, y, z),
                            slow.light(x, y, z),
                            "{pos:?} light ({x},{y},{z})"
                        );
                    }
                }
            }
        }
    }

    // ---- versions ----

    #[test]
    fn every_change_gives_a_chunk_a_new_version() {
        let mut w = World::new();
        w.insert_chunk([0, 0, 0], Chunk::new());
        let inserted = w.version([0, 0, 0]).unwrap();

        w.set_block([3, 3, 3], BlockId::Stone);
        let edited = w.version([0, 0, 0]).unwrap();
        assert!(edited > inserted, "an edit makes in-flight meshes stale");

        w.set_block([3, 3, 3], BlockId::Stone); // no change
        assert_eq!(w.version([0, 0, 0]), Some(edited), "a no-op edit doesn't");
    }

    #[test]
    fn versions_are_unique_across_chunks() {
        let mut w = World::new();
        w.insert_chunk([0, 0, 0], Chunk::new());
        w.insert_chunk([9, 0, 0], Chunk::new());
        assert_ne!(w.version([0, 0, 0]), w.version([9, 0, 0]));
    }

    #[test]
    fn removing_an_unloaded_chunk_does_nothing() {
        let mut w = World::new();
        w.remove_chunk([0, 0, 0]);
        assert_eq!(w.dirty_count(), 0);
    }

    // ---- unlit tracking ----

    #[test]
    fn a_new_chunk_is_unlit_until_cleared_or_removed() {
        let mut w = world_with(&[[0, 0, 0], [3, 0, 0]]);
        assert_eq!(w.nearest_unlit([0, 0, 0], 10), vec![[0, 0, 0], [3, 0, 0]]);

        w.clear_unlit([0, 0, 0]);
        w.remove_chunk([3, 0, 0]);
        assert!(w.nearest_unlit([0, 0, 0], 10).is_empty());
    }

    #[test]
    fn unlit_within_checks_every_axis() {
        let w = world_with(&[[2, 0, 0]]);
        assert!(w.unlit_within([0, 0, 0], 2));
        assert!(!w.unlit_within([0, 0, 0], 1));
        assert!(!w.unlit_within([0, 0, 5], 2), "near on x, far on z");
    }

    // ---- nearest_in ----

    #[test]
    fn nearest_in_returns_the_closest_first_up_to_the_limit() {
        let set: HashSet<ChunkPos> =
            [[5, 0, 0], [1, 0, 0], [0, 0, 3], [-2, 0, 0], [9, 9, 9]].into();
        assert_eq!(
            nearest_in(&set, [0, 0, 0], 3, |_| true),
            vec![[1, 0, 0], [-2, 0, 0], [0, 0, 3]]
        );
        assert_eq!(nearest_in(&set, [0, 0, 0], 99, |_| true).len(), 5);
        assert!(nearest_in(&set, [0, 0, 0], 0, |_| true).is_empty());
    }

    #[test]
    fn nearest_in_breaks_ties_by_position_and_skips_rejected_chunks() {
        let set: HashSet<ChunkPos> = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]].into();
        // All four are at distance 1: the order is by position, not HashSet order.
        assert_eq!(
            nearest_in(&set, [0, 0, 0], 4, |_| true),
            vec![[-1, 0, 0], [0, 0, -1], [0, 0, 1], [1, 0, 0]]
        );
        assert_eq!(
            nearest_in(&set, [0, 0, 0], 4, |p| p[0] == 0),
            vec![[0, 0, -1], [0, 0, 1]]
        );
    }

    #[test]
    fn overlap_covers_one_border_layer_or_the_whole_chunk() {
        assert_eq!(overlap(-1, 16), (-1, 15, 1));
        assert_eq!(overlap(0, 16), (0, 0, 16));
        assert_eq!(overlap(1, 16), (16, 0, 1));
    }

    // ---- light through edits ----

    #[test]
    fn placing_and_breaking_a_lamp_lights_and_darkens_its_surroundings() {
        let mut w = World::new();
        load(&mut w, [0, 0, 0], Chunk::new());
        w.set_block([8, 50, 8], BlockId::Lamp);
        assert_eq!(w.block_light([8, 50, 8]), MAX_LIGHT);
        assert_eq!(w.block_light([11, 50, 8]), MAX_LIGHT - 3);

        w.set_block([8, 50, 8], BlockId::Air);
        assert_eq!(w.block_light([11, 50, 8]), 0);
    }

    #[test]
    fn an_edit_dirties_chunks_its_light_reaches_even_from_the_interior() {
        let mut w = World::new();
        load(&mut w, [0, 0, 0], Chunk::new());
        load(&mut w, [1, 0, 0], Chunk::new());
        w.take_dirty();

        // Six blocks from the border: the block itself is interior, but its light
        // spills into chunk 1, whose mesh reads it.
        w.set_block([10, 50, 8], BlockId::Lamp);
        assert_eq!(w.block_light([16, 50, 8]), MAX_LIGHT - 6);
        let dirty: HashSet<_> = w.take_dirty().into_iter().collect();
        assert!(dirty.contains(&[1, 0, 0]));
    }

    #[test]
    fn an_open_chunk_has_full_sky_light_to_the_bottom() {
        let mut w = World::new();
        load(&mut w, [0, 0, 0], Chunk::new());
        assert_eq!(w.sky_light([5, 0, 5]), MAX_LIGHT);
    }

    #[test]
    fn a_block_at_the_top_of_the_world_shades_the_column_under_it() {
        let mut w = World::new();
        load(&mut w, [0, 0, 0], Chunk::new());
        let top = CHUNK_Y as i32 - 1;
        w.set_block([5, top, 5], BlockId::Stone);
        assert_eq!(
            w.sky_light([5, 0, 5]),
            MAX_LIGHT - 1,
            "lit from the side now"
        );

        w.set_block([5, top, 5], BlockId::Air);
        assert_eq!(
            w.sky_light([5, 0, 5]),
            MAX_LIGHT,
            "and full again once it's gone"
        );
    }

    // ---- relight jobs ----

    #[test]
    fn a_relight_never_touches_the_chunks_above_or_below() {
        // The region is one chunk high, so storing it must leave other layers alone.
        let mut w = World::new();
        load(&mut w, [0, 1, 0], lamp_chunk());
        let before = w.block_light([14, CHUNK_Y as i32 + 5, 5]);
        assert_eq!(before, MAX_LIGHT - 1);

        load(&mut w, [0, 0, 0], Chunk::new());
        assert_eq!(w.block_light([14, CHUNK_Y as i32 + 5, 5]), before);
    }

    #[test]
    fn a_result_for_a_chunk_unloaded_meanwhile_is_applied_without_trouble() {
        let mut w = World::new();
        w.insert_chunk([0, 0, 0], lamp_chunk());
        w.insert_chunk([1, 0, 0], Chunk::new());
        let result = crate::world::light_scheduler::run_light_job(w.light_job([0, 0, 0]).unwrap());

        w.remove_chunk([1, 0, 0]);
        w.take_dirty();
        w.apply_light_result(result);
        assert_eq!(w.block_light([14, 5, 5]), MAX_LIGHT - 1);
        assert!(!w.contains([1, 0, 0]), "not brought back by its light");
        assert!(
            !w.take_dirty().contains(&[1, 0, 0]),
            "not re-added by the result"
        );
    }

    #[test]
    fn starting_a_relight_shares_the_chunks_instead_of_copying_them() {
        let mut w = World::new();
        w.insert_chunk([0, 0, 0], Chunk::new());
        let job = w.light_job([0, 0, 0]).unwrap();
        let held = job.neighbours[neighbour_index(0, 0)].as_ref().unwrap();
        assert!(Arc::ptr_eq(&held.blocks, &w.chunks[&[0, 0, 0]]));
        assert!(Arc::ptr_eq(&held.light, &w.lights[&[0, 0, 0]]));
        assert!(
            job.neighbours[neighbour_index(1, 0)].is_none(),
            "not loaded"
        );
    }

    #[test]
    fn editing_a_chunk_a_job_holds_leaves_the_jobs_copy_alone() {
        let mut w = World::new();
        w.insert_chunk([0, 0, 0], Chunk::new());
        let job = w.light_job([0, 0, 0]).unwrap();

        w.set_block([3, 3, 3], BlockId::Stone);
        let held = job.neighbours[neighbour_index(0, 0)].as_ref().unwrap();
        assert_eq!(
            held.blocks.get(3, 3, 3),
            Some(BlockId::Air),
            "the job still sees air"
        );
        assert_eq!(
            w.block([3, 3, 3]),
            Some(BlockId::Stone),
            "the world has the edit"
        );
    }

    #[test]
    fn a_relight_only_replaces_the_light_of_chunks_it_changed() {
        let mut w = World::new();
        w.insert_chunk([0, 0, 0], Chunk::filled(BlockId::Stone)); // nothing to light
        w.insert_chunk([5, 0, 0], Chunk::new()); // out of reach
        let before = Arc::clone(&w.lights[&[5, 0, 0]]);
        w.relight_after_insert([0, 0, 0]);
        assert!(Arc::ptr_eq(&before, &w.lights[&[5, 0, 0]]));
    }

    // ---- generation ----

    #[test]
    fn every_terrain_block_maps_to_the_block_of_the_same_name() {
        use worldgen::fill::TerrainBlock as T;
        let all = [
            T::Air,
            T::Stone,
            T::Dirt,
            T::Grass,
            T::Sand,
            T::Gravel,
            T::Water,
            T::Snow,
            T::Ice,
        ];
        for t in all {
            assert_eq!(format!("{t:?}"), format!("{:?}", block_from_terrain(t)));
        }
    }

    #[test]
    fn generated_chunk_copies_worldgen_exactly() {
        let generator = ChunkGenerator::new(42);
        let terrain = generator.generate(2, -3);
        let chunk = generate_chunk(&generator, [2, 0, -3]);
        for z in 0..CHUNK_Z {
            for y in 0..CHUNK_Y {
                for x in 0..CHUNK_X {
                    assert_eq!(
                        chunk.get(x, y, z),
                        Some(block_from_terrain(terrain.get(x, y, z)))
                    );
                }
            }
        }
    }

    #[test]
    fn chunks_off_the_y0_layer_are_empty() {
        let generator = ChunkGenerator::new(42);
        let chunk = generate_chunk(&generator, [0, 1, 0]);
        assert_eq!(chunk.get(5, 5, 5), Some(BlockId::Air));
    }

    #[test]
    fn generation_is_deterministic() {
        let generator = ChunkGenerator::new(42);
        let a = generate_chunk(&generator, [3, 0, -2]);
        let b = generate_chunk(&ChunkGenerator::new(42), [3, 0, -2]);
        for z in 0..CHUNK_Z {
            for y in 0..CHUNK_Y {
                for x in 0..CHUNK_X {
                    assert_eq!(a.get(x, y, z), b.get(x, y, z), "({x}, {y}, {z})");
                }
            }
        }
    }
}
#[test]
fn sea_level_lands_at_engine_y_127() {
    // Every column whose ground is below the sea has water up to local y 126 (TFC y
    // 62) and air at 127 (TFC y 63, sea level). Caves can open air anywhere on land, so
    // only the sea's columns are checked.
    let generator = ChunkGenerator::new(42);
    let mut checked = 0;
    for (cx, cz) in [(0, 0), (-20, 13), (40, -7), (-10, 0)] {
        let terrain = generator.generate_proto(cx, cz);
        let chunk = generate_chunk(&generator, [cx, 0, cz]);
        for z in 0..CHUNK_Z {
            for x in 0..CHUNK_X {
                if terrain.height(x, z) < 62 {
                    let at = format!("chunk ({cx}, {cz}) column ({x}, {z})");
                    assert_eq!(chunk.get(x, 126, z), Some(BlockId::Water), "{at}");
                    assert_eq!(chunk.get(x, 127, z), Some(BlockId::Air), "{at}");
                    checked += 1;
                }
            }
        }
    }
    assert!(
        checked > 0,
        "none of these chunks reach the sea: pick others"
    );
}
