//! Plants on the surface (TFC's `land_plants`, in its surface decoration step): its nine
//! short grasses (`surface_grasses`), and its flowers, ferns, shrubs, tall grasses and
//! water plants, one block tall ([`Plant`]) or two ([`TallPlant`]). Also the plants of
//! TFC's `ocean_plants`, which grow in the sea and on its shores.
//!
//! Each grass species has a climate it grows in. A chunk tries them in an order that
//! shifts with its temperature, and stops once two species have grown: so a meadow is
//! mostly one or two kinds of grass, changing as the climate does. Each species that
//! grows scatters a patch of tufts, fewer high up and in thick forest.
//!
//! Every other plant is its own feature, tried once per chunk in TFC's order
//! ([`table::LAND_PATCHES`]): a one in `rarity` chance, a random column, and if the
//! climate, forest and height there suit it, a patch scattered around that column (see
//! [`place_plants`]). Which plants there are, and where each grows, is generated from
//! TFC's data into [`table`].
//!
//! A tall plant is two blocks, its lower and upper [`Half`], placed together (see
//! [`crate::features::Condition::PlantOnSoil`]).
//!
//! Water plants come in salt and fresh kinds, each growing only in its own water
//! ([`Footing`]): on the bed, holding the water (waterlogged), or tall, with their top
//! out of the water or under it too, or floating on top. A biome runs TFC's
//! `land_plants` and `ocean_plants` only if it lists them ([`has_land_plants`],
//! [`has_ocean_plants`]).
//!
//! Must not depend on the engine: it only produces [`Placements`].

use serde::{Deserialize, Serialize};

pub mod table;

pub use table::{
    ColumnPlant, Coral, CreepingPlant, Groundcover, Kelp, Plant, RotatablePlant, TallPlant,
};

use crate::{
    biome::Biome,
    features::{Condition, Ground, Placement, Placements, Step},
    fill::{MIN_Y, SEA_LEVEL_Y, TerrainBlock, WORLD_HEIGHT},
    fluid::Fluid,
    rng::Rng,
    surface::ChunkClimate,
    trees::forest::{ForestType, temperature_at},
};

/// Which half of a two-block-tall plant a block is (TFC's `part` property,
/// `TFCBlockStateProperties.TALL_PLANT_PART`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Half {
    /// The bottom block, standing on the ground.
    Lower,
    /// The top block, standing on the lower half.
    Upper,
}

impl Half {
    /// Both halves, lower first.
    pub const ALL: [Half; 2] = [Half::Lower, Half::Upper];
}

/// Which part of a kelp column a block is: TFC's kelps are two blocks, a body
/// (`<kelp>_plant`, `TFCKelpBlock`) repeated up the column, and a head (`<kelp>`,
/// `TFCKelpTopBlock`) on top.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum KelpPart {
    /// Part of the stem, with more kelp above it.
    Body,
    /// The top of the column.
    Head,
}

impl KelpPart {
    /// Both parts, body first.
    pub const ALL: [KelpPart; 2] = [KelpPart::Body, KelpPart::Head];
}

/// A plant that a patch scatters: one block tall or two. TFC tries both kinds in one
/// list ([`table::LAND_PATCHES`]), so they share the features' random numbers in its
/// order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PatchPlant {
    /// A flower, fern or shrub one block tall.
    Single(Plant),
    /// A tall grass, fern, flower or shrub, two blocks tall.
    Tall(TallPlant),
}

impl PatchPlant {
    /// Where and how often it grows.
    pub fn patch(self) -> PlantPatch {
        match self {
            PatchPlant::Single(plant) => plant.patch(),
            PatchPlant::Tall(plant) => plant.patch(),
        }
    }

    /// The block each try places: the plant, or a tall plant's lower half (its upper
    /// half goes in with it).
    pub fn block(self) -> TerrainBlock {
        match self {
            PatchPlant::Single(plant) => TerrainBlock::Plant(plant),
            PatchPlant::Tall(plant) => TerrainBlock::TallPlant(plant, Half::Lower),
        }
    }

    /// The condition each try is placed under: its footing, and for a land plant, the
    /// room it needs. (The generator checks that plants that need room stand on soil,
    /// and that only tall plants have a tall water plant's footing.)
    pub fn condition(self) -> Condition {
        let patch = self.patch();
        let tall = matches!(self, PatchPlant::Tall(_));
        match patch.footing {
            Footing::Soil if tall || patch.no_solid_neighbours => Condition::PlantOnSoil {
                tall,
                no_solid_neighbours: patch.no_solid_neighbours,
            },
            footing => footing.condition(),
        }
    }
}

