//! The surfaces of the dry cliffs: badlands, canyons, mesas, buttes and hoodoos (TFC's
//! `BadlandsSurfaceBuilder`), the rocky plateau (`RockyPlateauSurfaceBuilder`) and the dunes
//! (`DuneSurfaceBuilder` and `GrassyDunesSurfaceBuilder`).
//!
//! The cliffs are banded with **strata**: layers of coloured sandstone a block thick, 16 of
//! them over and over, at the same height right across a biome, so the bands line up from one
//! butte to the next. Which layers are shuffled when the world is made, separately for each
//! biome.
//!
//! - **Badlands** are the wrong way up compared with the rest: soil on the high ground, and
//!   below it bare sand in bands, over sandstone.
//! - **Canyons, mesas, buttes and hoodoos** have soil wherever it's level enough to lie, with
//!   sandstone under it and showing in the cliffs, down to a height that's lower the drier the
//!   land is; below that it's the local rock. Whorled canyons' strata aren't level: they're
//!   four times as thick and tip up and down by hundreds of blocks.
//! - **The rocky plateau** is bare rock on its ridges, thin soil elsewhere, and salt pans at
//!   the bottom of its hollows.
//!
//! - **Dunes** are the local rock's sand, as deep on a steep face as on level ground (but for
//!   the biome's borders). Grassy ones have soil along their crests where it's fairly level.
//!
//! Over limestone and its like the strata are red, yellow and white, and over basalt and
//! gabbro black sandstone, tuff and red sandstone. TFC asks for the rock here before it has
//! moved to a block, so it's the rock at y 0, not at the surface (kept).
//!
//! Departure from TFC: the shuffles and noises have seeds of their own, as TFC's come from a
//! sequence every other builder draws from too.
//!
//! This depends on the noise and the blocks' names only, never on a chunk.

use crate::{
    biome::Biome,
    biome_noise::{SEA_LEVEL, clamped_map, hills, jf, simplex},
    fill::{SEA_LEVEL_Y, TerrainBlock},
    noise::Noise2D,
    rng::Xoroshiro,
    rock::{Rock, RockForm},
    soil_surface::SoilState,
    surface::{MAX_SOIL_DEPTH, SurfaceContext, UNDERWATER_BELOW, soil_depth},
    volcanic_surface::{Layering, Layers, Material, REACH, lay_at_least, world_surface},
};

use TerrainBlock as T;

/// How many strata there are before they repeat (TFC's `LAYER_SIZE`).
const STRATA: usize = 16;
/// How many of them are the first and second kinds; the rest are the third.
const FIRST: usize = 8;
const SECOND: usize = 5;
/// Keeps these random numbers apart from the rest of the world's.
const SALT: u64 = 0xd215_7a7a;

/// The local rock's sand, gravel and stone, as materials.
const SAND: Material = Material::Block(T::Sand);
const GRAVEL: Material = Material::Block(T::Gravel);
/// Grass and dirt, or the local rock's sand where it's too dry or cold for them (TFC's
/// `TOP_GRASS_TO_SAND` and `MID_DIRT_TO_SAND`).
const GRASS: Material = Material::Climate {
    state: SoilState::Top,
    dry: T::Sand,
};
const DIRT: Material = Material::Climate {
    state: SoilState::Mid,
    dry: T::Sand,
};

/// Sixteen strata, as loose sand and as sandstone. The two are shuffled separately, as in
/// TFC, so the sand on a ledge needn't match the sandstone under it.
#[derive(Clone, Debug)]
struct Strata {
    sand: [TerrainBlock; STRATA],
    stone: [TerrainBlock; STRATA],
}

impl Strata {
    /// Shuffles a set of strata: 8 of the first kind, 5 of the second and 3 of the third.
    ///
    /// * `rng`: The random numbers.
    /// * `kinds`: Each kind's loose block and solid one.
    fn new(rng: &mut Xoroshiro, kinds: [(TerrainBlock, TerrainBlock); 3]) -> Self {
        let kind = |i: usize| match i {
            0..FIRST => kinds[0],
            i if i < FIRST + SECOND => kinds[1],
            _ => kinds[2],
        };
        let mut sand = std::array::from_fn(|i| kind(i).0);
        let mut stone = std::array::from_fn(|i| kind(i).1);
        shuffle(&mut sand, rng);
        shuffle(&mut stone, rng);
        Self { sand, stone }
    }
}

