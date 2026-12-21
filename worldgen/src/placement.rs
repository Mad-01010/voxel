//! Minecraft's placement modifiers (the `placement` list of a placed feature), the ones
//! TFC's plant features use, run in their order: where a feature is tried in a chunk.
//!
//! A placed feature starts at the chunk's corner, at the bottom of the world, and each
//! modifier turns every position into none, one or several (`Stream.flatMap`). Java's
//! streams are lazy, so each position goes through every later modifier, and into the
//! feature, before the next one is made: random numbers are drawn in that order, and
//! [`place`] walks them the same way (depth first).
//!
//! Must not depend on the engine.

use crate::{
    features::{Ground, worldgen_replaceable},
    fill::{MIN_Y, TerrainBlock, TerrainChunk, WORLD_HEIGHT},
    fluid::Fluid,
    noise::{Noise2D, OpenSimplex2D},
    rng::Rng,
    surface::{ChunkClimate, ColumnClimate},
    trees::forest::{ForestType, temperature_at},
};

use std::sync::OnceLock;

/// TFC's `tfc:climate` placement (`ClimatePlacement`), all of it. Bounds are inclusive;
/// what a feature leaves out is TFC's default (infinite for temperature and groundwater).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FeatureClimate {
    /// The temperature, °C, cooled for the position's height.
    pub temperature: (f32, f32),
    /// The average groundwater, mm (or the average rainfall, if `ignore_rivers`).
    pub groundwater: (f32, f32),
    /// The rain variance, -1 to 1.
    pub rain_variance: (f32, f32),
    /// Whether the rain variance's size is compared, not which season is wetter.
    pub rain_variance_absolute: bool,
    /// The chunk's forest density, 0 to 4.
    pub forest: (u8, u8),
    /// The forest types it's limited to; none means any.
    pub forest_types: &'static [ForestType],
    /// The position's height (TFC y).
    pub elevation: (i32, i32),
    /// Whether the edges of the ranges are thinned (TFC's `fuzzy`).
    pub fuzzy: bool,
    /// Whether rainfall is used in place of groundwater (rivers' boost left out).
    pub ignore_rivers: bool,
}

impl FeatureClimate {
    /// No limits: what a feature leaves out.
    pub const ANY: FeatureClimate = FeatureClimate {
        temperature: (f32::NEG_INFINITY, f32::INFINITY),
        groundwater: (f32::NEG_INFINITY, f32::INFINITY),
        rain_variance: (-1.0, 1.0),
        rain_variance_absolute: false,
        forest: (0, 4),
        forest_types: &[],
        elevation: (-64, 320),
        fuzzy: false,
        ignore_rivers: false,
    };
}