/// What a plant can stand on, or grow in (TFC's `canSurvive` for its kind of plant block,
/// and for water plants, the feature that places them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Footing {
    /// Grass or dirt (TFC's `bush_plantable_on`, and for tall plants its
    /// `grass_plantable_on`, which adds peat and peat grass): most flowers, ferns and
    /// shrubs.
    Soil,
    /// Soil, sand, gravel or sandstone (TFC's `dry_plant_plantable_on`): desert plants.
    Dry,
    /// A dead bush: dry ground or soil. The dry list already holds soil, so it's
    /// [`Footing::Dry`] by another name, kept so the table reads like TFC.
    DeadBush,
    /// Under water of this kind, on its bed, holding the water (TFC's water and sea grass
    /// plants, `WaterPlantBlock`: on its `sea_bush_plantable_on`, dirt, sand or gravel).
    Underwater(Fluid),
    /// A tall plant with its lower half in water of this kind and its upper half out of
    /// it (TFC's `EmergentPlantFeature`, for `TallWaterPlantBlock`s): so in water one
    /// block deep. On the bed's dirt, sand or gravel, or for a `halophyte`, dirt only.
    Emergent {
        /// The water it grows in.
        water: Fluid,
        /// Whether it grows on dirt only (TFC's `halophyte` tag: salt marsh plants).
        halophyte: bool,
    },
    /// A tall plant with both halves under water of this kind (TFC's
    /// `SubmergedTallPlantFeature`): in water at least two blocks deep, on dirt, sand or
    /// gravel.
    SubmergedTall(Fluid),
    /// On top of water of this kind, in the air just above it (TFC's
    /// `FloatingWaterPlantBlock`, which holds no water).
    Floating(Fluid),
}

impl Footing {
    /// The condition a placement needs to grow there.
    pub fn condition(self) -> Condition {
        match self {
            Footing::Soil => Condition::OnSurfaceSoil,
            Footing::Dry | Footing::DeadBush => Condition::OnSurfaceDry,
            Footing::Underwater(water) => Condition::Underwater { water },
            Footing::Emergent { water, halophyte } => Condition::Emergent { water, halophyte },
            Footing::SubmergedTall(water) => Condition::SubmergedTall { water },
            Footing::Floating(water) => Condition::Floating { water },
        }
    }
}

/// Where and how often a plant grows: TFC's `<plant>_patch` placed feature (rarity,
/// climate), configured feature (a random patch of tries), and the plant's own placed
/// feature (what each try checks).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantPatch {
    /// One chunk in this many tries the plant at all.
    pub rarity: u32,
    /// How many plants a patch tries to place.
    pub tries: u32,
    /// How far from the patch's centre they land, on x and z, at most.
    pub spread: u32,
    /// Whether the tries are thinned high up and in forest, as the short grasses' are
    /// (TFC's `dynamic_random_patch`, see [`grass_tries`]).
    pub dynamic_density: bool,
    /// What it stands on.
    pub footing: Footing,
    /// The climate at the patch's centre.
    pub climate: PlantClimate,
    /// The forest density at the chunk, 0 (none) to 4 (thickest): inclusive bounds.
    pub forest: (u8, u8),
    /// The patch centre's y: inclusive bounds.
    pub elevation: (i32, i32),
    /// Whether each try needs the four blocks beside it not to be solid (TFC's
    /// `no_solid_neighbors`): see [`crate::features::non_solid`].
    pub no_solid_neighbours: bool,
    /// How far above the high tide line each try must be, at least, in whole blocks
    /// (TFC's `intertidal` placement's `min_elevation`), so it doesn't grow on beaches.
    pub above_tide: Option<i32>,
    /// For a floating plant, how deep the water under each try must be, in blocks: at
    /// least the first, and less than the second, more likely the shallower it is (TFC's
    /// `shallow_water` placement, see [`shallow_enough`]).
    pub shallow_water: Option<(i32, i32)>,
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

    /// Whether one try, at column `(x, z)`, passes the checks that look past its own
    /// column, against the ground as the feature sees it (the terrain, before any
    /// features): it's high enough above the tide line (`intertidal`: TFC truncates
    /// `y - tide` to a whole number, as `as i32` does), and with
    /// [`PlantPatch::no_solid_neighbours`], no terrain beside it. The spot is the block
    /// above the column's ground, where the plant will go.
    ///
    /// * `ground`: The ground around the chunk.
    /// * `x`, `z`: The try's column, in blocks.
    pub fn spot_fits(&self, ground: &impl Ground, x: i32, z: i32) -> bool {
        let y = ground.height(x, z) + 1;
        if let Some(least) = self.above_tide
            && ((y as f64 - ground.tide(x, z)) as i32) < least
        {
            return false;
        }
        !self.no_solid_neighbours
            || [(-1, 0), (1, 0), (0, -1), (0, 1)]
                .into_iter()
                .all(|(dx, dz)| !ground.solid(x + dx, y, z + dz))
    }
}