/// Shuffles blocks (TFC's `Helpers.shuffleArray`).
fn shuffle(blocks: &mut [TerrainBlock; STRATA], rng: &mut Xoroshiro) {
    for i in (1..STRATA).rev() {
        blocks.swap(i, rng.below(i as u32 + 1) as usize);
    }
}

/// Which of TFC's `BadlandsSurfaceBuilder` presets a biome has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// `NORMAL`: soil on top, banded sand below.
    Badlands,
    /// `MESAS`, `HOODOOS`: soil on the level, level sandstone strata under it.
    Cliffs {
        /// What [`soil_depth`] gives on the steepest ground: the lower, the gentler a slope
        /// has to be to keep its soil.
        least: i32,
    },
    /// `WARPED`: the same with strata that tip.
    Whorled,
}

/// One biome's badlands builder.
struct Badlands {
    shape: Shape,
    /// Two styles of strata, and the ones over karst and volcanic rock.
    styles: [Strata; 2],
    karst: Strata,
    volcanic: Strata,
    /// Each stratum is the first style where the style noise is over its threshold.
    thresholds: [f32; STRATA],
    /// Which style, over thousands of blocks.
    style: Box<dyn Noise2D>,
    /// How far the strata are raised.
    offset: Box<dyn Noise2D>,
    /// Roughens the height where soil or sandstone stops.
    edge: Box<dyn Noise2D>,
}

impl Badlands {
    /// A biome's builder.
    ///
    /// * `shape`: The preset.
    /// * `rng`: The biome's own random numbers.
    fn new(shape: Shape, rng: &mut Xoroshiro) -> Self {
        let sand = |colour| match colour {
            Colour::Red => (T::RedSand, T::RedSandstone),
            Colour::Brown => (T::BrownSand, T::BrownSandstone),
            Colour::Yellow => (T::YellowSand, T::YellowSandstone),
            Colour::White => (T::WhiteSand, T::WhiteSandstone),
        };
        let offset = simplex(rng.next_long(), 0).octaves(2);
        let offset = match shape {
            Shape::Whorled => offset.scaled(-250.0, 250.0).spread(0.005),
            _ => offset.scaled(0.0, 6.0).spread(jf(0.0014)),
        };
        use Colour::{Brown, Red, White, Yellow};
        let styles = [
            Strata::new(rng, [Red, Brown, Yellow].map(sand)),
            Strata::new(rng, [Brown, Yellow, White].map(sand)),
        ];
        let karst = Strata::new(rng, [Red, Yellow, White].map(sand));
        let tuff = |form| T::Rock(Rock::Tuff, form);
        let volcanic = Strata::new(
            rng,
            [
                (T::BlackSand, T::BlackSandstone),
                (tuff(RockForm::Gravel), tuff(RockForm::Raw)),
                sand(Red),
            ],
        );
        Self {
            shape,
            styles,
            karst,
            volcanic,
            thresholds: std::array::from_fn(|_| rng.next_f32()),
            offset: offset.boxed(),
            edge: simplex(rng.next_long(), 0)
                .octaves(2)
                .scaled(SEA_LEVEL + 14.0, SEA_LEVEL + 18.0)
                .spread(0.5)
                .boxed(),
            style: simplex(rng.next_long(), 0)
                .octaves(2)
                .scaled(jf(-0.3), jf(1.3))
                .spread(jf(0.0003))
                .boxed(),
        }
    }