impl FeatureClimate {
    /// Whether a position suits it (TFC's `ClimatePlacement.isValid`, northern hemisphere).
    ///
    /// A fuzzy climate takes how far each value is from its range's middle, as a fraction
    /// of the range's width, and keeps the position only if the product of two random
    /// numbers is more than the largest: the middle always passes, the edges rarely. A
    /// range with an infinite bound has a NaN middle, and then (as with Java's
    /// `Math.max`) the test always fails.
    ///
    /// * `y`: The position's height (TFC y).
    /// * `column`: The column's climate.
    /// * `forest`: The chunk's forest type.
    /// * `rng`: Random numbers: two are drawn if it's fuzzy and in its ranges.
    ///
    /// Returns whether it suits.
    pub fn fits(&self, y: i32, column: ColumnClimate, forest: ForestType, rng: &mut Rng) -> bool {
        let temperature = temperature_at(y, column.temperature);
        let groundwater = if self.ignore_rivers {
            column.rainfall
        } else {
            column.average_groundwater()
        };
        let variance = if self.rain_variance_absolute {
            column.rain_variance.abs()
        } else {
            column.rain_variance
        };
        let density = forest.stats().density;
        let within = |v: f32, (lo, hi): (f32, f32)| lo <= v && v <= hi;
        let in_range = (self.elevation.0..=self.elevation.1).contains(&y)
            && within(temperature, self.temperature)
            && within(groundwater, self.groundwater)
            && within(variance, self.rain_variance)
            && (self.forest.0..=self.forest.1).contains(&density)
            && (self.forest_types.is_empty() || self.forest_types.contains(&forest));
        if !in_range {
            return false;
        }
        if !self.fuzzy {
            return true;
        }
        let delta = |v: f32, (lo, hi): (f32, f32)| (v - (lo + hi) / 2.0).abs() / (hi - lo);
        // Java's `Math.max` keeps a NaN, where Rust's `f32::max` drops it.
        let java_max = |a: f32, b: f32| {
            if a.is_nan() || b.is_nan() {
                f32::NAN
            } else {
                a.max(b)
            }
        };
        let off_centre = java_max(
            delta(temperature, self.temperature),
            java_max(
                delta(groundwater, self.groundwater),
                delta(variance, self.rain_variance),
            ),
        );
        // Java's `nextFloat() * nextFloat()`: both drawn.
        let (a, b) = (rng.next_f64() as f32, rng.next_f64() as f32);
        a * b > off_centre
    }
}

/// One placement modifier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Modifier {
    /// `heightmap WORLD_SURFACE_WG`: up to the world surface at the position's column
    /// ([`Ground::world_surface`]).
    Heightmap,
    /// `in_square`: a random column of the chunk the position is in (`nextInt(16)` on x,
    /// then z), keeping its y.
    InSquare,
    /// `rarity_filter`: kept one time in this many.
    Rarity(u32),
    /// `count`: this many copies.
    Count(u32),
    /// `height_range` with a uniform height: a random y, inclusive bounds (TFC y).
    HeightRange(i32, i32),
    /// `height_range` with a height biased to the bottom: a random y, as likely anywhere below a
    /// random y, between the bounds (TFC y; the top one never comes up).
    LowHeightRange(i32, i32),
    /// Minecraft's `noise_based_count`: `ceil((noise + offset) * ratio)` copies, by a noise that
    /// changes every `factor` blocks, the same in every world ([`patchiness`]).
    NoiseCount {
        /// The most there can be, less what the offset adds.
        ratio: f64,
        /// How wide the noise's patches are, in blocks.
        factor: f64,
        /// What's added to the noise, which goes from -1 to 1.
        offset: f64,
    },
    /// `random_offset` along x and z by a whole number from a normal distribution, clamped (and
    /// `y_spread` 0).
    NormalOffset {
        /// The middle of the distribution.
        mean: f32,
        /// Its standard deviation.
        deviation: f32,
        /// The least and most it can be.
        bounds: (i32, i32),
    },
    /// `tfc:carving_mask` (`step: air`): every block of the chunk carved into cave, from
    /// the bottom up, between the bounds (TFC y, inclusive).
    CarvingMask(i32, i32),
    /// `tfc:climate`.
    Climate(FeatureClimate),
    /// A `random_patch` feature, taken as a modifier: `tries` copies, each moved by
    /// `nextInt(n + 1) - nextInt(n + 1)` on x, y and z in turn (`n` the spread along it),
    /// running the patch's own placed feature (the modifiers after this one) at each.
    RandomPatch {
        /// How many copies.
        tries: u32,
        /// The spread on x and z.
        xz_spread: u32,
        /// The spread on y.
        y_spread: u32,
    },
    /// `tfc:near_fluid` with TFC's salt, fresh and spring water: kept if any of those is
    /// within this many blocks on x and z, from the position down this many (river water
    /// doesn't count).
    NearFluid(i32),
    /// `block_predicate_filter tfc:air_or_empty_fluid`: kept if the block there is air or
    /// a fluid (water).
    AirOrEmptyFluid,
    /// `block_predicate_filter tfc:replaceable`: kept if a feature can replace the block
    /// there ([`worldgen_replaceable`]).
    Replaceable,
}