/// One of TFC's short grasses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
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
///
/// * `ground`: The ground around the chunk.
/// * `x`, `z`: The column, in blocks.
fn surface_with_water(ground: &impl Ground, x: i32, z: i32) -> i32 {
    let mut y = ground.height(x, z) + 1;
    while y - MIN_Y < WORLD_HEIGHT as i32 && ground.water(x, y, z) {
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
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: Its position, in chunks.
/// * `forest`: Its forest type.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers, for features.
///
/// Returns how many tufts it tried to place.
pub fn place_grasses(
    out: &mut Placements,
    ground: &impl Ground,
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
        let (lx, lz) = (rng.below(16) as i32, rng.below(16) as i32);
        let (x, z) = (x0 + lx, z0 + lz);
        let y = surface_with_water(ground, x, z);
        let column = climate.at(x, z);
        if !species.climate().fits(
            temperature_at(y, column.temperature),
            column.average_groundwater(),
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
                    condition: Condition::OnSurfaceGrassSoil,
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

/// Whether a biome has TFC's `land_plants` (its short grasses, flowers, ferns, shrubs,
/// fresh water plants, sticks and pinecones): every biome whose surface decoration lists
/// them, which is all but the open sea, the shores, dunes, flats and ice sheets. (The same
/// biomes as have soil discs.)
///
/// * `biome`: The biome.
pub fn has_land_plants(biome: Biome) -> bool {
    use Biome::*;
    !matches!(
        biome,
        CoastalDunes
            | DeepOcean
            | DeepOceanAtolls
            | DeepOceanTrench
            | DuneSea
            | GuanoIsland
            | IceSheet
            | IceSheetMountains
            | IceSheetOceanic
            | IceSheetOceanicMountains
            | IceSheetShieldVolcano
            | IceSheetTuyas
            | IceSheetVolcanicMountains
            | IceSheetVolcanicOceanicMountains
            | MudFlats
            | Ocean
            | OceanAtolls
            | OceanReef
            | OceanRidge
            | OldShieldVolcanoShore
            | RockyShores
            | SaltFlats
            | ShieldVolcanoShore
            | Shore
            | SubglacialLake
            | TidalFlats
    )
}

/// Whether a biome has TFC's `ocean_plants` (its sea grasses, seaweeds and salt marsh
/// plants): the biomes whose surface decoration lists them, which are the seas near land
/// (not the deep ocean), the shores, and the land biomes open to the sea.
///
/// * `biome`: The biome.
pub fn has_ocean_plants(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        CoastalDunes
            | Embayments
            | GlaciallyCarvedOceanicMountains
            | GlaciallyCarvedVolcanicOceanicMountains
            | GlaciatedOceanicMountains
            | GlaciatedVolcanicOceanicMountains
            | GuanoIsland
            | IceSheetOceanicMountains
            | IceSheetOceanicMountainsEdge
            | IceSheetShore
            | IceSheetVolcanicOceanicMountains
            | Ocean
            | OceanAtolls
            | OceanReef
            | OceanicMountainLake
            | OceanicMountains
            | OceanicVolcanicArc
            | OldShieldVolcanoShore
            | RockyShores
            | SaltMarsh
            | SeaStacks
            | SetbackCliffs
            | ShieldVolcanoShore
            | Shore
            | TerraceLower
            | TerraceUpper
            | TowerKarstBay
            | VolcanicIsland
            | VolcanicMountainIslands
            | VolcanicOceanicMountainLake
            | VolcanicOceanicMountains
    )
}

/// A chunk's flowers, ferns, shrubs, tall grasses and fresh water plants: each of TFC's
/// `land_plants` plant features that's ported, in its order ([`table::LAND_PATCHES`]).
/// See [`place_patches`].
///
/// * `out`: Where the plants go.
/// * `ground`: The ground around the chunk.
/// * `chunk`: Its position, in chunks.
/// * `forest`: Its forest type.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers, for features.
///
/// Returns how many plants it tried to place.
pub fn place_plants(
    out: &mut Placements,
    ground: &impl Ground,
    chunk: (i32, i32),
    forest: ForestType,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    place_patches(
        out,
        &table::LAND_PATCHES,
        ground,
        chunk,
        forest,
        climate,
        rng,
    )
}

/// A chunk's sea grasses, seaweeds and salt marsh plants: each of TFC's `ocean_plants`
/// plant features that's ported, in its order ([`table::OCEAN_PATCHES`]). See
/// [`place_patches`]. TFC runs these before its `land_plants`.
///
/// * `out`: Where the plants go.
/// * `ground`: The ground around the chunk.
/// * `chunk`: Its position, in chunks.
/// * `forest`: Its forest type.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers, for features.
///
/// Returns how many plants it tried to place.
pub fn place_ocean_plants(
    out: &mut Placements,
    ground: &impl Ground,
    chunk: (i32, i32),
    forest: ForestType,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    place_patches(
        out,
        &table::OCEAN_PATCHES,
        ground,
        chunk,
        forest,
        climate,
        rng,
    )
}

/// A chunk's plant patches from one of TFC's lists, in its order.
///
/// For each plant: a one in `rarity` chance; a random column, and the height above its
/// top (water included); then if the climate there (temperature cooled for that
/// height), the chunk's forest density and the height all suit the plant, a patch of
/// `tries` plants (thinned, for TFC's dynamic patches: see [`grass_tries`]), each up to
/// `spread` blocks away on x and z (see [`scatter`]).
///
/// TFC keeps a plant's growth stage (`age`) too, picked at random as it's placed (1 to
/// 3 for a tall land plant, always 0 for a tall water plant). It only changes how some
/// plants look (a flowerbed's flowers, a tall grass's height, a sea grass's), and the
/// engine picks that from the position instead, so it isn't kept, and no random number
/// is drawn for it.
///
/// * `out`: Where the plants go.
/// * `patches`: The plants, in TFC's order.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: Its position, in chunks.
/// * `forest`: Its forest type.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers, for features.
///
/// Returns how many plants it tried to place.
fn place_patches(
    out: &mut Placements,
    patches: &[PatchPlant],
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    forest: ForestType,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let (x0, z0) = (16 * chunk_x, 16 * chunk_z);
    let density = forest.stats().density;
    let mut tried = 0;
    for &plant in patches {
        let patch = plant.patch();
        if rng.below(patch.rarity) != 0 {
            continue;
        }
        let (lx, lz) = (rng.below(16) as i32, rng.below(16) as i32);
        let (x, z) = (x0 + lx, z0 + lz);
        let y = surface_with_water(ground, x, z);
        let column = climate.at(x, z);
        if !patch.fits(
            y,
            temperature_at(y, column.temperature),
            column.average_groundwater(),
            column.rain_variance,
            density,
        ) {
            continue;
        }
        let tries = if patch.dynamic_density {
            grass_tries(patch.tries, y, forest)
        } else {
            patch.tries
        };
        tried += scatter(
            out,
            Step::SurfaceDecoration,
            plant,
            (x, z),
            tries,
            ground,
            rng,
        );
    }
    tried
}

/// The plants around a clay disc (TFC's `clay_indicator`: each of its
/// `clay_indicators` patches in turn, at the disc's centre).
///
/// For each indicator plant whose climate suits the centre (temperature cooled for its
/// height, rainfall, rain variance), a patch of `tries` plants scattered around it, as
/// [`place_plants`] does, in TFC's soil disc step.
///
/// * `out`: Where the plants go.
/// * `ground`: The ground around the chunk.
/// * `centre`: The disc's centre: a column, and the first block above its ground or
///   water.
/// * `climate`: The chunk's climate.
/// * `rng`: The disc's random numbers, carrying on.
///
/// Returns how many plants it tried to place.
pub fn place_clay_indicators(
    out: &mut Placements,
    ground: &impl Ground,
    [x, y, z]: [i32; 3],
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let column = climate.at(x, z);
    let mut tried = 0;
    for plant in table::CLAY_INDICATOR_PATCHES {
        let patch = plant.patch();
        // TFC's climate filter only: no forest or height limits.
        if patch.climate.fits(
            temperature_at(y, column.temperature),
            column.average_groundwater(),
            column.rain_variance,
        ) {
            tried += scatter(
                out,
                Step::SoilDiscs,
                plant,
                (x, z),
                patch.tries,
                ground,
                rng,
            );
        }
    }
    tried
}

/// Whether the water under a floating plant at column `(x, z)` is shallow enough (TFC's
/// `ShallowWaterPlacement`): counting the water down from the first block above it, it
/// must end at least `least` blocks down and before `most`, and it's kept if a random
/// number from 0 to 1 is over `depth / most`, so the shallower the likelier.
///
/// TFC checks the plant would survive there first, so with no water at all under the
/// spot it stops before drawing a number; here too. Whether it's the right kind of water
/// is left to the condition, when the plant lands.
///
/// * `ground`: The ground around the chunk.
/// * `x`, `z`: The column, in blocks.
/// * `least`, `most`: The depths, in blocks.
/// * `rng`: Random numbers: one is drawn if the water ends deep enough.
fn shallow_enough(
    ground: &impl Ground,
    x: i32,
    z: i32,
    (least, most): (i32, i32),
    rng: &mut Rng,
) -> bool {
    let top = surface_with_water(ground, x, z);
    if !ground.water(x, top - 1, z) {
        return false;
    }
    for depth in 0..most {
        if !ground.water(x, top - 1 - depth, z) {
            return depth >= least && rng.next_f64() > depth as f64 / most as f64;
        }
    }
    false
}

/// A random patch of one plant around a column (Minecraft's `random_patch`): `tries`
/// plants, each at an offset `below(spread + 1) - below(spread + 1)` along x, then the
/// same for 1 along y (unused: each lands on its own column's ground), then along z.
///
/// A try that fails the checks that look past its column ([`PlantPatch::spot_fits`]:
/// the tide line, the terrain beside it), or for a floating plant, the depth of the
/// water ([`shallow_enough`]), is dropped here. The rest land on the ground of their
/// column (or on its water), if that's air or water they can grow in, on something they
/// can stand on (its [`Footing`]), with room for them (see [`PatchPlant::condition`]),
/// when the chunk they land in is finished.
///
/// * `out`: Where they go.
/// * `step`: The step they're placed in.
/// * `plant`: Which plant.
/// * `x`, `z`: The patch's centre.
/// * `tries`: How many to try.
/// * `ground`: The ground around the chunk.
/// * `rng`: Random numbers.
///
/// Returns how many it tried.
fn scatter(
    out: &mut Placements,
    step: Step,
    plant: PatchPlant,
    (x, z): (i32, i32),
    tries: u32,
    ground: &impl Ground,
    rng: &mut Rng,
) -> usize {
    let patch = plant.patch();
    for _ in 0..tries {
        let mut spread = |reach: u32| rng.below(reach + 1) as i32 - rng.below(reach + 1) as i32;
        let (dx, _dy, dz) = (spread(patch.spread), spread(1), spread(patch.spread));
        let (tx, tz) = (x + dx, z + dz);
        if !patch.spot_fits(ground, tx, tz) {
            continue;
        }
        if let Some(depths) = patch.shallow_water
            && !shallow_enough(ground, tx, tz, depths, rng)
        {
            continue;
        }
        out.push(
            step,
            Placement {
                pos: [tx, 0, tz],
                block: plant.block(),
                condition: plant.condition(),
            },
        );
    }
    tries as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        features::apply,
        fill::{MIN_Y, TerrainChunk},
        rock::Rock,
        surface::ColumnClimate,
    };

    /// Flat grass at y 63, everywhere: the chunk itself, and as far as the ground goes.
    fn meadow() -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::GRASS);
                chunk.set_height(x, z, 63);
            }
        }
        chunk
    }

    /// The ground for tests: chunk (0, 0) from its blocks, the same height everywhere
    /// past it, and the tide line at a fixed height.
    struct Field<'a> {
        chunk: &'a TerrainChunk,
        tide: f64,
    }

    impl<'a> Field<'a> {
        /// The ground of `chunk`, with the tide at sea level.
        fn new(chunk: &'a TerrainChunk) -> Self {
            Field {
                chunk,
                tide: SEA_LEVEL_Y as f64,
            }
        }

        fn inside(x: i32, z: i32) -> bool {
            (0..16).contains(&x) && (0..16).contains(&z)
        }
    }

    impl Ground for Field<'_> {
        fn height(&self, x: i32, z: i32) -> i32 {
            self.chunk
                .height(x.clamp(0, 15) as usize, z.clamp(0, 15) as usize)
        }
        fn solid(&self, x: i32, y: i32, z: i32) -> bool {
            match self.block(x, y, z) {
                Some(b) => !matches!(b, TerrainBlock::Air | TerrainBlock::Water(_)),
                None => y <= self.height(x, z),
            }
        }
        fn fluid(&self, x: i32, y: i32, z: i32) -> Option<Fluid> {
            match self.block(x, y, z) {
                Some(TerrainBlock::Water(fluid)) => Some(fluid),
                _ => None,
            }
        }
        fn block(&self, x: i32, y: i32, z: i32) -> Option<TerrainBlock> {
            Self::inside(x, z).then(|| self.chunk.get(x as usize, (y - MIN_Y) as usize, z as usize))
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Granite
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            self.tide
        }
    }

    fn climate(temperature: f32, rainfall: f32) -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature,
            rainfall,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        })
    }

    fn species_grown(temperature: f32, rainfall: f32, seed: u64) -> Vec<GrassSpecies> {
        let mut out = Placements::new(0, 0);
        let chunk = meadow();
        place_grasses(
            &mut out,
            &Field::new(&chunk),
            (0, 0),
            ForestType::Grassland,
            &climate(temperature, rainfall),
            &mut Rng::new(seed),
        );
        let mut found: Vec<GrassSpecies> = Vec::new();
        for p in out.step(Step::SurfaceDecoration) {
            assert_eq!(p.condition, Condition::OnSurfaceGrassSoil);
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

    /// Every placement `place_plants` makes over `seeds`, on the meadow.
    fn plant_placements(
        temperature: f32,
        rainfall: f32,
        forest: ForestType,
        seeds: std::ops::Range<u64>,
    ) -> Vec<Placement> {
        let chunk = meadow();
        let mut all = Vec::new();
        for seed in seeds {
            let mut out = Placements::new(0, 0);
            place_plants(
                &mut out,
                &Field::new(&chunk),
                (0, 0),
                forest,
                &climate(temperature, rainfall),
                &mut Rng::new(seed),
            );
            all.extend_from_slice(out.step(Step::SurfaceDecoration));
        }
        all
    }

    /// Which plants `place_plants` tries over `seeds`, each once, in the order found.
    fn plants_grown(
        temperature: f32,
        rainfall: f32,
        forest: ForestType,
        seeds: std::ops::Range<u64>,
    ) -> Vec<PatchPlant> {
        let mut found = Vec::new();
        for p in plant_placements(temperature, rainfall, forest, seeds) {
            let plant = match p.block {
                TerrainBlock::Plant(plant) => PatchPlant::Single(plant),
                TerrainBlock::TallPlant(plant, Half::Lower) => PatchPlant::Tall(plant),
                other => panic!("{other:?}"),
            };
            assert_eq!(p.condition, plant.condition());
            if !found.contains(&plant) {
                found.push(plant);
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
            tundra.contains(&PatchPlant::Single(Plant::Kinnikinnick)),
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
    fn tall_plants_grow_in_their_climate_as_their_lower_half() {
        // Roses: -0.4 to 17.6 °C, 150 to 300 mm, in light forest (savanna is density 1).
        let grown = plants_grown(10.0, 250.0, ForestType::SavannaDiverse, 0..400);
        assert!(
            grown.contains(&PatchPlant::Tall(TallPlant::Rose)),
            "{grown:?}"
        );
        let tall = plant_placements(10.0, 250.0, ForestType::SavannaDiverse, 0..400)
            .into_iter()
            .filter(|p| matches!(p.block, TerrainBlock::TallPlant(..)))
            .collect::<Vec<_>>();
        assert!(!tall.is_empty());
        for p in tall {
            let TerrainBlock::TallPlant(plant, half) = p.block else {
                unreachable!()
            };
            assert_eq!(half, Half::Lower, "the upper half goes in with it");
            if plant.holds().is_some() {
                // Water plants (cattails, marigolds...) have conditions of their own.
                continue;
            }
            assert!(matches!(
                p.condition,
                Condition::PlantOnSoil { tall: true, no_solid_neighbours }
                    if no_solid_neighbours == plant.patch().no_solid_neighbours
            ));
        }
    }

    #[test]
    fn dynamic_patches_thin_out_in_thick_forest() {
        // Switchgrass: 128 tries, cut to 8 in the thickest forest. Every try on the
        // open meadow lands, as nothing is solid beside it.
        let patch = TallPlant::Switchgrass.patch();
        assert!(patch.dynamic_density);
        assert_eq!(
            patch.tries, 128,
            "Minecraft's default: TFC's patch leaves it out"
        );
        let chunk = meadow();
        let count = |forest: ForestType| {
            let mut out = Placements::new(0, 0);
            scatter(
                &mut out,
                Step::SurfaceDecoration,
                PatchPlant::Tall(TallPlant::Switchgrass),
                (8, 8),
                grass_tries(patch.tries, 64, forest),
                &Field::new(&chunk),
                &mut Rng::new(1),
            )
        };
        assert_eq!(count(ForestType::Grassland), 128);
        assert_eq!(count(ForestType::PrimaryDiverse), 8);
    }

    #[test]
    fn some_plants_keep_off_the_beach() {
        // Dead bushes need to be at least a block above the tide line (TFC's
        // `intertidal`), so with the tide at 63.5 and the meadow's plants at 64, none
        // go in. With the tide at 62.9, 64 - 62.9 = 1.1, which truncates to 1: they do.
        let patch = Plant::DeadBush.patch();
        assert_eq!(patch.above_tide, Some(1));
        let chunk = meadow();
        let tried = |tide: f64| {
            let mut out = Placements::new(0, 0);
            scatter(
                &mut out,
                Step::SurfaceDecoration,
                PatchPlant::Single(Plant::DeadBush),
                (8, 8),
                patch.tries,
                &Field {
                    chunk: &chunk,
                    tide,
                },
                &mut Rng::new(1),
            );
            out.len()
        };
        assert_eq!(tried(63.5), 0);
        assert_eq!(tried(62.9), patch.tries as usize);
        assert_eq!(Plant::Allium.patch().above_tide, None);
    }

    #[test]
    fn plants_that_need_room_keep_away_from_cliffs() {
        // A wall of stone along x = 8, a block higher than the meadow. Heather (TFC's
        // `no_solid_neighbors`) never lands beside it, at x 7 or 9.
        let mut chunk = meadow();
        for z in 0..16 {
            chunk.set(8, (64 - MIN_Y) as usize, z, TerrainBlock::Stone);
            chunk.set_height(8, z, 64);
        }
        let patch = Plant::Heather.patch();
        assert!(patch.no_solid_neighbours);
        let mut out = Placements::new(0, 0);
        for seed in 0..50 {
            scatter(
                &mut out,
                Step::SurfaceDecoration,
                PatchPlant::Single(Plant::Heather),
                (8, 8),
                patch.tries,
                &Field::new(&chunk),
                &mut Rng::new(seed),
            );
        }
        let xs: Vec<i32> = out
            .step(Step::SurfaceDecoration)
            .iter()
            .map(|p| p.pos[0])
            .collect();
        assert!(!xs.is_empty());
        assert!(xs.iter().all(|&x| x != 7 && x != 9), "{xs:?}");
        assert!(xs.contains(&8), "on top of the wall is fine");
    }

    #[test]
    fn a_tall_plant_lands_with_both_halves() {
        let mut chunk = meadow();
        let mut out = Placements::new(0, 0);
        let rose = PatchPlant::Tall(TallPlant::Rose);
        out.push(
            Step::SurfaceDecoration,
            Placement {
                pos: [4, 0, 4],
                block: rose.block(),
                condition: rose.condition(),
            },
        );
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), 1);
        let at = |y: i32| chunk.get(4, (y - MIN_Y) as usize, 4);
        assert_eq!(
            at(64),
            TerrainBlock::TallPlant(TallPlant::Rose, Half::Lower)
        );
        assert_eq!(
            at(65),
            TerrainBlock::TallPlant(TallPlant::Rose, Half::Upper)
        );
    }

    #[test]
    fn the_table_is_sensible() {
        assert_eq!(Plant::ALL.len(), 77);
        assert_eq!(Plant::VEIN_INDICATORS, [Plant::BloodLily]);
        assert_eq!(Plant::LAND.len(), 64);
        assert_eq!(
            Plant::CLAY_INDICATORS.len(),
            5,
            "athyrium fern, canna, goldenrod, perovskia, water canna"
        );
        assert_eq!(Plant::OCEAN.len(), 7);
        assert_eq!(TallPlant::ALL.len(), 28);
        assert_eq!(TallPlant::CLAY_INDICATORS, [TallPlant::PampasGrass]);
        assert_eq!(
            TallPlant::OCEAN,
            [TallPlant::Cordgrass, TallPlant::SeaLavender]
        );
        assert_eq!(
            [
                &Plant::LAND[..],
                &Plant::CLAY_INDICATORS[..],
                &Plant::OCEAN[..],
                &Plant::VEIN_INDICATORS[..],
            ]
            .concat(),
            Plant::ALL
        );
        assert_eq!(
            [
                &TallPlant::LAND[..],
                &TallPlant::CLAY_INDICATORS[..],
                &TallPlant::OCEAN[..]
            ]
            .concat(),
            TallPlant::ALL
        );
        for (i, plant) in Plant::ALL.into_iter().enumerate() {
            assert_eq!(plant as usize, i);
        }
        for (i, plant) in TallPlant::ALL.into_iter().enumerate() {
            assert_eq!(plant as usize, i);
        }
        // Every plant in exactly one patch list, the two kinds in the order of their own.
        let singles: Vec<Plant> = table::LAND_PATCHES
            .iter()
            .chain(&table::CLAY_INDICATOR_PATCHES)
            .chain(&table::OCEAN_PATCHES)
            .filter_map(|p| match p {
                PatchPlant::Single(plant) => Some(*plant),
                PatchPlant::Tall(_) => None,
            })
            .collect();
        // Veins place their own.
        let patched = Plant::ALL.len() - Plant::VEIN_INDICATORS.len();
        assert_eq!(singles, Plant::ALL[..patched]);
        let talls: Vec<TallPlant> = table::LAND_PATCHES
            .iter()
            .chain(&table::CLAY_INDICATOR_PATCHES)
            .chain(&table::OCEAN_PATCHES)
            .filter_map(|p| match p {
                PatchPlant::Tall(plant) => Some(*plant),
                PatchPlant::Single(_) => None,
            })
            .collect();
        assert_eq!(talls, TallPlant::ALL);
        for plant in table::LAND_PATCHES
            .iter()
            .chain(&table::CLAY_INDICATOR_PATCHES)
            .chain(&table::OCEAN_PATCHES)
        {
            let p = plant.patch();
            assert!(p.rarity >= 1 && p.tries > 0 && p.spread > 0, "{plant:?}");
            assert!(
                p.climate.temperature.0 <= p.climate.temperature.1,
                "{plant:?}"
            );
        }
    }

    #[test]
    fn clay_indicators_suit_the_climate_at_the_disc() {
        let chunk = meadow();
        let grown = |temperature: f32, rainfall: f32| {
            let mut out = Placements::new(0, 0);
            place_clay_indicators(
                &mut out,
                &Field::new(&chunk),
                [8, SEA_LEVEL_Y, 8],
                &climate(temperature, rainfall),
                &mut Rng::new(3),
            );
            let mut plants: Vec<PatchPlant> = out
                .step(Step::SoilDiscs)
                .iter()
                .map(|p| match p.block {
                    TerrainBlock::Plant(plant) => PatchPlant::Single(plant),
                    TerrainBlock::TallPlant(plant, Half::Lower) => PatchPlant::Tall(plant),
                    other => panic!("{other:?}"),
                })
                .collect();
            plants.dedup();
            (plants, out.step(Step::SurfaceDecoration).len())
        };
        use PatchPlant::{Single, Tall};
        // Cool and wet: athyrium fern (pampas grass needs 8 °C). Hot and wet: canna and
        // pampas grass. Cold and dry: goldenrod and perovskia. Each a patch of 16, in the
        // soil disc step only.
        assert_eq!(grown(7.0, 300.0), (vec![Single(Plant::AthyriumFern)], 0));
        assert_eq!(
            grown(25.0, 300.0),
            (vec![Single(Plant::Canna), Tall(TallPlant::PampasGrass)], 0)
        );
        assert_eq!(
            grown(-6.0, 200.0),
            (vec![Single(Plant::Goldenrod), Single(Plant::Perovskia)], 0)
        );
        assert_eq!(grown(25.0, 100.0), (vec![Tall(TallPlant::PampasGrass)], 0));
    }

    #[test]
    fn clay_indicators_are_never_placed_on_their_own() {
        for p in plant_placements(10.0, 250.0, ForestType::Grassland, 0..200) {
            match p.block {
                TerrainBlock::Plant(plant) => {
                    assert!(!Plant::CLAY_INDICATORS.contains(&plant), "{plant:?}")
                }
                TerrainBlock::TallPlant(plant, _) => {
                    assert!(!TallPlant::CLAY_INDICATORS.contains(&plant), "{plant:?}")
                }
                _ => {}
            }
        }
        // Mild, as the indicators all are somewhere.
        let chunk = meadow();
        let mut out = Placements::new(0, 0);
        place_plants(
            &mut out,
            &Field::new(&chunk),
            (0, 0),
            ForestType::Grassland,
            &ChunkClimate::uniform(ColumnClimate::MILD),
            &mut Rng::new(7),
        );
        assert!(out.step(Step::SoilDiscs).is_empty());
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

    #[test]
    fn biomes_list_their_land_and_ocean_plants() {
        assert!(has_land_plants(Biome::Plains) && !has_ocean_plants(Biome::Plains));
        assert!(has_ocean_plants(Biome::Ocean) && !has_land_plants(Biome::Ocean));
        assert!(!has_ocean_plants(Biome::DeepOcean) && !has_land_plants(Biome::DeepOcean));
        assert!(has_ocean_plants(Biome::SaltMarsh) && has_land_plants(Biome::SaltMarsh));
        assert!(has_ocean_plants(Biome::Shore) && !has_land_plants(Biome::Shore));
        assert!(has_land_plants(Biome::River) && has_land_plants(Biome::Lake));
    }

    #[test]
    fn water_plants_hold_only_their_own_water() {
        let holds = |block: TerrainBlock| {
            Fluid::ALL
                .into_iter()
                .filter(|&f| block.can_hold(f))
                .collect::<Vec<_>>()
        };
        assert_eq!(holds(TerrainBlock::Plant(Plant::Milfoil)), [Fluid::Fresh]);
        assert_eq!(holds(TerrainBlock::Plant(Plant::Gutweed)), [Fluid::Salt]);
        assert_eq!(
            holds(TerrainBlock::Plant(Plant::Duckweed)),
            [],
            "floating plants hold none"
        );
        assert_eq!(holds(TerrainBlock::Plant(Plant::Allium)), []);
        for half in Half::ALL {
            assert_eq!(
                holds(TerrainBlock::TallPlant(TallPlant::Cattail, half)),
                [Fluid::Fresh]
            );
            assert_eq!(holds(TerrainBlock::TallPlant(TallPlant::Rose, half)), []);
        }
    }

    #[test]
    fn every_water_plant_grows_in_the_water_it_holds() {
        for plant in Plant::ALL {
            match plant.patch().footing {
                Footing::Underwater(water) => assert_eq!(plant.holds(), Some(water), "{plant:?}"),
                Footing::Emergent { .. } | Footing::SubmergedTall(_) => {
                    panic!("{plant:?} is one block")
                }
                _ => assert_eq!(plant.holds(), None, "{plant:?}"),
            }
        }
        for plant in TallPlant::ALL {
            match plant.patch().footing {
                Footing::Emergent { water, .. } | Footing::SubmergedTall(water) => {
                    assert_eq!(plant.holds(), Some(water), "{plant:?}")
                }
                Footing::Soil => assert_eq!(plant.holds(), None, "{plant:?}"),
                other => panic!("{plant:?} stands on {other:?}"),
            }
        }
        assert_eq!(
            TallPlant::Badderlocks.patch().footing,
            Footing::SubmergedTall(Fluid::Salt)
        );
    }

    /// Sand at y 50 under `depth` blocks of fresh water, everywhere.
    fn lake(depth: i32) -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (50 - MIN_Y) as usize, z, TerrainBlock::Sand);
                chunk.set_height(x, z, 50);
                for y in 51..=50 + depth {
                    chunk.set(
                        x,
                        (y - MIN_Y) as usize,
                        z,
                        TerrainBlock::Water(Fluid::Fresh),
                    );
                }
            }
        }
        chunk
    }

    #[test]
    fn floating_plants_keep_to_shallow_water() {
        // Red algae: the water must end 5 to 7 blocks down, kept with a chance of
        // 1 - depth / 8: a quarter of the time at 6.
        let kept = |depth: i32| {
            let chunk = lake(depth);
            let ground = Field::new(&chunk);
            let mut rng = Rng::new(9);
            (0..4000)
                .filter(|_| shallow_enough(&ground, 4, 4, (5, 8), &mut rng))
                .count()
        };
        assert_eq!(kept(0), 0, "no water");
        assert_eq!(kept(4), 0, "too shallow");
        assert_eq!(kept(8), 0, "too deep");
        let at_six = kept(6);
        assert!((850..1150).contains(&at_six), "{at_six}");
        assert!(kept(5) > at_six, "shallower is likelier");
    }

    #[test]
    fn ocean_plants_grow_in_the_sea_holding_it() {
        // Warm, wet, shallow sea: sand at 58, salt water up to 62.
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (58 - MIN_Y) as usize, z, TerrainBlock::Sand);
                chunk.set_height(x, z, 58);
                for y in 59..SEA_LEVEL_Y {
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::Water(Fluid::Salt));
                }
            }
        }
        let mut out = Placements::new(0, 0);
        for seed in 0..20 {
            place_ocean_plants(
                &mut out,
                &Field::new(&chunk),
                (0, 0),
                ForestType::Grassland,
                &climate(20.0, 300.0),
                &mut Rng::new(seed),
            );
        }
        assert!(out.step(Step::SurfaceDecoration).iter().all(|p| matches!(
            p.condition,
            Condition::Underwater { water: Fluid::Salt }
                | Condition::Emergent {
                    water: Fluid::Salt,
                    ..
                }
                | Condition::Floating { water: Fluid::Salt }
        )));
        assert!(crate::features::apply(&mut chunk, 0, 0, &[&out]) > 0);
        let grown: Vec<_> = chunk.waterlogged().collect();
        assert!(!grown.is_empty());
        for ([x, y, z], fluid) in grown {
            assert_eq!(fluid, Fluid::Salt);
            assert!(matches!(chunk.get(x, y, z), TerrainBlock::Plant(_)));
            assert_eq!(y as i32 + MIN_Y, 59, "on the sea bed");
        }
    }
}
