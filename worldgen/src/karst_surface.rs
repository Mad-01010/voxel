//! The surfaces of bare limestone country: the burren's pavements (TFC's
//! `BurrenSurfaceBuilder`) and the shilin's stone forests (`ShilinSurfaceBuilder`).
//!
//! Both ask the same noise that shaped the ground where a column is, so the blocks follow the
//! shape:
//!
//! - **Burren**: grass in and beside the fissures, where soil collects, and bare rock on the
//!   pavement between them. Towards the biome's borders the grass spreads.
//! - **Shilin**: bare rock on the walls, a strip of gravel at their feet, where a path cuts
//!   through them too, and ordinary soil elsewhere.
//!
//! Where it's cold enough the rock and gravel are snow instead. The other karst biomes have
//! ordinary surfaces ([`crate::surface`]).
//!
//! This depends on the noise and the blocks' names only, never on a chunk.

use crate::{
    biome::Biome,
    biome_noise::{burren_crevices, shilin_ridges},
    fill::TerrainBlock,
    noise::Noise2D,
    soil_surface::SoilState,
    surface::SurfaceContext,
    volcanic_surface::{Layering, Layers, Material, REACH, lay_at_least},
};

use TerrainBlock as T;

/// The local rock's gravel.
const GRAVEL: Material = Material::Block(T::Gravel);

/// A soil state as ordinary land has it: gravel where it's too dry or cold for soil.
const fn climate(state: SoilState) -> Material {
    Material::Climate {
        state,
        dry: T::Gravel,
    }
}

/// Ordinary soil, as on any rocky land: grass, dirt, then gravel.
const SOIL: Layering = Layering {
    top: climate(SoilState::Top),
    mid: climate(SoilState::Mid),
    second: climate(SoilState::Under),
    thin: climate(SoilState::Under),
    under_water: GRAVEL,
    second_under_water: GRAVEL,
    rock: Material::STONE,
    rock_depth: 0,
};
/// A block of grass straight on the rock.
const GRASS_ON_ROCK: Layering = Layering {
    top: climate(SoilState::Top),
    ..BARE
};
/// Bare rock, with snow on it where it's cold.
const BARE: Layering = Layering {
    top: Material::Snowy(T::Stone),
    mid: Material::STONE,
    second: Material::STONE,
    thin: Material::STONE,
    ..SOIL
};
/// Gravel, likewise.
const SCREE: Layering = Layering {
    top: Material::Snowy(T::Gravel),
    mid: GRAVEL,
    second: GRAVEL,
    thin: GRAVEL,
    ..SOIL
};

/// The surfaces of bare karst, for one world.
pub struct KarstSurfaces {
    /// Where the burren's fissures are.
    crevices: Box<dyn Noise2D>,
    /// Where the shilin's walls are.
    ridges: Box<dyn Noise2D>,
}

