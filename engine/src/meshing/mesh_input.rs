//! Some or all of a chunk plus a one-cell border round it: everything the mesher needs
//! to read, copied out of the world so a meshing job owns it outright.
//! Depends on chunk only: no World, no mesh, no wgpu.

use worldgen::{fluid::Fluid, surface::ColumnClimate};

use crate::blocks::BlockId;
use crate::meshing::SectionMask;
use crate::world::chunk::{CHUNK_X, CHUNK_Z};
use crate::world::visibility::SECTION_HEIGHT;

/// Cells along x in the padded copy: the chunk plus one border cell on each side.
const PX: usize = CHUNK_X + 2;
/// Cells along z in the padded copy: the chunk plus one border cell on each side.
const PZ: usize = CHUNK_Z + 2;

/// A copy of one chunk and the one-cell border around it: its blocks, the water its
/// cells hold alongside their blocks, block light and sky light, and the climate of each
/// column (which colours grass and leaves).
///
/// The border is what lets the mesher decide about faces, ambient occlusion and light
/// at a chunk's edge without reaching into the world. Cells the world couldn't fill
/// in (an unloaded neighbour) stay as air, with no light.
///
/// Coordinates run -1..=CHUNK_X (and likewise for y and z): -1 and CHUNK_X are the
/// neighbours' border cells, 0..CHUNK_X is the chunk itself. A copy made for some of the
/// sections ([`MeshInput::for_sections`]) only has their layers and the one above and
/// below ([`MeshInput::layers`]). Every access outside that range panics.
#[derive(Clone)]
pub struct MeshInput {
    /// The lowest y in the copy.
    first_y: isize,
    /// How many layers it has.
    height: usize,
    /// The block in each cell.
    blocks: Vec<BlockId>,
    /// The water each cell holds alongside its block (a waterlogged plant), or `None`.
    /// Plain water is in `blocks`, not here. Empty, allocating nothing, until a cell is
    /// given some: most chunks and their borders have none.
    held: Vec<Option<Fluid>>,
    /// Block light of each cell, 0..=15.
    light: Vec<u8>,
    /// Sky light of each cell, 0..=15.
    sky: Vec<u8>,
    /// The climate of each column, x fastest, border included.
    climates: Vec<ColumnClimate>,
    /// Where the chunk is: the world position of its cell (0, 0, 0), in blocks. For
    /// whatever is picked by position, so it doesn't repeat from chunk to chunk.
    origin: [i32; 3],
    /// How far through the year it is, 0 (the start of January) to 1: plants are drawn
    /// at the stage of their life they're in then.
    time_of_year: f32,
}

impl MeshInput {
    /// Creates a copy of a whole chunk with every cell air and dark in both channels.
    #[cfg(test)]
    pub fn new() -> Self {
        Self::for_sections(crate::meshing::ALL_SECTIONS)
    }

    /// Creates a copy with room for some of a chunk's sections, and all between them, with
    /// every cell air and dark in both channels.
    ///
    /// * `sections`: The sections: at least one.
    pub fn for_sections(sections: SectionMask) -> Self {
        debug_assert!(sections != 0);
        // The set's lowest and highest bits are its lowest and highest sections.
        let (lowest, past) = (sections.trailing_zeros(), sections.ilog2() + 1);
        let first_y = lowest as isize * SECTION_HEIGHT as isize - 1;
        let height = (past - lowest) as usize * SECTION_HEIGHT + 2;
        let cells = PX * height * PZ;
        Self {
            first_y,
            height,
            blocks: vec![BlockId::Air; cells],
            held: Vec::new(),
            light: vec![0; cells],
            sky: vec![0; cells],
            climates: vec![ColumnClimate::MILD; PX * PZ],
            origin: [0; 3],
            time_of_year: 0.5,
        }
    }

    /// The y values in the copy, the border included.
    pub fn layers(&self) -> std::ops::Range<isize> {
        self.first_y..self.first_y + self.height as isize
    }

    /// How far through the year it is, 0 (the start of January) to 1, for the plants.
    /// Midsummer (0.5) until set.
    pub fn time_of_year(&self) -> f32 {
        self.time_of_year
    }

