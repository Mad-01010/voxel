//! What blocks are: [`BlockId`], and everything about a block that doesn't depend on
//! where it is: how it's drawn ([`RenderLayer`], [`Model`]), whether it lets light
//! through, what it gives off. The shapes of the blocks that aren't cubes are in
//! [`models`], how each face looks in [`appearance`], and the plants' generated models
//! in [`plants`].
//!
//! Nothing here knows about chunks, meshing or wgpu.

pub mod appearance;
pub mod collision;
pub mod display;
pub mod hardness;
pub mod liquid;
pub mod models;
pub mod name;
pub mod plants;

use serde::{Deserialize, Serialize};
#[cfg(test)]
use worldgen::wood::Axis;
use worldgen::{
    bamboo::{Bamboo, BambooLeaves},
    berries::{BerryBush, BushKind},
    coral::CoralForm,
    crops::{Crop, CropKind},
    decoration::ThinSpike,
    direction::{Direction, Directions},
    fluid::Fluid,
    fruit_trees::FruitTree,
    giant_kelp,
    litter::StickShape,
    ore::Metal,
    plants::{
        ColumnPlant, Coral, CreepingPlant, Footing, GrassHeight, GrassSpecies, Groundcover, Half,
        Kelp, KelpPart, Plant, RotatablePlant, TallPlant,
    },
    rock::{Pebbles, Rock, RockForm, SpikePart},
    soil::{Kaolin, Soil, SoilBlock},
    wood::{Layers, Wood, WoodPart},
};

use liquid::{Liquid, LiquidState};
use models::{
    Cuboid, FALLEN_LEAVES, PINECONE, SNOW_LAYERS, SPIKE_BASE, SPIKE_MIDDLE, SPIKE_TIP, STICK_1,
    STICK_2, STICK_3, STICK_4, THIN_SPIKE, THIN_SPIKE_TIP, TWIG, loose_rock_model, small_ore_model,
};

/// How a block is drawn, which also decides how it hides and lights its neighbours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderLayer {
    /// A full opaque cube: hides the faces of the blocks around it, blocks light and
    /// casts ambient occlusion. Drawn in the main pass.
    Solid,
    /// Fully opaque or fully see-through per pixel (grass blades): pixels below the
    /// alpha cutoff are thrown away, so it needs no blending and can go in the main pass.
    /// Hides nothing, lets light through, casts no AO.
    Cutout,
    /// Partly see-through (water): blended over what's behind it, in a second pass.
    /// Hides only faces of the same block (water doesn't draw faces against water).
    Translucent,
}

