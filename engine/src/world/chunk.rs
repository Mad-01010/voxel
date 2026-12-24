//! Chunks: fixed-size pieces of the world, holding a block per cell, the water in the
//! cells that hold water as well as a block, and a climate per column. Storage only:
//! what a block *is* lives in `crate::blocks`, and nothing in here should import from
//! meshing or rendering.

use serde::{Deserialize, Serialize};
use worldgen::{fluid::Fluid, surface::ColumnClimate};

use crate::blocks::BlockId;

/// Width of a chunk, in blocks, along x.
pub const CHUNK_X: usize = 16;
/// Height of a chunk, in blocks, along y.
pub const CHUNK_Y: usize = 384;
/// Depth of a chunk, in blocks, along z.
pub const CHUNK_Z: usize = 16;

/// A chunk's position in chunk coordinates (not blocks): chunk [1, 0, 0]
/// covers world blocks x = 16..32 when CHUNK_X is 16.
pub type ChunkPos = [i32; 3];

/// How a chunk differs from the one worldgen makes: what's saved of it
/// ([`crate::world::save`]). Cells go by their index in the chunk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChunkChanges {
    /// The cells that have been changed: what's there now, and the water held there as well as
    /// the block. In index order.
    pub cells: Vec<(u32, BlockId, Option<Fluid>)>,
    /// What's buried in the changed cells the weather has covered, in index order.
    pub buried: Vec<(u32, Buried)>,
    /// The cells whose water or lava had somewhere to go. They take the place of worldgen's own
    /// ([`Chunk::waking_fluids`]), which have had their turn.
    pub waking: Vec<u32>,
}

impl ChunkChanges {
    /// Whether the chunk is as worldgen makes it, with nothing about to flow.
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.waking.is_empty()
    }
}

/// What the weather has covered over: kept beside a [`BlockId::SnowLayers`] or
/// [`BlockId::FrozenWater`], to come back when it thaws (TFC's `PileBlockEntity`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Buried {
    /// What was in the cell.
    pub block: BlockId,
    /// The water it held, if it was waterlogged.
    pub fluid: Option<Fluid>,
    /// What was in the cell above and went under with it: the top of a tall plant, or a
    /// plant floating on the water.
    pub above: Option<BlockId>,
}

/// A fixed-size block of the world: `CHUNK_X` x `CHUNK_Y` x `CHUNK_Z` cells, plus the
/// climate of each of its `CHUNK_X` x `CHUNK_Z` columns.
///
/// Positions inside a chunk are local, from 0 up to (but not including) the chunk
/// size on each axis. Converting from world positions is done by
/// `world::split_world_pos`.
///
/// **Water.** A cell of plain water is the block `BlockId::Water(fluid)`. A cell holding
/// both a block and water (a waterlogged plant: TFC's `fluid` block state property) keeps
/// the block in `blocks` and its water in `waterlogged`, a short list of only those
/// cells. Most chunks have none, and an empty list takes no memory, where a fluid byte
/// for every cell would add 96 KiB to every chunk. [`Chunk::fluid`] answers for both.
#[derive(Clone, PartialEq)]
pub struct Chunk {
    /// One block per cell, laid out by [`Chunk::index`].
    blocks: Vec<BlockId>,
    /// The cells holding water as well as their block, as (index, fluid), sorted by
    /// index with each index at most once. Only blocks that
    /// [`BlockId::can_hold_fluid`] are ever in it.
    waterlogged: Vec<(u32, Fluid)>,
    /// What's under the weather's snow and ice, as (index, what), sorted by index with each
    /// index at most once. Only cells whose block [`BlockId::is_weather_cover`] are in it.
    buried: Vec<(u32, Buried)>,
    /// One climate per column, x fastest. It colours grass and leaves.
    climates: Vec<ColumnClimate>,
    /// Whether a plant that changes with the seasons ([`BlockId::seasonal`]) has ever
    /// been put in it. Never cleared: taking the plant out again only costs a mesh
    /// now and then.
    seasonal: bool,
    /// The cells whose water or lava worldgen wants to start flowing, by index (see
    /// [`Chunk::waking_fluids`]).
    waking: Vec<u32>,
}