    /// Sets the time of year the plants are drawn at.
    ///
    /// * `time_of_year`: 0 (the start of January) to 1.
    pub fn set_time_of_year(&mut self, time_of_year: f32) {
        self.time_of_year = time_of_year;
    }

    /// The world position of the chunk's cell (0, 0, 0), in blocks.
    #[cfg(test)]
    pub fn origin(&self) -> [i32; 3] {
        self.origin
    }

    /// Sets where the chunk is: the world position of its cell (0, 0, 0), in blocks.
    pub fn set_origin(&mut self, origin: [i32; 3]) {
        self.origin = origin;
    }

    /// The world position of a cell, in blocks.
    ///
    /// * `x`, `y`, `z`: The cell, in chunk coordinates.
    pub fn world_pos(&self, x: isize, y: isize, z: isize) -> [i32; 3] {
        [
            self.origin[0] + x as i32,
            self.origin[1] + y as i32,
            self.origin[2] + z as i32,
        ]
    }

    /// Where a column lives in `climates`, from -1 up to and including the chunk size.
    ///
    /// # Panics
    ///
    /// Panics if the column is outside the border.
    fn column_index(x: isize, z: isize) -> usize {
        assert!(
            (-1..=CHUNK_X as isize).contains(&x) && (-1..=CHUNK_Z as isize).contains(&z),
            "mesh input climate read outside the border: ({x}, {z})"
        );
        (x + 1) as usize + PX * (z + 1) as usize
    }

    /// A column's climate.
    ///
    /// * `x`, `z`: The column, from -1 up to and including the chunk size.
    ///
    /// # Panics
    ///
    /// Panics if the column is outside the border.
    pub fn climate(&self, x: isize, z: isize) -> ColumnClimate {
        self.climates[Self::column_index(x, z)]
    }

    /// Sets a column's climate.
    ///
    /// * `x`, `z`: The column, from -1 up to and including the chunk size.
    /// * `climate`: Its climate.
    pub fn set_climate(&mut self, x: isize, z: isize, climate: ColumnClimate) {
        self.climates[Self::column_index(x, z)] = climate;
    }

    /// The climate at a point inside the chunk (a vertex), blended between the four
    /// columns whose centres are around it.
    ///
    /// A column's climate is taken to be at its centre, `(x + 0.5, z + 0.5)`, so a block's
    /// corner, where four columns meet, gets their average. Neighbouring faces share
    /// colours at their shared corners, and colours run smoothly across the chunk's
    /// edge, read from the border columns.
    ///
    /// * `position`: The point, in chunk coordinates (0 to the chunk size; y is ignored).
    pub fn climate_at(&self, position: [f32; 3]) -> ColumnClimate {
        // Distance past the centre of the column below and left of the point. A point
        // in 0..=16 has its four columns in -1..=16, inside the border.
        let (fx, fz) = (position[0] - 0.5, position[2] - 0.5);
        let (x0, z0) = (fx.floor(), fz.floor());
        let (tx, tz) = (fx - x0, fz - z0);
        let clamp_x = |x: f32| (x as isize).clamp(-1, CHUNK_X as isize);
        let clamp_z = |z: f32| (z as isize).clamp(-1, CHUNK_Z as isize);
        let at = |x: f32, z: f32| self.climate(clamp_x(x), clamp_z(z));
        let (c00, c10, c01, c11) = (
            at(x0, z0),
            at(x0 + 1.0, z0),
            at(x0, z0 + 1.0),
            at(x0 + 1.0, z0 + 1.0),
        );
        let blend = |f: fn(&ColumnClimate) -> f32| {
            let near = f(&c00) + tx * (f(&c10) - f(&c00));
            let far = f(&c01) + tx * (f(&c11) - f(&c01));
            near + tz * (far - near)
        };
        ColumnClimate {
            temperature: blend(|c| c.temperature),
            rainfall: blend(|c| c.rainfall),
            rain_variance: blend(|c| c.rain_variance),
            base_groundwater: blend(|c| c.base_groundwater),
        }
    }