/// The shape a block's geometry takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Model {
    /// Six faces, each drawn unless a neighbour hides it.
    Cube,
    /// Two quads crossed diagonally through the block, seen from both sides: plants.
    Cross,
    /// Boxes smaller than the block, each drawn as six faces with the texture cut to
    /// its size: spikes, and later slabs, loose rocks and the like. Faces on the edge of
    /// the block are hidden by an opaque neighbour, like a cube's.
    Boxes(&'static [Cuboid]),
    /// A plant's model (or one half of a tall plant's), baked from TFC's into quads:
    /// which one depends on where the plant is and the time of year (see
    /// `crate::blocks::plants`). Never hidden by its neighbours.
    Plant(&'static plants::PlantLook),
    /// A plant drawn in parts, one for each direction it has (TFC's multipart models:
    /// a creeping plant's faces, a starfish's facing, a giant kelp's joins). Each part
    /// is drawn as a [`Model::Plant`] is.
    Parts(plants::PlantParts),
    /// A wild crop (or one half of a tall one): its looks when not ripe and when ripe, in
    /// that order, each drawn as a [`Model::Plant`] is. Which one goes by the month (see
    /// [`plants::crop_ripe`]).
    Crop(&'static [plants::PlantLook; 2]),
    /// A berry bush, one of its canes, or a block of a banana plant: its looks for each
    /// lifecycle, in [`plants::FruitLifecycle`] order, each drawn as a [`Model::Plant`]
    /// is. Which one goes by the lifecycle in the month (see [`plants::lifecycle_at`]).
    Seasonal {
        /// The looks.
        looks: &'static [plants::PlantLook; 4],
        /// The lifecycle in each month, which the look follows.
        year: &'static [plants::FruitLifecycle; 12],
    },
    /// A fruit tree's leaves: a cube, drawn and hidden as leaves are, with the texture of
    /// its look for the month's lifecycle (as [`Model::Seasonal`]).
    SeasonalCube {
        /// The looks: only each one's first texture is used.
        looks: &'static [plants::PlantLook; 4],
        /// The lifecycle in each month.
        year: &'static [plants::FruitLifecycle; 12],
    },
    /// A fruit tree's branch: its core, always drawn, and a part for each neighbour it
    /// joins, each drawn as a [`Model::Plant`] is.
    Branch {
        /// The core, then a part per direction, in `Direction::ALL` order.
        looks: &'static [plants::PlantLook; 7],
        /// The neighbours it joins.
        joins: Directions,
    },
}

/// The most layers the weather piles snow up to (TFC's `placeSnowOrSnowPileAt`).
pub const MAX_SNOW_LAYERS: u8 = 7;

/// The plants snow buries, by TFC's names (`#tfc:can_be_snow_piled`).
const SNOW_PILED_PLANTS: [&str; 76] = [
    "athyrium_fern",
    "canna",
    "goldenrod",
    "pampas_grass",
    "rose",
    "beachgrass",
    "bluegrass",
    "bromegrass",
    "fountain_grass",
    "orchard_grass",
    "ryegrass",
    "scutch_grass",
    "timothy_grass",
    "raddia_grass",
    "red_oat_grass",
    "allium",
    "anthurium",
    "bear_grass",
    "blood_lily",
    "blue_ginger",
    "blue_orchid",
    "butterfly_milkweed",
    "black_orchid",
    "calendula",
    "cobblestone_lichen",
    "cornflower",
    "dandelion",
    "desert_flame",
    "edelweiss",
    "elegant_sunburst_lichen",
    "fan_palm",
    "field_horsetail",
    "foxglove",
    "grape_hyacinth",
    "heliconia",
    "heather",
    "houstonia",
    "kangaroo_paw",
    "king_fern",
    "labrador_tea",
    "lady_fern",
    "lily_of_the_valley",
    "lilac",
    "meads_milkweed",
    "morning_glory",
    "moss",
    "nasturtium",
    "ostrich_fern",
    "oxeye_daisy",
    "philodendron",
    "poppy",
    "primrose",
    "pulsatilla",
    "ramunda",
    "reindeer_lichen",
    "red_sealing_wax_palm",
    "sacred_datura",
    "sapphire_tower",
    "silver_spurflower",
    "snapdragon_pink",
    "snapdragon_red",
    "snapdragon_white",
    "snapdragon_yellow",
    "strelitzia",
    "sunflower",
    "switchgrass",
    "sword_fern",
    "tall_fescue_grass",
    "toquilla_palm",
    "trillium",
    "tropical_milkweed",
    "tulip_orange",
    "tulip_pink",
    "tulip_red",
    "tulip_white",
    "ivy",
];

/// The plants ice freezes round, by TFC's names (`#tfc:can_be_ice_piled`).
const ICE_PILED_PLANTS: [&str; 20] = [
    "arrowhead",
    "badderlocks",
    "bur_reed",
    "cattail",
    "cordgrass",
    "duckweed",
    "green_algae",
    "lotus",
    "marigold",
    "phragmite",
    "pickerelweed",
    "pistia",
    "red_algae",
    "sargassum",
    "sea_lavender",
    "water_canna",
    "white_water_lily",
    "purple_water_lily",
    "yellow_water_lily",
    "water_taro",
];

/// What a cell of the world is made of.
///
/// Most blocks are a single named kind. Rocks come in 21 types and many forms each (raw,
/// gravel, and every ore), so they're `Rock(rock, form)` rather than a separate name for
/// every combination. The enum is 3 bytes and `Copy`, stored once per cell in a chunk:
/// one byte for the rock, two for the form (a graded ore needs both its ore and its
/// grade), and every other block packed into rock values that are never used.
///
/// There are no fixed numbers any more: an enum carrying data can't be cast with `as`.
/// When blocks are saved to disk, that will need an explicit numbering function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlockId {
    /// Empty space. Transparent, and the default contents of a new chunk.
    Air,
    /// The placeholder stone, until worldgen places real rock everywhere.
    Stone,
    /// A light source: opaque, and gives off full-strength block light.
    Lamp,
    /// The placeholder sand, until worldgen uses each rock's own sand.
    Sand,
    /// The placeholder gravel, until worldgen uses each rock's own gravel.
    Gravel,
    /// Water filling the cell, of one of TFC's kinds (fresh, salt or spring). Translucent:
    /// drawn in the blended pass, and dims sky light with depth.
    Water(Fluid),
    /// Water on the move, running out of a cell of still water: its kind (never river water:
    /// what runs out of a river is fresh), and its level, 1 (nearly gone) to 7, or
    /// [`liquid::FALLING`]. Drawn as deep as its level, sloping towards lower water. See
    /// `crate::world::flow`.
    FlowingWater(Fluid, u8),
    /// Still lava, filling the cell: a full, opaque cube giving off full light.
    Lava,
    /// Lava on the move: its level, as [`BlockId::FlowingWater`]'s (6, 4, 2, or falling). It
    /// gives off full light, but isn't opaque, since it doesn't fill its cell.
    FlowingLava(u8),
    /// What still lava turns to when water touches it. Solid.
    Obsidian,
    Snow,
    /// Ice, plain or packed, as worldgen lays it. It never thaws.
    Ice,
    /// Fresh water the weather has frozen over (TFC's vanilla ice from
    /// `IcePileBlock.placeIcePileOrIce`, and its `ice_pile`): it thaws back to water. What it
    /// froze round, if anything, is kept beside it (see `crate::world::chunk::Buried`).
    FrozenWater,
    /// Snow the weather has laid, 1 to [`MAX_SNOW_LAYERS`] layers of an eighth of a block
    /// each (vanilla's snow and TFC's `snow_pile`). A plant or loose thing it buried is kept
    /// beside it (see `crate::world::chunk::Buried`).
    SnowLayers(u8),
    /// The frozen top of the sea.
    SeaIce,
    // Beach sands, by colour.
    YellowSand,
    RedSand,
    BrownSand,
    WhiteSand,
    PinkSand,
    BlackSand,
    GreenSand,
    // The sandstone under each colour of beach.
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
    /// Peat: in discs in hot, very wet ground.
    Peat,
    /// Peat with grass on top: drawn like grass, with peat under it.
    PeatGrass,
    /// Kaolin clay, in banded lenses under hot, wet hills; its grass is drawn like grass.
    Kaolin(Kaolin),
    /// Powder snow, in drifts in the coldest places. Drawn as snow (Minecraft's own
    /// texture isn't open source); here it's solid, not something you sink into.
    PowderSnow,
    /// A tuft of grass: a cutout cross, tinted like the grass top.
    TallGrass,
    /// Coal, in seams underground.
    BituminousCoal,
    /// Softer, browner coal, in shallower seams.
    Lignite,
    /// Thin spikes of calcite hanging from cave ceilings. Cutout boxes.
    Calcite(ThinSpike),
    /// Icicles, drawn like calcite with the ice texture.
    Icicle(ThinSpike),
    /// One of the 21 rocks, in one of its forms (raw stone, gravel, an ore...).
    Rock(Rock, RockForm),
    /// Part of a tree: a log (solid), bark (solid), leaves (cutout, tinted by climate),
    /// or a twig on the ground (cutout boxes).
    Wood(Wood, WoodPart),
    /// A drift of a tree's fallen leaves on the ground: a slab of its leaves, deeper
    /// with more layers.
    FallenLeaves(Wood, Layers),
    /// Part of a krummholz, a stunted shrub of a tree at its species' cold limit (TFC's
    /// `<wood>_krummholz`): cutout quads from its model, the flag saying whether it's
    /// the column's tip. Only the five woods in `plants::table::KRUMMHOLZ_WOODS` have
    /// one.
    Krummholz(Wood, bool),
    /// A krummholz with snow on it (TFC's `snowy` state): the same, with a layer of snow
    /// round its foot.
    SnowyKrummholz(Wood, bool),
    /// A stick on the forest floor, in one of TFC's four shapes. Cutout boxes.
    Stick(StickShape),
    /// A pinecone on the floor of a cold forest. Cutout boxes.
    Pinecone,
    /// A tangle of a tree's roots, where they grow through water or air (TFC's
    /// `tree_roots`): a cutout cube, see-through between the roots, that can hold water.
    TreeRoots,
    /// A tuft of one of TFC's short grasses, at one of four heights: a tinted cutout
    /// cross, nudged off the grid.
    ShortGrass(GrassSpecies, GrassHeight),
    /// A flower, fern or shrub: one of TFC's single-block plants, in cutout quads from its
    /// own model (see `crate::blocks::plants`).
    Plant(Plant),
    /// One half of a two-block-tall plant (a tall grass, fern, flower or shrub), in
    /// cutout quads from that half's model. The halves only make sense together: the
    /// world takes both away when either goes (see `World::set_block`).
    TallPlant(TallPlant, Half),
    /// A wild crop (TFC's `tfc:wild_crop/<crop>`): one block tall (its lower half only) or
    /// two, like a tall plant. Cutout quads, ripe or not by the month. Rice can hold fresh
    /// water.
    Crop(Crop, Half),
    /// A berry bush (TFC's `tfc:plant/<bush>_bush`) at a stage, 0 to 2 (small to a full
    /// block). Cutout quads, bare, in leaf, flower or fruit by the month. A cranberry can
    /// hold fresh water.
    BerryBush(BerryBush, u8),
    /// A fruit tree's branch (TFC's `<tree>_branch`), with the neighbours it joins (other
    /// branches, and the soil under the trunk). Cutout quads.
    FruitBranch(FruitTree, Directions),
    /// A fruit tree's leaves (`<tree>_leaves`): a cutout cube drawn as leaves are, bare,
    /// in leaf, flower or fruit by the month.
    FruitLeaves(FruitTree),
    /// A block of a banana plant (`banana_plant`): stages 0 and 1 its trunk, 2 its leafy
    /// top, which flowers and fruits by the month. Cutout quads.
    Banana(u8),
    /// A spreading bush's cane, growing sideways out of the bush behind it, facing away
    /// from it (one of the four flat directions). Cutout quads, by the month as its bush.
    Cane(BerryBush, Direction),
    /// A small piece of a metal's ore lying on the ground or a cave floor, near a vein of
    /// it (TFC's vein indicators). Cutout boxes, one shape per metal.
    SmallOre(Metal),
    /// Dirt, grass, coarse dirt, clay, clay grass, mud, duff, rooted dirt or muddy roots,
    /// of one of TFC's eight soils. Grass is tinted by the biome colour.
    Soil(SoilBlock, Soil),
    /// Part of a column of kelp in the sea: its body, or the head on top. Cutout quads
    /// from its generated model (see `crate::blocks::plants`).
    Kelp(Kelp, KelpPart),
    /// Part of a column plant: a hanging vine, spanish moss, liana or flame vine hanging
    /// down, or a tree fern, cycad or arundo growing up (TFC's weeping and twisting
    /// plants): its body, or the head at the column's end. Cutout quads from its
    /// generated model.
    ColumnPlant(ColumnPlant, KelpPart),
    /// Jungle vines on the sides of their cell that they say (TFC's `jungle_vines`).
    /// Cutout quads, a part per side.
    Vines(Directions),
    /// Part of a saguaro's stem, joined to the sides it says (TFC's `saguaro_plant`).
    /// Cutout quads, a part per side.
    Saguaro(Directions),
    /// A saguaro's fruit, on top of a stem. Cutout quads from its generated model.
    SaguaroFruit,
    /// A block of a bamboo stalk, green or golden, and the leaves on it. Cutout quads from its
    /// generated model, off the middle of the cell by where it is.
    Bamboo(Bamboo, BambooLeaves),
    /// A vent of hot water on an ocean ridge (TFC's `hydrothermal_vent`): an opaque cube.
    HydrothermalVent,
    /// A shell, seaweed, driftwood or guano lying on a beach or the sea floor (TFC's
    /// groundcover). Cutout quads from its generated model, turned by where it is.
    Groundcover(Groundcover),
    /// An anemone, barnacles or mussels clinging to the faces of its cell that it says
    /// (TFC's creeping ocean plants). Cutout quads, a part per face.
    Creeping(CreepingPlant, Directions),
    /// A starfish or large anemone, facing a way, attached to the block behind it (TFC's
    /// rotatable ocean plants). Cutout quads.
    Rotatable(RotatablePlant, Direction),
    /// Part of a giant kelp's stem, joining the neighbours it says. Cutout quads, a part
    /// per join.
    GiantKelp(Directions),
    /// The flower at the end of a giant kelp's stem, facing a way, at an age from 0 to
    /// 5 (5 is dead). Cutout quads.
    GiantKelpFlower(Direction, u8),
    /// A coral block, what reefs are built of: an opaque cube in its colour.
    CoralBlock(Coral),
    /// A living coral plant, fan or wall fan (TFC's corals): cutout quads, the plant a
    /// cross and the fans our own shapes (see `crate::blocks::plants`).
    Coral(Coral, CoralForm),
}

impl BlockId {
    /// Entisol dirt, for tests that want some.
    #[cfg(test)]
    pub const DIRT: BlockId = BlockId::Soil(SoilBlock::Dirt, Soil::Entisol);
    /// Entisol grass.
    #[cfg(test)]
    pub const GRASS: BlockId = BlockId::Soil(SoilBlock::Grass, Soil::Entisol);

    /// How the block is drawn, or `None` for `Air`, which isn't drawn at all.
    ///
    /// Every block is listed (no `_` arm), so adding a block means deciding this for it.
    pub fn render_layer(self) -> Option<RenderLayer> {
        use BlockId::*;
        Some(match self {
            Air => return None,
            Stone | Lamp | Lava | Obsidian | Sand | Gravel | Snow | Ice | FrozenWater | SeaIce
            | Soil(..) => RenderLayer::Solid,
            Water(_) | FlowingWater(..) => RenderLayer::Translucent,
            FlowingLava(_) => RenderLayer::Cutout,
            YellowSand | RedSand | BrownSand | WhiteSand | PinkSand | BlackSand | GreenSand => {
                RenderLayer::Solid
            }
            YellowSandstone | RedSandstone | BrownSandstone | WhiteSandstone | PinkSandstone
            | BlackSandstone | GreenSandstone => RenderLayer::Solid,
            DryMud | SaltedEarth | Peat | PeatGrass | PowderSnow | BituminousCoal | Lignite
            | Kaolin(_) | CoralBlock(_) | HydrothermalVent => RenderLayer::Solid,
            TallGrass | Calcite(_) | Icicle(_) | Stick(_) | Pinecone | TreeRoots
            | ShortGrass(..) | Plant(_) | TallPlant(..) | Crop(..) | SmallOre(_) | Kelp(..)
            | Groundcover(_) | BerryBush(..) | Cane(..) | FruitBranch(..) | Banana(_)
            | ColumnPlant(..) => RenderLayer::Cutout,
            Vines(_) | Saguaro(_) | SaguaroFruit | Bamboo(..) => RenderLayer::Cutout,
            Creeping(..) | Rotatable(..) | GiantKelp(_) | GiantKelpFlower(..) | Coral(..) => {
                RenderLayer::Cutout
            }
            // Spikes are only partly in their cell, so like plants they hide nothing and
            // let light through. They're opaque where they are, which cutout handles.
            Rock(_, RockForm::Spike(_) | RockForm::Loose(_) | RockForm::MossyLoose(_)) => {
                RenderLayer::Cutout
            }
            Rock(..) => RenderLayer::Solid,
            // Leaves have holes you can see through, so they hide nothing and let light
            // through, like plants. Twigs and fallen leaves only partly fill their cell.
            Wood(_, WoodPart::Leaves | WoodPart::Twig)
            | FallenLeaves(..)
            | Krummholz(..)
            | SnowyKrummholz(..)
            | SnowLayers(_)
            | FruitLeaves(_) => RenderLayer::Cutout,
            Wood(..) => RenderLayer::Solid,
        })
    }

    /// Whether the block is a plant whose look changes with the time of year (see
    /// [`plants::PlantLook::seasonal`]): a chunk holding one is meshed again when the
    /// day turns.
    pub fn seasonal(self) -> bool {
        match self.model() {
            Model::Plant(look) => look.seasonal(),
            Model::Parts(parts) => parts
                .closed
                .iter()
                .chain(parts.open)
                .any(|look| look.seasonal()),
            Model::Crop(_) | Model::Seasonal { .. } | Model::SeasonalCube { .. } => true,
            _ => false,
        }
    }

    /// The shape of the block's geometry. Most blocks are cubes, so this one has a
    /// default arm.
    pub fn model(self) -> Model {
        match self {
            BlockId::TallGrass | BlockId::ShortGrass(..) => Model::Cross,
            BlockId::Plant(plant) => Model::Plant(plants::look(plant)),
            BlockId::Krummholz(wood, tip) | BlockId::SnowyKrummholz(wood, tip) => {
                Model::Plant(plants::krummholz_look(wood, tip))
            }
            BlockId::SnowLayers(layers) => {
                Model::Boxes(&SNOW_LAYERS[usize::from(layers.clamp(1, MAX_SNOW_LAYERS)) - 1])
            }
            BlockId::TallPlant(plant, half) => Model::Plant(plants::tall_look(plant, half)),
            BlockId::Crop(crop, half) => Model::Crop(plants::crop_looks(crop, half)),
            BlockId::BerryBush(bush, stage) => Model::Seasonal {
                looks: plants::bush_looks(bush, stage),
                year: plants::bush_year(bush),
            },
            // A cane that can't be (no bush of its kind has canes, or it faces up or down)
            // is drawn as the smallest bush.
            BlockId::Cane(bush, facing) => Model::Seasonal {
                looks: plants::cane_looks(bush, facing)
                    .unwrap_or_else(|| plants::bush_looks(bush, 0)),
                year: plants::bush_year(bush),
            },
            BlockId::Banana(stage) => Model::Seasonal {
                looks: plants::banana_looks(stage),
                year: &plants::table::BANANA_LIFECYCLES,
            },
            BlockId::FruitLeaves(tree) => Model::SeasonalCube {
                looks: plants::fruit_leaves_looks(tree),
                year: plants::fruit_tree_year(tree),
            },
            BlockId::FruitBranch(tree, joins) => Model::Branch {
                looks: plants::fruit_branch_looks(tree),
                joins,
            },
            BlockId::Kelp(kelp, part) => Model::Plant(plants::kelp_look(kelp, part)),
            BlockId::ColumnPlant(plant, part) => Model::Plant(plants::column_look(plant, part)),
            BlockId::Groundcover(item) => Model::Plant(plants::groundcover_look(item)),
            BlockId::Coral(coral, form) => Model::Plant(plants::coral_look(coral, form)),
            BlockId::Creeping(plant, faces) => Model::Parts(plants::creeping_parts(plant, faces)),
            BlockId::Rotatable(plant, facing) => {
                Model::Parts(plants::rotatable_parts(plant, facing))
            }
            BlockId::GiantKelp(joins) => Model::Parts(plants::giant_kelp_parts(joins)),
            BlockId::Vines(sides) => Model::Parts(plants::vine_parts(sides)),
            BlockId::Saguaro(joins) => Model::Parts(plants::saguaro_parts(joins)),
            BlockId::SaguaroFruit => Model::Plant(plants::saguaro_fruit_look()),
            BlockId::Bamboo(kind, leaves) => Model::Plant(plants::bamboo_look(kind, leaves)),
            BlockId::GiantKelpFlower(facing, age) => Model::Parts(plants::giant_kelp_flower_parts(
                facing,
                age >= giant_kelp::DEAD,
            )),
            BlockId::Rock(_, RockForm::Spike(SpikePart::Base)) => Model::Boxes(&SPIKE_BASE),
            BlockId::Rock(_, RockForm::Spike(SpikePart::Middle)) => Model::Boxes(&SPIKE_MIDDLE),
            BlockId::Rock(_, RockForm::Spike(SpikePart::Tip)) => Model::Boxes(&SPIKE_TIP),
            BlockId::Calcite(ThinSpike::Pillar) | BlockId::Icicle(ThinSpike::Pillar) => {
                Model::Boxes(&THIN_SPIKE)
            }
            BlockId::Calcite(ThinSpike::Tip) | BlockId::Icicle(ThinSpike::Tip) => {
                Model::Boxes(&THIN_SPIKE_TIP)
            }
            BlockId::Rock(rock, RockForm::Loose(pebbles) | RockForm::MossyLoose(pebbles)) => {
                Model::Boxes(loose_rock_model(rock, pebbles))
            }
            BlockId::Stick(StickShape::One) => Model::Boxes(&STICK_1),
            BlockId::Stick(StickShape::Two) => Model::Boxes(&STICK_2),
            BlockId::Stick(StickShape::Three) => Model::Boxes(&STICK_3),
            BlockId::Stick(StickShape::Four) => Model::Boxes(&STICK_4),
            BlockId::Pinecone => Model::Boxes(&PINECONE),
            BlockId::SmallOre(metal) => Model::Boxes(small_ore_model(metal)),
            BlockId::Wood(_, WoodPart::Twig) => Model::Boxes(&TWIG),
            BlockId::FallenLeaves(_, layers) => {
                Model::Boxes(&FALLEN_LEAVES[layers.count() as usize - 1])
            }
            _ => Model::Cube,
        }
    }

    /// Whether each block of this kind is drawn turned a random quarter-turn, picked by
    /// where it is, so a field of them doesn't look stamped out (as Minecraft picks
    /// among a block's turned models). Loose rocks, twigs, sticks, pinecones and small
    /// ore pieces.
    pub fn turns_randomly(self) -> bool {
        matches!(
            self,
            BlockId::Rock(_, RockForm::Loose(_) | RockForm::MossyLoose(_))
                | BlockId::Wood(_, WoodPart::Twig)
                | BlockId::Stick(_)
                | BlockId::Pinecone
                | BlockId::SmallOre(_)
        )
    }

    /// Whether the block is a full opaque cube: it stops light, casts ambient occlusion,
    /// and a face against it is never drawn. True exactly for the `Solid` layer.
    pub fn is_opaque(self) -> bool {
        self.render_layer() == Some(RenderLayer::Solid)
    }

    /// Whether this block, sitting in front of a face of `other`, hides that face.
    ///
    /// Solid blocks hide every face. Translucent blocks hide only faces of the same
    /// block, so water doesn't draw its insides but the seabed under it still shows.
    /// Air and cutout blocks hide nothing.
    ///
    /// * `other`: The block whose face it is.
    pub fn hides_face_of(self, other: BlockId) -> bool {
        match self.render_layer() {
            Some(RenderLayer::Solid) => true,
            Some(RenderLayer::Translucent) => self == other,
            Some(RenderLayer::Cutout) | None => false,
        }
    }

    /// Whether light passing down through this block dims with depth instead of
    /// falling at full strength: water (the translucent layer), and leaves. As in
    /// Minecraft, sunlight loses a level in each leaf it falls through, so a canopy
    /// is darker inside and shades the ground under it.
    pub fn dims_sky(self) -> bool {
        self.render_layer() == Some(RenderLayer::Translucent) || self.is_leaves()
    }

    /// Whether it's water, of any kind, still or flowing.
    pub fn is_water(self) -> bool {
        matches!(self, BlockId::Water(_) | BlockId::FlowingWater(..))
    }

    /// The water or lava that fills the cell with nothing else in it, or `None` for any other
    /// block (one that holds water too).
    pub fn liquid(self) -> Option<LiquidState> {
        let (liquid, level) = match self {
            BlockId::Water(fluid) => (Liquid::Water(fluid), None),
            BlockId::FlowingWater(fluid, level) => (Liquid::Water(fluid), Some(level)),
            BlockId::Lava => (Liquid::Lava, None),
            BlockId::FlowingLava(level) => (Liquid::Lava, Some(level)),
            _ => return None,
        };
        Some(LiquidState { liquid, level })
    }

    /// Whether it's something the weather lays over other blocks, which may have one buried
    /// in it.
    pub fn is_weather_cover(self) -> bool {
        matches!(self, BlockId::SnowLayers(_) | BlockId::FrozenWater)
    }

    /// Whether it's grass, which looks different with snow on it.
    pub fn is_grass(self) -> bool {
        match self {
            BlockId::Soil(block, _) => block.is_grassy(),
            BlockId::PeatGrass | BlockId::Kaolin(Kaolin::Grass) => true,
            _ => false,
        }
    }

    /// Whether it's snow, lying on whatever is under it.
    pub fn is_snow(self) -> bool {
        matches!(
            self,
            BlockId::SnowLayers(_) | BlockId::Snow | BlockId::PowderSnow
        )
    }

    /// Whether it's ice of any kind.
    pub fn is_ice(self) -> bool {
        matches!(self, BlockId::Ice | BlockId::SeaIce | BlockId::FrozenWater)
    }

    /// Whether falling snow can bury the block in a pile (TFC's `#tfc:can_be_snow_piled`):
    /// short plants, flowers, wild crops, and what lies loose on the ground.
    pub fn can_be_snow_piled(self) -> bool {
        match self {
            BlockId::TallGrass
            | BlockId::ShortGrass(..)
            | BlockId::SmallOre(_)
            | BlockId::FallenLeaves(..)
            | BlockId::Stick(_)
            | BlockId::Pinecone
            | BlockId::Groundcover(_)
            | BlockId::Crop(..)
            | BlockId::Wood(_, WoodPart::Twig)
            | BlockId::Rock(_, RockForm::Loose(_) | RockForm::MossyLoose(_)) => true,
            BlockId::Plant(plant) => SNOW_PILED_PLANTS.contains(&plant.name()),
            BlockId::TallPlant(plant, _) => SNOW_PILED_PLANTS.contains(&plant.name()),
            BlockId::Creeping(plant, _) => plant.on_land(),
            _ => false,
        }
    }

    /// Whether freezing water can take the block into the ice (TFC's
    /// `#tfc:can_be_ice_piled`): water plants that reach the surface or float on it.
    pub fn can_be_ice_piled(self) -> bool {
        match self {
            BlockId::Plant(plant) => ICE_PILED_PLANTS.contains(&plant.name()),
            BlockId::TallPlant(plant, _) => ICE_PILED_PLANTS.contains(&plant.name()),
            _ => false,
        }
    }

    /// Whether flowing water and lava carry the block away: plants that can't stand in water.
    /// Anything else that isn't air stops them. (Minecraft's `FlowingFluid.canHoldFluid`:
    /// blocks with nothing to bump into, unless they hold water themselves. Only still water
    /// gets into those.)
    pub fn washes_away(self) -> bool {
        match self {
            BlockId::TallGrass | BlockId::ShortGrass(..) => true,
            BlockId::Plant(plant) => plant.holds().is_none(),
            BlockId::TallPlant(plant, _) => plant.holds().is_none(),
            BlockId::Crop(crop, _) => crop.kind() != CropKind::Flooded,
            BlockId::BerryBush(bush, _) | BlockId::Cane(bush, _) => {
                bush.kind() != BushKind::Waterlogged
            }
            BlockId::Creeping(plant, _) => plant.on_land(),
            BlockId::ColumnPlant(..) | BlockId::Vines(_) | BlockId::SaguaroFruit => true,
            BlockId::SnowLayers(_) => true,
            _ => false,
        }
    }

    /// Whether the block can share its cell with water (be waterlogged, in Minecraft's
    /// terms): cutout blocks, which only partly fill their cell. Water fills the rest.
    ///
    /// This is the engine's rule for what *can* be stored, not TFC's list of which
    /// blocks are fluid-loggable: worldgen only waterlogs the ones TFC does.
    pub fn can_hold_fluid(self) -> bool {
        self.render_layer() == Some(RenderLayer::Cutout)
            && !matches!(self, BlockId::FlowingLava(_) | BlockId::SnowLayers(_))
    }

    /// Whether this block can be where it is with `below` under it. What lies or grows on
    /// the ground (sticks, loose rocks, plants...) needs a solid block there, and a
    /// floating plant needs water. Everything else can be anywhere: what hangs or clings
    /// (vines, icicles, the ocean plants on rock) and what stands in columns isn't checked.
    ///
    /// * `below`: The block under it.
    pub fn rests_on(self, below: BlockId) -> bool {
        let floats = |plant: Plant| matches!(plant.patch().footing, Footing::Floating(_));
        match self {
            BlockId::Plant(plant) if floats(plant) => below.is_water(),
            BlockId::Stick(_)
            | BlockId::Pinecone
            | BlockId::Rock(_, RockForm::Loose(_) | RockForm::MossyLoose(_))
            | BlockId::Wood(_, WoodPart::Twig)
            | BlockId::FallenLeaves(..)
            | BlockId::SnowLayers(_)
            | BlockId::SmallOre(_)
            | BlockId::Groundcover(_)
            | BlockId::TallGrass
            | BlockId::ShortGrass(..)
            | BlockId::Plant(_)
            | BlockId::TallPlant(_, Half::Lower)
            | BlockId::Crop(_, Half::Lower)
            | BlockId::BerryBush(..)
            | BlockId::Krummholz(_, false)
            | BlockId::SnowyKrummholz(_, false)
            | BlockId::SaguaroFruit => below.is_opaque() && below.liquid().is_none(),
            // A tall plant's upper half needs its lower one.
            BlockId::TallPlant(plant, Half::Upper) => {
                below == BlockId::TallPlant(plant, Half::Lower)
            }
            BlockId::Crop(crop, Half::Upper) => below == BlockId::Crop(crop, Half::Lower),
            _ => true,
        }
    }

    /// What this block becomes when one more of `held` is put on it: a loose rock gets
    /// another stone, up to three (TFC's `LooseRockBlock`), and a drift of fallen leaves
    /// gets a layer deeper, the eighth making a block of leaves (`FallenLeavesBlock`).
    /// `None` if the two don't pile up, or the pile is full.
    ///
    /// * `held`: The item being put down.
    pub fn piled_with(self, held: BlockId) -> Option<BlockId> {
        let more = |pebbles| match pebbles {
            Pebbles::One => Some(Pebbles::Two),
            Pebbles::Two => Some(Pebbles::Three),
            Pebbles::Three => None,
        };
        match (self, held) {
            (BlockId::Rock(rock, RockForm::Loose(n)), BlockId::Rock(other, RockForm::Loose(_)))
                if rock == other =>
            {
                Some(BlockId::Rock(rock, RockForm::Loose(more(n)?)))
            }
            (
                BlockId::Rock(rock, RockForm::MossyLoose(n)),
                BlockId::Rock(other, RockForm::MossyLoose(_)),
            ) if rock == other => Some(BlockId::Rock(rock, RockForm::MossyLoose(more(n)?))),
            (BlockId::FallenLeaves(wood, layers), BlockId::FallenLeaves(other, _))
                if wood == other =>
            {
                // `Layers` counts from 1, so this is the next one up, if there is one.
                Some(match Layers::ALL.get(layers as usize) {
                    Some(&deeper) => BlockId::FallenLeaves(wood, deeper),
                    None => BlockId::Wood(wood, WoodPart::Leaves),
                })
            }
            _ => None,
        }
    }

    /// The block to hold for this one: a pile's item is a single stone or layer.
    pub fn as_item(self) -> BlockId {
        match self {
            BlockId::Rock(rock, RockForm::Loose(_)) => {
                BlockId::Rock(rock, RockForm::Loose(Pebbles::One))
            }
            BlockId::Rock(rock, RockForm::MossyLoose(_)) => {
                BlockId::Rock(rock, RockForm::MossyLoose(Pebbles::One))
            }
            BlockId::FallenLeaves(wood, _) => BlockId::FallenLeaves(wood, Layers::One),
            other => other,
        }
    }

    /// Whether it's leaves, of any wood.
    pub fn is_leaves(self) -> bool {
        // Fruit tree leaves are leaves to TFC too (`ILeavesBlock`).
        matches!(
            self,
            BlockId::Wood(_, WoodPart::Leaves) | BlockId::FruitLeaves(_)
        )
    }

    /// Whether it darkens the corners of the faces next to it (ambient occlusion):
    /// opaque blocks, and leaves. Leaves let light through, but a canopy without
    /// occlusion is one flat colour: this gives it creases, as in Minecraft.
    pub fn casts_ao(self) -> bool {
        self.is_opaque() || self.is_leaves()
    }

    /// The block light level the block gives off, from 0 (none) to `MAX_LIGHT`.
    ///
    /// This is the level of the block's own cell, which then spreads outward and
    /// weakens by one for each block it travels.
    pub fn emission(self) -> u8 {
        match self {
            BlockId::Lamp | BlockId::Lava | BlockId::FlowingLava(_) => 15,
            // TFC's `lightLevel(s -> 6)`.
            BlockId::Rock(_, RockForm::Magma) => 6,
            _ => 0,
        }
    }

    /// Whether the block is drawn nudged off the centre of its cell, by up to a quarter
    /// of a block on x and z, picked by where it is (Minecraft's `OffsetType.XZ`), so a
    /// field of grass doesn't stand in rows. Grasses, and most plants (not shrubs or
    /// flowerbeds).
    pub fn offset_xz(self) -> bool {
        match self {
            BlockId::TallGrass | BlockId::ShortGrass(..) => true,
            _ => self.plant_look().is_some_and(|look| look.offset),
        }
    }

    /// How the block looks, if its model is generated from TFC's: a plant, half of a
    /// tall one, kelp, or groundcover (see `crate::blocks::plants`). `None` for anything
    /// else.
    pub fn plant_look(self) -> Option<&'static plants::PlantLook> {
        match self.model() {
            Model::Plant(look) => Some(look),
            _ => None,
        }
    }

    /// For half of a tall plant, where its other half is and what it is: the cell
    /// above a lower half, or below an upper half. `None` for any other block.
    ///
    /// * `pos`: Where this block is, in world blocks.
    pub fn other_half(self, [x, y, z]: [i32; 3]) -> Option<([i32; 3], BlockId)> {
        match self {
            BlockId::TallPlant(plant, Half::Lower) => {
                Some(([x, y + 1, z], BlockId::TallPlant(plant, Half::Upper)))
            }
            BlockId::TallPlant(plant, Half::Upper) => {
                Some(([x, y - 1, z], BlockId::TallPlant(plant, Half::Lower)))
            }
            BlockId::Crop(crop, Half::Lower) if crop.kind() == CropKind::Tall => {
                Some(([x, y + 1, z], BlockId::Crop(crop, Half::Upper)))
            }
            BlockId::Crop(crop, Half::Upper) => {
                Some(([x, y - 1, z], BlockId::Crop(crop, Half::Lower)))
            }
            _ => None,
        }
    }

    /// Every block that isn't a rock, in declaration order (water in each of its kinds,
    /// calcite and icicles in both their shapes).
    #[cfg(test)]
    pub const SIMPLE: [BlockId; 50] = [
        BlockId::Air,
        BlockId::Stone,
        BlockId::Lamp,
        BlockId::Sand,
        BlockId::Gravel,
        BlockId::Water(Fluid::Fresh),
        BlockId::Water(Fluid::Salt),
        BlockId::Water(Fluid::Spring),
        BlockId::FlowingWater(Fluid::Fresh, 7),
        BlockId::FlowingWater(Fluid::Salt, liquid::FALLING),
        BlockId::Lava,
        BlockId::FlowingLava(6),
        BlockId::Obsidian,
        BlockId::Snow,
        BlockId::Ice,
        BlockId::FrozenWater,
        BlockId::SeaIce,
        BlockId::YellowSand,
        BlockId::RedSand,
        BlockId::BrownSand,
        BlockId::WhiteSand,
        BlockId::PinkSand,
        BlockId::BlackSand,
        BlockId::GreenSand,
        BlockId::YellowSandstone,
        BlockId::RedSandstone,
        BlockId::BrownSandstone,
        BlockId::WhiteSandstone,
        BlockId::PinkSandstone,
        BlockId::BlackSandstone,
        BlockId::GreenSandstone,
        BlockId::DryMud,
        BlockId::SaltedEarth,
        BlockId::Peat,
        BlockId::PeatGrass,
        BlockId::Kaolin(Kaolin::Grass),
        BlockId::Kaolin(Kaolin::Red),
        BlockId::Kaolin(Kaolin::Pink),
        BlockId::Kaolin(Kaolin::White),
        BlockId::PowderSnow,
        BlockId::TallGrass,
        BlockId::BituminousCoal,
        BlockId::Lignite,
        BlockId::Calcite(ThinSpike::Pillar),
        BlockId::Calcite(ThinSpike::Tip),
        BlockId::Icicle(ThinSpike::Pillar),
        BlockId::Icicle(ThinSpike::Tip),
        BlockId::Pinecone,
        BlockId::TreeRoots,
        BlockId::HydrothermalVent,
    ];

    /// Every part of a tree, in order: a log along each axis, bark, leaves, a twig.
    #[cfg(test)]
    pub const WOOD_PARTS: [WoodPart; 6] = [
        WoodPart::Log(Axis::X),
        WoodPart::Log(Axis::Y),
        WoodPart::Log(Axis::Z),
        WoodPart::Bark,
        WoodPart::Leaves,
        WoodPart::Twig,
    ];

    /// Every block: the simple ones, then every rock in every form, ores included, then
    /// every wood in every part, every wood's fallen leaves at every depth, every
    /// krummholz (body and tip), the sticks,
    /// the short grasses, the plants, both halves of every tall plant, the small ores,
    /// the soils, the kelps and groundcover, and the clinging ocean plants and giant kelp
    /// in every state.
    #[cfg(test)]
    pub fn all() -> impl Iterator<Item = BlockId> {
        let rocks = Rock::ALL
            .into_iter()
            .flat_map(|rock| RockForm::all().map(move |form| BlockId::Rock(rock, form)));
        let woods = Wood::ALL.into_iter().flat_map(|wood| {
            BlockId::WOOD_PARTS
                .into_iter()
                .map(move |part| BlockId::Wood(wood, part))
        });
        let fallen = Wood::ALL.into_iter().flat_map(|wood| {
            Layers::ALL
                .into_iter()
                .map(move |layers| BlockId::FallenLeaves(wood, layers))
        });
        let krummholz = plants::table::KRUMMHOLZ_WOODS
            .into_iter()
            .flat_map(|wood| [false, true].map(|tip| BlockId::Krummholz(wood, tip)))
            .chain(
                plants::table::KRUMMHOLZ_WOODS
                    .into_iter()
                    .flat_map(|wood| [false, true].map(|tip| BlockId::SnowyKrummholz(wood, tip))),
            )
            .chain((1..=MAX_SNOW_LAYERS).map(BlockId::SnowLayers));
        let sticks = StickShape::ALL.into_iter().map(BlockId::Stick);
        let grasses = GrassSpecies::ALL.into_iter().flat_map(|s| {
            GrassHeight::ALL
                .into_iter()
                .map(move |h| BlockId::ShortGrass(s, h))
        });
        let plants = Plant::ALL.into_iter().map(BlockId::Plant);
        let tall_plants = TallPlant::ALL.into_iter().flat_map(|plant| {
            Half::ALL
                .into_iter()
                .map(move |half| BlockId::TallPlant(plant, half))
        });
        let crops = Crop::ALL.into_iter().flat_map(|crop| {
            let halves: &[Half] = if crop.kind() == CropKind::Tall {
                &Half::ALL
            } else {
                &[Half::Lower]
            };
            halves.iter().map(move |&half| BlockId::Crop(crop, half))
        });
        let bushes = BerryBush::ALL
            .into_iter()
            .flat_map(|bush| (0..3).map(move |stage| BlockId::BerryBush(bush, stage)));
        let canes = BerryBush::ALL
            .into_iter()
            .filter(|bush| bush.kind() == BushKind::Spreading)
            .flat_map(|bush| {
                Direction::HORIZONTAL
                    .into_iter()
                    .map(move |facing| BlockId::Cane(bush, facing))
            });
        let fruit = FruitTree::ALL
            .into_iter()
            .flat_map(|tree| {
                Directions::all()
                    .map(move |joins| BlockId::FruitBranch(tree, joins))
                    .chain([BlockId::FruitLeaves(tree)])
            })
            .chain((0..=worldgen::fruit_trees::BANANA_TOP).map(BlockId::Banana));
        let small_ores = Metal::ALL.into_iter().map(BlockId::SmallOre);
        let soils = SoilBlock::ALL.into_iter().flat_map(|block| {
            Soil::ALL
                .into_iter()
                .map(move |soil| BlockId::Soil(block, soil))
        });
        let kelps = Kelp::ALL.into_iter().flat_map(|kelp| {
            KelpPart::ALL
                .into_iter()
                .map(move |part| BlockId::Kelp(kelp, part))
        });
        let columns = ColumnPlant::ALL.into_iter().flat_map(|plant| {
            KelpPart::ALL
                .into_iter()
                .map(move |part| BlockId::ColumnPlant(plant, part))
        });
        let groundcover = Groundcover::ALL.into_iter().map(BlockId::Groundcover);
        let creeping = CreepingPlant::ALL
            .into_iter()
            .flat_map(|plant| Directions::all().map(move |faces| BlockId::Creeping(plant, faces)));
        let rotatable = RotatablePlant::ALL.into_iter().flat_map(|plant| {
            Direction::ALL
                .into_iter()
                .map(move |facing| BlockId::Rotatable(plant, facing))
        });
        let giant_kelp = Directions::all().map(BlockId::GiantKelp);
        let desert = Directions::all()
            .map(BlockId::Vines)
            .chain(Directions::all().map(BlockId::Saguaro))
            .chain([BlockId::SaguaroFruit]);
        let bamboo = Bamboo::ALL
            .into_iter()
            .flat_map(|kind| BambooLeaves::ALL.map(|leaves| BlockId::Bamboo(kind, leaves)));
        let flowers = Direction::ALL.into_iter().flat_map(|facing| {
            (0..=giant_kelp::DEAD).map(move |age| BlockId::GiantKelpFlower(facing, age))
        });
        let coral_blocks = Coral::ALL.into_iter().map(BlockId::CoralBlock);
        let corals = Coral::ALL.into_iter().flat_map(|coral| {
            CoralForm::ALL
                .into_iter()
                .map(move |form| BlockId::Coral(coral, form))
        });
        BlockId::SIMPLE
            .into_iter()
            .chain(rocks)
            .chain(woods)
            .chain(fallen)
            .chain(krummholz)
            .chain(sticks)
            .chain(grasses)
            .chain(plants)
            .chain(tall_plants)
            .chain(crops)
            .chain(bushes)
            .chain(canes)
            .chain(fruit)
            .chain(small_ores)
            .chain(soils)
            .chain(kelps)
            .chain(columns)
            .chain(groundcover)
            .chain(creeping)
            .chain(rotatable)
            .chain(giant_kelp)
            .chain(flowers)
            .chain(coral_blocks)
            .chain(corals)
            .chain(desert)
            .chain(bamboo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use worldgen::rock::Pebbles;

    // BlockId: the list

    /// Never called: it's here so adding a block is a compile error until you've
    /// looked at this file. Add the new variant here *and* to `BlockId::SIMPLE`
    /// (bumping its length), unless it carries data like `Rock`.
    #[allow(dead_code)]
    fn simple_must_list_every_block(b: BlockId) {
        use BlockId::*;
        match b {
            FlowingWater(..) | FlowingLava(_) => {}
            Air | Stone | Lamp | Lava | Obsidian | Sand | Gravel | Snow | Ice | FrozenWater
            | SeaIce | YellowSand | RedSand | BrownSand | WhiteSand | PinkSand | BlackSand
            | GreenSand | YellowSandstone | RedSandstone | BrownSandstone | WhiteSandstone
            | PinkSandstone | BlackSandstone | GreenSandstone | DryMud | SaltedEarth | Peat
            | PeatGrass | PowderSnow | TallGrass | BituminousCoal | Lignite | Pinecone
            | TreeRoots | HydrothermalVent => {}
            Water(_) | Calcite(_) | Icicle(_) | Kaolin(_) => {}
            Rock(..) | Wood(..) | FallenLeaves(..) | Stick(_) | ShortGrass(..) | Plant(_)
            | TallPlant(..) | Crop(..) | SmallOre(_) | Soil(..) | Kelp(..) | Groundcover(_) => {}
            BerryBush(..) | Cane(..) | FruitBranch(..) | FruitLeaves(_) | Banana(_) => {}
            Krummholz(..) | SnowyKrummholz(..) | ColumnPlant(..) | SnowLayers(_) => {}
            Creeping(..) | Rotatable(..) | GiantKelp(_) | GiantKelpFlower(..) => {}
            Vines(_) | Saguaro(_) | SaguaroFruit | Bamboo(..) => {}
            CoralBlock(_) | Coral(..) => {}
        }
    }

    #[test]
    fn a_tall_crops_halves_point_at_each_other_and_a_short_one_has_none() {
        let lower = BlockId::Crop(Crop::Maize, Half::Lower);
        let upper = BlockId::Crop(Crop::Maize, Half::Upper);
        assert_eq!(lower.other_half([1, 2, 3]), Some(([1, 3, 3], upper)));
        assert_eq!(upper.other_half([1, 3, 3]), Some(([1, 2, 3], lower)));
        assert_eq!(
            BlockId::Crop(Crop::Wheat, Half::Lower).other_half([1, 2, 3]),
            None
        );
        assert!(lower.seasonal(), "ripens by the month");
        assert_eq!(lower.render_layer(), Some(RenderLayer::Cutout));
    }

    #[test]
    fn simple_lists_every_non_rock_block_once() {
        let unique: HashSet<BlockId> = BlockId::SIMPLE.into_iter().collect();
        assert_eq!(
            unique.len(),
            BlockId::SIMPLE.len(),
            "a block is listed twice"
        );
        for block in BlockId::SIMPLE {
            assert!(!matches!(block, BlockId::Rock(..)), "{block:?} is a rock");
        }
    }

    #[test]
    fn all_is_the_simple_blocks_then_every_rock_in_every_form() {
        let all: Vec<BlockId> = BlockId::all().collect();
        let rocks = Rock::ALL.len() * RockForm::all().count();
        let woods = Wood::ALL.len() * BlockId::WOOD_PARTS.len();
        let fallen = Wood::ALL.len() * Layers::ALL.len();
        // Bare and snowy.
        let krummholz = plants::table::KRUMMHOLZ_WOODS.len() * 4;
        let snow = usize::from(MAX_SNOW_LAYERS);
        let sticks = StickShape::ALL.len();
        let grasses = GrassSpecies::ALL.len() * GrassHeight::ALL.len();
        let plants = Plant::ALL.len();
        let tall_plants = TallPlant::ALL.len() * Half::ALL.len();
        let crops = Crop::ALL.len()
            + Crop::ALL
                .iter()
                .filter(|c| c.kind() == CropKind::Tall)
                .count();
        let spreading = BerryBush::ALL
            .iter()
            .filter(|b| b.kind() == BushKind::Spreading)
            .count();
        let bushes = BerryBush::ALL.len() * 3 + spreading * 4;
        let fruit = FruitTree::ALL.len() * (64 + 1) + 3;
        let small_ores = Metal::ALL.len();
        let soils = SoilBlock::ALL.len() * Soil::ALL.len();
        let kelps = Kelp::ALL.len() * KelpPart::ALL.len();
        let columns = ColumnPlant::ALL.len() * KelpPart::ALL.len();
        let groundcover = Groundcover::ALL.len();
        let clinging = CreepingPlant::ALL.len() * 64 + RotatablePlant::ALL.len() * 6;
        let giant_kelp = 64 + 6 * (giant_kelp::DEAD as usize + 1);
        let corals = Coral::ALL.len() * (1 + CoralForm::ALL.len());
        let desert = 64 + 64 + 1;
        let bamboo = Bamboo::ALL.len() * BambooLeaves::ALL.len();
        assert_eq!(
            all.len(),
            BlockId::SIMPLE.len()
                + rocks
                + woods
                + fallen
                + krummholz
                + snow
                + sticks
                + grasses
                + plants
                + tall_plants
                + crops
                + bushes
                + fruit
                + small_ores
                + soils
                + kelps
                + columns
                + groundcover
                + clinging
                + giant_kelp
                + corals
                + desert
                + bamboo
        );
        assert_eq!(all[..BlockId::SIMPLE.len()], BlockId::SIMPLE);
        let unique: HashSet<BlockId> = all.iter().copied().collect();
        assert_eq!(unique.len(), all.len(), "a block appears twice");
    }

    #[test]
    fn a_block_is_three_bytes() {
        // One byte for the rock, two for its form (a graded ore is an ore and a grade).
        // Every other block fits in rock values that are never used, so needs no more.
        assert_eq!(std::mem::size_of::<BlockId>(), 3);
    }

    // BlockId: how it's drawn

    #[test]
    fn only_air_has_no_layer() {
        for block in BlockId::all() {
            assert_eq!(
                block.render_layer().is_none(),
                block == BlockId::Air,
                "{block:?}"
            );
        }
    }

    #[test]
    fn every_rock_but_spikes_and_loose_stones_is_a_solid_cube() {
        let solid_rock = |b: &BlockId| {
            matches!(b, BlockId::Rock(..))
                && !matches!(
                    b,
                    BlockId::Rock(
                        _,
                        RockForm::Spike(_) | RockForm::Loose(_) | RockForm::MossyLoose(_)
                    )
                )
        };
        for block in BlockId::all().filter(solid_rock) {
            assert_eq!(block.render_layer(), Some(RenderLayer::Solid), "{block:?}");
            assert_eq!(block.model(), Model::Cube, "{block:?}");
        }
    }

    #[test]
    fn opaque_means_solid() {
        for block in BlockId::all() {
            assert_eq!(
                block.is_opaque(),
                block.render_layer() == Some(RenderLayer::Solid),
                "{block:?}"
            );
        }
        assert!(BlockId::Stone.is_opaque());
        assert!(!BlockId::Air.is_opaque());
        assert!(
            !BlockId::Water(Fluid::Fresh).is_opaque(),
            "you can see through water"
        );
        assert!(
            !BlockId::TallGrass.is_opaque(),
            "light passes through grass"
        );
    }

    #[test]
    fn what_hides_what() {
        use BlockId::*;
        assert!(Stone.hides_face_of(BlockId::GRASS));
        assert!(!Air.hides_face_of(Stone));
        assert!(
            !TallGrass.hides_face_of(BlockId::GRASS),
            "the grass block under a tuft keeps its top"
        );
        assert!(!TallGrass.hides_face_of(TallGrass));
        let (fresh, salt) = (Water(Fluid::Fresh), Water(Fluid::Salt));
        assert!(
            fresh.hides_face_of(fresh),
            "no faces between two water cells"
        );
        assert!(salt.hides_face_of(salt));
        assert!(
            !fresh.hides_face_of(salt) && !salt.hides_face_of(fresh),
            "different fluids show a face where they meet, as in Minecraft and TFC"
        );
        assert!(!fresh.hides_face_of(Sand), "the seabed shows through water");
        assert!(Sand.hides_face_of(fresh));
    }

    #[test]
    fn spikes_are_boxes_that_hide_nothing() {
        let tip = BlockId::Rock(Rock::Basalt, RockForm::Spike(SpikePart::Tip));
        assert_eq!(tip.model(), Model::Boxes(&SPIKE_TIP));
        assert_eq!(tip.render_layer(), Some(RenderLayer::Cutout));
        assert!(!tip.is_opaque() && !tip.hides_face_of(BlockId::Stone));
        assert_eq!(
            BlockId::Icicle(ThinSpike::Tip).model(),
            Model::Boxes(&THIN_SPIKE_TIP)
        );
        // Thinner going down the spike.
        let width = |c: &Cuboid| c.to[0] - c.from[0];
        assert!(
            width(&SPIKE_BASE[0]) > width(&SPIKE_MIDDLE[0])
                && width(&SPIKE_MIDDLE[0]) > width(&SPIKE_TIP[0])
        );
    }

    #[test]
    fn every_box_is_inside_its_block() {
        // Turned boxes can start outside the block and turn into it, and may poke a
        // little past its edge, as TFC's twigs do: those are checked once turned, with a
        // sixteenth of slack.
        for block in BlockId::all() {
            if let Model::Boxes(boxes) = block.model() {
                for c in boxes {
                    for axis in 0..3 {
                        assert!(c.from[axis] < c.to[axis], "{block:?} {c:?}");
                    }
                    for corner in 0..8 {
                        let pick = |axis: usize| {
                            if corner >> axis & 1 == 0 {
                                c.from[axis]
                            } else {
                                c.to[axis]
                            }
                        };
                        let p = c.turn_point([pick(0), pick(1), pick(2)]);
                        let slack = if c.angle == 0.0 { 0.0 } else { 1.0 };
                        for v in p {
                            assert!(
                                (-slack..=16.0 + slack).contains(&v),
                                "{block:?} {c:?} -> {p:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn plants_are_crosses_and_everything_else_cubes() {
        assert_eq!(BlockId::TallGrass.model(), Model::Cross);
        for block in BlockId::all() {
            if block.render_layer() == Some(RenderLayer::Solid) {
                assert_eq!(block.model(), Model::Cube, "{block:?}");
            }
        }
    }

    #[test]
    fn a_tall_plant_is_two_cutout_halves_that_know_each_other() {
        let lower = BlockId::TallPlant(TallPlant::Sunflower, Half::Lower);
        let upper = BlockId::TallPlant(TallPlant::Sunflower, Half::Upper);
        for half in [lower, upper] {
            assert_eq!(half.render_layer(), Some(RenderLayer::Cutout));
            assert!(matches!(half.model(), Model::Plant(_)));
            assert!(!half.is_opaque() && !half.casts_ao() && !half.dims_sky());
        }
        assert_eq!(lower.other_half([3, 10, -4]), Some(([3, 11, -4], upper)));
        assert_eq!(upper.other_half([3, 11, -4]), Some(([3, 10, -4], lower)));
        assert_eq!(BlockId::Plant(Plant::Poppy).other_half([0, 0, 0]), None);
        // Tall grasses are nudged off the grid like short ones; tall shrubs aren't.
        assert!(lower.offset_xz() && upper.offset_xz());
        assert!(!BlockId::TallPlant(TallPlant::Hibiscus, Half::Lower).offset_xz());
    }

    #[test]
    fn logs_and_bark_are_solid_and_leaves_are_cutout_cubes() {
        for wood in Wood::ALL {
            assert_eq!(
                BlockId::Wood(wood, WoodPart::Log(Axis::X)).render_layer(),
                Some(RenderLayer::Solid)
            );
            assert_eq!(
                BlockId::Wood(wood, WoodPart::Bark).render_layer(),
                Some(RenderLayer::Solid)
            );
            let leaves = BlockId::Wood(wood, WoodPart::Leaves);
            assert_eq!(leaves.render_layer(), Some(RenderLayer::Cutout));
            assert_eq!(leaves.model(), Model::Cube);
            assert!(!leaves.is_opaque());
        }
    }

    #[test]
    fn creeping_plants_on_land_are_cutout_parts_and_morning_glory_flowers_by_season() {
        let down = Directions::only(Direction::Down);
        let moss = BlockId::Creeping(CreepingPlant::Moss, down);
        assert_eq!(moss.render_layer(), Some(RenderLayer::Cutout));
        let Model::Parts(parts) = moss.model() else {
            panic!("moss is drawn in parts");
        };
        assert_eq!(parts.looks(false).count(), 1);
        assert!(!moss.seasonal());
        assert!(BlockId::Creeping(CreepingPlant::MorningGlory, down).seasonal());
        // Jungle vines and saguaros: a part per side.
        let vines = BlockId::Vines(Directions::only(Direction::South));
        let Model::Parts(parts) = vines.model() else {
            panic!("vines are drawn in parts");
        };
        assert_eq!(parts.looks(false).count(), 1);
        let stem = Directions::only(Direction::Down).with(Direction::Up, true);
        let Model::Parts(parts) = BlockId::Saguaro(stem).model() else {
            panic!("a saguaro is drawn in parts");
        };
        assert_eq!(parts.looks(false).count(), 2);
        assert!(BlockId::SaguaroFruit.seasonal());
        // Hanging vines and tree ferns are plain cutout plants.
        let vine = BlockId::ColumnPlant(ColumnPlant::HangingVines, KelpPart::Head);
        assert_eq!(vine.render_layer(), Some(RenderLayer::Cutout));
        assert!(matches!(vine.model(), Model::Plant(_)));
    }

    #[test]
    fn fruit_tree_leaves_are_seasonal_leaves_and_branches_draw_their_joins() {
        use worldgen::direction::Direction;
        let leaves = BlockId::FruitLeaves(FruitTree::Cherry);
        assert!(leaves.is_leaves() && leaves.seasonal() && !leaves.is_opaque());
        assert!(matches!(leaves.model(), Model::SeasonalCube { .. }));
        let joins = Directions::only(Direction::Down).with(Direction::Up, true);
        let Model::Branch { joins: drawn, .. } =
            BlockId::FruitBranch(FruitTree::Plum, joins).model()
        else {
            panic!("a branch is drawn as a branch")
        };
        assert_eq!(drawn, joins);
        assert!(!BlockId::FruitBranch(FruitTree::Plum, joins).seasonal());
        assert!(BlockId::Banana(2).seasonal());
    }

    #[test]
    fn only_water_and_leaves_dim_sky_light() {
        for block in BlockId::all() {
            let expected = block.is_water()
                || matches!(
                    block,
                    BlockId::Wood(_, WoodPart::Leaves) | BlockId::FruitLeaves(_)
                );
            assert_eq!(block.dims_sky(), expected, "{block:?}");
        }
    }

    #[test]
    fn opaque_blocks_and_leaves_cast_ambient_occlusion() {
        for block in BlockId::all() {
            assert_eq!(
                block.casts_ao(),
                block.is_opaque() || block.is_leaves(),
                "{block:?}"
            );
        }
        assert!(BlockId::Wood(Wood::Oak, WoodPart::Leaves).casts_ao());
        assert!(!BlockId::TallGrass.casts_ao());
    }

    #[test]
    fn small_ore_is_a_flat_cutout_piece_turned_at_random_with_a_shape_per_metal() {
        let mut shapes = HashSet::new();
        for metal in Metal::ALL {
            let ore = BlockId::SmallOre(metal);
            assert_eq!(ore.render_layer(), Some(RenderLayer::Cutout), "{metal:?}");
            assert!(ore.turns_randomly() && !ore.casts_ao() && !ore.dims_sky());
            let Model::Boxes(boxes) = ore.model() else {
                panic!("{metal:?} isn't boxes")
            };
            assert!(
                boxes.iter().all(|b| b.from[1] >= 0.0 && b.to[1] <= 2.0),
                "{metal:?} lies on the ground, at most 2/16 high"
            );
            shapes.insert(format!("{boxes:?}"));
        }
        assert_eq!(
            shapes.len(),
            Metal::ALL.len(),
            "each metal has its own shape"
        );
    }

    #[test]
    fn the_forest_floor_is_cutout_boxes() {
        let loose = BlockId::Rock(Rock::Granite, RockForm::Loose(Pebbles::Two));
        let twig = BlockId::Wood(Wood::Oak, WoodPart::Twig);
        let leaves = |n| BlockId::FallenLeaves(Wood::Oak, Layers::from_count(n));
        for block in [loose, twig, leaves(1), leaves(7)] {
            assert_eq!(block.render_layer(), Some(RenderLayer::Cutout), "{block:?}");
            assert!(matches!(block.model(), Model::Boxes(_)), "{block:?}");
            assert!(!block.casts_ao() && !block.dims_sky(), "{block:?}");
        }
        assert!(loose.turns_randomly() && twig.turns_randomly() && !leaves(3).turns_randomly());
        for block in [
            BlockId::Stick(StickShape::Three),
            BlockId::Pinecone,
            BlockId::Rock(Rock::Shale, RockForm::MossyLoose(Pebbles::One)),
        ] {
            assert_eq!(block.render_layer(), Some(RenderLayer::Cutout), "{block:?}");
            assert!(
                matches!(block.model(), Model::Boxes(_)) && block.turns_randomly(),
                "{block:?}"
            );
        }
        // Deeper drifts are taller.
        let top = |b: BlockId| match b.model() {
            Model::Boxes(boxes) => boxes[0].to[1],
            _ => unreachable!(),
        };
        assert!(top(leaves(1)) < top(leaves(2)) && top(leaves(6)) < top(leaves(7)));
        // Granite is intrusive; basalt extrusive: different shapes.
        assert_ne!(
            BlockId::Rock(Rock::Granite, RockForm::Loose(Pebbles::One)).model(),
            BlockId::Rock(Rock::Basalt, RockForm::Loose(Pebbles::One)).model()
        );
    }

    #[test]
    fn every_kind_of_water_is_translucent_water_and_nothing_else_is() {
        let still = Fluid::ALL.map(BlockId::Water);
        let flowing = Fluid::ALL.map(|fluid| BlockId::FlowingWater(fluid, 3));
        for water in still.into_iter().chain(flowing) {
            assert!(water.is_water(), "{water:?}");
            assert_eq!(water.render_layer(), Some(RenderLayer::Translucent));
            assert_eq!(water.model(), Model::Cube);
            assert!(water.dims_sky() && !water.casts_ao());
        }
        let is_either = |b: &BlockId| matches!(b, BlockId::Water(_) | BlockId::FlowingWater(..));
        assert!(BlockId::all().all(|b| b.is_water() == is_either(&b)));
    }

    #[test]
    fn only_cutout_blocks_can_hold_water() {
        for block in BlockId::all() {
            assert_eq!(
                block.can_hold_fluid(),
                block.render_layer() == Some(RenderLayer::Cutout)
                    && block.liquid().is_none()
                    // Snow fills its cell from the bottom: nothing shares it.
                    && !matches!(block, BlockId::SnowLayers(_)),
                "{block:?}"
            );
        }
        assert!(BlockId::TallGrass.can_hold_fluid());
        assert!(!BlockId::Stone.can_hold_fluid() && !BlockId::Air.can_hold_fluid());
        assert!(
            !BlockId::Water(Fluid::Fresh).can_hold_fluid(),
            "water is the fluid, not a block holding one"
        );
    }

    #[test]
    fn what_lies_on_the_ground_needs_ground_under_it() {
        let stick = BlockId::Stick(StickShape::ALL[0]);
        assert!(stick.rests_on(BlockId::Stone));
        for below in [
            BlockId::Air,
            BlockId::Water(Fluid::Fresh),
            BlockId::Lava,
            stick,
        ] {
            assert!(!stick.rests_on(below), "{below:?}");
        }
        assert!(BlockId::Stone.rests_on(BlockId::Air));
        let lily = BlockId::Plant(Plant::Duckweed);
        assert!(lily.rests_on(BlockId::Water(Fluid::Fresh)));
        assert!(!lily.rests_on(BlockId::Stone));
    }

    #[test]
    fn rocks_pile_to_three_and_leaves_into_a_block() {
        let rock = |n| BlockId::Rock(Rock::Granite, RockForm::Loose(n));
        let one = rock(Pebbles::One);
        assert_eq!(one.piled_with(one), Some(rock(Pebbles::Two)));
        assert_eq!(
            rock(Pebbles::Two).piled_with(one),
            Some(rock(Pebbles::Three))
        );
        assert_eq!(rock(Pebbles::Three).piled_with(one), None);
        let basalt = BlockId::Rock(Rock::Basalt, RockForm::Loose(Pebbles::One));
        assert_eq!(one.piled_with(basalt), None, "another rock");

        let leaves = |n| BlockId::FallenLeaves(Wood::Oak, n);
        let one = leaves(Layers::One);
        assert_eq!(
            leaves(Layers::Six).piled_with(one),
            Some(leaves(Layers::Seven))
        );
        assert_eq!(
            leaves(Layers::Seven).piled_with(one),
            Some(BlockId::Wood(Wood::Oak, WoodPart::Leaves))
        );
        assert_eq!(leaves(Layers::Seven).as_item(), one);
    }

    #[test]
    fn only_lamps_lava_and_magma_give_off_light() {
        for block in BlockId::all() {
            let expected = match block {
                BlockId::Lamp | BlockId::Lava | BlockId::FlowingLava(_) => 15,
                BlockId::Rock(_, RockForm::Magma) => 6,
                _ => 0,
            };
            assert_eq!(block.emission(), expected, "{block:?}");
        }
    }
}