impl Chunk {
    /// Creates a chunk of all `Air`.
    pub fn new() -> Self {
        Self::filled(BlockId::Air)
    }

    /// Creates a chunk with every cell set to `block`, and no waterlogged cells. Every
    /// column starts with a mild climate ([`ColumnClimate::MILD`]).
    ///
    /// * `block`: The block to fill the chunk with.
    pub fn filled(block: BlockId) -> Self {
        Self {
            blocks: vec![block; CHUNK_X * CHUNK_Y * CHUNK_Z],
            waterlogged: Vec::new(),
            buried: Vec::new(),
            climates: vec![ColumnClimate::MILD; CHUNK_X * CHUNK_Z],
            seasonal: block.seasonal(),
            waking: Vec::new(),
        }
    }

    /// Creates a chunk from all its blocks at once, with no waterlogged cells and a mild climate.
    ///
    /// * `blocks`: Every cell's block, in [`Chunk::index`]'s order.
    /// * `kinds`: Every kind of block among them.
    ///
    /// # Panics
    ///
    /// Panics if there isn't a block for each cell.
    pub fn from_blocks(blocks: Vec<BlockId>, kinds: &[BlockId]) -> Self {
        assert_eq!(blocks.len(), CHUNK_X * CHUNK_Y * CHUNK_Z);
        Self {
            blocks,
            waterlogged: Vec::new(),
            buried: Vec::new(),
            climates: vec![ColumnClimate::MILD; CHUNK_X * CHUNK_Z],
            seasonal: kinds.iter().any(|block| block.seasonal()),
            waking: Vec::new(),
        }
    }

    /// Where a local position lives in `blocks`.
    ///
    /// x varies fastest, so loops should nest z outermost and x innermost to walk
    /// memory in order. Doesn't check the range: callers do.
    ///
    /// * `x`, `y`, `z`: The local position.
    pub fn index(x: usize, y: usize, z: usize) -> usize {
        x + CHUNK_X * (y + CHUNK_Y * z)
    }

    /// The local position at an index: [`Chunk::index`] backwards.
    ///
    /// * `i`: The index.
    pub fn position(i: usize) -> [usize; 3] {
        [
            i % CHUNK_X,
            (i / CHUNK_X) % CHUNK_Y,
            i / (CHUNK_X * CHUNK_Y),
        ]
    }

    /// Like [`Chunk::index`], but panics if the position is outside the chunk.
    ///
    /// * `x`, `y`, `z`: The local position.
    /// * `what`: The caller's name, for the panic message.
    fn checked_index(x: usize, y: usize, z: usize, what: &str) -> usize {
        assert!(
            x < CHUNK_X && y < CHUNK_Y && z < CHUNK_Z,
            "{what} out of range"
        );
        Self::index(x, y, z)
    }

    /// Reads the block at a local position.
    ///
    /// * `x`, `y`, `z`: The local position.
    ///
    /// Returns `None` if the position is outside the chunk.
    pub fn get(&self, x: usize, y: usize, z: usize) -> Option<BlockId> {
        if x < CHUNK_X && y < CHUNK_Y && z < CHUNK_Z {
            Some(self.blocks[Self::index(x, y, z)])
        } else {
            None
        }
    }