/// What the modifiers look at: the chunk being decorated and what's around it.
pub struct Context<'a, G: Ground> {
    /// The terrain around the chunk.
    pub ground: &'a G,
    /// The chunk itself, as generated (for its carving mask).
    pub proto: &'a TerrainChunk,
    /// The chunk's position, in chunks.
    pub chunk: (i32, i32),
    /// The chunk's climate.
    pub climate: &'a ChunkClimate,
    /// The chunk's forest type.
    pub forest: ForestType,
}

impl<G: Ground> Context<'_, G> {
    /// The block at a position, if it's known (in the chunk): else from the terrain's
    /// shape, air, water or a solid block.
    ///
    /// * `pos`: The position (TFC y).
    pub fn block(&self, [x, y, z]: [i32; 3]) -> TerrainBlock {
        match self.ground.block(x, y, z) {
            Some(block) => block,
            None => match self.ground.fluid(x, y, z) {
                Some(fluid) => TerrainBlock::Water(fluid),
                None if self.ground.solid(x, y, z) => TerrainBlock::Stone,
                None => TerrainBlock::Air,
            },
        }
    }
}

/// A chunk's random numbers for one placed feature, from the world seed, the feature's
/// name and the chunk: each feature has its own, so adding one doesn't change the others.
///
/// * `seed`: The world seed.
/// * `name`: TFC's name for the placed feature.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
pub fn feature_rng(seed: u64, name: &str, chunk_x: i32, chunk_z: i32) -> Rng {
    // FNV-1a over the name's bytes: stable, unlike the standard library's hasher.
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    });
    Rng::from_parts(&[seed, hash, chunk_x as u32 as u64, chunk_z as u32 as u64])
}

/// The noise of Minecraft's `noise_based_count` (its `BIOME_INFO_NOISE`), -1 to 1, the same in
/// every world. Departure: ours is an [`OpenSimplex2D`] with Minecraft's seed, so the patches are
/// as big but elsewhere.
///
/// * `x`, `z`: The position, in patches.
pub fn patchiness(x: f64, z: f64) -> f64 {
    /// Minecraft's seed for it.
    const SEED: i32 = 2345;
    static NOISE: OnceLock<OpenSimplex2D> = OnceLock::new();
    NOISE.get_or_init(|| OpenSimplex2D::new(SEED)).get(x, z)
}

/// A random number from the normal distribution, round 0 with a deviation of 1 (the polar method,
/// as Java's `nextGaussian`, but for the second number it makes, which is dropped).
fn gaussian(rng: &mut Rng) -> f32 {
    loop {
        let (a, b) = (2.0 * rng.next_f64() - 1.0, 2.0 * rng.next_f64() - 1.0);
        let square = a * a + b * b;
        if square < 1.0 && square != 0.0 {
            return (a * (-2.0 * square.ln() / square).sqrt()) as f32;
        }
    }
}

/// Whether a block holds one of the fluids `tfc:near_fluid` looks for in TFC's plant
/// features: salt, fresh or spring water, not river water.
fn near_fluid_water(fluid: Fluid) -> bool {
    matches!(fluid, Fluid::Salt | Fluid::Fresh | Fluid::Spring)
}

/// Runs a placed feature's modifiers from the chunk's corner and calls `feature` at each
/// position they give, in Minecraft's order (see the module docs).
///
/// * `modifiers`: The placed feature's modifiers, in order.
/// * `ctx`: The chunk and what's around it.
/// * `rng`: The feature's random numbers, which the modifiers and the feature share.
/// * `feature`: The feature, called with each position and the random numbers.
pub fn place<G: Ground>(
    modifiers: &[Modifier],
    ctx: &Context<G>,
    rng: &mut Rng,
    feature: &mut impl FnMut([i32; 3], &mut Rng),
) {
    let start = [16 * ctx.chunk.0, MIN_Y, 16 * ctx.chunk.1];
    walk(modifiers, ctx, start, rng, feature);
}

