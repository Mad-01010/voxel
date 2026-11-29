//! A chunk plus a one-cell border of its neighbours: everything the mesher needs
//! to read, copied out of the world so a meshing job owns it outright.
//! Depends on chunk only: no World, no mesh, no wgpu.

use worldgen::surface::ColumnClimate;

use crate::world::chunk::{BlockId, CHUNK_X, CHUNK_Y, CHUNK_Z};

/// Cells along x in the padded copy: the chunk plus one border cell on each side.
const PX: usize = CHUNK_X + 2;
/// Cells along y in the padded copy: the chunk plus one border cell on each side.
const PY: usize = CHUNK_Y + 2;
/// Cells along z in the padded copy: the chunk plus one border cell on each side.
const PZ: usize = CHUNK_Z + 2;

/// A copy of one chunk and the one-cell border around it: its blocks, block light and
/// sky light, and the climate of each column (which colours grass and leaves).
///
/// The border is what lets the mesher decide about faces, ambient occlusion and light
/// at a chunk's edge without reaching into the world. Cells the world couldn't fill
/// in (an unloaded neighbour) stay as air, with no light.
///
/// Coordinates run -1..=CHUNK_X (and likewise for y and z): -1 and CHUNK_X are the
/// neighbours' border cells, 0..CHUNK_X is the chunk itself. Every access outside
/// that range panics.
#[derive(Clone)]
pub struct MeshInput {
    /// The block in each cell.
    blocks: Vec<BlockId>,
    /// Block light of each cell, 0..=15.
    light: Vec<u8>,
    /// Sky light of each cell, 0..=15.
    sky: Vec<u8>,
    /// The climate of each column, x fastest, border included.
    climates: Vec<ColumnClimate>,
    /// Where the chunk is: the world position of its cell (0, 0, 0), in blocks. For
    /// whatever is picked by position, so it doesn't repeat from chunk to chunk.
    origin: [i32; 3],
}

impl MeshInput {
    /// Creates a copy with every cell air and dark in both channels.
    pub fn new() -> Self {
        Self {
            blocks: vec![BlockId::Air; PX * PY * PZ],
            light: vec![0; PX * PY * PZ],
            sky: vec![0; PX * PY * PZ],
            climates: vec![ColumnClimate::MILD; PX * PZ],
            origin: [0; 3],
        }
    }

    /// The world position of the chunk's cell (0, 0, 0), in blocks.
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
    fn index(x: isize, y: isize, z: isize) -> usize {
        assert!(
            (-1..=CHUNK_X as isize).contains(&x)
                && (-1..=CHUNK_Y as isize).contains(&y)
                && (-1..=CHUNK_Z as isize).contains(&z),
            "mesh input read outside the border: ({x}, {y}, {z})"
        );
        let (x, y, z) = ((x + 1) as usize, (y + 1) as usize, (z + 1) as usize);
        x + PX * (y + PY * z)
    }

    /// The block at a position.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border.
    pub fn block(&self, x: isize, y: isize, z: isize) -> BlockId {
        self.blocks[Self::index(x, y, z)]
    }

    /// The block light at a position.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border.
    pub fn light(&self, x: isize, y: isize, z: isize) -> u8 {
        self.light[Self::index(x, y, z)]
    }

    /// The sky light at a position.
    ///
    /// * `x`, `y`, `z`: The position, from -1 up to and including the chunk size.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the border.
    pub fn sky(&self, x: isize, y: isize, z: isize) -> u8 {
        self.sky[Self::index(x, y, z)]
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
        let i = Self::index(x, y, z);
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
        let i = Self::index(x, y, z);
        self.sky[i] = level;
    }
}

impl Default for MeshInput {
    fn default() -> Self {
        Self::new()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
        let len = PX * PY * PZ;
        let mut seen = vec![false; len];
        for z in -1..=MAX_Z {
            for y in -1..=MAX_Y {
                for x in -1..=MAX_X {
                    let slot = MeshInput::index(x, y, z);
                    assert!(slot < len, "({x}, {y}, {z}) -> {slot} is past the end");
                    assert!(!seen[slot], "({x}, {y}, {z}) -> {slot} is already taken");
                    seen[slot] = true;
                }
            }
        }
    }

    #[test]
    fn the_near_and_far_border_corners_are_the_first_and_last_slots() {
        assert_eq!(MeshInput::index(-1, -1, -1), 0);
        assert_eq!(MeshInput::index(MAX_X, MAX_Y, MAX_Z), PX * PY * PZ - 1);
    }

    #[test]
    fn border_and_interior_cells_round_trip_without_aliasing() {
        let mut i = MeshInput::new();
        i.set(-1, -1, -1, BlockId::Stone, 3);
        i.set(MAX_X, MAX_Y, MAX_Z, BlockId::Dirt, 9);
        i.set(0, 0, 0, BlockId::Grass, 15);
        assert_eq!(
            (i.block(-1, -1, -1), i.light(-1, -1, -1)),
            (BlockId::Stone, 3)
        );
        assert_eq!(
            (i.block(MAX_X, MAX_Y, MAX_Z), i.light(MAX_X, MAX_Y, MAX_Z)),
            (BlockId::Dirt, 9)
        );
        assert_eq!((i.block(0, 0, 0), i.light(0, 0, 0)), (BlockId::Grass, 15));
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
    fn climates_blend_between_column_centres() {
        let mut i = MeshInput::new();
        let at = |t: f32| ColumnClimate {
            temperature: t,
            rainfall: 100.0,
            rain_variance: 0.0,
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
}
