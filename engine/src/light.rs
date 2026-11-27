//! Light: per-chunk storage (block and sky), the flood fill, smoothing, and the
//! dirtying rule. Pure: no wgpu. Knows about positions and chunk sizes, not about
//! World or meshes.

use std::collections::VecDeque;

use crate::{
    chunk::{CHUNK_X, CHUNK_Y, CHUNK_Z, ChunkPos},
    world::split_world_pos,
};

/// The brightest a light level can be. Levels run from 0 (dark) to this, and light
/// loses one level for each block it travels.
pub const MAX_LIGHT: u8 = 15;

/// The six directions to a cell's face neighbours, as offsets: +x, -x, +y, -y, +z, -z.
pub const DIRS: [[i32; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

// ---- storage ----

/// The light levels of every cell in one chunk, in both channels.
///
/// Laid out the same way as the chunk's blocks, so a cell has the same index in both.
/// Positions are local to the chunk.
#[derive(Clone)]
pub struct ChunkLight {
    /// Block light 0..=15, one byte per cell for now. Same layout as Chunk's blocks.
    block: Vec<u8>,
    /// Sky light 0..=15, same layout.
    sky: Vec<u8>,
}

impl ChunkLight {
    /// Creates storage for one chunk with every cell dark in both channels.
    pub fn new() -> Self {
        Self {
            block: vec![0; CHUNK_X * CHUNK_Y * CHUNK_Z],
            sky: vec![0; CHUNK_X * CHUNK_Y * CHUNK_Z],
        }
    }

    /// Where a local position lives in the arrays. x varies fastest, same as
    /// `Chunk::index`. Doesn't check the range: callers do.
    ///
    /// * `x`, `y`, `z`: The local position.
    fn index(x: usize, y: usize, z: usize) -> usize {
        x + CHUNK_X * (y + CHUNK_Y * z)
    }

    /// Reads the block light at a local position.
    ///
    /// * `x`, `y`, `z`: The local position.
    ///
    /// Returns `None` if the position is outside the chunk.
    pub fn get(&self, x: usize, y: usize, z: usize) -> Option<u8> {
        if x < CHUNK_X && y < CHUNK_Y && z < CHUNK_Z {
            Some(self.block[Self::index(x, y, z)])
        } else {
            None
        }
    }

    /// Writes the block light at a local position.
    ///
    /// * `x`, `y`, `z`: The local position.
    /// * `level`: The new light level, at most [`MAX_LIGHT`].
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the chunk, or if `level` exceeds
    /// [`MAX_LIGHT`]: either is a bug.
    pub fn set(&mut self, x: usize, y: usize, z: usize, level: u8) {
        assert!(
            x < CHUNK_X && y < CHUNK_Y && z < CHUNK_Z,
            "set out of range"
        );
        assert!(level <= MAX_LIGHT, "light level {level} out of range");
        self.block[Self::index(x, y, z)] = level;
    }

    /// Reads the sky light at a local position.
    ///
    /// * `x`, `y`, `z`: The local position.
    ///
    /// Returns `None` if the position is outside the chunk.
    pub fn get_sky(&self, x: usize, y: usize, z: usize) -> Option<u8> {
        if x < CHUNK_X && y < CHUNK_Y && z < CHUNK_Z {
            Some(self.sky[Self::index(x, y, z)])
        } else {
            None
        }
    }

    /// Writes the sky light at a local position.
    ///
    /// * `x`, `y`, `z`: The local position.
    /// * `level`: The new light level, at most [`MAX_LIGHT`].
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the chunk, or if `level` exceeds
    /// [`MAX_LIGHT`]: either is a bug.
    pub fn set_sky(&mut self, x: usize, y: usize, z: usize, level: u8) {
        assert!(
            x < CHUNK_X && y < CHUNK_Y && z < CHUNK_Z,
            "set_sky out of range"
        );
        assert!(level <= MAX_LIGHT, "sky level {level} out of range");
        self.sky[Self::index(x, y, z)] = level;
    }
}

impl Default for ChunkLight {
    fn default() -> Self {
        Self::new()
    }
}

// ---- channels and propagation ----

/// The two kinds of light. They spread by the same flood fill and never read each other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Channel {
    /// Light from emitting blocks such as lamps. It spreads in every direction and
    /// loses one level per block.
    Block,
    /// Light from the sky. It enters from the top of the world and falls straight
    /// down without losing strength.
    Sky,
}

/// The level a neighbouring cell receives from a lit cell.
///
/// Full sky light going straight down keeps its level (sunlight doesn't dim in clear
/// air); everything else loses one.
///
/// * `level`: The level of the cell the light is leaving.
/// * `dir`: The direction to the neighbour, one of [`DIRS`].
/// * `channel`: Which kind of light is spreading.
///
/// Returns the level the neighbour would be lit to. Never goes below 0.
pub fn propagated(level: u8, dir: [i32; 3], channel: Channel) -> u8 {
    if matches!(channel, Channel::Sky) && dir == [0, -1, 0] && level == MAX_LIGHT {
        MAX_LIGHT
    } else {
        level.saturating_sub(1)
    }
}

// ---- the grid the flood fill runs on ----

/// World-coordinate view of the voxel data the flood fill needs.
///
/// The flood fill is written against this trait, not against `World`, so the same
/// code runs on the world itself, on a flat [`LightRegion`] copy for worker threads,
/// and on small test grids. Anything outside what the grid holds should read as
/// opaque and dark.
pub trait LightGrid {
    /// Whether the cell blocks light.
    ///
    /// * `pos`: The cell, in world coordinates.
    fn is_opaque(&self, pos: [i32; 3]) -> bool;

    /// The block light level of a cell.
    ///
    /// * `pos`: The cell, in world coordinates.
    fn block_light(&self, pos: [i32; 3]) -> u8;

    /// Sets the block light level of a cell.
    ///
    /// * `pos`: The cell, in world coordinates.
    /// * `level`: The new level, at most [`MAX_LIGHT`].
    fn set_block_light(&mut self, pos: [i32; 3], level: u8);

    /// The sky light level of a cell.
    ///
    /// * `pos`: The cell, in world coordinates.
    fn sky_light(&self, pos: [i32; 3]) -> u8;

    /// Sets the sky light level of a cell.
    ///
    /// * `pos`: The cell, in world coordinates.
    /// * `level`: The new level, at most [`MAX_LIGHT`].
    fn set_sky_light(&mut self, pos: [i32; 3], level: u8);

    /// The level in whichever channel is asked for.
    ///
    /// * `pos`: The cell, in world coordinates.
    /// * `channel`: Which kind of light to read.
    fn light(&self, pos: [i32; 3], channel: Channel) -> u8 {
        match channel {
            Channel::Block => self.block_light(pos),
            Channel::Sky => self.sky_light(pos),
        }
    }

    /// Sets the level in whichever channel is asked for.
    ///
    /// * `pos`: The cell, in world coordinates.
    /// * `channel`: Which kind of light to write.
    /// * `level`: The new level, at most [`MAX_LIGHT`].
    fn set_light(&mut self, pos: [i32; 3], channel: Channel, level: u8) {
        match channel {
            Channel::Block => self.set_block_light(pos, level),
            Channel::Sky => self.set_sky_light(pos, level),
        }
    }
}

/// Fixes the light in one channel after a single cell has changed.
///
/// First takes away the light the cell used to supply, un-lighting every cell that
/// could only have been lit through it. Then it gives the cell its own light, if the
/// new block emits any, and spreads again from whatever brighter light was found
/// around the edges, so cells that were also lit from elsewhere fill back in.
///
/// Handles every kind of edit: breaking a block, placing one, and placing or removing
/// a light source.
///
/// * `grid`: The grid to fix. Its opacity must ALREADY show the new block.
/// * `pos`: The cell that changed, in world coordinates.
/// * `channel`: Which kind of light to fix. Run it once for each channel.
/// * `emits`: The level the new block gives off by itself in this channel: a lamp's
///   emission for `Block`, [`MAX_LIGHT`] for `Sky` if `pos` is an open cell at the top
///   of the world, otherwise 0.
///
/// Returns every position whose level changed. A position can appear more than once.
pub fn relight_cell(
    grid: &mut impl LightGrid,
    pos: [i32; 3],
    channel: Channel,
    emits: u8,
) -> Vec<[i32; 3]> {
    let mut changed = Vec::new();
    let mut seeds = Vec::new();

    // 1. Take away whatever pos was supplying.
    let old = grid.light(pos, channel);
    if old > 0 {
        grid.set_light(pos, channel, 0);
        changed.push(pos);
        let mut queue = VecDeque::from([(pos, old)]);
        while let Some((p, level)) = queue.pop_front() {
            for dir in DIRS {
                let n = [p[0] + dir[0], p[1] + dir[1], p[2] + dir[2]];
                let n_level = grid.light(n, channel);
                if n_level == 0 {
                    continue;
                }

                if grid.is_opaque(n) {
                    // Opaque but lit: an emitter. Never removed; it re-lights its
                    // surroundings in the refill below.
                    seeds.push(n);
                } else if n_level <= propagated(level, dir, channel) {
                    // Could only have been lit by p: remove it and keep going.
                    grid.set_light(n, channel, 0);
                    changed.push(n);
                    queue.push_back((n, n_level));
                } else {
                    // Brighter than p could have made it, so something else lights it.
                    seeds.push(n);
                }
            }
        }
    }

    // 2. What the new block gives off itself.
    if emits > 0 {
        grid.set_light(pos, channel, emits);
        changed.push(pos);
        seeds.push(pos);
    }

    // 3. Light already around pos can flow into it.
    for dir in DIRS {
        let n = [pos[0] + dir[0], pos[1] + dir[1], pos[2] + dir[2]];
        if grid.light(n, channel) > 1 {
            seeds.push(n);
        }
    }

    // 4. Fill the dark pocket back in from the edges.
    changed.extend(spread_channel(grid, &seeds, channel));
    changed
}

/// Spreads one channel's light outward from some starting cells.
///
/// A flood fill: each cell passes light to its open neighbours, which keep it only if
/// it's brighter than what they already have, and so on. Light only ever goes up
/// here, so the result doesn't depend on the order cells are processed in.
///
/// * `grid`: The grid to light.
/// * `seeds`: The cells to spread from. Each seed's level must ALREADY be set in the
///   grid.
/// * `channel`: Which kind of light to spread.
///
/// Returns every position whose level changed (a cell raised more than once can
/// appear more than once). The seeds themselves aren't included.
pub fn spread_channel(
    grid: &mut impl LightGrid,
    seeds: &[[i32; 3]],
    channel: Channel,
) -> Vec<[i32; 3]> {
    let mut queue: VecDeque<[i32; 3]> = seeds.iter().copied().collect();
    let mut changed: Vec<[i32; 3]> = Vec::new();
    while let Some(pos) = queue.pop_front() {
        let level = grid.light(pos, channel);
        if level <= 1 {
            continue;
        }

        for dir in DIRS {
            let n_pos = [pos[0] + dir[0], pos[1] + dir[1], pos[2] + dir[2]];
            if grid.is_opaque(n_pos) {
                continue;
            }
            let next_level = propagated(level, dir, channel);
            if next_level > grid.light(n_pos, channel) {
                grid.set_light(n_pos, channel, next_level);
                changed.push(n_pos);
                queue.push_back(n_pos);
            }
        }
    }

    changed
}

/// Block light: [`spread_channel`] on the block channel.
///
/// * `grid`: The grid to light.
/// * `seeds`: The cells to spread from, with their levels already set.
///
/// Returns every position whose level changed.
#[allow(dead_code)]
pub fn spread(grid: &mut impl LightGrid, seeds: &[[i32; 3]]) -> Vec<[i32; 3]> {
    spread_channel(grid, seeds, Channel::Block)
}

// ---- a flat copy of the 27 chunks around one chunk ----

/// Width of a [`LightRegion`], in blocks along x: three chunks.
const RX: usize = 3 * CHUNK_X;
/// Height of a [`LightRegion`], in blocks along y: three chunks.
const RY: usize = CHUNK_Y;
/// Depth of a [`LightRegion`], in blocks along z: three chunks.
const RZ: usize = 3 * CHUNK_Z;

/// A flat copy of the 27 chunks around one chunk: opacity, block light and sky light.
///
/// Everything a relight can touch is inside it (reach 15 < chunk width 16), and
/// indexing it needs no hashing, which is what makes relighting cheap. It owns its
/// data, so it can be handed to a worker thread.
pub struct LightRegion {
    /// World position of the region's minimum corner.
    origin: [i32; 3],
    /// Whether each cell blocks light.
    opaque: Vec<bool>,
    /// Block light of each cell.
    light: Vec<u8>,
    /// Sky light of each cell.
    sky: Vec<u8>,
}

impl LightRegion {
    /// Creates a region with every cell opaque and dark, same as unloaded space in
    /// the `World` impl. Fill in the loaded chunks with [`LightRegion::set_cell`].
    ///
    /// * `origin`: The world position of the region's minimum corner.
    pub fn new(origin: [i32; 3]) -> Self {
        Self {
            origin,
            opaque: vec![true; RX * RY * RZ],
            light: vec![0; RX * RY * RZ],
            sky: vec![0; RX * RY * RZ],
        }
    }

    /// Where a world position lives in the arrays.
    ///
    /// * `pos`: The position, in world coordinates.
    ///
    /// Returns `None` if `pos` is outside the region.
    fn index(&self, pos: [i32; 3]) -> Option<usize> {
        let l = [
            pos[0] - self.origin[0],
            pos[1] - self.origin[1],
            pos[2] - self.origin[2],
        ];
        if (0..RX as i32).contains(&l[0])
            && (0..RY as i32).contains(&l[1])
            && (0..RZ as i32).contains(&l[2])
        {
            Some(l[0] as usize + RX * (l[1] as usize + RY * l[2] as usize))
        } else {
            None
        }
    }

    /// Sets a cell's opacity and block light, and resets its sky light to dark.
    /// Set sky light afterwards with `set_sky_light` if the cell has any.
    ///
    /// * `pos`: The cell, in world coordinates.
    /// * `opaque`: Whether the cell blocks light.
    /// * `light`: The cell's block light level.
    ///
    /// # Panics
    ///
    /// Panics if `pos` is outside the region.
    pub fn set_cell(&mut self, pos: [i32; 3], opaque: bool, light: u8) {
        let i = self.index(pos).expect("set_cell outside the region");
        self.opaque[i] = opaque;
        self.light[i] = light;
        self.sky[i] = 0;
    }
}

/// The region as a flood fill grid. Anything outside it reads as opaque and dark, so
/// light stops at the edge instead of leaving.
impl LightGrid for LightRegion {
    fn is_opaque(&self, pos: [i32; 3]) -> bool {
        self.index(pos).is_none_or(|i| self.opaque[i]) // outside: opaque
    }

    fn block_light(&self, pos: [i32; 3]) -> u8 {
        self.index(pos).map_or(0, |i| self.light[i]) // outside: dark
    }

    /// # Panics
    ///
    /// Panics if `pos` is outside the region: the flood fill never writes into opaque
    /// cells, and everything outside the region is opaque.
    fn set_block_light(&mut self, pos: [i32; 3], level: u8) {
        let i = self
            .index(pos)
            .expect("set_block_light outside the region: spread should have stopped at it");
        self.light[i] = level;
    }

    fn sky_light(&self, pos: [i32; 3]) -> u8 {
        self.index(pos).map_or(0, |i| self.sky[i]) // outside: dark
    }

    /// # Panics
    ///
    /// Panics if `pos` is outside the region: the flood fill never writes into opaque
    /// cells, and everything outside the region is opaque.
    fn set_sky_light(&mut self, pos: [i32; 3], level: u8) {
        let i = self
            .index(pos)
            .expect("set_sky_light outside the region: spread should have stopped at it");
        self.sky[i] = level;
    }
}

// ---- the relight pass ----

/// Finds the cells just outside a chunk's faces that carry light into it.
///
/// These are the cells immediately beyond the chunk's six faces that already hold
/// light above 1 in the channel: seeds that carry light already in the world into
/// the chunk.
///
/// * `grid`: The grid to look in.
/// * `center`: The chunk whose faces to look beyond.
/// * `channel`: Which kind of light to look for.
///
/// Returns the positions of those cells, in world coordinates.
fn face_pull_seeds(grid: &impl LightGrid, center: ChunkPos, channel: Channel) -> Vec<[i32; 3]> {
    let origin = [
        center[0] * CHUNK_X as i32,
        center[1] * CHUNK_Y as i32,
        center[2] * CHUNK_Z as i32,
    ];
    let size = [CHUNK_X as i32, CHUNK_Y as i32, CHUNK_Z as i32];
    let mut seeds = Vec::new();

    for dir in DIRS {
        let axis = (0..3).find(|&a| dir[a] != 0).unwrap();
        let (u, v) = match axis {
            0 => (1, 2),
            1 => (0, 2),
            _ => (0, 1),
        };
        let fixed = if dir[axis] > 0 { size[axis] - 1 } else { 0 };
        for a in 0..size[u] {
            for b in 0..size[v] {
                let mut local = [0; 3];
                local[axis] = fixed;
                local[u] = a;
                local[v] = b;
                let outside = [
                    origin[0] + local[0] + dir[0],
                    origin[1] + local[1] + dir[1],
                    origin[2] + local[2] + dir[2],
                ];
                if grid.light(outside, channel) > 1 {
                    seeds.push(outside);
                }
            }
        }
    }
    seeds
}

/// Lights a whole chunk, in both channels.
///
/// Block light: `emitters` (world position and level) light their own cells, light
/// just outside the six faces is pulled in, and it all spreads.
///
/// Sky light: every open cell in the chunk's top layer is seeded with full light (this
/// assumes the chunk reaches the top of the world, as full-height columns do), light
/// just outside the faces is pulled in, and it spreads with full light falling straight
/// down without loss.
///
/// Pure: it needs no `World`, so it can run on a worker thread.
///
/// * `region`: The 27 chunks around `center`, so a pull or a spread never reaches
///   outside it.
/// * `center`: The chunk to light.
/// * `emitters`: The light sources inside `center`, as world position and level.
///
/// Returns every position whose level changed, in either channel.
pub fn relight_region(
    region: &mut LightRegion,
    center: ChunkPos,
    emitters: &[([i32; 3], u8)],
) -> Vec<[i32; 3]> {
    let origin = [
        center[0] * CHUNK_X as i32,
        center[1] * CHUNK_Y as i32,
        center[2] * CHUNK_Z as i32,
    ];

    // Block light.
    let mut block_seeds: Vec<[i32; 3]> = Vec::new();
    for &(pos, level) in emitters {
        region.set_block_light(pos, level);
        block_seeds.push(pos);
    }
    block_seeds.extend(face_pull_seeds(&*region, center, Channel::Block));
    let mut changed = spread_channel(region, &block_seeds, Channel::Block);

    // Sky light.
    let top = origin[1] + CHUNK_Y as i32 - 1;
    let mut sky_seeds: Vec<[i32; 3]> = Vec::new();
    for z in 0..CHUNK_Z as i32 {
        for x in 0..CHUNK_X as i32 {
            let pos = [origin[0] + x, top, origin[2] + z];
            if !region.is_opaque(pos) {
                region.set_sky_light(pos, MAX_LIGHT);
                sky_seeds.push(pos);
            }
        }
    }
    sky_seeds.extend(face_pull_seeds(&*region, center, Channel::Sky));
    changed.extend(spread_channel(region, &sky_seeds, Channel::Sky));

    changed
}

// ---- smoothing ----

/// Light at one face corner, averaged from the cells around it, in levels
/// (fractional).
///
/// Opaque cells are left out of the average rather than counted as dark, and the
/// diagonal is ignored when both sides are opaque, since no light can reach it
/// except through a wall. Works for either channel.
///
/// * `front`: The light of the cell directly in front of the face.
/// * `side1`: The first cell beside the corner, or `None` if it's opaque.
/// * `side2`: The second cell beside the corner, or `None` if it's opaque.
/// * `corner`: The cell diagonal to the corner, or `None` if it's opaque.
///
/// Returns the average level, from 0.0 to [`MAX_LIGHT`].
pub fn smooth_level(front: u8, side1: Option<u8>, side2: Option<u8>, corner: Option<u8>) -> f32 {
    let mut count: u8 = 1;
    let mut sum: u8 = front;

    if let Some(s1) = side1 {
        count += 1;
        sum += s1;
    }

    if let Some(s2) = side2 {
        count += 1;
        sum += s2;
    }

    if let Some(c) = corner
        && !(side1.is_none() && side2.is_none())
    {
        count += 1;
        sum += c;
    }

    sum as f32 / count as f32
}

// ---- which chunks need remeshing ----

/// Finds the chunks whose mesh reads a given cell.
///
/// A chunk's mesh includes a one-cell border of its neighbours, so a change at the
/// edge of a chunk affects the neighbours as well as its own chunk. That's its own
/// chunk, plus every neighbour whose one-cell border includes the position: 1 chunk
/// in the interior, up to 8 at a corner.
///
/// * `pos`: The changed cell, in world coordinates. It may be a block or a light
///   change.
///
/// Returns the chunk positions, including the cell's own chunk, whether or not they
/// are loaded.
pub fn chunks_affected_by(pos: [i32; 3]) -> impl Iterator<Item = ChunkPos> {
    let (chunk, local) = split_world_pos(pos);
    let sizes = [CHUNK_X, CHUNK_Y, CHUNK_Z];

    // Per axis, the offsets to visit: our own chunk (0), extended by one chunk
    // towards whichever edge the cell sits on.
    let range = |a: usize| -> (i32, i32) {
        let low = if local[a] == 0 { -1 } else { 0 };
        let high = if local[a] == sizes[a] - 1 { 1 } else { 0 };
        (low, high)
    };
    let (x0, x1) = range(0);
    let (y0, y1) = range(1);
    let (z0, z1) = range(2);

    (x0..=x1).flat_map(move |dx| {
        (y0..=y1).flat_map(move |dy| {
            (z0..=z1).map(move |dz| [chunk[0] + dx, chunk[1] + dy, chunk[2] + dz])
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- a small test grid ----

    /// Side length of [`TestGrid`]. y = N - 1 is the top of its world.
    const N: i32 = 12;

    /// A small open box for testing the flood fill: everything outside it is opaque
    /// and dark, like unloaded space. It also remembers what each cell emits, so it
    /// can be relit from scratch to check the incremental relight against.
    #[derive(Clone)]
    struct TestGrid {
        opaque: Vec<bool>,
        emission: Vec<u8>,
        block: Vec<u8>,
        sky: Vec<u8>,
    }

    impl TestGrid {
        fn open() -> Self {
            let len = (N * N * N) as usize;
            Self {
                opaque: vec![false; len],
                emission: vec![0; len],
                block: vec![0; len],
                sky: vec![0; len],
            }
        }

        fn index(pos: [i32; 3]) -> Option<usize> {
            pos.iter()
                .all(|c| (0..N).contains(c))
                .then(|| (pos[0] + N * (pos[1] + N * pos[2])) as usize)
        }

        fn positions() -> impl Iterator<Item = [i32; 3]> {
            (0..N).flat_map(|z| (0..N).flat_map(move |y| (0..N).map(move |x| [x, y, z])))
        }

        /// Sets a cell's block without touching any light.
        fn put(&mut self, pos: [i32; 3], opaque: bool, emission: u8) {
            let i = Self::index(pos).unwrap();
            self.opaque[i] = opaque;
            self.emission[i] = emission;
        }

        /// What `relight_cell` should be told the cell gives off in `channel`.
        fn emits(&self, pos: [i32; 3], channel: Channel) -> u8 {
            let i = Self::index(pos).unwrap();
            match channel {
                Channel::Block => self.emission[i],
                Channel::Sky if !self.opaque[i] && pos[1] == N - 1 => MAX_LIGHT,
                Channel::Sky => 0,
            }
        }

        /// The same blocks, with light computed from nothing: the right answer.
        fn lit_from_scratch(&self) -> Self {
            let mut g = self.clone();
            g.block.fill(0);
            g.sky.fill(0);
            for channel in [Channel::Block, Channel::Sky] {
                let mut seeds = Vec::new();
                for pos in Self::positions() {
                    let level = g.emits(pos, channel);
                    if level > 0 {
                        g.set_light(pos, channel, level);
                        seeds.push(pos);
                    }
                }
                spread_channel(&mut g, &seeds, channel);
            }
            g
        }

        /// Changes a block and relights both channels incrementally, the way an edit in
        /// the world does. Returns every position `relight_cell` reported.
        fn edit(&mut self, pos: [i32; 3], opaque: bool, emission: u8) -> Vec<[i32; 3]> {
            self.put(pos, opaque, emission);
            let mut changed = Vec::new();
            for channel in [Channel::Block, Channel::Sky] {
                let emits = self.emits(pos, channel);
                changed.extend(relight_cell(self, pos, channel, emits));
            }
            changed
        }

        /// Panics, naming the first wrong cell, unless the light matches a full relight.
        fn assert_matches_scratch(&self) {
            let expected = self.lit_from_scratch();
            for pos in Self::positions() {
                for channel in [Channel::Block, Channel::Sky] {
                    assert_eq!(
                        self.light(pos, channel),
                        expected.light(pos, channel),
                        "{channel:?} light at {pos:?}"
                    );
                }
            }
        }
    }

    impl LightGrid for TestGrid {
        fn is_opaque(&self, pos: [i32; 3]) -> bool {
            Self::index(pos).is_none_or(|i| self.opaque[i])
        }
        fn block_light(&self, pos: [i32; 3]) -> u8 {
            Self::index(pos).map_or(0, |i| self.block[i])
        }
        fn set_block_light(&mut self, pos: [i32; 3], level: u8) {
            self.block[Self::index(pos).expect("wrote outside the test grid")] = level;
        }
        fn sky_light(&self, pos: [i32; 3]) -> u8 {
            Self::index(pos).map_or(0, |i| self.sky[i])
        }
        fn set_sky_light(&mut self, pos: [i32; 3], level: u8) {
            self.sky[Self::index(pos).expect("wrote outside the test grid")] = level;
        }
    }

    fn manhattan(a: [i32; 3], b: [i32; 3]) -> i32 {
        (0..3).map(|i| (a[i] - b[i]).abs()).sum()
    }

    // ---- ChunkLight ----

    #[test]
    fn new_chunk_light_is_dark_in_both_channels() {
        let l = ChunkLight::new();
        for (x, y, z) in [
            (0, 0, 0),
            (CHUNK_X - 1, CHUNK_Y - 1, CHUNK_Z - 1),
            (5, 70, 9),
        ] {
            assert_eq!(l.get(x, y, z), Some(0));
            assert_eq!(l.get_sky(x, y, z), Some(0));
        }
    }

    #[test]
    fn block_and_sky_channels_are_stored_separately() {
        let mut l = ChunkLight::new();
        l.set(3, 70, 9, 12);
        assert_eq!((l.get(3, 70, 9), l.get_sky(3, 70, 9)), (Some(12), Some(0)));
        l.set_sky(3, 70, 9, 5);
        assert_eq!((l.get(3, 70, 9), l.get_sky(3, 70, 9)), (Some(12), Some(5)));
        assert_eq!(l.get(4, 70, 9), Some(0), "neighbours untouched");
    }

    #[test]
    fn chunk_light_uses_the_same_layout_as_chunk() {
        // x fastest, then y, then z: the mesher reads blocks and light by one index.
        assert_eq!(ChunkLight::index(1, 0, 0), 1);
        assert_eq!(ChunkLight::index(0, 1, 0), CHUNK_X);
        assert_eq!(ChunkLight::index(0, 0, 1), CHUNK_X * CHUNK_Y);
    }

    #[test]
    fn chunk_light_reads_outside_the_chunk_as_none() {
        let l = ChunkLight::new();
        for (x, y, z) in [(CHUNK_X, 0, 0), (0, CHUNK_Y, 0), (0, 0, CHUNK_Z)] {
            assert_eq!(l.get(x, y, z), None);
            assert_eq!(l.get_sky(x, y, z), None);
        }
    }

    #[test]
    #[should_panic(expected = "light level 16 out of range")]
    fn block_light_above_max_panics() {
        ChunkLight::new().set(0, 0, 0, MAX_LIGHT + 1);
    }

    #[test]
    #[should_panic(expected = "sky level 16 out of range")]
    fn sky_light_above_max_panics() {
        ChunkLight::new().set_sky(0, 0, 0, MAX_LIGHT + 1);
    }

    #[test]
    #[should_panic(expected = "set out of range")]
    fn setting_light_outside_the_chunk_panics() {
        ChunkLight::new().set(0, CHUNK_Y, 0, 1);
    }

    // ---- DIRS and propagated ----

    #[test]
    fn dirs_are_the_six_unit_steps_in_opposite_pairs() {
        for (i, d) in DIRS.iter().enumerate() {
            assert_eq!(d.iter().map(|c| c.abs()).sum::<i32>(), 1, "{d:?}");
            let opposite = [-d[0], -d[1], -d[2]];
            assert!(DIRS.contains(&opposite), "{d:?} has no opposite");
            assert!(!DIRS[i + 1..].contains(d), "{d:?} is listed twice");
        }
    }

    #[test]
    fn block_light_loses_one_level_in_every_direction() {
        for dir in DIRS {
            assert_eq!(propagated(MAX_LIGHT, dir, Channel::Block), MAX_LIGHT - 1);
            assert_eq!(propagated(7, dir, Channel::Block), 6);
        }
    }

    #[test]
    fn only_full_sky_light_falling_straight_down_keeps_its_level() {
        let down = [0, -1, 0];
        assert_eq!(propagated(MAX_LIGHT, down, Channel::Sky), MAX_LIGHT);
        assert_eq!(propagated(MAX_LIGHT - 1, down, Channel::Sky), MAX_LIGHT - 2);
        for dir in DIRS.into_iter().filter(|&d| d != down) {
            assert_eq!(
                propagated(MAX_LIGHT, dir, Channel::Sky),
                MAX_LIGHT - 1,
                "{dir:?}"
            );
        }
    }

    #[test]
    fn propagated_light_never_goes_below_zero() {
        for channel in [Channel::Block, Channel::Sky] {
            for dir in DIRS {
                assert_eq!(propagated(0, dir, channel), 0);
            }
        }
    }

    // ---- LightGrid's provided methods ----

    #[test]
    fn light_and_set_light_route_to_the_right_channel() {
        let mut g = TestGrid::open();
        g.set_light([1, 1, 1], Channel::Sky, 9);
        assert_eq!((g.block_light([1, 1, 1]), g.sky_light([1, 1, 1])), (0, 9));
        g.set_light([1, 1, 1], Channel::Block, 4);
        assert_eq!(g.light([1, 1, 1], Channel::Block), 4);
        assert_eq!(g.light([1, 1, 1], Channel::Sky), 9);
    }

    // ---- spread_channel ----

    #[test]
    fn a_lamp_in_open_space_dims_by_one_per_block_walked() {
        let mut g = TestGrid::open();
        let lamp = [6, 6, 6];
        g.put(lamp, true, MAX_LIGHT);
        g.set_block_light(lamp, MAX_LIGHT);
        spread(&mut g, &[lamp]);
        for pos in TestGrid::positions().filter(|&p| p != lamp) {
            let expected = (MAX_LIGHT as i32 - manhattan(pos, lamp)).max(0) as u8;
            assert_eq!(g.block_light(pos), expected, "{pos:?}");
        }
    }

    #[test]
    fn light_does_not_pass_through_walls() {
        // A lamp sealed in a hollow box: nothing outside the shell is lit.
        let mut g = TestGrid::open();
        let lamp = [6, 6, 6];
        for pos in TestGrid::positions() {
            if (0..3).map(|i| (pos[i] - lamp[i]).abs()).max() == Some(2) {
                g.put(pos, true, 0);
            }
        }
        g.put(lamp, true, MAX_LIGHT);
        g.set_block_light(lamp, MAX_LIGHT);
        spread(&mut g, &[lamp]);

        assert_eq!(g.block_light([7, 6, 6]), MAX_LIGHT - 1, "inside is lit");
        assert_eq!(g.block_light([8, 6, 6]), 0, "the shell itself stays dark");
        assert_eq!(g.block_light([9, 6, 6]), 0, "outside stays dark");
    }

    #[test]
    fn light_walks_around_an_obstacle() {
        // A wall at x = 6 with one gap: the cell straight behind it is lit by the
        // long way round, through the gap.
        let mut g = TestGrid::open();
        for z in 0..N {
            for y in 0..N {
                if (y, z) != (6, 9) {
                    g.put([6, y, z], true, 0);
                }
            }
        }
        let lamp = [5, 6, 6];
        g.set_block_light(lamp, MAX_LIGHT);
        spread(&mut g, &[lamp]);
        // Lamp -> (5,6,9): 3 steps, through the gap (6,6,9): 1, then back to (7,6,6): 4.
        assert_eq!(g.block_light([7, 6, 6]), MAX_LIGHT - 8);
    }

    #[test]
    fn spread_reports_what_changed_but_not_the_seeds() {
        let mut g = TestGrid::open();
        let lamp = [6, 6, 6];
        g.set_block_light(lamp, 3);
        let changed = spread(&mut g, &[lamp]);
        assert!(!changed.contains(&lamp));
        let mut lit: Vec<_> = TestGrid::positions()
            .filter(|&p| p != lamp && g.block_light(p) > 0)
            .collect();
        let mut changed = changed;
        changed.sort();
        changed.dedup();
        lit.sort();
        assert_eq!(changed, lit);
    }

    #[test]
    fn spread_never_dims_brighter_light() {
        let mut g = TestGrid::open();
        let bright = [3, 6, 6];
        g.set_block_light(bright, MAX_LIGHT);
        spread(&mut g, &[bright]);
        let before = g.block.clone();

        let dim = [5, 6, 6]; // already 13 from the bright lamp
        g.set_block_light(dim, 13);
        assert!(spread(&mut g, &[dim]).is_empty());
        assert_eq!(g.block, before);
    }

    #[test]
    fn seed_order_does_not_change_the_result() {
        let lamps = [[2, 2, 2], [9, 4, 7], [5, 10, 1]];
        let lit = |order: &[[i32; 3]]| {
            let mut g = TestGrid::open();
            for &p in order {
                g.set_block_light(p, MAX_LIGHT);
            }
            spread(&mut g, order);
            g.block
        };
        let forwards = lit(&lamps);
        let mut backwards = lamps;
        backwards.reverse();
        assert_eq!(forwards, lit(&backwards));
    }

    #[test]
    fn open_sky_falls_to_the_bottom_at_full_strength() {
        let g = TestGrid::open().lit_from_scratch();
        for pos in TestGrid::positions() {
            assert_eq!(g.sky_light(pos), MAX_LIGHT, "{pos:?}");
        }
    }

    #[test]
    fn sky_under_a_roof_only_comes_in_from_the_side() {
        // A roof over x < 6, so the cells under it see the sky only sideways, and
        // lose a level for every block they are from the open edge.
        let mut g = TestGrid::open();
        for z in 0..N {
            for x in 0..6 {
                g.put([x, 8, z], true, 0);
            }
        }
        let g = g.lit_from_scratch();
        assert_eq!(g.sky_light([6, 0, 5]), MAX_LIGHT, "open column");
        assert_eq!(g.sky_light([5, 0, 5]), MAX_LIGHT - 1);
        assert_eq!(g.sky_light([2, 3, 5]), MAX_LIGHT - 4);
        assert_eq!(g.sky_light([2, 10, 5]), MAX_LIGHT, "above the roof");
    }

    // ---- relight_cell ----

    #[test]
    fn placing_a_lamp_lights_its_surroundings() {
        let mut g = TestGrid::open().lit_from_scratch();
        g.edit([6, 6, 6], true, MAX_LIGHT);
        assert_eq!(g.block_light([7, 6, 6]), MAX_LIGHT - 1);
        g.assert_matches_scratch();
    }

    #[test]
    fn breaking_the_only_lamp_leaves_it_dark() {
        let mut g = TestGrid::open().lit_from_scratch();
        g.edit([6, 6, 6], true, MAX_LIGHT);
        g.edit([6, 6, 6], false, 0);
        assert!(g.block.iter().all(|&l| l == 0));
        g.assert_matches_scratch();
    }

    #[test]
    fn breaking_one_of_two_lamps_keeps_the_others_light() {
        // The removal must stop where the other lamp's light is brighter, and refill
        // the gap from there.
        let mut g = TestGrid::open().lit_from_scratch();
        g.edit([3, 6, 6], true, MAX_LIGHT);
        g.edit([8, 6, 6], true, MAX_LIGHT);
        g.edit([3, 6, 6], false, 0);
        assert_eq!(
            g.block_light([3, 6, 6]),
            MAX_LIGHT - 5,
            "lit by the remaining lamp"
        );
        g.assert_matches_scratch();
    }

    #[test]
    fn a_dimmer_lamp_replacing_a_brighter_one_shrinks_the_light() {
        let mut g = TestGrid::open().lit_from_scratch();
        g.edit([6, 6, 6], true, MAX_LIGHT);
        g.edit([6, 6, 6], true, 5);
        assert_eq!(g.block_light([7, 6, 6]), 4);
        g.assert_matches_scratch();
    }

    #[test]
    fn placing_a_wall_cuts_off_light() {
        let mut g = TestGrid::open().lit_from_scratch();
        g.edit([2, 6, 6], true, MAX_LIGHT);
        g.edit([3, 6, 6], true, 0);
        g.assert_matches_scratch();
    }

    #[test]
    fn breaking_a_wall_lets_light_through() {
        let mut g = TestGrid::open();
        g.put([3, 6, 6], true, 0);
        let mut g = g.lit_from_scratch();
        g.edit([2, 6, 6], true, MAX_LIGHT);
        g.edit([3, 6, 6], false, 0);
        assert_eq!(g.block_light([3, 6, 6]), MAX_LIGHT - 1);
        g.assert_matches_scratch();
    }

    #[test]
    fn a_block_at_the_top_shades_the_column_below() {
        let mut g = TestGrid::open().lit_from_scratch();
        g.edit([6, N - 1, 6], true, 0);
        assert_eq!(
            g.sky_light([6, 0, 6]),
            MAX_LIGHT - 1,
            "lit from the side now"
        );
        g.assert_matches_scratch();
    }

    #[test]
    fn breaking_the_top_block_lets_full_sky_back_down() {
        let mut g = TestGrid::open();
        g.put([6, N - 1, 6], true, 0);
        let mut g = g.lit_from_scratch();
        g.edit([6, N - 1, 6], false, 0);
        assert_eq!(g.sky_light([6, 0, 6]), MAX_LIGHT);
        g.assert_matches_scratch();
    }

    #[test]
    fn closing_a_skylight_darkens_the_room_under_it() {
        // A sealed roof with one hole: closing the hole removes all sky light under it.
        let mut g = TestGrid::open();
        for z in 0..N {
            for x in 0..N {
                g.put([x, 8, z], true, 0);
            }
        }
        g.put([6, 8, 6], false, 0);
        let mut g = g.lit_from_scratch();
        assert!(g.sky_light([2, 2, 2]) > 0);
        g.edit([6, 8, 6], true, 0);
        assert_eq!(g.sky_light([2, 2, 2]), 0);
        g.assert_matches_scratch();
    }

    #[test]
    fn random_edits_always_match_a_full_relight() {
        // The strongest check: hundreds of mixed edits, each compared against
        // relighting the whole grid from nothing. Also checks every changed cell was
        // reported, since the mesher only rebuilds chunks it's told about.
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = |below: i32| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as i32
        };

        let mut g = TestGrid::open().lit_from_scratch();
        for step in 0..400 {
            let pos = [next(N), next(N), next(N)];
            let (opaque, emission) = match next(4) {
                0 | 1 => (true, 0),                            // stone
                2 => (false, 0),                               // air
                _ => (true, 1 + next(MAX_LIGHT as i32) as u8), // a lamp
            };
            let before = g.clone();
            let reported = g.edit(pos, opaque, emission);
            g.assert_matches_scratch();
            for p in TestGrid::positions() {
                for channel in [Channel::Block, Channel::Sky] {
                    if g.light(p, channel) != before.light(p, channel) {
                        assert!(reported.contains(&p), "step {step}: {p:?} not reported");
                    }
                }
            }
        }
    }

    // ---- LightRegion ----

    /// The region around chunk [0, 0, 0], with every cell open.
    fn open_region() -> LightRegion {
        let origin = [-(CHUNK_X as i32), 0, -(CHUNK_Z as i32)];
        let mut r = LightRegion::new(origin);
        for z in 0..RZ as i32 {
            for y in 0..RY as i32 {
                for x in 0..RX as i32 {
                    r.set_cell([origin[0] + x, y, origin[2] + z], false, 0);
                }
            }
        }
        r
    }

    #[test]
    fn a_new_region_is_opaque_and_dark_inside_and_out() {
        let r = LightRegion::new([0, 0, 0]);
        for pos in [[0, 0, 0], [5, 60, 5], [-1, 0, 0], [RX as i32, 0, 0]] {
            assert!(r.is_opaque(pos), "{pos:?}");
            assert_eq!((r.block_light(pos), r.sky_light(pos)), (0, 0), "{pos:?}");
        }
    }

    #[test]
    fn region_index_covers_exactly_its_box() {
        let r = LightRegion::new([-16, 0, -16]);
        assert_eq!(r.index([-16, 0, -16]), Some(0));
        assert_eq!(r.index([31, RY as i32 - 1, 31]), Some(RX * RY * RZ - 1));
        for outside in [
            [-17, 0, 0],
            [32, 0, 0],
            [0, -1, 0],
            [0, RY as i32, 0],
            [0, 0, 32],
        ] {
            assert_eq!(r.index(outside), None, "{outside:?}");
        }
    }

    #[test]
    fn set_cell_sets_opacity_and_block_light_and_clears_sky() {
        let mut r = LightRegion::new([0, 0, 0]);
        r.set_cell([1, 2, 3], false, 0);
        r.set_sky_light([1, 2, 3], 9);
        r.set_cell([1, 2, 3], false, 7);
        assert!(!r.is_opaque([1, 2, 3]));
        assert_eq!((r.block_light([1, 2, 3]), r.sky_light([1, 2, 3])), (7, 0));
    }

    #[test]
    #[should_panic(expected = "set_cell outside the region")]
    fn set_cell_outside_the_region_panics() {
        LightRegion::new([0, 0, 0]).set_cell([-1, 0, 0], false, 0);
    }

    #[test]
    #[should_panic(expected = "set_block_light outside the region")]
    fn writing_light_outside_the_region_panics() {
        LightRegion::new([0, 0, 0]).set_block_light([-1, 0, 0], 1);
    }

    // ---- face_pull_seeds and relight_region ----

    #[test]
    fn face_pull_seeds_are_lit_cells_just_outside_the_faces() {
        let mut r = open_region();
        r.set_block_light([-1, 64, 8], 2); // beyond the -x face: a seed
        r.set_block_light([16, 64, 8], 1); // beyond +x, but too dim to pass anything on
        r.set_block_light([-1, 64, -1], 9); // diagonal: touches no face
        r.set_block_light([0, 64, 8], 9); // inside the chunk
        r.set_block_light([-2, 64, 8], 9); // two out
        assert_eq!(
            face_pull_seeds(&r, [0, 0, 0], Channel::Block),
            vec![[-1, 64, 8]]
        );
        assert!(face_pull_seeds(&r, [0, 0, 0], Channel::Sky).is_empty());
    }

    #[test]
    fn relight_region_lights_emitters_and_spreads_from_them() {
        let mut r = open_region();
        let lamp = [8, 64, 8];
        r.set_cell(lamp, true, 0);
        relight_region(&mut r, [0, 0, 0], &[(lamp, MAX_LIGHT)]);
        assert_eq!(r.block_light(lamp), MAX_LIGHT);
        assert_eq!(r.block_light([8, 64, 11]), MAX_LIGHT - 3);
        assert_eq!(
            r.block_light([-1, 64, 8]),
            MAX_LIGHT - 9,
            "spills into neighbours"
        );
    }

    #[test]
    fn relight_region_pulls_in_light_from_neighbouring_chunks() {
        let mut r = open_region();
        r.set_block_light([-1, 64, 8], 10); // a neighbour's light, already settled
        relight_region(&mut r, [0, 0, 0], &[]);
        assert_eq!(r.block_light([0, 64, 8]), 9);
        assert_eq!(r.block_light([3, 64, 8]), 6);
    }

    #[test]
    fn relight_region_drops_full_sky_down_open_columns() {
        let mut r = open_region();
        relight_region(&mut r, [0, 0, 0], &[]);
        for (x, z) in [(0, 0), (15, 15), (7, 3)] {
            assert_eq!(r.sky_light([x, 0, z]), MAX_LIGHT, "column ({x}, {z})");
        }
    }

    #[test]
    fn relight_region_leaves_a_covered_chunk_without_sky() {
        let mut r = open_region();
        let top = CHUNK_Y as i32 - 1;
        for z in -16..32 {
            for x in -16..32 {
                r.set_cell([x, top, z], true, 0);
            }
        }
        relight_region(&mut r, [0, 0, 0], &[]);
        assert_eq!(r.sky_light([8, 64, 8]), 0);
    }

    #[test]
    fn relight_region_reports_lit_cells() {
        let mut r = open_region();
        let changed = relight_region(&mut r, [0, 0, 0], &[]);
        assert!(changed.contains(&[8, 0, 8]));
    }

    // ---- smooth_level ----

    #[test]
    fn open_corners_average_all_four_cells() {
        assert_eq!(smooth_level(12, Some(8), Some(4), Some(0)), 6.0);
    }

    #[test]
    fn opaque_cells_are_left_out_not_counted_as_dark() {
        assert_eq!(smooth_level(12, None, Some(8), Some(4)), 8.0);
        assert_eq!(smooth_level(12, Some(8), Some(4), None), 8.0);
    }

    #[test]
    fn the_diagonal_is_ignored_when_both_sides_are_walls() {
        // No light reaches it except through a wall.
        assert_eq!(smooth_level(10, None, None, Some(15)), 10.0);
    }

    #[test]
    fn smooth_level_stays_in_range_for_any_input() {
        let options = [None, Some(0), Some(7), Some(MAX_LIGHT)];
        for front in [0, 7, MAX_LIGHT] {
            for s1 in options {
                for s2 in options {
                    for c in options {
                        let l = smooth_level(front, s1, s2, c);
                        assert!((0.0..=MAX_LIGHT as f32).contains(&l));
                    }
                }
            }
        }
        assert_eq!(
            smooth_level(15, Some(15), Some(15), Some(15)),
            15.0,
            "no u8 overflow"
        );
    }

    // ---- chunks_affected_by ----

    fn affected(pos: [i32; 3]) -> Vec<ChunkPos> {
        let mut v: Vec<_> = chunks_affected_by(pos).collect();
        v.sort();
        v
    }

    #[test]
    fn an_interior_cell_affects_only_its_own_chunk() {
        assert_eq!(affected([5, 60, 7]), vec![[0, 0, 0]]);
    }

    #[test]
    fn a_face_cell_also_affects_the_neighbour_across_it() {
        assert_eq!(affected([0, 60, 7]), vec![[-1, 0, 0], [0, 0, 0]]);
        assert_eq!(affected([5, 60, 15]), vec![[0, 0, 0], [0, 0, 1]]);
    }

    #[test]
    fn a_corner_cell_affects_all_eight_chunks_around_it() {
        let chunks = affected([0, 0, 0]);
        assert_eq!(chunks.len(), 8);
        for dx in -1..=0 {
            for dy in -1..=0 {
                for dz in -1..=0 {
                    assert!(chunks.contains(&[dx, dy, dz]), "{:?}", [dx, dy, dz]);
                }
            }
        }
    }

    #[test]
    fn negative_positions_find_the_right_chunks() {
        // x = -1 is the last cell of chunk -1, on its +x edge.
        assert_eq!(affected([-1, 60, 7]), vec![[-1, 0, 0], [0, 0, 0]]);
        assert_eq!(affected([-8, 60, -8]), vec![[-1, 0, -1]]);
    }
}
