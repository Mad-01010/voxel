//! The surfaces of ground that frost has sorted into patterns: the cracked polygons of
//! patterned ground (TFC's `PatternedGroundSurfaceBuilder`) and the rings of stones on stone
//! circles (`StoneCirclesSurfaceBuilder`).
//!
//! Both ask the same noise that shaped the ground ([`crate::biome_noise::patterned_ground`],
//! [`crate::biome_noise::stone_circles`]) where a column is, so the blocks follow the shape:
//!
//! - **Patterned ground**, plain and inverted: mud along the polygons' borders, ordinary
//!   ground inside them.
//! - **Stone circles**: cobble and gravel on the rings, sand and gravel between them.
//!
//! The noise is scaled by how much of the ground is the biome's, so the patterns stop well
//! inside its borders, where it's blended with the next one.
//!
//! This depends on the noise and the blocks' names only, never on a chunk.

use crate::{
    biome::Biome,
    biome_noise::{patterned_ground, stone_circles},
    fill::TerrainBlock,
    noise::Noise2D,
    soil_surface::SoilState,
    surface::SurfaceContext,
    volcanic_surface::{Layering, Layers, Material, REACH, lay_at_least},
};

/// The local rock's gravel.
const GRAVEL: Material = Material::Block(TerrainBlock::Gravel);

/// Wet mud of the local soil, or what the climate gives instead of grass (TFC's `MUD`).
const MUD: Material = Material::Climate {
    state: SoilState::Mud,
    dry: TerrainBlock::Gravel,
};

/// The borders of patterned ground's polygons.
const CRACK: Layering = Layering {
    top: MUD,
    mid: MUD,
    second: GRAVEL,
    thin: GRAVEL,
    under_water: MUD,
    second_under_water: MUD,
    rock: Material::STONE,
    rock_depth: 0,
};

/// The stones of a stone circle.
const RING: Layering = Layering {
    top: Material::SnowyCobble,
    mid: Material::Moraine { rock: None },
    second: GRAVEL,
    thin: GRAVEL,
    under_water: GRAVEL,
    second_under_water: GRAVEL,
    rock: Material::STONE,
    rock_depth: 0,
};

/// The finer ground inside and between the circles.
const BETWEEN_RINGS: Layering = Layering {
    top: Material::SandAndGravel { snowy: true },
    mid: Material::SandAndGravel { snowy: false },
    ..RING
};

/// How much of a pattern must be left, after scaling by the biome's share of the ground, for
/// it to show in the blocks.
const SHOWS: f64 = 0.6;

/// The surfaces of patterned ground, for one world.
pub struct FrostSurfaces {
    /// -1 in the cracks between polygons.
    cracks: Box<dyn Noise2D>,
    /// 1 on the rings of stones.
    rings: Box<dyn Noise2D>,
}

