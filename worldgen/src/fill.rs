//! Stage 4: turns heights into blocks. For each column: the blended height, a surface
//! (what the top few blocks are made of, from the strongest biome), then stone below,
//! water up to sea level, and air above.
//!
//! A simple version of TFC's `ChunkHeightFiller` plus its surface builders, with shores,
//! rivers and the centred features (volcanoes) shaping each column's height. The
//! aquifers ([`crate::aquifer`]) say what the caves are filled with.
//!
//! **Coordinates.** Everything here uses TFC's world y: the world runs from [`MIN_Y`]
//! (-64) up to 319, and sea level is 63. The engine stores local y 0..384, so local y 0
//! is TFC y -64. Convert with `local_y as i32 + MIN_Y`.
//!
//! Which blocks make up the surface is decided in [`crate::surface`] and, on
//! volcanoes, [`crate::volcanic_surface`].

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, RwLock},
};

use crate::{
    aquifer::{self, Aquifers, Contents, surface_heights},
    bamboo::{Bamboo, BambooLeaves, has_bamboo, place_bamboo},
    berries::{berry_rng, place_berry_bushes},
    biome::Biome,
    biome_noise::SEA_LEVEL,
    blend::{
        BiomeWeights, BlendGroup, CHUNK_WIDTH, ChunkBlend, blend_chunk, blend_group,
        chunk_biome_area,
    },
    boulders::{has_boulders, place_boulders},
    carvers::Carvers,
    cave_vegetation::place_cave_vegetation,
    caves::{CarvingMask, CaveNoises, Filling, carve_noise_caves},
    cenotes::{Cenotes, has_cenotes},
    clinging::place_clinging_plants,
    coast::{has_ocean_decorations, has_shore_decorations, place_coast},
    coral::{has_reefs, place_atoll_reefs, place_reefs},
    crops::{crop_rng, place_crops},
    decoration::{Decorations, ThinSpike},
    direction::{Direction, Directions},
    dry_surface::DrySurfaces,
    erosion::erode,
    features::{Ground, Placement, Placements, Step, apply, neighbourhood, worldgen_replaceable},
    flow::Flow,
    fluid::Fluid,
    frost_surface::FrostSurfaces,
    fruit_trees::{fruit_rng, place_fruit_trees},
    geode::place_geode,
    groundwater::BaseGroundwater,
    height::BiomeHeights,
    hollow::{Hollow, Opened, Openness},
    hot_springs::place_hot_springs,
    ice_surface::{Built, IceSurfaces},
    karst_surface::KarstSurfaces,
    lakes::{has_lakes, lake_rng, place_lake},
    layer::{Layer, biome_stack, block_to_quart},
    litter::{StickShape, place_litter},
    loose_rocks::{place_cave_rocks, place_loose_rocks},
    placement::feature_rng,
    plants::{
        CreepingPlant, GrassHeight, GrassSpecies, Groundcover, Half, Kelp, KelpPart, Plant,
        RotatablePlant, TallPlant, has_land_plants, has_ocean_plants, place_clay_indicators,
        place_grasses, place_ocean_plants, place_plants,
    },
    region::RegionGenerator,
    ridge_features::{has_ridge_features, place_ridge_rivulets, place_vents},
    river_carve::{ChunkRivers, FLOWING_NORM_DIST_SQ, RiverInfo, RiverNoises},
    rng::Rng,
    rock::{Rock, RockForm},
    rock_layers::{ChunkRocks, RockNoises, RockPoint, rock_stack},
    sea_ice::SeaIce,
    shore::{Column, ShoreNoises, is_shore, sample_column, shore_blend},
    slope::{ChunkSlope, HEIGHT_SAMPLES},
    soil::{Kaolin, Soil, SoilBlock},
    soil_discs::{
        DISCS, MOLLISOL_FEATURE, POWDER_SNOW_FEATURE, disc_rng, has_ore_deposits, has_soil_discs,
        place_mollisol, place_ore_deposits, place_powder_snow, place_soil_disc,
    },
    soil_surface::{SoilContext, SoilState, SoilStates},
    springs::{
        GLACIAL_OCEANIC_SPRING, GLACIAL_SPRING, UNDERGROUND, has_glacial_oceanic_springs,
        has_glacial_springs, place_springs,
    },
    surface::{
        ChunkClimate, ColumnClimate, Surface, SurfaceContext, SurfaceNoises, coast, river_bed,
    },
    tidal_flats::{
        Flats, has_atolls, has_island_guano, has_tidal_flats, place_atoll_guano, place_island_guano,
    },
    trees::forest::{
        DEAD_FOREST_FEATURE, Forest, ForestType, MANGROVE_FOREST_FEATURE, forest_rng, forest_stack,
        has_dead_forest, has_forest, has_mangrove_forest, place_forest,
    },
    underground_lakes::{UndergroundLakes, has_underground_lakes},
    veins::Veins,
    volcanic_surface::{VolcanicContext, VolcanicSurfaces},
    volcano::{CentredFeatures, ChunkFeatures},
    wood::{Layers, Wood, WoodPart},
};

/// TFC's world y of the bottom of the world (local chunk y 0).
pub const MIN_Y: i32 = -64;
/// How many blocks tall the world is. Matches the engine's `CHUNK_Y`.
pub const WORLD_HEIGHT: usize = 384;
/// The highest y that's still in the world.
pub const MAX_Y: i32 = MIN_Y + WORLD_HEIGHT as i32 - 1;
/// Sea level, as Minecraft and TFC count it: the first y *above* the water. Water fills
/// every open cell below it, so the top layer of water is at `SEA_LEVEL_Y - 1` (62).
pub const SEA_LEVEL_Y: i32 = SEA_LEVEL as i32;

/// Mixed into the world seed for the surface features' random numbers.
const FEATURES_SALT: u64 = 0x6665_6174_7572_6573; // "features"

/// What worldgen puts in a cell. The engine maps these to its own block ids, so worldgen
/// never depends on the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TerrainBlock {
    Air,
    Stone,
    /// The local rock's sand (plain for now; per rock with rock layers).
    Sand,
    Gravel,
    /// Water filling the cell: the sea, rivers, lakes, flooded caves.
    Water(Fluid),
    /// Lava filling the cell: volcanoes' craters, fissures and springs (see
    /// [`crate::volcanic_features`]). Not a [`Fluid`]: nothing can share a cell with it.
    Lava,
    Snow,
    /// Ice, plain or packed.
    Ice,
    /// The frozen top of the sea (TFC's `sea_ice`: see [`crate::sea_ice`]).
    SeaIce,
    // Beach sands, by colour, and the sandstone under them.
    YellowSand,
    RedSand,
    BrownSand,
    WhiteSand,
    PinkSand,
    BlackSand,
    GreenSand,
    YellowSandstone,
    RedSandstone,
    BrownSandstone,
    WhiteSandstone,
    PinkSandstone,
    BlackSandstone,
    GreenSandstone,
    /// Mud dried hard: dry marshes and mud flats (TFC's hardened clay).
    DryMud,
    /// Salt crust on salt flats (TFC's halite).
    SaltedEarth,
    /// Peat: dark, waterlogged plant matter, in discs in hot wet ground (TFC's
    /// `peat_disc`). Not a soil: no plant but grass grows on it.
    Peat,
    /// Peat with grass on top.
    PeatGrass,
    /// Kaolin clay (see [`crate::veins`]).
    Kaolin(Kaolin),
    /// Powder snow: loose snow in drifts, in the coldest places (TFC's `powder_snow`
    /// feature, Minecraft's block). In Minecraft you sink into it; here it's a block like
    /// any other.
    PowderSnow,
    /// Coal, in seams underground. Not in any one rock, so it's its own block.
    BituminousCoal,
    /// Softer, browner coal, in shallower seams.
    Lignite,
    /// Thin spikes of calcite hanging from cave ceilings.
    Calcite(ThinSpike),
    /// Icicles hanging from ceilings and overhangs in cold places.
    Icicle(ThinSpike),
    /// One of the 21 rocks, in one of its forms (raw stone, gravel, an ore...).
    Rock(Rock, RockForm),
    /// Part of a tree: a log, bark, leaves, or a twig on the ground.
    Wood(Wood, WoodPart),
    /// A drift of a tree's fallen leaves on the ground, some layers deep.
    FallenLeaves(Wood, Layers),
    /// Part of a krummholz: a stunted, shrubby tree near its species' cold limit, a
    /// column of these 1 to 4 blocks tall (TFC's `tfc:plant/<wood>_krummholz`, a
    /// `KrummholzBlock`; see [`crate::trees::forest`]). The flag is TFC's `tip`: the top
    /// block, which is drawn smaller.
    Krummholz(Wood, bool),
    /// A tangle of a tree's roots, where they grow through water or air (TFC's
    /// `tree_roots`, `TreeRootsBlock`): what a mangrove's roots become wherever there's
    /// no soil to root into. Holds fresh or salt water.
    TreeRoots,
    /// A stick lying on the forest floor, in one of four shapes.
    Stick(StickShape),
    /// A pinecone on the floor of a cold forest.
    Pinecone,
    /// A tuft of one of TFC's short grasses, at one of four heights.
    ShortGrass(GrassSpecies, GrassHeight),
    /// A flower, fern or shrub (see [`crate::plants::place_plants`]).
    Plant(Plant),
    /// One half of a two-block-tall plant: a tall grass, fern, flower or shrub (TFC's
    /// `TFCTallGrassBlock`, with its `part` property). Placed both halves at once.
    TallPlant(TallPlant, Half),
    /// A wild crop (TFC's `tfc:wild_crop/<crop>`: see [`crate::crops`]): a crop one block
    /// tall is its [`Half::Lower`]; a tall one is both halves (its `part`, bottom and top).
    /// Whether it's ripe goes by the month, so isn't kept.
    Crop(crate::crops::Crop, Half),
    /// A berry bush at a stage, 0 to 2 (TFC's `tfc:plant/<bush>_bush` with its `stage`:
    /// how big it's drawn; see [`crate::berries`]). Its lifecycle goes by the month, so
    /// isn't kept; a cranberry holds the fresh water it's in.
    BerryBush(crate::berries::BerryBush, u8),
    /// A spreading bush's cane, beside the bush (TFC's `<bush>_bush_cane`), facing away
    /// from it (`facing`: one of the four flat directions).
    Cane(crate::berries::BerryBush, crate::direction::Direction),
    /// A fruit tree's branch (TFC's `<tree>_branch`, or its growing branch, drawn the
    /// same; see [`crate::fruit_trees`]), with the neighbours it joins: other branches, and
    /// the soil under its trunk.
    FruitBranch(crate::fruit_trees::FruitTree, crate::direction::Directions),
    /// A fruit tree's leaves (`<tree>_leaves`). Their lifecycle goes by the month.
    FruitLeaves(crate::fruit_trees::FruitTree),
    /// One block of a banana plant (`banana_plant`) at a stage: 0 and 1 its trunk, 2 its
    /// leafy top. Its lifecycle goes by the month.
    Banana(u8),
    /// A small piece of a metal's ore lying on the ground or a cave floor, near a vein
    /// of it (TFC's vein indicators, `tfc:ore/small_<metal>`: see [`crate::veins`]).
    SmallOre(crate::ore::Metal),
    /// Dirt, grass, coarse dirt, clay or clay grass, of one of TFC's soils (its
    /// `tfc:<block>/<soil>`: see [`crate::soil`]).
    Soil(SoilBlock, Soil),
    /// Part of a column of kelp in the sea (see [`crate::coast`]).
    Kelp(Kelp, KelpPart),
    /// Part of a column plant: a vine hanging down, or a tree fern, cycad or arundo
    /// growing up (see [`crate::vines`]).
    ColumnPlant(crate::plants::ColumnPlant, KelpPart),
    /// Jungle vines clinging to the sides of their cell that they say (TFC's
    /// `jungle_vines`, a `VineBlock`: see [`crate::vines`]).
    Vines(Directions),
    /// Part of a saguaro's stem, joined to the sides it says (TFC's `saguaro_plant` and
    /// `saguaro`: see [`crate::saguaro`]).
    Saguaro(Directions),
    /// A saguaro's fruit, on top of a stem (TFC's `saguaro_fruit`).
    SaguaroFruit,
    /// A block of a stalk of bamboo, and the leaves on it (Minecraft's `bamboo` and TFC's
    /// `golden_bamboo`: see [`crate::bamboo`]).
    Bamboo(Bamboo, BambooLeaves),
    /// A vent of hot water on an ocean ridge (TFC's `hydrothermal_vent`: see
    /// [`crate::ridge_features`]).
    HydrothermalVent,
    /// A shell, seaweed, driftwood or guano lying on a beach or the sea floor (see
    /// [`crate::coast`]).
    Groundcover(Groundcover),
    /// An ocean plant clinging to the faces of its cell that it says (TFC's creeping
    /// ocean plants: see [`crate::clinging`]).
    Creeping(CreepingPlant, Directions),
    /// An ocean plant facing a way, attached to the block behind it (TFC's rotatable
    /// ocean plants: see [`crate::clinging`]).
    Rotatable(RotatablePlant, Direction),
    /// Part of a giant kelp's stem, joining the neighbours it says (TFC's
    /// `giant_kelp_plant`, a `KelpTreeBlock`: see [`crate::giant_kelp`]).
    GiantKelp(Directions),
    /// The flower at the end of a giant kelp's stem, facing a way, at an age from 0 to
    /// 5 (TFC's `giant_kelp_flower`; 5 is dead).
    GiantKelpFlower(Direction, u8),
    /// A coral block: what reefs are built of (Minecraft's `<colour>_coral_block`, which
    /// TFC uses with its own textures: see [`crate::coral`]). Solid.
    CoralBlock(crate::plants::Coral),
    /// A living coral plant, fan or wall fan, holding salt water (TFC's
    /// `tfc:coral/<colour>_coral` and its fans: see [`crate::coral`]).
    Coral(crate::plants::Coral, crate::coral::CoralForm),
}

impl TerrainBlock {
    /// Entisol grass: the soil surfaces start from, before the climate picks theirs.
    pub const GRASS: TerrainBlock = TerrainBlock::Soil(SoilBlock::Grass, Soil::Entisol);
    /// Entisol dirt, likewise.
    pub const DIRT: TerrainBlock = TerrainBlock::Soil(SoilBlock::Dirt, Soil::Entisol);
    /// Entisol mud, likewise: TFC's climate-sensitive `MUD` state (marshes and wet flats).
    /// The sea floor's mud is always fluvisol ([`TerrainBlock::OCEAN_MUD`]) and isn't
    /// swapped.
    pub const MUD: TerrainBlock = TerrainBlock::Soil(SoilBlock::Mud, Soil::Entisol);
    /// Fluvisol mud: TFC's `OCEAN_MUD` state, the same whatever the climate.
    pub const OCEAN_MUD: TerrainBlock = TerrainBlock::Soil(SoilBlock::Mud, Soil::Fluvisol);

    /// Whether the cell is water, of any kind.
    pub fn is_water(self) -> bool {
        matches!(self, TerrainBlock::Water(_))
    }

    /// Whether the block can share its cell with this water (TFC's `IFluidLoggable`
    /// blocks, and which fluids their `FluidProperty` lists): small ore pieces (TFC's
    /// `GroundcoverBlock`, whose property is `TFCBlockStateProperties.WATER`: fresh or
    /// salt water, not spring water), and the other groundcover (shells, seaweed,
    /// driftwood, guano, sticks); water plants, each only its own kind of water
    /// ([`Plant::holds`]); and kelp, the ocean plants on rock and living corals, only
    /// salt water.
    ///
    /// * `fluid`: The water.
    pub fn can_hold(self, fluid: Fluid) -> bool {
        match self {
            // TFC's groundcover blocks (`GroundcoverBlock.FLUID`, its `WATER` property).
            TerrainBlock::SmallOre(_)
            | TerrainBlock::Groundcover(_)
            | TerrainBlock::Stick(_)
            // Tree roots too (`TreeRootsBlock.FLUID`, the same property).
            | TerrainBlock::TreeRoots
            // And cave spikes, of rock and calcite.
            | TerrainBlock::Rock(_, RockForm::Spike(_))
            | TerrainBlock::Calcite(_) => matches!(fluid, Fluid::Fresh | Fluid::Salt),
            // TFC's `SALT_WATER` property: and they can't live without it.
            TerrainBlock::Kelp(..)
            | TerrainBlock::Rotatable(..)
            | TerrainBlock::GiantKelp(_)
            | TerrainBlock::GiantKelpFlower(..)
            | TerrainBlock::Coral(..) => fluid == Fluid::Salt,
            // The creeping plants on land hold none.
            TerrainBlock::Creeping(plant, _) => !plant.on_land() && fluid == Fluid::Salt,
            TerrainBlock::Plant(plant) => plant.holds() == Some(fluid),
            TerrainBlock::TallPlant(plant, _) => plant.holds() == Some(fluid),
            // Rice: TFC's `FloodedWildCropBlock`, with the `FRESH_WATER` property.
            TerrainBlock::Crop(crop, _) => {
                crop.kind() == crate::crops::CropKind::Flooded && fluid == Fluid::Fresh
            }
            // The cranberry: TFC's `WaterloggedBerryBushBlock`, with `FRESH_WATER`.
            TerrainBlock::BerryBush(bush, _) => {
                bush.kind() == crate::berries::BushKind::Waterlogged && fluid == Fluid::Fresh
            }
            _ => false,
        }
    }

    /// For the lower half of a tall plant, its upper half: what goes in the cell above
    /// when it's placed (TFC's `TFCTallGrassBlock.placeTwoHalves`). `None` for anything
    /// else, the upper half included.
    pub fn upper_half(self) -> Option<TerrainBlock> {
        match self {
            TerrainBlock::TallPlant(plant, Half::Lower) => {
                Some(TerrainBlock::TallPlant(plant, Half::Upper))
            }
            TerrainBlock::Crop(crop, Half::Lower)
                if crop.kind() == crate::crops::CropKind::Tall =>
            {
                Some(TerrainBlock::Crop(crop, Half::Upper))
            }
            _ => None,
        }
    }
}

