//! Chunk storage: every loaded chunk and its light, and the bookkeeping that says which
//! chunks need meshing or lighting. The engine's side of the world: game code goes
//! through `World` (in `mod.rs`), which owns one of these.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};

#[cfg(test)]
use crate::world::light::{DIRS, spread};
use worldgen::fluid::Fluid;

use crate::{
    blocks::BlockId,
    meshing::mesh_input::MeshInput,
    meshing::{ALL_SECTIONS, SectionMask, sections_in},
    world::chunk::{Buried, CHUNK_X, CHUNK_Y, CHUNK_Z, Chunk, ChunkChanges, ChunkPos},
    world::flow::{Cell, Cells},
    world::light::{Channel, ChunkLight, LightGrid, MAX_LIGHT, brighten_cell, relight_cell},
    world::light_scheduler::{
        ChunkSnapshot, LightJob, LightResult, affected_sections, neighbour_index,
    },
    world::visibility::{SECTION_HEIGHT, SECTIONS, SectionVisibility},
};

/// Which faces of each of a chunk's sections see through to which, bottom first.
pub type ChunkVisibility = [SectionVisibility; SECTIONS];

/// The version of each of a chunk's sections, bottom first: see [`ChunkStore::versions`].
pub type SectionVersions = [u64; SECTIONS];

/// Every loaded chunk, with its light, and the bookkeeping that says which chunks
/// need work.
///
/// The bookkeeping is the point of this type. Sections are *dirty* when their mesh is
/// out of date, and *unlit* when they're waiting for their first relight. The game
/// reads those sets to decide what to mesh and light next, and the world keeps them
/// right as chunks are inserted, removed and edited.
pub struct ChunkStore {
    /// The blocks of every loaded chunk. Shared, so a relight job can hold a chunk
    /// without copying it: an edit copies it first only if a job is holding it
    /// (`Arc::make_mut`).
    chunks: HashMap<ChunkPos, Arc<Chunk>>,
    /// Block and sky light per chunk, shared in the same way. A chunk has an entry here
    /// exactly when it has one in `chunks`.
    lights: HashMap<ChunkPos, Arc<ChunkLight>>,
    /// The sections of each chunk whose mesh is out of date. No entry if there are none.
    dirty: HashMap<ChunkPos, SectionMask>,
    /// Chunks that have been inserted but not yet handed to a relight job.
    unlit: HashSet<ChunkPos>,
    /// Bumped every time a section's mesh inputs change, so whoever gets a finished mesh
    /// can tell whether the section has changed since the job started, and discard it
    /// if it has.
    versions: HashMap<ChunkPos, SectionVersions>,
    /// The next version number to hand out. Shared by all chunks, so a
    /// chunk that's unloaded and comes back never gets an old one again.
    next_version: u64,
    /// The cells changed since worldgen made each loaded chunk, by index: what's saved of it. No
    /// entry if there are none.
    changed: HashMap<ChunkPos, BTreeSet<u32>>,
    /// Each loaded chunk's section visibility, for cave culling. A chunk has an entry
    /// here exactly when it has one in `chunks`.
    visibility: HashMap<ChunkPos, ChunkVisibility>,
    /// Bumped whenever any section's visibility may have changed: a chunk loaded or
    /// unloaded, or a block turned opaque or open. The search for what can be seen is
    /// run again when it changes.
    visibility_epoch: u64,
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

// ---- lighting over the whole world ----

/// The flood fill's view of the world. Unloaded space is opaque and dark, so light
/// never tries to enter a chunk that doesn't exist.
///
/// The setters panic if asked to write into an unloaded chunk. That can't happen
/// through the flood fill, which never writes into opaque cells, and unloaded space
/// is opaque.
impl LightGrid for ChunkStore {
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
            .is_some_and(|chunk| chunk.dims_sky(x, y, z))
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

/// The light of the 3x3 chunks round an edit, taken out of the store while the edit's light is
/// worked out. Light goes at most 15 blocks, so it can't get past them. The flood fill asks about
/// tens of thousands of cells: here that's an array lookup, where [`ChunkStore`]'s own
/// [`LightGrid`] hashes the chunk's position each time.
///
/// Space outside the nine, or not loaded, is opaque and dark, as in [`ChunkStore`].
struct NearLight {
    /// The chunk in the middle.
    centre: ChunkPos,
    /// The chunks, indexed as [`neighbour_index`] does.
    chunks: [Option<Arc<Chunk>>; 9],
    /// Their light, in the same order.
    lights: [Option<Arc<ChunkLight>>; 9],
}

impl NearLight {
    /// Takes the light of the chunks round an edit out of the store.
    ///
    /// * `store`: The store. Its light isn't whole until [`NearLight::put_back`].
    /// * `centre`: The chunk the edit is in.
    fn take(store: &mut ChunkStore, centre: ChunkPos) -> Self {
        Self {
            centre,
            chunks: Self::around(centre).map(|pos| store.chunks.get(&pos).cloned()),
            lights: Self::around(centre).map(|pos| store.lights.remove(&pos)),
        }
    }

    /// Puts the light back.
    ///
    /// * `store`: The store it came from.
    fn put_back(self, store: &mut ChunkStore) {
        for (pos, light) in Self::around(self.centre).into_iter().zip(self.lights) {
            if let Some(light) = light {
                store.lights.insert(pos, light);
            }
        }
    }

    /// The nine chunks round one, in [`neighbour_index`] order.
    fn around([x, y, z]: ChunkPos) -> [ChunkPos; 9] {
        std::array::from_fn(|i| [x + i as i32 % 3 - 1, y, z + i as i32 / 3 - 1])
    }

