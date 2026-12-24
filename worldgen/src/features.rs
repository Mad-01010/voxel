//! Surface features that cross chunk borders: ore indicators, boulders, trees, plants,
//! loose rocks.
//!
//! In Minecraft (and TFC), a chunk's features are placed with its 8 neighbours loaded,
//! and can write into any of them. That only works because chunks are saved: each is
//! decorated once, ever. This engine regenerates chunks when you come back to them, so
//! decorating has to give the same answer every time, whichever chunks happen to be
//! around.
//!
//! So decorating is split in two, and both halves are pure functions:
//!
//! 1. **Features** ([`crate::fill::ChunkGenerator::features`]): each chunk works out
//!    its own features from its own generated terrain only, as a list of
//!    [`Placement`]s: put this block here, if this condition holds. A tree whose
//!    origin is in this chunk can list blocks in the next chunk over.
//! 2. **Apply** ([`apply`]): a chunk is finished by applying the placements of all 9
//!    chunks around it (itself included) that land inside it. Each placement's
//!    condition is checked against the chunk as it stands at that moment, and only ever
//!    reads the same column (the block, the one below it, and the column's surface
//!    height), so it never needs to see another chunk. That's also how things on the
//!    ground can be scattered into the next chunk: [`Condition::OnSurface`] finds the
//!    ground there when it's applied.
//!
//! The placements are applied in a fixed order: all soil discs first (TFC's local
//! modifications step), then all ore indicators (its underground ores step), then springs
//! (underground decoration), then all boulders, trees, what's on volcanoes, and lakes (large features), then all plants
//! (surface decoration), then loose rocks (top layer), and within a step, by origin chunk
//! then in the order they were listed. So a chunk comes out the same
//! however and whenever it's generated.

use crate::{
    direction::Directions,
    fill::{MIN_Y, TerrainBlock, TerrainChunk, WORLD_HEIGHT},
    fluid::Fluid,
    rock::RockForm,
    soil::Kaolin,
    wood::WoodPart,
};

/// TFC's feature steps that run after the caves, in order. Every chunk's placements for
/// one step are applied before any for the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Step {
    /// Discs of clay in the soil (TFC's `local_modifications`, where its soil discs go).
    SoilDiscs,
    /// The small ore pieces that show where a vein is (TFC's `underground_ores`, where
    /// they're placed with their veins). The veins themselves go in with the terrain.
    UndergroundOres,
    /// Springs in caves and cliffs (`underground_decoration`, whose cave spikes go in with the
    /// terrain).
    UndergroundDecoration,
    /// Boulders, then trees, then what lies on volcanoes, then lakes (TFC's
    /// `large_features`).
    LargeFeatures,
    /// Plants and grasses (`surface_decoration`).
    SurfaceDecoration,
    /// Loose rocks (`top_layer_modification`; TFC 1.21's snow and ice there is a stub).
    TopLayer,
}

impl Step {
    /// Every step, in order.
    pub const ALL: [Step; 6] = [
        Step::SoilDiscs,
        Step::UndergroundOres,
        Step::UndergroundDecoration,
        Step::LargeFeatures,
        Step::SurfaceDecoration,
        Step::TopLayer,
    ];
}

/// When a placement goes ahead, checked against the target chunk as it is then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Condition {
    /// Always.
    Always,
    /// If the block there can be replaced by a feature: air (see [`replaceable`]).
    Replaceable,
    /// If the block there is air and the block below it is soil: grass, dirt (for
    /// plants).
    OnSoil,
    /// On the ground, wherever that is in this column: the placement's y is ignored,
    /// and it goes just above the column's surface (its height), if that's air and the
    /// surface is solid ground ([`ground`]). For things lying about: loose rocks,
    /// twigs, fallen leaves. Not under water: there's nothing to keep them dry.
    OnSurface,
    /// Like [`Condition::OnSurface`], but only if the surface is soil ([`soil`]): for
    /// plants.
    OnSurfaceSoil,
    /// Like [`Condition::OnSurface`], but only if the surface is dry ground ([`dry`]): for
    /// desert plants.
    OnSurfaceDry,
    /// Like [`Condition::OnSurfaceSoil`], but peat counts too ([`grass_soil`], TFC's
    /// `grass_plantable_on`): for short grasses.
    OnSurfaceGrassSoil,
    /// Like [`Condition::OnSurfaceSoil`], for a plant that needs more room.
    ///
    /// With `tall`, the plant is two blocks tall: the cell above must be air too, and
    /// the block's upper half ([`TerrainBlock::upper_half`]) goes in there with it (TFC's
    /// `TallPlantFeature`). TFC puts the upper half in unchecked: its plants go on the
    /// very top of the column (above any leaves), so the cell above is always free. Here
    /// they go on the ground, under trees too, so it's checked.
    ///
    /// With `no_solid_neighbours`, the four cells beside it (north, south, east, west)
    /// mustn't be solid ([`non_solid`], TFC's `no_solid_neighbors` placement). Only
    /// those inside this chunk are checked here: the feature checked the terrain of the
    /// rest when it was worked out, but trees, boulders and plants over the chunk's
    /// border can't be seen.
    PlantOnSoil {
        /// Whether it's two blocks tall.
        tall: bool,
        /// Whether its neighbours mustn't be solid.
        no_solid_neighbours: bool,
    },
    /// Like [`Condition::OnSurface`], but only if the spot it would go in is less than
    /// `depth` blocks above or below the placement's y, which is the top of the ore vein
    /// it points to (TFC's indicators: `abs(surfaceY - maxVeinY) < depth`, with the
    /// surface taken as the first free block above the ground, as here).
    ///
    /// Unlike the others, the spot may be water too, as on the sea floor: the block goes
    /// in holding that water, if it can (see [`fill_with_fluid`]).
    OnSurfaceNear {
        /// How far from the vein's top the spot may be, in blocks.
        depth: u8,
    },
    /// At the placement's own y, if the block there is air, the block below is ground
    /// ([`ground`]), and it's at least 5 blocks below the first free block above the
    /// column's surface (TFC's underground indicators: `indicatorY <= maxGroundY - 5`).
    /// So: on a cave floor, well under the surface. A flooded cave floor counts, as for
    /// [`Condition::OnSurfaceNear`].
    CaveFloor,
    /// At the placement's own y, if the block there is one the change turns
    /// ([`SoilChange::turn`]): it becomes what the change makes of it, whatever the
    /// placement's block (TFC's `SoilDiscFeature`: clay and peat discs).
    Soil(SoilChange),
    /// A root of a mangrove's (TFC's `SpecialRootPlacer.placeRoot`), at the placement's
    /// own y: soil the roots take ([`SoilChange::Roots`]) becomes rooted dirt or muddy
    /// roots; air, water or a plant that gives way ([`open_to_roots`]) becomes
    /// [`TerrainBlock::TreeRoots`], holding the water if it can (in river water, which
    /// nothing holds, dry roots); anything else is left alone. The placement's block
    /// doesn't matter.
    Root,
    /// A lake, or a volcano's crater lake: the block goes wherever it can flow
    /// ([`crate::lakes::fillable`]).
    Lake {
        /// Whether it takes the place of fresh water (TFC's `replace_fluids`), as lava
        /// does in a crater; ordinary lakes stop at any water.
        replaces_water: bool,
    },
    /// A column of a rivulet down a volcano's side (TFC's `RivuletFeature`): the
    /// placement is the cell above the ground. What's in and above it is cleared, up to
    /// the first air or fluid, the top block is taken away, and the two under that become
    /// the bed ([`crate::volcanic_features::cut_rivulet`]).
    Rivulet(crate::volcanic_features::RivuletBed),
    /// A spring welling out of a rock face or a glacier (TFC's `SpringFeature`:
    /// [`crate::springs::spring_fits`]). The rock above it is hardened.
    Spring {
        /// What it comes out of.
        source: crate::springs::Source,
        /// The sides past the chunk's edge that are rock.
        outside_rock: Directions,
        /// The sides past the chunk's edge that are air.
        outside_air: Directions,
    },
    /// The top of a hot spring (see [`crate::hot_springs`]), at the placement's own y: over
    /// whatever is there, unless something a feature can't replace stands on it. A plant that
    /// does is cleared.
    Pool,
    /// At the placement's own y, if the cell isn't open: not air, water or lava.
    Filled,
    /// Moss on a cave's floor (see [`crate::cave_vegetation`]): from the placement's cell, which
    /// must be air, down to the first that isn't, up to 7 below. If that's raw rock, it becomes
    /// cobble of its own kind.
    CaveMoss {
        /// Whether the cobble is mossy.
        mossy: bool,
        /// Whether guano lies on it, under [`crate::cave_vegetation::GUANO_TOP`].
        guano: bool,
    },
    /// Standing on a bed under water, or on the ground, at the placement's own y: into air,
    /// water or a cell a feature may replace, on a block with a whole top ([`sturdy`]).
    OnBed,
    /// Water dripping from a cave's ceiling, at the placement's own y: in place of rock, over air.
    CaveSpring,
    /// A stalk of bamboo (see [`crate::bamboo`]), from the placement's cell up, on dirt: as tall
    /// as this, or as there's air.
    Bamboo {
        /// Its height, in blocks, without its top.
        height: u8,
    },
    /// A wild crop (see [`crate::crops`]), on the first free block above the column's
    /// ground, if it's one a feature can replace with no water in it, on dirt
    /// ([`crate::crops::wild_crop_fits`]). A tall crop's top goes in above it, over
    /// whatever is there, as TFC's `placeTwoHalves` puts it.
    WildCrop,
    /// Rice, on the first free block above the column's ground: dry, or in plain fresh
    /// water that it then holds, on dirt, with no water above
    /// ([`crate::crops::flooded_crop_fits`]).
    FloodedCrop,
    /// A stationary berry bush (see [`crate::berries`]), on the first free block above the
    /// column's ground, if it's one a feature can replace with no water in it, on soil
    /// ([`crate::berries::stationary_bush_fits`]).
    StationaryBush,
    /// A cranberry, on the bed under plain fresh water, on soil, sand or gravel
    /// ([`crate::berries::waterlogged_bush_fits`]). It goes in holding the water.
    WaterloggedBush,
    /// One of a spreading berry bush's stack (TFC's `SpreadingBushFeature`), at the
    /// placement's own y: if the block there is one a feature can replace, with no water
    /// in it, and the bush can stand on the block below
    /// ([`crate::berries::spreading_bush_survives`]: soil, or its own bush below a stack's
    /// top). The feature checked the terrain; this sees the trees and plants too.
    SpreadingBush,
    /// A spreading bush's cane (the placement's block says which way it faces), at the
    /// placement's own y: if the block there is one a feature can replace with no water
    /// in it, and, if the cell it grows from (behind it) is in this chunk, a bush of its
    /// kind is there (TFC puts the cane in only beside a bush it has just put in).
    Cane,
    /// A fruit tree's branch or leaves (TFC's `FruitTreeFeature` and the growth of its
    /// branch), at the placement's own y: if the block there is one a feature can replace,
    /// with no water in it ([`crate::fruit_trees::fruit_tree_fits`]). The tree was grown
    /// against the terrain; this sees the trees and plants too.
    FruitTree,
    /// A whole column of soil at once: every block from `depth` below the placement's y
    /// up to it (the column's surface when the feature was worked out) that the change
    /// turns ([`SoilChange::turn`]), whatever the placement's block (TFC's
    /// `SoilForestAreaFeature.placeColumn`: mollisol). One placement for the column, not
    /// one per block, since an area can cover a whole chunk and more.
    SoilColumn {
        /// What it turns the soil into.
        change: SoilChange,
        /// How far below the surface it reaches (TFC's `height`).
        depth: u8,
    },
    /// A water plant on the bed (TFC's `BlockWithFluidFeature`, with its placed feature's
    /// `air_or_empty_fluid` and `would_survive_with_fluid` checks): the placement's y is
    /// ignored, and it goes just above the column's ground (TFC's `OCEAN_FLOOR_WG`), if
    /// that's plain `water` (no other kind: the plant can only hold its own) on the bed's
    /// dirt, sand or gravel ([`sea_bed`]). It goes in holding the water.
    Underwater {
        /// The water it grows in.
        water: Fluid,
    },
    /// A tall water plant with its top out of the water (TFC's `EmergentPlantFeature`):
    /// as [`Condition::Underwater`], and the cell above must be air (the water is one
    /// block deep), where the upper half goes, holding nothing. With `halophyte`, the bed
    /// must be dirt ([`dirt`]).
    Emergent {
        /// The water it grows in.
        water: Fluid,
        /// Whether it only grows on dirt.
        halophyte: bool,
    },
    /// A tall water plant under the water (TFC's `SubmergedTallPlantFeature`): as
    /// [`Condition::Underwater`], and the cell above must be the same water, where the
    /// upper half goes, holding it too.
    SubmergedTall {
        /// The water it grows in.
        water: Fluid,
    },
    /// A floating plant (TFC's `FloatingWaterPlantBlock`): the placement's y is ignored,
    /// and it goes in the first cell above the column's ground that holds no water, if
    /// that's air over `water`. TFC's `WORLD_SURFACE_WG` height would put it above any
    /// leaves over the water too, where it couldn't grow; here it floats under them.
    Floating {
        /// The water it floats on.
        water: Fluid,
    },
    /// Something lying on a beach or the sea floor (TFC's `BlockWithFluidFeature`, with
    /// its placed feature's `air_or_empty_fluid` and `would_survive_with_fluid` checks):
    /// the placement's y is ignored, and it goes just above the column's ground (TFC's
    /// `OCEAN_FLOOR_WG`), into air or water it can hold (see [`fill_with_fluid`]),
    /// holding the water, if the block under it is sturdy ([`sturdy`]: TFC's
    /// `GroundcoverBlock.canSurvive`). With `salt_water_only`, the spot must be salt water
    /// (TFC's `matching_blocks` filter for `tfc:fluid/salt_water`: the shells).
    Groundcover {
        /// Whether it only goes into salt water.
        salt_water_only: bool,
    },
    /// Like [`Condition::OnSurface`], but only on stone, cobble or sandstone
    /// ([`creeping_stone`], TFC's `on_top` placement with its
    /// `creeping_stone_plantable_on` tag): for guano.
    OnStone,
    /// One block of a kelp column (TFC's `TFCKelpFeature.placeColumn`), at the
    /// placement's own y: the cell must be plain salt water (the kelp's `SALT_WATER`
    /// property, and `canPlaceBlockAt`'s `isEmptyFluid`), and the block under it the same
    /// kelp, or leaves, or sturdy ([`sturdy`]: `BodyPlantBlock.canSurvive`). It goes in
    /// holding the water. A column is listed bottom up, so if one block fails, every
    /// one above it fails too, as in TFC.
    Kelp,
    /// One of TFC's creeping ocean plants (`CreepingOceanPlantFeature`), at the
    /// placement's own y: the cell must be air or salt water (TFC's
    /// `isWorldgenReplaceable`, and the plant's `SALT_WATER` property). It clings to
    /// every face whose neighbour it can creep on
    /// (`CreepingPlantBlock.updateStateFromSides`, see [`crate::clinging::creeps_on`]):
    /// the neighbours in this chunk are looked at now, and `outside` says which of the
    /// others the feature found it could. With none, it isn't placed. The placement's
    /// block says which plant; its faces are worked out here. Salt water is held.
    Creeping {
        /// The faces past this chunk's edge it can cling to.
        outside: Directions,
    },
    /// A cell of a column plant (see [`crate::vines`]), at the placement's own y: checked
    /// by [`crate::vines::column_fits`] against the cell and the one it grows from (above
    /// for a weeping plant, below for a twisting one). A body becomes the head if the next
    /// cell along isn't air ([`crate::vines::column_block`]).
    Column {
        /// Which way it grows.
        grows: crate::vines::Grows,
        /// Whether it's the column's first cell.
        first: bool,
    },
    /// The top of a column of jungle vines (see [`crate::vines::place_jungle_vines`]), at
    /// the placement's own y, into air: it clings to the first side it can
    /// ([`crate::vines::vine_side`]), and isn't placed if none.
    Vines {
        /// The sides past the chunk's edge it can cling to.
        outside: Directions,
    },
    /// A jungle vine below another, at the placement's own y, into air: it clings to the
    /// same side as the vine above it, which must be there.
    VineBelow,
    /// A forest groundcover item (see [`crate::land_plants`]), at the placement's own y:
    /// into a cell a feature may replace ([`worldgen_replaceable`]), dry, on a block with a
    /// whole top ([`sturdy`]: TFC's `GroundcoverBlock.canSurvive`).
    ForestGroundcover,
    /// A block of a sea stack (see [`crate::tidal_flats`]), at the placement's own y: into air,
    /// water or a cell a feature may replace ([`worldgen_replaceable`]), leaving it dry.
    Open,
    /// A block of a tide pool (see [`crate::tidal_flats`]), at the placement's own y: over
    /// anything, as long as nothing's lying on it. What can hold salt water does.
    TidePool,
    /// A block of a saguaro (see [`crate::saguaro`]), at the placement's own y: checked by
    /// [`crate::saguaro::saguaro_fits`].
    Saguaro,
    /// One of TFC's rotatable ocean plants (`RotatableWaterPlantFeature`), at the
    /// placement's own y, into air or salt water, holding it: the block behind it
    /// (against its facing) must be one it can attach to ([`anemone_ground`]), if
    /// that's in this chunk. The feature checked it otherwise.
    Rotatable,
    /// Part of a giant kelp (see [`crate::giant_kelp`]), at the placement's own y, into
    /// plain salt water, holding it. The feature grew the whole plant against the
    /// terrain, the joins between its blocks included.
    GiantKelp,
    /// Part of a coral reef (see [`crate::coral`]), at the placement's own y, into plain
    /// salt water: a living coral holds it, a coral block replaces it. A coral block may
    /// also go over a coral plant or fan another chunk's reef put there (Minecraft's
    /// `corals` tag, as `placeCoralBlock` allows). The feature grew the whole reef
    /// against the terrain.
    Coral,
}

