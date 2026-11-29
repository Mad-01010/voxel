//! Plants on the surface (TFC's `land_plants`, in its surface decoration step): its nine
//! short grasses (`surface_grasses`), and its single-block flowers, ferns and shrubs.
//!
//! Each grass species has a climate it grows in. A chunk tries them in an order that
//! shifts with its temperature, and stops once two species have grown: so a meadow is
//! mostly one or two kinds of grass, changing as the climate does. Each species that
//! grows scatters a patch of tufts, fewer high up and in thick forest.
//!
//! Every other plant is its own feature, tried once per chunk in a fixed order: a one in
//! `rarity` chance, a random column, and if the climate, forest and height there suit
//! it, a patch scattered around that column (see [`place_plants`]). Which plants there
//! are, and where each grows, is generated from TFC's data into [`table`].

pub mod table;

pub use table::Plant;

use crate::{
    features::{Condition, Placement, Placements, Step},
    fill::{MIN_Y, SEA_LEVEL_Y, TerrainBlock, TerrainChunk, WORLD_HEIGHT},
    rng::Rng,
    surface::ChunkClimate,
    trees::forest::{ForestType, temperature_at},
};

/// What a plant can stand on (TFC's `canSurvive` for its kind of plant block).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Footing {
    /// Grass or dirt (TFC's `bush_plantable_on`): most flowers, ferns and shrubs.
    Soil,
    /// Soil, sand, gravel or sandstone (TFC's `dry_plant_plantable_on`): desert plants.
    Dry,
    /// A dead bush: dry ground or soil. The dry list already holds soil, so it's
    /// [`Footing::Dry`] by another name, kept so the table reads like TFC.
    DeadBush,
}

impl Footing {
    /// The condition a placement needs to grow there.
    pub fn condition(self) -> Condition {
        match self {
            Footing::Soil => Condition::OnSurfaceSoil,
            Footing::Dry | Footing::DeadBush => Condition::OnSurfaceDry,
        }
    }
}

/// Where and how often a plant grows: TFC's `<plant>_patch` placed feature (rarity,
/// climate) and configured feature (a random patch of tries).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantPatch {
    /// One chunk in this many tries the plant at all.
    pub rarity: u32,
    /// How many plants a patch tries to place.
    pub tries: u32,
    /// How far from the patch's centre they land, on x and z, at most.
    pub spread: u32,
    /// What it stands on.
    pub footing: Footing,
    /// The climate at the patch's centre.
    pub climate: PlantClimate,
    /// The forest density at the chunk, 0 (none) to 4 (thickest): inclusive bounds.
    pub forest: (u8, u8),
    /// The patch centre's y: inclusive bounds.
    pub elevation: (i32, i32),
}

impl PlantPatch {
    /// Whether a patch can grow with its centre at height `y`, given the climate there
    /// (the temperature already cooled for height) and the chunk's forest density.
    pub fn fits(
        &self,
        y: i32,
        temperature: f32,
        groundwater: f32,
        rain_variance: f32,
        forest: u8,
    ) -> bool {
        (self.elevation.0..=self.elevation.1).contains(&y)
            && (self.forest.0..=self.forest.1).contains(&forest)
            && self.climate.fits(temperature, groundwater, rain_variance)
    }
}

/// One of TFC's short grasses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GrassSpecies {
    Bluegrass,
    Bromegrass,
    FountainGrass,
    OrchardGrass,
    Ryegrass,
    ScutchGrass,
    TimothyGrass,
    RaddiaGrass,
    RedOatGrass,
}

/// How tall a tuft of grass is (TFC's `age`, 0 to 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GrassHeight {
    Shortest,
    Shorter,
    Short,
    Full,
}

impl GrassHeight {
    /// Every height, shortest first.
    pub const ALL: [GrassHeight; 4] = [
        GrassHeight::Shortest,
        GrassHeight::Shorter,
        GrassHeight::Short,
        GrassHeight::Full,
    ];
}

