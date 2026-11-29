//! The biome layer stack: tu
//! point, into a biome every 4 blocks, with natural, wiggly borders. A port of TFC's
//! `TFCLayers.createRegionBiomeLayer` and the layer framework under it.
//!
//! A *layer* produces biomes on its own grid. The first layer reads the region grid;
//! each [`zoom`] layer doubles the resolution (halves the cell size), and the other
//! layers rewrite cells by looking at their neighbours. Five zooms take 128-block
//! cells down to 4-block "quarts".
//!
//! Layers here work on whole rectangles ([`Area`]) rather than one cell at a time:
//! to fill a rectangle, a layer asks its parent for the (slightly larger) rectangle it
//! reads from, then computes every cell from that. Each cell's randomness comes only
//! from the layer's seed and the cell's position ([`cell_rng`]), so a cell's biome is
//! the same whichever rectangle it was computed as part of. That's what keeps chunk
//! borders seamless.
//!
//! Layers are generic over what a cell holds: biomes for the biome stack, rock kinds
//! and seeds for the rock stack ([`crate::rock_layers`]). The zoom and smoothing layers
//! work for anything that can be copied and compared. Everything defaults to [`Biome`],
//! so `Layer` on its own still means a layer of biomes.

pub mod region;
pub mod rules;
pub mod smooth;
pub mod zoom;

use std::sync::Arc;

use crate::{biome::Biome, region::RegionGenerator, rng::Rng};

/// A rectangle of cells on one layer's grid.
///
/// Covers `x0..x0 + width` and `z0..z0 + height`, in that layer's own coordinates
/// (grid points for the first layer, quarts for the last).
#[derive(Clone, Debug, PartialEq)]
pub struct Area<T> {
    /// The smallest x the area covers.
    pub x0: i32,
    /// The smallest z the area covers.
    pub z0: i32,
    /// How many cells along x.
    pub width: usize,
    /// How many cells along z.
    pub height: usize,
    /// One value per cell, x varying fastest.
    cells: Vec<T>,
}

/// A rectangle of biomes: what the biome stack's layers produce.
pub type BiomeArea = Area<Biome>;