/// What a soil feature turns blocks into ([`Condition::Soil`], [`Condition::SoilColumn`]):
/// the block maps of TFC's soil disc and soil area configs, and the one a volcano's fissure
/// turns rock with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SoilChange {
    /// Dirt and grass (and, with `mud`, mud) to the same soil's clay and clay grass
    /// (TFC's `clay_disc` and, with mud, `water_clay_disc`).
    Clay {
        /// Whether mud turns to clay too (TFC's discs by water).
        mud: bool,
    },
    /// Grass and dirt of any soil to the same soil's rooted dirt, and nothing else (TFC's
    /// `TFCBambooFeature`).
    RootedDirt,
    /// Dirt and mud of any soil to peat, and grass to peat grass (TFC's `peat_disc`).
    Peat,
    /// Every soil block but muddy roots of entisol, aridisol or oxisol to the same block
    /// of mollisol (TFC's `mollisol_disc`, a soil area).
    Mollisol,
    /// Grass and clay grass of entisol, aridisol, oxisol or alfisol to duff and clay duff
    /// of the same soil (TFC's `duff_disc`, the soil area under broadleaf and tropical
    /// forests).
    Duff,
    /// Every soil block but muddy roots of entisol, aridisol, oxisol or alfisol to podzol,
    /// grass becoming duff and clay grass clay duff (TFC's `podzol_disc`, under conifers).
    Podzol,
    /// Every soil block but muddy roots of entisol, aridisol or oxisol to alfisol, grass
    /// becoming duff and clay grass clay duff (TFC's `alfisol_disc`, under temperate
    /// broadleaf trees).
    Alfisol,
    /// Grass to what's under it: grass to dirt, clay grass to clay, peat grass to peat
    /// and kaolin grass to red kaolin (TFC's `IGrassBlock.getDirt`, which a lake does to the ground under it).
    Bare,
    /// Grass and dirt of any soil to the same soil's rooted dirt, mud to its muddy roots
    /// (the block map every one of TFC's tree root systems uses).
    Roots,
    /// Snow and (packed) ice to powder snow (TFC's `powder_snow_replaceable` tag: snow
    /// blocks, packed ice and blue ice, all of which are our `Snow` and `Ice`).
    PowderSnow,
    /// A rock's gravel (or, for a deep deposit, the raw rock itself) to its gravel with a metal
    /// in it (TFC's `<ore>_deposit` and `<ore>_deep_deposit`).
    Deposit {
        /// The metal.
        deposit: crate::ore::Deposit,
        /// Whether it takes raw rock, not gravel.
        deep: bool,
    },
    /// Raw rock to a gem's ore in the same rock, round a volcano's fissures (the
    /// `decoration` of TFC's `<gem>_volcano_fissure`s): only the igneous and metamorphic
    /// rocks, the 13 the configs list.
    Gem(crate::ore::Mineral),
}

impl SoilChange {
    /// What a block becomes, or `None` if the change leaves it alone.
    ///
    /// * `block`: The block there.
    pub fn turn(self, block: TerrainBlock) -> Option<TerrainBlock> {
        use crate::soil::{Soil, SoilBlock};
        match self {
            SoilChange::Clay { mud } => clay_of(block, mud),
            SoilChange::Peat => match block {
                TerrainBlock::Soil(SoilBlock::Dirt | SoilBlock::Mud, _) => Some(TerrainBlock::Peat),
                TerrainBlock::Soil(SoilBlock::Grass, _) => Some(TerrainBlock::PeatGrass),
                _ => None,
            },
            SoilChange::Bare => match block {
                TerrainBlock::Soil(block, soil) if block.is_grassy() => {
                    Some(TerrainBlock::Soil(block.without_grass(), soil))
                }
                TerrainBlock::PeatGrass => Some(TerrainBlock::Peat),
                TerrainBlock::Kaolin(Kaolin::Grass) => Some(TerrainBlock::Kaolin(Kaolin::Red)),
                _ => None,
            },
            SoilChange::Roots => match block {
                TerrainBlock::Soil(SoilBlock::Grass | SoilBlock::Dirt, soil) => {
                    Some(TerrainBlock::Soil(SoilBlock::RootedDirt, soil))
                }
                TerrainBlock::Soil(SoilBlock::Mud, soil) => {
                    Some(TerrainBlock::Soil(SoilBlock::MuddyRoots, soil))
                }
                _ => None,
            },
            SoilChange::RootedDirt => match block {
                TerrainBlock::Soil(SoilBlock::Mud, _) => None,
                block => SoilChange::Roots.turn(block),
            },
            SoilChange::PowderSnow => matches!(block, TerrainBlock::Snow | TerrainBlock::Ice)
                .then_some(TerrainBlock::PowderSnow),
            SoilChange::Deposit { deposit, deep } => match block {
                TerrainBlock::Rock(rock, form) => {
                    use crate::rock::RockForm;
                    let takes = if deep {
                        RockForm::Raw
                    } else {
                        RockForm::Gravel
                    };
                    (form == takes).then_some(TerrainBlock::Rock(rock, RockForm::Deposit(deposit)))
                }
                _ => None,
            },
            SoilChange::Gem(gem) => match block {
                TerrainBlock::Rock(rock, crate::rock::RockForm::Raw)
                    if rock.category() != crate::rock::RockCategory::Sedimentary =>
                {
                    let ore = crate::rock::RockForm::Ore(crate::ore::Ore::Mineral(gem));
                    Some(TerrainBlock::Rock(rock, ore))
                }
                _ => None,
            },
            SoilChange::Mollisol => match block {
                TerrainBlock::Soil(block, Soil::Entisol | Soil::Aridisol | Soil::Oxisol)
                    if block != SoilBlock::MuddyRoots =>
                {
                    Some(TerrainBlock::Soil(block, Soil::Mollisol))
                }
                _ => None,
            },
            SoilChange::Duff => match block {
                TerrainBlock::Soil(
                    block @ (SoilBlock::Grass | SoilBlock::ClayGrass),
                    soil @ (Soil::Entisol | Soil::Aridisol | Soil::Oxisol | Soil::Alfisol),
                ) => Some(TerrainBlock::Soil(under_litter(block), soil)),
                _ => None,
            },
            SoilChange::Podzol => match block {
                TerrainBlock::Soil(
                    block,
                    Soil::Entisol | Soil::Aridisol | Soil::Oxisol | Soil::Alfisol,
                ) if block != SoilBlock::MuddyRoots => {
                    Some(TerrainBlock::Soil(under_litter(block), Soil::Podzol))
                }
                _ => None,
            },
            SoilChange::Alfisol => match block {
                TerrainBlock::Soil(block, Soil::Entisol | Soil::Aridisol | Soil::Oxisol)
                    if block != SoilBlock::MuddyRoots =>
                {
                    Some(TerrainBlock::Soil(under_litter(block), Soil::Alfisol))
                }
                _ => None,
            },
        }
    }
}

/// What a soil block becomes under a forest's litter: grass to duff, clay grass to clay
/// duff, the rest unchanged (the forest soil areas' maps).
///
/// * `block`: The soil block.
fn under_litter(block: crate::soil::SoilBlock) -> crate::soil::SoilBlock {
    use crate::soil::SoilBlock;
    match block {
        SoilBlock::Grass => SoilBlock::Duff,
        SoilBlock::ClayGrass => SoilBlock::ClayDuff,
        other => other,
    }
}

/// The clay a block turns into under [`SoilChange::Clay`], or `None` if it doesn't.
///
/// * `block`: The block there.
/// * `mud`: Whether mud turns too.
pub fn clay_of(block: TerrainBlock, mud: bool) -> Option<TerrainBlock> {
    use crate::soil::SoilBlock;
    match block {
        TerrainBlock::Soil(SoilBlock::Dirt, soil) => {
            Some(TerrainBlock::Soil(SoilBlock::Clay, soil))
        }
        TerrainBlock::Soil(SoilBlock::Grass, soil) => {
            Some(TerrainBlock::Soil(SoilBlock::ClayGrass, soil))
        }
        TerrainBlock::Soil(SoilBlock::Mud, soil) if mud => {
            Some(TerrainBlock::Soil(SoilBlock::Clay, soil))
        }
        _ => None,
    }
}

/// What a feature needs to know about the ground near its chunk: the chunk itself and
/// the 8 around it, whose blocks don't exist yet when the chunk's features are worked
/// out. The generator answers from the chunk's own blocks, and from the noise for its
/// neighbours.
pub trait Ground {
    /// The top solid block of a column (TFC y): the sea floor, under water.
    ///
    /// * `x`, `z`: The column, in blocks.
    fn height(&self, x: i32, z: i32) -> i32;

    /// Whether a block is solid: not air and not water (TFC's `flat_enough` test).
    ///
    /// * `x`, `y`, `z`: The block, in blocks (TFC y).
    fn solid(&self, x: i32, y: i32, z: i32) -> bool;