/// The climate a plant grows in (TFC's `climate` placement), the parts plants use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantClimate {
    /// °C, cooled for height.
    pub temperature: (f32, f32),
    /// mm. Rainfall, for now (TFC's groundwater adds a boost near rivers).
    pub groundwater: (f32, f32),
    /// -1 to 1.
    pub rain_variance: (f32, f32),
    /// Compare the size of the variance, ignoring which season is wetter.
    pub rain_variance_absolute: bool,
}

impl PlantClimate {
    const fn new(temperature: (f32, f32), groundwater: (f32, f32)) -> Self {
        PlantClimate {
            temperature,
            groundwater,
            rain_variance: (-1.0, 1.0),
            rain_variance_absolute: false,
        }
    }

    /// Whether a spot fits.
    pub fn fits(&self, temperature: f32, groundwater: f32, rain_variance: f32) -> bool {
        let variance = if self.rain_variance_absolute {
            rain_variance.abs()
        } else {
            rain_variance
        };
        (self.temperature.0..=self.temperature.1).contains(&temperature)
            && (self.groundwater.0..=self.groundwater.1).contains(&groundwater)
            && (self.rain_variance.0..=self.rain_variance.1).contains(&variance)
    }
}

impl GrassSpecies {
    /// Every species, in TFC's `surface_grasses` order.
    pub const ALL: [GrassSpecies; 9] = [
        GrassSpecies::Bluegrass,
        GrassSpecies::Bromegrass,
        GrassSpecies::FountainGrass,
        GrassSpecies::OrchardGrass,
        GrassSpecies::Ryegrass,
        GrassSpecies::ScutchGrass,
        GrassSpecies::TimothyGrass,
        GrassSpecies::RaddiaGrass,
        GrassSpecies::RedOatGrass,
    ];

    /// TFC's name for it, as in its texture folder.
    pub fn name(self) -> &'static str {
        match self {
            GrassSpecies::Bluegrass => "bluegrass",
            GrassSpecies::Bromegrass => "bromegrass",
            GrassSpecies::FountainGrass => "fountain_grass",
            GrassSpecies::OrchardGrass => "orchard_grass",
            GrassSpecies::Ryegrass => "ryegrass",
            GrassSpecies::ScutchGrass => "scutch_grass",
            GrassSpecies::TimothyGrass => "timothy_grass",
            GrassSpecies::RaddiaGrass => "raddia_grass",
            GrassSpecies::RedOatGrass => "red_oat_grass",
        }
    }

    /// Where it grows (each species' `climate` placement in TFC).
    pub fn climate(self) -> PlantClimate {
        match self {
            GrassSpecies::Bluegrass => PlantClimate::new((-0.4, 14.0), (110.0, 280.0)),
            GrassSpecies::Bromegrass => PlantClimate::new((6.8, 21.2), (140.0, 360.0)),
            GrassSpecies::FountainGrass => PlantClimate::new((3.2, 26.6), (75.0, 150.0)),
            GrassSpecies::OrchardGrass => PlantClimate::new((-14.8, 12.2), (75.0, 300.0)),
            GrassSpecies::Ryegrass => PlantClimate::new((-11.2, 40.0), (150.0, 320.0)),
            GrassSpecies::ScutchGrass => PlantClimate::new((3.2, 40.0), (150.0, 500.0)),
            GrassSpecies::TimothyGrass => PlantClimate::new((-9.4, 17.6), (289.0, 500.0)),
            GrassSpecies::RaddiaGrass => PlantClimate::new((19.4, 40.0), (330.0, 500.0)),
            GrassSpecies::RedOatGrass => PlantClimate {
                rain_variance: (0.4, 1.0),
                rain_variance_absolute: true,
                ..PlantClimate::new((15.8, 40.0), (90.0, 500.0))
            },
        }
    }
}

/// TFC's world setting for how much grass grows in open country (its create-world
/// "grass density" slider). At 0.5, a patch keeps its tries as they are.
pub const GRASS_DENSITY: f32 = 0.5;