    /// Where a position lives in the arrays.
    ///
    /// x varies fastest, same convention as `Chunk`. The +1 shifts the border
    /// coordinate -1 to slot 0.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border. Reading further out than one
    /// cell is a bug in the mesher, not a normal case, so it's loud rather than
    /// quietly wrong.
    fn index(&self, x: isize, y: isize, z: isize) -> usize {
        assert!(
            (-1..=CHUNK_X as isize).contains(&x)
                && self.layers().contains(&y)
                && (-1..=CHUNK_Z as isize).contains(&z),
            "mesh input read outside the border: ({x}, {y}, {z})"
        );
        let (x, y, z) = (
            (x + 1) as usize,
            (y - self.first_y) as usize,
            (z + 1) as usize,
        );
        x + PX * (y + self.height * z)
    }

    /// The block at a position.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border.
    pub fn block(&self, x: isize, y: isize, z: isize) -> BlockId {
        self.blocks[self.index(x, y, z)]
    }

    /// The water a cell holds alongside its block (see `Chunk::fluid`): `None` for
    /// plain water, which is the cell's block.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border.
    pub fn held_fluid(&self, x: isize, y: isize, z: isize) -> Option<Fluid> {
        let i = self.index(x, y, z);
        self.held.get(i).copied().flatten()
    }

    /// The water in a cell, whether it's plain water or water held by its block.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border.
    pub fn fluid(&self, x: isize, y: isize, z: isize) -> Option<Fluid> {
        match self.block(x, y, z) {
            BlockId::Water(fluid) | BlockId::FlowingWater(fluid, _) => Some(fluid),
            _ => self.held_fluid(x, y, z),
        }
    }

    /// Sets the water a cell holds alongside its block. The first `Some` allocates the
    /// array for the whole input.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    /// * `fluid`: The water, or `None`.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border.
    pub fn set_held_fluid(&mut self, x: isize, y: isize, z: isize, fluid: Option<Fluid>) {
        let i = self.index(x, y, z);
        if self.held.is_empty() {
            if fluid.is_none() {
                return;
            }
            self.held = vec![None; self.blocks.len()];
        }
        self.held[i] = fluid;
    }

    /// The block light at a position.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border.
    pub fn light(&self, x: isize, y: isize, z: isize) -> u8 {
        self.light[self.index(x, y, z)]
    }

    /// The sky light at a position.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border.
    pub fn sky(&self, x: isize, y: isize, z: isize) -> u8 {
        self.sky[self.index(x, y, z)]
    }

    /// Sets a cell's block and block light. Sky light is set separately with `set_sky`
    /// and stays 0 until it is.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    /// * `block`: The block in the cell.
    /// * `light`: The cell's block light level.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border.
    pub fn set(&mut self, x: isize, y: isize, z: isize, block: BlockId, light: u8) {
        let i = self.index(x, y, z);
        self.blocks[i] = block;
        self.light[i] = light;
    }

    /// Sets a cell's sky light, leaving its block and block light alone.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    /// * `level`: The cell's sky light level.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border.
    pub fn set_sky(&mut self, x: isize, y: isize, z: isize, level: u8) {
        let i = self.index(x, y, z);
        self.sky[i] = level;
    }
}

