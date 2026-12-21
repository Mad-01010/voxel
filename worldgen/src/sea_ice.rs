//! Ice on the sea: the frozen sea's surface and icebergs (TFC's
//! `ShoreAndOceanSurfaceBuilder.frozenOceanExtension` and `placeSeaIce`, the first of them
//! after Minecraft's method of the same name).
//!
//! Only where the warmest month averages 2 °C or less ([`warmest_month`]), so near the poles.
//! Where it's under -0.5 °C the sea's top layer is all ice; from there up to 1.5 °C it breaks
//! up into floes, with cracks of open water between them that widen as it gets warmer.
//! Icebergs stand in deeper water: a noise gives each column how far it reaches over the sea,
//! and it goes about as far under it, ragged all over, with snow on top of the tall ones. The
//! deepest fill any cave they meet close under the sea floor too.
//!
//! TFC runs this at the end of its builder for shores and oceans, which ice sheets use too
//! where they meet the sea; `fill.rs` decides which columns those are.
//!
//! Departures from TFC: packed ice is plain ice, as everywhere here; and a column's height
//! stays its sea floor's, so what grows on the floor still can, under the ice (TFC counts an
//! iceberg's top as the ground). The three iceberg noises have their own seeds
//! (the floes' is TFC's, so they lie where TFC's do).
//!
//! Must not depend on the engine.

use crate::{
    biome_noise::{clamped_map, simplex},
    fill::{MIN_Y, SEA_LEVEL_Y, TerrainBlock, TerrainChunk},
    maths,
    noise::Noise2D,
    perlin::NormalNoise,
    rng::{Rng, Xoroshiro},
    volcano::cells::Cellular,
};

/// How far apart the poles and the equator are, in blocks (TFC's `temperature_scale`).
const TEMPERATURE_SCALE: f32 = 20_000.0;

/// How far the warmest and coldest months are from the year's average at the poles, °C.
const SEASONAL_SWING: f32 = 18.0;

/// Salt for the icebergs' random numbers.
const ICE_SALT: u64 = 0x0073_6561_2069_6365; // "sea ice"

/// The average temperature of the warmest month at sea level (TFC's
/// `OverworldClimateModel.getAverageMonthlyTemperature` with a month factor of 1, whichever
/// the hemisphere).
///
/// The year swings most at the poles (z = -10 000, 30 000, ...) and not at all at the
/// equators halfway between them.
///
/// * `z`: The position, in blocks.
/// * `average`: The year's average temperature there, °C.
///
/// Returns it, in °C.
pub fn warmest_month(z: i32, average: f32) -> f32 {
    let turns = (z as f32 - TEMPERATURE_SCALE / 2.0) / (4.0 * TEMPERATURE_SCALE);
    // TFC's `Helpers.triangle`: 0 at 0, 1 a quarter of a turn on, back to 0 at a half.
    let triangle = (4.0 * turns + 1.0 - 4.0 * (turns + 0.75).floor()).abs() - 1.0;
    average + SEASONAL_SWING * triangle.abs()
}

/// The noises of ice on the sea, for one world.
pub struct SeaIce {
    seed: u64,
    /// Where icebergs are, with `surface` (TFC's `icebergPillarNoise`).
    pillars: NormalNoise,
    /// The most they stand out of the sea (`icebergPillarRoofNoise`).
    roof: NormalNoise,
    /// `icebergSurfaceNoise`.
    surface: NormalNoise,
    /// The cells of the floes (`BiomeNoise.seaIceNoise`).
    floes: Cellular,
    /// What makes their edges fuzzy.
    wiggle: Box<dyn Noise2D>,
}