/// Tries per grass patch, and how far they spread (TFC's grass `_patch` features).
const GRASS_TRIES: u32 = 6;
const GRASS_SPREAD: u32 = 15;

/// How many of a patch's tries it gets (TFC's `DynamicDensityRandomPatchFeature`): fewer
/// from 25 blocks above the sea up (down to a fifth, 100 blocks up), and in forest, no
/// more than 14 (or 8 in the thickest). In open country, scaled by [`GRASS_DENSITY`].
pub fn grass_tries(tries: u32, y: i32, forest: ForestType) -> u32 {
    let mut tries = tries;
    let (low, high) = (SEA_LEVEL_Y + 25, SEA_LEVEL_Y + 100);
    if y > low {
        let fewer = ((y - low) as f32 / (high - low) as f32).clamp(0.0, 1.0) * 0.8;
        tries = (tries as f32 * (1.0 - fewer)) as u32;
    }
    match forest.stats().density {
        4 => tries.min(8),
        3 => tries.min(14),
        2 => tries.min(40),
        _ => (tries as f32 * GRASS_DENSITY * 2.0) as u32,
    }
}

/// The y just above a column's top, water included (Minecraft's `WORLD_SURFACE_WG`
/// heightmap): where TFC's plant patches put their centre.
fn world_surface(proto: &TerrainChunk, lx: usize, lz: usize) -> i32 {
    let mut y = proto.height(lx, lz) + 1;
    while y - MIN_Y < WORLD_HEIGHT as i32
        && proto.get(lx, (y - MIN_Y) as usize, lz) == TerrainBlock::Water
    {
        y += 1;
    }
    y
}

/// A chunk's short grasses (TFC's `surface_grasses`).
///
/// The species are tried in TFC's order, turned round by an amount that depends on the
/// chunk's temperature (so neighbouring climates favour different grasses). For each:
/// a random column, the climate there, and if it fits, a patch of tufts of random height
/// on the soil around it. It stops after two species have grown.
///
/// * `out`: Where the tufts go.
/// * `proto`: The chunk, from `generate_proto`.
/// * `chunk_x`, `chunk_z`: Its position, in chunks.
/// * `forest`: Its forest type.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers, for features.
///
/// Returns how many tufts it tried to place.
pub fn place_grasses(
    out: &mut Placements,
    proto: &TerrainChunk,
    (chunk_x, chunk_z): (i32, i32),
    forest: ForestType,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    // TFC turns the list by ceil(sea level temperature * 10 * species count), at the
    // chunk's corner, as Java's `Collections.rotate` does: element i moves to i + n.
    let (x0, z0) = (16 * chunk_x, 16 * chunk_z);
    let count = GrassSpecies::ALL.len() as i64;
    let rotation = (climate.at(x0, z0).temperature * 10.0 * count as f32).ceil() as i64;
    let shift = rotation.rem_euclid(count) as usize;
    let mut order = GrassSpecies::ALL;
    order.rotate_right(shift);

    let mut grown = 0;
    let mut tufts = 0;
    for species in order {
        let (lx, lz) = (rng.below(16) as usize, rng.below(16) as usize);
        let (x, z) = (x0 + lx as i32, z0 + lz as i32);
        let y = world_surface(proto, lx, lz);
        let column = climate.at(x, z);
        if !species.climate().fits(
            temperature_at(y, column.temperature),
            column.rainfall,
            column.rain_variance,
        ) {
            continue;
        }
        let tries = grass_tries(GRASS_TRIES, y, forest);
        for _ in 0..tries {
            let mut spread = |reach: u32| rng.below(reach + 1) as i32 - rng.below(reach + 1) as i32;
            let (dx, _dy, dz) = (spread(GRASS_SPREAD), spread(1), spread(GRASS_SPREAD));
            let height = GrassHeight::ALL[rng.below(4) as usize];
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos: [x + dx, 0, z + dz],
                    block: TerrainBlock::ShortGrass(species, height),
                    condition: Condition::OnSurfaceSoil,
                },
            );
        }
        tufts += tries as usize;
        grown += 1;
        if grown > 1 {
            break;
        }
    }
    tufts
}

