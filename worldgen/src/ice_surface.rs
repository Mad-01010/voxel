//! The surfaces of ice sheets and glaciers (TFC's `IceSheetSurfaceBuilder`), all but the
//! shield volcanoes', which [`crate::volcanic_surface`] has.
//!
//! From the top down a column of ice is a block of snow, then ice as far as the rock or 35
//! blocks, then **moraine**, the rubble a glacier drags along: gravel of the local rock with
//! some cobble in it. Where the ice thins out towards a sheet's edge the moraine comes to the
//! top, in banks. On a steep slope there's no snow, just bare ice.
//!
//! The builder knows what the ice is by two heights it works out again from the noise: the
//! **base**, the rock's height, and the ice's **surface**. Ground well over the ice's surface,
//! or under the base (a river's valley, say), isn't ice at all, and has an ordinary surface;
//! so do the mountain tops that stand out of a glacier. By the sea, anything under the water
//! is a gravelly shore.
//!
//! The surface leaves out the joints in the ice ([`crate::biome_noise::glacial_surface_texture`]),
//! as TFC's does, so a joint is cut into the same ice as the rest.
//!
//! The lakes under the ice are hollowed out afterwards ([`crate::underground_lakes`]).
//!
//! Departure from TFC: blue ice (deeper than 16 under the surface) is plain ice, as packed
//! ice is.
//!
//! This depends on the noise and the blocks' names only, never on a chunk.

use crate::{
    biome::Biome,
    biome_noise::{GlacialCirques, INLAND_CIRQUES, SEA_LEVEL, hills, knob_and_kettle, lake},
    fill::{SEA_LEVEL_Y, TerrainBlock},
    noise::Noise2D,
    surface::{Coast, MAX_SOIL_DEPTH, Surface, SurfaceContext, SurfaceNoises, normal, soil_depth},
    volcanic_surface::{Layers, Material, volcanic_peak, world_surface},
};

/// The most ice there is over the moraine, in blocks.
const ICE_DEPTH: i32 = 35;

/// Where a biome's ice is, and what's around it: one of TFC's `IceSheetSurfaceBuilder`
/// presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ice {
    /// An ice sheet over low ground (`NORMAL`).
    Sheet,
    /// The land at an ice sheet's edge (`EDGE`): the ice runs out in moraines.
    Edge,
    /// A lake at its edge (`EDGE_LAKE`).
    EdgeLake,
    /// The sheet over a subglacial lake (`HIDDEN_LAKE`).
    HiddenLake,
    /// An ice sheet out over the sea, and its shore (`OCEANIC`).
    Oceanic,
    /// Glacial mountains (the other eight).
    Mountains {
        /// Whether an ice sheet fills the valleys, or there are only glaciers.
        sheet: bool,
        /// Whether they're by the sea.
        by_sea: bool,
        /// Whether what stands out of the ice has volcanic soil.
        volcanic: bool,
    },
}

impl Ice {
    /// The preset of a biome, if it has ice (as TFC's `TFCBiomes` gives them).
    fn of(biome: Biome) -> Option<Self> {
        use Biome::*;
        let mountains = |sheet, by_sea, volcanic| Ice::Mountains {
            sheet,
            by_sea,
            volcanic,
        };
        Some(match biome {
            IceSheet | IceSheetTuyas => Ice::Sheet,
            IceSheetEdge | IceSheetTuyasEdge => Ice::Edge,
            MeltwaterLake => Ice::EdgeLake,
            SubglacialLake => Ice::HiddenLake,
            IceSheetOceanic | IceSheetShore => Ice::Oceanic,
            IceSheetMountains | IceSheetMountainsEdge => mountains(true, false, false),
            IceSheetVolcanicMountains => mountains(true, false, true),
            IceSheetOceanicMountains | IceSheetOceanicMountainsEdge => mountains(true, true, false),
            IceSheetVolcanicOceanicMountains => mountains(true, true, true),
            GlaciatedMountains => mountains(false, false, false),
            GlaciatedVolcanicMountains => mountains(false, false, true),
            GlaciatedOceanicMountains => mountains(false, true, false),
            GlaciatedVolcanicOceanicMountains => mountains(false, true, true),
            _ => return None,
        })
    }
}

/// What an icy biome's column is built as.
#[derive(Clone, Debug, PartialEq)]
pub enum Built {
    /// Ice, or a volcanic peak: materials from the top down.
    Layers(Layers),
    /// An ordinary surface.
    Surface(Surface),
    /// A shore's or sea floor's, by the sea, which may freeze over ([`crate::sea_ice`]).
    Coast(Surface),
}