    /// The strata of one column.
    ///
    /// * `x`, `z`: The column.
    /// * `rock`: The rock at y 0.
    fn bands(&self, x: i32, z: i32, rock: Rock) -> Bands<'_> {
        let (x, z) = (f64::from(x), f64::from(z));
        Bands {
            badlands: self,
            style: self.style.get(x, z) as f32,
            offset: self.offset.get(x, z) as i32,
            only: if rock.is_karst() {
                Some(&self.karst)
            } else if rock.is_mafic() {
                Some(&self.volcanic)
            } else {
                None
            },
        }
    }

    /// One column's surface (TFC's `buildSurface`).
    ///
    /// * `c`: The column.
    /// * `weight`: How much of the ground here is this biome's, 0 to 1: soil takes over
    ///   towards its borders.
    /// * `deep_rock`: Looks up the rock at y 0.
    fn build(&self, c: &SurfaceContext, weight: f64, deep_rock: impl FnOnce() -> Rock) -> Layers {
        let edge = self.edge.get(f64::from(c.x), f64::from(c.z));
        let border = (1.0 - weight) * 23.0;
        let wet = clamped_map(f64::from(c.climate.groundwater()), 100.0, 500.0, 0.0, 22.0);
        let start = world_surface(c.height);
        let (least, shift) = match self.shape {
            Shape::Badlands => {
                if f64::from(start - 5) > edge - border - wet {
                    return lay_at_least(c, &GRASSLAND, -1, c.height - REACH);
                }
                return banded_sand(c, &self.bands(c.x, c.z, deep_rock()));
            }
            Shape::Cliffs { least } => (least, -16.0),
            Shape::Whorled => (-20, -10.0),
        };
        let lowest = (shift + edge + border + wet) as i32;
        let bands = self.bands(c.x, c.z, deep_rock());
        banded_cliff(c, &bands, least, start - lowest)
    }
}

/// The colours the strata come in.
#[derive(Clone, Copy)]
enum Colour {
    Red,
    Brown,
    Yellow,
    White,
}

/// The strata of one column.
struct Bands<'a> {
    badlands: &'a Badlands,
    style: f32,
    offset: i32,
    /// The strata here whatever the style, if the rock has its own.
    only: Option<&'a Strata>,
}

impl Bands<'_> {
    /// The stratum at a height (TFC's `sampleLayer`).
    ///
    /// * `y`: The height.
    /// * `solid`: Whether it's sandstone, or loose sand.
    fn at(&self, y: i32, solid: bool) -> Material {
        let b = self.badlands;
        let height = y + self.offset;
        // Thicker where they tip, so they look unbroken from one column to the next. The
        // division cuts towards zero, as Java's does, so the stratum there is thicker still.
        let height = if b.shape == Shape::Whorled {
            height / 4
        } else {
            height
        };
        let i = height.rem_euclid(STRATA as i32) as usize;
        let strata = self
            .only
            .unwrap_or(&b.styles[usize::from(b.thresholds[i] >= self.style)]);
        Material::Block(if solid {
            strata.stone[i]
        } else {
            strata.sand[i]
        })
    }
}

/// The high ground of the badlands: grass, dirt and gravel, with sand where it's dry.
const GRASSLAND: Layering = Layering {
    top: GRASS,
    mid: DIRT,
    second: UNDER,
    thin: UNDER,
    under_water: GRAVEL,
    second_under_water: GRAVEL,
    rock: Material::STONE,
    rock_depth: 0,
};
/// Gravel, or bare rock where it's frozen (TFC's `UNDER_GRAVEL`).
const UNDER: Material = Material::Climate {
    state: SoilState::Under,
    dry: T::Gravel,
};

/// A column that's under water: the local rock's sand as far as the builder looks, as TFC's
/// loop takes every block there for the top one.
fn sunken(c: &SurfaceContext) -> Layers {
    let mut layers = Layers::new(c.height);
    for y in c.height - REACH..=c.height {
        layers.set(y, SAND);
    }
    layers
}

/// The low ground of the badlands (TFC's `buildSandySurface`): a block of banded sand over
/// three of sandstone.
///
/// * `c`: The column.
/// * `bands`: Its strata.
fn banded_sand(c: &SurfaceContext, bands: &Bands) -> Layers {
    if c.height < UNDERWATER_BELOW {
        return sunken(c);
    }
    let mut layers = Layers::new(c.height);
    layers.set(c.height, bands.at(c.height, false));
    for y in c.height - 3..c.height {
        layers.set(y, bands.at(y, true));
    }
    layers
}