/// A chunk's flowers, ferns and shrubs: each of TFC's single-block `land_plants`
/// features, in its order.
///
/// For each plant: a one in `rarity` chance; a random column, and the height above its
/// top (water included); then if the climate there (temperature cooled for that
/// height), the chunk's forest density and the height all suit the plant, a patch of
/// `tries` plants, each up to `spread` blocks away on x and z. Each lands on the ground
/// of its own column, if that's air on something it can stand on (its [`Footing`]),
/// when the chunk it lands in is finished.
///
/// TFC keeps a flower's growth stage (`age`) too, picked at random here. It only
/// changes a flowerbed's look (how many flowers), and the engine picks that from the
/// position instead, so it isn't kept.
///
/// * `out`: Where the plants go.
/// * `proto`: The chunk, from `generate_proto`.
/// * `chunk_x`, `chunk_z`: Its position, in chunks.
/// * `forest`: Its forest type.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers, for features.
///
/// Returns how many plants it tried to place.
pub fn place_plants(
    out: &mut Placements,
    proto: &TerrainChunk,
    (chunk_x, chunk_z): (i32, i32),
    forest: ForestType,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let (x0, z0) = (16 * chunk_x, 16 * chunk_z);
    let density = forest.stats().density;
    let mut tried = 0;
    for plant in Plant::ALL {
        let patch = plant.patch();
        if rng.below(patch.rarity) != 0 {
            continue;
        }
        let (lx, lz) = (rng.below(16) as usize, rng.below(16) as usize);
        let (x, z) = (x0 + lx as i32, z0 + lz as i32);
        let y = world_surface(proto, lx, lz);
        let column = climate.at(x, z);
        if !patch.fits(
            y,
            temperature_at(y, column.temperature),
            column.rainfall,
            column.rain_variance,
            density,
        ) {
            continue;
        }
        for _ in 0..patch.tries {
            let mut spread = |reach: u32| rng.below(reach + 1) as i32 - rng.below(reach + 1) as i32;
            let (dx, _dy, dz) = (spread(patch.spread), spread(1), spread(patch.spread));
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos: [x + dx, 0, z + dz],
                    block: TerrainBlock::Plant(plant),
                    condition: patch.footing.condition(),
                },
            );
        }
        tried += patch.tries as usize;
    }
    tried
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fill::MIN_Y, surface::ColumnClimate};

    fn meadow() -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::Grass);
                chunk.set_height(x, z, 63);
            }
        }
        chunk
    }

    fn climate(temperature: f32, rainfall: f32) -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature,
            rainfall,
            rain_variance: 0.0,
        })
    }

    fn species_grown(temperature: f32, rainfall: f32, seed: u64) -> Vec<GrassSpecies> {
        let mut out = Placements::new(0, 0);
        place_grasses(
            &mut out,
            &meadow(),
            (0, 0),
            ForestType::Grassland,
            &climate(temperature, rainfall),
            &mut Rng::new(seed),
        );
        let mut found: Vec<GrassSpecies> = Vec::new();
        for p in out.step(Step::SurfaceDecoration) {
            assert_eq!(p.condition, Condition::OnSurfaceSoil);
            if let TerrainBlock::ShortGrass(s, _) = p.block
                && !found.contains(&s)
            {
                found.push(s);
            }
        }
        found
    }

    #[test]
    fn at_most_two_species_and_only_ones_that_fit() {
        for seed in 0..20 {
            let grown = species_grown(10.0, 250.0, seed);
            assert!(!grown.is_empty() && grown.len() <= 2, "{grown:?}");
            for s in grown {
                assert!(s.climate().fits(10.0, 250.0, 0.0), "{s:?}");
            }
        }
    }

    #[test]
    fn hot_wet_places_get_tropical_grass() {
        // Raddia only grows above 19.4 °C and 330 mm.
        assert!(
            (0..20)
                .any(|seed| species_grown(25.0, 400.0, seed).contains(&GrassSpecies::RaddiaGrass))
        );
        assert!(
            (0..20)
                .all(|seed| !species_grown(5.0, 250.0, seed).contains(&GrassSpecies::RaddiaGrass))
        );
    }

    #[test]
    fn deserts_grow_no_grass() {
        assert!(species_grown(25.0, 40.0, 1).is_empty());
    }

    #[test]
    fn tries_thin_out_high_up_and_in_forest() {
        assert_eq!(grass_tries(6, 64, ForestType::Grassland), 6);
        assert_eq!(
            grass_tries(6, SEA_LEVEL_Y + 100, ForestType::Grassland),
            1,
            "a fifth of 6, rounded down"
        );
        assert_eq!(grass_tries(20, 64, ForestType::PrimaryDiverse), 8);
        assert_eq!(grass_tries(20, 64, ForestType::SecondaryDiverse), 14);
    }

    fn plants_grown(
        temperature: f32,
        rainfall: f32,
        forest: ForestType,
        seeds: std::ops::Range<u64>,
    ) -> Vec<Plant> {
        let mut found = Vec::new();
        for seed in seeds {
            let mut out = Placements::new(0, 0);
            place_plants(
                &mut out,
                &meadow(),
                (0, 0),
                forest,
                &climate(temperature, rainfall),
                &mut Rng::new(seed),
            );
            for p in out.step(Step::SurfaceDecoration) {
                if let TerrainBlock::Plant(plant) = p.block {
                    assert_eq!(p.condition, plant.patch().footing.condition());
                    if !found.contains(&plant) {
                        found.push(plant);
                    }
                }
            }
        }
        found
    }

    #[test]
    fn only_plants_that_suit_the_climate_grow() {
        let grown = plants_grown(10.0, 250.0, ForestType::Grassland, 0..200);
        assert!(!grown.is_empty());
        for plant in grown {
            // The meadow's surface is at 63, so its patches' centres are at 64: at sea
            // level, where the temperature isn't cooled.
            assert!(plant.patch().fits(64, 10.0, 250.0, 0.0, 0), "{plant:?}");
        }
    }

    #[test]
    fn deserts_and_tundra_grow_different_things() {
        let desert = plants_grown(25.0, 40.0, ForestType::Grassland, 0..200);
        let tundra = plants_grown(-16.0, 300.0, ForestType::Grassland, 0..200);
        assert!(
            desert.iter().all(|p| !tundra.contains(p)),
            "{desert:?} {tundra:?}"
        );
        assert!(
            tundra.contains(&Plant::Kinnikinnick),
            "it grows from -18.4 to -13 °C: {tundra:?}"
        );
    }

    #[test]
    fn plants_need_the_right_forest() {
        // Some only grow in the open, some only under trees.
        let open = plants_grown(10.0, 250.0, ForestType::Grassland, 0..300);
        let forest = plants_grown(10.0, 250.0, ForestType::PrimaryDiverse, 0..300);
        assert_ne!(open, forest);
        for plant in forest {
            let (lo, hi) = plant.patch().forest;
            assert!(lo <= 4 && 4 <= hi, "{plant:?}");
        }
    }

    #[test]
    fn the_table_is_sensible() {
        assert_eq!(Plant::ALL.len(), 53);
        for (i, plant) in Plant::ALL.into_iter().enumerate() {
            assert_eq!(plant as usize, i);
        }
        for plant in Plant::ALL {
            let p = plant.patch();
            assert!(p.rarity >= 1 && p.tries > 0 && p.spread > 0, "{plant:?}");
            assert!(
                p.climate.temperature.0 <= p.climate.temperature.1,
                "{plant:?}"
            );
        }
    }

    #[test]
    fn every_species_has_a_sensible_climate() {
        for s in GrassSpecies::ALL {
            let c = s.climate();
            assert!(
                c.temperature.0 < c.temperature.1 && c.groundwater.0 < c.groundwater.1,
                "{s:?}"
            );
        }
        assert_eq!(GrassSpecies::ALL.len(), 9);
    }
}