/// The water a column's open cells fill with: salt or fresh (TFC's
/// `ChunkBaseBlockSource.useAccurateBiome`, as `ChunkNoiseFiller.updateLocalCaches` calls
/// it).
///
/// 1. The column counts as a river (TFC's `RIVER` biome) if it's no more than a block
///    above sea level, close to a river (its normalised squared distance below 1.1),
///    and its biome has rivers ([`Biome::has_rivers`]).
/// 2. It's salt if it's by the sea: not a river, at or below sea level, with ocean
///    biomes ([`BlendGroup::Ocean`]) making up at least 0.05 of its weight (TFC's
///    `forceCoastalSaltWater`, so pools by the sea aren't fresh).
/// 3. Otherwise it's salt only if a salty biome ([`Biome::is_salty`]) is in the blend at
///    all, and either the column's biome is salty, or that biome has no more than half
///    the weight and isn't a river. (TFC's guard against rings of fresh water where land
///    meets the sea, while keeping rivers fresh. A river's weight counts as 0.5, as
///    TFC's `getOrDefault` gives, since no blend has the river biome in it.)
///
/// Where a river flows, the fresh water near the top becomes river water: see
/// [`ColumnWater`].
///
/// * `weights`: The column's biome weights.
/// * `column`: Its height (after rivers) and biome.
/// * `river`: The nearest river, if one is close enough to matter.
pub fn water_at(weights: &BiomeWeights, column: &Column, river: Option<&RiverInfo>) -> Fluid {
    let sea_level = SEA_LEVEL_Y as f64;
    let biome = if in_river(column, river) {
        Biome::River
    } else {
        column.biome
    };
    let weight = weights
        .iter()
        .find(|&(b, _)| b == biome)
        .map_or(0.5, |(_, w)| w);
    let ocean_weight: f64 = weights
        .iter()
        .filter(|&(b, _)| blend_group(b) == BlendGroup::Ocean)
        .map(|(_, w)| w)
        .sum();
    let could_be_salty = weights.iter().any(|(b, _)| b.is_salty());
    let by_the_sea = biome != Biome::River && column.height <= sea_level && ocean_weight >= 0.05;
    let salt = by_the_sea
        || (could_be_salty && (biome.is_salty() || (weight <= 0.5 && biome != Biome::River)));
    if salt { Fluid::Salt } else { Fluid::Fresh }
}

/// Whether a column is in a river or on its banks: where TFC's chunk generator puts its river
/// biome in place of the column's own.
///
/// * `column`: Its height (after rivers) and biome.
/// * `river`: The nearest river, if one is close enough to matter.
fn in_river(column: &Column, river: Option<&RiverInfo>) -> bool {
    column.height <= f64::from(SEA_LEVEL_Y) + 1.0
        && river.is_some_and(|info| info.norm_dist_sq() < 1.1)
        && column.biome.has_rivers()
}

/// A column's water ([`ColumnWater`]): salt or fresh ([`water_at`]), and the river's
/// flow over it, if its biome has rivers (TFC's `localBiome.hasRivers()`).
///
/// * `weights`: The column's biome weights.
/// * `column`: Its height (after rivers) and biome.
/// * `rivers`: The rivers near its chunk.
/// * `river`: The nearest river, if one is close enough to matter.
/// * `x`, `z`: The column, in blocks.
fn column_water(
    weights: &BiomeWeights,
    column: &Column,
    rivers: &ChunkRivers,
    river: Option<&RiverInfo>,
    x: i32,
    z: i32,
) -> ColumnWater {
    let fluid = water_at(weights, column, river);
    // The flow takes a while to work out, so only where it can matter: over ground under the
    // sea, and near a river's middle, where it may run in a tunnel. (The flow reaches a
    // sample's spacing further than the river's own: see `flow_at`.)
    let open_water = (column.height.floor() as i32) < SEA_LEVEL_Y - 1;
    let by_river = river.is_some_and(|info| {
        info.dist_sq.sqrt() < (info.width_sq * FLOWING_NORM_DIST_SQ).sqrt() + 8.0
    });
    let flow = if (open_water || by_river) && column.biome.has_rivers() && fluid == Fluid::Fresh {
        rivers.flow_at(x, z)
    } else {
        Flow::None
    };
    ColumnWater {
        flow,
        ..ColumnWater::still(fluid)
    }
}

/// How far under sea level river water reaches below a column's ground (TFC's
/// `seaLevel - 4`, for rivers running through caves): see [`ColumnWater::at`].
pub const RIVER_WATER_DEPTH: i32 = 4;

/// The water filling a column's open cells below sea level: salt or fresh
/// ([`water_at`]), and, where a river flows, which way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnWater {
    /// Salt or fresh.
    pub fluid: Fluid,
    /// Which way the river flows over the column ([`ChunkRivers::flow_at`]), or none.
    pub flow: Flow,
    /// The first y above the water: sea level, except in a volcano's crater lake
    /// ([`crate::volcanic_surface`]).
    pub level: i32,
    /// Whether the top layer is fresh, over salt: the lagoon of an unbroken atoll.
    pub lagoon: bool,
}

impl ColumnWater {
    /// The water a column's cells fill with up to the sea, where no river flows.
    ///
    /// * `fluid`: Salt or fresh.
    pub fn still(fluid: Fluid) -> Self {
        ColumnWater {
            fluid,
            flow: Flow::None,
            level: SEA_LEVEL_Y,
            lagoon: false,
        }
    }

    /// The water in a cell over the ground, if it's under the water's level.
    ///
    /// * `y`: The cell's world y: above `height`.
    /// * `height`: The column's top solid block.
    ///
    /// Returns its kind, or `None` for air.
    pub fn over(self, y: i32, height: i32) -> Option<Fluid> {
        (y < self.level).then(|| self.at(y, height))
    }

    /// The water at world y `y` (TFC's `ChunkNoiseFiller.fillColumn`): river water
    /// flowing its way if the column's water is fresh, it flows, and `y` is at or above
    /// the lower of the ground and [`RIVER_WATER_DEPTH`] under sea level; else the
    /// column's water. All the open water over the ground passes that; the depth only
    /// matters for water under the ground, in caves the aquifers fill to sea level. A river's still fresh water is at its sides, where the flow blends away
    /// to none.
    ///
    /// * `y`: The cell's world y, below sea level.
    /// * `height`: The column's top solid block.
    pub fn at(self, y: i32, height: i32) -> Fluid {
        if self.lagoon && y == self.level - 1 {
            return Fluid::Fresh;
        }
        let flowing = self.fluid == Fluid::Fresh
            && self.flow != Flow::None
            && y >= (SEA_LEVEL_Y - RIVER_WATER_DEPTH).min(height);
        if flowing {
            Fluid::River(self.flow)
        } else {
            self.fluid
        }
    }
}

/// The block at world y `y`, in a column whose top solid block is at `height`.
///
/// - Above the ground (`y > height`): `water` below [`SEA_LEVEL_Y`] (so up to 62),
///   `Air` from there up.
/// - At the ground (`y == height`): `surface.top`.
/// - The next `surface.depth - 1` blocks down: `surface.under`.
/// - The next `surface.subsoil_depth` blocks: `surface.subsoil`.
/// - Below that: `Stone`, a stand-in that `generate` swaps for the rock layers' rock.
///
/// For example, with `height = 70` and grass on dirt to depth 4 with 2 of gravel under
/// it: 70 is grass, 67 to 69 are dirt, 65 and 66 are gravel, and 64 and below are stone.
///
/// * `y`: The block's world y.
/// * `height`: The column's top solid block.
/// * `surface`: What the top few blocks are made of.
/// * `water`: The water this cell holds if it's open below sea level
///   ([`ColumnWater::at`]).
pub fn block_at(y: i32, height: i32, surface: Surface, water: Fluid) -> TerrainBlock {
    if y > height {
        if y < SEA_LEVEL_Y {
            TerrainBlock::Water(water)
        } else {
            TerrainBlock::Air
        }
    } else if y == height {
        surface.top
    } else if y > height - surface.depth {
        surface.under
    } else if y > height - surface.total_depth() {
        surface.subsoil
    } else {
        TerrainBlock::Stone
    }
}

/// Swaps grass, dirt and (on ordinary land) gravel from the surface rules for the block
/// TFC's climate-sensitive soil states give there ([`crate::soil_surface`]): entisol
/// [`TerrainBlock::GRASS`] is the top state, [`TerrainBlock::DIRT`] the mid state,
/// [`TerrainBlock::MUD`] the mud state, and `Gravel` the under state if `surface.soil`
/// is set. Anything else is returned as it is.
///
/// * `block`: The block from [`block_at`].
/// * `surface`: The column's surface.
/// * `states`: The soil states.
/// * `pos`: The block, in blocks (TFC y).
/// * `climate`: The column's climate.
pub fn climate_soil(
    block: TerrainBlock,
    surface: &Surface,
    states: &SoilStates,
    pos: [i32; 3],
    climate: ColumnClimate,
) -> TerrainBlock {
    let state = match block {
        TerrainBlock::GRASS => SoilState::Top,
        TerrainBlock::DIRT => SoilState::Mid,
        TerrainBlock::MUD => SoilState::Mud,
        TerrainBlock::Gravel if surface.soil => SoilState::Under,
        _ => return block,
    };
    states.block_or(state, surface.dry, &soil_context(pos, climate))
}

/// What the soil states need to know about a block.
///
/// * `pos`: The block, in blocks (TFC y).
/// * `climate`: The column's climate.
fn soil_context(pos: [i32; 3], climate: ColumnClimate) -> SoilContext {
    SoilContext {
        pos,
        temperature: climate.temperature,
        groundwater: climate.groundwater(),
        base_groundwater: climate.base_groundwater,
        rain_variance: climate.rain_variance,
    }
}

/// Swaps the surface rules' stand-ins for the local rock's own blocks: `Stone` for its
/// raw stone, `Gravel` for its gravel and `Sand` for its sand. Anything else is returned
/// as it is.
///
/// `rock` is only called for a stand-in, since looking up the rock costs more than
/// checking the block.
///
/// * `block`: The block from [`block_at`].
/// * `rock`: Gives the rock at this block.
pub fn local_rock(block: TerrainBlock, rock: impl FnOnce() -> Rock) -> TerrainBlock {
    match block {
        TerrainBlock::Stone => TerrainBlock::Rock(rock(), RockForm::Raw),
        TerrainBlock::Gravel => TerrainBlock::Rock(rock(), RockForm::Gravel),
        TerrainBlock::Sand => rock().sand(),
        other => other,
    }
}

/// One chunk's worth of terrain: `CHUNK_WIDTH x WORLD_HEIGHT x CHUNK_WIDTH` blocks, plus
/// each column's surface height and climate, and the ore indicators its veins asked for.
///
/// Blocks are laid out like the engine's `Chunk`: x fastest, then y, then z. So copying
/// into an engine chunk walks both in order.
#[derive(Clone)]
pub struct TerrainChunk {
    blocks: Vec<TerrainBlock>,
    heights: Vec<i32>,
    climates: Vec<ColumnClimate>,
    /// The cells holding water as well as their block (waterlogged: see
    /// [`TerrainBlock::can_hold`]), as (index, fluid), sorted by index. Sparse, like the
    /// engine's `Chunk`: most chunks have none.
    waterlogged: Vec<(u32, Fluid)>,
    /// The small ore pieces this chunk's veins want scattered around them. They can land
    /// in the next chunk over and depend on its ground, so they aren't placed with the
    /// veins: [`ChunkGenerator::features`] hands them on as placements.
    indicators: Vec<Placement>,
    /// The chunk's base groundwater ([`crate::groundwater`]), kept for its features.
    base_groundwater: BaseGroundwater,
    /// The cells whose water or lava should start flowing once the chunk is loaded, by index
    /// ([`TerrainChunk::wake_fluid`]).
    waking: Vec<u32>,
    /// Which of its blocks the caves carved (Minecraft's `CarvingMask`), kept for the
    /// features that start in caves ([`crate::placement::Modifier::CarvingMask`]).
    carved: CarvingMask,
}

impl TerrainChunk {
    /// A chunk of all `Air`, with every height at [`MIN_Y`] and a mild climate
    /// ([`ColumnClimate::MILD`]) everywhere.
    pub fn new() -> Self {
        let w = CHUNK_WIDTH as usize;
        Self {
            blocks: vec![TerrainBlock::Air; w * WORLD_HEIGHT * w],
            heights: vec![MIN_Y; w * w],
            climates: vec![ColumnClimate::MILD; w * w],
            base_groundwater: BaseGroundwater::NONE,
            waterlogged: Vec::new(),
            indicators: Vec::new(),
            waking: Vec::new(),
            carved: CarvingMask::new(),
        }
    }

    /// Asks for a cell's water or lava to flow once the chunk is loaded (TFC schedules a tick
    /// of the fluid there). The rest of a chunk's water and lava keeps still, as TFC's does,
    /// until something next to it changes.
    ///
    /// * `x`, `y`, `z`: The local position.
    pub fn wake_fluid(&mut self, x: usize, y: usize, z: usize) {
        self.waking.push(Self::index(x, y, z) as u32);
    }

    /// The cells to start flowing once the chunk is loaded, as local positions, in the order
    /// they were asked for. Those that no longer hold water or lava are left out, and so are
    /// those with nowhere to go: shut in below and on every side. A cell on the chunk's edge
    /// counts as open that way.
    pub fn waking_fluids(&self) -> impl Iterator<Item = [usize; 3]> + '_ {
        let w = CHUNK_WIDTH as usize;
        self.waking
            .iter()
            .map(move |&i| {
                let i = i as usize;
                [i % w, (i / w) % WORLD_HEIGHT, i / (w * WORLD_HEIGHT)]
            })
            .filter(|&[x, y, z]| {
                let fluid = matches!(
                    self.get(x, y, z),
                    TerrainBlock::Water(_) | TerrainBlock::Lava
                );
                fluid && self.open_beside(x, y, z, true)
            })
    }

    /// Whether there's an open cell (air, or a plant that gives way) under a cell or beside it.
    ///
    /// * `x`, `y`, `z`: The local position.
    /// * `outside`: What to take the cells past the chunk's edge for.
    fn open_beside(&self, x: usize, y: usize, z: usize, outside: bool) -> bool {
        let w = CHUNK_WIDTH as usize;
        let open = |x: usize, y: usize, z: usize| {
            if x < w && z < w {
                worldgen_replaceable(self.get(x, y, z))
            } else {
                outside
            }
        };
        // One before 0 wraps round to past the edge.
        (y > 0 && open(x, y - 1, z))
            || open(x.wrapping_sub(1), y, z)
            || open(x + 1, y, z)
            || open(x, y, z.wrapping_sub(1))
            || open(x, y, z + 1)
    }

    /// Which of the chunk's blocks the caves carved.
    pub fn carved(&self) -> &CarvingMask {
        &self.carved
    }

    /// Sets which of the chunk's blocks the caves carved.
    ///
    /// * `mask`: The carved blocks.
    pub fn set_carved(&mut self, mask: CarvingMask) {
        self.carved = mask;
    }

    fn index(x: usize, y: usize, z: usize) -> usize {
        let w = CHUNK_WIDTH as usize;
        x + w * (y + WORLD_HEIGHT * z)
    }

    /// The block at a local position (`y` is local, 0 to 383). Panics outside the chunk.
    pub fn get(&self, x: usize, y: usize, z: usize) -> TerrainBlock {
        self.blocks[Self::index(x, y, z)]
    }

    /// Sets the block at a local position, and takes away any water the cell held
    /// alongside its old block. Panics outside the chunk.
    pub fn set(&mut self, x: usize, y: usize, z: usize, block: TerrainBlock) {
        let i = Self::index(x, y, z);
        self.blocks[i] = block;
        // Checked first so the usual chunk, with nothing waterlogged, never searches.
        if !self.waterlogged.is_empty()
            && let Ok(at) = self.find_waterlogged(i)
        {
            self.waterlogged.remove(at);
        }
    }

    /// Sets a block holding water (waterlogged). Panics outside the chunk, or if the
    /// block can't hold that water ([`TerrainBlock::can_hold`]).
    ///
    /// * `x`, `y`, `z`: The local position.
    /// * `block`: The block.
    /// * `fluid`: The water it holds.
    pub fn set_waterlogged(
        &mut self,
        x: usize,
        y: usize,
        z: usize,
        block: TerrainBlock,
        fluid: Fluid,
    ) {
        assert!(block.can_hold(fluid), "{block:?} can't hold {fluid:?}");
        self.set(x, y, z, block);
        let i = Self::index(x, y, z);
        let at = self
            .find_waterlogged(i)
            .expect_err("set took the cell's water away");
        self.waterlogged.insert(at, (i as u32, fluid));
    }

    /// Where a cell is in `waterlogged`: `Ok(position)` if it's there, or
    /// `Err(position)` where it would go.
    fn find_waterlogged(&self, i: usize) -> Result<usize, usize> {
        self.waterlogged
            .binary_search_by_key(&(i as u32), |&(index, _)| index)
    }

    /// The water in a cell: plain water, or water its block holds. `None` if neither.
    /// Panics outside the chunk.
    pub fn fluid(&self, x: usize, y: usize, z: usize) -> Option<Fluid> {
        let i = Self::index(x, y, z);
        match self.blocks[i] {
            TerrainBlock::Water(fluid) => Some(fluid),
            _ if self.waterlogged.is_empty() => None,
            _ => self
                .find_waterlogged(i)
                .ok()
                .map(|at| self.waterlogged[at].1),
        }
    }

    /// Every cell holding water as well as its block, as its local position (`y`
    /// local, 0 to 383) and the water, in index order. Plain water isn't included.
    pub fn waterlogged(&self) -> impl Iterator<Item = ([usize; 3], Fluid)> + '_ {
        let w = CHUNK_WIDTH as usize;
        self.waterlogged.iter().map(move |&(i, fluid)| {
            let i = i as usize;
            (
                [i % w, (i / w) % WORLD_HEIGHT, i / (w * WORLD_HEIGHT)],
                fluid,
            )
        })
    }

    /// The world y (TFC) of a column's top solid block.
    pub fn height(&self, x: usize, z: usize) -> i32 {
        self.heights[x + CHUNK_WIDTH as usize * z]
    }

    /// Sets a column's height.
    pub fn set_height(&mut self, x: usize, z: usize, height: i32) {
        self.heights[x + CHUNK_WIDTH as usize * z] = height;
    }

    /// A column's climate: what grows there, and what colour grass and leaves are.
    pub fn climate(&self, x: usize, z: usize) -> ColumnClimate {
        self.climates[x + CHUNK_WIDTH as usize * z]
    }

    /// Sets a column's climate.
    pub fn set_climate(&mut self, x: usize, z: usize, climate: ColumnClimate) {
        self.climates[x + CHUNK_WIDTH as usize * z] = climate;
    }

    /// The chunk's base groundwater: what big rivers add to its columns' rainfall
    /// ([`crate::groundwater`]). Each column's climate has its share already.
    pub fn base_groundwater(&self) -> BaseGroundwater {
        self.base_groundwater
    }

    /// Sets the chunk's base groundwater. (Its columns' climates aren't changed.)
    pub fn set_base_groundwater(&mut self, layer: BaseGroundwater) {
        self.base_groundwater = layer;
    }

    /// The ore indicators the chunk's veins asked for, in the order they were rolled, then
    /// its loose rocks underground ([`crate::loose_rocks::place_cave_rocks`]).
    pub fn indicators(&self) -> &[Placement] {
        &self.indicators
    }

    /// Adds ore indicators, after the others.
    ///
    /// * `indicators`: Placements with an indicator's condition, in world coordinates.
    pub fn add_indicators(&mut self, indicators: impl IntoIterator<Item = Placement>) {
        self.indicators.extend(indicators);
    }
}