/// Cliffs of sandstone (TFC's `buildSandStoneSurface`): soil where it's level enough, then
/// sandstone strata.
///
/// * `c`: The column.
/// * `bands`: Its strata.
/// * `least`: See [`Shape::Cliffs`].
/// * `sandstone`: How far down the sandstone goes from the first block over the ground. Soil
///   takes its place, and can leave none.
fn banded_cliff(c: &SurfaceContext, bands: &Bands, least: i32, mut sandstone: i32) -> Layers {
    if c.height < UNDERWATER_BELOW {
        return sunken(c);
    }
    let mut layers = Layers::new(c.height);
    let mut soil = soil_depth(c.height, least, MAX_SOIL_DEPTH, c.slope);
    if soil < 0 {
        if sandstone > 0 {
            layers.set(c.height, bands.at(c.height, true));
        }
        soil = 0;
    } else {
        layers.set(c.height, GRASS);
        sandstone -= soil;
    }
    for y in (c.height - REACH..c.height).rev() {
        if soil > 0 {
            soil -= 1;
            layers.set(y, DIRT);
        } else if sandstone > 0 {
            sandstone -= 1;
            layers.set(y, bands.at(y, true));
        } else {
            break;
        }
    }
    layers
}

/// The surfaces of the dry cliffs, for one world.
pub struct DrySurfaces {
    /// The biomes with strata, each with its own.
    banded: Vec<(Biome, Badlands)>,
    /// The rocky plateau's height before the hollows and ridges.
    plateau: Box<dyn Noise2D>,
    /// The height grass starts at on grassy dunes.
    grass_line: Box<dyn Noise2D>,
}