impl SeaIce {
    /// The ice of a world.
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        // TFC's `seed.forkStable().next()`.
        let floe_seed = Xoroshiro::new(seed).next_long();
        SeaIce {
            seed,
            pillars: NormalNoise::new(seed, "iceberg_pillar", -6, &[1.0; 4]),
            roof: NormalNoise::new(seed, "iceberg_pillar_roof", -3, &[1.0]),
            surface: NormalNoise::new(seed, "iceberg_surface", -6, &[1.0; 3]),
            floes: Cellular::with(floe_seed, 0.21, 1).spread_f64(0.03),
            wiggle: Box::new(simplex(floe_seed, 0).scaled(-0.04, 0.04).spread(0.12)),
        }
    }

    /// Freezes one column of the sea.
    ///
    /// * `chunk`: The chunk, the column filled and its noise caves carved.
    /// * `lx`, `lz`: The column, local.
    /// * `x`, `z`: The column, in blocks.
    /// * `average`: The year's average temperature there, °C.
    pub fn freeze(
        &self,
        chunk: &mut TerrainChunk,
        (lx, lz): (usize, usize),
        (x, z): (i32, i32),
        average: f32,
    ) {
        let warmest = warmest_month(z, average);
        let floor = chunk.height(lx, lz) + 1;
        if warmest > 2.0 || floor > SEA_LEVEL_Y {
            return;
        }
        let reach = self.iceberg(x, z, warmest, floor);
        if reach < 2.0 {
            if self.has_ice(x, z, warmest) {
                let top = (SEA_LEVEL_Y - 1 - MIN_Y) as usize;
                if chunk.get(lx, top, lz).is_water() {
                    chunk.set(lx, top, lz, TerrainBlock::SeaIce);
                }
            }
            return;
        }
        let rng = &mut Rng::from_parts(&[self.seed, ICE_SALT, x as u32 as u64, z as u32 as u64]);
        let bottom = (f64::from(SEA_LEVEL_Y) - reach - 7.0) as i32;
        let top = reach + f64::from(SEA_LEVEL_Y);
        let snow_depth = 2 + rng.below(4);
        let snow_line = SEA_LEVEL_Y + 18 + rng.below(10) as i32;
        let mut snow = 0;
        // TFC's surface builders go on to 20 blocks under the sea floor.
        for y in ((floor - 20).max(MIN_Y)..=top as i32 + 1).rev() {
            let there = chunk.get(lx, (y - MIN_Y) as usize, lz);
            let frozen = match there {
                TerrainBlock::Air => f64::from(y) < top && rng.next_f64() > 0.01,
                TerrainBlock::Water(_) => y > bottom && y < SEA_LEVEL_Y && rng.next_f64() > 0.15,
                _ => false,
            };
            if !frozen {
                continue;
            }
            let block = if snow <= snow_depth && y > snow_line {
                snow += 1;
                TerrainBlock::Snow
            } else {
                TerrainBlock::Ice
            };
            chunk.set(lx, (y - MIN_Y) as usize, lz, block);
        }
    }

    /// How far over the sea an iceberg reaches in a column, in blocks: under 2, there's none.
    /// They're half as tall in the warmest sea that has them, and fade out towards the shore.
    ///
    /// * `x`, `z`: The column.
    /// * `warmest`: The warmest month's temperature, °C.
    /// * `floor`: The first block above the sea floor (TFC y).
    fn iceberg(&self, x: i32, z: i32, warmest: f32, floor: i32) -> f64 {
        let (x, z) = (f64::from(x), f64::from(z));
        let base = (self.surface.sample(x, 0.0, z) * 8.25)
            .abs()
            .min(self.pillars.sample(x * 1.28, 0.0, z * 1.28) * 15.0);
        if base <= 1.8 {
            return 0.0;
        }
        // In floats, as TFC: bergs often come out a whole number of blocks tall, and the rounding
        // then says whether that's one more.
        let sea = SEA_LEVEL_Y as f32;
        let warmth = maths::clamped_map(warmest, -1.0, 2.0, 1.0, 0.5);
        let depth = maths::clamped_map(floor as f32, sea - 20.0, sea - 6.0, 1.0, 0.0);
        let roof = (self.roof.sample(x * 1.17, 0.0, z * 1.17) * 1.5).abs();
        f64::from(warmth * depth) * (base * base * 1.2).min((roof * 30.0).ceil() + 11.0)
    }

    /// Whether a column of open sea is iced over (TFC's `placeSeaIce`).
    ///
    /// * `x`, `z`: The column.
    /// * `warmest`: The warmest month's temperature, °C.
    fn has_ice(&self, x: i32, z: i32, warmest: f32) -> bool {
        const FIRST_ICE: f32 = 1.5;
        const SOLID_ICE: f32 = -0.5;
        if warmest < SOLID_ICE {
            return true;
        }
        if warmest > FIRST_ICE {
            return false;
        }
        let (x, z) = (f64::from(x), f64::from(z));
        let crack = clamped_map(
            f64::from(warmest),
            f64::from(FIRST_ICE),
            f64::from(SOLID_ICE),
            0.3,
            0.04,
        );
        self.floe(x, z) > crack
    }

    /// How far inside a floe a column is (TFC's `BiomeNoise.seaIceNoise`): 0 at the cracks.
    ///
    /// * `x`, `z`: The column.
    fn floe(&self, x: f64, z: f64) -> f64 {
        let cell = self.floes.cell(x, z);
        cell.f2 - cell.f1 + self.wiggle.get(x, z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluid::Fluid;

    /// The middle of a polar sea.
    const POLE: i32 = -10_000;

    /// A chunk of salt water over a floor at `floor`, frozen at an average temperature, the
    /// chunk starting at `x`, `z`.
    fn frozen(ice: &SeaIce, floor: i32, average: f32, (x, z): (i32, i32)) -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for (lx, lz) in (0..256).map(|i| (i % 16, i / 16)) {
            for y in floor - 3..SEA_LEVEL_Y {
                let block = if y > floor {
                    TerrainBlock::Water(Fluid::Salt)
                } else {
                    TerrainBlock::Stone
                };
                chunk.set(lx, (y - MIN_Y) as usize, lz, block);
            }
            chunk.set_height(lx, lz, floor);
            ice.freeze(
                &mut chunk,
                (lx, lz),
                (x + lx as i32, z + lz as i32),
                average,
            );
        }
        chunk
    }

    /// How many of these blocks are in a range of heights.
    fn count(chunk: &TerrainChunk, ys: std::ops::Range<i32>, block: TerrainBlock) -> usize {
        ys.flat_map(|y| (0..256).map(move |i| (i % 16, (y - MIN_Y) as usize, i / 16)))
            .filter(|&(x, y, z)| chunk.get(x, y, z) == block)
            .count()
    }

    #[test]
    fn the_year_swings_most_at_the_poles_and_not_at_the_equator() {
        assert_eq!(warmest_month(POLE, -20.0), -2.0);
        assert_eq!(warmest_month(30_000, -20.0), -2.0);
        assert_eq!(warmest_month(10_000, 25.0), 25.0);
        assert_eq!(warmest_month(0, 5.0), 14.0);
        assert_eq!(warmest_month(20_000, 5.0), 14.0);
    }

    #[test]
    fn the_coldest_sea_is_solid_ice_and_it_breaks_up_as_it_warms() {
        let ice = SeaIce::new(42);
        // Too shallow for icebergs. The averages are 18 under the warmest month.
        let covered = |warmest: f32| {
            let chunks = (0..16).map(|i| {
                let chunk = frozen(&ice, 60, warmest - 18.0, (160 * i, POLE));
                assert_eq!(count(&chunk, 60..62, TerrainBlock::SeaIce), 0);
                count(&chunk, 62..63, TerrainBlock::SeaIce)
            });
            chunks.sum::<usize>() as f64 / 4096.0
        };
        assert_eq!(covered(-1.0), 1.0);
        let (cold, mild) = (covered(0.0), covered(1.2));
        assert!(mild > 0.1 && mild < cold && cold < 1.0, "{mild} {cold}");
        assert_eq!(covered(1.8), 0.0);
        assert_eq!(covered(10.0), 0.0);
    }

    #[test]
    fn icebergs_stand_in_deep_water_and_go_under_it() {
        let ice = SeaIce::new(42);
        let bergs = |floor| -> (usize, usize) {
            (0..400)
                .map(|i| {
                    let at = (64 * (i % 20), POLE + 64 * (i / 20));
                    let chunk = frozen(&ice, floor, -25.0, at);
                    let over = count(&chunk, 63..120, TerrainBlock::Ice)
                        + count(&chunk, 63..120, TerrainBlock::Snow);
                    (over, count(&chunk, floor..62, TerrainBlock::Ice))
                })
                .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
        };
        let (over, under) = bergs(30);
        assert!(over > 1000 && under > 1000, "{over} over, {under} under");
        assert_eq!(bergs(58), (0, 0), "too shallow");
    }

    #[test]
    fn icebergs_fill_the_caves_just_under_the_sea_floor() {
        let ice = SeaIce::new(42);
        let mut filled = 0;
        for i in 0..400 {
            let (x, z) = (64 * (i % 20), POLE + 64 * (i / 20));
            let mut chunk = TerrainChunk::new();
            let floor = 45;
            for y in floor - 30..SEA_LEVEL_Y {
                let block = match y - floor {
                    1.. => TerrainBlock::Water(Fluid::Salt),
                    -5..-2 | -25 => TerrainBlock::Air,
                    _ => TerrainBlock::Stone,
                };
                chunk.set(0, (y - MIN_Y) as usize, 0, block);
            }
            chunk.set_height(0, 0, floor);
            ice.freeze(&mut chunk, (0, 0), (x, z), -25.0);
            let at = |y: i32| chunk.get(0, (y - MIN_Y) as usize, 0);
            filled += (40..43).filter(|&y| at(y) == TerrainBlock::Ice).count();
            assert_eq!(at(20), TerrainBlock::Air, "too deep");
            assert_eq!(at(44), TerrainBlock::Stone);
        }
        assert!(filled > 20, "{filled}");
    }

    /// From TFC's own code, compiled, for seed 42. (The rest of the sea's ice was compared the
    /// same way, with our noises and random numbers: 200 000 columns, all the same.)
    #[test]
    fn floes_lie_where_tfcs_do() {
        let ice = SeaIce::new(42);
        for (x, z, floe) in [
            (0.0, 0.0, 0.6992111551486854),
            (137.0, -9912.0, 0.4861255365629841),
            (-960.0, -10560.0, 0.2974141856898245),
            (2000.0, -10560.0, 0.6417982362523633),
            (-5021.0, 30021.0, 0.026664467761725624),
        ] {
            assert!((ice.floe(x, z) - floe).abs() < 1e-5, "{x}, {z}");
        }
    }

    #[test]
    fn a_berg_reaches_a_whole_number_of_blocks_when_tfcs_does() {
        let ice = SeaIce::new(42);
        // Over a floor this deep a berg is 12/14 as tall, so one of 14, 21 or 28 comes out whole.
        let whole = (0..200_000).any(|i| {
            let (x, z) = (i % 450 * 7, POLE + i / 450 * 7);
            let reach = ice.iceberg(x, z, -5.0, 45);
            reach > 2.0 && (reach - reach.round()).abs() < 1e-5 && reach != reach.round()
        });
        assert!(whole, "a float's rounding shows");
    }
}
