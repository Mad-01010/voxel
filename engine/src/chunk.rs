//! Voxel data only. No meshing, no vertices, no wgpu: nothing in here should
//! import from mesh, mesher, vertex or renderer.

/// What a cell of the world is made of.
///
/// The discriminants are written out and fixed (`repr(u16)`) so the numbers stay
/// stable if blocks are ever stored or sent as integers. Add new blocks at the end
/// rather than renumbering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum BlockId {
    /// Empty space. Transparent, and the default contents of a new chunk.
    Air = 0,
    Stone = 1,
    Dirt = 2,
    /// Dirt with grass on top. Tinted by the biome colour.
    Grass = 3,
    /// A light source: opaque, and gives off full-strength block light.
    Lamp = 4,
}

impl BlockId {
    /// Whether the block stops light and hides the faces of blocks behind it.
    ///
    /// Opaque blocks block light and cast ambient occlusion, and a face between two
    /// opaque blocks is never drawn. Everything except `Air` is opaque for now.
    pub fn is_opaque(self) -> bool {
        match self {
            BlockId::Air => false,
            BlockId::Stone => true,
            BlockId::Dirt => true,
            BlockId::Grass => true,
            BlockId::Lamp => true,
        }
    }

    /// The block light level the block gives off, from 0 (none) to `MAX_LIGHT`.
    ///
    /// This is the level of the block's own cell, which then spreads outward and
    /// weakens by one for each block it travels.
    pub fn emission(self) -> u8 {
        match self {
            BlockId::Lamp => 15,
            _ => 0,
        }
    }
    /// Every block, in discriminant order.
    #[allow(dead_code)]
    pub const ALL: [BlockId; 5] = [
        BlockId::Air,
        BlockId::Stone,
        BlockId::Dirt,
        BlockId::Grass,
        BlockId::Lamp,
    ];
}

/// Width of a chunk, in blocks, along x.
pub const CHUNK_X: usize = 16;
/// Height of a chunk, in blocks, along y.
pub const CHUNK_Y: usize = 384;
/// Depth of a chunk, in blocks, along z.
pub const CHUNK_Z: usize = 16;

/// A chunk's position in chunk coordinates (not blocks): chunk [1, 0, 0]
/// covers world blocks x = 16..32 when CHUNK_X is 16.
pub type ChunkPos = [i32; 3];

/// A fixed-size block of the world: `CHUNK_X` x `CHUNK_Y` x `CHUNK_Z` cells.
///
/// Positions inside a chunk are local, from 0 up to (but not including) the chunk
/// size on each axis. Converting from world positions is done by
/// `world::split_world_pos`.
#[derive(Clone)]
pub struct Chunk {
    /// One block per cell, laid out by [`Chunk::index`].
    blocks: Vec<BlockId>,
}

impl Chunk {
    /// Creates a chunk of all `Air`.
    pub fn new() -> Self {
        Self::filled(BlockId::Air)
    }

    /// Creates a chunk with every cell set to `block`.
    ///
    /// * `block`: The block to fill the chunk with.
    pub fn filled(block: BlockId) -> Self {
        Self {
            blocks: vec![block; CHUNK_X * CHUNK_Y * CHUNK_Z],
        }
    }

    /// Where a local position lives in `blocks`.
    ///
    /// x varies fastest, so loops should nest z outermost and x innermost to walk
    /// memory in order. Doesn't check the range: callers do.
    ///
    /// * `x`, `y`, `z`: The local position.
    fn index(x: usize, y: usize, z: usize) -> usize {
        x + CHUNK_X * (y + CHUNK_Y * z)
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

    /// Writes the block at a local position.
    ///
    /// * `x`, `y`, `z`: The local position.
    /// * `block`: The block to put there.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the chunk: writing outside a chunk is a
    /// bug, not a normal case.
    pub fn set(&mut self, x: usize, y: usize, z: usize, block: BlockId) {
        assert!(
            x < CHUNK_X && y < CHUNK_Y && z < CHUNK_Z,
            "set out of range"
        );
        self.blocks[Self::index(x, y, z)] = block;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// Never called: it's here so adding a block is a compile error until you've
    /// looked at this file. Add the new variant here *and* to `BlockId::ALL`.
    #[allow(dead_code)]
    fn all_must_list_every_block(b: BlockId) {
        match b {
            BlockId::Air | BlockId::Stone | BlockId::Dirt | BlockId::Grass | BlockId::Lamp => {}
        }
    }

    // BlockId

    #[test]
    fn discriminants_are_fixed() {
        // The doc promises these never change; saved or sent blocks depend on it.
        assert_eq!(BlockId::Air as u16, 0);
        assert_eq!(BlockId::Stone as u16, 1);
        assert_eq!(BlockId::Dirt as u16, 2);
        assert_eq!(BlockId::Grass as u16, 3);
        assert_eq!(BlockId::Lamp as u16, 4);
    }

    #[test]
    fn all_is_in_discriminant_order_with_no_gaps() {
        for (i, block) in BlockId::ALL.iter().enumerate() {
            assert_eq!(*block as u16, i as u16, "{block:?}");
        }
    }

    #[test]
    fn only_air_is_see_through() {
        for block in BlockId::ALL {
            assert_eq!(block.is_opaque(), block != BlockId::Air, "{block:?}");
        }
    }

    #[test]
    fn only_lamps_give_off_light() {
        for block in BlockId::ALL {
            let expected = if block == BlockId::Lamp { 15 } else { 0 };
            assert_eq!(block.emission(), expected, "{block:?}");
        }
    }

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
        c.set(3, 70, 9, BlockId::Grass);
        assert_eq!(c.get(3, 70, 9), Some(BlockId::Grass));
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
}