impl DrySurfaces {
    /// A world's dry cliffs.
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        use Biome::*;
        let mesas = Shape::Cliffs { least: -3 };
        let shapes = [
            (Badlands, Shape::Badlands),
            (WhorledCanyons, Shape::Whorled),
            (StairStepCanyons, mesas),
            (Mesas, mesas),
            (Buttes, mesas),
            (Hoodoos, Shape::Cliffs { least: -7 }),
        ];
        let mut seeds = Xoroshiro::new(seed ^ SALT);
        let banded = shapes.map(|(biome, shape)| {
            let badlands = self::Badlands::new(shape, &mut seeds.fork());
            (biome, badlands)
        });
        Self {
            banded: banded.into(),
            plateau: hills(seed, 22.0, 32.0).boxed(),
            grass_line: simplex(seeds.next_long(), 0)
                .octaves(2)
                .spread(jf(0.08))
                .scaled(SEA_LEVEL + 8.0, SEA_LEVEL + 14.0)
                .boxed(),
        }
    }

    /// Builds a column's surface, if its biome is one of these.
    ///
    /// * `c`: The column.
    /// * `weight`: How much of the ground here is the biome's, 0 to 1.
    /// * `deep_rock`: Looks up the rock at y 0 in this column.
    ///
    /// Returns its layers, or `None` for any other biome.
    pub fn build(
        &self,
        c: &SurfaceContext,
        weight: f64,
        deep_rock: impl FnOnce() -> Rock,
    ) -> Option<Layers> {
        if c.biome == Biome::RockyPlateau {
            return Some(self.rocky_plateau(c, weight));
        }
        if matches!(c.biome, Biome::DuneSea | Biome::GrassyDunes) {
            return Some(self.dunes(c, weight));
        }
        let (_, badlands) = self.banded.iter().find(|(biome, _)| *biome == c.biome)?;
        Some(badlands.build(c, weight, deep_rock))
    }

    /// Dunes, with grass on them or without (TFC's `DuneSurfaceBuilder` and
    /// `GrassyDunesSurfaceBuilder`).
    ///
    /// * `c`: The column.
    /// * `weight`: How much of the ground here is the dunes': the slope only thins the sand
    ///   where there's less of them.
    fn dunes(&self, c: &SurfaceContext, weight: f64) -> Layers {
        let grassy = c.biome == Biome::GrassyDunes
            && c.slope < 5.0
            && f64::from(world_surface(c.height))
                > self.grass_line.get(f64::from(c.x), f64::from(c.z));
        let sand = Material::Block(T::Sand);
        let layering = Layering {
            top: if grassy {
                Material::Climate {
                    state: SoilState::Top,
                    dry: T::Sand,
                }
            } else {
                Material::Snowy(T::Sand)
            },
            mid: sand,
            second: sand,
            thin: sand,
            under_water: sand,
            second_under_water: sand,
            rock: Material::STONE,
            rock_depth: 0,
        };
        let c = SurfaceContext {
            slope: c.slope * (1.0 - weight),
            ..*c
        };
        lay_at_least(&c, &layering, -1, c.height - REACH)
    }

    /// The rocky plateau (TFC's `RockyPlateauSurfaceBuilder`).
    ///
    /// * `c`: The column.
    /// * `weight`: How much of the ground here is the plateau's: near its borders, or by a big
    ///   river, the hollows aren't salty.
    fn rocky_plateau(&self, c: &SurfaceContext, weight: f64) -> Layers {
        let start = world_surface(c.height);
        let (top, mid) =
            if weight > 0.9 && start < SEA_LEVEL_Y + 23 && c.climate.base_groundwater == 0.0 {
                (Material::Block(T::SaltedEarth), Material::Block(T::DryMud))
            } else if f64::from(start - 2) > self.plateau.get(f64::from(c.x), f64::from(c.z)) {
                (Material::STONE, Material::STONE)
            } else {
                (GRASS, DIRT)
            };
        let layering = Layering {
            top,
            mid,
            second: Material::STONE,
            thin: Material::STONE,
            ..GRASSLAND
        };
        lay_at_least(c, &layering, -3, c.height - REACH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::ColumnClimate;

    /// A column of a biome at (`x`, `z`).
    fn column(biome: Biome, [x, z]: [i32; 2], height: i32, slope: f64) -> SurfaceContext {
        SurfaceContext {
            biome,
            height,
            x,
            z,
            climate: ColumnClimate {
                temperature: 20.0,
                rainfall: 100.0,
                rain_variance: 0.0,
                base_groundwater: 0.0,
            },
            sea_level_rock: Rock::Granite,
            slope,
        }
    }

    /// A short name for a material.
    fn name(material: Material) -> &'static str {
        match material {
            GRASS => "grass",
            DIRT => "dirt",
            UNDER => "under",
            Material::Block(block) => match block {
                T::Stone => "rock",
                T::Sand => "sand",
                T::Gravel => "gravel",
                T::SaltedEarth => "salt",
                T::DryMud => "dry_mud",
                T::RedSand => "red_sand",
                T::BrownSand => "brown_sand",
                T::YellowSand => "yellow_sand",
                T::WhiteSand => "white_sand",
                T::BlackSand => "black_sand",
                T::RedSandstone => "red_sandstone",
                T::BrownSandstone => "brown_sandstone",
                T::YellowSandstone => "yellow_sandstone",
                T::WhiteSandstone => "white_sandstone",
                T::BlackSandstone => "black_sandstone",
                T::Rock(Rock::Tuff, RockForm::Raw) => "tuff",
                T::Rock(Rock::Tuff, RockForm::Gravel) => "tuff_gravel",
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    /// A column's 22 blocks from the top down, as "grass*1 dirt*4 rock*17".
    fn describe(layers: &Layers) -> String {
        let mut runs: Vec<(&str, usize)> = Vec::new();
        for y in (layers.top() - 21..=layers.top()).rev() {
            let name = name(layers.at(y));
            match runs.last_mut() {
                Some((last, count)) if *last == name => *count += 1,
                _ => runs.push((name, 1)),
            }
        }
        let runs: Vec<String> = runs
            .iter()
            .map(|(n, count)| format!("{n}*{count}"))
            .collect();
        runs.join(" ")
    }

    /// Columns TFC's own builders built, compiled and run with our shuffles' seed: 20 000
    /// random ones agreed, over all seven biomes.
    #[test]
    fn dry_surfaces_match_tfcs() {
        use Biome::*;
        let dry = DrySurfaces::new(42);
        for (biome, at, height, slope, [river, rain], weight, rock, tfc) in [
            (
                Badlands,
                [3891, -5465],
                73,
                0.5,
                [0.0, 325.0],
                1.0000,
                Rock::Granite,
                "grass*1 dirt*3 under*3 rock*15",
            ),
            (
                Badlands,
                [13207, -1398],
                80,
                11.0,
                [0.0, 147.0],
                1.0000,
                Rock::Granite,
                "yellow_sand*1 yellow_sandstone*1 brown_sandstone*2 rock*18",
            ),
            (
                Badlands,
                [17497, 9134],
                90,
                20.0,
                [50.0, 383.0],
                1.0000,
                Rock::Granite,
                "under*1 rock*21",
            ),
            (
                Buttes,
                [-15764, -10836],
                99,
                13.5,
                [0.0, 149.0],
                0.5691,
                Rock::Limestone,
                "red_sandstone*1 white_sandstone*1 yellow_sandstone*1 white_sandstone*1 red_sandstone*1 yellow_sandstone*1 red_sandstone*1 yellow_sandstone*1 red_sandstone*1 yellow_sandstone*1 red_sandstone*2 yellow_sandstone*1 white_sandstone*1 red_sandstone*3 white_sandstone*1 yellow_sandstone*1 white_sandstone*1 red_sandstone*1 rock*1",
            ),
            (
                Buttes,
                [-6288, 18708],
                80,
                11.0,
                [0.0, 307.0],
                0.6416,
                Rock::Limestone,
                "rock*22",
            ),
            (
                Buttes,
                [10170, -3156],
                103,
                0.5,
                [0.0, 174.0],
                0.1094,
                Rock::Granite,
                "grass*1 dirt*2 red_sandstone*3 brown_sandstone*1 yellow_sandstone*1 brown_sandstone*2 red_sandstone*2 brown_sandstone*3 yellow_sandstone*1 brown_sandstone*1 red_sandstone*1 rock*4",
            ),
            (
                Hoodoos,
                [-14613, 6215],
                109,
                13.5,
                [0.0, 357.0],
                0.7418,
                Rock::Granite,
                "yellow_sandstone*1 red_sandstone*1 brown_sandstone*2 yellow_sandstone*1 brown_sandstone*2 red_sandstone*1 white_sandstone*1 red_sandstone*2 brown_sandstone*3 white_sandstone*1 yellow_sandstone*2 red_sandstone*1 brown_sandstone*2 yellow_sandstone*1 rock*1",
            ),
            (
                Hoodoos,
                [6420, -7709],
                124,
                0.5,
                [0.0, 109.0],
                1.0000,
                Rock::Basalt,
                "grass*1 dirt*1 black_sandstone*5 tuff*1 red_sandstone*2 tuff*1 red_sandstone*1 tuff*1 black_sandstone*1 tuff*1 black_sandstone*1 tuff*1 black_sandstone*4 rock*1",
            ),
            (
                Hoodoos,
                [19612, -3165],
                62,
                20.0,
                [50.0, 357.0],
                0.4340,
                Rock::Granite,
                "rock*22",
            ),
            (
                Mesas,
                [4910, 1544],
                87,
                9.0,
                [0.0, 429.0],
                1.0000,
                Rock::Limestone,
                "grass*1 yellow_sandstone*2 red_sandstone*2 white_sandstone*1 yellow_sandstone*1 red_sandstone*1 yellow_sandstone*1 rock*13",
            ),
            (
                Mesas,
                [-5481, 17659],
                86,
                11.0,
                [50.0, 368.0],
                0.8166,
                Rock::Basalt,
                "black_sandstone*2 tuff*1 black_sandstone*1 rock*18",
            ),
            (
                Mesas,
                [3717, -18489],
                76,
                20.0,
                [0.0, 9.0],
                1.0000,
                Rock::Granite,
                "white_sandstone*1 yellow_sandstone*1 white_sandstone*1 yellow_sandstone*1 brown_sandstone*1 yellow_sandstone*1 brown_sandstone*2 red_sandstone*1 yellow_sandstone*1 brown_sandstone*1 red_sandstone*1 yellow_sandstone*1 white_sandstone*1 red_sandstone*1 rock*7",
            ),
            (
                RockyPlateau,
                [7673, -1953],
                91,
                11.0,
                [0.0, 152.0],
                0.0007,
                Rock::Limestone,
                "rock*22",
            ),
            (
                RockyPlateau,
                [-6399, -2556],
                76,
                4.0,
                [0.0, 192.0],
                0.6215,
                Rock::Granite,
                "grass*1 dirt*2 rock*19",
            ),
            (
                RockyPlateau,
                [4946, -16150],
                84,
                4.0,
                [0.0, 16.0],
                1.0000,
                Rock::Limestone,
                "salt*1 dry_mud*2 rock*19",
            ),
            (
                StairStepCanyons,
                [-13728, -10695],
                110,
                20.0,
                [0.0, 152.0],
                0.0116,
                Rock::Basalt,
                "tuff*1 black_sandstone*1 tuff*1 black_sandstone*1 red_sandstone*1 tuff*2 black_sandstone*1 red_sandstone*2 black_sandstone*5 tuff*2 black_sandstone*1 tuff*1 black_sandstone*1 red_sandstone*1 rock*1",
            ),
            (
                StairStepCanyons,
                [-6719, -6752],
                72,
                9.0,
                [0.0, 201.0],
                1.0000,
                Rock::Basalt,
                "grass*1 red_sandstone*2 black_sandstone*3 rock*16",
            ),
            (
                StairStepCanyons,
                [-6578, -13618],
                85,
                20.0,
                [50.0, 375.0],
                1.0000,
                Rock::Granite,
                "red_sandstone*2 yellow_sandstone*1 red_sandstone*1 yellow_sandstone*1 brown_sandstone*1 rock*16",
            ),
            (
                WhorledCanyons,
                [-1117, -2949],
                79,
                13.5,
                [0.0, 311.0],
                0.6242,
                Rock::Granite,
                "rock*22",
            ),
            (
                WhorledCanyons,
                [4396, 16980],
                56,
                13.5,
                [0.0, 287.0],
                1.0000,
                Rock::Basalt,
                "sand*21 rock*1",
            ),
            (
                WhorledCanyons,
                [7400, 16036],
                117,
                4.0,
                [50.0, 149.0],
                1.0000,
                Rock::Basalt,
                "tuff*4 black_sandstone*12 red_sandstone*4 tuff*1 rock*1",
            ),
        ] {
            let mut c = column(biome, at, height, slope);
            c.climate.base_groundwater = river;
            c.climate.rainfall = rain;
            let layers = dry.build(&c, weight, || rock).unwrap();
            assert_eq!(describe(&layers), tfc, "{biome:?} at {at:?}");
        }
    }

    #[test]
    fn strata_line_up_across_a_biome_but_differ_between_biomes() {
        let dry = DrySurfaces::new(42);
        // A cliff, over limestone so that there's only one style of strata.
        let cliff = |biome, x| {
            let c = column(biome, [x, 0], 90, 20.0);
            describe(&dry.build(&c, 1.0, || Rock::Limestone).unwrap())
        };
        assert_eq!(cliff(Biome::Mesas, 0), cliff(Biome::Mesas, 8));
        assert_ne!(cliff(Biome::Mesas, 0), cliff(Biome::Buttes, 0));
    }

    #[test]
    fn wet_land_has_less_sandstone() {
        let dry = DrySurfaces::new(42);
        let sandstone = |rainfall| {
            let mut c = column(Biome::Mesas, [0, 0], 85, 20.0);
            c.climate.rainfall = rainfall;
            let layers = dry.build(&c, 1.0, || Rock::Granite).unwrap();
            (60..=85)
                .filter(|&y| layers.at(y) != Material::STONE)
                .count()
        };
        assert!(sandstone(100.0) > sandstone(400.0) + 10);
    }

    #[test]
    fn dunes_are_deep_sand_however_steep_but_not_at_their_borders() {
        let dry = DrySurfaces::new(42);
        let sand = |weight| {
            let c = column(Biome::DuneSea, [0, 0], 69, 14.0);
            let layers = dry.build(&c, weight, || Rock::Granite).unwrap();
            assert_eq!(layers.at(69), Material::Snowy(T::Sand));
            (40..=69)
                .filter(|&y| layers.at(y) != Material::STONE)
                .count()
        };
        assert_eq!(sand(1.0), 11);
        assert_eq!(sand(0.1), 1);
    }

    #[test]
    fn grassy_dunes_have_grass_on_level_crests_only() {
        let dry = DrySurfaces::new(42);
        let top = |height, slope| {
            let c = column(Biome::GrassyDunes, [0, 0], height, slope);
            dry.build(&c, 1.0, || Rock::Granite).unwrap().at(height)
        };
        let grass = Material::Climate {
            state: SoilState::Top,
            dry: T::Sand,
        };
        assert_eq!(top(80, 0.0), grass);
        assert_eq!(top(80, 6.0), Material::Snowy(T::Sand));
        assert_eq!(top(66, 0.0), Material::Snowy(T::Sand));
    }

    #[test]
    fn other_biomes_are_left_alone() {
        let c = column(Biome::Plains, [0, 0], 80, 0.0);
        let dry = DrySurfaces::new(42);
        assert_eq!(
            dry.build(&c, 1.0, || unreachable!("no need of the rock")),
            None
        );
    }
}