/// As [`place`], from a position already reached: the rest of a placed feature's
/// modifiers, after one this module doesn't know.
///
/// * `modifiers`: The modifiers left, in order.
/// * `ctx`: The chunk and what's around it.
/// * `pos`: The position so far.
/// * `rng`: The feature's random numbers.
/// * `feature`: The feature, called with each position and the random numbers.
pub fn walk<G: Ground>(
    modifiers: &[Modifier],
    ctx: &Context<G>,
    pos: [i32; 3],
    rng: &mut Rng,
    feature: &mut impl FnMut([i32; 3], &mut Rng),
) {
    let Some((modifier, rest)) = modifiers.split_first() else {
        feature(pos, rng);
        return;
    };
    let [x, y, z] = pos;
    match *modifier {
        Modifier::Heightmap => {
            let surface = ctx.ground.world_surface(x, z);
            if surface > MIN_Y {
                walk(rest, ctx, [x, surface, z], rng, feature);
            }
        }
        Modifier::InSquare => {
            let nx = x + rng.below(16) as i32;
            let nz = z + rng.below(16) as i32;
            walk(rest, ctx, [nx, y, nz], rng, feature);
        }
        Modifier::Rarity(chance) => {
            if rng.below(chance) == 0 {
                walk(rest, ctx, pos, rng, feature);
            }
        }
        Modifier::Count(n) => {
            for _ in 0..n {
                walk(rest, ctx, pos, rng, feature);
            }
        }
        Modifier::RandomPatch {
            tries,
            xz_spread,
            y_spread,
        } => {
            for _ in 0..tries {
                let mut spread = |n: u32| rng.below(n + 1) as i32 - rng.below(n + 1) as i32;
                let (dx, dy, dz) = (spread(xz_spread), spread(y_spread), spread(xz_spread));
                walk(rest, ctx, [x + dx, y + dy, z + dz], rng, feature);
            }
        }
        Modifier::HeightRange(lo, hi) => {
            let ny = lo + rng.below((hi - lo + 1) as u32) as i32;
            walk(rest, ctx, [x, ny, z], rng, feature);
        }
        Modifier::LowHeightRange(lo, hi) => {
            let below = rng.below((hi - lo) as u32);
            let ny = lo + rng.below(below + 1) as i32;
            walk(rest, ctx, [x, ny, z], rng, feature);
        }
        Modifier::NoiseCount {
            ratio,
            factor,
            offset,
        } => {
            let noise = patchiness(f64::from(x) / factor, f64::from(z) / factor);
            for _ in 0..((noise + offset) * ratio).ceil().max(0.0) as u32 {
                walk(rest, ctx, pos, rng, feature);
            }
        }
        Modifier::NormalOffset {
            mean,
            deviation,
            bounds,
        } => {
            let mut draw = || {
                let value = mean + deviation * gaussian(rng);
                (value.clamp(bounds.0 as f32, bounds.1 as f32)) as i32
            };
            let (dx, dz) = (draw(), draw());
            walk(rest, ctx, [x + dx, y, z + dz], rng, feature);
        }
        Modifier::CarvingMask(lo, hi) => {
            let (x0, z0) = (16 * ctx.chunk.0, 16 * ctx.chunk.1);
            let carved: Vec<[i32; 3]> = ctx
                .proto
                .carved()
                .iter()
                .map(|(lx, ly, lz)| [x0 + lx as i32, ly as i32 + MIN_Y, z0 + lz as i32])
                .filter(|p| (lo..=hi).contains(&p[1]))
                .collect();
            for p in carved {
                walk(rest, ctx, p, rng, feature);
            }
        }
        Modifier::Climate(climate) => {
            if climate.fits(y, ctx.climate.at(x, z), ctx.forest, rng) {
                walk(rest, ctx, pos, rng, feature);
            }
        }
        Modifier::NearFluid(radius) => {
            let near = (-radius..=radius).any(|dx| {
                (-radius..=radius).any(|dz| {
                    (0..=radius).any(|dy| {
                        ctx.ground
                            .fluid(x + dx, y - dy, z + dz)
                            .is_some_and(near_fluid_water)
                    })
                })
            });
            if near {
                walk(rest, ctx, pos, rng, feature);
            }
        }
        Modifier::AirOrEmptyFluid => {
            let inside = (0..WORLD_HEIGHT as i32).contains(&(y - MIN_Y));
            if inside && matches!(ctx.block(pos), TerrainBlock::Air | TerrainBlock::Water(_)) {
                walk(rest, ctx, pos, rng, feature);
            }
        }
        Modifier::Replaceable => {
            let inside = (0..WORLD_HEIGHT as i32).contains(&(y - MIN_Y));
            if inside && worldgen_replaceable(ctx.block(pos)) {
                walk(rest, ctx, pos, rng, feature);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fill::SEA_LEVEL_Y, rock::Rock};

    /// Land for tests: a slope rising one block a column eastward from y 70 at x 0, with a
    /// pond of fresh water at x 100 and up.
    struct Slope;

    impl Ground for Slope {
        fn height(&self, x: i32, _: i32) -> i32 {
            if x >= 100 { 60 } else { 70 + x }
        }
        fn solid(&self, x: i32, y: i32, z: i32) -> bool {
            y <= self.height(x, z)
        }
        fn fluid(&self, x: i32, y: i32, z: i32) -> Option<Fluid> {
            (x >= 100 && y > self.height(x, z) && y < SEA_LEVEL_Y).then_some(Fluid::Fresh)
        }
        fn block(&self, _: i32, _: i32, _: i32) -> Option<TerrainBlock> {
            None
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Granite
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            SEA_LEVEL_Y as f64
        }
    }

    const ANY: FeatureClimate = FeatureClimate {
        temperature: (-50.0, 50.0),
        groundwater: (0.0, 500.0),
        rain_variance: (-1.0, 1.0),
        rain_variance_absolute: false,
        forest: (0, 4),
        forest_types: &[],
        elevation: (-64, 320),
        fuzzy: false,
        ignore_rivers: false,
    };

    /// Every position the modifiers give in chunk `chunk`, with seed 1.
    fn positions(modifiers: &[Modifier], chunk: (i32, i32), proto: &TerrainChunk) -> Vec<[i32; 3]> {
        let climate = ChunkClimate::uniform(ColumnClimate::MILD);
        let ctx = Context {
            ground: &Slope,
            proto,
            chunk,
            climate: &climate,
            forest: ForestType::Grassland,
        };
        let mut out = Vec::new();
        place(modifiers, &ctx, &mut Rng::new(1), &mut |pos, _| {
            out.push(pos)
        });
        out
    }

    #[test]
    fn a_heightmap_before_in_square_keeps_the_corners_height() {
        let proto = TerrainChunk::new();
        let found = positions(&[Modifier::Heightmap, Modifier::InSquare], (1, 0), &proto);
        assert_eq!(found.len(), 1);
        let [x, y, z] = found[0];
        assert!((16..32).contains(&x) && (0..16).contains(&z));
        // The corner column, x 16, is 86 high: its surface is 87, whatever column it moves to.
        assert_eq!(y, 87);
        let found = positions(&[Modifier::InSquare, Modifier::Heightmap], (1, 0), &proto);
        assert_eq!(found[0][1], 70 + found[0][0] + 1);
    }

    #[test]
    fn count_repeats_and_rarity_thins() {
        let proto = TerrainChunk::new();
        assert_eq!(
            positions(&[Modifier::Count(5), Modifier::InSquare], (0, 0), &proto).len(),
            5
        );
        // One in four of 2000 copies.
        let kept = positions(
            &[Modifier::Count(2000), Modifier::Rarity(4)],
            (0, 0),
            &proto,
        )
        .len();
        assert!((350..650).contains(&kept), "{kept}");
    }

    #[test]
    fn the_carving_mask_gives_the_carved_blocks_in_its_height_range() {
        let mut proto = TerrainChunk::new();
        let mut mask = crate::caves::CarvingMask::new();
        mask.set(3, (40 - MIN_Y) as usize, 5);
        mask.set(4, (120 - MIN_Y) as usize, 6);
        proto.set_carved(mask);
        let found = positions(&[Modifier::CarvingMask(30, 100)], (2, -1), &proto);
        assert_eq!(found, [[32 + 3, 40, -16 + 5]]);
    }

    #[test]
    fn near_fluid_looks_down_and_round_but_not_up() {
        let proto = TerrainChunk::new();
        let at = |x: i32, y: i32| {
            let ctx_proto = &proto;
            let climate = ChunkClimate::uniform(ColumnClimate::MILD);
            let ctx = Context {
                ground: &Slope,
                proto: ctx_proto,
                chunk: (0, 0),
                climate: &climate,
                forest: ForestType::Grassland,
            };
            let mut n = 0;
            walk(
                &[Modifier::NearFluid(6)],
                &ctx,
                [x, y, 0],
                &mut Rng::new(1),
                &mut |_, _| n += 1,
            );
            n == 1
        };
        // The pond is 61 to 62 at x 100 and up.
        assert!(at(95, 62));
        assert!(!at(93, 62));
        assert!(at(99, 68));
        assert!(!at(99, 69));
        assert!(!at(99, 55));
    }

    #[test]
    fn a_fuzzy_climate_keeps_the_middle_and_thins_the_edges() {
        let fuzzy = FeatureClimate { fuzzy: true, ..ANY };
        let mild = |t: f32| ColumnClimate {
            temperature: t,
            rainfall: 250.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        };
        let mut rng = Rng::new(3);
        let kept = |t: f32, rng: &mut Rng| {
            (0..1000)
                .filter(|_| fuzzy.fits(SEA_LEVEL_Y, mild(t), ForestType::Grassland, rng))
                .count()
        };
        assert_eq!(kept(0.0, &mut rng), 1000);
        assert!(kept(45.0, &mut rng) < 200);
        assert_eq!(kept(60.0, &mut rng), 0);
    }

    #[test]
    fn a_fuzzy_climate_with_an_unbounded_range_never_fits_as_in_java() {
        let open = FeatureClimate {
            fuzzy: true,
            temperature: (f32::NEG_INFINITY, f32::INFINITY),
            ..ANY
        };
        let mut rng = Rng::new(3);
        assert!(!open.fits(
            SEA_LEVEL_Y,
            ColumnClimate::MILD,
            ForestType::Grassland,
            &mut rng
        ));
        let sharp = FeatureClimate {
            fuzzy: false,
            ..open
        };
        assert!(sharp.fits(
            SEA_LEVEL_Y,
            ColumnClimate::MILD,
            ForestType::Grassland,
            &mut rng
        ));
    }

    #[test]
    fn a_climate_can_be_limited_to_forest_types() {
        let bamboo = FeatureClimate {
            forest_types: &[ForestType::EdgeBamboo, ForestType::DeadBamboo],
            ..ANY
        };
        let mut rng = Rng::new(3);
        let fits =
            |f: ForestType, rng: &mut Rng| bamboo.fits(SEA_LEVEL_Y, ColumnClimate::MILD, f, rng);
        assert!(fits(ForestType::EdgeBamboo, &mut rng));
        assert!(!fits(ForestType::SecondaryDiverse, &mut rng));
    }
}