    /// The water filling a block, if it's water: which kind. (A block holding water
    /// doesn't count: the ground is the terrain, before features, which has none.)
    ///
    /// * `x`, `y`, `z`: The block, in blocks (TFC y).
    fn fluid(&self, x: i32, y: i32, z: i32) -> Option<Fluid>;

    /// Whether a block is water, of any kind.
    ///
    /// * `x`, `y`, `z`: The block, in blocks (TFC y).
    fn water(&self, x: i32, y: i32, z: i32) -> bool {
        self.fluid(x, y, z).is_some()
    }

    /// The block itself, if it's known: in the chunk itself, not its neighbours.
    ///
    /// * `x`, `y`, `z`: The block, in blocks (TFC y).
    fn block(&self, x: i32, y: i32, z: i32) -> Option<TerrainBlock>;

    /// The block as the terrain really has it, with its water, even in a neighbouring chunk:
    /// caves, carvers and all. That generates the neighbour's terrain, so it's only for what's
    /// rare and can't go by its shape (a lake's banks). `None` if there's no telling.
    ///
    /// * `x`, `y`, `z`: The block, in blocks (TFC y).
    fn real_block(&self, x: i32, y: i32, z: i32) -> Option<(TerrainBlock, Option<Fluid>)> {
        self.block(x, y, z)
            .map(|block| (block, self.fluid(x, y, z)))
    }

    /// The rock at the surface of a column (TFC's `RockData.getSurfaceRock`: the top
    /// layer of the rock map, whatever the soil over it).
    ///
    /// * `x`, `z`: The column, in blocks.
    fn surface_rock(&self, x: i32, z: i32) -> crate::rock::Rock;

    /// The height of the high tide line at a column (TFC's `shoreTideLevelNoise`, see
    /// [`crate::shore::tide_level`]): mostly 63 to 67, a little above sea level.
    ///
    /// * `x`, `z`: The column, in blocks.
    fn tide(&self, x: i32, z: i32) -> f64;

    /// The first block above a column that isn't solid or water (TFC's
    /// `WORLD_SURFACE_WG` height): above the sea, if the column is under it.
    ///
    /// * `x`, `z`: The column, in blocks.
    fn world_surface(&self, x: i32, z: i32) -> i32 {
        (self.height(x, z) + 1).max(crate::fill::SEA_LEVEL_Y)
    }
}

/// Whether a feature can put a block where this one is: air, or leaves (so trees'
/// crowns can grow into each other, as in TFC). Plants will join them when they exist.
pub fn replaceable(block: TerrainBlock) -> bool {
    matches!(
        block,
        TerrainBlock::Air | TerrainBlock::Wood(_, WoodPart::Leaves)
    )
}

/// Whether a block can be replaced by a feature's single block (TFC's
/// `EnvironmentHelpers.isWorldgenReplaceable`: air, or a block in its
/// `single_block_replaceable` tag): air, short grass, fallen leaves, and the plants the
/// tag lists (its small flowers: [`crate::plants::Plant::replaceable`]). TFC's humus is in
/// it too, but isn't made. A water block counts in TFC too, but nothing lands in water
/// through this: at the world's surface, water is under the try, not at it.
///
/// * `block`: The block.
pub fn worldgen_replaceable(block: TerrainBlock) -> bool {
    match block {
        TerrainBlock::Air | TerrainBlock::ShortGrass(..) | TerrainBlock::FallenLeaves(..) => true,
        TerrainBlock::Plant(plant) => plant.replaceable(),
        TerrainBlock::TallPlant(plant, _) => plant.replaceable(),
        _ => false,
    }
}

/// Whether a plant can grow on this block (TFC's `bush_plantable_on`: its dirt tag,
/// which is every grass, dirt, rooted dirt, coarse dirt, duff and mud, and its clays):
/// every soil block but muddy roots, and kaolin.
pub fn soil(block: TerrainBlock) -> bool {
    match block {
        TerrainBlock::Soil(b, _) => b != crate::soil::SoilBlock::MuddyRoots,
        TerrainBlock::Kaolin(_) => true,
        _ => false,
    }
}

/// Whether a grass can grow on this block (TFC's `grass_plantable_on`, which short
/// grasses and every tall plant use): soil ([`soil`]), peat and peat grass.
pub fn grass_soil(block: TerrainBlock) -> bool {
    soil(block) || matches!(block, TerrainBlock::Peat | TerrainBlock::PeatGrass)
}

/// Whether a block is dirt (Minecraft's `dirt` tag, as TFC fills it): every soil's dirt,
/// grass, coarse dirt, duff, rooted dirt and mud, but not clay (or clay duff), nor muddy
/// roots.
pub fn dirt(block: TerrainBlock) -> bool {
    use crate::soil::SoilBlock;
    matches!(
        block,
        TerrainBlock::Soil(
            SoilBlock::Dirt
                | SoilBlock::Grass
                | SoilBlock::CoarseDirt
                | SoilBlock::Mud
                | SoilBlock::Duff
                | SoilBlock::RootedDirt,
            _
        )
    )
}

/// Whether a water plant can grow on this block (TFC's `sea_bush_plantable_on`): dirt
/// ([`dirt`]), sand or gravel.
pub fn sea_bed(block: TerrainBlock) -> bool {
    use crate::rock::RockForm;
    use TerrainBlock::*;
    dirt(block)
        || matches!(
            block,
            Sand | Gravel
                | YellowSand
                | RedSand
                | BrownSand
                | WhiteSand
                | PinkSand
                | BlackSand
                | GreenSand
                | Rock(_, RockForm::Gravel),
        )
}

/// Whether the top of this block is a whole face that something can stand on (Minecraft's
/// `isFaceSturdy(UP)`): solid ground ([`ground`]), ice, and logs. Not leaves: Minecraft
/// gives them no support shape, so what may stand on leaves says so itself.
pub fn sturdy(block: TerrainBlock) -> bool {
    ground(block)
        || matches!(
            block,
            TerrainBlock::Ice
                | TerrainBlock::SeaIce
                | TerrainBlock::Wood(_, WoodPart::Log(_) | WoodPart::Bark)
        )
}

/// Whether guano can lie on this block (TFC's `creeping_stone_plantable_on`: the
/// `c:stones`, `c:cobblestones` and `c:sandstone` tags): raw and hardened stone, cobble,
/// mossy cobble and sandstone. TFC's cut and smooth sandstones count too, but worldgen makes
/// none of them.
pub fn creeping_stone(block: TerrainBlock) -> bool {
    use crate::rock::RockForm;
    use TerrainBlock::*;
    matches!(
        block,
        Rock(
            _,
            RockForm::Raw | RockForm::Hardened | RockForm::Cobble | RockForm::MossyCobble
        ) | YellowSandstone
            | RedSandstone
            | BrownSandstone
            | WhiteSandstone
            | PinkSandstone
            | BlackSandstone
            | GreenSandstone
    )
}

/// Whether an anemone or starfish can attach to this block (TFC's
/// `anemone_plantable_on`: its stones, cobble, gravels, sands and sandstone).
pub fn anemone_ground(block: TerrainBlock) -> bool {
    use crate::rock::RockForm;
    use TerrainBlock::*;
    creeping_stone(block)
        || matches!(
            block,
            Sand | Gravel
                | YellowSand
                | RedSand
                | BrownSand
                | WhiteSand
                | PinkSand
                | BlackSand
                | GreenSand
                | Rock(_, RockForm::Gravel)
        )
}

/// Whether a desert plant can grow on this block (TFC's `dry_plant_plantable_on`): soil,
/// sand, gravel or sandstone.
pub fn dry(block: TerrainBlock) -> bool {
    use crate::rock::RockForm;
    use TerrainBlock::*;
    soil(block)
        || matches!(
            block,
            Sand | Gravel
                | YellowSand
                | RedSand
                | BrownSand
                | WhiteSand
                | PinkSand
                | BlackSand
                | GreenSand
                | YellowSandstone
                | RedSandstone
                | BrownSandstone
                | WhiteSandstone
                | PinkSandstone
                | BlackSandstone
                | GreenSandstone
                | Rock(_, RockForm::Gravel),
        )
}

/// Whether something can lie on top of this block: anything solid, but not ice (TFC's
/// loose rocks refuse ice) and not anything that's only part of a block.
pub fn ground(block: TerrainBlock) -> bool {
    use crate::rock::RockForm;
    !matches!(
        block,
        TerrainBlock::Air
            | TerrainBlock::Water(_)
            | TerrainBlock::Lava
            | TerrainBlock::Ice
            | TerrainBlock::SeaIce
            | TerrainBlock::Calcite(_)
            | TerrainBlock::Icicle(_)
            | TerrainBlock::Wood(..)
            | TerrainBlock::FallenLeaves(..)
            | TerrainBlock::Krummholz(..)
            | TerrainBlock::Stick(_)
            | TerrainBlock::Pinecone
            | TerrainBlock::ShortGrass(..)
            | TerrainBlock::Plant(_)
            | TerrainBlock::TallPlant(..)
            | TerrainBlock::Crop(..)
            | TerrainBlock::BerryBush(..)
            | TerrainBlock::Cane(..)
            | TerrainBlock::FruitBranch(..)
            | TerrainBlock::FruitLeaves(_)
            | TerrainBlock::Banana(_)
            | TerrainBlock::SmallOre(_)
            | TerrainBlock::Kelp(..)
            | TerrainBlock::ColumnPlant(..)
            | TerrainBlock::Vines(_)
            | TerrainBlock::SaguaroFruit
            | TerrainBlock::Bamboo(..)
            | TerrainBlock::Groundcover(_)
            | TerrainBlock::Creeping(..)
            | TerrainBlock::Rotatable(..)
            | TerrainBlock::GiantKelp(_)
            | TerrainBlock::GiantKelpFlower(..)
            | TerrainBlock::Coral(..)
            | TerrainBlock::Rock(
                _,
                RockForm::Spike(_) | RockForm::Loose(_) | RockForm::MossyLoose(_)
            )
    )
}

/// Whether a block doesn't count as solid beside a plant that wants room
/// ([`Condition::PlantOnSoil`]): TFC's `NoSolidNeighborsPlacement.isNonSolid`, which is
/// air, water or lava, anything in its `single_block_replaceable` tag (small flowers, short
/// grasses, fallen leaves) or its `can_be_snow_piled` tag (things lying on the ground,
/// most plants). Leaves, logs and the ground are solid, and so are a few plants: see
/// [`crate::plants::Plant::non_solid`].
pub fn non_solid(block: TerrainBlock) -> bool {
    use crate::rock::RockForm;
    match block {
        TerrainBlock::Air
        | TerrainBlock::Water(_)
        | TerrainBlock::Lava
        | TerrainBlock::ShortGrass(..)
        | TerrainBlock::FallenLeaves(..)
        | TerrainBlock::Stick(_)
        | TerrainBlock::Pinecone
        | TerrainBlock::SmallOre(_)
        | TerrainBlock::Groundcover(_)
        | TerrainBlock::Wood(_, WoodPart::Twig)
        | TerrainBlock::Rock(_, RockForm::Loose(_) | RockForm::MossyLoose(_)) => true,
        TerrainBlock::Plant(plant) => plant.non_solid(),
        TerrainBlock::TallPlant(plant, _) => plant.non_solid(),
        // TFC's `can_be_snow_piled` lists every wild crop.
        TerrainBlock::Crop(..) => true,
        _ => false,
    }
}

/// Whether a tree's roots can grow into this block as tree roots (TFC's
/// `SpecialRootPlacer.canPlaceRoot`, less the soil it turns: `isAirOrEmptyFluid` or
/// `single_block_replaceable`): air, water of any kind, lava, short grass, fallen leaves. TFC's
/// small flowers and humus give way too; we don't make them stand aside.
///
/// * `block`: The block there.
pub fn open_to_roots(block: TerrainBlock) -> bool {
    matches!(
        block,
        TerrainBlock::Air
            | TerrainBlock::Water(_)
            | TerrainBlock::Lava
            | TerrainBlock::ShortGrass(..)
            | TerrainBlock::FallenLeaves(..)
    )
}

/// What a block becomes when put into a cell, keeping the cell's water (TFC's
/// `FluidHelpers.fillWithFluid`, as its vein indicators use it, with the spot checked by
/// `EnvironmentHelpers.isWorldgenReplaceable`'s `isAirOrEmptyFluid`).
///
/// * `block`: What's being placed.
/// * `there`: What's in the cell now.
///
/// Returns the block and the water it holds: `Some((block, None))` into air,
/// `Some((block, Some(fluid)))` into water it can hold ([`TerrainBlock::can_hold`]),
/// and `None` if it can't go there (water it can't hold, or anything else). TFC's
/// `single_block_replaceable` blocks (which these can also replace) aren't done.
pub fn fill_with_fluid(
    block: TerrainBlock,
    there: TerrainBlock,
) -> Option<(TerrainBlock, Option<Fluid>)> {
    match there {
        TerrainBlock::Air => Some((block, None)),
        TerrainBlock::Water(fluid) if block.can_hold(fluid) => Some((block, Some(fluid))),
        _ => None,
    }
}

/// One block a feature wants to place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Placement {
    /// Where, in world coordinates (TFC y).
    pub pos: [i32; 3],
    pub block: TerrainBlock,
    pub condition: Condition,
}

/// Every placement one chunk's features want to make, by step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placements {
    /// The chunk whose features these are.
    chunk: (i32, i32),
    /// One list per step, in [`Step::ALL`] order.
    by_step: [Vec<Placement>; Step::ALL.len()],
}

