//! The biome layer stack: turns the region simulation's biomes, one per 128-block grid
//! point, into a biome every 4 blocks, with natural, wiggly borders. A port of TFC's
//! `TFCLayers.createRegionBiomeLayer` and the layer framework under it.
//!
//! A *layer* produces biomes on its own grid. The first layer reads the region grid;
//! each [`zoom`] layer doubles the resolution (halves the cell size), and the other
//! layers rewrite cells by looking at their neighbours. Five zooms take 128-block
//! cells down to 4-block "quarts".
//!
//! Layers here work on whole rectangles ([`BiomeArea`]) rather than one cell at a time:
//! to fill a rectangle, a layer asks its parent for the (slightly larger) rectangle it
//! reads from, then computes every cell from that. Each cell's randomness comes only
//! from the layer's seed and the cell's position ([`cell_rng`]), so a cell's biome is
//! the same whichever rectangle it was computed as part of. That's what keeps chunk
//! borders seamless.

pub mod region;
pub mod rules;
pub mod smooth;
pub mod zoom;

use std::sync::Arc;

use crate::{biome::Biome, region::RegionGenerator, rng::Rng};

/// A rectangle of biomes on one layer's grid.
///
/// Covers `x0..x0 + width` and `z0..z0 + height`, in that layer's own coordinates
/// (grid points for the first layer, quarts for the last).
#[derive(Clone, Debug, PartialEq)]
pub struct BiomeArea {
    /// The smallest x the area covers.
    pub x0: i32,
    /// The smallest z the area covers.
    pub z0: i32,
    /// How many cells along x.
    pub width: usize,
    /// How many cells along z.
    pub height: usize,
    /// One biome per cell, x varying fastest.
    cells: Vec<Biome>,
}

impl BiomeArea {
    /// Creates an area with every cell set to `fill`.
    pub fn new(x0: i32, z0: i32, width: usize, height: usize, fill: Biome) -> Self {
        Self {
            x0,
            z0,
            width,
            height,
            cells: vec![fill; width * height],
        }
    }

    /// Creates an area by calling `f(x, z)` for every cell, in layer coordinates.
    pub fn from_fn(
        x0: i32,
        z0: i32,
        width: usize,
        height: usize,
        mut f: impl FnMut(i32, i32) -> Biome,
    ) -> Self {
        let mut cells = Vec::with_capacity(width * height);
        for dz in 0..height as i32 {
            for dx in 0..width as i32 {
                cells.push(f(x0 + dx, z0 + dz));
            }
        }
        Self {
            x0,
            z0,
            width,
            height,
            cells,
        }
    }

    /// Whether `(x, z)` is inside the area.
    pub fn contains(&self, x: i32, z: i32) -> bool {
        (self.x0..self.x0 + self.width as i32).contains(&x)
            && (self.z0..self.z0 + self.height as i32).contains(&z)
    }

    /// The biome at `(x, z)`, in layer coordinates.
    ///
    /// # Panics
    ///
    /// If `(x, z)` is outside the area: a layer reading outside what it asked its
    /// parent for is a bug.
    pub fn get(&self, x: i32, z: i32) -> Biome {
        assert!(
            self.contains(x, z),
            "({x}, {z}) is outside the area at ({}, {}) {}x{}",
            self.x0,
            self.z0,
            self.width,
            self.height
        );
        self.cells[(x - self.x0) as usize + self.width * (z - self.z0) as usize]
    }
}

/// One stage of the stack: something that can fill a rectangle of its grid with biomes.
///
/// `Send + Sync` so one stack can be shared by every worker thread generating chunks.
pub trait Layer: Send + Sync {
    /// The biomes in the `width` x `height` rectangle whose smallest corner is
    /// `(x0, z0)`, in this layer's coordinates.
    fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> BiomeArea;
}

/// The random numbers for one cell of one layer.
///
/// Depends only on the layer's seed and the cell's position, never on which rectangle
/// is being filled, so the same cell always makes the same choices.
///
/// * `seed`: The layer's seed.
/// * `x`, `z`: The cell, in the layer's coordinates.
pub fn cell_rng(seed: u64, x: i32, z: i32) -> Rng {
    Rng::from_parts(&[seed, x as u32 as u64, z as u32 as u64])
}