impl FrostSurfaces {
    /// A world's patterned ground.
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            cracks: patterned_ground(seed).boxed(),
            rings: stone_circles(seed).boxed(),
        }
    }

    /// Builds a column's surface, if its biome is one of these.
    ///
    /// * `c`: The column.
    /// * `weight`: How much of the ground here is the biome's, 0 to 1.
    ///
    /// Returns its layers, or `None` for any other biome, and inside patterned ground's
    /// polygons, where it's ordinary ground ([`crate::surface::normal`]).
    pub fn build(&self, c: &SurfaceContext, weight: f64) -> Option<Layers> {
        let (x, z) = (f64::from(c.x), f64::from(c.z));
        let (layering, least) = match c.biome {
            Biome::PatternedGround | Biome::InvertedPatternedGround => {
                if self.cracks.get(x, z) * weight >= -SHOWS {
                    return None;
                }
                (CRACK, -1)
            }
            Biome::StoneCircles if self.rings.get(x, z) * weight <= SHOWS => (BETWEEN_RINGS, -3),
            Biome::StoneCircles => (RING, -3),
            _ => return None,
        };
        Some(lay_at_least(c, &layering, least, c.height - REACH))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{biome_noise::height_noise, rock::Rock, surface::ColumnClimate};
    use Biome::{InvertedPatternedGround, PatternedGround, StoneCircles};
    use TerrainBlock as T;

    /// A column of a biome at (`x`, `z`).
    fn column(biome: Biome, [x, z]: [i32; 2], height: i32, slope: f64) -> SurfaceContext {
        SurfaceContext {
            biome,
            height,
            x,
            z,
            climate: ColumnClimate::MILD,
            sea_level_rock: Rock::Granite,
            slope,
        }
    }

    /// A short name for a material.
    fn name(material: Material) -> &'static str {
        match material {
            Material::STONE => "rock",
            GRAVEL => "gravel",
            MUD => "mud",
            Material::SnowyCobble => "snowy_cobble",
            Material::Moraine { rock: None } => "moraine",
            Material::SandAndGravel { snowy: true } => "snowy_sand",
            Material::SandAndGravel { snowy: false } => "sand",
            other => panic!("{other:?}"),
        }
    }

    /// A column's 22 blocks from the top down, as "mud*4 gravel*3 rock*15".
    fn describe(layers: &Layers) -> String {
        let blocks: Vec<&str> = (layers.top() - 21..=layers.top())
            .rev()
            .map(|y| name(layers.at(y)))
            .collect();
        blocks
            .chunk_by(|a, b| a == b)
            .map(|run| format!("{}*{}", run[0], run.len()))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Columns TFC's own builders built, compiled and run for seed 42: 15 000 random ones
    /// agreed, over all three biomes.
    #[test]
    fn frost_surfaces_match_tfcs() {
        let frost = FrostSurfaces::new(42);
        for (biome, at, height, slope, weight, tfc) in [
            (
                PatternedGround,
                [39573, -24372],
                61,
                13.5,
                1.0000,
                "mud*1 rock*21",
            ),
            (
                PatternedGround,
                [-1450, 16110],
                61,
                0.5,
                1.0000,
                "mud*11 rock*11",
            ),
            (
                InvertedPatternedGround,
                [8512, -1711],
                62,
                0.5,
                1.0000,
                "mud*6 gravel*5 rock*11",
            ),
            (
                InvertedPatternedGround,
                [-23034, 30486],
                64,
                4.0,
                0.9410,
                "mud*4 gravel*3 rock*15",
            ),
            (
                StoneCircles,
                [-6699, 28280],
                63,
                9.0,
                0.8062,
                "snowy_sand*1 rock*21",
            ),
            (
                StoneCircles,
                [14649, -31467],
                63,
                0.5,
                1.0000,
                "snowy_sand*1 sand*4 gravel*4 rock*13",
            ),
            (
                StoneCircles,
                [-39130, -15309],
                82,
                11.0,
                0.7680,
                "gravel*1 rock*21",
            ),
            (
                StoneCircles,
                [-31929, -6056],
                54,
                0.5,
                1.0000,
                "gravel*11 rock*11",
            ),
            (
                StoneCircles,
                [15156, 34186],
                64,
                9.0,
                1.0000,
                "snowy_cobble*1 rock*21",
            ),
            (StoneCircles, [5746, -23098], 65, 20.0, 0.0298, "rock*22"),
            (
                StoneCircles,
                [-28372, -31724],
                63,
                0.5,
                1.0000,
                "snowy_cobble*1 moraine*4 gravel*4 rock*13",
            ),
            (
                PatternedGround,
                [-29133, 29687],
                62,
                20.0,
                1.0000,
                "gravel*1 rock*21",
            ),
        ] {
            let layers = frost.build(&column(biome, at, height, slope), weight);
            assert_eq!(describe(&layers.unwrap()), tfc, "{biome:?} at {at:?}");
        }
    }

    #[test]
    fn cracks_are_lower_than_the_ground_they_cross_and_muddy() {
        let frost = FrostSurfaces::new(42);
        let ground = crate::biome_noise::hills(42, -4.0, 3.0);
        let height = height_noise(PatternedGround, 42);
        let mut cracked = 0;
        for x in 0..2000 {
            let depth = ground.get(x.into(), 0.0) - height.get(x.into(), 0.0);
            let built = frost.build(&column(PatternedGround, [x, 0], 64, 0.0), 1.0);
            // Muddy exactly where it's cut, and ordinary ground elsewhere.
            assert_eq!(built.is_some(), depth > 0.5, "at {x}");
            cracked += i32::from(built.is_some());
        }
        assert!((100..1000).contains(&cracked), "{cracked}");
    }

    #[test]
    fn patterns_stop_short_of_the_biomes_borders() {
        let frost = FrostSurfaces::new(42);
        for x in 0..500 {
            let c = column(PatternedGround, [x, 0], 64, 0.0);
            assert_eq!(frost.build(&c, 0.6), None, "at {x}");
            let c = column(StoneCircles, [x, 0], 64, 0.0);
            let top = frost.build(&c, 0.6).unwrap().at(64);
            assert_eq!(top, Material::SandAndGravel { snowy: true }, "at {x}");
        }
    }

    #[test]
    fn sand_and_gravel_is_mostly_sand_and_snow_where_its_cold() {
        use crate::soil_surface::{SoilContext, SoilStates};
        let states = SoilStates::new();
        let count = |snowy, temperature, block| {
            (0..1000)
                .filter(|&x| {
                    let c = SoilContext {
                        pos: [x, 64, 0],
                        temperature,
                        groundwater: 300.0,
                        base_groundwater: 0.0,
                        rain_variance: 0.0,
                    };
                    let material = Material::SandAndGravel { snowy };
                    material.at(&states, &c, || Rock::Granite) == block
                })
                .count()
        };
        // 79 in 128 are sand.
        assert!((560..680).contains(&count(true, 5.0, T::Sand)));
        assert_eq!(
            count(true, 5.0, T::Sand) + count(true, 5.0, T::Gravel),
            1000
        );
        assert_eq!(count(true, -30.0, T::Snow), 1000);
        assert_eq!(count(false, -30.0, T::Snow), 0);
    }

    #[test]
    fn other_biomes_are_left_alone() {
        let c = column(Biome::KnobAndKettle, [0, 0], 64, 0.0);
        assert_eq!(FrostSurfaces::new(42).build(&c, 1.0), None);
    }
}