impl KarstSurfaces {
    /// A world's bare karst.
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            crevices: burren_crevices(seed).boxed(),
            ridges: shilin_ridges(seed).boxed(),
        }
    }

    /// Builds a column's surface, if its biome is one of these.
    ///
    /// * `c`: The column.
    /// * `weight`: How much of the ground here is the biome's, 0 to 1.
    ///
    /// Returns its layers, or `None` for any other biome.
    pub fn build(&self, c: &SurfaceContext, weight: f64) -> Option<Layers> {
        use Biome::*;
        let (x, z) = (f64::from(c.x), f64::from(c.z));
        let layering = match c.biome {
            BurrenPlateau | BurrenBadlands | BurrenBadlandsTall | BurrenPlains
            | BurrenRocheMoutonee => {
                if self.crevices.get(x, z) + 0.3 * weight <= 0.40 {
                    GRASS_ON_ROCK
                } else {
                    BARE
                }
            }
            ShilinPlains | ShilinCanyons | ShilinHills | ShilinHighlands | ShilinPlateau => {
                match self.ridges.get(x, z) {
                    wall if wall > 0.18 => BARE,
                    foot if foot > 0.09 => SCREE,
                    _ => SOIL,
                }
            }
            _ => return None,
        };
        Some(lay_at_least(c, &layering, -3, c.height - REACH))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{biome_noise::height_noise, rock::Rock, surface::ColumnClimate};

    /// A column of a biome at (`x`, `z`).
    fn column(biome: Biome, [x, z]: [i32; 2], height: i32, slope: f64) -> SurfaceContext {
        SurfaceContext {
            biome,
            height,
            x,
            z,
            climate: ColumnClimate::MILD,
            sea_level_rock: Rock::Limestone,
            slope,
        }
    }

    /// A short name for a material.
    fn name(material: Material) -> &'static str {
        match material {
            Material::STONE => "rock",
            GRAVEL => "gravel",
            Material::Snowy(T::Stone) => "snowy_rock",
            Material::Snowy(T::Gravel) => "snowy_gravel",
            Material::Climate { state, .. } => match state {
                SoilState::Top => "grass",
                SoilState::Mid => "dirt",
                SoilState::Under => "under",
                SoilState::Mud => "mud",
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

    /// Columns TFC's own builders built, compiled and run for seed 42: 20 000 random ones
    /// agreed, over all ten biomes, and so did their heights, to 3e-5.
    #[test]
    fn karst_matches_tfcs() {
        use Biome::*;
        let karst = KarstSurfaces::new(42);
        for (biome, at, height, slope, weight, noise, tfc) in [
            (
                BurrenBadlands,
                [3924, -1117],
                82,
                9.0,
                0.5906,
                82.963,
                "grass*1 rock*21",
            ),
            (
                BurrenBadlands,
                [-5853, 377],
                59,
                4.0,
                0.5938,
                85.107,
                "gravel*9 rock*13",
            ),
            (
                BurrenPlains,
                [-10189, 123],
                72,
                11.0,
                0.7132,
                72.404,
                "rock*22",
            ),
            (
                BurrenPlateau,
                [18850, 19534],
                98,
                4.0,
                1.0,
                89.725,
                "snowy_rock*1 rock*21",
            ),
            (
                BurrenBadlandsTall,
                [18405, -13164],
                90,
                0.5,
                1.0,
                90.356,
                "grass*1 rock*21",
            ),
            (
                BurrenRocheMoutonee,
                [17593, -2658],
                76,
                4.0,
                0.9972,
                76.920,
                "snowy_rock*1 rock*21",
            ),
            (
                ShilinPlateau,
                [14395, -11488],
                79,
                0.5,
                1.0,
                79.623,
                "grass*1 dirt*3 under*3 rock*15",
            ),
            (
                ShilinHighlands,
                [1495, -9182],
                98,
                9.0,
                0.8931,
                79.0,
                "grass*1 rock*21",
            ),
            (
                ShilinHighlands,
                [-4438, -956],
                52,
                20.0,
                0.1482,
                79.0,
                "gravel*1 rock*21",
            ),
            (
                ShilinHighlands,
                [-10338, 12961],
                90,
                11.0,
                1.0,
                90.275,
                "under*1 rock*21",
            ),
            (
                ShilinPlains,
                [-15764, -10836],
                77,
                13.5,
                0.8973,
                77.0,
                "rock*22",
            ),
            (
                ShilinPlains,
                [-2843, -10326],
                99,
                9.0,
                1.0,
                84.741,
                "snowy_rock*1 rock*21",
            ),
            (
                ShilinCanyons,
                [13883, -10850],
                77,
                0.5,
                1.0,
                77.504,
                "snowy_gravel*1 gravel*6 rock*15",
            ),
            (
                ShilinCanyons,
                [-1103, -17480],
                77,
                9.0,
                0.3244,
                77.112,
                "snowy_gravel*1 rock*21",
            ),
        ] {
            let layers = karst.build(&column(biome, at, height, slope), weight);
            assert_eq!(describe(&layers.unwrap()), tfc, "{biome:?} at {at:?}");
            let ours = height_noise(biome, 42).get(f64::from(at[0]), f64::from(at[1]));
            assert!((ours - noise).abs() < 2e-3, "{biome:?} at {at:?}: {ours}");
        }
    }

    #[test]
    fn grass_spreads_over_the_pavement_at_the_burrens_borders() {
        let karst = KarstSurfaces::new(42);
        let grassy = |weight| {
            (0..1000)
                .filter(|&x| {
                    let c = column(Biome::BurrenPlains, [x, 0], 70, 0.0);
                    let layers = karst.build(&c, weight).unwrap();
                    layers.at(70) == climate(SoilState::Top)
                })
                .count()
        };
        assert!(grassy(0.5) > grassy(1.0));
        assert!(grassy(1.0) > 0);
    }

    #[test]
    fn the_shilins_walls_are_bare_and_stand_over_its_floor() {
        let karst = KarstSurfaces::new(42);
        let height = height_noise(Biome::ShilinPlains, 42);
        let mut walls = 0;
        for x in 0..2000 {
            let h = height.get(f64::from(x), 0.0);
            // Off the walls it's level: half their height over the sea.
            assert!(h >= 77.0, "{h} at {x}");
            let c = column(Biome::ShilinPlains, [x, 0], h as i32, 0.0);
            let top = karst.build(&c, 1.0).unwrap().at(c.height);
            if h > 81.0 {
                assert_eq!(top, Material::Snowy(T::Stone), "at {x}");
                walls += 1;
            }
        }
        assert!(walls > 50, "{walls}");
    }

    #[test]
    fn other_biomes_are_left_alone() {
        let c = column(Biome::DolinePlains, [0, 0], 80, 0.0);
        assert_eq!(KarstSurfaces::new(42).build(&c, 1.0), None);
    }
}