impl<T: Copy> Area<T> {
    /// Creates an area with every cell set to `fill`.
    pub fn new(x0: i32, z0: i32, width: usize, height: usize, fill: T) -> Self {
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
        mut f: impl FnMut(i32, i32) -> T,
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

    /// The cell at `(x, z)`, in layer coordinates.
    ///
    /// # Panics
    ///
    /// If `(x, z)` is outside the area: a layer reading outside what it asked its
    /// parent for is a bug.
    pub fn get(&self, x: i32, z: i32) -> T {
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

/// One stage of a stack: something that can fill a rectangle of its grid with `T`s.
///
/// `Send + Sync` so one stack can be shared by every worker thread generating chunks.
/// `T` defaults to [`Biome`], so `dyn Layer` is a layer of biomes.
pub trait Layer<T = Biome>: Send + Sync {
    /// The cells in the `width` x `height` rectangle whose smallest corner is
    /// `(x0, z0)`, in this layer's coordinates.
    fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> Area<T>;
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
pub struct AdjacentLayer<T = Biome> {
    /// This layer's seed, for rules that make random choices.
    pub seed: u64,
    /// The layer it reads from.
    pub parent: Box<dyn Layer<T>>,
    /// Decides a cell. Called with the cell's random numbers and its neighbourhood.
    pub rule: fn(&mut Rng, Neighbours<T>) -> T,
}

/// A cell and its four neighbours. North is -z, east is +x, as in TFC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Neighbours<T = Biome> {
    pub north: T,
    pub east: T,
    pub south: T,
    pub west: T,
    pub center: T,
}

impl<T: Copy> Neighbours<T> {
    /// Whether any of the four neighbours (not the centre) satisfies `test`.
    pub fn any(&self, test: impl Fn(T) -> bool) -> bool {
        test(self.north) || test(self.east) || test(self.south) || test(self.west)
    }
}

impl<T: Copy + Send + Sync> Layer<T> for AdjacentLayer<T> {
    fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> Area<T> {
        // One cell of margin on every side, so each cell can see its neighbours.
        let parent = self.parent.area(x0 - 1, z0 - 1, width + 2, height + 2);
        Area::from_fn(x0, z0, width, height, |x, z| {
            let around = Neighbours {
                north: parent.get(x, z - 1),
                east: parent.get(x + 1, z),
                south: parent.get(x, z + 1),
                west: parent.get(x - 1, z),
                center: parent.get(x, z),
            };
            (self.rule)(&mut cell_rng(self.seed, x, z), around)
        })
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
    biome_stack_over(Box::new(region::RegionLayer { generator }), seed)
}

/// [`biome_stack`] over any source of grid-scale biomes, not just the region
/// simulation. The tests use it to run the stack over a made-up map.
///
/// * `source`: Biomes on the 128-block grid.
/// * `seed`: The world seed.
pub fn biome_stack_over(source: Box<dyn Layer>, seed: u64) -> Box<dyn Layer> {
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
    let mut layer = adjacent(next(), source, rules::region_edge);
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
pub(crate) mod tests {
    use super::*;

    /// A layer that returns whatever its function says, for testing other layers.
    pub(crate) struct FnLayer<F>(pub F);

    impl<T: Copy, F: Fn(i32, i32) -> T + Send + Sync> Layer<T> for FnLayer<F> {
        fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> Area<T> {
            Area::from_fn(x0, z0, width, height, &self.0)
        }
    }

    #[test]
    fn areas_hold_any_copyable_value() {
        let area = Area::from_fn(0, 0, 3, 2, |x, z| (x, z * 10));
        assert_eq!(area.get(2, 1), (2, 10));
        let layer = FnLayer(|x: i32, z: i32| x + z);
        assert_eq!(layer.area(-1, -1, 2, 2).get(0, 0), 0);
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

    /// A made-up grid-scale map: squares of 8x8 grid points, alternating plains and
    /// hills. Neither border rule touches a plains/hills border, so only the zooms and
    /// smoothing move it.
    fn chequered() -> Box<dyn Layer> {
        Box::new(FnLayer(|gx: i32, gz: i32| {
            if (gx.div_euclid(8) + gz.div_euclid(8)).rem_euclid(2) == 0 {
                Biome::Plains
            } else {
                Biome::Hills
            }
        }))
    }

    #[test]
    fn away_from_borders_the_stack_keeps_the_source_biome() {
        // The zooms move a border less than one grid cell (64 + 32 + 16 + 8 + 4 blocks
        // at most), so every quart two or more grid cells inside a square keeps its
        // square's biome.
        let stack = biome_stack_over(chequered(), 42);
        let quarts = 512; // 2048 blocks: 16 grid points, two squares each way
        let area = stack.area(0, 0, quarts, quarts);
        let quarts_per_grid = 128 / QUART_WIDTH_IN_BLOCKS;
        let mut checked = 0;
        for z in 0..quarts as i32 {
            for x in 0..quarts as i32 {
                let (gx, gz) = (x / quarts_per_grid, z / quarts_per_grid);
                let inside = |g: i32| (2..=5).contains(&g.rem_euclid(8));
                if inside(gx) && inside(gz) {
                    let expected = if (gx / 8 + gz / 8) % 2 == 0 {
                        Biome::Plains
                    } else {
                        Biome::Hills
                    };
                    assert_eq!(area.get(x, z), expected, "quart ({x}, {z})");
                    checked += 1;
                }
            }
        }
        assert_eq!(
            checked,
            2 * 2 * (4 * 32) * (4 * 32),
            "every square's middle was checked"
        );
    }

    #[test]
    fn borders_are_moved_by_the_zooms_not_left_straight() {
        // If the zooms did nothing, every border quart would match its grid point. The
        // whole point of the stack is that some don't.
        let stack = biome_stack_over(chequered(), 42);
        let area = stack.area(0, 0, 512, 512);
        let quarts_per_grid = 128 / QUART_WIDTH_IN_BLOCKS;
        let moved = (0..512)
            .flat_map(|z| (0..512).map(move |x| (x, z)))
            .filter(|&(x, z)| {
                let (gx, gz) = (x / quarts_per_grid, z / quarts_per_grid);
                let source = if (gx / 8 + gz / 8) % 2 == 0 {
                    Biome::Plains
                } else {
                    Biome::Hills
                };
                area.get(x, z) != source
            })
            .count();
        assert!(
            moved > 1000,
            "only {moved} quarts differ from a straight-edged map"
        );
    }
}