    /// Which of the nine a position is in, and where; `None` if it's in none of them.
    fn find(&self, pos: [i32; 3]) -> Option<(usize, [usize; 3])> {
        let (chunk, local) = split_world_pos(pos);
        let [dx, dy, dz]: [i32; 3] = std::array::from_fn(|i| chunk[i] - self.centre[i]);
        let near = dy == 0 && dx.abs() <= 1 && dz.abs() <= 1;
        near.then(|| (neighbour_index(dx, dz), local))
    }

    /// Reads a level of a cell; 0 outside.
    fn level(&self, pos: [i32; 3], read: fn(&ChunkLight, [usize; 3]) -> Option<u8>) -> u8 {
        self.find(pos)
            .and_then(|(i, local)| read(self.lights[i].as_ref()?, local))
            .unwrap_or(0)
    }

    /// The light of the chunk a cell is in, to write, and where in it.
    ///
    /// Panics if it isn't loaded: the flood fill never writes into opaque cells, which that is.
    fn light_mut(&mut self, pos: [i32; 3]) -> (&mut ChunkLight, [usize; 3]) {
        let (i, local) = self
            .find(pos)
            .expect("light spread past the chunks round an edit");
        let light = self.lights[i]
            .as_mut()
            .expect("light spread into an unloaded chunk: spread should have stopped at it");
        (Arc::make_mut(light), local)
    }
}

impl LightGrid for NearLight {
    fn is_opaque(&self, pos: [i32; 3]) -> bool {
        self.find(pos)
            .and_then(|(i, [x, y, z])| self.chunks[i].as_ref()?.get(x, y, z))
            .is_none_or(|block| block.is_opaque())
    }

    fn dims_sky(&self, pos: [i32; 3]) -> bool {
        self.find(pos)
            .and_then(|(i, [x, y, z])| Some(self.chunks[i].as_ref()?.dims_sky(x, y, z)))
            .unwrap_or(false)
    }

    fn block_light(&self, pos: [i32; 3]) -> u8 {
        self.level(pos, |light, [x, y, z]| light.get(x, y, z))
    }

    fn set_block_light(&mut self, pos: [i32; 3], level: u8) {
        let (light, [x, y, z]) = self.light_mut(pos);
        light.set(x, y, z, level);
    }

    fn sky_light(&self, pos: [i32; 3]) -> u8 {
        self.level(pos, |light, [x, y, z]| light.get_sky(x, y, z))
    }

    fn set_sky_light(&mut self, pos: [i32; 3], level: u8) {
        let (light, [x, y, z]) = self.light_mut(pos);
        light.set_sky(x, y, z, level);
    }
}

/// What a cell does to light: all that decides whether changing it needs any worked out again.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Passage {
    /// The light it gives off.
    emission: u8,
    /// Whether it stops light.
    opaque: bool,
    /// Whether it dims sky light falling through it ([`Chunk::dims_sky`]).
    dims_sky: bool,
}

impl Passage {
    /// What a chunk's cell does to light. Panics outside the chunk.
    ///
    /// * `chunk`: The chunk.
    /// * `x`, `y`, `z`: The local position.
    fn of(chunk: &Chunk, x: usize, y: usize, z: usize) -> Self {
        let block = chunk.get(x, y, z).expect("the cell is in the chunk");
        Self {
            emission: block.emission(),
            opaque: block.is_opaque(),
            dims_sky: chunk.dims_sky(x, y, z),
        }
    }
}

/// What flowing water and lava see: the loaded blocks.
impl Cells for ChunkStore {
    fn block(&self, cell: Cell) -> Option<BlockId> {
        ChunkStore::block(self, cell)
    }

    fn held(&self, cell: Cell) -> Option<Fluid> {
        self.fluid(cell)
    }

    fn set(&mut self, cell: Cell, block: BlockId) {
        self.replace_block(cell, block);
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
    set: impl Iterator<Item = ChunkPos>,
    near: ChunkPos,
    limit: usize,
    mut include: impl FnMut(ChunkPos) -> bool,
) -> Vec<ChunkPos> {
    let dist2 = |p: ChunkPos| -> i64 {
        let d = |i: usize| p[i] as i64 - near[i] as i64;
        d(0) * d(0) + d(1) * d(1) + d(2) * d(2)
    };

    let mut candidates: Vec<(i64, ChunkPos)> =
        set.filter(|&p| include(p)).map(|p| (dist2(p), p)).collect();

    if candidates.len() > limit {
        // Linear-time partition: the `limit` smallest end up in front.
        candidates.select_nth_unstable(limit);
        candidates.truncate(limit);
    }
    candidates.sort_unstable();

    candidates.into_iter().map(|(_, p)| p).collect()
}

impl ChunkStore {
    // ---- construction and versioning ----

    /// Creates a world with no chunks.
    pub fn new() -> Self {
        Self {
            chunks: HashMap::new(),
            lights: HashMap::new(),
            dirty: HashMap::new(),
            unlit: HashSet::new(),
            versions: HashMap::new(),
            next_version: 1,
            changed: HashMap::new(),
            visibility: HashMap::new(),
            visibility_epoch: 0,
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

    /// The water at a WORLD position: plain water, or the water a block there holds.
    /// `None` if there's none, or the chunk isn't loaded.
    ///
    /// * `world_pos`: The position, in world coordinates.
    pub fn fluid(&self, world_pos: [i32; 3]) -> Option<Fluid> {
        let (chunk_pos, [x, y, z]) = split_world_pos(world_pos);
        self.chunks.get(&chunk_pos)?.fluid(x, y, z)
    }

    /// Queues some of a chunk's sections for re-meshing and bumps their versions, so any
    /// mesh of them already being built is discarded as stale when it finishes.
    ///
    /// * `pos`: The chunk.
    /// * `sections`: Its sections whose mesh is out of date.
    fn mark_dirty(&mut self, pos: ChunkPos, sections: SectionMask) {
        let version = self.next_version();
        let versions = self.versions.entry(pos).or_default();
        for section in sections_in(sections) {
            versions[section] = version;
        }
        *self.dirty.entry(pos).or_default() |= sections;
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
                        self.mark_dirty(n, ALL_SECTIONS);
                    }
                }
            }
        }
    }