/// A layer that rewrites each cell from itself and its four neighbours.
///
/// TFC's `AdjacentTransformLayer`: the shore, edge and smoothing layers are all this
/// shape, differing only in the rule.
pub struct AdjacentLayer {
    /// This layer's seed, for rules that make random choices.
    pub seed: u64,
    /// The layer it reads from.
    pub parent: Box<dyn Layer>,
    /// Decides a cell. Called with the cell's random numbers and its neighbourhood.
    pub rule: fn(&mut Rng, Neighbours) -> Biome,
}

/// A cell and its four neighbours. North is -z, east is +x, as in TFC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Neighbours {
    pub north: Biome,
    pub east: Biome,
    pub south: Biome,
    pub west: Biome,
    pub center: Biome,
}

impl Neighbours {
    /// Whether any of the four neighbours (not the centre) satisfies `test`.
    pub fn any(&self, test: impl Fn(Biome) -> bool) -> bool {
        test(self.north) || test(self.east) || test(self.south) || test(self.west)
    }
}

impl Layer for AdjacentLayer {
    /// Asks the parent for the area grown by one cell on every side (so every cell can
    /// see all four neighbours), then builds each cell's [`Neighbours`] from it and
    /// passes them to `rule`, with that cell's [`cell_rng`].
    fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> BiomeArea {
        let _ = (x0, z0, width, height, &self.parent, self.rule, self.seed);
        todo!("parent area with a one-cell margin, then the rule for every cell")
    }
}

/// Builds TFC's biome stack over a region generator: region biomes at the 128-block
/// grid, down to a biome per 4-block quart.
///
/// The stages, and the scale each runs at (TFC's order):
/// - 128 blocks: region biomes, then [`rules::region_edge`]
/// - zoom to 64: [`rules::shore_and_river`], [`rules::more_shores`], [`rules::ice_sheet_edge`]
/// - zoom to 32, 16, 8, 4
/// - 4 blocks: [`smooth::smooth`]
///
/// * `generator`: The region simulation to read biomes from.
/// * `seed`: The world seed. Each stage gets its own seed drawn from it, in order.
pub fn biome_stack(generator: Arc<RegionGenerator>, seed: u64) -> Box<dyn Layer> {
    let mut seeds = Rng::new(seed);
    let mut next = move || seeds.next_u64();

    let adjacent = |seed: u64,
                    parent: Box<dyn Layer>,
                    rule: fn(&mut Rng, Neighbours) -> Biome|
     -> Box<dyn Layer> { Box::new(AdjacentLayer { seed, parent, rule }) };
    let zoom = |seed: u64, parent: Box<dyn Layer>| -> Box<dyn Layer> {
        Box::new(zoom::ZoomLayer { seed, parent })
    };

    // Grid scale: 128 blocks.
    let mut layer: Box<dyn Layer> = Box::new(region::RegionLayer { generator });
    layer = adjacent(next(), layer, rules::region_edge);
    layer = zoom(next(), layer);

    // 64 blocks.
    layer = adjacent(next(), layer, rules::shore_and_river);
    layer = adjacent(next(), layer, rules::more_shores);
    layer = adjacent(next(), layer, rules::ice_sheet_edge);
    layer = zoom(next(), layer);
    layer = zoom(next(), layer);

    // Chunk scale: 16 blocks.
    layer = zoom(next(), layer);
    layer = zoom(next(), layer);

    // Quart scale: 4 blocks.
    adjacent(next(), layer, smooth::smooth)
}

/// Blocks per cell of the stack's final layer.
pub const QUART_WIDTH_IN_BLOCKS: i32 = 4;