impl Default for TerrainChunk {
    fn default() -> Self {
        Self::new()
    }
}

/// Everything needed to generate chunks for one world seed.
///
/// `Send + Sync`: share one between all the chunk-generation threads (in an `Arc`).
/// The regions and biome height noises it uses are built once, the first time they're
/// needed, and then shared.
pub struct ChunkGenerator {
    seed: u64,
    regions: Arc<RegionGenerator>,
    stack: Box<dyn Layer>,
    heights: BiomeHeights,
    shores: ShoreNoises,
    rivers: RiverNoises,
    surfaces: SurfaceNoises,
    volcanic_surfaces: VolcanicSurfaces,
    ice_surfaces: IceSurfaces,
    dry_surfaces: DrySurfaces,
    karst_surfaces: KarstSurfaces,
    frost_surfaces: FrostSurfaces,
    /// Sea ice and icebergs.
    sea_ice: SeaIce,
    cenotes: Cenotes,
    underground_lakes: UndergroundLakes,
    soil_states: SoilStates,
    rock_stack: Box<dyn Layer<RockPoint>>,
    rock_noises: RockNoises,
    caves: CaveNoises,
    aquifers: Aquifers,
    carvers: Carvers,
    veins: Veins,
    decorations: Decorations,
    forest: Box<dyn Layer<ForestType>>,
    /// The volcanoes and other features centred on cells.
    centred: CentredFeatures,
    /// The biome at each quart a centred feature's cell is centred on, looked up once:
    /// every column asks each kind for its cell's centre, and one quart through the
    /// biome stack costs tens of microseconds. Cells are 111 blocks apart or more, so
    /// this stays small.
    centre_biomes: RwLock<HashMap<(i32, i32), Biome>>,
}

impl ChunkGenerator {
    /// The generator for a world seed.
    pub fn new(seed: u32) -> Self {
        let regions = Arc::new(RegionGenerator::new(seed));
        let seed = seed as u64;
        Self {
            seed,
            stack: biome_stack(Arc::clone(&regions), seed),
            rock_stack: rock_stack(Arc::clone(&regions), seed),
            regions,
            heights: BiomeHeights::new(seed),
            shores: ShoreNoises::new(seed),
            rivers: RiverNoises::new(seed),
            surfaces: SurfaceNoises::new(seed),
            volcanic_surfaces: VolcanicSurfaces::new(seed),
            ice_surfaces: IceSurfaces::new(seed),
            dry_surfaces: DrySurfaces::new(seed),
            karst_surfaces: KarstSurfaces::new(seed),
            frost_surfaces: FrostSurfaces::new(seed),
            sea_ice: SeaIce::new(seed),
            cenotes: Cenotes::new(seed),
            underground_lakes: UndergroundLakes::new(seed),
            soil_states: SoilStates::new(),
            rock_noises: RockNoises::new(seed),
            caves: CaveNoises::new(seed),
            aquifers: Aquifers::new(seed),
            carvers: Carvers::new(seed),
            veins: Veins::new(seed),
            decorations: Decorations::new(seed),
            forest: forest_stack(seed),
            centred: CentredFeatures::new(seed),
            centre_biomes: RwLock::new(HashMap::new()),
        }
    }

    /// Generates a whole chunk on its own, surface features included: the chunk at
    /// chunk position `(chunk_x, chunk_z)`, blocks `16 * chunk_x ..` along x, and likewise
    /// along z.
    ///
    /// Features can reach in from the chunks around it, so this generates all 9 of them
    /// ([`ChunkGenerator::generate_proto`]) to work out their [features](ChunkGenerator::features),
    /// then [finishes](ChunkGenerator::finish) this one: nine times the work of one
    /// chunk. Fine for tests, tools and the odd chunk; a game generating many chunks
    /// should share each chunk's features between its neighbours instead (the engine's
    /// generation scheduler does). Tools that only look underground can use
    /// `generate_proto` alone.
    pub fn generate(&self, chunk_x: i32, chunk_z: i32) -> TerrainChunk {
        let around = neighbourhood(chunk_x, chunk_z);
        let mut proto = None;
        let placements: Vec<Placements> = around
            .iter()
            .map(|&(cx, cz)| {
                let chunk = self.generate_proto(cx, cz);
                let features = self.features(&chunk, cx, cz);
                if (cx, cz) == (chunk_x, chunk_z) {
                    proto = Some(chunk);
                }
                features
            })
            .collect();
        let origins: Vec<&Placements> = placements.iter().collect();
        Self::finish(
            proto.expect("the chunk is in its own neighbourhood"),
            chunk_x,
            chunk_z,
            &origins,
        )
    }

    /// A chunk's surface features ([`crate::features`]), worked out from its own
    /// generated terrain only, as placements that may reach into the chunks next to it.
    ///
    /// So far, in TFC's steps: deposits of metal in gravel, by rivers and lakes
    /// ([`crate::soil_discs::place_ore_deposits`]), and geodes ([`crate::geode`]); clay discs and the plants that show where they are, peat
    /// discs, powder snow and the mollisol area, if a biome nearby has soil discs
    /// ([`crate::soil_discs`]); the ore indicators its veins rolled (see
    /// [`crate::veins::Indicator`]); boulders, if a biome nearby has them
    /// ([`crate::boulders::place_boulders`]); coral reefs, if a biome nearby has them
    /// ([`crate::coral::place_reefs`]); springs underground and in cliffs ([`crate::springs`]); an atoll's reefs and guano, and the guano of guano
    /// islands ([`crate::tidal_flats`]); its forest, if a biome nearby has one: its soil
    /// (duff, podzol, alfisol), trees and the forest floor
    /// ([`crate::trees::forest::place_forest`]), then, near lowlands, the dead forest, and
    /// near salt marshes, the mangroves; bamboo ([`crate::bamboo`]), moss in warm caves
    /// ([`crate::cave_vegetation`]), glaciers' springs and what lies on volcanoes
    /// ([`crate::volcanic_features`]); hot springs ([`crate::hot_springs`]) and the rivulets and
    /// vents of ocean ridges ([`crate::ridge_features`]); then a lake, if the land holds one
    /// ([`crate::lakes::place_lake`]); if a biome nearby has TFC's ocean plants,
    /// its sea grasses, seaweeds and salt marsh plants ([`crate::plants::place_ocean_plants`])
    /// and its anemones, barnacles, mussels and starfish
    /// ([`crate::clinging::place_clinging_plants`]);
    /// kelp, shells, driftwood, seaweed, sticks and guano, if a biome nearby has TFC's
    /// ocean or shore decorations ([`crate::coast::place_coast`]), with sea stacks before them
    /// and tide pools after by tidal flats ([`crate::tidal_flats::Flats`]);
    /// if a biome nearby has TFC's land plants, its hanging vines, tree ferns, moss
    /// covers and the like ([`crate::land_plants`]), wild crops
    /// ([`crate::crops::place_crops`]), sticks and pinecones
    /// ([`crate::litter::place_litter`]), salt licks, short grasses ([`crate::plants::place_grasses`]),
    /// flowers, ferns, shrubs, tall grasses and fresh water plants
    /// ([`crate::plants::place_plants`]), berry bushes
    /// ([`crate::berries::place_berry_bushes`]), and bananas and fruit trees
    /// ([`crate::fruit_trees::place_fruit_trees`]); then loose rocks
    /// ([`crate::loose_rocks::place_loose_rocks`]).
    ///
    /// The features' random numbers come from the world seed and the chunk's position
    /// only, so a chunk's features are the same every time it's generated. Boulders,
    /// plants and the coast's decorations also look at the ground in the chunks around
    /// this one, which comes from the noise alone ([`ChunkGenerator::surface_columns`]),
    /// so that's the same every time too.
    ///
    /// * `proto`: The chunk, from [`ChunkGenerator::generate_proto`].
    /// * `chunk_x`, `chunk_z`: Its position, in chunks.
    pub fn features(&self, proto: &TerrainChunk, chunk_x: i32, chunk_z: i32) -> Placements {
        let mut placements = Placements::new(chunk_x, chunk_z);
        for &indicator in proto.indicators() {
            placements.push(Step::UndergroundOres, indicator);
        }
        let ground = NearbyGround::new(self, proto, chunk_x, chunk_z);
        let climate = self.feature_climate(proto, &ground, chunk_x, chunk_z);
        let mut rng = Rng::from_parts(&[
            self.seed,
            FEATURES_SALT,
            chunk_x as u32 as u64,
            chunk_z as u32 as u64,
        ]);
        let densities = self.forest_densities(chunk_x, chunk_z);
        place_ore_deposits(
            &mut placements,
            &ground,
            (chunk_x, chunk_z),
            self.seed,
            &|| {
                self.biome_nearby(chunk_x, chunk_z, has_ore_deposits)
                    || self.river_nearby(chunk_x, chunk_z)
            },
        );
        place_geode(&mut placements, &ground, (chunk_x, chunk_z), self.seed);
        if self.biome_nearby(chunk_x, chunk_z, has_soil_discs) {
            for (feature, kind) in DISCS {
                let mut rng = disc_rng(self.seed, feature, chunk_x, chunk_z);
                let disc = place_soil_disc(
                    &mut placements,
                    &ground,
                    &climate,
                    (chunk_x, chunk_z),
                    kind,
                    &mut rng,
                );
                // TFC's "if then": the plants only if the disc turned something to clay.
                if let Some(centre) = disc
                    && kind.indicators
                {
                    place_clay_indicators(&mut placements, &ground, centre, &climate, &mut rng);
                }
            }
            let mut rng = disc_rng(self.seed, POWDER_SNOW_FEATURE, chunk_x, chunk_z);
            place_powder_snow(
                &mut placements,
                &ground,
                &climate,
                (chunk_x, chunk_z),
                &mut rng,
            );
            // Rooted dirt comes here in TFC's list, and never places: see `soil_discs`.
            let mut rng = disc_rng(self.seed, MOLLISOL_FEATURE, chunk_x, chunk_z);
            place_mollisol(
                &mut placements,
                &ground,
                &climate,
                (chunk_x, chunk_z),
                densities,
                &mut rng,
            );
        }
        place_boulders(
            &mut placements,
            &ground,
            (chunk_x, chunk_z),
            self.seed,
            self.biome_nearby(chunk_x, chunk_z, has_boulders),
        );
        place_reefs(
            &mut placements,
            &ground,
            (chunk_x, chunk_z),
            &climate,
            self.seed,
            self.biome_nearby(chunk_x, chunk_z, has_reefs),
        );
        let forest = self.forest_type(chunk_x, chunk_z);
        let ctx = crate::placement::Context {
            ground: &ground,
            proto,
            chunk: (chunk_x, chunk_z),
            climate: &climate,
            forest,
        };
        let biome_at = |qx, qz| self.centre_biome(qx, qz);
        let volcanoes = crate::volcanic_features::Volcanoes {
            samplers: &self.centred,
            biome_at: &biome_at,
        };
        for spring in &UNDERGROUND {
            place_springs(&mut placements, spring, &ctx, self.seed);
        }
        if self.biome_nearby(chunk_x, chunk_z, has_atolls) {
            let chunk = (chunk_x, chunk_z);
            place_atoll_reefs(
                &mut placements,
                &ground,
                chunk,
                &climate,
                &volcanoes,
                self.seed,
            );
            place_atoll_guano(&mut placements, &ctx, &volcanoes, self.seed);
        }
        if self.biome_nearby(chunk_x, chunk_z, has_island_guano) {
            place_island_guano(&mut placements, &ctx, self.seed);
        }
        if self.biome_nearby(chunk_x, chunk_z, has_forest) {
            place_forest(
                &mut placements,
                proto,
                &ground,
                (chunk_x, chunk_z),
                Forest::normal(forest),
                densities,
                &climate,
                &mut rng,
            );
        }
        if self.biome_nearby(chunk_x, chunk_z, has_dead_forest) {
            place_forest(
                &mut placements,
                proto,
                &ground,
                (chunk_x, chunk_z),
                Forest::dead(forest),
                densities,
                &climate,
                &mut forest_rng(self.seed, DEAD_FOREST_FEATURE, chunk_x, chunk_z),
            );
        }
        if self.biome_nearby(chunk_x, chunk_z, has_mangrove_forest) {
            place_forest(
                &mut placements,
                proto,
                &ground,
                (chunk_x, chunk_z),
                Forest::mangrove(forest),
                densities,
                &climate,
                &mut forest_rng(self.seed, MANGROVE_FOREST_FEATURE, chunk_x, chunk_z),
            );
        }
        if self.biome_nearby(chunk_x, chunk_z, has_bamboo) {
            place_bamboo(&mut placements, &ctx, self.seed);
            place_cave_vegetation(&mut placements, &ctx, self.seed);
        }
        for (has, spring) in [
            (has_glacial_springs as fn(Biome) -> bool, GLACIAL_SPRING),
            (has_glacial_oceanic_springs, GLACIAL_OCEANIC_SPRING),
        ] {
            if self.biome_nearby(chunk_x, chunk_z, has) {
                place_springs(&mut placements, &spring, &ctx, self.seed);
            }
        }
        crate::volcanic_features::place_volcanic_features(
            &mut placements,
            &ctx,
            &volcanoes,
            &|test| self.biome_nearby(chunk_x, chunk_z, test),
            self.seed,
        );
        place_hot_springs(
            &mut placements,
            &ctx,
            &|test| self.biome_nearby(chunk_x, chunk_z, test),
            &|[x, y, z]| {
                let (min_x, min_z) = (CHUNK_WIDTH * chunk_x, CHUNK_WIDTH * chunk_z);
                let (stack, noises) = (self.rock_stack.as_ref(), &self.rock_noises);
                ChunkRocks::gather(stack, noises, min_x, min_z)
                    .column(x, z, ground.height(x, z))
                    .rock_at(y)
            },
            self.seed,
        );
        let on_a_ridge = self.biome_nearby(chunk_x, chunk_z, has_ridge_features);
        if on_a_ridge {
            place_ridge_rivulets(&mut placements, &ctx, self.surfaces.ridges(), self.seed);
        }
        // Last of the large features, as in every TFC biome that has them.
        if self.biome_nearby(chunk_x, chunk_z, has_lakes) {
            place_lake(
                &mut placements,
                &ground,
                &climate,
                (chunk_x, chunk_z),
                &mut lake_rng(self.seed, chunk_x, chunk_z),
            );
        }
        if on_a_ridge {
            place_vents(&mut placements, &ctx, self.surfaces.ridges(), self.seed);
        }
        if self.biome_nearby(chunk_x, chunk_z, has_ocean_plants) {
            place_ocean_plants(
                &mut placements,
                &ground,
                (chunk_x, chunk_z),
                forest,
                &climate,
                &mut rng,
            );
            place_clinging_plants(
                &mut placements,
                &ground,
                (chunk_x, chunk_z),
                &climate,
                &mut rng,
            );
        }
        let mut flats = self
            .biome_nearby(chunk_x, chunk_z, has_tidal_flats)
            .then(|| Flats::new(&ctx, self.seed));
        if let Some(flats) = &mut flats {
            flats.sea_stacks(&mut placements);
        }
        place_coast(
            &mut placements,
            &ground,
            (chunk_x, chunk_z),
            &climate,
            &mut rng,
            self.biome_nearby(chunk_x, chunk_z, has_ocean_decorations),
            self.biome_nearby(chunk_x, chunk_z, has_shore_decorations),
        );
        if let Some(flats) = &mut flats {
            flats.tide_pools(&mut placements);
        }
        if self.biome_nearby(chunk_x, chunk_z, has_land_plants) {
            crate::land_plants::place_land_features(
                &mut placements,
                &crate::plants::table::LAND_FEATURES,
                &ctx,
                self.seed,
            );
            place_crops(
                &mut placements,
                (chunk_x, chunk_z),
                forest,
                &climate,
                &mut crop_rng(self.seed, chunk_x, chunk_z),
            );
            place_litter(
                &mut placements,
                chunk_x,
                chunk_z,
                forest,
                &climate,
                &mut rng,
            );
            crate::land_plants::place_land_features(
                &mut placements,
                &crate::plants::table::FOREST_FEATURES,
                &ctx,
                self.seed,
            );
            place_grasses(
                &mut placements,
                &ground,
                (chunk_x, chunk_z),
                forest,
                &climate,
                &mut rng,
            );
            place_plants(
                &mut placements,
                &ground,
                (chunk_x, chunk_z),
                forest,
                &climate,
                &mut rng,
            );
            place_berry_bushes(
                &mut placements,
                &ground,
                (chunk_x, chunk_z),
                forest,
                &climate,
                &mut berry_rng(self.seed, chunk_x, chunk_z),
            );
            place_fruit_trees(
                &mut placements,
                &ground,
                (chunk_x, chunk_z),
                forest,
                &climate,
                &mut fruit_rng(self.seed, chunk_x, chunk_z),
            );
        }
        place_loose_rocks(&mut placements, proto, chunk_x, chunk_z, &climate, &mut rng);
        placements
    }