    /// The versions of a chunk's sections' mesh inputs, or None if it isn't loaded.
    ///
    /// A mesh job records these when it starts. Any section whose version is different
    /// when the job finishes has a stale mesh.
    ///
    /// * `pos`: The chunk to look up.
    pub fn versions(&self, pos: ChunkPos) -> Option<SectionVersions> {
        self.versions.get(&pos).copied()
    }

    // ---- chunk storage ----

    /// Adds or replaces a chunk, working out its section visibility here (see
    /// [`ChunkStore::insert_chunk_with_visibility`] to bring it along instead).
    ///
    /// * `pos`: Where the chunk goes.
    /// * `chunk`: The chunk's blocks.
    pub fn insert_chunk(&mut self, pos: ChunkPos, chunk: Chunk) {
        let visibility = SectionVisibility::of_chunk(&chunk);
        self.insert_chunk_with_visibility(pos, chunk, visibility);
    }

    /// Adds or replaces a chunk. It starts out dark, dirty and unlit, and its loaded
    /// neighbours are dirtied too, since their border faces change.
    ///
    /// * `pos`: Where the chunk goes.
    /// * `chunk`: The chunk's blocks.
    /// * `visibility`: Its sections' visibility, as [`SectionVisibility::of_chunk`]
    ///   gives it (worked out on the worker thread that made the chunk).
    pub fn insert_chunk_with_visibility(
        &mut self,
        pos: ChunkPos,
        chunk: Chunk,
        visibility: ChunkVisibility,
    ) {
        self.visibility.insert(pos, visibility);
        self.visibility_epoch += 1;
        self.chunks.insert(pos, Arc::new(chunk));
        self.lights.insert(pos, Arc::new(ChunkLight::new()));
        self.unlit.insert(pos);
        self.mark_dirty(pos, ALL_SECTIONS);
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
            self.visibility.remove(&pos);
            self.visibility_epoch += 1;
            self.versions.remove(&pos);
            self.changed.remove(&pos);
            self.lights.remove(&pos);
            self.unlit.remove(&pos);
            self.dirty.insert(pos, ALL_SECTIONS);
            self.mark_neighbours_dirty(pos);
        }
    }

    /// Says which cells of a chunk just inserted were changed before it was last unloaded.
    ///
    /// * `pos`: The chunk.
    /// * `cells`: The cells, by index.
    pub fn changed_before(&mut self, pos: ChunkPos, cells: impl Iterator<Item = u32>) {
        self.changed.insert(pos, cells.collect());
    }

    /// The loaded chunks with cells changed since worldgen made them.
    pub fn changed_chunks(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.changed.keys().copied()
    }

    /// How a loaded chunk differs from the one worldgen makes, or `None` if it isn't loaded.
    ///
    /// * `pos`: The chunk.
    /// * `waking`: The cells whose water or lava has somewhere to go, by index.
    pub fn changes(&self, pos: ChunkPos, waking: Vec<u32>) -> Option<ChunkChanges> {
        let cells = self.changed.get(&pos).into_iter().flatten().copied();
        Some(self.chunks.get(&pos)?.changes(cells, waking))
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
        let old = chunk.get(x, y, z);
        if old == Some(block) {
            return true;
        }

        let chunk = Arc::make_mut(chunk);
        let passed = Passage::of(chunk, x, y, z);
        chunk.set(x, y, z, block);
        let passes = Passage::of(chunk, x, y, z);
        // Only a cell turning opaque or open can change what its section joins.
        if old.is_some_and(|old| old.is_opaque() != block.is_opaque()) {
            let section = y / SECTION_HEIGHT;
            let visibility = SectionVisibility::of(chunk, section);
            if let Some(sections) = self.visibility.get_mut(&chunk_pos)
                && sections[section] != visibility
            {
                sections[section] = visibility;
                self.visibility_epoch += 1;
            }
        }
        self.after_edit(world_pos, block, passed, passes);
        true
    }

    /// What the weather has covered over at a position, if anything (see [`Buried`]).
    ///
    /// * `world_pos`: The cell, in world coordinates.
    pub fn buried(&self, world_pos: [i32; 3]) -> Option<Buried> {
        let (chunk_pos, [x, y, z]) = split_world_pos(world_pos);
        self.chunks.get(&chunk_pos)?.buried(x, y, z)
    }

    /// Keeps something under the snow or ice at a position (see [`Chunk::bury`]). Nothing
    /// is drawn differently for it. Does nothing if the chunk isn't loaded.
    ///
    /// * `world_pos`: The cell, in world coordinates.
    /// * `buried`: What's under it.
    pub fn bury(&mut self, world_pos: [i32; 3], buried: Buried) {
        let (chunk_pos, [x, y, z]) = split_world_pos(world_pos);
        if let Some(chunk) = self.chunks.get_mut(&chunk_pos) {
            Arc::make_mut(chunk).bury(x, y, z, Some(buried));
            let cells = self.changed.entry(chunk_pos).or_default();
            cells.insert(Chunk::index(x, y, z) as u32);
        }
    }

    /// [`ChunkStore::set_block`], taking the other half of a tall plant with the half that was
    /// there: one can't stand without the other (TFC's `TFCTallGrassBlock.updateShape`). The
    /// water the other half's cell held stays.
    ///
    /// * `world_pos`: The block to change, in world coordinates.
    /// * `block`: What to put there.
    pub fn replace_block(&mut self, world_pos: [i32; 3], block: BlockId) {
        let old = self.block(world_pos);
        self.set_block(world_pos, block);
        if let Some(old) = old
            && old != block
            && let Some((other, partner)) = old.other_half(world_pos)
            && self.block(other) == Some(partner)
        {
            let left = self.fluid(other).map_or(BlockId::Air, BlockId::Water);
            self.set_block(other, left);
        }
    }

    /// A loaded chunk's section visibility, or `None` if it isn't loaded.
    ///
    /// * `pos`: The chunk.
    pub fn visibility(&self, pos: ChunkPos) -> Option<&ChunkVisibility> {
        self.visibility.get(&pos)
    }

    /// A number that changes whenever any loaded section's visibility may have: compare
    /// it with an earlier one to tell whether a search for what can be seen is out of
    /// date.
    pub fn visibility_epoch(&self) -> u64 {
        self.visibility_epoch
    }

    /// The sections of a chunk whose mesh is out of date.
    ///
    /// * `pos`: The chunk.
    pub fn dirty_sections(&self, pos: ChunkPos) -> SectionMask {
        self.dirty.get(&pos).copied().unwrap_or(0)
    }

    /// Sets the water at a WORLD position, keeping the block there (see
    /// [`Chunk::set_fluid`]: in air or water it's plain water, and a block that can hold
    /// water is waterlogged). Fixes light and marks meshes dirty, like
    /// [`ChunkStore::set_block`], with the same rule about relights in flight.
    ///
    /// * `world_pos`: The cell, in world coordinates.
    /// * `fluid`: The water to put there, or `None` to take it out.
    ///
    /// Returns `None` if the chunk isn't loaded, `Some(false)` if the block there can't
    /// hold water, and `Some(true)` otherwise (even if nothing changed).
    pub fn set_fluid(&mut self, world_pos: [i32; 3], fluid: Option<Fluid>) -> Option<bool> {
        let (chunk_pos, [x, y, z]) = split_world_pos(world_pos);
        let chunk = self.chunks.get_mut(&chunk_pos)?;
        if chunk.fluid(x, y, z) == fluid {
            return Some(true);
        }
        let passed = Passage::of(chunk, x, y, z);
        if !Arc::make_mut(chunk).set_fluid(x, y, z, fluid) {
            return Some(false);
        }
        let passes = Passage::of(chunk, x, y, z);
        let block = chunk
            .get(x, y, z)
            .expect("the position is inside the chunk");
        self.after_edit(world_pos, block, passed, passes);
        Some(true)
    }

    /// Fixes the light around a cell that just changed and marks dirty every mesh that
    /// reads a changed cell: the cell itself, plus anything the light change reached.
    ///
    /// * `world_pos`: The cell that changed, in world coordinates.
    /// * `block`: The block now in it.
    /// * `passed`, `passes`: What it did to light before, and does now. Where that's the same
    ///   (water getting deeper), or only how it dims sky light differs and none gets there (water
    ///   running through a cave), there's no light to work out, which is most of an edit's cost.
    fn after_edit(
        &mut self,
        world_pos: [i32; 3],
        block: BlockId,
        passed: Passage,
        passes: Passage,
    ) {
        let (chunk_pos, [x, y, z]) = split_world_pos(world_pos);
        let cells = self.changed.entry(chunk_pos).or_default();
        cells.insert(Chunk::index(x, y, z) as u32);

        // An open cell in a chunk's top layer is a sky source (same assumption as
        // relight_region: the chunk reaches the top of the world).
        let sky_emits = if y == CHUNK_Y - 1 && !block.is_opaque() {
            MAX_LIGHT
        } else {
            0
        };

        let opened_or_shut = passed.opaque != passes.opaque;
        let dims = passed.dims_sky != passes.dims_sky && self.sky_light(world_pos) > 0;
        let mut changed = Vec::new();
        if opened_or_shut || dims || passed.emission != passes.emission {
            let mut near = NearLight::take(self, split_world_pos(world_pos).0);
            if opened_or_shut || passes.emission < passed.emission {
                changed = relight_cell(&mut near, world_pos, Channel::Block, passes.emission);
            } else if passes.emission > passed.emission {
                changed = brighten_cell(&mut near, world_pos, Channel::Block, passes.emission);
            }
            if opened_or_shut || dims {
                changed.extend(relight_cell(&mut near, world_pos, Channel::Sky, sky_emits));
            }
            near.put_back(self);
        }
        changed.push(world_pos); // the block itself changed even if no light did

        self.mark_affected(affected_sections(&changed));
    }

    /// Marks dirty the sections given, of the chunks that are loaded.
    ///
    /// * `affected`: The sections, by chunk.
    fn mark_affected(&mut self, affected: Vec<(ChunkPos, SectionMask)>) {
        for (pos, sections) in affected {
            if self.chunks.contains_key(&pos) {
                self.mark_dirty(pos, sections);
            }
        }
    }

    // ---- dirty tracking ----

    /// Hands back the position of every chunk with a dirty section, and clears them all.
    #[allow(dead_code)]
    pub fn take_dirty(&mut self) -> Vec<ChunkPos> {
        self.dirty.drain().map(|(pos, _)| pos).collect()
    }

    /// Up to `limit` dirty chunks accepted by `include`, nearest to `near` first.
    ///
    /// Doesn't clear anything: call [`ChunkStore::clear_dirty`] for each chunk that's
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
        nearest_in(self.dirty.keys().copied(), near, limit, include)
    }

    /// Marks all of a chunk's dirty sections as handled (or no longer wanted).
    ///
    /// * `pos`: The chunk to take off the dirty list.
    pub fn clear_dirty(&mut self, pos: ChunkPos) {
        self.dirty.remove(&pos);
    }

    /// Marks dirty every loaded chunk that may hold a plant whose look changes with the
    /// time of year ([`Chunk::has_seasonal_plants`]), for when the date plants are drawn
    /// at moves on. Only the chunk itself: its neighbours' meshes don't draw its plants.
    ///
    /// Returns how many chunks were marked.
    pub fn mark_seasonal_dirty(&mut self) -> usize {
        let seasonal: Vec<ChunkPos> = self
            .chunks
            .iter()
            .filter(|(_, chunk)| chunk.has_seasonal_plants())
            .map(|(&pos, _)| pos)
            .collect();
        for &pos in &seasonal {
            self.mark_dirty(pos, ALL_SECTIONS);
        }
        seasonal.len()
    }

    /// How many chunks have sections waiting to be re-meshed.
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
        nearest_in(self.unlit.iter().copied(), near, limit, |_| true)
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

    /// A copy of some of this chunk's sections plus a one-cell border round them, for a
    /// meshing job to own. (It's every layer from the lowest to the highest of them.) None if the chunk isn't loaded. Unloaded neighbours read as air and dark.
    ///
    /// Copies slab by slab from the 27 chunks involved, so it costs 27 lookups
    /// rather than one per cell. Also copies each column's climate, the border
    /// included: from the neighbour beside it, or this chunk's own edge column if that
    /// neighbour isn't loaded (so colours don't jump at the edge of the world).
    ///
    /// * `pos`: The chunk to mesh.
    /// * `sections`: The sections to mesh: at least one.
    pub fn mesh_input(&self, pos: ChunkPos, sections: SectionMask) -> Option<MeshInput> {
        self.chunks.get(&pos)?;

        let mut input = MeshInput::for_sections(sections);
        let layers = input.layers();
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
                    // Only the layers asked for.
                    let (y0, sy, ny) = overlap(dy, CHUNK_Y);
                    let below = (layers.start - y0).clamp(0, ny as isize) as usize;
                    let above = (layers.end - y0).clamp(below as isize, ny as isize) as usize;
                    let (y0, sy, ny) = (y0 + below as isize, sy + below, above - below);
                    if ny == 0 {
                        continue;
                    }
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
                    // Held water is sparse: copy the listed cells that fall in the slab.
                    let in_slab =
                        |l: usize, start: usize, len: usize| (start..start + len).contains(&l);
                    for ([lx, ly, lz], fluid) in chunk.waterlogged() {
                        if in_slab(lx, sx, nx) && in_slab(ly, sy, ny) && in_slab(lz, sz, nz) {
                            input.set_held_fluid(
                                x0 + (lx - sx) as isize,
                                y0 + (ly - sy) as isize,
                                z0 + (lz - sz) as isize,
                                Some(fluid),
                            );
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

    /// A mesh input with one block alone in it: the block at a position, the water it holds
    /// and its column's climate, placed as its chunk's mesh would place it.
    ///
    /// * `world_pos`: The position, in world blocks.
    ///
    /// Returns the input and the block's cell in it, or `None` if it isn't loaded.
    pub fn lone_input(&self, world_pos: [i32; 3]) -> Option<(MeshInput, (isize, isize, isize))> {
        let (chunk_pos, [x, y, z]) = split_world_pos(world_pos);
        let chunk = self.chunks.get(&chunk_pos)?;
        let block = chunk.get(x, y, z)?;
        let mut input = MeshInput::for_sections(1 << (y / SECTION_HEIGHT));
        input.set_origin([
            chunk_pos[0] * CHUNK_X as i32,
            chunk_pos[1] * CHUNK_Y as i32,
            chunk_pos[2] * CHUNK_Z as i32,
        ]);
        let cell = (x as isize, y as isize, z as isize);
        input.set(cell.0, cell.1, cell.2, block, 0);
        if block.liquid().is_none() {
            input.set_held_fluid(cell.0, cell.1, cell.2, chunk.fluid(x, y, z));
        }
        input.set_climate(cell.0, cell.2, chunk.climate(x, z));
        Some((input, cell))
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
        self.mark_affected(result.affected);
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
    use crate::world::terrain::test_chunk;

    #[test]
    fn loading_and_unloading_chunks_changes_the_visibility_epoch() {
        let mut w = ChunkStore::new();
        let before = w.visibility_epoch();
        w.insert_chunk([0, 0, 0], Chunk::new());
        assert!(w.visibility_epoch() > before);
        assert_eq!(
            w.visibility([0, 0, 0]),
            Some(&[SectionVisibility::ALL; SECTIONS])
        );
        let loaded = w.visibility_epoch();
        w.remove_chunk([0, 0, 0]);
        assert!(w.visibility_epoch() > loaded);
        assert_eq!(w.visibility([0, 0, 0]), None);
    }

    #[test]
    fn light_after_water_comes_and_goes_is_as_if_worked_out_afresh() {
        // A dark cave under a floor with a hole in it: water in the light, at its edge and in
        // the dark.
        let mut chunk = Chunk::new();
        for z in 0..CHUNK_Z {
            for x in 0..CHUNK_X {
                chunk.set(x, 40, z, BlockId::Stone);
                if (x, z) != (3, 3) {
                    chunk.set(x, 60, z, BlockId::Stone);
                }
            }
        }
        chunk.set(12, 41, 12, BlockId::Lamp);
        let mut w = ChunkStore::new();
        load(&mut w, [0, 0, 0], chunk);
        let wet = |level| BlockId::FlowingWater(Fluid::Fresh, level);
        let cells = [
            [3, 70, 3],
            [3, 59, 3],
            [4, 50, 3],
            [15, 41, 15],
            [12, 42, 12],
        ];
        let rounds = [wet(8), BlockId::FlowingLava(8), wet(3), BlockId::Lava];
        for round in rounds
            .into_iter()
            .chain([BlockId::FlowingLava(2), BlockId::Air])
        {
            for cell in cells {
                w.set_block(cell, round);
            }
            let mut fresh = ChunkStore::new();
            load(&mut fresh, [0, 0, 0], w.chunk([0, 0, 0]).unwrap().clone());
            for z in 0..CHUNK_Z as i32 {
                for y in 0..CHUNK_Y as i32 {
                    for x in 0..CHUNK_X as i32 {
                        let at = [x, y, z];
                        assert_eq!(w.sky_light(at), fresh.sky_light(at), "{at:?} {round:?}");
                        assert_eq!(w.block_light(at), fresh.block_light(at), "{at:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn sealing_a_shaft_updates_its_sections_visibility() {
        use crate::meshing::mesh::Face;
        // Section 0 is solid stone but for a shaft up through it at x 8, z 8.
        let mut chunk = Chunk::new();
        for z in 0..CHUNK_Z {
            for y in 0..SECTION_HEIGHT {
                for x in 0..CHUNK_X {
                    if (x, z) != (8, 8) {
                        chunk.set(x, y, z, BlockId::Stone);
                    }
                }
            }
        }
        let mut w = ChunkStore::new();
        w.insert_chunk([0, 0, 0], chunk);
        let shaft =
            |w: &ChunkStore| w.visibility([0, 0, 0]).unwrap()[0].joins(Face::NegY, Face::PosY);
        assert!(shaft(&w));

        // Water in the shaft is still open: nothing changes.
        let epoch = w.visibility_epoch();
        w.set_block([8, 12, 8], BlockId::Water(Fluid::Fresh));
        assert!(shaft(&w));
        assert_eq!(w.visibility_epoch(), epoch);

        // Stone in it seals it.
        w.set_block([8, 5, 8], BlockId::Stone);
        assert!(!shaft(&w));
        assert!(w.visibility_epoch() > epoch);
    }

    // ---- helpers ----

    fn world_with_chunk_at_origin() -> ChunkStore {
        let mut w = ChunkStore::new();
        w.chunks.insert([0, 0, 0], Arc::new(Chunk::new()));
        w
    }

    /// Chunks inserted and left dark: lighting tests set light by hand.
    fn world_with(chunks: &[ChunkPos]) -> ChunkStore {
        let mut w = ChunkStore::new();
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

    fn load(w: &mut ChunkStore, pos: ChunkPos, chunk: Chunk) {
        w.insert_chunk(pos, chunk);
        w.relight_after_insert(pos);
    }

    /// The original relight, running the flood fill directly on the ChunkStore.
    /// The oracle for the region version.
    fn relight_reference(w: &mut ChunkStore, pos: ChunkPos) {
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
    fn mesh_input_reference(w: &ChunkStore, pos: ChunkPos) -> MeshInput {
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
                    let held = w.fluid(p).filter(|_| !block.is_water());
                    input.set_held_fluid(x, y, z, held);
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
        assert!(w.dirty.contains_key(&[0, 0, 0]));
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
            let mut w = ChunkStore::new();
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
        let mut w = ChunkStore::new();
        load(&mut w, [0, 0, 0], lamp_chunk());
        assert_eq!(w.block_light([10, 5, 5]), 10);
        assert_eq!(w.block_light([16, 5, 5]), 0); // unloaded
    }

    #[test]
    fn solid_neighbour_blocks_pulled_light() {
        let mut w = ChunkStore::new();
        load(&mut w, [0, 0, 0], lamp_chunk());
        load(&mut w, [1, 0, 0], Chunk::filled(BlockId::Stone));
        assert_eq!(w.block_light([16, 5, 5]), 0);
    }

    #[test]
    fn region_relight_matches_the_world_relight() {
        let build = |reference: bool| {
            let mut w = ChunkStore::new();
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
        let mut w = ChunkStore::new();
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
        let mut w = ChunkStore::new();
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
        let mut w = ChunkStore::new();
        w.insert_chunk([0, 0, 0], Chunk::new());
        w.insert_chunk([1, 0, 0], Chunk::new());
        w.take_dirty();

        w.remove_chunk([0, 0, 0]);
        let dirty: HashSet<_> = w.take_dirty().into_iter().collect();
        assert!(dirty.contains(&[0, 0, 0])); // so the renderer drops its mesh
        assert!(dirty.contains(&[1, 0, 0])); // so its border faces are redrawn
        assert!(w.versions([0, 0, 0]).is_none());
    }

    #[test]
    fn light_arriving_from_a_neighbour_dirties_the_receiving_chunk_and_the_lit_one() {
        let mut w = ChunkStore::new();
        load(&mut w, [0, 0, 0], lamp_chunk());
        load(&mut w, [1, 0, 0], Chunk::new());
        let dirty: HashSet<_> = w.take_dirty().into_iter().collect();
        assert!(dirty.contains(&[0, 0, 0]));
        assert!(dirty.contains(&[1, 0, 0]));
    }

    // ---- seasons ----

    #[test]
    fn a_new_day_remeshes_only_chunks_with_seasonal_plants() {
        let flower = worldgen::plants::Plant::ALL
            .iter()
            .map(|&p| BlockId::Plant(p))
            .find(|b| b.seasonal())
            .unwrap();
        let mut w = ChunkStore::new();
        let mut meadow = Chunk::new();
        meadow.set(3, 130, 3, flower);
        load(&mut w, [0, 0, 0], meadow);
        load(&mut w, [5, 0, 0], Chunk::new());
        w.take_dirty();
        let before = w.versions([0, 0, 0]);

        assert_eq!(w.mark_seasonal_dirty(), 1);
        assert_eq!(w.take_dirty(), vec![[0, 0, 0]]);
        assert_ne!(w.versions([0, 0, 0]), before, "jobs in flight go stale");
    }

    // ---- mesh input ----

    #[test]
    fn mesh_input_sees_neighbours_blocks_and_light() {
        let mut w = ChunkStore::new();
        let mut left = Chunk::new();
        left.set(15, 3, 3, BlockId::Stone); // world (-1, 3, 3)
        left.set(15, 8, 8, BlockId::Lamp); // world (-1, 8, 8)
        load(&mut w, [-1, 0, 0], left);
        load(&mut w, [0, 0, 0], Chunk::new());

        let i = w.mesh_input([0, 0, 0], ALL_SECTIONS).unwrap();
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
            base_groundwater: 0.0,
        };
        let mut w = ChunkStore::new();
        let mut middle = Chunk::new();
        middle.set_climate(0, 5, at(1.0));
        middle.set_climate(15, 5, at(2.0));
        let mut west = Chunk::new();
        west.set_climate(15, 5, at(-7.0));
        w.insert_chunk([0, 0, 0], middle);
        w.insert_chunk([-1, 0, 0], west);

        let i = w.mesh_input([0, 0, 0], ALL_SECTIONS).unwrap();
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
    fn mesh_input_for_an_unloaded_chunk_is_none() {
        assert!(
            ChunkStore::new()
                .mesh_input([5, 5, 5], ALL_SECTIONS)
                .is_none()
        );
    }

    #[test]
    fn slab_copy_matches_the_per_cell_reference_everywhere() {
        let mut w = ChunkStore::new();
        for z in -1..=1 {
            for y in -1..=1 {
                for x in -1..=1 {
                    // Plants holding water in each chunk's corners and middle, so the
                    // border copy of held water is checked on every side.
                    let mut chunk = test_chunk(0, [x, y, z]);
                    for (cx, cy, cz) in [
                        (0, 0, 0),
                        (CHUNK_X - 1, CHUNK_Y - 1, CHUNK_Z - 1),
                        (0, 200, CHUNK_Z - 1),
                        (CHUNK_X - 1, 200, 0),
                        (8, 200, 8),
                    ] {
                        chunk.set(cx, cy, cz, BlockId::TallGrass);
                        chunk.set_fluid(cx, cy, cz, Some(Fluid::Salt));
                    }
                    load(&mut w, [x, y, z], chunk);
                }
            }
        }
        load(&mut w, [5, 0, 5], test_chunk(0, [5, 0, 5])); // no neighbours

        for pos in [[0, 0, 0], [-1, -1, -1], [1, 1, 1], [5, 0, 5]] {
            let fast = w.mesh_input(pos, ALL_SECTIONS).unwrap();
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
                        assert_eq!(
                            fast.held_fluid(x, y, z),
                            slow.held_fluid(x, y, z),
                            "{pos:?} held water ({x},{y},{z})"
                        );
                    }
                }
            }
        }
    }

    // ---- versions ----

    #[test]
    fn every_change_gives_its_sections_a_new_version() {
        let mut w = ChunkStore::new();
        w.insert_chunk([0, 0, 0], Chunk::new());
        let inserted = w.versions([0, 0, 0]).unwrap();

        w.set_block([3, 3, 3], BlockId::Stone);
        let edited = w.versions([0, 0, 0]).unwrap();
        assert!(edited[0] > inserted[0], "meshes of it in flight are stale");
        assert_eq!(edited[1..], inserted[1..], "the others' aren't");

        w.set_block([3, 3, 3], BlockId::Stone); // no change
        assert_eq!(w.versions([0, 0, 0]), Some(edited), "a no-op edit doesn't");
    }

    #[test]
    fn versions_are_unique_across_chunks() {
        let mut w = ChunkStore::new();
        w.insert_chunk([0, 0, 0], Chunk::new());
        w.insert_chunk([9, 0, 0], Chunk::new());
        assert_ne!(w.versions([0, 0, 0]), w.versions([9, 0, 0]));
    }

    #[test]
    fn removing_an_unloaded_chunk_does_nothing() {
        let mut w = ChunkStore::new();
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
            nearest_in(set.iter().copied(), [0, 0, 0], 3, |_| true),
            vec![[1, 0, 0], [-2, 0, 0], [0, 0, 3]]
        );
        assert_eq!(
            nearest_in(set.iter().copied(), [0, 0, 0], 99, |_| true).len(),
            5
        );
        assert!(nearest_in(set.iter().copied(), [0, 0, 0], 0, |_| true).is_empty());
    }

    #[test]
    fn nearest_in_breaks_ties_by_position_and_skips_rejected_chunks() {
        let set: HashSet<ChunkPos> = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]].into();
        // All four are at distance 1: the order is by position, not HashSet order.
        assert_eq!(
            nearest_in(set.iter().copied(), [0, 0, 0], 4, |_| true),
            vec![[-1, 0, 0], [0, 0, -1], [0, 0, 1], [1, 0, 0]]
        );
        assert_eq!(
            nearest_in(set.iter().copied(), [0, 0, 0], 4, |p| p[0] == 0),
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
        let mut w = ChunkStore::new();
        load(&mut w, [0, 0, 0], Chunk::new());
        w.set_block([8, 50, 8], BlockId::Lamp);
        assert_eq!(w.block_light([8, 50, 8]), MAX_LIGHT);
        assert_eq!(w.block_light([11, 50, 8]), MAX_LIGHT - 3);

        w.set_block([8, 50, 8], BlockId::Air);
        assert_eq!(w.block_light([11, 50, 8]), 0);
    }

    #[test]
    fn an_edit_dirties_chunks_its_light_reaches_even_from_the_interior() {
        let mut w = ChunkStore::new();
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
        let mut w = ChunkStore::new();
        load(&mut w, [0, 0, 0], Chunk::new());
        assert_eq!(w.sky_light([5, 0, 5]), MAX_LIGHT);
    }

    #[test]
    fn a_block_at_the_top_of_the_world_shades_the_column_under_it() {
        let mut w = ChunkStore::new();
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

    // ---- water ----

    /// A chunk open to the sky with a column of grass tufts at (5, 100..=103, 5).
    fn grass_column() -> Chunk {
        let mut chunk = Chunk::new();
        for y in 100..=103 {
            chunk.set(5, y, 5, BlockId::TallGrass);
        }
        chunk
    }

    #[test]
    fn a_waterlogged_column_dims_the_sky_under_it_when_generated_so() {
        // Through a relight job (the path a newly loaded chunk takes).
        let mut w = ChunkStore::new();
        load(&mut w, [0, 0, 0], grass_column());
        assert_eq!(
            w.sky_light([5, 99, 5]),
            MAX_LIGHT,
            "grass alone lets it all through"
        );

        let mut wet = grass_column();
        for y in 100..=103 {
            wet.set_fluid(5, y, 5, Some(Fluid::Salt));
        }
        let mut w = ChunkStore::new();
        load(&mut w, [0, 0, 0], wet);
        assert!(w.sky_light([5, 99, 5]) < MAX_LIGHT, "dimmed by the water");
    }

    #[test]
    fn waterlogging_a_column_dims_the_sky_under_it_and_drying_it_undoes_that() {
        // Through edits (relight_cell over the store).
        let mut w = ChunkStore::new();
        load(&mut w, [0, 0, 0], grass_column());
        for y in 100..=103 {
            assert_eq!(w.set_fluid([5, y, 5], Some(Fluid::Fresh)), Some(true));
        }
        assert!(w.sky_light([5, 99, 5]) < MAX_LIGHT);
        assert_eq!(w.fluid([5, 101, 5]), Some(Fluid::Fresh));
        for y in 100..=103 {
            w.set_fluid([5, y, 5], None);
        }
        assert_eq!(w.sky_light([5, 99, 5]), MAX_LIGHT);
    }

    #[test]
    fn set_fluid_dirties_the_chunk_only_when_something_changes() {
        let mut w = world_with_chunk_at_origin();
        w.set_block([1, 1, 1], BlockId::TallGrass);
        w.take_dirty();
        assert_eq!(w.set_fluid([1, 1, 1], None), Some(true), "already dry");
        assert!(w.dirty.is_empty());
        assert_eq!(w.set_fluid([1, 1, 1], Some(Fluid::Fresh)), Some(true));
        assert!(w.dirty.contains_key(&[0, 0, 0]));
    }

    #[test]
    fn set_fluid_refuses_solid_blocks_and_unloaded_chunks() {
        let mut w = world_with_chunk_at_origin();
        w.set_block([1, 1, 1], BlockId::Stone);
        w.take_dirty();
        assert_eq!(w.set_fluid([1, 1, 1], Some(Fluid::Fresh)), Some(false));
        assert!(w.dirty.is_empty(), "nothing changed");
        assert_eq!(w.set_fluid([100, 1, 1], Some(Fluid::Fresh)), None);
        assert_eq!(w.fluid([100, 1, 1]), None);
    }

    // ---- relight jobs ----

    #[test]
    fn a_relight_never_touches_the_chunks_above_or_below() {
        // The region is one chunk high, so storing it must leave other layers alone.
        let mut w = ChunkStore::new();
        load(&mut w, [0, 1, 0], lamp_chunk());
        let before = w.block_light([14, CHUNK_Y as i32 + 5, 5]);
        assert_eq!(before, MAX_LIGHT - 1);

        load(&mut w, [0, 0, 0], Chunk::new());
        assert_eq!(w.block_light([14, CHUNK_Y as i32 + 5, 5]), before);
    }

    #[test]
    fn a_result_for_a_chunk_unloaded_meanwhile_is_applied_without_trouble() {
        let mut w = ChunkStore::new();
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
        let mut w = ChunkStore::new();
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
        let mut w = ChunkStore::new();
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
        let mut w = ChunkStore::new();
        w.insert_chunk([0, 0, 0], Chunk::filled(BlockId::Stone)); // nothing to light
        w.insert_chunk([5, 0, 0], Chunk::new()); // out of reach
        let before = Arc::clone(&w.lights[&[5, 0, 0]]);
        w.relight_after_insert([0, 0, 0]);
        assert!(Arc::ptr_eq(&before, &w.lights[&[5, 0, 0]]));
    }
}
