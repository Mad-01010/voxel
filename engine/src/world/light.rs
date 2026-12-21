//! Light: per-chunk storage (block and sky), the flood fill, smoothing, and the
//! dirtying rule. Pure: no wgpu. Knows about positions and chunk sizes, not about
//! World or meshes.

use std::collections::VecDeque;

use crate::{
    blocks::BlockId,
    meshing::SectionMask,
    world::chunk::{CHUNK_X, CHUNK_Y, CHUNK_Z, Chunk, ChunkPos},
    world::split_world_pos,
    world::visibility::{SECTION_HEIGHT, SECTIONS},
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
/// air); everything else loses one. A neighbour that dims sky light (water: see
/// [`LightGrid::dims_sky`]) takes a level off even full sky light, so it fades with
/// depth instead of reaching the bottom at full strength.
///
/// * `level`: The level of the cell the light is leaving.
/// * `dir`: The direction to the neighbour, one of [`DIRS`].
/// * `channel`: Which kind of light is spreading.
/// * `into_dimming`: Whether the neighbour dims sky light.
///
/// Returns the level the neighbour would be lit to. Never goes below 0.
pub fn propagated_into(level: u8, dir: [i32; 3], channel: Channel, into_dimming: bool) -> u8 {
    if matches!(channel, Channel::Sky) && dir == [0, -1, 0] && level == MAX_LIGHT && !into_dimming {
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

    /// Whether the cell lets light in but stops full sky light from falling through it
    /// undimmed (water). Light still enters it; it just loses a level per block like
    /// sideways light does. Defaults to `false`: grids with no such blocks needn't say.
    ///
    /// * `pos`: The cell, in world coordinates.
    fn dims_sky(&self, _pos: [i32; 3]) -> bool {
        false
    }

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
                } else if n_level <= propagated_into(level, dir, channel, grid.dims_sky(n)) {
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

/// Lights a cell that has only got brighter: it gives off more light than it did, and lets light
/// through as it did. Nothing has to be taken away, so this is quicker than [`relight_cell`].
///
/// * `grid`: The grid to fix.
/// * `pos`: The cell that changed, in world coordinates.
/// * `channel`: Which kind of light to fix.
/// * `emits`: The level the new block gives off.
///
/// Returns every position whose level changed. A position can appear more than once.
pub fn brighten_cell(
    grid: &mut impl LightGrid,
    pos: [i32; 3],
    channel: Channel,
    emits: u8,
) -> Vec<[i32; 3]> {
    if grid.light(pos, channel) >= emits {
        return Vec::new();
    }
    grid.set_light(pos, channel, emits);
    let mut changed = spread_channel(grid, &[pos], channel);
    changed.push(pos);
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
            let next_level = propagated_into(level, dir, channel, grid.dims_sky(n_pos));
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
    /// Whether each cell dims falling sky light (see [`LightGrid::dims_sky`]).
    dims: Vec<bool>,
    /// Block light of each cell.
    light: Vec<u8>,
    /// Sky light of each cell.
    sky: Vec<u8>,
}

impl LightRegion {
    /// Creates a region with every cell opaque and dark, same as unloaded space in
    /// the `World` impl. Fill in the loaded chunks with [`LightRegion::copy_in`].
    ///
    /// * `origin`: The world position of the region's minimum corner.
    pub fn new(origin: [i32; 3]) -> Self {
        Self {
            origin,
            opaque: vec![true; RX * RY * RZ],
            dims: vec![false; RX * RY * RZ],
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

    /// Where the row along x at a chunk's local y and z starts in the region's arrays.
    ///
    /// * `place`: The chunk's place among the 3x3, each 0 to 2.
    /// * `y`, `z`: The row, local to the chunk.
    fn row_at([cx, cz]: [usize; 2], y: usize, z: usize) -> usize {
        cx * CHUNK_X + RX * (y + RY * (cz * CHUNK_Z + z))
    }

    /// Copies a chunk into the region, a row at a time.
    ///
    /// * `place`: Its place among the 3x3 (x, then z), each 0 to 2.
    /// * `blocks`: Its blocks.
    /// * `light`: Its light.
    pub fn copy_in(&mut self, place: [usize; 2], blocks: &Chunk, light: &ChunkLight) {
        for z in 0..CHUNK_Z {
            for y in 0..CHUNK_Y {
                let to = Self::row_at(place, y, z);
                let from = ChunkLight::index(0, y, z);
                self.light[to..to + CHUNK_X].copy_from_slice(&light.block[from..from + CHUNK_X]);
                self.sky[to..to + CHUNK_X].copy_from_slice(&light.sky[from..from + CHUNK_X]);
                let opaque = &mut self.opaque[to..to + CHUNK_X];
                let dims = &mut self.dims[to..to + CHUNK_X];
                for ((&block, opaque), dims) in blocks.row(y, z).iter().zip(opaque).zip(dims) {
                    // Most of a chunk is air, so that's asked first.
                    *opaque = block != BlockId::Air && block.is_opaque();
                    *dims = block != BlockId::Air && block.dims_sky();
                }
            }
        }
        for ([x, y, z], _) in blocks.waterlogged() {
            self.dims[Self::row_at(place, y, z) + x] = true;
        }
    }

    /// Copies a chunk's light out of the region.
    ///
    /// * `place`: Its place among the 3x3 (x, then z), each 0 to 2.
    pub fn copy_out(&self, place: [usize; 2]) -> ChunkLight {
        let mut light = ChunkLight::new();
        for z in 0..CHUNK_Z {
            for y in 0..CHUNK_Y {
                let from = Self::row_at(place, y, z);
                let to = ChunkLight::index(0, y, z);
                light.block[to..to + CHUNK_X].copy_from_slice(&self.light[from..from + CHUNK_X]);
                light.sky[to..to + CHUNK_X].copy_from_slice(&self.sky[from..from + CHUNK_X]);
            }
        }
        light
    }

    #[cfg(test)]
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

    #[cfg(test)]
    /// Sets whether a cell dims falling sky light. Defaults to `false` for every cell.
    ///
    /// * `pos`: The cell, in world coordinates.
    /// * `dims`: Whether it dims sky light (it's water).
    ///
    /// # Panics
    ///
    /// Panics if `pos` is outside the region.
    pub fn set_dims_sky(&mut self, pos: [i32; 3], dims: bool) {
        let i = self.index(pos).expect("set_dims_sky outside the region");
        self.dims[i] = dims;
    }
}

/// The region as a flood fill grid. Anything outside it reads as opaque and dark, so
/// light stops at the edge instead of leaving.
impl LightGrid for LightRegion {
    fn is_opaque(&self, pos: [i32; 3]) -> bool {
        self.index(pos).is_none_or(|i| self.opaque[i]) // outside: opaque
    }

    fn dims_sky(&self, pos: [i32; 3]) -> bool {
        self.index(pos).is_some_and(|i| self.dims[i])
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

/// Finds the sections whose mesh reads a given cell.
///
/// A mesh reads one cell past its section on every side, so the sections above and below a
/// cell at a section's edge count too. Across chunks, a chunk's mesh includes a one-cell border of its neighbours, so a change at the
/// edge of a chunk affects the neighbours as well as its own chunk. That's its own
/// chunk, plus every neighbour whose one-cell border includes the position: 1 chunk
/// in the interior, up to 8 at a corner.
///
/// * `pos`: The changed cell, in world coordinates. It may be a block or a light
///   change.
///
/// Returns each chunk and the sections of it, including the cell's own, whether or not
/// they are loaded.
pub fn sections_affected_by(pos: [i32; 3]) -> impl Iterator<Item = (ChunkPos, SectionMask)> {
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

    // In the chunk above it's the bottom section, and in the one below the top one.
    let sections = move |dy: i32| -> SectionMask {
        match dy {
            -1 => 1 << (SECTIONS - 1),
            0 => {
                let y = local[1];
                let below = y.saturating_sub(1) / SECTION_HEIGHT;
                let above = (y + 1).min(CHUNK_Y - 1) / SECTION_HEIGHT;
                1 << below | 1 << above
            }
            _ => 1,
        }
    };

    (x0..=x1).flat_map(move |dx| {
        (y0..=y1).flat_map(move |dy| {
            (z0..=z1).map(move |dz| {
                let to = [chunk[0] + dx, chunk[1] + dy, chunk[2] + dz];
                (to, sections(dy))
            })
        })
    })
}

#[cfg(test)]
mod affected_tests {
    use super::*;

    #[test]
    fn a_cell_affects_the_sections_one_cell_away() {
        let affected = |p| sections_affected_by(p).collect::<Vec<_>>();
        assert_eq!(affected([5, 20, 5]), vec![([0, 0, 0], 0b10)]);
        // The bottom layer of section 1, then the top one.
        assert_eq!(affected([5, 16, 5]), vec![([0, 0, 0], 0b11)]);
        assert_eq!(affected([5, 31, 5]), vec![([0, 0, 0], 0b110)]);
        // At a corner of the chunk: the same sections in all four chunks.
        let corner = affected([0, 16, 15]);
        assert_eq!(corner.len(), 4);
        assert!(corner.iter().all(|&(_, sections)| sections == 0b11));
        // At the bottom of the world, the chunk under it (which never is) at its top.
        assert_eq!(
            affected([5, 0, 5]),
            vec![([0, -1, 0], 1 << (SECTIONS - 1)), ([0, 0, 0], 1)]
        );
    }
}

#[cfg(test)]
mod water_light_tests {
    use super::*;

    #[test]
    fn full_sky_light_falls_straight_through_air_but_dims_through_water() {
        let down = [0, -1, 0];
        assert_eq!(
            propagated_into(MAX_LIGHT, down, Channel::Sky, false),
            MAX_LIGHT
        );
        assert_eq!(
            propagated_into(MAX_LIGHT, down, Channel::Sky, true),
            MAX_LIGHT - 1
        );
        // Sideways and block light lose a level either way.
        assert_eq!(propagated_into(10, [1, 0, 0], Channel::Sky, true), 9);
        assert_eq!(propagated_into(10, down, Channel::Block, true), 9);
    }

    #[test]
    fn sky_light_fades_with_depth_in_a_column_of_water() {
        // One column: open sky at the top, water below it.
        let origin = [0, 0, 0];
        let mut region = LightRegion::new(origin);
        let x = CHUNK_X as i32; // the middle chunk's first column
        let z = CHUNK_Z as i32;
        let top = CHUNK_Y as i32 - 1;
        for y in 0..=top {
            region.set_cell([x, y, z], false, 0);
            region.set_dims_sky([x, y, z], y < top - 1); // water below the top two cells
        }
        region.set_sky_light([x, top, z], MAX_LIGHT);
        spread_channel(&mut region, &[[x, top, z]], Channel::Sky);
        assert_eq!(region.sky_light([x, top - 1, z]), MAX_LIGHT, "air: no loss");
        assert_eq!(
            region.sky_light([x, top - 2, z]),
            MAX_LIGHT - 1,
            "first block of water"
        );
        assert_eq!(
            region.sky_light([x, top - 6, z]),
            MAX_LIGHT - 5,
            "five blocks down"
        );
        assert_eq!(region.sky_light([x, top - 20, z]), 0, "dark at depth");
    }
}