    /// Whether any biome in a chunk or the 8 around it passes a test, looking at the
    /// biome map every 4 blocks. TFC runs the features of every biome in those chunks, so
    /// a feature runs in a chunk if any biome near it has the feature.
    ///
    /// * `chunk_x`, `chunk_z`: The chunk, in chunks.
    /// * `test`: Whether a biome has the feature.
    pub fn biome_nearby(&self, chunk_x: i32, chunk_z: i32, test: fn(Biome) -> bool) -> bool {
        let (qx, qz) = (
            block_to_quart(CHUNK_WIDTH * (chunk_x - 1)),
            block_to_quart(CHUNK_WIDTH * (chunk_z - 1)),
        );
        let quarts = 3 * CHUNK_WIDTH / 4;
        let area = self.stack.area(qx, qz, quarts as usize, quarts as usize);
        (0..quarts).any(|i| (0..quarts).any(|j| test(area.get(qx + i, qz + j))))
    }

    /// The biomes in a chunk and the 8 around it, each once, looking at the biome map every
    /// 4 blocks: those whose features run in the chunk ([`ChunkGenerator::biome_nearby`]).
    /// Rivers aren't on that map: see [`ChunkGenerator::river_nearby`].
    ///
    /// * `chunk_x`, `chunk_z`: The chunk, in chunks.
    pub fn biomes_near(&self, chunk_x: i32, chunk_z: i32) -> Vec<Biome> {
        let (qx, qz) = (
            block_to_quart(CHUNK_WIDTH * (chunk_x - 1)),
            block_to_quart(CHUNK_WIDTH * (chunk_z - 1)),
        );
        let quarts = 3 * CHUNK_WIDTH / 4;
        let area = self.stack.area(qx, qz, quarts as usize, quarts as usize);
        let mut biomes = Vec::new();
        for i in 0..quarts {
            for j in 0..quarts {
                let biome = area.get(qx + i, qz + j);
                if !biomes.contains(&biome) {
                    biomes.push(biome);
                }
            }
        }
        biomes
    }

    /// Whether TFC's river biome is in a chunk or the 8 around it, looking every 4 blocks:
    /// anywhere within [`RIVER_BIOME_REACH`] of a river's middle, in a biome with rivers
    /// (TFC's `BiomeSourceExtension.getBiomeExtension`).
    ///
    /// * `chunk_x`, `chunk_z`: The chunk, in chunks.
    pub fn river_nearby(&self, chunk_x: i32, chunk_z: i32) -> bool {
        let quarts = CHUNK_WIDTH / 4;
        neighbourhood(chunk_x, chunk_z).iter().any(|&(cx, cz)| {
            let (min_x, min_z) = (CHUNK_WIDTH * cx, CHUNK_WIDTH * cz);
            let rivers = self.rivers_near(min_x, min_z);
            if rivers.is_empty() {
                return false;
            }
            let (qx, qz) = (block_to_quart(min_x), block_to_quart(min_z));
            let area = self.stack.area(qx, qz, quarts as usize, quarts as usize);
            (0..quarts).any(|i| {
                (0..quarts).any(|j| {
                    area.get(qx + i, qz + j).has_rivers()
                        && rivers.any_within(min_x + 4 * i, min_z + 4 * j, RIVER_BIOME_REACH)
                })
            })
        })
    }

    /// Every column of a chunk straight from the noise, without generating its blocks:
    /// its height (the top solid block) and the water over it, the same as
    /// [`ChunkGenerator::generate_proto`] gives the chunk (see [`water_at`]), for a
    /// fraction of the work.
    ///
    /// * `chunk_x`, `chunk_z`: The chunk, in chunks.
    ///
    /// Returns the columns, indexed `[z][x]` (local).
    pub fn surface_columns(&self, chunk_x: i32, chunk_z: i32) -> ChunkSurface {
        let (min_x, min_z) = (chunk_x * CHUNK_WIDTH, chunk_z * CHUNK_WIDTH);
        let area = chunk_biome_area(self.stack.as_ref(), min_x, min_z);
        let blend = blend_chunk(
            |x, z| area.get(block_to_quart(x), block_to_quart(z)),
            min_x,
            min_z,
        );
        let rivers = ChunkRivers::gather(&self.regions, self.seed, min_x, min_z);
        let features = self.features_around(min_x, min_z);
        std::array::from_fn(|lz| {
            std::array::from_fn(|lx| {
                let (x, z) = (min_x + lx as i32, min_z + lz as i32);
                let weights = blend.column(lx as i32, lz as i32);
                let river = rivers.info_at(x, z);
                let column = self.column_by(&weights, river.as_ref(), x, z);
                let (height, water) = self.volcanic_surfaces.ground_and_water(
                    &self.centred,
                    &features,
                    [x, z],
                    whole_height(&column),
                    column.pre_volcanic_height as i32,
                    column_water(&weights, &column, &rivers, river.as_ref(), x, z),
                );
                // A hole to the sky is the ground, unless a crater's lake lies over it.
                let height = if height == whole_height(&column) {
                    self.hollow(&weights, river.as_ref(), x, z, &column)
                        .map_or(height, |hollow| hollow.ground())
                } else {
                    height
                };
                SurfaceColumn { height, water }
            })
        })
    }

    /// The centred features (volcanoes) the surface builders look for in a chunk.
    ///
    /// * `min_x`, `min_z`: The chunk's minimum corner.
    fn features_around(&self, min_x: i32, min_z: i32) -> ChunkFeatures {
        self.centred
            .around(min_x, min_z, &|qx, qz| self.centre_biome(qx, qz))
    }

    /// The forest densities ([`crate::trees::forest::ForestStats::density`]) of the 3x3
    /// chunks around a chunk, itself in the middle: `[dx + 1][dz + 1]`.
    ///
    /// * `chunk_x`, `chunk_z`: The chunk, in chunks.
    pub fn forest_densities(&self, chunk_x: i32, chunk_z: i32) -> [[u8; 3]; 3] {
        let area = self.forest.area(chunk_x - 1, chunk_z - 1, 3, 3);
        std::array::from_fn(|dx| {
            std::array::from_fn(|dz| {
                area.get(chunk_x + dx as i32 - 1, chunk_z + dz as i32 - 1)
                    .stats()
                    .density
            })
        })
    }

    /// A chunk's [`ForestType`]: how wooded it is.
    pub fn forest_type(&self, chunk_x: i32, chunk_z: i32) -> ForestType {
        self.forest
            .area(chunk_x, chunk_z, 1, 1)
            .get(chunk_x, chunk_z)
    }

    /// Finishes a chunk: applies the placements that land in it from the 9 chunks
    /// around it (see [`crate::features::apply`]).
    ///
    /// * `proto`: The chunk, from [`ChunkGenerator::generate_proto`].
    /// * `chunk_x`, `chunk_z`: Its position, in chunks.
    /// * `origins`: The [`ChunkGenerator::features`] of the 9 chunks around it, itself
    ///   included.
    pub fn finish(
        mut proto: TerrainChunk,
        chunk_x: i32,
        chunk_z: i32,
        origins: &[&Placements],
    ) -> TerrainChunk {
        apply(&mut proto, chunk_x, chunk_z, origins);
        proto
    }

    /// Generates a chunk's terrain, up to and including its caves, but not the surface
    /// features that can cross into other chunks: the chunk at chunk position
    /// `(chunk_x, chunk_z)`, blocks `16 * chunk_x ..` along x, and likewise along z.
    ///
    /// 1. The chunk's minimum corner in blocks: `(min_x, min_z)`.
    /// 2. Its biomes: `chunk_biome_area(self.stack.as_ref(), min_x, min_z)`, then
    ///    `blend_chunk` with a `biome_at` closure that reads the area. (`height_maps.rs`
    ///    does the same over the whole map.) The rivers near it (`ChunkRivers::gather`),
    ///    its climate (`ChunkClimate::gather`), its rock map (`ChunkRocks::gather`) and
    ///    how steep it is (`self.slope`).
    /// 3. For each column `(lx, lz)`, z outer and x inner:
    ///    - `weights = blend.column(lx, lz)`;
    ///    - `column = self.column(...)`: the blended height, reshaped at shores, clamped
    ///      to the tide line by the sea and carved by rivers, plus the column's biome;
    ///    - the water its open cells hold, salt or fresh: [`water_at`];
    ///    - the height floored to `i32` and clamped to `MIN_Y..=MAX_Y` (stay inside the
    ///      world, whatever the noise does), stored with `set_height`;
    ///    - what its cenotes, shores and rivers open (`self.hollow`): if it opens to the sky,
    ///      the ground is its floor, and the rest is opened once the column is filled
    ///      (`self.open_cells`);
    ///    - the column's rocks: `rocks.column(x, z, height)`;
    ///    - a crater lake's bed and water, if it's in one
    ///      (`self.volcanic_surfaces.ground_and_water`);
    ///    - its volcanic surface (`self.volcanic_surfaces.build`), its ice's
    ///      (`self.ice_surfaces.build`), its strata (`self.dry_surfaces.build`), its bare
    ///      karst (`self.karst_surfaces.build`) or its patterned ground
    ///      (`self.frost_surfaces.build`), if it has one, else
    ///      `surface = self.surfaces.surface(...)`, from the biome, the height, the
    ///      climate there, the rock at sea level and the slope (see `surface`);
    ///    - for every local y: `block_at(y, height, surface, water.at(y, height))`, passed through
    ///      [`local_rock`] with the rock at that block.
    /// 4. The caves, in TFC's order: the noise caves (`carve_noise_caves`), then (TFC builds its
    ///    surfaces here) the sea's ice and icebergs (`self.sea_ice.freeze`), then the
    ///    carvers' tunnels and canyons (`self.carvers.carve`). The aquifers say what each block
    ///    they open becomes (`self.aquifers`): air, water, lava, or rock still.
    ///    Then loose ground over them is held up or taken away (`erode`).
    /// 5. The ore veins: `self.veins.place`, with the biomes nearby, since some veins are
    ///    only in a few. After the caves, so ore isn't put where
    ///    there's no longer rock (veins only replace rock), as in TFC.
    /// 6. Cave decoration: `self.decorations.place`, from the blocks the caves carved;
    ///    and loose rocks in the tunnels (`place_cave_rocks`).
    ///
    /// The surface comes from one biome per column, so surfaces have sharp edges, while
    /// the height stays smoothly blended. That's what TFC does too.
    pub fn generate_proto(&self, chunk_x: i32, chunk_z: i32) -> TerrainChunk {
        let (min_x, min_z) = (chunk_x * CHUNK_WIDTH, chunk_z * CHUNK_WIDTH);
        let area = chunk_biome_area(self.stack.as_ref(), min_x, min_z);
        let blend = blend_chunk(
            |x, z| area.get(block_to_quart(x), block_to_quart(z)),
            min_x,
            min_z,
        );
        // The aquifers ask about rivers further off than the ground does.
        let rivers =
            ChunkRivers::gather_within(&self.regions, self.seed, min_x, min_z, AQUIFER_RIVERS);
        let aquifers = self.aquifers.around_chunk(
            chunk_x,
            chunk_z,
            surface_heights(
                (min_x, min_z),
                |x, z| area.get(block_to_quart(x), block_to_quart(z)),
                |biome, x, z| self.heights.noise(biome).get(x as f64, z as f64),
                |x, z| rivers.any_within(x, z, aquifer::RIVER_REACH),
            ),
        );
        let mut climate = ChunkClimate::gather(&self.regions, min_x, min_z);
        let rocks = ChunkRocks::gather(self.rock_stack.as_ref(), &self.rock_noises, min_x, min_z);
        let slope = self.slope(&blend, &rivers, min_x, min_z);
        let features = self.features_around(min_x, min_z);

        // First every column's height, biome and water: the base groundwater needs the
        // corner heights before any surface is built (TFC fills the chunk, then calls
        // `modifyBaseGroundwater`, then builds surfaces).
        let mut chunk = TerrainChunk::new();
        let mut columns = Vec::with_capacity((CHUNK_WIDTH * CHUNK_WIDTH) as usize);
        for lz in 0..CHUNK_WIDTH {
            for lx in 0..CHUNK_WIDTH {
                let (x, z) = (min_x + lx, min_z + lz);
                let weights = blend.column(lx, lz);
                let river = rivers.info_at(x, z);
                let column = self.column_by(&weights, river.as_ref(), x, z);
                let water = column_water(&weights, &column, &rivers, river.as_ref(), x, z);
                let in_river = in_river(&column, river.as_ref());
                columns.push(ProtoColumn {
                    biome: column.biome,
                    in_river,
                    weight: weights
                        .iter()
                        .find(|&(b, _)| b == column.biome && !in_river)
                        .map_or(0.5, |(_, w)| w),
                    height: whole_height(&column),
                    pre_volcanic_height: column.pre_volcanic_height as i32,
                    water,
                    hollow: self.hollow(&weights, river.as_ref(), x, z, &column),
                });
            }
        }
        let column_at = |lx: i32, lz: i32| &columns[(lx + CHUNK_WIDTH * lz) as usize];
        let base =
            BaseGroundwater::of_chunk(&rivers, min_x, min_z, |lx, lz| column_at(lx, lz).height);
        climate.set_base_groundwater(0, 0, base);
        chunk.set_base_groundwater(base);

        // What a block opened underground becomes.
        let filling = |[lx, ly, lz]: [usize; 3], density: f64| {
            let (lx, y, lz) = (lx as i32, ly as i32 + MIN_Y, lz as i32);
            let contents = aquifers.contents(min_x + lx, y, min_z + lz, density)?;
            Some(match contents {
                Contents::Air => TerrainBlock::Air,
                Contents::Lava => TerrainBlock::Lava,
                Contents::Water => TerrainBlock::Water(Fluid::Fresh),
                Contents::SeaLevelWater => {
                    let column = column_at(lx, lz);
                    TerrainBlock::Water(column.water.at(y, column.height))
                }
            })
        };

        // Then the surfaces, from the climate with the groundwater in. The beds of crater
        // lakes are kept, to put back after the noise caves.
        // The columns of the sea, with their place and average temperature, to freeze.
        let mut sea = Vec::new();
        let mut lake_beds: Vec<([usize; 3], [TerrainBlock; LAKE_BED])> = Vec::new();
        let mut mask = CarvingMask::new();
        for lz in 0..CHUNK_WIDTH {
            for lx in 0..CHUNK_WIDTH {
                let (x, z) = (min_x + lx, min_z + lz);
                let (ux, uz) = (lx as usize, lz as usize);
                let &ProtoColumn {
                    biome,
                    in_river,
                    weight,
                    height: noise_height,
                    pre_volcanic_height,
                    water,
                    ref hollow,
                } = column_at(lx, lz);
                // A crater lake's bed is under the height the noise gives.
                let (height, water) = self.volcanic_surfaces.ground_and_water(
                    &self.centred,
                    &features,
                    [x, z],
                    noise_height,
                    pre_volcanic_height,
                    water,
                );
                // What's hollowed out, unless a crater's lake lies over it. A hollow that opens to
                // the sky leaves the surface at its floor.
                let hollow = hollow.as_ref().filter(|_| height == noise_height);
                let height = hollow.map_or(height, Hollow::ground);
                chunk.set_height(ux, uz, height);
                let climate = climate.at(x, z);
                chunk.set_climate(ux, uz, climate);
                let rock_column = rocks.column(x, z, noise_height);
                let context = SurfaceContext {
                    biome,
                    height: if hollow.is_some() {
                        height
                    } else {
                        noise_height
                    },
                    x,
                    z,
                    climate,
                    sea_level_rock: rock_column.rock_at(SEA_LEVEL_Y),
                    slope: slope.at(lx, lz),
                };
                // A river lays its own bed, whatever the biome, unless that's a shore. (A
                // volcano still comes first.)
                let bed = in_river && !is_shore(biome);
                let ordinary = |c: &SurfaceContext| {
                    if bed {
                        river_bed(c)
                    } else {
                        self.surfaces.surface(c)
                    }
                };
                let volcanic_context = VolcanicContext {
                    surface: SurfaceContext {
                        biome: if bed { Biome::River } else { biome },
                        ..context
                    },
                    pre_volcanic_height,
                    weight,
                    features: &features,
                };
                let centred = self.volcanic_surfaces.centred(
                    &self.centred,
                    &self.surfaces,
                    &volcanic_context,
                );
                // Whether TFC's shore and ocean builder has the column, so the sea can freeze.
                let by_sea = centred.is_none()
                    && !bed
                    && (coast(biome).is_some()
                        || matches!(
                            biome,
                            Biome::IceSheetShieldVolcano | Biome::GlaciatedShieldVolcano
                        ));
                let volcanic = centred.or_else(|| {
                    self.volcanic_surfaces
                        .ground(&self.surfaces, &volcanic_context)
                });
                // Each builder is only asked if the ones before leave the column alone.
                let built = volcanic
                    .map(Built::Layers)
                    .or_else(|| bed.then(|| Built::Surface(ordinary(&context))))
                    .or_else(|| self.ice_surfaces.build(&self.surfaces, &context))
                    .or_else(|| {
                        self.dry_surfaces
                            .build(&context, weight, || rock_column.rock_at(0))
                            .or_else(|| self.karst_surfaces.build(&context, weight))
                            .or_else(|| self.frost_surfaces.build(&context, weight))
                            .map(Built::Layers)
                    })
                    .unwrap_or_else(|| Built::Surface(ordinary(&context)));
                for ly in 0..WORLD_HEIGHT {
                    let y = ly as i32 + MIN_Y;
                    let block = if y > height {
                        water
                            .over(y, height)
                            .map_or(TerrainBlock::Air, TerrainBlock::Water)
                    } else {
                        match &built {
                            Built::Layers(layers) => layers.at(y).at(
                                &self.soil_states,
                                &soil_context([x, y, z], climate),
                                || rock_column.rock_at(y),
                            ),
                            Built::Surface(surface) | Built::Coast(surface) => climate_soil(
                                block_at(y, height, *surface, water.fluid),
                                surface,
                                &self.soil_states,
                                [x, y, z],
                                climate,
                            ),
                        }
                    };
                    let block = local_rock(block, || rock_column.rock_at(y));
                    chunk.set(ux, ly, uz, block);
                }
                if by_sea || matches!(built, Built::Coast(_)) {
                    sea.push(((ux, uz), (x, z), climate.temperature));
                }
                if let Some(hollow) = hollow {
                    self.open_cells(
                        &mut chunk,
                        &mut mask,
                        hollow,
                        &context,
                        water,
                        &filling,
                        |c| {
                            if bed {
                                river_bed(c)
                            } else {
                                self.surfaces.floor(c, height)
                            }
                        },
                        |y| rock_column.rock_at(y),
                    );
                }
                if water.level > SEA_LEVEL_Y {
                    let ly = (height - MIN_Y) as usize;
                    let bed = std::array::from_fn(|i| chunk.get(ux, ly - i, uz));
                    lake_beds.push(([ux, ly, uz], bed));
                }
            }
        }
        carve_noise_caves(
            &mut chunk,
            &mut mask,
            &self.caves,
            &filling,
            chunk_x,
            chunk_z,
        );
        // TFC builds surfaces after the noise caves, so icebergs fill the ones under them.
        for (column, at, average) in sea {
            self.sea_ice.freeze(&mut chunk, column, at, average);
        }
        // And nothing undermines these.
        for ([ux, ly, uz], bed) in lake_beds {
            for (i, block) in bed.into_iter().enumerate() {
                chunk.set(ux, ly - i, uz, block);
            }
        }
        // What's open so far is Minecraft's cave air; the carvers leave plain air, and some
        // features tell them apart.
        let cave_air = mask.clone();
        self.carvers
            .carve(&mut chunk, &mut mask, &filling, chunk_x, chunk_z);
        let rock_at = |x: i32, y: i32, z: i32| {
            rocks
                .column(min_x + x, min_z + z, column_at(x, z).height)
                .rock_at(y)
        };
        erode(&mut chunk, &rock_at, &filling);
        // Seams that follow the ground up to 15 blocks away need the heights of the chunks
        // around this one: rare, so only worked out when one asks.
        let around: RefCell<HashMap<(i32, i32), ChunkSurface>> = RefCell::default();
        self.veins.place(
            &mut chunk,
            (chunk_x, chunk_z),
            &self.biomes_near(chunk_x, chunk_z),
            &|x, z| {
                let key = (x.div_euclid(CHUNK_WIDTH), z.div_euclid(CHUNK_WIDTH));
                let (lx, lz) = (x.rem_euclid(CHUNK_WIDTH), z.rem_euclid(CHUNK_WIDTH));
                around
                    .borrow_mut()
                    .entry(key)
                    .or_insert_with(|| self.surface_columns(key.0, key.1))[lz as usize]
                    [lx as usize]
                    .height
            },
        );

        let temperature = |x: i32, z: i32| climate.at(min_x + x, min_z + z).temperature;
        self.decorations.place(
            &mut chunk,
            &mask,
            &cave_air,
            chunk_x,
            chunk_z,
            &rock_at,
            &temperature,
        );
        let cave_rocks = place_cave_rocks(
            &chunk,
            &cave_air,
            (chunk_x, chunk_z),
            rocks.column(min_x, min_z, 0).rock_at(0),
            climate.at(min_x, min_z).rainfall,
            &mut feature_rng(self.seed, "underground_loose_rocks", chunk_x, chunk_z),
        );
        chunk.add_indicators(cave_rocks);
        wake_cave_fluids(&mut chunk, &mask);
        chunk.set_carved(mask);
        chunk
    }