#[cfg(test)]
impl Default for MeshInput {
    fn default() -> Self {
        Self::new()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::chunk::CHUNK_Y;
    use std::panic::catch_unwind;

    const MAX_X: isize = CHUNK_X as isize;
    const MAX_Y: isize = CHUNK_Y as isize;
    const MAX_Z: isize = CHUNK_Z as isize;

    #[test]
    fn a_new_input_is_air_and_dark() {
        let i = MeshInput::new();
        for (x, y, z) in [(-1, -1, -1), (0, 0, 0), (MAX_X, MAX_Y, MAX_Z)] {
            assert_eq!(i.block(x, y, z), BlockId::Air);
            assert_eq!((i.light(x, y, z), i.sky(x, y, z)), (0, 0));
        }
    }

    #[test]
    fn every_cell_has_its_own_slot() {
        // A wrong stride (CHUNK_X where PX belongs, say) makes two cells share a slot
        // or runs past the end; this catches both, for every cell including the border.
        let whole = MeshInput::new();
        let len = PX * (CHUNK_Y + 2) * PZ;
        let mut seen = vec![false; len];
        for z in -1..=MAX_Z {
            for y in -1..=MAX_Y {
                for x in -1..=MAX_X {
                    let slot = whole.index(x, y, z);
                    assert!(slot < len, "({x}, {y}, {z}) -> {slot} is past the end");
                    assert!(!seen[slot], "({x}, {y}, {z}) -> {slot} is already taken");
                    seen[slot] = true;
                }
            }
        }
    }

    #[test]
    fn the_near_and_far_border_corners_are_the_first_and_last_slots() {
        assert_eq!(MeshInput::new().index(-1, -1, -1), 0);
        assert_eq!(
            MeshInput::new().index(MAX_X, MAX_Y, MAX_Z),
            PX * (CHUNK_Y + 2) * PZ - 1
        );
    }

    #[test]
    fn border_and_interior_cells_round_trip_without_aliasing() {
        let mut i = MeshInput::new();
        i.set(-1, -1, -1, BlockId::Stone, 3);
        i.set(MAX_X, MAX_Y, MAX_Z, BlockId::DIRT, 9);
        i.set(0, 0, 0, BlockId::GRASS, 15);
        assert_eq!(
            (i.block(-1, -1, -1), i.light(-1, -1, -1)),
            (BlockId::Stone, 3)
        );
        assert_eq!(
            (i.block(MAX_X, MAX_Y, MAX_Z), i.light(MAX_X, MAX_Y, MAX_Z)),
            (BlockId::DIRT, 9)
        );
        assert_eq!((i.block(0, 0, 0), i.light(0, 0, 0)), (BlockId::GRASS, 15));
        assert_eq!(i.block(1, 0, 0), BlockId::Air); // neighbours untouched
        assert_eq!(i.light(0, 0, 1), 0);
    }

    #[test]
    fn transposed_coordinates_are_different_cells() {
        let mut i = MeshInput::new();
        i.set(3, 7, 12, BlockId::Stone, 5);
        i.set_sky(3, 7, 12, 8);
        assert_eq!(i.block(7, 3, 12), BlockId::Air);
        assert_eq!(i.block(3, 12, 7), BlockId::Air);
        assert_eq!(i.sky(7, 3, 12), 0);
        assert_eq!(i.sky(3, 12, 7), 0);
    }

    #[test]
    fn sky_and_block_light_are_stored_separately() {
        let mut i = MeshInput::new();
        i.set(2, 3, 4, BlockId::Air, 6);
        i.set_sky(2, 3, 4, 13);
        assert_eq!(i.light(2, 3, 4), 6);
        assert_eq!(i.sky(2, 3, 4), 13);
        // set() must not clobber sky that is already there, nor set_sky() the block.
        i.set(2, 3, 4, BlockId::Stone, 7);
        assert_eq!(i.sky(2, 3, 4), 13);
        i.set_sky(2, 3, 4, 1);
        assert_eq!((i.block(2, 3, 4), i.light(2, 3, 4)), (BlockId::Stone, 7));
    }

    #[test]
    fn one_past_the_border_panics_on_every_side_for_every_accessor() {
        let outside = [
            (-2, 0, 0),
            (MAX_X + 1, 0, 0),
            (0, -2, 0),
            (0, MAX_Y + 1, 0),
            (0, 0, -2),
            (0, 0, MAX_Z + 1),
        ];
        for (x, y, z) in outside {
            #[allow(clippy::type_complexity)]
            let reads: [(&str, fn(&MeshInput, isize, isize, isize)); 3] = [
                ("block", |i, x, y, z| {
                    i.block(x, y, z);
                }),
                ("light", |i, x, y, z| {
                    i.light(x, y, z);
                }),
                ("sky", |i, x, y, z| {
                    i.sky(x, y, z);
                }),
            ];
            for (name, read) in reads {
                let result = catch_unwind(|| read(&MeshInput::new(), x, y, z));
                assert!(result.is_err(), "{name}({x}, {y}, {z}) should panic");
            }
            let result = catch_unwind(|| MeshInput::new().set(x, y, z, BlockId::Stone, 0));
            assert!(result.is_err(), "set({x}, {y}, {z}) should panic");
            let result = catch_unwind(|| MeshInput::new().set_sky(x, y, z, 0));
            assert!(result.is_err(), "set_sky({x}, {y}, {z}) should panic");
        }
    }

    #[test]
    fn held_water_is_kept_apart_from_the_block_and_allocated_only_when_needed() {
        let mut i = MeshInput::new();
        assert!(i.held.is_empty());
        i.set_held_fluid(0, 0, 0, None);
        assert!(i.held.is_empty(), "no water, no array");
        i.set(3, 4, 5, BlockId::TallGrass, 0);
        i.set_held_fluid(3, 4, 5, Some(Fluid::Salt));
        i.set_held_fluid(MAX_X, MAX_Y, MAX_Z, Some(Fluid::Fresh));
        assert_eq!(i.block(3, 4, 5), BlockId::TallGrass);
        assert_eq!(i.held_fluid(3, 4, 5), Some(Fluid::Salt));
        assert_eq!(i.fluid(3, 4, 5), Some(Fluid::Salt));
        assert_eq!(i.held_fluid(MAX_X, MAX_Y, MAX_Z), Some(Fluid::Fresh));
        assert_eq!(i.held_fluid(4, 3, 5), None);
    }

    #[test]
    fn plain_water_is_a_fluid_but_not_held() {
        let mut i = MeshInput::new();
        i.set(1, 1, 1, BlockId::Water(Fluid::Spring), 0);
        assert_eq!(i.fluid(1, 1, 1), Some(Fluid::Spring));
        assert_eq!(i.held_fluid(1, 1, 1), None);
        assert_eq!(i.fluid(1, 2, 1), None);
    }

    #[test]
    fn climates_blend_between_column_centres() {
        let mut i = MeshInput::new();
        let at = |t: f32| ColumnClimate {
            temperature: t,
            rainfall: 100.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        };
        for z in -1..=MAX_Z {
            for x in -1..=MAX_X {
                i.set_climate(x, z, at(x as f32)); // 1 °C warmer per column along x
            }
        }
        // A column's centre gets its own climate; a corner between columns 3 and 4
        // gets the average; the chunk's edges read the border columns.
        assert_eq!(i.climate_at([3.5, 0.0, 7.5]).temperature, 3.0);
        assert_eq!(i.climate_at([4.0, 0.0, 7.0]).temperature, 3.5);
        assert_eq!(i.climate_at([0.0, 0.0, 0.0]).temperature, -0.5);
        assert_eq!(i.climate_at([16.0, 0.0, 16.0]).temperature, 15.5);
        assert_eq!(i.climate_at([16.0, 0.0, 3.0]).rainfall, 100.0);
    }

    #[test]
    fn a_new_input_has_a_mild_climate() {
        assert_eq!(MeshInput::new().climate(-1, MAX_Z), ColumnClimate::MILD);
    }

    #[test]
    #[should_panic(expected = "mesh input read outside the border")]
    fn the_panic_says_what_went_wrong() {
        MeshInput::new().block(0, MAX_Y + 1, 0);
    }

    #[test]
    fn a_copy_for_some_sections_has_their_layers_and_one_either_side() {
        let mut i = MeshInput::for_sections(0b1010);
        assert_eq!(i.layers(), 15..65); // sections 1 to 3: y 16 to 63
        i.set(3, 15, 4, BlockId::Stone, 7);
        i.set(16, 64, 16, BlockId::Lamp, 2);
        assert_eq!(i.block(3, 15, 4), BlockId::Stone);
        assert_eq!(
            (i.block(16, 64, 16), i.light(16, 64, 16)),
            (BlockId::Lamp, 2)
        );
        assert!(catch_unwind(|| MeshInput::for_sections(0b1010).block(0, 14, 0)).is_err());
        assert!(catch_unwind(|| MeshInput::for_sections(0b1010).block(0, 65, 0)).is_err());
    }
}