/// The noises of the ice, for one world.
pub struct IceSurfaces {
    /// The ice sheet's surface over low ground, mountains and the sea.
    sheet: Box<dyn Noise2D>,
    mountain_sheet: Box<dyn Noise2D>,
    sea_sheet: Box<dyn Noise2D>,
    /// The ground under an ice sheet (TFC's `glacialBase`).
    ground: Box<dyn Noise2D>,
    /// A meltwater lake's bed.
    lake: Box<dyn Noise2D>,
    /// The glacial mountains and their glaciers.
    cirques: GlacialCirques,
}

impl IceSurfaces {
    /// A world's ice.
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            sheet: hills(seed, 23.0, 38.0).boxed(),
            mountain_sheet: hills(seed, 40.0, 48.0).boxed(),
            sea_sheet: hills(seed, 18.0, 26.0).boxed(),
            ground: knob_and_kettle(seed).add_constant(1.5).boxed(),
            lake: lake(seed).boxed(),
            cirques: GlacialCirques::new(seed),
        }
    }

    /// The heights of the rock and of the ice over it, rounded up to whole blocks.
    ///
    /// * `ice`: The biome's ice.
    /// * `x`, `z`: The column.
    ///
    /// Returns the base, then the surface.
    fn heights(&self, ice: Ice, x: i32, z: i32) -> (i32, i32) {
        let (x, z) = (f64::from(x), f64::from(z));
        // TFC's `glacialOceanicBase`.
        let sea_base = SEA_LEVEL - 4.0;
        let (base, surface) = match ice {
            Ice::Sheet => (self.ground.get(x, z), self.sheet.get(x, z)),
            Ice::Edge => (self.ground.get(x, z) + 1.6, self.sheet.get(x, z)),
            Ice::EdgeLake => (self.lake.get(x, z), self.sheet.get(x, z)),
            Ice::HiddenLake => (sea_base, self.sheet.get(x, z)),
            Ice::Oceanic => (sea_base, self.sea_sheet.get(x, z)),
            Ice::Mountains { sheet, by_sea, .. } => {
                let raised = if by_sea { 0.0 } else { INLAND_CIRQUES };
                let glacier = self.cirques.ice(x, z) + raised;
                let surface = match (sheet, by_sea) {
                    (false, _) => glacier,
                    (true, true) => glacier.max(self.sea_sheet.get(x, z)),
                    (true, false) => glacier.max(self.mountain_sheet.get(x, z)),
                };
                (self.cirques.rock(x, z) + raised, surface)
            }
        };
        (base.ceil() as i32, surface.ceil() as i32)
    }

    /// Builds a column's surface, if its biome has ice.
    ///
    /// * `surfaces`: The ordinary surfaces, for the shore.
    /// * `c`: The column.
    ///
    /// Returns its surface, or `None` if the biome has no ice.
    pub fn build(&self, surfaces: &SurfaceNoises, c: &SurfaceContext) -> Option<Built> {
        let ice = Ice::of(c.biome)?;
        let (base, surface) = self.heights(ice, c.x, c.z);
        let start = world_surface(c.height);
        let is_mountains = matches!(ice, Ice::Mountains { .. });
        let over_the_ice = is_mountains && f64::from(start) > f64::from(surface) + 2.5;
        if over_the_ice || f64::from(start) < f64::from(base) - 1.5 {
            let volcanic = matches!(ice, Ice::Mountains { volcanic: true, .. });
            return Some(if volcanic {
                Built::Layers(volcanic_peak(c))
            } else {
                Built::Surface(normal(c, false))
            });
        }
        let by_sea = matches!(ice, Ice::Oceanic | Ice::Mountains { by_sea: true, .. });
        if by_sea && start <= SEA_LEVEL_Y {
            return Some(Built::Coast(surfaces.coast(Coast::Mountains, c)));
        }
        // Big rivers cut down into the ice, so beside them it shows, with no moraines.
        let has_moraines = matches!(ice, Ice::Sheet | Ice::Edge);
        let depth = if has_moraines && c.climate.base_groundwater <= 20.0 {
            let crest = (0.5 * f64::from(surface + base)).min(f64::from(base + 18));
            (((f64::from(start) - crest) * 2.0) as i32).max(0)
        } else {
            ICE_DEPTH
        };
        Some(Built::Layers(glacier(c, base, depth)))
    }
}