    /// Opens a hollow's cells that are under a column's ground (a cenote, a river's tunnel, the
    /// space under an overhang), and lays surfaces on the floors in there (TFC's `fillColumn`
    /// and the part of `NormalSurfaceBuilder` that carries on down after air). The aquifers fill
    /// them, as they do caves.
    ///
    /// Departure: a hollow open to the sky is all the column's water below sea level, however
    /// deep. TFC's aquifers can leave walls, or other levels, below y 47.
    ///
    /// * `chunk`: The chunk, the column filled and its surface laid.
    /// * `mask`: Where what's opened under a roof is marked as cave.
    /// * `hollow`: The open cells.
    /// * `context`: The column, `height` its ground.
    /// * `water`: Its water.
    /// * `filling`: What each cell becomes.
    /// * `surface_of`: The surface of a floor in it.
    /// * `rock_at`: The rock at a height in it.
    #[allow(clippy::too_many_arguments)] // One column's worth, all from `generate_proto`.
    fn open_cells(
        &self,
        chunk: &mut TerrainChunk,
        mask: &mut CarvingMask,
        hollow: &Hollow,
        context: &SurfaceContext,
        water: ColumnWater,
        filling: Filling,
        surface_of: impl Fn(&SurfaceContext) -> Surface,
        rock_at: impl Fn(i32) -> Rock,
    ) {
        let &SurfaceContext { x, z, climate, .. } = context;
        let (ux, uz) = (
            x.rem_euclid(CHUNK_WIDTH) as usize,
            z.rem_euclid(CHUNK_WIDTH) as usize,
        );
        let mut floor: Option<(i32, Surface)> = None;
        for y in (MIN_Y + 1..context.height).rev() {
            let ly = (y - MIN_Y) as usize;
            let opened = hollow
                .is_open(y)
                .then(|| filling([ux, ly, uz], hollow.density(y)))
                .flatten();
            if let Some(block) = opened {
                chunk.set(ux, ly, uz, block);
                mask.set(ux, ly, uz);
                floor = None;
                continue;
            }
            // Solid, under something open, no deeper than TFC's surfaces go.
            if y < context.height - FLOOR_REACH || !hollow.is_open(y + 1) && floor.is_none() {
                continue;
            }
            let (top, surface) = *floor.get_or_insert_with(|| {
                let there = SurfaceContext {
                    height: y,
                    ..*context
                };
                let mut surface = surface_of(&there);
                // Over the sea, it's all what's under the surface outside.
                if y >= SEA_LEVEL_Y {
                    if surface.soil {
                        surface.under = TerrainBlock::Gravel;
                    }
                    surface.top = surface.under;
                }
                (y, surface)
            });
            let block = climate_soil(
                block_at(y, top, surface, water.fluid),
                &surface,
                &self.soil_states,
                [x, y, z],
                climate,
            );
            chunk.set(ux, ly, uz, local_rock(block, || rock_at(y)));
        }
    }

    /// How steep the ground is around the chunk: the column height at each of the
    /// blend's 7x7 quart samples (one every 4 blocks, from 4 before the chunk to 20 past
    /// its corner), floored to whole blocks as TFC's are, made into a [`ChunkSlope`].
    ///
    /// * `blend`: The chunk's biome blend.
    /// * `rivers`: The rivers near the chunk.
    /// * `min_x`, `min_z`: The chunk's minimum corner.
    fn slope(
        &self,
        blend: &ChunkBlend,
        rivers: &ChunkRivers,
        min_x: i32,
        min_z: i32,
    ) -> ChunkSlope {
        let mut heights = [[0.0; HEIGHT_SAMPLES]; HEIGHT_SAMPLES];
        for (j, row) in heights.iter_mut().enumerate() {
            for (i, height) in row.iter_mut().enumerate() {
                let (x, z) = (min_x + 4 * (i as i32 - 1), min_z + 4 * (j as i32 - 1));
                *height = self.column(blend.quart(i, j), rivers, x, z).height.floor();
            }
        }
        ChunkSlope::new(|i, j| heights[j][i])
    }

    /// One column's height and biome, from its blended biome weights: the plain weighted
    /// height, then shores and the tide clamp (`shore::sample_column`), then rivers, then
    /// the centred features (volcanoes), which override both (TFC's
    /// `sampleColumnHeightAndBiome`).
    ///
    /// * `weights`: The column's biome weights (from `blend.column`).
    /// * `rivers`: The rivers near this column's chunk (from `ChunkRivers::gather`).
    /// * `x`, `z`: The column, in blocks.
    pub fn column(&self, weights: &BiomeWeights, rivers: &ChunkRivers, x: i32, z: i32) -> Column {
        self.column_by(weights, rivers.info_at(x, z).as_ref(), x, z)
    }

    /// [`ChunkGenerator::column`], with the nearest river already looked up.
    ///
    /// * `weights`: The column's biome weights.
    /// * `river`: The river near it, if any (`ChunkRivers::info_at`).
    /// * `x`, `z`: The column, in blocks.
    fn column_by(
        &self,
        weights: &BiomeWeights,
        river: Option<&RiverInfo>,
        x: i32,
        z: i32,
    ) -> Column {
        let biome_height = |biome: Biome| self.heights.noise(biome).get(x as f64, z as f64);
        let mut column = sample_column(weights, biome_height, &self.shores, x, z);
        // `sample_column` gave the height before rivers as `pre_river_height`.
        if let Some(info) = river {
            column.height = self.rivers.blend(weights, info, x, z, column.height);
        }
        column.pre_volcanic_height = column.height;
        column.height = self
            .centred
            .height(column.height, x, z, &|qx, qz| self.centre_biome(qx, qz));
        column
    }

    /// The cells open under a column before any cave ([`crate::hollow`]): its biomes' cenotes
    /// and underground lakes, its shores' stacks and overhangs, its rivers' tunnels and undercut
    /// walls.
    ///
    /// * `weights`: The column's biome weights.
    /// * `river`: The river near it, if any.
    /// * `x`, `z`: The column, in blocks.
    /// * `column`: Its height, from [`ChunkGenerator::column_by`].
    ///
    /// Returns the open cells, or `None` if there are none (so most often).
    fn hollow(
        &self,
        weights: &BiomeWeights,
        river: Option<&RiverInfo>,
        x: i32,
        z: i32,
        column: &Column,
    ) -> Option<Hollow> {
        let biome_height = |biome: Biome| self.heights.noise(biome).get(x as f64, z as f64);
        let opened: Vec<_> = weights
            .iter()
            .filter_map(|(biome, weight)| {
                let opened = if has_cenotes(biome) {
                    Opened::Cenotes(self.cenotes.column(x, z, biome_height(biome))?)
                } else if has_underground_lakes(biome) {
                    Opened::Lake(self.underground_lakes.column(x, z))
                } else {
                    return None;
                };
                Some((weight, opened))
            })
            .collect();
        Openness {
            opened,
            inland: weights
                .iter()
                .filter(|&(biome, _)| !shore_blend(biome).carves())
                .map(|(_, weight)| weight)
                .sum(),
            shores: column
                .shore
                .as_ref()
                .map_or_else(Vec::new, |shore| self.shores.carvings(weights, shore)),
            solid_depth: column.surface_integrity_depth(),
            // Volcanoes come after the rivers, and can bury one: then it runs under them.
            rivers: river.map_or_else(Vec::new, |info| {
                self.rivers
                    .carvings(weights, info, x, z, column.pre_river_height)
            }),
        }
        .hollow(whole_height(column))
    }

    /// The biome at a quart position, for the centres of the centred features' cells,
    /// from the cache when it's been looked up before.
    ///
    /// * `qx`, `qz`: The quart position.
    ///
    /// Returns the biome.
    fn centre_biome(&self, qx: i32, qz: i32) -> Biome {
        // A poisoned lock only means another thread panicked mid-insert; the map is
        // still sound (a missing entry is looked up again), so carry on with it.
        let known = self.centre_biomes.read().unwrap_or_else(|e| e.into_inner());
        if let Some(&biome) = known.get(&(qx, qz)) {
            return biome;
        }
        drop(known);
        let biome = self.stack.area(qx, qz, 1, 1).get(qx, qz);
        self.centre_biomes
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert((qx, qz), biome);
        biome
    }

    /// The climate features see around a chunk: its own, with the base groundwater of it
    /// (from the proto) and of the 8 chunks around it (from their rivers and, if one is
    /// near, their corner heights from the noise), since a feature reaching into the next
    /// chunk reads that chunk's, as TFC's do.
    ///
    /// * `proto`: The chunk, from [`ChunkGenerator::generate_proto`].
    /// * `ground`: The ground around it, for the neighbours' heights.
    /// * `chunk_x`, `chunk_z`: Its position, in chunks.
    ///
    /// Returns the climate.
    fn feature_climate(
        &self,
        proto: &TerrainChunk,
        ground: &impl Ground,
        chunk_x: i32,
        chunk_z: i32,
    ) -> ChunkClimate {
        let mut climate =
            ChunkClimate::gather(&self.regions, CHUNK_WIDTH * chunk_x, CHUNK_WIDTH * chunk_z);
        for dz in -1..=1 {
            for dx in -1..=1 {
                let layer = if (dx, dz) == (0, 0) {
                    proto.base_groundwater()
                } else {
                    let (min_x, min_z) =
                        (CHUNK_WIDTH * (chunk_x + dx), CHUNK_WIDTH * (chunk_z + dz));
                    BaseGroundwater::of_chunk(
                        &self.rivers_near(min_x, min_z),
                        min_x,
                        min_z,
                        // The height TFC goes by is the noise's, the water of a crater
                        // lake included. (The sea's makes no difference.)
                        |lx, lz| ground.world_surface(min_x + lx, min_z + lz) - 1,
                    )
                };
                climate.set_base_groundwater(dx, dz, layer);
            }
        }
        climate
    }

    /// The rivers near the chunk whose minimum corner is `(min_x, min_z)`, for [`column`].
    ///
    /// [`column`]: ChunkGenerator::column
    pub fn rivers_near(&self, min_x: i32, min_z: i32) -> ChunkRivers {
        ChunkRivers::gather(&self.regions, self.seed, min_x, min_z)
    }
}

/// How far from a river's middle the ground is TFC's river biome, in blocks: 0.08 of a grid
/// cell of 128.
const RIVER_BIOME_REACH: f64 = 0.08 * 128.0;

/// How near a chunk the rivers its aquifers ask about come, in blocks: their furthest sample is
/// 45 from it, corner to corner, and looks [`aquifer::RIVER_REACH`] round itself.
const AQUIFER_RIVERS: f64 = 61.0;

/// The height caves fill with lava up to (TFC y), not including it: 10 blocks above the
/// bottom of the world.
pub const LAVA_LEVEL_Y: i32 = MIN_Y + 10;

/// A column of a chunk being generated, before its surface is built.
struct ProtoColumn {
    /// Its biome.
    biome: Biome,
    /// Whether it's in a river or on its banks ([`in_river`]).
    in_river: bool,
    /// The biome's share of its blend (0.5 in a river, as TFC has it).
    weight: f64,
    /// Its height from the noise (a crater lake's water included).
    height: i32,
    /// Its height before the volcanoes, cut to a whole block.
    pre_volcanic_height: i32,
    /// The water over it, before any volcano's.
    water: ColumnWater,
    /// What's open under its ground before the caves, if anything.
    hollow: Option<Hollow>,
}

/// How far under a column's ground the floors inside a hollow get a surface: as deep as TFC's
/// surface builders go.
const FLOOR_REACH: i32 = 20;

/// How many blocks of a crater lake's bed no noise cave may cut: TFC lays them after
/// carving.
const LAKE_BED: usize = 6;

/// A column's height as its top solid block, kept inside the world whatever the noise
/// does.
fn whole_height(column: &Column) -> i32 {
    (column.height.floor() as i32).clamp(MIN_Y, MAX_Y)
}

/// One column of a chunk as the noise gives it, before its blocks are generated: see
/// [`ChunkGenerator::surface_columns`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceColumn {
    /// Its top solid block (TFC y).
    pub height: i32,
    /// The water that fills it above the ground, below sea level.
    pub water: ColumnWater,
}

/// Every column of a chunk, indexed `[z][x]` (local).
pub type ChunkSurface = [[SurfaceColumn; 16]; 16];

/// The ground around one chunk, for features that look past its edges (boulders): the
/// chunk's own blocks, and the 8 chunks around it from the noise alone
/// ([`ChunkGenerator::surface_heights`]; their rock maps for the surface rock). Each
/// neighbour is worked out the first time it's asked about, then kept.
///
/// A neighbour's columns count as solid up to their surface (the floor, in a cenote that's open
/// to the sky) and water from there to the
/// sea: its caves don't exist yet, so one that opens at the surface there isn't seen.
struct NearbyGround<'a> {
    generator: &'a ChunkGenerator,
    proto: &'a TerrainChunk,
    chunk: (i32, i32),
    columns: RefCell<HashMap<(i32, i32), ChunkSurface>>,
    /// Neighbours' terrain, for the few things that ask for it ([`Ground::real_block`]).
    protos: RefCell<HashMap<(i32, i32), TerrainChunk>>,
    rocks: RefCell<HashMap<(i32, i32), ChunkRocks<'a>>>,
}

impl<'a> NearbyGround<'a> {
    /// The ground around chunk `(chunk_x, chunk_z)`.
    ///
    /// * `generator`: The generator, for the chunks around it.
    /// * `proto`: The chunk, from [`ChunkGenerator::generate_proto`].
    /// * `chunk_x`, `chunk_z`: Its position, in chunks.
    fn new(
        generator: &'a ChunkGenerator,
        proto: &'a TerrainChunk,
        chunk_x: i32,
        chunk_z: i32,
    ) -> Self {
        Self {
            generator,
            proto,
            chunk: (chunk_x, chunk_z),
            columns: RefCell::default(),
            protos: RefCell::default(),
            rocks: RefCell::default(),
        }
    }

    /// A column in one of the chunks around this one, from the noise.
    ///
    /// * `chunk`: The chunk, in chunks.
    /// * `lx`, `lz`: The column in it.
    fn neighbour_column(&self, chunk: (i32, i32), (lx, lz): (usize, usize)) -> SurfaceColumn {
        self.columns
            .borrow_mut()
            .entry(chunk)
            .or_insert_with(|| self.generator.surface_columns(chunk.0, chunk.1))[lz][lx]
    }

    /// The chunk a column is in, and the column's local position in it.
    fn split(x: i32, z: i32) -> ((i32, i32), (usize, usize)) {
        let w = CHUNK_WIDTH;
        (
            (x.div_euclid(w), z.div_euclid(w)),
            (x.rem_euclid(w) as usize, z.rem_euclid(w) as usize),
        )
    }
}

