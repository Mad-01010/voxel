//! A chunk plus a one-cell border of its neighbours: everything the mesher needs
//! to read, copied out of the world so a meshing job owns it outright.
//! Depends on chunk only: no World, no mesh, no wgpu.

use crate::chunk::{BlockId, CHUNK_X, CHUNK_Y, CHUNK_Z};

/// Cells along x in the padded copy: the chunk plus one border cell on each side.
const PX: usize = CHUNK_X + 2;
/// Cells along y in the padded copy: the chunk plus one border cell on each side.
const PY: usize = CHUNK_Y + 2;
/// Cells along z in the padded copy: the chunk plus one border cell on each side.
const PZ: usize = CHUNK_Z + 2;

/// A copy of one chunk and the one-cell border around it: its blocks, block light and
/// sky light.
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
}

impl MeshInput {
    /// Creates a copy with every cell air and dark in both channels.
    pub fn new() -> Self {
        Self {
            blocks: vec![BlockId::Air; PX * PY * PZ],
            light: vec![0; PX * PY * PZ],
            sky: vec![0; PX * PY * PZ],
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
    #[should_panic(expected = "mesh input read outside the border")]
    fn the_panic_says_what_went_wrong() {
        MeshInput::new().block(0, MAX_Y + 1, 0);
    }
}