/// The quart containing a block coordinate.
pub fn block_to_quart(block: i32) -> i32 {
    block.div_euclid(QUART_WIDTH_IN_BLOCKS)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A layer that returns whatever its function says, for testing other layers.
    pub(crate) struct FnLayer<F: Fn(i32, i32) -> Biome + Send + Sync>(pub F);

    impl<F: Fn(i32, i32) -> Biome + Send + Sync> Layer for FnLayer<F> {
        fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> BiomeArea {
            BiomeArea::from_fn(x0, z0, width, height, &self.0)
        }
    }

    #[test]
    fn an_area_reads_back_what_it_was_built_with() {
        let area = BiomeArea::from_fn(-3, 5, 4, 2, |x, z| {
            if x == -1 && z == 6 {
                Biome::Hills
            } else {
                Biome::Plains
            }
        });
        assert_eq!(area.get(-1, 6), Biome::Hills);
        assert_eq!(area.get(-3, 5), Biome::Plains);
        assert_eq!(area.get(0, 6), Biome::Plains);
        assert!(area.contains(0, 6) && !area.contains(1, 6) && !area.contains(-3, 4));
    }

    #[test]
    #[should_panic(expected = "outside the area")]
    fn reading_outside_an_area_panics() {
        BiomeArea::new(0, 0, 2, 2, Biome::Plains).get(2, 0);
    }

    #[test]
    fn cell_randomness_depends_only_on_seed_and_position() {
        assert_eq!(cell_rng(7, 3, -4).next_u64(), cell_rng(7, 3, -4).next_u64());
        assert_ne!(
            cell_rng(7, 3, -4).next_u64(),
            cell_rng(7, -4, 3).next_u64(),
            "x and z are not interchangeable"
        );
        assert_ne!(cell_rng(7, 3, -4).next_u64(), cell_rng(8, 3, -4).next_u64());
    }

    #[test]
    fn an_adjacent_layer_shows_each_cell_its_own_neighbours() {
        // A rule that reports which neighbour is the "marked" one.
        fn which(_: &mut Rng, n: Neighbours) -> Biome {
            let marked = Biome::Mountains;
            if n.north == marked {
                Biome::Ocean
            } else if n.east == marked {
                Biome::Hills
            } else if n.south == marked {
                Biome::Lake
            } else if n.west == marked {
                Biome::Plains
            } else {
                Biome::Badlands
            }
        }
        let parent = FnLayer(|x, z| {
            if (x, z) == (5, 5) {
                Biome::Mountains
            } else {
                Biome::Shore
            }
        });
        let layer = AdjacentLayer {
            seed: 0,
            parent: Box::new(parent),
            rule: which,
        };
        let area = layer.area(4, 4, 3, 3);
        assert_eq!(area.get(5, 6), Biome::Ocean, "(5, 5) is north of (5, 6)");
        assert_eq!(area.get(4, 5), Biome::Hills, "(5, 5) is east of (4, 5)");
        assert_eq!(area.get(5, 4), Biome::Lake, "(5, 5) is south of (5, 4)");
        assert_eq!(area.get(6, 5), Biome::Plains, "(5, 5) is west of (6, 5)");
        assert_eq!(area.get(5, 5), Biome::Badlands);
    }

    #[test]
    fn quarts_floor_negative_blocks() {
        assert_eq!(block_to_quart(0), 0);
        assert_eq!(block_to_quart(3), 0);
        assert_eq!(block_to_quart(4), 1);
        assert_eq!(block_to_quart(-1), -1);
        assert_eq!(block_to_quart(-4), -1);
        assert_eq!(block_to_quart(-5), -2);
    }

    // ---- the whole stack ----

    fn stack() -> Box<dyn Layer> {
        biome_stack(Arc::new(RegionGenerator::new(42)), 42)
    }

    #[test]
    fn the_stack_gives_the_same_biome_whichever_area_it_is_part_of() {
        // The seamless-chunks guarantee: a small area must match the same cells of a
        // bigger one around it.
        let stack = stack();
        let big = stack.area(100, -40, 48, 48);
        let small = stack.area(117, -23, 9, 7);
        for z in -23..-16 {
            for x in 117..126 {
                assert_eq!(small.get(x, z), big.get(x, z), "({x}, {z})");
            }
        }
    }

    #[test]
    fn the_stack_is_deterministic() {
        let generator = Arc::new(RegionGenerator::new(42));
        let a = biome_stack(generator.clone(), 42).area(0, 0, 32, 32);
        let b = biome_stack(generator, 42).area(0, 0, 32, 32);
        assert_eq!(a, b);
    }

    #[test]
    fn far_from_any_border_the_stack_agrees_with_the_region() {
        // Count how often a quart's biome matches the region biome of its grid point.
        // Borders and shores change some, but most of the map is the region's biome.
        let generator = Arc::new(RegionGenerator::new(42));
        let stack = biome_stack(generator.clone(), 42);
        let area = stack.area(0, 0, 256, 256); // 1024 x 1024 blocks
        let mut same = 0;
        for z in 0..256 {
            for x in 0..256 {
                let point =
                    generator.sample_block(x * QUART_WIDTH_IN_BLOCKS, z * QUART_WIDTH_IN_BLOCKS);
                same += (point.biome == Some(area.get(x, z))) as usize;
            }
        }
        let fraction = same as f64 / (256.0 * 256.0);
        assert!(
            fraction > 0.6,
            "only {fraction:.2} of quarts match their region biome"
        );
    }
}