impl Ground for NearbyGround<'_> {
    fn height(&self, x: i32, z: i32) -> i32 {
        let (chunk, (lx, lz)) = Self::split(x, z);
        if chunk == self.chunk {
            return self.proto.height(lx, lz);
        }
        self.neighbour_column(chunk, (lx, lz)).height
    }

    fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        match self.block(x, y, z) {
            Some(block) => !matches!(block, TerrainBlock::Air | TerrainBlock::Water(_)),
            None => y <= self.height(x, z),
        }
    }

    fn fluid(&self, x: i32, y: i32, z: i32) -> Option<Fluid> {
        if let Some(block) = self.block(x, y, z) {
            return match block {
                TerrainBlock::Water(fluid) => Some(fluid),
                _ => None,
            };
        }
        let (chunk, local) = Self::split(x, z);
        let column = self.neighbour_column(chunk, local);
        if y > column.height {
            column.water.over(y, column.height)
        } else {
            None
        }
    }

    fn world_surface(&self, x: i32, z: i32) -> i32 {
        let (chunk, local) = Self::split(x, z);
        if chunk != self.chunk {
            let column = self.neighbour_column(chunk, local);
            return (column.height + 1).max(column.water.level);
        }
        // Past the water of a crater lake, if the column is in one.
        let mut y = (self.height(x, z) + 1).max(SEA_LEVEL_Y);
        while self.water(x, y, z) {
            y += 1;
        }
        y
    }

    fn block(&self, x: i32, y: i32, z: i32) -> Option<TerrainBlock> {
        let (chunk, (lx, lz)) = Self::split(x, z);
        let ly = y - MIN_Y;
        (chunk == self.chunk && (0..WORLD_HEIGHT as i32).contains(&ly))
            .then(|| self.proto.get(lx, ly as usize, lz))
    }

    fn real_block(&self, x: i32, y: i32, z: i32) -> Option<(TerrainBlock, Option<Fluid>)> {
        let ly = y - MIN_Y;
        if !(0..WORLD_HEIGHT as i32).contains(&ly) {
            return None;
        }
        let (chunk, (lx, lz)) = Self::split(x, z);
        let block = if chunk == self.chunk {
            self.proto.get(lx, ly as usize, lz)
        } else {
            self.protos
                .borrow_mut()
                .entry(chunk)
                .or_insert_with(|| self.generator.generate_proto(chunk.0, chunk.1))
                .get(lx, ly as usize, lz)
        };
        let fluid = match block {
            TerrainBlock::Water(fluid) => Some(fluid),
            _ => None,
        };
        Some((block, fluid))
    }

    fn surface_rock(&self, x: i32, z: i32) -> Rock {
        let (chunk, _) = Self::split(x, z);
        let mut cache = self.rocks.borrow_mut();
        let rocks = cache.entry(chunk).or_insert_with(|| {
            ChunkRocks::gather(
                self.generator.rock_stack.as_ref(),
                &self.generator.rock_noises,
                CHUNK_WIDTH * chunk.0,
                CHUNK_WIDTH * chunk.1,
            )
        });
        // TFC's `generateSurfaceRock`: the rock at y 0 of a column whose surface is at 0.
        rocks.column(x, z, 0).rock_at(0)
    }

    fn tide(&self, x: i32, z: i32) -> f64 {
        self.generator.shores.tide(x, z)
    }
}