/// One column of ice: its top block by how steep it is, then ice, then moraine to two blocks
/// under the rock's height.
///
/// * `c`: The column.
/// * `base`: The rock's height.
/// * `depth`: How many blocks of ice there can be, under the top one.
fn glacier(c: &SurfaceContext, base: i32, mut depth: i32) -> Layers {
    const MORAINE: Material = Material::Moraine { rock: None };
    let ice = Material::Block(TerrainBlock::Ice);
    let top = c.height;
    let steep = soil_depth(top, -3, MAX_SOIL_DEPTH, c.slope) <= -1;
    let mut layers = Layers::new(top);
    let first = if steep {
        if depth < 1 {
            MORAINE
        } else if top <= base {
            // Bare rock: no ice where the slope is the rock's own.
            depth = 0;
            Material::STONE
        } else {
            ice
        }
    } else if depth == 0 || top <= SEA_LEVEL_Y || top < base {
        depth = 0;
        MORAINE
    } else {
        Material::Block(TerrainBlock::Snow)
    };
    if top >= base - 2 {
        layers.set(top, first);
    }
    for y in (base - 2..top).rev() {
        let material = if depth > 0 && y > base {
            depth -= 1;
            ice
        } else {
            MORAINE
        };
        layers.set(y, material);
    }
    layers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rock::Rock, surface::ColumnClimate};

    /// A column of a biome at (`x`, `z`), in a cold climate.
    fn column(
        biome: Biome,
        [x, z]: [i32; 2],
        height: i32,
        slope: f64,
        river: f32,
    ) -> SurfaceContext {
        SurfaceContext {
            biome,
            height,
            x,
            z,
            climate: ColumnClimate {
                temperature: -20.0,
                rainfall: 200.0,
                rain_variance: 0.0,
                base_groundwater: river,
            },
            sea_level_rock: Rock::Granite,
            slope,
        }
    }

    /// What a column is built as, as TFC's blocks from the top down to two under the base:
    /// "snow*1 ice*13 moraine*3 raw", or which builder it's handed to.
    fn describe(ice: &IceSurfaces, surfaces: &SurfaceNoises, c: &SurfaceContext) -> String {
        match ice.build(surfaces, c).unwrap() {
            Built::Surface(s) if s == normal(c, false) => "normal".into(),
            Built::Surface(_) | Built::Coast(_) => "shore".into(),
            Built::Layers(layers) if layers == volcanic_peak(c) => "volcanic".into(),
            Built::Layers(layers) => {
                let mut runs: Vec<(&str, i32)> = Vec::new();
                for y in (-60..=c.height).rev() {
                    let name = match layers.at(y) {
                        Material::Block(TerrainBlock::Snow) => "snow",
                        Material::Block(TerrainBlock::Ice) => "ice",
                        Material::Moraine { rock: None } => "moraine",
                        Material::STONE => "raw",
                        other => panic!("{other:?}"),
                    };
                    match runs.last_mut() {
                        Some((last, n)) if *last == name => *n += 1,
                        _ => runs.push((name, 1)),
                    }
                }
                let count = |(name, n): &(&str, i32)| format!("{name}*{n}");
                let (_, over) = runs.split_last().unwrap();
                over.iter()
                    .map(count)
                    .chain(["raw".into()])
                    .collect::<Vec<_>>()
                    .join(" ")
            }
        }
    }

    /// Columns TFC's own `IceSheetSurfaceBuilder` built, compiled and run for seed 42: 20 000
    /// random ones agreed, over every preset.
    #[test]
    fn ice_surfaces_match_tfcs() {
        use Biome::*;
        let (ice, surfaces) = (IceSurfaces::new(42), SurfaceNoises::new(42));
        for (biome, at, height, slope, river, tfc) in [
            (
                IceSheet,
                [14113, 8356],
                91,
                9.0,
                0.0,
                "snow*1 ice*27 moraine*3 raw",
            ),
            (
                IceSheet,
                [-15725, 1295],
                92,
                20.0,
                0.0,
                "ice*28 moraine*3 raw",
            ),
            (IceSheet, [-14721, -12793], 57, 13.5, 0.0, "normal"),
            (IceSheet, [14760, -2554], 64, 0.5, 0.0, "moraine*4 raw"),
            (IceSheetEdge, [-1117, -2949], 66, 0.5, 0.0, "normal"),
            (IceSheetEdge, [13384, 3717], 65, 0.5, 50.0, "moraine*1 raw"),
            (
                IceSheetEdge,
                [9264, -13851],
                64,
                20.0,
                50.0,
                "raw*1 moraine*1 raw",
            ),
            (
                IceSheetEdge,
                [6293, 17153],
                66,
                13.5,
                50.0,
                "ice*1 moraine*3 raw",
            ),
            (
                MeltwaterLake,
                [-10338, 12961],
                57,
                9.0,
                50.0,
                "moraine*2 raw",
            ),
            (
                MeltwaterLake,
                [-16382, 7513],
                59,
                20.0,
                0.0,
                "raw*1 moraine*2 raw",
            ),
            (
                SubglacialLake,
                [-15764, -10836],
                94,
                20.0,
                0.0,
                "ice*35 moraine*3 raw",
            ),
            (
                SubglacialLake,
                [-11028, 8675],
                88,
                9.0,
                0.0,
                "snow*1 ice*28 moraine*3 raw",
            ),
            (
                IceSheetOceanic,
                [-10189, 123],
                79,
                0.5,
                0.0,
                "snow*1 ice*19 moraine*3 raw",
            ),
            (IceSheetOceanic, [12242, -491], 45, 9.0, 0.0, "shore"),
            (
                IceSheetOceanicMountains,
                [-3351, 18850],
                48,
                4.0,
                0.0,
                "shore",
            ),
            (
                IceSheetOceanicMountains,
                [11818, 17506],
                103,
                0.5,
                0.0,
                "normal",
            ),
            (GlaciatedMountains, [-4988, -14755], 95, 9.0, 0.0, "normal"),
            (
                IceSheetVolcanicMountains,
                [-8435, 15226],
                128,
                4.0,
                0.0,
                "volcanic",
            ),
            (
                IceSheetVolcanicOceanicMountains,
                [-13728, -10695],
                101,
                9.0,
                0.0,
                "volcanic",
            ),
            (
                GlaciatedVolcanicOceanicMountains,
                [12598, 4176],
                88,
                9.0,
                50.0,
                "volcanic",
            ),
            (
                GlaciatedVolcanicOceanicMountains,
                [-2463, -6674],
                111,
                0.5,
                0.0,
                "snow*1 ice*19 moraine*3 raw",
            ),
            (
                GlaciatedOceanicMountains,
                [10330, -2666],
                94,
                9.0,
                0.0,
                "snow*1 ice*7 moraine*3 raw",
            ),
            (
                GlaciatedMountains,
                [-3233, -1844],
                126,
                4.0,
                0.0,
                "snow*1 ice*3 moraine*3 raw",
            ),
            (
                IceSheetVolcanicOceanicMountains,
                [4887, -1725],
                42,
                20.0,
                0.0,
                "shore",
            ),
            (IceSheetMountains, [16109, -13281], 145, 4.0, 0.0, "normal"),
            (
                IceSheetMountains,
                [10636, 13408],
                106,
                9.0,
                0.0,
                "snow*1 ice*7 moraine*3 raw",
            ),
            (
                GlaciatedOceanicMountains,
                [19016, -17693],
                68,
                20.0,
                0.0,
                "normal",
            ),
            (
                GlaciatedVolcanicMountains,
                [10437, -4280],
                146,
                0.5,
                0.0,
                "volcanic",
            ),
            (
                GlaciatedVolcanicMountains,
                [14124, -5750],
                131,
                4.0,
                0.0,
                "snow*1 ice*10 moraine*3 raw",
            ),
            (
                IceSheetVolcanicMountains,
                [9383, 15460],
                143,
                20.0,
                0.0,
                "ice*33 moraine*3 raw",
            ),
        ] {
            let c = column(biome, at, height, slope, river);
            assert_eq!(describe(&ice, &surfaces, &c), tfc, "{biome:?} at {at:?}");
        }
    }

    #[test]
    fn every_ice_biome_is_built_here_and_no_other() {
        use Biome::*;
        let (ice, surfaces) = (IceSurfaces::new(42), SurfaceNoises::new(42));
        let built = |biome| {
            let c = column(biome, [0, 0], 80, 0.0, 0.0);
            ice.build(&surfaces, &c).is_some()
        };
        for biome in [IceSheet, IceSheetShore, MeltwaterLake, GlaciatedMountains] {
            assert!(built(biome), "{biome:?}");
        }
        // The last of these has its ice from the volcanoes' builder.
        for biome in [Plains, GlaciallyCarvedMountains, IceSheetShieldVolcano] {
            assert!(!built(biome), "{biome:?}");
        }
    }

    #[test]
    fn a_big_river_bares_the_ice_where_there_would_be_moraine() {
        let at = |river| {
            let c = column(Biome::IceSheet, [0, 0], 66, 0.0, river);
            describe(&IceSurfaces::new(42), &SurfaceNoises::new(42), &c)
        };
        assert!(at(0.0).starts_with("moraine"), "{}", at(0.0));
        assert!(at(50.0).starts_with("snow"), "{}", at(50.0));
    }
}