impl Placements {
    /// No placements yet, for the chunk `(chunk_x, chunk_z)`.
    pub fn new(chunk_x: i32, chunk_z: i32) -> Self {
        Self {
            chunk: (chunk_x, chunk_z),
            by_step: Default::default(),
        }
    }

    /// The chunk whose features these are.
    pub fn chunk(&self) -> (i32, i32) {
        self.chunk
    }

    /// Adds a placement, after the others for its step.
    pub fn push(&mut self, step: Step, placement: Placement) {
        self.by_step[step as usize].push(placement);
    }

    /// The placements for one step, in the order they were added.
    pub fn step(&self, step: Step) -> &[Placement] {
        &self.by_step[step as usize]
    }

    /// How many placements there are, over every step.
    pub fn len(&self) -> usize {
        self.by_step.iter().map(Vec::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Where a placement lands in chunk `(chunk_x, chunk_z)`, as local indices, or `None`
/// if it's in another chunk (or outside the world).
///
/// For [`Condition::OnSurface`] and the like, the y comes from the column: the block
/// above its surface. The conditions that compare against the column's surface
/// ([`Condition::OnSurfaceNear`], [`Condition::CaveFloor`]) are checked here too, and
/// give `None` when they fail.
fn local(
    placement: &Placement,
    chunk: &TerrainChunk,
    chunk_x: i32,
    chunk_z: i32,
) -> Option<(usize, usize, usize)> {
    let [x, y, z] = placement.pos;
    let (lx, lz) = (x - 16 * chunk_x, z - 16 * chunk_z);
    if !(0..16).contains(&lx) || !(0..16).contains(&lz) {
        return None;
    }
    // The first free block above the ground: TFC's `OCEAN_FLOOR_WG` height.
    let above_ground = chunk.height(lx as usize, lz as usize) + 1;
    let y = match placement.condition {
        Condition::OnSurface
        | Condition::OnSurfaceSoil
        | Condition::OnSurfaceDry
        | Condition::OnSurfaceGrassSoil
        | Condition::PlantOnSoil { .. }
        | Condition::Underwater { .. }
        | Condition::Emergent { .. }
        | Condition::SubmergedTall { .. }
        | Condition::Groundcover { .. }
        | Condition::WildCrop
        | Condition::FloodedCrop
        | Condition::StationaryBush
        | Condition::WaterloggedBush
        | Condition::OnStone => above_ground,
        Condition::Floating { .. } => {
            let mut y = above_ground;
            while y - MIN_Y < WORLD_HEIGHT as i32
                && chunk
                    .fluid(lx as usize, (y - MIN_Y) as usize, lz as usize)
                    .is_some()
            {
                y += 1;
            }
            y
        }
        Condition::OnSurfaceNear { depth } => {
            if (above_ground - y).abs() >= depth as i32 {
                return None;
            }
            above_ground
        }
        Condition::CaveFloor => {
            if y > above_ground - 5 {
                return None;
            }
            y
        }
        Condition::Always
        | Condition::Replaceable
        | Condition::OnSoil
        | Condition::Soil(_)
        | Condition::Root
        | Condition::Lake { .. }
        | Condition::Spring { .. }
        | Condition::Pool
        | Condition::Filled
        | Condition::CaveMoss { .. }
        | Condition::CaveSpring
        | Condition::OnBed
        | Condition::Bamboo { .. }
        | Condition::Rivulet(_)
        | Condition::SoilColumn { .. }
        | Condition::Kelp
        | Condition::Creeping { .. }
        | Condition::Rotatable
        | Condition::GiantKelp
        | Condition::SpreadingBush
        | Condition::Cane
        | Condition::FruitTree
        | Condition::Column { .. }
        | Condition::Vines { .. }
        | Condition::VineBelow
        | Condition::Saguaro
        | Condition::ForestGroundcover
        | Condition::Open
        | Condition::TidePool
        | Condition::Coral => y,
    };
    let ly = y - MIN_Y;
    (0..WORLD_HEIGHT as i32)
        .contains(&ly)
        .then_some((lx as usize, ly as usize, lz as usize))
}

/// Whether a placement's condition holds in the chunk, at its local position.
fn holds(chunk: &TerrainChunk, placement: &Placement, (x, y, z): (usize, usize, usize)) -> bool {
    let on = |test: fn(TerrainBlock) -> bool| {
        chunk.get(x, y, z) == TerrainBlock::Air && y > 0 && test(chunk.get(x, y - 1, z))
    };
    match placement.condition {
        Condition::Always => true,
        Condition::Replaceable => replaceable(chunk.get(x, y, z)),
        Condition::OnSoil => on(soil),
        Condition::OnSurface => on(ground),
        Condition::OnSurfaceSoil => on(soil),
        Condition::OnSurfaceDry => on(dry),
        Condition::OnSurfaceGrassSoil => on(grass_soil),
        Condition::PlantOnSoil {
            tall,
            no_solid_neighbours,
        } => {
            let room_above =
                !tall || (y + 1 < WORLD_HEIGHT && chunk.get(x, y + 1, z) == TerrainBlock::Air);
            // The neighbours inside this chunk; the feature checked the terrain of the others.
            let beside = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                .into_iter()
                .filter_map(|(dx, dz)| {
                    let (nx, nz) = (x.checked_add_signed(dx)?, z.checked_add_signed(dz)?);
                    (nx < 16 && nz < 16).then(|| chunk.get(nx, y, nz))
                });
            // Tall plants are TFC's tall grasses and shrubs, which stand where short grass
            // can (`grass_plantable_on`, peat too); the rest, on `bush_plantable_on`.
            let footing = if tall { grass_soil } else { soil };
            on(footing) && room_above && (!no_solid_neighbours || beside.into_iter().all(non_solid))
        }
        Condition::OnSurfaceNear { .. } | Condition::CaveFloor => {
            fill_with_fluid(placement.block, chunk.get(x, y, z)).is_some()
                && y > 0
                && match placement.block {
                    // The blood lilies over kaolin.
                    TerrainBlock::Plant(_) => soil(chunk.get(x, y - 1, z)),
                    _ => ground(chunk.get(x, y - 1, z)),
                }
        }
        Condition::Soil(change) => change.turn(chunk.get(x, y, z)).is_some(),
        Condition::Lake { replaces_water } => {
            crate::lakes::fillable(chunk.get(x, y, z), chunk.fluid(x, y, z), replaces_water)
        }
        // It cuts down to three blocks under its place.
        Condition::Rivulet(_) => y >= 3,
        Condition::Spring {
            source,
            outside_rock,
            outside_air,
        } => {
            use crate::springs::{Beside, spring_fits};
            spring_fits(Beside::of(chunk.get(x, y, z), source), |d| {
                match beside(chunk, (x, y, z), d) {
                    Some(block) => Beside::of(block, source),
                    None if outside_rock.contains(d) => Beside::Rock,
                    None if outside_air.contains(d) => Beside::Air,
                    None => Beside::Other,
                }
            })
        }
        Condition::Pool => {
            y + 1 >= WORLD_HEIGHT || {
                let above = chunk.get(x, y + 1, z);
                above.is_water() || worldgen_replaceable(above)
            }
        }
        Condition::Filled => !open_cell(chunk.get(x, y, z)),
        Condition::CaveMoss { .. } => chunk.get(x, y, z) == TerrainBlock::Air,
        Condition::CaveSpring => {
            y > 0
                && chunk.get(x, y - 1, z) == TerrainBlock::Air
                && crate::cave_vegetation::is_stone(chunk.get(x, y, z))
        }
        Condition::OnBed => {
            let there = chunk.get(x, y, z);
            (there.is_water() || worldgen_replaceable(there))
                && y > 0
                && sturdy(chunk.get(x, y - 1, z))
        }
        Condition::Bamboo { .. } => on(dirt),
        Condition::WildCrop => {
            let tall = placement.block.upper_half().is_some();
            y > 0
                && (!tall || y + 1 < WORLD_HEIGHT)
                && crate::crops::wild_crop_fits(
                    chunk.get(x, y, z),
                    chunk.fluid(x, y, z),
                    chunk.get(x, y - 1, z),
                )
        }
        Condition::FloodedCrop => {
            y > 0
                && crate::crops::flooded_crop_fits(
                    chunk.get(x, y, z),
                    chunk.fluid(x, y, z),
                    chunk.get(x, y - 1, z),
                    (y + 1 < WORLD_HEIGHT)
                        .then(|| chunk.fluid(x, y + 1, z))
                        .flatten(),
                )
        }
        Condition::StationaryBush => {
            y > 0
                && crate::berries::stationary_bush_fits(
                    chunk.get(x, y, z),
                    chunk.fluid(x, y, z),
                    chunk.get(x, y - 1, z),
                )
        }
        Condition::WaterloggedBush => {
            y > 0
                && crate::berries::waterlogged_bush_fits(chunk.get(x, y, z), chunk.get(x, y - 1, z))
        }
        Condition::SpreadingBush => {
            let TerrainBlock::BerryBush(bush, _) = placement.block else {
                return false;
            };
            y > 0
                && worldgen_replaceable(chunk.get(x, y, z))
                && chunk.fluid(x, y, z).is_none()
                && crate::berries::spreading_bush_survives(bush, chunk.get(x, y - 1, z))
        }
        Condition::FruitTree => {
            crate::fruit_trees::fruit_tree_fits(chunk.get(x, y, z), chunk.fluid(x, y, z))
        }
        Condition::Cane => {
            let TerrainBlock::Cane(bush, facing) = placement.block else {
                return false;
            };
            let [bx, _, bz] = facing.opposite().step([x as i32, y as i32, z as i32]);
            let from_bush = !(0..16).contains(&bx)
                || !(0..16).contains(&bz)
                || matches!(
                    chunk.get(bx as usize, y, bz as usize),
                    TerrainBlock::BerryBush(b, _) if b == bush
                );
            worldgen_replaceable(chunk.get(x, y, z)) && chunk.fluid(x, y, z).is_none() && from_bush
        }
        Condition::Root => {
            let there = chunk.get(x, y, z);
            SoilChange::Roots.turn(there).is_some() || open_to_roots(there)
        }
        Condition::SoilColumn { change, depth } => {
            column_cells(y, depth).any(|y| change.turn(chunk.get(x, y, z)).is_some())
        }
        Condition::Underwater { water } => {
            chunk.get(x, y, z) == TerrainBlock::Water(water)
                && y > 0
                && sea_bed(chunk.get(x, y - 1, z))
        }
        Condition::Emergent { water, halophyte } => {
            let bed = if halophyte { dirt } else { sea_bed };
            chunk.get(x, y, z) == TerrainBlock::Water(water)
                && y > 0
                && bed(chunk.get(x, y - 1, z))
                && y + 1 < WORLD_HEIGHT
                && chunk.get(x, y + 1, z) == TerrainBlock::Air
        }
        Condition::SubmergedTall { water } => {
            chunk.get(x, y, z) == TerrainBlock::Water(water)
                && y > 0
                && sea_bed(chunk.get(x, y - 1, z))
                && y + 1 < WORLD_HEIGHT
                && chunk.get(x, y + 1, z) == TerrainBlock::Water(water)
        }
        Condition::Floating { water } => {
            chunk.get(x, y, z) == TerrainBlock::Air
                && y > 0
                && chunk.fluid(x, y - 1, z) == Some(water)
        }
        Condition::Groundcover { salt_water_only } => {
            let there = chunk.get(x, y, z);
            (!salt_water_only || there == TerrainBlock::Water(Fluid::Salt))
                && fill_with_fluid(placement.block, there).is_some()
                && y > 0
                && sturdy(chunk.get(x, y - 1, z))
        }
        Condition::OnStone => on(creeping_stone),
        Condition::Creeping { outside } => {
            let room = match placement.block {
                TerrainBlock::Creeping(plant, _) if plant.on_land() => worldgen_replaceable,
                _ => open_or_salt,
            };
            room(chunk.get(x, y, z))
                && !creeping_faces(chunk, placement, outside, (x, y, z)).is_empty()
        }
        Condition::Rotatable => {
            let TerrainBlock::Rotatable(_, facing) = placement.block else {
                return false;
            };
            open_or_salt(chunk.get(x, y, z))
                && neighbour((x, y, z), facing.opposite())
                    .is_none_or(|(nx, ny, nz)| anemone_ground(chunk.get(nx, ny, nz)))
        }
        Condition::GiantKelp => chunk.get(x, y, z) == TerrainBlock::Water(Fluid::Salt),
        Condition::Coral => {
            use crate::coral::CoralForm;
            let there = chunk.get(x, y, z);
            there == TerrainBlock::Water(Fluid::Salt)
                || (matches!(placement.block, TerrainBlock::CoralBlock(_))
                    && matches!(
                        there,
                        TerrainBlock::Coral(_, CoralForm::Plant | CoralForm::Fan)
                    ))
        }
        Condition::Vines { outside } => {
            chunk.get(x, y, z) == TerrainBlock::Air
                && crate::vines::vine_side(|d| beside(chunk, (x, y, z), d), outside).is_some()
        }
        Condition::VineBelow => {
            chunk.get(x, y, z) == TerrainBlock::Air
                && y + 1 < WORLD_HEIGHT
                && matches!(chunk.get(x, y + 1, z), TerrainBlock::Vines(_))
        }
        Condition::Saguaro => crate::saguaro::saguaro_fits(placement.block, chunk.get(x, y, z)),
        Condition::ForestGroundcover => {
            worldgen_replaceable(chunk.get(x, y, z)) && y > 0 && sturdy(chunk.get(x, y - 1, z))
        }
        Condition::Open => {
            let there = chunk.get(x, y, z);
            there.is_water() || worldgen_replaceable(there)
        }
        Condition::TidePool => y + 1 >= WORLD_HEIGHT || chunk.get(x, y + 1, z) == TerrainBlock::Air,
        Condition::Column { grows, first } => {
            let TerrainBlock::ColumnPlant(plant, _) = placement.block else {
                return false;
            };
            let behind = match grows {
                crate::vines::Grows::Down => (y + 1 < WORLD_HEIGHT).then(|| chunk.get(x, y + 1, z)),
                crate::vines::Grows::Up => (y > 0).then(|| chunk.get(x, y - 1, z)),
            };
            behind.is_some_and(|behind| {
                crate::vines::column_fits(grows, first, plant, chunk.get(x, y, z), behind)
            })
        }
        Condition::Kelp => {
            let TerrainBlock::Kelp(kelp, _) = placement.block else {
                return false;
            };
            let below = if y > 0 {
                chunk.get(x, y - 1, z)
            } else {
                TerrainBlock::Air
            };
            chunk.get(x, y, z) == TerrainBlock::Water(Fluid::Salt)
                && (matches!(below, TerrainBlock::Kelp(k, _) if k == kelp)
                    || matches!(below, TerrainBlock::Wood(_, WoodPart::Leaves))
                    || sturdy(below))
        }
    }
}

/// The block beside a chunk-local cell in a direction, if that's in the chunk.
///
/// * `chunk`: The chunk.
/// * `at`: The cell, local.
/// * `direction`: Which way.
fn beside(
    chunk: &TerrainChunk,
    at: (usize, usize, usize),
    direction: crate::direction::Direction,
) -> Option<TerrainBlock> {
    neighbour(at, direction).map(|(nx, ny, nz)| chunk.get(nx, ny, nz))
}

/// Whether a cell can take a plant that may only hold salt water: air, or salt water.
fn open_or_salt(block: TerrainBlock) -> bool {
    matches!(block, TerrainBlock::Air | TerrainBlock::Water(Fluid::Salt))
}

/// Whether there's nothing solid in a cell: air, water or lava.
fn open_cell(block: TerrainBlock) -> bool {
    matches!(
        block,
        TerrainBlock::Air | TerrainBlock::Water(_) | TerrainBlock::Lava
    )
}

/// The cell one step from a chunk-local cell, if it's inside the chunk and the world.
///
/// * `at`: The cell, local.
/// * `direction`: Which way to step.
fn neighbour(
    (x, y, z): (usize, usize, usize),
    direction: crate::direction::Direction,
) -> Option<(usize, usize, usize)> {
    let [dx, dy, dz] = direction.offset();
    let (nx, ny, nz) = (
        x.checked_add_signed(dx as isize)?,
        y.checked_add_signed(dy as isize)?,
        z.checked_add_signed(dz as isize)?,
    );
    (nx < 16 && ny < WORLD_HEIGHT && nz < 16).then_some((nx, ny, nz))
}

/// The faces a creeping plant clings to in a cell (TFC's
/// `CreepingPlantBlock.updateStateFromSides`): each neighbour in the chunk it can creep
/// on, and those past the chunk's edge that the feature found it could (`outside`).
/// Empty if the placement isn't a creeping plant.
///
/// * `chunk`: The chunk.
/// * `placement`: The placement.
/// * `outside`: The faces past the chunk's edge it can cling to.
/// * `at`: The cell, local.
fn creeping_faces(
    chunk: &TerrainChunk,
    placement: &Placement,
    outside: Directions,
    at: (usize, usize, usize),
) -> Directions {
    let TerrainBlock::Creeping(plant, _) = placement.block else {
        return Directions::NONE;
    };
    crate::direction::Direction::ALL
        .into_iter()
        .filter(|&d| match neighbour(at, d) {
            Some((nx, ny, nz)) => crate::clinging::creeps_on(plant, chunk.get(nx, ny, nz)),
            None => outside.contains(d),
        })
        .collect()
}

/// Turns hot springs' pool cells that lie under fresh water into fresh water: no spring
/// shows on the bed of a lake, and a dry one leaves no pocket of air there. A departure
/// from TFC, whose springs and lakes overlap as they fall.
///
/// It's done column by column once everything is in, so it comes out the same whichever
/// was placed first, and in every chunk a spring crosses. The bowl of hardened rock stays.
///
/// * `chunk`: The chunk.
/// * `pools`: The pool cells, as positions in the chunk.
fn drown_pools(chunk: &mut TerrainChunk, pools: &[(usize, usize, usize)]) {
    for &(x, y, z) in pools {
        if y + 1 < WORLD_HEIGHT && chunk.fluid(x, y + 1, z) == Some(Fluid::Fresh) {
            chunk.set(x, y, z, TerrainBlock::Water(Fluid::Fresh));
        }
    }
}

/// Finishes chunk `(chunk_x, chunk_z)` by applying every placement that lands in it,
/// from the placements of the chunks around it.
///
/// For each step in order, the origins in order of chunk position (x, then z), and each
/// origin's placements in order: if the placement is inside this chunk and its
/// condition holds now, set the block. Placements outside the chunk are skipped: the
/// chunk they're in applies them.
///
/// * `chunk`: The generated chunk, before features.
/// * `chunk_x`, `chunk_z`: Its position, in chunks.
/// * `origins`: The placements of the 9 chunks around it, itself included, in any order.
///   (Others can be passed too; only the placements inside this chunk count.)
///
/// Returns how many blocks were placed.
pub fn apply(
    chunk: &mut TerrainChunk,
    chunk_x: i32,
    chunk_z: i32,
    origins: &[&Placements],
) -> usize {
    let mut ordered: Vec<&Placements> = origins.to_vec();
    ordered.sort_by_key(|p| p.chunk);
    let mut placed = 0;
    // The cells hot springs filled or opened, to drown if a lake covers them.
    let mut pools = Vec::new();
    for step in Step::ALL {
        for origin in &ordered {
            for placement in origin.step(step) {
                let Some(at) = local(placement, chunk, chunk_x, chunk_z) else {
                    continue;
                };
                if holds(chunk, placement, at) {
                    let (x, y, z) = at;
                    let there = chunk.get(x, y, z);
                    // The fluids TFC schedules a tick of as it places them.
                    if matches!(
                        placement.condition,
                        Condition::Spring { .. }
                            | Condition::CaveSpring
                            | Condition::Pool
                            | Condition::Lake { .. }
                    ) {
                        chunk.wake_fluid(x, y, z);
                    }
                    match placement.condition {
                        Condition::Soil(change) => {
                            let turned =
                                change.turn(there).expect("the condition checked it turns");
                            chunk.set(x, y, z, turned);
                        }
                        Condition::Root => match SoilChange::Roots.turn(there) {
                            Some(turned) => chunk.set(x, y, z, turned),
                            None => match chunk.fluid(x, y, z) {
                                Some(fluid) if TerrainBlock::TreeRoots.can_hold(fluid) => {
                                    chunk.set_waterlogged(x, y, z, TerrainBlock::TreeRoots, fluid)
                                }
                                _ => chunk.set(x, y, z, TerrainBlock::TreeRoots),
                            },
                        },
                        Condition::Rivulet(bed) => {
                            crate::volcanic_features::cut_rivulet(chunk, (x, y, z), bed);
                        }
                        Condition::Spring { .. } => {
                            chunk.set(x, y, z, placement.block);
                            // There's always rock or ice above: the condition checked.
                            if let TerrainBlock::Rock(rock, _) = chunk.get(x, y + 1, z) {
                                let roof = TerrainBlock::Rock(rock, RockForm::Hardened);
                                chunk.set(x, y + 1, z, roof);
                            }
                        }
                        Condition::Pool => {
                            if matches!(placement.block, TerrainBlock::Air)
                                || placement.block == TerrainBlock::Water(Fluid::Spring)
                            {
                                pools.push(at);
                            }
                            chunk.set(x, y, z, placement.block);
                            if y + 1 < WORLD_HEIGHT && !chunk.get(x, y + 1, z).is_water() {
                                chunk.set(x, y + 1, z, TerrainBlock::Air);
                            }
                        }
                        Condition::CaveMoss { mossy, guano } => {
                            crate::cave_vegetation::grow_moss(chunk, (x, y, z), mossy, guano);
                        }
                        Condition::Bamboo { height } => {
                            crate::bamboo::grow(chunk, (x, y, z), placement.block, height);
                        }
                        Condition::SoilColumn { change, depth } => {
                            for y in column_cells(y, depth) {
                                if let Some(turned) = change.turn(chunk.get(x, y, z)) {
                                    chunk.set(x, y, z, turned);
                                }
                            }
                        }
                        Condition::OnSurfaceNear { .. }
                        | Condition::CaveFloor
                        | Condition::Groundcover { .. } => {
                            match fill_with_fluid(placement.block, there)
                                .expect("the condition checked it fits")
                            {
                                (block, Some(fluid)) => {
                                    chunk.set_waterlogged(x, y, z, block, fluid)
                                }
                                (block, None) => chunk.set(x, y, z, block),
                            }
                        }
                        Condition::Underwater { water } => {
                            chunk.set_waterlogged(x, y, z, placement.block, water);
                        }
                        Condition::WaterloggedBush => {
                            chunk.set_waterlogged(x, y, z, placement.block, Fluid::Fresh);
                        }
                        Condition::FloodedCrop => match there {
                            TerrainBlock::Water(fluid) => {
                                chunk.set_waterlogged(x, y, z, placement.block, fluid)
                            }
                            _ => chunk.set(x, y, z, placement.block),
                        },
                        Condition::Kelp | Condition::GiantKelp => {
                            chunk.set_waterlogged(x, y, z, placement.block, Fluid::Salt);
                        }
                        Condition::Coral | Condition::TidePool => {
                            if placement.block.can_hold(Fluid::Salt) {
                                chunk.set_waterlogged(x, y, z, placement.block, Fluid::Salt);
                            } else {
                                chunk.set(x, y, z, placement.block);
                            }
                        }
                        Condition::Creeping { outside } => {
                            let TerrainBlock::Creeping(plant, _) = placement.block else {
                                unreachable!("the condition checked it's a creeping plant");
                            };
                            let faces = creeping_faces(chunk, placement, outside, (x, y, z));
                            hold_if_salt(chunk, (x, y, z), TerrainBlock::Creeping(plant, faces));
                        }
                        Condition::Rotatable => {
                            hold_if_salt(chunk, (x, y, z), placement.block);
                        }
                        Condition::Vines { outside } => {
                            let side =
                                crate::vines::vine_side(|d| beside(chunk, (x, y, z), d), outside)
                                    .expect("the condition checked it has a side");
                            chunk.set(x, y, z, TerrainBlock::Vines(Directions::only(side)));
                        }
                        Condition::VineBelow => {
                            let above = chunk.get(x, y + 1, z);
                            chunk.set(x, y, z, above);
                        }
                        Condition::Column { grows, .. } => {
                            let ahead = match grows {
                                crate::vines::Grows::Down => {
                                    (y > 0).then(|| chunk.get(x, y - 1, z))
                                }
                                crate::vines::Grows::Up => {
                                    (y + 1 < WORLD_HEIGHT).then(|| chunk.get(x, y + 1, z))
                                }
                            };
                            let block = crate::vines::column_block(placement.block, ahead);
                            chunk.set(x, y, z, block);
                        }
                        Condition::Emergent { water, .. } | Condition::SubmergedTall { water } => {
                            chunk.set_waterlogged(x, y, z, placement.block, water);
                            let upper = placement
                                .block
                                .upper_half()
                                .expect("only tall plants grow this way");
                            // Out of the water, or under it with the lower half.
                            if chunk.get(x, y + 1, z) == TerrainBlock::Air {
                                chunk.set(x, y + 1, z, upper);
                            } else {
                                chunk.set_waterlogged(x, y + 1, z, upper, water);
                            }
                        }
                        _ => {
                            chunk.set(x, y, z, placement.block);
                            // A tall plant's upper half goes in with it (the condition
                            // checked there's room).
                            if let Some(upper) = placement.block.upper_half() {
                                chunk.set(x, y + 1, z, upper);
                            }
                        }
                    }
                    placed += 1;
                }
            }
        }
    }
    drown_pools(chunk, &pools);
    placed
}

/// The cells of a [`Condition::SoilColumn`], bottom up: from `depth` below the top to the
/// top, those inside the world.
///
/// * `top`: The top cell's local y.
/// * `depth`: How far below it the column reaches.
fn column_cells(top: usize, depth: u8) -> impl Iterator<Item = usize> {
    top.saturating_sub(depth as usize)..=top
}

/// Puts a block into a cell, holding the cell's salt water if it's water (the cell was
/// checked to be air or salt water).
///
/// * `chunk`: The chunk.
/// * `at`: The cell, local.
/// * `block`: What to put there.
fn hold_if_salt(chunk: &mut TerrainChunk, (x, y, z): (usize, usize, usize), block: TerrainBlock) {
    if chunk.get(x, y, z) == TerrainBlock::Water(Fluid::Salt) {
        chunk.set_waterlogged(x, y, z, block, Fluid::Salt);
    } else {
        chunk.set(x, y, z, block);
    }
}

/// The 9 chunk positions around `(chunk_x, chunk_z)`, itself included, x outer.
pub fn neighbourhood(chunk_x: i32, chunk_z: i32) -> [(i32, i32); 9] {
    std::array::from_fn(|i| (chunk_x + i as i32 / 3 - 1, chunk_z + i as i32 % 3 - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STONE: TerrainBlock = TerrainBlock::Stone;
    const DIRT: TerrainBlock = TerrainBlock::DIRT;

    #[test]
    fn a_lake_takes_the_grass_off_its_bed() {
        use crate::soil::{Soil, SoilBlock};
        let soil = |b| TerrainBlock::Soil(b, Soil::Podzol);
        let bare = |b| SoilChange::Bare.turn(b);
        assert_eq!(bare(soil(SoilBlock::Grass)), Some(soil(SoilBlock::Dirt)));
        assert_eq!(
            bare(soil(SoilBlock::ClayGrass)),
            Some(soil(SoilBlock::Clay))
        );
        assert_eq!(bare(TerrainBlock::PeatGrass), Some(TerrainBlock::Peat));
        for b in [SoilBlock::Dirt, SoilBlock::Duff, SoilBlock::Mud] {
            assert_eq!(bare(soil(b)), None, "{b:?}");
        }
        assert_eq!(bare(STONE), None);
    }

    #[test]
    fn roots_take_grass_dirt_and_mud_of_every_soil_and_nothing_else() {
        use crate::soil::{Soil, SoilBlock};
        for soil in Soil::ALL {
            for block in SoilBlock::ALL {
                let turned = SoilChange::Roots.turn(TerrainBlock::Soil(block, soil));
                let expected = match block {
                    SoilBlock::Grass | SoilBlock::Dirt => Some(SoilBlock::RootedDirt),
                    SoilBlock::Mud => Some(SoilBlock::MuddyRoots),
                    _ => None,
                };
                assert_eq!(turned, expected.map(|b| TerrainBlock::Soil(b, soil)));
            }
        }
        assert_eq!(SoilChange::Roots.turn(TerrainBlock::Peat), None);
        assert_eq!(SoilChange::Roots.turn(STONE), None);
    }

    #[test]
    fn a_mangrove_root_roots_soil_and_fills_water_and_air_with_tree_roots() {
        use crate::flow::Flow;
        use crate::soil::{Soil, SoilBlock};
        let mut chunk = TerrainChunk::new();
        let cells = [
            TerrainBlock::Water(Fluid::Salt),
            TerrainBlock::Water(Fluid::River(Flow::N)),
            TerrainBlock::Air,
            TerrainBlock::Soil(SoilBlock::Mud, Soil::Fluvisol),
            TerrainBlock::Soil(SoilBlock::Grass, Soil::Oxisol),
            STONE,
        ];
        for (x, block) in cells.into_iter().enumerate() {
            chunk.set(x, 100, 0, block);
        }
        let mut out = Placements::new(0, 0);
        for x in 0..cells.len() as i32 {
            out.push(
                Step::LargeFeatures,
                place(
                    [x, 100 + MIN_Y, 0],
                    TerrainBlock::TreeRoots,
                    Condition::Root,
                ),
            );
        }
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), 5);
        let at = |x| (chunk.get(x, 100, 0), chunk.fluid(x, 100, 0));
        assert_eq!(at(0), (TerrainBlock::TreeRoots, Some(Fluid::Salt)));
        assert_eq!(
            at(1),
            (TerrainBlock::TreeRoots, None),
            "nothing holds river water"
        );
        assert_eq!(at(2), (TerrainBlock::TreeRoots, None));
        assert_eq!(
            at(3).0,
            TerrainBlock::Soil(SoilBlock::MuddyRoots, Soil::Fluvisol)
        );
        assert_eq!(
            at(4).0,
            TerrainBlock::Soil(SoilBlock::RootedDirt, Soil::Oxisol)
        );
        assert_eq!(at(5).0, STONE);
    }

    #[test]
    fn rooted_dirt_is_dirt_but_muddy_roots_are_no_soil_at_all() {
        use crate::soil::{Soil, SoilBlock};
        let rooted = TerrainBlock::Soil(SoilBlock::RootedDirt, Soil::Entisol);
        let muddy = TerrainBlock::Soil(SoilBlock::MuddyRoots, Soil::Entisol);
        assert!(dirt(rooted) && soil(rooted) && grass_soil(rooted));
        assert!(!dirt(muddy) && !soil(muddy) && !grass_soil(muddy));
        // The forest soil areas take rooted dirt along with the rest, but not muddy roots.
        assert_eq!(
            SoilChange::Podzol.turn(rooted),
            Some(TerrainBlock::Soil(SoilBlock::RootedDirt, Soil::Podzol))
        );
        for change in [
            SoilChange::Podzol,
            SoilChange::Alfisol,
            SoilChange::Mollisol,
        ] {
            assert_eq!(change.turn(muddy), None, "{change:?}");
        }
    }

    fn place(pos: [i32; 3], block: TerrainBlock, condition: Condition) -> Placement {
        Placement {
            pos,
            block,
            condition,
        }
    }

    fn at(chunk: &TerrainChunk, [x, y, z]: [i32; 3]) -> TerrainBlock {
        chunk.get(x as usize, (y - MIN_Y) as usize, z as usize)
    }

    /// Grass at y = 63, air above.
    fn grassland() -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::GRASS);
            }
        }
        chunk
    }

    #[test]
    fn only_placements_inside_the_chunk_are_applied() {
        let mut from_west = Placements::new(-1, 0);
        from_west.push(
            Step::LargeFeatures,
            place([-1, 70, 5], STONE, Condition::Always),
        );
        from_west.push(
            Step::LargeFeatures,
            place([0, 70, 5], STONE, Condition::Always),
        );
        let mut chunk = grassland();
        assert_eq!(apply(&mut chunk, 0, 0, &[&from_west]), 1);
        assert_eq!(at(&chunk, [0, 70, 5]), STONE);
    }

    #[test]
    fn conditions_are_checked_against_the_chunk_as_it_is() {
        let mut p = Placements::new(0, 0);
        p.push(
            Step::SurfaceDecoration,
            place([3, 64, 3], DIRT, Condition::OnSoil),
        );
        p.push(
            Step::SurfaceDecoration,
            place([3, 66, 3], DIRT, Condition::OnSoil),
        );
        p.push(
            Step::SurfaceDecoration,
            place([3, 63, 3], STONE, Condition::Replaceable),
        );
        let mut chunk = grassland();
        assert_eq!(
            apply(&mut chunk, 0, 0, &[&p]),
            1,
            "only the first: on grass, into air"
        );
        assert_eq!(at(&chunk, [3, 64, 3]), DIRT);
        assert_eq!(
            at(&chunk, [3, 63, 3]),
            TerrainBlock::GRASS,
            "grass isn't replaceable"
        );
    }

    #[test]
    fn steps_go_in_order_across_every_origin() {
        // A plant from chunk (0, 0) and a tree trunk from chunk (1, 0) want the same
        // block. Trees go first, so the plant finds it taken, whatever order the origins
        // are passed in.
        let mut plants = Placements::new(0, 0);
        plants.push(
            Step::SurfaceDecoration,
            place([5, 64, 5], DIRT, Condition::OnSoil),
        );
        let mut trees = Placements::new(1, 0);
        trees.push(
            Step::LargeFeatures,
            place([5, 64, 5], STONE, Condition::Replaceable),
        );
        for order in [[&plants, &trees], [&trees, &plants]] {
            let mut chunk = grassland();
            apply(&mut chunk, 0, 0, &order);
            assert_eq!(at(&chunk, [5, 64, 5]), STONE);
        }
    }

    #[test]
    fn within_a_step_lower_origins_go_first() {
        let mut a = Placements::new(-1, 0);
        a.push(
            Step::LargeFeatures,
            place([2, 70, 2], STONE, Condition::Replaceable),
        );
        let mut b = Placements::new(0, 0);
        b.push(
            Step::LargeFeatures,
            place([2, 70, 2], DIRT, Condition::Replaceable),
        );
        for order in [[&a, &b], [&b, &a]] {
            let mut chunk = grassland();
            apply(&mut chunk, 0, 0, &order);
            assert_eq!(
                at(&chunk, [2, 70, 2]),
                STONE,
                "chunk -1 comes before chunk 0"
            );
        }
    }

    /// Grass at y 63 with its height set, air above: a surface the indicator conditions
    /// can measure from (the first free block above it is 64).
    fn measured_grassland() -> TerrainChunk {
        let mut chunk = grassland();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set_height(x, z, 63);
            }
        }
        chunk
    }

    const ORE: TerrainBlock = TerrainBlock::SmallOre(crate::ore::Metal::Hematite);

    #[test]
    fn an_indicator_goes_on_the_ground_only_within_depth_of_its_vein() {
        let near = Condition::OnSurfaceNear { depth: 35 };
        let mut p = Placements::new(0, 0);
        // The ground's free block is 64: a vein top at 30 is 34 away, at 29 it's 35.
        p.push(Step::UndergroundOres, place([2, 30, 2], ORE, near));
        p.push(Step::UndergroundOres, place([4, 29, 4], ORE, near));
        p.push(Step::UndergroundOres, place([6, 98, 6], ORE, near));
        let mut chunk = measured_grassland();
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 2);
        assert_eq!(
            at(&chunk, [2, 64, 2]),
            ORE,
            "on the ground, not at the vein"
        );
        assert_eq!(
            at(&chunk, [4, 64, 4]),
            TerrainBlock::Air,
            "35 away is too far"
        );
        assert_eq!(
            at(&chunk, [6, 64, 6]),
            ORE,
            "a vein above the ground counts too"
        );
    }

    #[test]
    fn an_indicator_under_water_holds_the_water() {
        let mut chunk = measured_grassland();
        let water_at = |chunk: &mut TerrainChunk, x, fluid| {
            chunk.set(x, (64 - MIN_Y) as usize, 3, TerrainBlock::Water(fluid));
        };
        water_at(&mut chunk, 3, Fluid::Salt);
        water_at(&mut chunk, 5, Fluid::Fresh);
        water_at(&mut chunk, 7, Fluid::Spring);
        let mut p = Placements::new(0, 0);
        for x in [3, 5, 7] {
            p.push(
                Step::UndergroundOres,
                place([x, 50, 3], ORE, Condition::OnSurfaceNear { depth: 35 }),
            );
        }
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 2);
        let ly = (64 - MIN_Y) as usize;
        assert_eq!(chunk.get(3, ly, 3), ORE);
        assert_eq!(chunk.fluid(3, ly, 3), Some(Fluid::Salt), "on the sea floor");
        assert_eq!(chunk.fluid(5, ly, 3), Some(Fluid::Fresh), "in a river");
        assert_eq!(
            chunk.get(7, ly, 3),
            TerrainBlock::Water(Fluid::Spring),
            "small ore can't hold spring water (TFC's WATER property)"
        );
        let held: Vec<_> = chunk.waterlogged().collect();
        assert_eq!(
            held,
            [([3, ly, 3], Fluid::Salt), ([5, ly, 3], Fluid::Fresh)]
        );
    }

    #[test]
    fn a_flooded_cave_floor_gets_a_waterlogged_indicator() {
        let mut chunk = measured_grassland();
        chunk.set(3, (40 - MIN_Y) as usize, 3, STONE);
        chunk.set(
            3,
            (41 - MIN_Y) as usize,
            3,
            TerrainBlock::Water(Fluid::Fresh),
        );
        let mut p = Placements::new(0, 0);
        p.push(
            Step::UndergroundOres,
            place([3, 41, 3], ORE, Condition::CaveFloor),
        );
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 1);
        assert_eq!(at(&chunk, [3, 41, 3]), ORE);
        assert_eq!(chunk.fluid(3, (41 - MIN_Y) as usize, 3), Some(Fluid::Fresh));
    }

    #[test]
    fn only_indicators_go_into_water() {
        // Things lying on the ground (OnSurface) stay out of it, as before.
        let mut chunk = measured_grassland();
        chunk.set(
            3,
            (64 - MIN_Y) as usize,
            3,
            TerrainBlock::Water(Fluid::Salt),
        );
        let mut p = Placements::new(0, 0);
        p.push(Step::TopLayer, place([3, 0, 3], ORE, Condition::OnSurface));
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 0);
    }

    #[test]
    fn fill_with_fluid_keeps_the_water_a_block_can_hold() {
        use TerrainBlock::{Air, Water};
        assert_eq!(fill_with_fluid(ORE, Air), Some((ORE, None)));
        assert_eq!(
            fill_with_fluid(ORE, Water(Fluid::Salt)),
            Some((ORE, Some(Fluid::Salt)))
        );
        assert_eq!(fill_with_fluid(ORE, Water(Fluid::Spring)), None);
        assert_eq!(fill_with_fluid(ORE, STONE), None, "not into a solid block");
        assert_eq!(
            fill_with_fluid(DIRT, Water(Fluid::Fresh)),
            None,
            "dirt can't hold water"
        );
    }

    #[test]
    fn a_cave_floor_indicator_needs_air_on_ground_well_under_the_surface() {
        let mut chunk = measured_grassland();
        // Cave floors at 40 and 58 (in a column whose free block is 64), none at 5, 5.
        chunk.set(3, (40 - MIN_Y) as usize, 3, STONE);
        chunk.set(4, (58 - MIN_Y) as usize, 4, STONE);
        chunk.set(7, (59 - MIN_Y) as usize, 7, STONE);
        let mut p = Placements::new(0, 0);
        for pos in [[3, 41, 3], [4, 59, 4], [5, 41, 5], [7, 60, 7]] {
            p.push(Step::UndergroundOres, place(pos, ORE, Condition::CaveFloor));
        }
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 2);
        assert_eq!(at(&chunk, [3, 41, 3]), ORE);
        assert_eq!(at(&chunk, [4, 59, 4]), ORE, "64 - 5: just deep enough");
        assert_eq!(
            at(&chunk, [5, 41, 5]),
            TerrainBlock::Air,
            "nothing to lie on"
        );
        assert_eq!(
            at(&chunk, [7, 60, 7]),
            TerrainBlock::Air,
            "too near the surface"
        );
    }

    #[test]
    fn indicators_go_in_before_plants_and_nothing_lies_on_them() {
        let mut plants = Placements::new(0, 0);
        plants.push(
            Step::SurfaceDecoration,
            place([5, 64, 5], DIRT, Condition::OnSoil),
        );
        plants.push(Step::TopLayer, place([5, 0, 5], DIRT, Condition::OnSurface));
        let mut ores = Placements::new(1, 0);
        ores.push(
            Step::UndergroundOres,
            place([5, 40, 5], ORE, Condition::OnSurfaceNear { depth: 35 }),
        );
        let mut chunk = measured_grassland();
        assert_eq!(apply(&mut chunk, 0, 0, &[&plants, &ores]), 1);
        assert_eq!(at(&chunk, [5, 64, 5]), ORE);
        assert_eq!(at(&chunk, [5, 65, 5]), TerrainBlock::Air);
    }

    #[test]
    fn things_on_the_surface_find_the_ground_in_their_own_column() {
        let mut chunk = grassland(); // grass at y 63
        // A hill in one column, a hole in another, water in a third.
        chunk.set(4, (70 - MIN_Y) as usize, 4, TerrainBlock::Stone);
        chunk.set_height(4, 4, 70);
        chunk.set(6, (63 - MIN_Y) as usize, 6, TerrainBlock::Air);
        chunk.set(
            8,
            (64 - MIN_Y) as usize,
            8,
            TerrainBlock::Water(Fluid::Fresh),
        );
        for z in 0..16 {
            for x in 0..16 {
                if (x, z) != (4, 4) {
                    chunk.set_height(x, z, 63);
                }
            }
        }
        let mut p = Placements::new(-1, 0); // from the chunk next door
        for (x, z) in [(2, 2), (4, 4), (6, 6), (8, 8)] {
            p.push(
                Step::TopLayer,
                place([x, 999, z], DIRT, Condition::OnSurface),
            );
        }
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 2);
        assert_eq!(
            at(&chunk, [2, 64, 2]),
            DIRT,
            "on the grass, whatever y it was given"
        );
        assert_eq!(at(&chunk, [4, 71, 4]), DIRT, "on top of the hill");
        assert_eq!(
            at(&chunk, [6, 64, 6]),
            TerrainBlock::Air,
            "nothing to lie on"
        );
        assert_eq!(
            at(&chunk, [8, 64, 8]),
            TerrainBlock::Water(Fluid::Fresh),
            "not under water"
        );

        // Plants want soil: grass, but not the stone hilltop.
        let mut p = Placements::new(0, 0);
        p.push(
            Step::SurfaceDecoration,
            place([3, 0, 3], STONE, Condition::OnSurfaceSoil),
        );
        p.push(
            Step::SurfaceDecoration,
            place([4, 0, 4], STONE, Condition::OnSurfaceSoil),
        );
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 1);
        assert_eq!(at(&chunk, [3, 64, 3]), STONE);
        assert_eq!(at(&chunk, [4, 72, 4]), TerrainBlock::Air);
    }

    const ROSE: TerrainBlock =
        TerrainBlock::TallPlant(crate::plants::TallPlant::Rose, crate::plants::Half::Lower);
    const ROSE_TOP: TerrainBlock =
        TerrainBlock::TallPlant(crate::plants::TallPlant::Rose, crate::plants::Half::Upper);

    fn roomy(tall: bool, no_solid_neighbours: bool) -> Condition {
        Condition::PlantOnSoil {
            tall,
            no_solid_neighbours,
        }
    }

    #[test]
    fn a_tall_plant_needs_air_above_and_brings_its_upper_half() {
        let mut chunk = measured_grassland(); // grass at 63
        let oak_leaves = TerrainBlock::Wood(crate::wood::Wood::Oak, WoodPart::Leaves);
        chunk.set(6, (65 - MIN_Y) as usize, 6, oak_leaves); // a low branch over (6, 6)
        let mut p = Placements::new(0, 0);
        for x in [4, 6] {
            p.push(
                Step::SurfaceDecoration,
                place([x, 0, x], ROSE, roomy(true, false)),
            );
        }
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 1);
        assert_eq!(at(&chunk, [4, 64, 4]), ROSE);
        assert_eq!(at(&chunk, [4, 65, 4]), ROSE_TOP);
        assert_eq!(
            at(&chunk, [6, 64, 6]),
            TerrainBlock::Air,
            "no room under the branch"
        );
        assert_eq!(at(&chunk, [6, 65, 6]), oak_leaves);
    }

    #[test]
    fn grasses_and_tall_plants_grow_on_peat_but_flowers_dont() {
        let mut chunk = measured_grassland(); // grass at 63
        for x in 0..16 {
            chunk.set(x, (63 - MIN_Y) as usize, 0, TerrainBlock::PeatGrass);
        }
        let grass = TerrainBlock::ShortGrass(
            crate::plants::GrassSpecies::ALL[0],
            crate::plants::GrassHeight::ALL[0],
        );
        let mut p = Placements::new(0, 0);
        for (x, block, condition) in [
            (1, grass, Condition::OnSurfaceGrassSoil),
            (3, ROSE, roomy(true, false)),
            (5, STONE, Condition::OnSurfaceSoil),
            (7, STONE, roomy(false, true)),
        ] {
            p.push(Step::SurfaceDecoration, place([x, 0, 0], block, condition));
        }
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 2);
        assert_eq!(at(&chunk, [1, 64, 0]), grass);
        assert_eq!(at(&chunk, [3, 64, 0]), ROSE);
        assert_eq!(
            at(&chunk, [5, 64, 0]),
            TerrainBlock::Air,
            "not on bush ground"
        );
        assert_eq!(
            at(&chunk, [7, 64, 0]),
            TerrainBlock::Air,
            "not on bush ground"
        );
    }

    #[test]
    fn a_tall_plant_doesnt_grow_out_of_the_top_of_the_world() {
        let mut chunk = TerrainChunk::new();
        let top = WORLD_HEIGHT - 2; // the plant would be in the top cell
        chunk.set(3, top, 3, TerrainBlock::GRASS);
        chunk.set_height(3, 3, top as i32 + MIN_Y);
        let mut p = Placements::new(0, 0);
        p.push(
            Step::SurfaceDecoration,
            place([3, 0, 3], ROSE, roomy(true, false)),
        );
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 0);
    }

    #[test]
    fn a_plant_that_wants_room_wont_grow_beside_a_trunk_in_its_chunk() {
        let mut chunk = measured_grassland();
        let log = TerrainBlock::Wood(crate::wood::Wood::Oak, WoodPart::Log(crate::wood::Axis::Y));
        chunk.set(5, (64 - MIN_Y) as usize, 4, log);
        // A short grass beside the other spot doesn't count: it isn't solid.
        chunk.set(
            9,
            (64 - MIN_Y) as usize,
            8,
            TerrainBlock::ShortGrass(
                crate::plants::GrassSpecies::Ryegrass,
                crate::plants::GrassHeight::Full,
            ),
        );
        let mut p = Placements::new(0, 0);
        for (x, z) in [(4, 4), (8, 8)] {
            p.push(
                Step::SurfaceDecoration,
                place([x, 0, z], ROSE, roomy(true, true)),
            );
        }
        // Without the check, the trunk doesn't matter.
        p.push(
            Step::SurfaceDecoration,
            place([4, 0, 5], ROSE, roomy(true, false)),
        );
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 2);
        assert_eq!(at(&chunk, [4, 64, 4]), TerrainBlock::Air);
        assert_eq!(at(&chunk, [8, 64, 8]), ROSE);
        assert_eq!(at(&chunk, [4, 64, 5]), ROSE);
    }

    #[test]
    fn neighbours_over_the_chunk_border_are_left_to_the_feature() {
        // At x = 0 the west neighbour is in the next chunk: only the three inside count.
        let mut chunk = measured_grassland();
        let mut p = Placements::new(-1, 0);
        p.push(
            Step::SurfaceDecoration,
            place([0, 0, 7], ROSE, roomy(true, true)),
        );
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 1);
        assert_eq!(at(&chunk, [0, 65, 7]), ROSE_TOP);
    }

    #[test]
    fn what_counts_as_solid_beside_a_plant() {
        use crate::{
            plants::Plant,
            rock::{Pebbles, Rock, RockForm},
            wood::Wood,
        };
        assert!(non_solid(TerrainBlock::Air));
        assert!(non_solid(TerrainBlock::Water(Fluid::Salt)));
        assert!(non_solid(TerrainBlock::Plant(Plant::Poppy)));
        assert!(non_solid(TerrainBlock::Rock(
            Rock::Granite,
            RockForm::Loose(Pebbles::One)
        )));
        assert!(non_solid(ROSE_TOP));
        // TFC's tags leave these out, so they count as solid.
        assert!(!non_solid(TerrainBlock::Plant(Plant::DeadBush)));
        assert!(!non_solid(TerrainBlock::TallPlant(
            crate::plants::TallPlant::Hibiscus,
            crate::plants::Half::Lower
        )));
        assert!(!non_solid(TerrainBlock::Wood(Wood::Oak, WoodPart::Leaves)));
        assert!(!non_solid(TerrainBlock::GRASS));
        assert!(!non_solid(STONE));
    }

    #[test]
    fn neighbourhood_is_the_3x3_around_a_chunk() {
        let around = neighbourhood(5, -2);
        assert_eq!(around.len(), 9);
        assert!(
            around.contains(&(5, -2)) && around.contains(&(4, -3)) && around.contains(&(6, -1))
        );
        assert_eq!(
            around
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            9
        );
    }

    #[test]
    fn placements_count_and_sort_by_step() {
        let mut p = Placements::new(2, 3);
        assert!(p.is_empty());
        p.push(Step::TopLayer, place([0, 0, 0], STONE, Condition::Always));
        p.push(
            Step::LargeFeatures,
            place([1, 0, 0], STONE, Condition::Always),
        );
        assert_eq!(p.len(), 2);
        assert_eq!(p.step(Step::LargeFeatures)[0].pos, [1, 0, 0]);
        assert_eq!(p.chunk(), (2, 3));
    }

    /// A column at `(x, z)` with `bed` at y 50 and `depth` blocks of `water` over it, air
    /// above that.
    fn pond(
        chunk: &mut TerrainChunk,
        (x, z): (usize, usize),
        bed: TerrainBlock,
        depth: i32,
        water: Fluid,
    ) {
        chunk.set(x, (50 - MIN_Y) as usize, z, bed);
        chunk.set_height(x, z, 50);
        for y in 51..=50 + depth {
            chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::Water(water));
        }
    }

    /// The same block tried at every column given, under one condition.
    fn tries(block: TerrainBlock, condition: Condition, columns: &[i32]) -> Placements {
        let mut p = Placements::new(0, 0);
        for &x in columns {
            p.push(Step::SurfaceDecoration, place([x, 0, x], block, condition));
        }
        p
    }

    fn fluid_at(chunk: &TerrainChunk, [x, y, z]: [i32; 3]) -> Option<Fluid> {
        chunk.fluid(x as usize, (y - MIN_Y) as usize, z as usize)
    }

    #[test]
    fn a_water_plant_grows_on_the_bed_of_its_own_water_holding_it() {
        use crate::plants::Plant;
        let mut chunk = TerrainChunk::new();
        pond(&mut chunk, (1, 1), TerrainBlock::Sand, 3, Fluid::Salt);
        pond(&mut chunk, (2, 2), TerrainBlock::Sand, 3, Fluid::Fresh);
        pond(&mut chunk, (3, 3), STONE, 3, Fluid::Salt);
        pond(&mut chunk, (4, 4), DIRT, 0, Fluid::Salt);
        let gutweed = TerrainBlock::Plant(Plant::Gutweed);
        let water = Fluid::Salt;
        let p = tries(gutweed, Condition::Underwater { water }, &[1, 2, 3, 4]);
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 1);
        assert_eq!(at(&chunk, [1, 51, 1]), gutweed);
        assert_eq!(
            fluid_at(&chunk, [1, 51, 1]),
            Some(Fluid::Salt),
            "holding the sea"
        );
        assert_eq!(
            at(&chunk, [2, 51, 2]),
            TerrainBlock::Water(Fluid::Fresh),
            "not in fresh water"
        );
        assert_eq!(
            at(&chunk, [3, 51, 3]),
            TerrainBlock::Water(Fluid::Salt),
            "not on rock"
        );
        assert_eq!(at(&chunk, [4, 51, 4]), TerrainBlock::Air, "not on dry land");
    }

    #[test]
    fn an_emergent_plant_grows_in_water_one_block_deep() {
        use crate::plants::{Half, TallPlant};
        let mut chunk = TerrainChunk::new();
        pond(&mut chunk, (1, 1), DIRT, 1, Fluid::Fresh);
        pond(&mut chunk, (2, 2), DIRT, 2, Fluid::Fresh);
        let cattail = TerrainBlock::TallPlant(TallPlant::Cattail, Half::Lower);
        let condition = Condition::Emergent {
            water: Fluid::Fresh,
            halophyte: false,
        };
        assert_eq!(
            apply(&mut chunk, 0, 0, &[&tries(cattail, condition, &[1, 2])]),
            1
        );
        assert_eq!(at(&chunk, [1, 51, 1]), cattail);
        assert_eq!(fluid_at(&chunk, [1, 51, 1]), Some(Fluid::Fresh));
        assert_eq!(
            at(&chunk, [1, 52, 1]),
            TerrainBlock::TallPlant(TallPlant::Cattail, Half::Upper)
        );
        assert_eq!(
            fluid_at(&chunk, [1, 52, 1]),
            None,
            "its top is out of the water"
        );
        assert_eq!(
            at(&chunk, [2, 51, 2]),
            TerrainBlock::Water(Fluid::Fresh),
            "too deep"
        );
    }

    #[test]
    fn a_salt_marsh_plant_grows_only_on_dirt() {
        use crate::plants::{Half, TallPlant};
        let mut chunk = TerrainChunk::new();
        pond(&mut chunk, (1, 1), DIRT, 1, Fluid::Salt);
        pond(&mut chunk, (2, 2), TerrainBlock::Sand, 1, Fluid::Salt);
        let cordgrass = TerrainBlock::TallPlant(TallPlant::Cordgrass, Half::Lower);
        let condition = Condition::Emergent {
            water: Fluid::Salt,
            halophyte: true,
        };
        assert_eq!(
            apply(&mut chunk, 0, 0, &[&tries(cordgrass, condition, &[1, 2])]),
            1
        );
        assert_eq!(at(&chunk, [1, 51, 1]), cordgrass);
        assert!(sea_bed(TerrainBlock::Sand) && !dirt(TerrainBlock::Sand));
    }

    #[test]
    fn a_submerged_tall_plant_keeps_both_halves_under_water() {
        use crate::plants::{Half, TallPlant};
        let mut chunk = TerrainChunk::new();
        pond(&mut chunk, (1, 1), TerrainBlock::Sand, 3, Fluid::Salt);
        pond(&mut chunk, (2, 2), TerrainBlock::Sand, 1, Fluid::Salt);
        let badderlocks = TerrainBlock::TallPlant(TallPlant::Badderlocks, Half::Lower);
        let condition = Condition::SubmergedTall { water: Fluid::Salt };
        assert_eq!(
            apply(&mut chunk, 0, 0, &[&tries(badderlocks, condition, &[1, 2])]),
            1
        );
        assert_eq!(at(&chunk, [1, 51, 1]), badderlocks);
        assert_eq!(
            at(&chunk, [1, 52, 1]),
            TerrainBlock::TallPlant(TallPlant::Badderlocks, Half::Upper)
        );
        for y in [51, 52] {
            assert_eq!(fluid_at(&chunk, [1, y, 1]), Some(Fluid::Salt));
        }
        assert_eq!(
            at(&chunk, [2, 51, 2]),
            TerrainBlock::Water(Fluid::Salt),
            "too shallow"
        );
    }

    #[test]
    fn a_floating_plant_sits_on_its_own_water() {
        use crate::plants::Plant;
        let mut chunk = TerrainChunk::new();
        pond(&mut chunk, (1, 1), TerrainBlock::Sand, 3, Fluid::Fresh);
        pond(&mut chunk, (2, 2), TerrainBlock::Sand, 3, Fluid::Salt);
        pond(&mut chunk, (3, 3), DIRT, 0, Fluid::Fresh);
        let duckweed = TerrainBlock::Plant(Plant::Duckweed);
        let condition = Condition::Floating {
            water: Fluid::Fresh,
        };
        assert_eq!(
            apply(&mut chunk, 0, 0, &[&tries(duckweed, condition, &[1, 2, 3])]),
            1
        );
        assert_eq!(at(&chunk, [1, 54, 1]), duckweed, "just above the water");
        assert_eq!(fluid_at(&chunk, [1, 54, 1]), None);
        assert_eq!(at(&chunk, [1, 53, 1]), TerrainBlock::Water(Fluid::Fresh));
        assert_eq!(at(&chunk, [2, 54, 2]), TerrainBlock::Air, "not on the sea");
        assert_eq!(at(&chunk, [3, 51, 3]), TerrainBlock::Air, "not on land");
    }

    #[test]
    fn shells_lie_on_the_floor_of_salt_water_holding_it() {
        use crate::plants::Groundcover;
        let mut chunk = TerrainChunk::new();
        pond(&mut chunk, (1, 1), TerrainBlock::Sand, 3, Fluid::Salt);
        pond(&mut chunk, (2, 2), TerrainBlock::Sand, 3, Fluid::Fresh);
        pond(&mut chunk, (3, 3), TerrainBlock::Sand, 0, Fluid::Salt);
        let clam = TerrainBlock::Groundcover(Groundcover::Clam);
        let condition = Condition::Groundcover {
            salt_water_only: true,
        };
        assert_eq!(
            apply(&mut chunk, 0, 0, &[&tries(clam, condition, &[1, 2, 3])]),
            1
        );
        assert_eq!(at(&chunk, [1, 51, 1]), clam);
        assert_eq!(fluid_at(&chunk, [1, 51, 1]), Some(Fluid::Salt));
        assert_eq!(at(&chunk, [2, 51, 2]), TerrainBlock::Water(Fluid::Fresh));
        assert_eq!(
            at(&chunk, [3, 51, 3]),
            TerrainBlock::Air,
            "not on a dry beach"
        );
    }

    #[test]
    fn groundcover_lies_in_air_or_any_water_on_something_sturdy() {
        use crate::plants::Groundcover;
        let mut chunk = TerrainChunk::new();
        pond(&mut chunk, (1, 1), TerrainBlock::Sand, 0, Fluid::Salt);
        pond(&mut chunk, (2, 2), TerrainBlock::Sand, 2, Fluid::Fresh);
        pond(&mut chunk, (3, 3), TerrainBlock::Ice, 0, Fluid::Salt);
        pond(&mut chunk, (4, 4), TerrainBlock::Sand, 2, Fluid::Spring);
        pond(
            &mut chunk,
            (5, 5),
            TerrainBlock::Calcite(crate::decoration::ThinSpike::Tip),
            0,
            Fluid::Salt,
        );
        let seaweed = TerrainBlock::Groundcover(Groundcover::Seaweed);
        let condition = Condition::Groundcover {
            salt_water_only: false,
        };
        let p = tries(seaweed, condition, &[1, 2, 3, 4, 5]);
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 3);
        assert_eq!(fluid_at(&chunk, [1, 51, 1]), None, "dry on the beach");
        assert_eq!(fluid_at(&chunk, [2, 51, 2]), Some(Fluid::Fresh));
        assert_eq!(at(&chunk, [3, 51, 3]), seaweed, "ice is sturdy");
        assert_eq!(at(&chunk, [4, 51, 4]), TerrainBlock::Water(Fluid::Spring));
        assert_eq!(
            at(&chunk, [5, 51, 5]),
            TerrainBlock::Air,
            "a spike isn't sturdy"
        );
    }

    #[test]
    fn guano_lies_only_on_bare_stone() {
        use crate::plants::Groundcover;
        let granite = TerrainBlock::Rock(crate::rock::Rock::Granite, crate::rock::RockForm::Raw);
        let mut chunk = TerrainChunk::new();
        pond(&mut chunk, (1, 1), granite, 0, Fluid::Salt);
        pond(
            &mut chunk,
            (2, 2),
            TerrainBlock::YellowSandstone,
            0,
            Fluid::Salt,
        );
        pond(&mut chunk, (3, 3), DIRT, 0, Fluid::Salt);
        pond(&mut chunk, (4, 4), granite, 2, Fluid::Salt);
        let guano = TerrainBlock::Groundcover(Groundcover::Guano);
        let p = tries(guano, Condition::OnStone, &[1, 2, 3, 4]);
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 2);
        assert_eq!(at(&chunk, [1, 51, 1]), guano);
        assert_eq!(at(&chunk, [2, 51, 2]), guano);
    }

    #[test]
    fn kelp_grows_in_salt_water_on_the_floor_or_its_own_kind() {
        use crate::plants::{Kelp, KelpPart};
        let mut chunk = TerrainChunk::new();
        pond(&mut chunk, (1, 1), TerrainBlock::Sand, 5, Fluid::Salt);
        pond(&mut chunk, (2, 2), TerrainBlock::Sand, 5, Fluid::Fresh);
        let body = TerrainBlock::Kelp(Kelp::Winged, KelpPart::Body);
        let head = TerrainBlock::Kelp(Kelp::Winged, KelpPart::Head);
        let mut p = Placements::new(0, 0);
        for x in [1, 2] {
            for (y, block) in [(51, body), (52, body), (53, head)] {
                p.push(
                    Step::SurfaceDecoration,
                    place([x, y, x], block, Condition::Kelp),
                );
            }
        }
        // Another kind can't stand on it, and nothing floats in the water above it.
        let leafy = TerrainBlock::Kelp(Kelp::Leafy, KelpPart::Head);
        p.push(
            Step::SurfaceDecoration,
            place([1, 54, 1], leafy, Condition::Kelp),
        );
        p.push(
            Step::SurfaceDecoration,
            place([1, 55, 1], head, Condition::Kelp),
        );
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 3);
        assert_eq!(at(&chunk, [1, 51, 1]), body);
        assert_eq!(at(&chunk, [1, 53, 1]), head);
        assert!((51..=53).all(|y| fluid_at(&chunk, [1, y, 1]) == Some(Fluid::Salt)));
        assert_eq!(at(&chunk, [1, 54, 1]), TerrainBlock::Water(Fluid::Salt));
        assert_eq!(at(&chunk, [1, 55, 1]), TerrainBlock::Water(Fluid::Salt));
        assert_eq!(at(&chunk, [2, 51, 2]), TerrainBlock::Water(Fluid::Fresh));
    }

    #[test]
    fn a_kelp_column_whose_floor_is_taken_doesnt_grow() {
        use crate::plants::{Kelp, KelpPart, Plant};
        let mut chunk = TerrainChunk::new();
        pond(&mut chunk, (1, 1), TerrainBlock::Sand, 5, Fluid::Salt);
        let mut p = Placements::new(0, 0);
        let gutweed = TerrainBlock::Plant(Plant::Gutweed);
        p.push(
            Step::SurfaceDecoration,
            place(
                [1, 0, 1],
                gutweed,
                Condition::Underwater { water: Fluid::Salt },
            ),
        );
        for (y, part) in [(51, KelpPart::Body), (52, KelpPart::Head)] {
            let kelp = TerrainBlock::Kelp(Kelp::Leafy, part);
            p.push(
                Step::SurfaceDecoration,
                place([1, y, 1], kelp, Condition::Kelp),
            );
        }
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 1);
        assert_eq!(at(&chunk, [1, 52, 1]), TerrainBlock::Water(Fluid::Salt));
    }

    #[test]
    fn what_counts_as_sturdy() {
        use crate::wood::{Wood, WoodPart};
        assert!(sturdy(STONE));
        assert!(sturdy(TerrainBlock::Sand));
        assert!(sturdy(TerrainBlock::Ice));
        assert!(sturdy(TerrainBlock::Wood(
            Wood::Oak,
            WoodPart::Log(crate::wood::Axis::Y)
        )));
        assert!(!sturdy(TerrainBlock::Wood(Wood::Oak, WoodPart::Leaves)));
        assert!(!sturdy(TerrainBlock::Water(Fluid::Salt)));
        assert!(!sturdy(TerrainBlock::Groundcover(
            crate::plants::Groundcover::Clam
        )));
    }
    #[test]
    fn a_hot_spring_under_a_lake_is_drowned_whichever_comes_first() {
        let rock = TerrainBlock::Stone;
        let fresh = TerrainBlock::Water(Fluid::Fresh);
        let pool = |x, block| Placement {
            pos: [x, 10 + MIN_Y, 8],
            block,
            condition: Condition::Pool,
        };
        let lake = |x| Placement {
            pos: [x, 11 + MIN_Y, 8],
            block: fresh,
            condition: Condition::Lake {
                replaces_water: false,
            },
        };
        let mut springs = Placements::new(0, 0);
        let spring = TerrainBlock::Water(Fluid::Spring);
        springs.push(Step::LargeFeatures, pool(4, spring));
        springs.push(Step::LargeFeatures, pool(5, TerrainBlock::Air));
        springs.push(Step::LargeFeatures, pool(6, spring));
        // Lakes from the chunks before and after in the order of applying.
        for origin in [-1, 1] {
            let mut lakes = Placements::new(origin, 0);
            lakes.push(Step::LargeFeatures, lake(4));
            lakes.push(Step::LargeFeatures, lake(5));
            let mut chunk = TerrainChunk::new();
            for i in 0..16 * 16 * 11 {
                chunk.set(i % 16, i / 256, i / 16 % 16, rock);
            }
            apply(&mut chunk, 0, 0, &[&springs, &lakes]);
            assert_eq!(chunk.get(4, 10, 8), fresh, "from chunk {origin}");
            assert_eq!(chunk.get(5, 10, 8), fresh, "a dry one");
            assert_eq!(chunk.get(6, 10, 8), spring, "out of the lake");
        }
    }
}