    /// Every block with its local position, x fastest, then y.
    pub fn blocks(&self) -> impl Iterator<Item = ([usize; 3], BlockId)> + '_ {
        self.blocks
            .iter()
            .enumerate()
            .map(|(i, &block)| (Self::position(i), block))
    }

    /// The row of blocks along x at a local y and z.
    ///
    /// * `y`, `z`: Where the row is.
    ///
    /// # Panics
    ///
    /// Panics if it's outside the chunk.
    pub fn row(&self, y: usize, z: usize) -> &[BlockId] {
        &self.blocks[Self::checked_index(0, y, z, "row")..][..CHUNK_X]
    }

    /// Writes the block at a local position. Any water the cell held alongside its old
    /// block goes: this is a plain overwrite (to keep the water, see
    /// [`Chunk::set_fluid`]).
    ///
    /// * `x`, `y`, `z`: The local position.
    /// * `block`: The block to put there.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the chunk: writing outside a chunk is a
    /// bug, not a normal case.
    pub fn set(&mut self, x: usize, y: usize, z: usize, block: BlockId) {
        let i = Self::checked_index(x, y, z, "set");
        // Snow getting deeper or shallower keeps what's under it; anything else loses it.
        let keeps = matches!(
            (self.blocks[i], block),
            (BlockId::SnowLayers(_), BlockId::SnowLayers(_))
        );
        if !keeps
            && !self.buried.is_empty()
            && let Ok(at) = self.find_buried(i)
        {
            self.buried.remove(at);
        }
        self.blocks[i] = block;
        self.remove_waterlogged(i);
        self.seasonal |= block.seasonal();
    }

    /// Puts a chunk back as it was left, on top of what worldgen made.
    ///
    /// * `changes`: How it was left, as [`Chunk::changes`] gave it.
    pub fn restore(&mut self, changes: &ChunkChanges) {
        for &(index, block, held) in &changes.cells {
            let [x, y, z] = Self::position(index as usize);
            self.set(x, y, z, block);
            if held.is_some() {
                // Refused if the block no longer holds water: then it's dry.
                self.set_fluid(x, y, z, held);
            }
        }
        for &(index, buried) in &changes.buried {
            let [x, y, z] = Self::position(index as usize);
            self.bury(x, y, z, Some(buried));
        }
        self.waking.clone_from(&changes.waking);
    }

    /// How the chunk is now, to be put back by [`Chunk::restore`].
    ///
    /// * `cells`: The cells that have been changed, by index, in order.
    /// * `waking`: The cells whose water or lava has somewhere to go, by index.
    pub fn changes(&self, cells: impl Iterator<Item = u32>, waking: Vec<u32>) -> ChunkChanges {
        let cells = cells.map(|index| {
            let i = index as usize;
            let held = self.find_waterlogged(i).ok();
            (index, self.blocks[i], held.map(|at| self.waterlogged[at].1))
        });
        let cells: Vec<_> = cells.collect();
        let buried = cells.iter().filter_map(|&(index, ..)| {
            let at = self.find_buried(index as usize).ok()?;
            Some(self.buried[at])
        });
        ChunkChanges {
            buried: buried.collect(),
            cells,
            waking,
        }
    }

    /// What the weather has covered over in a cell, if anything.
    ///
    /// * `x`, `y`, `z`: The local position.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the chunk.
    pub fn buried(&self, x: usize, y: usize, z: usize) -> Option<Buried> {
        let i = Self::checked_index(x, y, z, "buried");
        self.find_buried(i).ok().map(|at| self.buried[at].1)
    }

    /// Keeps what the weather covered in a cell, or forgets it. Ignored unless the cell
    /// holds snow layers or ice of the weather's ([`BlockId::is_weather_cover`]): set the
    /// cover first.
    ///
    /// * `x`, `y`, `z`: The local position.
    /// * `buried`: What's under it.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the chunk.
    pub fn bury(&mut self, x: usize, y: usize, z: usize, buried: Option<Buried>) {
        let i = Self::checked_index(x, y, z, "bury");
        if !self.blocks[i].is_weather_cover() {
            return;
        }
        match (self.find_buried(i), buried) {
            (Ok(at), Some(buried)) => self.buried[at].1 = buried,
            (Ok(at), None) => {
                self.buried.remove(at);
            }
            (Err(at), Some(buried)) => {
                self.buried.insert(at, (i as u32, buried));
                // It may change with the seasons once it's out again.
                self.seasonal |= buried.block.seasonal();
            }
            (Err(_), None) => {}
        }
    }

    /// Where a cell is in `buried`, as [`Chunk::find_waterlogged`].
    ///
    /// * `i`: The cell's index in `blocks`.
    fn find_buried(&self, i: usize) -> Result<usize, usize> {
        self.buried
            .binary_search_by_key(&(i as u32), |&(index, _)| index)
    }

    /// Asks for a cell's water or lava to start flowing when the chunk is put in the world.
    ///
    /// * `x`, `y`, `z`: The local position.
    pub fn wake_fluid(&mut self, x: usize, y: usize, z: usize) {
        self.waking.push(Self::index(x, y, z) as u32);
    }

    /// The cells whose water or lava should start flowing when the chunk is put in the world
    /// (springs): worldgen's still water and lava otherwise keep still until disturbed.
    pub fn waking_fluids(&self) -> impl Iterator<Item = [usize; 3]> + '_ {
        self.waking.iter().map(|&i| Self::position(i as usize))
    }

    /// Whether the chunk may hold a plant that looks different at other times of year,
    /// so it needs meshing again when the day turns. True once such a plant has been
    /// put in, even if it has gone since.
    pub fn has_seasonal_plants(&self) -> bool {
        self.seasonal
    }

    /// Where a cell is in `waterlogged`: `Ok(position)` if it's there, or
    /// `Err(position)` where it would go to keep the list sorted.
    ///
    /// * `i`: The cell's index in `blocks`.
    fn find_waterlogged(&self, i: usize) -> Result<usize, usize> {
        self.waterlogged
            .binary_search_by_key(&(i as u32), |&(index, _)| index)
    }

    /// Takes a cell out of `waterlogged`, if it's there.
    ///
    /// * `i`: The cell's index in `blocks`.
    fn remove_waterlogged(&mut self, i: usize) {
        // The empty check keeps writes into the (usual) chunk with no waterlogged cells
        // from searching at all.
        if !self.waterlogged.is_empty()
            && let Ok(at) = self.find_waterlogged(i)
        {
            self.waterlogged.remove(at);
        }
    }

    /// The water in a cell, whether the cell is plain water or a block holding water.
    ///
    /// * `x`, `y`, `z`: The local position.
    ///
    /// Returns `None` if the cell holds no water.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the chunk.
    pub fn fluid(&self, x: usize, y: usize, z: usize) -> Option<Fluid> {
        let i = Self::checked_index(x, y, z, "fluid");
        self.fluid_at(i)
    }

    /// [`Chunk::fluid`] by index.
    ///
    /// * `i`: The cell's index in `blocks`.
    fn fluid_at(&self, i: usize) -> Option<Fluid> {
        match self.blocks[i] {
            BlockId::Water(fluid) => Some(fluid),
            _ if self.waterlogged.is_empty() => None,
            _ => self
                .find_waterlogged(i)
                .ok()
                .map(|at| self.waterlogged[at].1),
        }
    }

    /// Sets the water in a cell, keeping its block.
    ///
    /// - Air or water: the cell becomes `Water(fluid)`, or air for `None`.
    /// - A block that [`BlockId::can_hold_fluid`]: it's waterlogged with `fluid`, or
    ///   dried out for `None`.
    /// - Any other block (stone, say) can't hold water: `Some` is refused, and `None`
    ///   does nothing, since it holds none.
    ///
    /// * `x`, `y`, `z`: The local position.
    /// * `fluid`: The water to put in the cell, or `None` to take it out.
    ///
    /// Returns `false` if the water was refused, `true` otherwise (even if nothing
    /// changed).
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the chunk.
    pub fn set_fluid(&mut self, x: usize, y: usize, z: usize, fluid: Option<Fluid>) -> bool {
        let i = Self::checked_index(x, y, z, "set_fluid");
        let block = self.blocks[i];
        if block == BlockId::Air || block.is_water() {
            self.blocks[i] = fluid.map_or(BlockId::Air, BlockId::Water);
            return true;
        }
        if !block.can_hold_fluid() {
            return fluid.is_none();
        }
        match (self.find_waterlogged(i), fluid) {
            (Ok(at), Some(fluid)) => self.waterlogged[at].1 = fluid,
            (Ok(at), None) => {
                self.waterlogged.remove(at);
            }
            (Err(at), Some(fluid)) => self.waterlogged.insert(at, (i as u32, fluid)),
            (Err(_), None) => {}
        }
        true
    }

    /// Whether sky light passing down through a cell dims with depth: if its block does
    /// ([`BlockId::dims_sky`]: water and leaves), or if it holds water.
    ///
    /// * `x`, `y`, `z`: The local position.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the chunk.
    pub fn dims_sky(&self, x: usize, y: usize, z: usize) -> bool {
        let i = Self::checked_index(x, y, z, "dims_sky");
        self.blocks[i].dims_sky() || self.fluid_at(i).is_some()
    }

    /// Every cell holding water as well as its block, as its local position and the
    /// water, in index order. Plain water cells aren't included: they're in the blocks.
    pub fn waterlogged(&self) -> impl Iterator<Item = ([usize; 3], Fluid)> + '_ {
        self.waterlogged
            .iter()
            .map(|&(i, fluid)| (Self::position(i as usize), fluid))
    }

    /// How many cells hold water as well as a block.
    #[cfg(test)]
    pub fn waterlogged_count(&self) -> usize {
        self.waterlogged.len()
    }

    /// A column's climate.
    ///
    /// * `x`, `z`: The column, local.
    ///
    /// # Panics
    ///
    /// Panics if the column is outside the chunk.
    pub fn climate(&self, x: usize, z: usize) -> ColumnClimate {
        assert!(x < CHUNK_X && z < CHUNK_Z, "climate out of range");
        self.climates[x + CHUNK_X * z]
    }

    /// Sets a column's climate.
    ///
    /// * `x`, `z`: The column, local.
    /// * `climate`: Its climate.
    ///
    /// # Panics
    ///
    /// Panics if the column is outside the chunk.
    pub fn set_climate(&mut self, x: usize, z: usize, climate: ColumnClimate) {
        assert!(x < CHUNK_X && z < CHUNK_Z, "set_climate out of range");
        self.climates[x + CHUNK_X * z] = climate;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chunk_knows_once_it_has_held_a_seasonal_plant() {
        use worldgen::plants::Plant;
        let mut chunk = Chunk::filled(BlockId::Stone);
        assert!(!chunk.has_seasonal_plants());
        chunk.set(1, 2, 3, BlockId::TallGrass);
        assert!(
            !chunk.has_seasonal_plants(),
            "grass looks the same all year"
        );
        let plant = Plant::ALL
            .iter()
            .map(|&p| BlockId::Plant(p))
            .find(|b| b.seasonal())
            .expect("some plant flowers");
        chunk.set(1, 2, 3, plant);
        assert!(chunk.has_seasonal_plants());
        chunk.set(1, 2, 3, BlockId::Air);
        assert!(chunk.has_seasonal_plants(), "never cleared");
    }
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use worldgen::{
        plants::Plant,
        rock::{Rock, RockForm},
    };

    // Chunk layout

    #[test]
    fn index_gives_every_cell_its_own_slot() {
        // A wrong stride (CHUNK_X where CHUNK_Y belongs, say) makes two cells
        // share a slot or runs past the end; this catches both.
        let len = CHUNK_X * CHUNK_Y * CHUNK_Z;
        let mut seen = vec![false; len];
        for z in 0..CHUNK_Z {
            for y in 0..CHUNK_Y {
                for x in 0..CHUNK_X {
                    let i = Chunk::index(x, y, z);
                    assert!(i < len, "({x}, {y}, {z}) -> {i} is past the end");
                    assert!(!seen[i], "({x}, {y}, {z}) -> {i} is already taken");
                    seen[i] = true;
                }
            }
        }
    }

    #[test]
    fn x_varies_fastest_then_y_then_z() {
        // The doc tells callers to loop z, y, x for memory order; this pins it.
        assert_eq!(Chunk::index(1, 0, 0), 1);
        assert_eq!(Chunk::index(0, 1, 0), CHUNK_X);
        assert_eq!(Chunk::index(0, 0, 1), CHUNK_X * CHUNK_Y);
    }

    #[test]
    fn every_cell_index_fits_the_waterlogged_lists_u32() {
        assert!(CHUNK_X * CHUNK_Y * CHUNK_Z <= u32::MAX as usize);
    }

    // Chunk contents

    const FAR_CORNER: (usize, usize, usize) = (CHUNK_X - 1, CHUNK_Y - 1, CHUNK_Z - 1);

    #[test]
    fn a_new_chunk_is_all_air() {
        let c = Chunk::new();
        let (x, y, z) = FAR_CORNER;
        assert_eq!(c.get(0, 0, 0), Some(BlockId::Air));
        assert_eq!(c.get(x, y, z), Some(BlockId::Air));
    }

    #[test]
    fn filled_sets_every_cell() {
        let c = Chunk::filled(BlockId::Stone);
        let (x, y, z) = FAR_CORNER;
        assert_eq!(c.get(0, 0, 0), Some(BlockId::Stone));
        assert_eq!(c.get(x, y, z), Some(BlockId::Stone));
    }

    #[test]
    fn set_changes_only_its_own_cell() {
        let mut c = Chunk::new();
        c.set(3, 70, 9, BlockId::GRASS);
        assert_eq!(c.get(3, 70, 9), Some(BlockId::GRASS));
        // The neighbours along every axis, including the ones a wrong stride would hit.
        for (x, y, z) in [
            (2, 70, 9),
            (4, 70, 9),
            (3, 69, 9),
            (3, 71, 9),
            (3, 70, 8),
            (3, 70, 10),
        ] {
            assert_eq!(c.get(x, y, z), Some(BlockId::Air), "({x}, {y}, {z})");
        }
    }

    #[test]
    fn an_ore_round_trips_through_a_chunk() {
        use worldgen::ore::{Grade, Metal, Ore};
        let mut c = Chunk::new();
        let rich = BlockId::Rock(
            Rock::Basalt,
            RockForm::Ore(Ore::Graded(Metal::NativeCopper, Grade::Rich)),
        );
        let poor = BlockId::Rock(
            Rock::Basalt,
            RockForm::Ore(Ore::Graded(Metal::NativeCopper, Grade::Poor)),
        );
        c.set(1, 2, 3, rich);
        assert_eq!(c.get(1, 2, 3), Some(rich));
        assert_ne!(c.get(1, 2, 3), Some(poor));
        assert!(rich.is_opaque());
    }

    #[test]
    fn a_rock_round_trips_through_a_chunk() {
        let mut c = Chunk::new();
        let granite = BlockId::Rock(Rock::Granite, RockForm::Raw);
        c.set(5, 10, 5, granite);
        assert_eq!(c.get(5, 10, 5), Some(granite));
        assert_ne!(
            c.get(5, 10, 5),
            Some(BlockId::Rock(Rock::Granite, RockForm::Gravel))
        );
    }

    #[test]
    fn columns_keep_their_own_climate() {
        let mut c = Chunk::new();
        assert_eq!(c.climate(15, 15), ColumnClimate::MILD);
        let cold = ColumnClimate {
            temperature: -12.0,
            rainfall: 80.0,
            rain_variance: 0.3,
            base_groundwater: 0.0,
        };
        c.set_climate(3, 9, cold);
        assert_eq!(c.climate(3, 9), cold);
        assert_eq!(
            c.climate(9, 3),
            ColumnClimate::MILD,
            "x and z aren't swapped"
        );
    }

    #[test]
    fn the_far_corner_is_inside_the_chunk() {
        let mut c = Chunk::new();
        let (x, y, z) = FAR_CORNER;
        c.set(x, y, z, BlockId::Lamp);
        assert_eq!(c.get(x, y, z), Some(BlockId::Lamp));
    }

    #[test]
    fn get_is_none_one_past_the_edge_on_each_axis() {
        let c = Chunk::new();
        assert_eq!(c.get(CHUNK_X, 0, 0), None);
        assert_eq!(c.get(0, CHUNK_Y, 0), None);
        assert_eq!(c.get(0, 0, CHUNK_Z), None);
    }

    #[test]
    fn set_panics_one_past_the_edge_on_each_axis() {
        for (x, y, z) in [(CHUNK_X, 0, 0), (0, CHUNK_Y, 0), (0, 0, CHUNK_Z)] {
            let mut c = Chunk::new();
            let result = catch_unwind(AssertUnwindSafe(|| c.set(x, y, z, BlockId::Stone)));
            assert!(result.is_err(), "set({x}, {y}, {z}) should panic");
        }
    }

    // Water

    /// A plant that can stand in water: any cutout block can.
    const PLANT: BlockId = BlockId::TallGrass;

    #[test]
    fn a_chunk_starts_with_no_water_held_by_blocks() {
        let c = Chunk::filled(PLANT);
        assert_eq!(c.waterlogged_count(), 0);
        assert_eq!(c.fluid(4, 4, 4), None);
        assert_eq!(
            c.waterlogged.capacity(),
            0,
            "an empty list allocates nothing"
        );
    }

    #[test]
    fn plain_water_is_its_own_fluid() {
        let mut c = Chunk::new();
        c.set(1, 2, 3, BlockId::Water(Fluid::Salt));
        assert_eq!(c.fluid(1, 2, 3), Some(Fluid::Salt));
        assert_eq!(c.waterlogged_count(), 0, "plain water isn't in the list");
    }

    #[test]
    fn a_plant_holds_water_and_keeps_its_block() {
        let mut c = Chunk::new();
        c.set(5, 100, 5, PLANT);
        assert!(c.set_fluid(5, 100, 5, Some(Fluid::Salt)));
        assert_eq!(c.get(5, 100, 5), Some(PLANT));
        assert_eq!(c.fluid(5, 100, 5), Some(Fluid::Salt));
        assert_eq!(c.fluid(6, 100, 5), None, "only its own cell");
        // Changing the fluid replaces it rather than adding a second entry.
        assert!(c.set_fluid(5, 100, 5, Some(Fluid::Fresh)));
        assert_eq!(c.fluid(5, 100, 5), Some(Fluid::Fresh));
        assert_eq!(c.waterlogged_count(), 1);
        // And it can dry out.
        assert!(c.set_fluid(5, 100, 5, None));
        assert_eq!(c.fluid(5, 100, 5), None);
        assert_eq!(c.get(5, 100, 5), Some(PLANT));
        assert_eq!(c.waterlogged_count(), 0);
    }

    #[test]
    fn setting_a_block_takes_away_the_water_its_cell_held() {
        let mut c = Chunk::new();
        c.set(2, 2, 2, PLANT);
        c.set_fluid(2, 2, 2, Some(Fluid::Fresh));
        c.set(2, 2, 2, BlockId::Plant(Plant::ALL[0]));
        assert_eq!(c.fluid(2, 2, 2), None);
        assert_eq!(c.waterlogged_count(), 0);
    }

    #[test]
    fn water_in_air_or_water_is_plain_water() {
        let mut c = Chunk::new();
        assert!(c.set_fluid(0, 0, 0, Some(Fluid::Spring)));
        assert_eq!(c.get(0, 0, 0), Some(BlockId::Water(Fluid::Spring)));
        assert!(c.set_fluid(0, 0, 0, Some(Fluid::Salt)));
        assert_eq!(c.get(0, 0, 0), Some(BlockId::Water(Fluid::Salt)));
        assert!(c.set_fluid(0, 0, 0, None));
        assert_eq!(
            c.get(0, 0, 0),
            Some(BlockId::Air),
            "taking the water out leaves air"
        );
        assert_eq!(c.waterlogged_count(), 0);
    }

    #[test]
    fn a_solid_block_refuses_water() {
        let mut c = Chunk::filled(BlockId::Stone);
        assert!(!c.set_fluid(1, 1, 1, Some(Fluid::Fresh)));
        assert!(c.set_fluid(1, 1, 1, None), "it holds none, so none is fine");
        assert_eq!(c.get(1, 1, 1), Some(BlockId::Stone));
        assert_eq!(c.fluid(1, 1, 1), None);
    }

    #[test]
    fn waterlogged_cells_stay_sorted_whatever_order_they_come_in() {
        let mut c = Chunk::filled(PLANT);
        let cells = [
            (9, 200, 3),
            (0, 0, 0),
            (15, 383, 15),
            (4, 50, 12),
            (1, 0, 0),
        ];
        for (n, &(x, y, z)) in cells.iter().enumerate() {
            c.set_fluid(x, y, z, Some(Fluid::ALL[n % Fluid::ALL.len()]));
        }
        assert!(c.waterlogged.is_sorted_by_key(|&(i, _)| i));
        for (n, &(x, y, z)) in cells.iter().enumerate() {
            assert_eq!(c.fluid(x, y, z), Some(Fluid::ALL[n % Fluid::ALL.len()]));
        }
        assert_eq!(c.fluid(2, 0, 0), None);
    }

    #[test]
    fn waterlogged_lists_the_cells_by_position() {
        let mut c = Chunk::filled(PLANT);
        c.set_fluid(15, 383, 15, Some(Fluid::Salt));
        c.set_fluid(1, 2, 3, Some(Fluid::Fresh));
        c.set(9, 9, 9, BlockId::Water(Fluid::Spring)); // plain water isn't listed
        let listed: Vec<_> = c.waterlogged().collect();
        assert_eq!(
            listed,
            [([1, 2, 3], Fluid::Fresh), ([15, 383, 15], Fluid::Salt)]
        );
    }

    #[test]
    fn a_cell_holding_water_dims_sky_light_like_water() {
        let mut c = Chunk::filled(PLANT);
        assert!(!c.dims_sky(3, 3, 3), "a plant alone doesn't");
        c.set_fluid(3, 3, 3, Some(Fluid::Fresh));
        assert!(c.dims_sky(3, 3, 3));
        assert!(!c.dims_sky(3, 4, 3));
        c.set(7, 7, 7, BlockId::Water(Fluid::Salt));
        assert!(c.dims_sky(7, 7, 7));
    }

    #[test]
    fn reading_water_outside_the_chunk_panics() {
        let c = Chunk::new();
        assert!(catch_unwind(|| c.fluid(CHUNK_X, 0, 0)).is_err());
        assert!(catch_unwind(|| c.dims_sky(0, CHUNK_Y, 0)).is_err());
    }
    #[test]
    fn what_snow_buries_stays_while_it_deepens_and_goes_with_it() {
        let mut c = Chunk::new();
        let buried = Buried {
            block: BlockId::TallGrass,
            fluid: None,
            above: None,
        };
        c.bury(1, 2, 3, Some(buried));
        assert_eq!(c.buried(1, 2, 3), None, "nothing to bury it under");
        c.set(1, 2, 3, BlockId::SnowLayers(1));
        c.bury(1, 2, 3, Some(buried));
        c.set(1, 2, 3, BlockId::SnowLayers(4));
        assert_eq!(c.buried(1, 2, 3), Some(buried));

        let index = Chunk::index(1, 2, 3) as u32;
        let changes = c.changes([index].into_iter(), Vec::new());
        assert_eq!(changes.buried, [(index, buried)]);
        let mut again = Chunk::new();
        again.restore(&changes);
        assert_eq!(again.get(1, 2, 3), Some(BlockId::SnowLayers(4)));
        assert_eq!(again.buried(1, 2, 3), Some(buried));

        c.set(1, 2, 3, BlockId::Air);
        assert_eq!(c.buried(1, 2, 3), None);
    }
}