/// Wakes the water and lava that meets a cave's air, so it flows in once the chunk loads:
/// the caves' own, and whatever else they cut in under or beside (a lake's or a flooded
/// hollow's water, which would otherwise stand round a pocket of air for good).
///
/// Departure: TFC picks these by how close two aquifers are
/// (`shouldScheduleFluidUpdate`), and sees past the chunk.
///
/// * `chunk`: The chunk, carved.
/// * `mask`: The cells the caves carved.
fn wake_cave_fluids(chunk: &mut TerrainChunk, mask: &CarvingMask) {
    let fluid = |chunk: &TerrainChunk, x, y, z| {
        matches!(
            chunk.get(x, y, z),
            TerrainBlock::Water(_) | TerrainBlock::Lava
        )
    };
    let w = CHUNK_WIDTH as usize;
    let mut waking = std::collections::BTreeSet::new();
    for (x, y, z) in mask.iter() {
        if fluid(chunk, x, y, z) {
            if chunk.open_beside(x, y, z, false) {
                waking.insert((x, y, z));
            }
        } else if chunk.get(x, y, z) == TerrainBlock::Air {
            // What could pour in: from above or from a side. One before 0 wraps round.
            let beside = [
                (x, y + 1, z),
                (x.wrapping_sub(1), y, z),
                (x + 1, y, z),
                (x, y, z.wrapping_sub(1)),
                (x, y, z + 1),
            ];
            waking.extend(
                beside.into_iter().filter(|&(x, y, z)| {
                    x < w && y < WORLD_HEIGHT && z < w && fluid(chunk, x, y, z)
                }),
            );
        }
    }
    for (x, y, z) in waking {
        chunk.wake_fluid(x, y, z);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::Surface;

    /// TerrainBlock::GRASS on 3 dirt, no subsoil.
    const SOIL: Surface = Surface::new(TerrainBlock::GRASS, TerrainBlock::DIRT, 4);
    /// Gravel 2 deep.
    const SEABED_GRAVEL: Surface = Surface::new(Gravel, Gravel, 2);
    use TerrainBlock::*;

    // ---- constants ----

    #[test]
    fn world_spans_tfc_heights() {
        assert_eq!(MIN_Y, -64);
        assert_eq!(MAX_Y, 319);
        assert_eq!(SEA_LEVEL_Y, 63);
    }

    // ---- block_at ----

    #[test]
    fn soil_column_matches_the_doc_example() {
        let at = |y| block_at(y, 70, SOIL, Fluid::Fresh);
        assert_eq!(at(71), Air);
        assert_eq!(at(70), TerrainBlock::GRASS);
        assert_eq!(at(69), TerrainBlock::DIRT);
        assert_eq!(at(67), TerrainBlock::DIRT);
        assert_eq!(at(66), Stone);
        assert_eq!(at(MIN_Y), Stone);
    }

    #[test]
    fn subsoil_column_matches_the_doc_example() {
        let at = |y| block_at(y, 70, SOIL.with_subsoil(Gravel, 2), Fluid::Fresh);
        assert_eq!(at(70), TerrainBlock::GRASS);
        assert_eq!(at(67), TerrainBlock::DIRT);
        assert_eq!(at(66), Gravel);
        assert_eq!(at(65), Gravel);
        assert_eq!(at(64), Stone);
    }

    #[test]
    fn the_water_is_whichever_the_column_holds() {
        let at = |y| block_at(y, 40, SEABED_GRAVEL, Fluid::Salt);
        assert_eq!(at(SEA_LEVEL_Y - 1), Water(Fluid::Salt));
        assert_eq!(at(41), Water(Fluid::Salt));
        assert_eq!(at(SEA_LEVEL_Y), Air);
    }

    /// Biome weights from a list.
    fn weights(entries: &[(Biome, f64)]) -> BiomeWeights {
        let mut w = BiomeWeights::default();
        for &(biome, weight) in entries {
            w.add(biome, weight);
        }
        w
    }

    /// A column of a biome at a height.
    fn column(biome: Biome, height: f64) -> Column {
        Column {
            height,
            biome,
            pre_volcanic_height: height,
            pre_river_height: height,
            shore: None,
        }
    }

    #[test]
    fn the_sea_is_salt_and_inland_water_is_fresh() {
        let sea = weights(&[(Biome::Ocean, 1.0)]);
        assert_eq!(
            water_at(&sea, &column(Biome::Ocean, 40.0), None),
            Fluid::Salt
        );
        let inland = weights(&[(Biome::Plains, 0.6), (Biome::Lake, 0.4)]);
        assert_eq!(
            water_at(&inland, &column(Biome::Lake, 55.0), None),
            Fluid::Fresh
        );
    }

    #[test]
    fn low_ground_by_the_sea_is_salt_even_in_a_fresh_biome() {
        // A twentieth of ocean in the blend is enough, at or below sea level.
        let coast = weights(&[(Biome::Plains, 0.95), (Biome::Ocean, 0.05)]);
        assert_eq!(
            water_at(&coast, &column(Biome::Plains, 60.0), None),
            Fluid::Salt
        );
        // A little less ocean, and plains strong enough: fresh.
        let inland = weights(&[(Biome::Plains, 0.96), (Biome::Ocean, 0.04)]);
        assert_eq!(
            water_at(&inland, &column(Biome::Plains, 60.0), None),
            Fluid::Fresh
        );
    }

    #[test]
    fn where_no_biome_is_strong_a_salty_neighbour_makes_it_salt() {
        // TFC's guard against fresh rings at the shore: plains at under half the weight,
        // with a shore in the blend, holds salt water; at over half, fresh.
        let weak = weights(&[
            (Biome::Plains, 0.45),
            (Biome::Hills, 0.45),
            (Biome::Shore, 0.1),
        ]);
        assert_eq!(
            water_at(&weak, &column(Biome::Plains, 70.0), None),
            Fluid::Salt
        );
        let strong = weights(&[
            (Biome::Plains, 0.6),
            (Biome::Hills, 0.3),
            (Biome::Shore, 0.1),
        ]);
        assert_eq!(
            water_at(&strong, &column(Biome::Plains, 70.0), None),
            Fluid::Fresh
        );
    }

    #[test]
    fn a_river_stays_fresh_down_to_the_sea() {
        // A river through a salt marsh, just at sea level: fresh, though the marsh is
        // salty. Away from the river, the marsh is salt.
        let marsh = weights(&[(Biome::SaltMarsh, 0.7), (Biome::Plains, 0.3)]);
        let river = RiverInfo {
            dist_sq: 4.0,
            width_sq: 16.0,
            flow: crate::flow::Flow::E,
        };
        let here = column(Biome::SaltMarsh, 62.0);
        assert_eq!(water_at(&marsh, &here, Some(&river)), Fluid::Fresh);
        assert_eq!(water_at(&marsh, &here, None), Fluid::Salt);
        let far = RiverInfo {
            dist_sq: 20.0,
            width_sq: 16.0,
            flow: crate::flow::Flow::E,
        };
        assert_eq!(
            water_at(&marsh, &here, Some(&far)),
            Fluid::Salt,
            "past 1.1 widths"
        );
    }

    #[test]
    fn water_fills_up_to_sea_level_over_low_ground() {
        let at = |y| block_at(y, 40, SEABED_GRAVEL, Fluid::Fresh);
        assert_eq!(at(SEA_LEVEL_Y), Air);
        assert_eq!(at(SEA_LEVEL_Y - 1), Water(Fluid::Fresh));
        assert_eq!(at(41), Water(Fluid::Fresh));
        assert_eq!(at(40), Gravel);
        assert_eq!(at(39), Gravel);
        assert_eq!(at(38), Stone);
    }

    #[test]
    fn no_water_above_land() {
        for y in 71..=MAX_Y {
            assert_eq!(block_at(y, 70, SOIL, Fluid::Fresh), Air, "y {y}");
        }
    }

    #[test]
    fn depth_one_surface_is_just_the_top_block() {
        let cap = Surface::new(TerrainBlock::Snow, TerrainBlock::Stone, 1);
        let at = |y| block_at(y, 200, cap, Fluid::Fresh);
        assert_eq!(at(200), Snow);
        assert_eq!(at(199), Stone);
    }

    #[test]
    fn column_counts_add_up() {
        // Every y gets exactly one block, and the soil band is `depth` blocks.
        let counts = |block| {
            (MIN_Y..=MAX_Y)
                .filter(|&y| block_at(y, 100, SOIL, Fluid::Fresh) == block)
                .count()
        };
        assert_eq!(counts(TerrainBlock::GRASS), 1);
        assert_eq!(counts(TerrainBlock::DIRT), 3);
        assert_eq!(counts(Water(Fluid::Fresh)), 0);
        assert_eq!(
            counts(TerrainBlock::GRASS) + counts(TerrainBlock::DIRT) + counts(Stone) + counts(Air),
            WORLD_HEIGHT
        );
    }

    // ---- TerrainChunk ----

    #[test]
    fn terrain_chunk_get_set_round_trip() {
        let mut c = TerrainChunk::new();
        assert_eq!(c.get(3, 200, 7), Air);
        c.set(3, 200, 7, Sand);
        assert_eq!(c.get(3, 200, 7), Sand);
        assert_eq!(c.get(4, 200, 7), Air);
        assert_eq!(c.get(3, 201, 7), Air);
        c.set_height(15, 15, 99);
        assert_eq!(c.height(15, 15), 99);
        assert_eq!(c.height(0, 0), MIN_Y);
    }

    // ---- ChunkGenerator ----

    fn generator() -> &'static ChunkGenerator {
        static GENERATOR: std::sync::OnceLock<ChunkGenerator> = std::sync::OnceLock::new();
        GENERATOR.get_or_init(|| ChunkGenerator::new(42))
    }

    #[test]
    fn generated_chunks_record_each_columns_climate() {
        let g = generator();
        let chunk = g.generate_proto(3, -2);
        let climate = ChunkClimate::gather(&g.regions, 48, -32);
        for (x, z) in [(0, 0), (15, 0), (7, 9), (15, 15)] {
            assert_eq!(
                chunk.climate(x, z),
                climate.at(48 + x as i32, -32 + z as i32),
                "({x}, {z})"
            );
        }
    }

    #[test]
    fn generator_is_shareable_between_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ChunkGenerator>();
    }

    #[test]
    fn generated_columns_agree_with_their_heights() {
        let chunk = generator().generate(3, -2);
        for z in 0..16 {
            for x in 0..16 {
                let h = chunk.height(x, z);
                assert!((MIN_Y..=MAX_Y).contains(&h));
                let top = (h - MIN_Y) as usize;
                assert_ne!(chunk.get(x, top, z), Air, "top solid block at ({x}, {z})");
                assert_ne!(
                    chunk.get(x, top, z),
                    Water(Fluid::Fresh),
                    "top solid block at ({x}, {z})"
                );
                if top + 1 < WORLD_HEIGHT {
                    // Nothing on the ground but what lies under water, holding it:
                    // water plants, kelp, shells.
                    let above = chunk.get(x, top + 1, z);
                    let under_water = chunk.fluid(x, top + 1, z).is_some();
                    assert!(
                        matches!(above, Air | Water(_)) || under_water,
                        "above the surface at ({x}, {z}): {above:?}"
                    );
                }
                let bottom = chunk.get(x, 0, z);
                assert!(
                    matches!(bottom, Rock(_, RockForm::Raw)),
                    "bottom of the world at ({x}, {z}): {bottom:?}"
                );
                assert_eq!(
                    chunk.get(x, WORLD_HEIGHT - 1, z),
                    Air,
                    "top of the world at ({x}, {z})"
                );
            }
        }
    }

    #[test]
    fn local_rock_swaps_only_the_stand_ins() {
        let basalt = || crate::rock::Rock::Basalt;
        assert_eq!(
            local_rock(Stone, basalt),
            Rock(crate::rock::Rock::Basalt, RockForm::Raw)
        );
        assert_eq!(
            local_rock(Gravel, basalt),
            Rock(crate::rock::Rock::Basalt, RockForm::Gravel)
        );
        assert_eq!(local_rock(Sand, basalt), BlackSand);
        assert_eq!(local_rock(Sand, || crate::rock::Rock::Chalk), WhiteSand);
        for block in [
            Air,
            Water(Fluid::Fresh),
            TerrainBlock::GRASS,
            TerrainBlock::DIRT,
            TerrainBlock::MUD,
            YellowSand,
            RedSandstone,
        ] {
            assert_eq!(
                local_rock(block, || panic!("no rock needed for {block:?}")),
                block
            );
        }
    }

    #[test]
    fn caves_below_the_lava_level_are_full_of_lava() {
        let chunk = generator().generate_proto(8, 8);
        let level = (LAVA_LEVEL_Y - MIN_Y) as usize;
        let mut lava = 0;
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
            for y in 0..WORLD_HEIGHT {
                match chunk.get(x, y, z) {
                    TerrainBlock::Lava => {
                        assert!(y < level, "lava at {y}");
                        lava += 1;
                    }
                    TerrainBlock::Air => assert!(y >= level, "air at {y}"),
                    _ => {}
                }
            }
        }
        assert!(lava > 0, "no caves this deep here");
    }

    #[test]
    fn a_river_is_only_near_the_chunks_round_it() {
        // Seed 42's river along z = -190.
        assert!(generator().river_nearby(11, -12));
        assert!(generator().river_nearby(11, -10), "the next chunk but one");
        assert!(!generator().river_nearby(200, 40), "no river in sight");
    }

    #[test]
    fn biomes_near_agrees_with_biome_nearby() {
        for (cx, cz) in [(0, 0), (30, -18), (-12, 7)] {
            let near = generator().biomes_near(cx, cz);
            for has in [
                has_ore_deposits,
                has_soil_discs,
                Biome::has_rivers,
                Biome::is_salty,
            ] {
                let there = generator().biome_nearby(cx, cz, has);
                assert_eq!(near.iter().any(|&b| has(b)), there, "{cx}, {cz}");
            }
        }
    }

    #[test]
    fn generated_chunks_have_no_stand_ins_left() {
        // Everything the surface rules call stone, gravel or sand becomes the local rock's.
        for (cx, cz) in [(-5, 9), (40, -7), (-20, 13)] {
            let chunk = generator().generate(cx, cz);
            for z in 0..16 {
                for x in 0..16 {
                    for y in 0..WORLD_HEIGHT {
                        let block = chunk.get(x, y, z);
                        assert!(
                            !matches!(block, Stone | Gravel | Sand),
                            "({x}, {y}, {z}) in ({cx}, {cz}): {block:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn generation_is_deterministic() {
        let a = generator().generate(-5, 9);
        let b = ChunkGenerator::new(42).generate(-5, 9);
        for z in 0..16 {
            for x in 0..16 {
                assert_eq!(a.height(x, z), b.height(x, z));
            }
        }
        assert!(a.blocks == b.blocks);
    }

    #[test]
    fn neighbouring_chunks_meet_without_a_cliff() {
        // Blending makes heights continuous, so the columns either side of a chunk
        // border should be close.
        let (a, b) = (generator().generate(0, 0), generator().generate(1, 0));
        for z in 0..16 {
            let step = (a.height(15, z) - b.height(0, z)).abs();
            assert!(step <= 4, "step of {step} between chunks at z {z}");
        }
    }

    #[test]
    fn column_without_rivers_matches_sample_column() {
        let g = generator();
        let mut w = BiomeWeights::default();
        w.add(Biome::Hills, 0.3);
        w.add(Biome::Shore, 0.3);
        w.add(Biome::Ocean, 0.4);
        // No rivers nearby: exactly the shore step's result.
        let c = g.column(&w, &ChunkRivers::default(), 100, -200);
        let expected = sample_column(
            &w,
            |b| g.heights.noise(b).get(100.0, -200.0),
            &g.shores,
            100,
            -200,
        );
        assert_eq!(c, expected);
    }

    /// The column at block `(x, z)`, worked out as `generate_proto` does.
    fn column_at(g: &ChunkGenerator, x: i32, z: i32) -> Column {
        let (min_x, min_z) = (x.div_euclid(16) * 16, z.div_euclid(16) * 16);
        let area = chunk_biome_area(g.stack.as_ref(), min_x, min_z);
        let blend = blend_chunk(
            |x, z| area.get(block_to_quart(x), block_to_quart(z)),
            min_x,
            min_z,
        );
        let rivers = g.rivers_near(min_x, min_z);
        g.column(&blend.column(x - min_x, z - min_z), &rivers, x, z)
    }

    #[test]
    fn a_cinder_cone_rises_out_of_the_canyons() {
        // Seed 42's nearest cinder cone stands in canyons on limestone-like rock, its top
        // around (767, -386).
        let g = generator();
        let (x, z) = (767, -386);
        let top = column_at(g, x, z);
        assert_eq!(top.biome, Biome::DolineCanyons);
        assert!(top.height > 100.0, "the cone's top is at {}", top.height);
        assert!(
            top.height - top.pre_volcanic_height > 10.0,
            "the cone barely rises: {} over {}",
            top.height,
            top.pre_volcanic_height
        );
        assert!(top.surface_integrity_depth() >= 30);
        assert_eq!(
            g.generate_proto(x.div_euclid(16), z.div_euclid(16))
                .height(x.rem_euclid(16) as usize, z.rem_euclid(16) as usize),
            top.height.floor() as i32,
            "the chunk has the cone's height"
        );
        // Far from any cell's feature, nothing changes.
        let plain = column_at(g, 100, -200);
        assert_eq!(plain.height, plain.pre_volcanic_height);
        assert_eq!(plain.surface_integrity_depth(), 0);
    }

    #[test]
    fn surface_integrity_depth_is_three_times_the_whole_blocks_raised() {
        let column = |height, pre_volcanic_height| Column {
            height,
            biome: Biome::Plains,
            pre_volcanic_height,
            pre_river_height: pre_volcanic_height,
            shore: None,
        };
        assert_eq!(column(80.9, 70.0).surface_integrity_depth(), 30);
        assert_eq!(column(70.5, 70.0).surface_integrity_depth(), 0);
        assert_eq!(column(60.0, 70.0).surface_integrity_depth(), 0);
    }

    #[test]
    fn shield_volcanoes_tower_over_their_islands() {
        // Seed 42's nearest active shield volcano, around (-2400, 3230).
        let g = generator();
        let peak = (-2410..-2390)
            .step_by(4)
            .flat_map(|x| (3220..3240).step_by(4).map(move |z| (x, z)))
            .map(|(x, z)| column_at(g, x, z))
            .filter(|c| c.biome == Biome::ActiveShieldVolcano)
            .map(|c| c.height)
            .fold(f64::MIN, f64::max);
        assert!(peak > SEA_LEVEL + 90.0, "the volcano only reaches {peak}");
    }

    #[test]
    fn rivers_cut_water_filled_channels_into_land() {
        // Somewhere in seed 42's first few thousand blocks, a river runs through land:
        // a column under sea level (so it's water) beside the river, with dry land
        // within a few river widths of it.
        let g = generator();
        let mut found = false;
        'search: for cz in -24..24 {
            for cx in -24..24 {
                let (min_x, min_z) = (cx * 64, cz * 64);
                let rivers = g.rivers_near(min_x, min_z);
                for (x, z) in [(min_x, min_z), (min_x + 8, min_z + 8)] {
                    let Some(info) = rivers.info_at(x, z) else {
                        continue;
                    };
                    if info.norm_dist_sq() > 0.2 {
                        continue;
                    }
                    let area = chunk_biome_area(g.stack.as_ref(), min_x, min_z);
                    let blend = blend_chunk(
                        |x, z| area.get(block_to_quart(x), block_to_quart(z)),
                        min_x,
                        min_z,
                    );
                    let weights = blend.column(x - min_x, z - min_z);
                    let carved = g.column(&weights, &rivers, x, z).height;
                    let uncarved = g.column(&weights, &ChunkRivers::default(), x, z).height;
                    if uncarved > SEA_LEVEL + 3.0 && carved < SEA_LEVEL {
                        found = true;
                        break 'search;
                    }
                }
            }
        }
        assert!(found, "no river channel cut through land near the origin");
    }

    #[test]
    fn veins_put_small_ore_holding_water_on_a_shallow_sea_floor() {
        // Seed 42's chunk (-6, -5) has shallow water over a vein. (Seaweed holds the sea's water there
        // too.)
        let chunk = generator().generate(-6, -5);
        let held: Vec<_> = chunk
            .waterlogged()
            .filter(|&([x, y, z], _)| matches!(chunk.get(x, y, z), TerrainBlock::SmallOre(_)))
            // Not the ore on the floors of flooded caves, in fresh water.
            .filter(|&([x, y, z], _)| y as i32 + MIN_Y >= chunk.height(x, z))
            .collect();
        assert!(!held.is_empty());
        for ([x, y, z], fluid) in held {
            assert_eq!(fluid, Fluid::Salt, "the sea's own water");
            assert_eq!(y as i32 + MIN_Y, chunk.height(x, z) + 1, "on the sea floor");
            assert!((y as i32 + MIN_Y) < SEA_LEVEL_Y, "under the sea");
        }
    }

    #[test]
    fn a_big_river_wets_the_chunks_beside_it() {
        // Seed 42: a wide river runs along z = -190. Chunk (5, -12) is beside it, and
        // chunks (4, -12) and (5, -12) share a corner, so they agree on its value.
        let near = generator().generate_proto(5, -12).base_groundwater();
        let west = generator().generate_proto(4, -12).base_groundwater();
        assert!(
            near.corners().iter().flatten().all(|&v| v > 100.0),
            "{near:?}"
        );
        assert_eq!(west.corners()[1], near.corners()[0]);
        // Its columns' climates include it.
        let chunk = generator().generate_proto(5, -12);
        let column = chunk.climate(0, 0);
        assert_eq!(column.base_groundwater, near.at(0, 0));
        // Far from any river there's none.
        assert!(
            generator()
                .generate_proto(20, 20)
                .base_groundwater()
                .is_none()
        );
    }

    #[test]
    fn flooding_rivers_lay_fluvisol() {
        // Seed 42: wide rivers with seasonal rain round chunk (34, -40), but the
        // rivers' own beds and banks are gravel and sand.
        let chunk = generator().generate_proto(34, -40);
        let fluvisol = (0..16usize)
            .flat_map(|x| (0..16usize).map(move |z| (x, z)))
            .filter(|&(x, z)| {
                let y = (chunk.height(x, z) - MIN_Y) as usize;
                matches!(
                    chunk.get(x, y, z),
                    TerrainBlock::Soil(_, crate::soil::Soil::Fluvisol)
                )
            })
            .count();
        assert!(fluvisol > 50, "{fluvisol} fluvisol columns");
    }

    #[test]
    fn hot_wet_land_grows_peat_and_cold_open_land_mollisol() {
        use crate::soil::Soil;
        let count = |chunk: &TerrainChunk, test: &dyn Fn(TerrainBlock) -> bool| {
            (0..16 * WORLD_HEIGHT * 16)
                .filter(|&i| {
                    test(chunk.get(i % 16, i / 16 % WORLD_HEIGHT, i / (16 * WORLD_HEIGHT)))
                })
                .count()
        };
        // Seed 42: peat at chunk (318, 213), around (5095, 68, 3411); mollisol at chunk
        // (40, -240), around (649, 69, -3828).
        let peat = generator().generate(318, 213);
        assert!(count(&peat, &|b| b == TerrainBlock::PeatGrass) > 0);
        assert!(count(&peat, &|b| b == TerrainBlock::Peat) > 0);
        let mollisol = generator().generate(40, -240);
        assert!(
            count(&mollisol, &|b| matches!(
                b,
                TerrainBlock::Soil(_, Soil::Mollisol)
            )) > 50
        );
    }

    #[test]
    fn the_far_frozen_north_has_powder_snow() {
        // Seed 42: a drift in an ice sheet at chunk (-508, -536).
        let chunk = generator().generate(-508, -536);
        let drifts = (0..16 * WORLD_HEIGHT * 16)
            .filter(|&i| {
                chunk.get(i % 16, i / 16 % WORLD_HEIGHT, i / (16 * WORLD_HEIGHT))
                    == TerrainBlock::PowderSnow
            })
            .count();
        assert!(drifts > 100, "{drifts}");
    }

    #[test]
    fn karst_rock_grows_pavements_and_stone_forests() {
        // Seed 42: a burren at chunk (388, -188) and a shilin at (389, 136).
        let g = generator();
        assert_eq!(g.biomes_near(388, -188), [Biome::BurrenPlains]);
        let burren = g.generate_proto(388, -188);
        let is_raw = |block| matches!(block, TerrainBlock::Rock(_, RockForm::Raw));
        let mut bare = 0;
        for (x, z) in (0..256).map(|i| (i % 16, i / 16)) {
            let y = (burren.height(x, z) - MIN_Y) as usize;
            assert!(is_raw(burren.get(x, y - 1, z)), "dirt at ({x}, {z})");
            bare += usize::from(is_raw(burren.get(x, y, z)));
        }
        assert!((1..256).contains(&bare), "{bare} of 256 columns bare");

        assert_eq!(g.biomes_near(389, 136), [Biome::ShilinHills]);
        let shilin = g.generate_proto(389, 136);
        let heights = (0..256).map(|i| shilin.height(i % 16, i / 16));
        let (low, high) = (heights.clone().min().unwrap(), heights.max().unwrap());
        assert!(high - low >= 6, "walls from {low} to {high}");
    }

    #[test]
    fn cenotes_are_flooded_holes_that_neighbours_see_the_same() {
        // Seed 42: the edge of a cenote in canyons, at chunk (50, -14).
        let g = generator();
        let chunk = g.generate_proto(50, -14);
        let columns = g.surface_columns(50, -14);
        let (mut holes, mut under_roofs, mut fallen) = (0, 0, 0);
        for (x, z) in (0..256).map(|i| (i % 16, i / 16)) {
            let height = chunk.height(x, z);
            assert_eq!(columns[z][x].height, height, "({x}, {z})");
            let at = |y: i32| chunk.get(x, (y - MIN_Y) as usize, z);
            // But for a roof of earth one thick, which erosion takes away.
            fallen += usize::from(at(height).is_water() || at(height) == TerrainBlock::Air);
            // The hills round it are all over the sea.
            if height < SEA_LEVEL_Y - 5 {
                holes += 1;
                // Water, or a cave spike standing in it.
                let dry = (height + 1..SEA_LEVEL_Y).find(|&y| at(y) == TerrainBlock::Air);
                assert_eq!(dry, None, "({x}, {z})");
                assert_eq!(at(SEA_LEVEL_Y), TerrainBlock::Air);
            }
            let wet_cave = (40..height).find(|&y| at(y).is_water());
            if let Some(y) = wet_cave {
                under_roofs += 1;
                assert!(chunk.carved().get(x, (y - MIN_Y) as usize, z), "({x}, {z})");
            }
        }
        assert!(holes > 20, "{holes} columns of hole");
        assert!(under_roofs > 0, "nothing reaches in under the edge");
        assert!(fallen < 10, "{fallen} columns with no ground");
    }

    #[test]
    fn sea_stacks_stand_over_the_sea_and_neighbours_see_the_same() {
        // Seed 42: a stack at (222, 80, 1791), narrower at its foot than its head.
        let g = generator();
        let chunk = g.generate_proto(13, 111);
        let columns = g.surface_columns(13, 111);
        let (mut heads, mut feet) = (0, 0);
        for (x, z) in (0..256).map(|i| (i % 16, i / 16)) {
            let height = chunk.height(x, z);
            assert_eq!(columns[z][x].height, height, "({x}, {z})");
            heads += usize::from(height > 74);
            feet += usize::from(
                height > 74 && chunk.get(x, (66 - MIN_Y) as usize, z) != TerrainBlock::Air,
            );
        }
        assert!(feet > 20, "{feet} columns of stack");
        assert!(heads > feet + 20, "{heads} wide over {feet}");
    }

    #[test]
    fn rivers_run_through_mountains_in_tunnels() {
        // Seed 42: under a mountain at chunk (504, 2), around (8064, 62, 46).
        let g = generator();
        let chunk = g.generate_proto(504, 2);
        let mut flowing = 0;
        for (x, z) in (0..256).map(|i| (i % 16, i / 16)) {
            assert!(chunk.height(x, z) > 100, "({x}, {z}) is out in the open");
            let at = |y: i32| chunk.get(x, (y - MIN_Y) as usize, z);
            let river = matches!(at(SEA_LEVEL_Y - 1), TerrainBlock::Water(Fluid::River(_)));
            if river {
                flowing += 1;
                // Room for a boat.
                assert_eq!(at(SEA_LEVEL_Y), TerrainBlock::Air, "({x}, {z})");
                assert!(chunk.carved().get(x, (SEA_LEVEL_Y - MIN_Y) as usize, z));
            }
        }
        assert!(flowing > 100, "{flowing} columns of river");
    }

    #[test]
    fn plateau_lakes_have_flooded_caves_round_them() {
        // Seed 42: chunk (136, 56), around (2191, 66, 911).
        let g = generator();
        assert!(g.biomes_near(136, 56).contains(&Biome::PlateauLake));
        let chunk = g.generate_proto(136, 56);
        let (mut air, mut water) = (0, 0);
        for (x, z) in (0..256).map(|i| (i % 16, i / 16)) {
            for y in 50..chunk.height(x, z) {
                match chunk.get(x, (y - MIN_Y) as usize, z) {
                    TerrainBlock::Air => air += 1,
                    TerrainBlock::Water(_) => {
                        water += 1;
                        assert!(y < SEA_LEVEL_Y);
                    }
                    _ => {}
                }
            }
        }
        assert!(air > 500 && water > 500, "{air} of air, {water} of water");
    }

    #[test]
    fn karst_towers_stand_out_of_the_sea() {
        // Seed 42: a tower in a bay at chunk (373, 538), around (5976, 98, 8616).
        let g = generator();
        assert!(g.biomes_near(373, 538).contains(&Biome::TowerKarstBay));
        let chunk = g.generate_proto(373, 538);
        let heights = (0..256).map(|i| chunk.height(i % 16, i / 16));
        let (low, high) = (heights.clone().min().unwrap(), heights.max().unwrap());
        assert!(low < SEA_LEVEL_Y - 10 && high > 90, "{low} to {high}");
    }

    #[test]
    fn marshes_have_mud_of_the_local_soil_and_the_sea_floor_fluvisol_mud() {
        use crate::soil::{Soil, SoilBlock};
        // Seed 42: lowlands by the river at chunk (8, -15), around (136, 61, -232).
        let chunk = generator().generate(8, -15);
        let mut muds = std::collections::HashSet::new();
        for i in 0..16 * WORLD_HEIGHT * 16 {
            let (x, y, z) = (i % 16, i / 16 % WORLD_HEIGHT, i / (16 * WORLD_HEIGHT));
            if let TerrainBlock::Soil(SoilBlock::Mud, soil) = chunk.get(x, y, z) {
                muds.insert(soil);
            }
        }
        assert!(muds.contains(&Soil::Entisol), "{muds:?}");
    }

    #[test]
    fn warm_reef_seas_grow_coral() {
        use crate::coral::CoralForm;
        // Seed 42: a warm reef round chunk (44, 179), around (704, 55, 2866).
        let chunk = generator().generate(44, 179);
        let (mut blocks, mut tops, mut walls) = (0, 0, 0);
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..WORLD_HEIGHT {
                    match chunk.get(x, y, z) {
                        TerrainBlock::CoralBlock(_) => {
                            blocks += 1;
                            assert_eq!(chunk.fluid(x, y, z), None, "coral blocks hold no water");
                            assert!((y as i32 + MIN_Y) < SEA_LEVEL_Y - 1, "under the sea");
                        }
                        TerrainBlock::Coral(_, form) => {
                            match form {
                                CoralForm::WallFan(_) => walls += 1,
                                _ => tops += 1,
                            }
                            assert_eq!(chunk.fluid(x, y, z), Some(Fluid::Salt), "{form:?}");
                        }
                        _ => {}
                    }
                }
            }
        }
        assert!(
            blocks > 100 && tops > 10 && walls > 50,
            "{blocks} {tops} {walls}"
        );
        // A cold reef biome grows none: chunk (80, -96) is about 0 °C.
        let cold = generator().generate(80, -96);
        assert!((0..16).all(|x| (0..16).all(|z| {
            (0..WORLD_HEIGHT).all(|y| !matches!(cold.get(x, y, z), TerrainBlock::CoralBlock(_)))
        })));
    }

    #[test]
    fn the_sea_and_fresh_water_grow_their_own_plants() {
        // Seed 42: gutweed in the sea at chunk (-12, -12); pickerelweed, coontail and the
        // like in fresh water at chunk (5, -12), around (91, 62, -192). (The big river
        // there wets the ground: on rainfall alone it grew cattails.)
        let plants = |chunk_x, chunk_z| {
            let chunk = generator().generate(chunk_x, chunk_z);
            chunk
                .waterlogged()
                .filter_map(|([x, y, z], fluid)| {
                    let block = chunk.get(x, y, z);
                    let holds = match block {
                        TerrainBlock::Plant(plant) => plant.holds(),
                        TerrainBlock::TallPlant(plant, _) => plant.holds(),
                        _ => return None,
                    };
                    assert_eq!(holds, Some(fluid), "{block:?} holds its own water");
                    Some((block, fluid))
                })
                .collect::<Vec<_>>()
        };
        let sea = plants(-12, -12);
        assert!(
            sea.contains(&(
                TerrainBlock::Plant(crate::plants::Plant::Gutweed),
                Fluid::Salt
            )),
            "{sea:?}"
        );
        let fresh = plants(5, -12);
        assert!(
            fresh.contains(&(
                TerrainBlock::TallPlant(crate::plants::TallPlant::Pickerelweed, Half::Lower),
                Fluid::Fresh
            )),
            "{fresh:?}"
        );
    }

    #[test]
    fn tidal_flats_have_pools_with_sea_urchins_in_them() {
        use crate::plants::Groundcover;
        // Seed 42: the flats at chunks (0, -4) and (0, -5).
        let urchin = TerrainBlock::Groundcover(Groundcover::SeaUrchin);
        let mut urchins = 0;
        for chunk_z in [-4, -5] {
            let chunk = generator().generate(0, chunk_z);
            for ([x, y, z], fluid) in chunk.waterlogged() {
                if chunk.get(x, y, z) == urchin {
                    urchins += 1;
                    assert_eq!(fluid, Fluid::Salt);
                }
            }
        }
        assert!(urchins > 0);
    }

    #[test]
    fn nothing_loose_hangs_over_a_cave() {
        use crate::erosion::can_landslide;
        // Only a chunk's own caves and ground: features go in after the erosion.
        for (chunk_x, chunk_z) in [(20, 20), (40, -7), (11, -12)] {
            let chunk = generator().generate_proto(chunk_x, chunk_z);
            for i in 0..256 * (WORLD_HEIGHT - 1) {
                let (x, y, z) = (i % 16, i / 256, i / 16 % 16);
                let hanging = chunk.get(x, y, z) == TerrainBlock::Air
                    && can_landslide(chunk.get(x, y + 1, z));
                assert!(!hanging, "({x}, {}, {z})", y as i32 + MIN_Y);
            }
        }
    }

    #[test]
    fn the_sea_grows_kelp_and_shells_and_driftwood_washes_up() {
        use crate::plants::{Groundcover, Kelp};
        // Seed 42: giant kelp in chunk (-16, -12), and with clams in chunk (-16, -14);
        // winged kelp in chunk (0, 2); leafy kelp in chunk (-16, -10); driftwood on the
        // beach in chunk (0, -14).
        let held = |chunk_x, chunk_z| {
            let chunk = generator().generate(chunk_x, chunk_z);
            chunk
                .waterlogged()
                .map(|([x, y, z], fluid)| {
                    let block = chunk.get(x, y, z);
                    if matches!(
                        block,
                        TerrainBlock::Kelp(..)
                            | TerrainBlock::GiantKelp(_)
                            | TerrainBlock::GiantKelpFlower(..)
                            | TerrainBlock::Groundcover(Groundcover::Clam)
                    ) {
                        assert_eq!(fluid, Fluid::Salt, "{block:?}");
                    }
                    block
                })
                .collect::<Vec<_>>()
        };
        let sea = held(-16, -12);
        let count = |f: fn(&TerrainBlock) -> bool| sea.iter().filter(|b| f(b)).count();
        assert!(
            count(|b| matches!(b, TerrainBlock::GiantKelp(_))) > 0,
            "no giant kelp"
        );
        assert!(
            count(|b| matches!(b, TerrainBlock::GiantKelpFlower(..))) > 0,
            "no flowers"
        );
        let winged = |b: &TerrainBlock| matches!(b, TerrainBlock::Kelp(Kelp::Winged, _));
        assert!(held(0, 2).iter().any(winged), "no winged kelp");
        let clam = TerrainBlock::Groundcover(Groundcover::Clam);
        assert!(held(-16, -14).contains(&clam), "no clams");
        let leafy = held(-16, -10)
            .into_iter()
            .filter(|b| matches!(b, TerrainBlock::Kelp(Kelp::Leafy, _)))
            .count();
        assert!(leafy > 0, "no leafy kelp");
        let beach = generator().generate(0, -14);
        let driftwood = (0..16)
            .flat_map(|x| (0..16).map(move |z| (x, z)))
            .filter(|&(x, z)| {
                let above = (beach.height(x, z) + 1 - MIN_Y) as usize;
                beach.get(x, above, z) == TerrainBlock::Groundcover(Groundcover::Driftwood)
            })
            .count();
        assert!(driftwood > 0, "no driftwood");
    }

    #[test]
    fn a_chunk_keeps_water_held_by_its_blocks_until_they_are_replaced() {
        let ore = TerrainBlock::SmallOre(crate::ore::Metal::Hematite);
        let mut chunk = TerrainChunk::new();
        assert_eq!(chunk.waterlogged().count(), 0);
        chunk.set_waterlogged(4, 200, 9, ore, Fluid::Salt);
        chunk.set_waterlogged(1, 2, 3, ore, Fluid::Fresh);
        chunk.set(7, 7, 7, TerrainBlock::Water(Fluid::Spring));
        assert_eq!(chunk.get(4, 200, 9), ore);
        assert_eq!(chunk.fluid(4, 200, 9), Some(Fluid::Salt));
        assert_eq!(chunk.fluid(7, 7, 7), Some(Fluid::Spring), "plain water");
        assert_eq!(chunk.fluid(9, 200, 4), None);
        assert_eq!(
            chunk.waterlogged().collect::<Vec<_>>(),
            [([1, 2, 3], Fluid::Fresh), ([4, 200, 9], Fluid::Salt)],
            "in index order, plain water left out"
        );
        chunk.set(4, 200, 9, TerrainBlock::Air);
        assert_eq!(chunk.fluid(4, 200, 9), None, "set replaces the whole cell");
        assert_eq!(chunk.waterlogged().count(), 1);
    }

    #[test]
    fn water_round_a_caves_air_is_woken_even_if_the_caves_didnt_put_it_there() {
        let water = TerrainBlock::Water(Fluid::Fresh);
        let mut chunk = TerrainChunk::new();
        for x in 4..7 {
            for y in 50..53 {
                for z in 4..7 {
                    chunk.set(x, y, z, water);
                }
            }
        }
        // One carved pocket in the middle of a body of water the caves didn't place.
        chunk.set(5, 51, 5, TerrainBlock::Air);
        let mut mask = CarvingMask::new();
        mask.set(5, 51, 5);
        wake_cave_fluids(&mut chunk, &mask);
        let woken: Vec<_> = chunk.waking_fluids().collect();
        assert_eq!(
            woken.len(),
            5,
            "above and the four sides, not below: {woken:?}"
        );
        assert!(woken.contains(&[5, 52, 5]));
        assert!(!woken.contains(&[5, 50, 5]));
    }

    #[test]
    fn only_fluids_with_somewhere_to_go_are_woken() {
        let mut chunk = TerrainChunk::new();
        let water = TerrainBlock::Water(Fluid::Fresh);
        for x in 3..10 {
            for (y, z) in [(50, 5), (51, 4), (51, 5), (51, 6)] {
                chunk.set(x, y, z, TerrainBlock::Stone);
            }
        }
        // Shut in; at the mouth of a tunnel; gone since it was asked for; on the chunk's edge.
        chunk.set(4, 51, 5, water);
        chunk.set(7, 51, 5, water);
        chunk.set(8, 51, 5, TerrainBlock::Air);
        chunk.set(0, 90, 0, TerrainBlock::Lava);
        for (x, y, z) in [(4, 51, 5), (7, 51, 5), (8, 51, 5), (0, 90, 0)] {
            chunk.wake_fluid(x, y, z);
        }
        let woken: Vec<_> = chunk.waking_fluids().collect();
        assert_eq!(woken, [[7, 51, 5], [0, 90, 0]]);
    }

    #[test]
    #[should_panic(expected = "can't hold")]
    fn a_block_that_cant_hold_water_isnt_waterlogged() {
        TerrainChunk::new().set_waterlogged(0, 0, 0, TerrainBlock::Stone, Fluid::Fresh);
    }

    #[test]
    fn tree_roots_hold_fresh_and_salt_water_but_not_spring_water() {
        assert!(TerrainBlock::TreeRoots.can_hold(Fluid::Fresh));
        assert!(TerrainBlock::TreeRoots.can_hold(Fluid::Salt));
        assert!(!TerrainBlock::TreeRoots.can_hold(Fluid::Spring));
    }

    #[test]
    fn only_small_ore_holds_water_and_not_spring_water() {
        let ore = TerrainBlock::SmallOre(crate::ore::Metal::Hematite);
        assert!(ore.can_hold(Fluid::Fresh) && ore.can_hold(Fluid::Salt));
        assert!(!ore.can_hold(Fluid::Spring));
        assert!(!TerrainBlock::GRASS.can_hold(Fluid::Fresh));
        assert!(!TerrainBlock::Water(Fluid::Fresh).can_hold(Fluid::Fresh));
    }

    #[test]
    fn veins_put_small_ore_on_the_ground_and_in_caves() {
        // A patch of land in seed 42 (chunks 48..52, -24..-20) with veins near the
        // surface. (Most of the area around the origin is deep sea, too far above the
        // veins for indicators: see the waterlogged test below for shallow water.)
        let g = generator();
        let (mut on_ground, mut in_caves) = (0, 0);
        for cz in -24..-20 {
            for cx in 48..52 {
                let chunk = g.generate(cx, cz);
                for z in 0..16 {
                    for x in 0..16 {
                        let above_ground = (chunk.height(x, z) + 1 - MIN_Y) as usize;
                        for y in 0..WORLD_HEIGHT {
                            if matches!(chunk.get(x, y, z), TerrainBlock::SmallOre(_)) {
                                if y == above_ground {
                                    on_ground += 1;
                                } else {
                                    in_caves += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(on_ground > 0, "none on the ground ({in_caves} in caves)");
        assert!(in_caves > 0, "none in caves ({on_ground} on the ground)");
    }

    #[test]
    fn a_rivers_water_flows_from_the_bed_up() {
        let flowing = ColumnWater {
            flow: Flow::Sw,
            ..ColumnWater::still(Fluid::Fresh)
        };
        // Over ground at 40: all the way down to the bed.
        for y in 41..SEA_LEVEL_Y {
            assert_eq!(flowing.at(y, 40), Fluid::River(Flow::Sw), "{y}");
        }
        // Under ground at 70 (a river through a cave): only down to four under sea
        // level.
        assert_eq!(flowing.at(59, 70), Fluid::River(Flow::Sw));
        assert_eq!(flowing.at(58, 70), Fluid::Fresh);
        // Still water, and salt water, never flow.
        assert_eq!(ColumnWater::still(Fluid::Fresh).at(62, 40), Fluid::Fresh);
        let salt = ColumnWater {
            flow: Flow::Sw,
            ..ColumnWater::still(Fluid::Salt)
        };
        assert_eq!(salt.at(62, 40), Fluid::Salt);
    }

    #[test]
    fn a_river_flows_with_its_own_water() {
        // Seed 42: a river runs west to south-west along z = -190 or so; chunk (11, -12)
        // is all flowing river water, south-west.
        let chunk = generator().generate(11, -12);
        let mut river = 0;
        for x in 0..16 {
            for z in 0..16 {
                for ly in 0..WORLD_HEIGHT {
                    if let Water(Fluid::River(flow)) = chunk.get(x, ly, z) {
                        let y = ly as i32 + MIN_Y;
                        assert!(y > chunk.height(x, z) && y < SEA_LEVEL_Y);
                        assert!(matches!(flow, Flow::Sw | Flow::Wsw), "{flow:?}");
                        river += 1;
                    }
                }
            }
        }
        assert!(river > 1000, "{river}");
        // Nothing holds river water.
        for (pos, fluid) in chunk.waterlogged() {
            assert!(!matches!(fluid, Fluid::River(_)), "{pos:?}");
        }
    }

    #[test]
    fn surface_columns_match_the_generated_chunks() {
        let g = generator();
        let mut under_water = 0;
        let chunks = [
            (0, 0),
            (13, 12),
            (-7, 30),
            (48, -24),
            (-11, -12),
            (5, -12),
            (8, -12),
        ];
        for (cx, cz) in chunks {
            let proto = g.generate_proto(cx, cz);
            let columns = g.surface_columns(cx, cz);
            for (z, row) in columns.iter().enumerate() {
                for (x, column) in row.iter().enumerate() {
                    assert_eq!(
                        column.height,
                        proto.height(x, z),
                        "chunk {cx},{cz} column {x},{z}"
                    );
                    for y in column.height + 1..SEA_LEVEL_Y {
                        if let Water(fluid) = proto.get(x, (y - MIN_Y) as usize, z) {
                            let at = format!("chunk {cx},{cz} column {x},{z} y {y}");
                            assert_eq!(column.water.at(y, column.height), fluid, "{at}");
                            under_water += 1;
                        }
                    }
                }
            }
        }
        assert!(under_water > 0, "no water to compare");
    }

    #[test]
    fn nearby_ground_sees_past_the_chunk_edge() {
        let g = generator();
        let proto = g.generate_proto(13, 12);
        let ground = NearbyGround::new(g, &proto, 13, 12);
        let east = g.generate_proto(14, 12);
        for z in 0..16 {
            assert_eq!(
                ground.height(16 * 14, 16 * 12 + z),
                east.height(0, z as usize)
            );
            let h = east.height(0, z as usize);
            assert!(ground.solid(16 * 14, h, 16 * 12 + z));
            assert!(!ground.solid(16 * 14, h + 1, 16 * 12 + z));
        }
        // The surface rock is the rock map's top layer, wherever the column is.
        let rocks = ChunkRocks::gather(g.rock_stack.as_ref(), &g.rock_noises, 16 * 14, 16 * 12);
        assert_eq!(
            ground.surface_rock(16 * 14 + 3, 16 * 12 + 5),
            rocks.column(16 * 14 + 3, 16 * 12 + 5, 0).rock_at(0)
        );
    }

    #[test]
    fn boulders_turn_up_where_a_biome_has_them() {
        // Seed 42, around (220, 200): a cobble boulder in chunk 13, 12.
        let g = generator();
        assert!(g.biome_nearby(13, 12, has_boulders));
        let chunk = g.generate(13, 12);
        let mut cobbles = 0;
        for z in 0..16 {
            for x in 0..16 {
                for y in 0..WORLD_HEIGHT {
                    cobbles += matches!(
                        chunk.get(x, y, z),
                        TerrainBlock::Rock(_, RockForm::Cobble | RockForm::MossyCobble)
                    ) as usize;
                }
            }
        }
        assert!(cobbles > 0);
    }

    #[test]
    fn boulders_stay_out_of_biomes_without_them() {
        // Seed 42 has no boulder biome near the origin.
        let g = generator();
        assert!(!g.biome_nearby(0, 0, has_boulders));
    }

    #[test]
    fn clay_discs_turn_up_with_their_plants() {
        // Seed 42, around (200, 40): a clay disc in chunk 12, 2 with athyrium ferns. The
        // chunk is wooded, so the forest's duff covers much of the clay grass.
        let chunk = generator().generate(12, 2);
        let (mut clay_grass, mut ferns) = (0, 0);
        for z in 0..16 {
            for x in 0..16 {
                for y in 0..WORLD_HEIGHT {
                    match chunk.get(x, y, z) {
                        TerrainBlock::Soil(SoilBlock::ClayGrass | SoilBlock::ClayDuff, _) => {
                            clay_grass += 1
                        }
                        TerrainBlock::Plant(crate::plants::Plant::AthyriumFern) => ferns += 1,
                        _ => {}
                    }
                }
            }
        }
        assert!(
            clay_grass > 0 && ferns > 0,
            "{clay_grass} clay grass, {ferns} ferns"
        );
    }

    #[test]
    fn the_world_has_both_land_and_sea() {
        // Seed 42 around the origin has coast in it (see heights.png).
        let (mut land, mut sea) = (false, false);
        for cz in -4..4 {
            for cx in -4..4 {
                let chunk = generator().generate(cx * 8, cz * 8);
                land |= chunk.height(8, 8) >= SEA_LEVEL_Y;
                sea |= chunk.height(8, 8) < SEA_LEVEL_Y;
            }
        }
        assert!(land && sea);
    }

    #[test]
    fn crater_lakes_stand_above_the_sea_and_hold_water() {
        // Seed 42: a crater lake at (-4940, 1320) in an oceanic volcanic arc.
        let g = generator();
        let (cx, cz) = ((-4924i32).div_euclid(16), 1290i32.div_euclid(16));
        let chunk = g.generate_proto(cx, cz);
        let columns = g.surface_columns(cx, cz);
        let mut lake = 0;
        for (z, row) in columns.iter().enumerate() {
            for (x, column) in row.iter().enumerate() {
                let height = chunk.height(x, z);
                assert_eq!(column.height, height, "neighbours see the same bed");
                if column.water.level <= SEA_LEVEL_Y {
                    continue;
                }
                lake += 1;
                assert!(height < column.water.level - 1);
                let at = |y: i32| chunk.get(x, (y - MIN_Y) as usize, z);
                for y in height + 1..column.water.level {
                    assert!(at(y).is_water(), "{y}: {:?}", at(y));
                }
                assert!(!at(column.water.level).is_water());
                assert!(matches!(
                    at(height),
                    TerrainBlock::Rock(_, RockForm::Gravel)
                ));
            }
        }
        assert!(lake > 100, "{lake}");
    }

    #[test]
    fn volcanoes_are_surfaced_with_their_own_rock() {
        use crate::rock::Rock as R;
        // Seed 42, at (x, z): a cinder cone in canyons, a Fuji, an active shield
        // volcano and an atoll.
        let g = generator();
        let count = |x: i32, z: i32, rocks: &[R]| {
            let chunk = g.generate_proto(x.div_euclid(16), z.div_euclid(16));
            let mut n = 0;
            for lx in 0..16 {
                for lz in 0..16 {
                    let top = chunk.height(lx, lz);
                    let found = (top - 12..=top).any(|y| {
                        matches!(chunk.get(lx, (y - MIN_Y) as usize, lz),
                            TerrainBlock::Rock(rock, _) if rocks.contains(&rock))
                    });
                    n += usize::from(found);
                }
            }
            n
        };
        let lavas = [R::Andesite, R::Dacite, R::Rhyolite, R::Tuff, R::Basalt];
        assert!(count(767, -386, &[R::Basalt]) > 100);
        assert!(count(367, 2196, &lavas) > 200);
        assert!(count(-2400, 3230, &[R::Basalt]) > 200);
        assert!(count(129, 6272, &[R::Limestone, R::Dolomite]) > 200);
    }
}
