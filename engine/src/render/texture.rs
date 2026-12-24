//! The block textures: which ones exist, and where each sits in the GPU texture array.
//! Just identifiers and sizes. Loading the images is `texture_assets`, and which
//! block uses which texture is `appearance`.

use crate::blocks::plants::table::PLANT_TEXTURES;
use worldgen::{
    ore::{Deposit, Metal, Ore},
    plants::{GrassHeight, GrassSpecies},
    rock::Rock,
    soil::Soil,
    wood::Wood,
};

/// A block texture.
///
/// Most are a single named texture. Rocks have two each (raw and gravel), and every ore
/// has an overlay that's drawn over the raw rock it's in, so those are
/// `RawRock(rock)`, `RockGravel(rock)` and `Ore(ore)` instead of 93 separate names.
///
/// Each texture has a layer in the texture array ([`TextureId::layer`]): the simple
/// ones in the order of [`TextureId::SIMPLE`], then every raw rock, every rock gravel
/// and every ore overlay. That number is written into each vertex and sampled in the
/// shader, and the shader hard-codes one of them (`LAYER_GRASS_TOP`), so reordering
/// `SIMPLE` means updating both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureId {
    Stone,
    /// A grayscale grass texture. It gets its colour from the tint, and the shader
    /// also uses it to colour the grass skirt on the sides of grass blocks.
    GrassTop,
    /// A mask for the grass skirt on the sides of grass blocks: black where the grass
    /// is, white elsewhere.
    GrassSideOverlay,
    Lamp,
    Sand,
    Gravel,
    Snow,
    Ice,
    // Beach sands (TFC's sand/<colour>.png).
    YellowSand,
    RedSand,
    BrownSand,
    WhiteSand,
    PinkSand,
    BlackSand,
    GreenSand,
    // Raw sandstone, side texture (TFC's sandstone/side/<colour>.png).
    YellowSandstone,
    RedSandstone,
    BrownSandstone,
    WhiteSandstone,
    PinkSandstone,
    BlackSandstone,
    GreenSandstone,
    /// The top and bottom of fluvisol mud (TFC's mud/fluvisol_top.png: its model is a
    /// column).
    FluvisolMudTop,
    /// TFC's hardened_clay.png.
    DryMud,
    /// TFC's halite.png.
    SaltedEarth,
    /// A grayscale tuft of grass (TFC's ryegrass), tinted like the grass top.
    TallGrass,
    /// TFC's bituminous_coal.png.
    BituminousCoal,
    /// TFC's lignite.png.
    Lignite,
    /// TFC's calcite.png.
    Calcite,
    /// TFC's groundcover/stick.png: sticks and pinecones.
    Stick,
    /// The top and bottom of podzol mud (TFC's mud/podzol_top.png).
    PodzolMudTop,
    /// TFC's peat.png: peat, and under peat grass.
    Peat,
    /// TFC's duff_top.png: the top of duff and clay duff, the forest floor's litter.
    DuffTop,
    /// TFC's duff_side.png: the litter's edge, drawn over the soil down duff's sides.
    DuffSide,
    /// The top and bottom of fluvisol rooted dirt (TFC's rooted_dirt/fluvisol_top.png:
    /// like its mud, a column).
    RootedFluvisolTop,
    /// The top and bottom of podzol rooted dirt (TFC's rooted_dirt/podzol_top.png).
    RootedPodzolTop,
    /// A tangle of a tree's roots, see-through between them (ours, made by
    /// `engine/gen/tree_roots_gen.py`: TFC uses Minecraft's mangrove roots texture,
    /// which isn't open source).
    TreeRoots,
    /// Under kaolin clay's grass (TFC's kaolin_clay_grass.png).
    KaolinUnderGrass,
    /// TFC's red_kaolin_clay.png.
    RedKaolin,
    /// TFC's pink_kaolin_clay.png.
    PinkKaolin,
    /// TFC's white_kaolin_clay.png.
    WhiteKaolin,
    /// TFC's sea_ice.png.
    SeaIce,
    /// TFC's hydrothermal_vent_side.png.
    VentSide,
    /// TFC's hydrothermal_vent_top.png.
    VentTop,
    /// Our own obsidian.png (engine/gen/obsidian_gen.py).
    Obsidian,
    /// The snow down the sides of grass lying under it (TFC's `grass_snowy_side`).
    GrassSnowySide,
    /// A rock as it is in the ground (TFC's rock/raw/<rock>.png).
    RawRock(Rock),
    /// A rock's gravel (TFC's rock/gravel/<rock>.png).
    RockGravel(Rock),
    /// An ore's overlay (TFC's ore/<ore>.png): mostly transparent, with the ore's
    /// specks in colour, drawn over the raw rock's texture.
    Ore(Ore),
    /// A log's bark (TFC's wood/log/<wood>.png): the sides of logs, and bark blocks.
    LogSide(Wood),
    /// A log's rings (TFC's wood/log_top/<wood>.png): the two ends of a log.
    LogTop(Wood),
    /// Leaves (TFC's wood/leaves/dense_leaves/<wood>.png): grayscale with holes,
    /// tinted like the grass top.
    Leaves(Wood),
    /// A rock's mossy cobble (TFC's rock/mossy_cobble/<rock>.png): mossy cobble and
    /// mossy loose stones.
    MossyCobble(Rock),
    /// A short grass at one height (TFC's plant/<species>/...): grayscale, tinted.
    ShortGrass(GrassSpecies, GrassHeight),
    /// Fountain grass's seed heads, drawn untinted over its blades (TFC's
    /// plant/fountain_grass/fountain_grass_0b.png).
    FountainGrassSeeds,
    /// One of the flowers', ferns' and shrubs' textures (TFC's plant/<plant>/...): an
    /// index into `plants::table::PLANT_TEXTURES`. Each plant lists its own.
    Plant(u16),
    /// A small piece of a metal's ore (TFC's item/ore/small_<metal>.png, which its
    /// small ore blocks use).
    SmallOre(Metal),
    /// A rock's cobble (TFC's rock/cobble/<rock>.png).
    Cobble(Rock),
    /// An igneous rock's magma (TFC's rock/magma/<rock>.png): the first of its three
    /// frames. Only the rocks in `Rock::IGNEOUS` have one.
    Magma(Rock),
    /// The specks of a metal in gravel (TFC's deposit/<ore>.png): see-through, drawn over
    /// each rock's gravel.
    Deposit(Deposit),
    /// A soil's dirt (TFC's dirt/<soil>.png): dirt, and under grass.
    Dirt(Soil),
    /// A soil's coarse dirt (TFC's coarse_dirt/<soil>.png).
    CoarseDirt(Soil),
    /// A soil's clay (TFC's clay/<soil>.png): clay, and under clay grass.
    Clay(Soil),
    /// A soil's mud (TFC's mud/<soil>.png): every face but, for fluvisol and podzol, the
    /// top and bottom ([`TextureId::FluvisolMudTop`], [`TextureId::PodzolMudTop`]).
    Mud(Soil),
    /// A soil's rooted dirt (TFC's rooted_dirt/<soil>.png): every face but, for fluvisol
    /// and podzol, the top and bottom ([`TextureId::RootedFluvisolTop`],
    /// [`TextureId::RootedPodzolTop`]).
    RootedDirt(Soil),
    /// The sides of a soil's muddy roots (TFC's mud/<soil>_roots_side.png).
    MuddyRootsSide(Soil),
    /// The top and bottom of a soil's muddy roots (TFC's mud/<soil>_roots_top.png).
    MuddyRootsTop(Soil),
    /// A frame of still water, 0 to [`WATER_FRAMES`] - 1 (`water_still.png`, see
    /// `assets/textures/water/CREDITS.md`). Grey: the shader
    /// tints it. Faces name frame 0 and the shader picks the frame by the clock.
    WaterStill(u8),
    /// A frame of flowing water, likewise (`water_flow.png`'s top-left tile of each
    /// frame).
    WaterFlow(u8),
    /// A frame of lava, 0 to [`LAVA_FRAMES`] - 1 (`lava.png`: ours, made by
    /// `engine/gen/lava_gen.py`), likewise picked by the shader. In colour already: not
    /// tinted.
    Lava(u8),
}

/// How many frames each water animation has: how many tiles (16 or 32 tall) each strip
/// holds (a test checks).
/// How long each shows is up to the shader (`STILL_FRAME_SECONDS`,
/// `FLOW_FRAME_SECONDS`): a test checks them against the strips' `.mcmeta`.
pub const WATER_FRAMES: u8 = 32;

/// How many frames lava's animation has (a test checks the strip). The shader shows each for
/// `LAVA_FRAME_SECONDS`.
pub const LAVA_FRAMES: u8 = 32;

/// How many simple (named) textures there are.
const SIMPLE_COUNT: u32 = 46;
/// How many rocks there are, for the rock textures' layer numbers.
const ROCKS: u32 = Rock::ALL.len() as u32;

/// How many woods there are, for the wood textures' layer numbers.
const WOODS: u32 = Wood::ALL.len() as u32;
/// The first wood texture's layer: after the simple, rock and ore textures.
const FIRST_WOOD: u32 = SIMPLE_COUNT + 2 * ROCKS + Ore::COUNT as u32;

/// The first mossy cobble texture's layer: after the woods.
const FIRST_MOSSY: u32 = FIRST_WOOD + 3 * WOODS;

/// The first short grass texture's layer: after the mossy cobbles.
const FIRST_GRASS: u32 = FIRST_MOSSY + ROCKS;
/// How many short grass textures there are: four heights of each species.
const GRASSES: u32 = 4 * GrassSpecies::ALL.len() as u32;

/// The first plant texture's layer: after the short grasses and the fountain grass seeds.
const FIRST_PLANT: u32 = FIRST_GRASS + GRASSES + 1;
/// How many plant textures there are.
const PLANTS: u32 = PLANT_TEXTURES.len() as u32;

/// The first small ore texture's layer: after the plants.
const FIRST_SMALL_ORE: u32 = FIRST_PLANT + PLANTS;
/// How many small ore textures there are: one per metal.
const SMALL_ORES: u32 = Metal::ALL.len() as u32;

/// The first cobble texture's layer: after the small ores.
const FIRST_COBBLE: u32 = FIRST_SMALL_ORE + SMALL_ORES;

/// The first soil texture's layer: after the cobbles. Each soil's dirt, then each
/// one's coarse dirt, clay, mud, rooted dirt, muddy roots' sides and muddy roots' ends.
const FIRST_SOIL: u32 = FIRST_COBBLE + ROCKS;
/// How many soils there are.
const SOILS: u32 = Soil::ALL.len() as u32;

/// The first water texture's layer: after the soils. Still water's frames, then
/// flowing water's.
const FIRST_WATER: u32 = FIRST_SOIL + SOIL_GROUPS * SOILS;
/// The first lava texture's layer: after the water.
const FIRST_LAVA: u32 = FIRST_WATER + 2 * WATER_FRAMES as u32;
/// The first magma texture's layer: after the lava, one per igneous rock.
const FIRST_MAGMA: u32 = FIRST_LAVA + LAVA_FRAMES as u32;
/// The first deposit texture's layer: after the magma.
const FIRST_DEPOSIT: u32 = FIRST_MAGMA + Rock::IGNEOUS.len() as u32;
/// How many textures each soil has: see [`FIRST_SOIL`].
const SOIL_GROUPS: u32 = 7;

/// How many textures there are: the number of layers in the texture array. More than
/// wgpu's default limit of 256, so the renderer asks for the adapter's own limit.
pub const TEXTURE_COUNT: u32 = FIRST_DEPOSIT + Deposit::ALL.len() as u32;

/// The width and height of every texture, in pixels. They're all square and the same
/// size, since they share one array. Must be a power of two, so the mip chain halves
/// evenly down to 1x1.
pub const TEXTURE_SIZE: u32 = 16;

impl TextureId {
    /// Every simple texture, in layer order: the index in this array is the layer.
    pub const SIMPLE: [TextureId; SIMPLE_COUNT as usize] = [
        TextureId::Stone,
        TextureId::GrassTop,
        TextureId::GrassSideOverlay,
        TextureId::Lamp,
        TextureId::Sand,
        TextureId::Gravel,
        TextureId::Snow,
        TextureId::Ice,
        TextureId::YellowSand,
        TextureId::RedSand,
        TextureId::BrownSand,
        TextureId::WhiteSand,
        TextureId::PinkSand,
        TextureId::BlackSand,
        TextureId::GreenSand,
        TextureId::YellowSandstone,
        TextureId::RedSandstone,
        TextureId::BrownSandstone,
        TextureId::WhiteSandstone,
        TextureId::PinkSandstone,
        TextureId::BlackSandstone,
        TextureId::GreenSandstone,
        TextureId::FluvisolMudTop,
        TextureId::DryMud,
        TextureId::SaltedEarth,
        TextureId::TallGrass,
        TextureId::BituminousCoal,
        TextureId::Lignite,
        TextureId::Calcite,
        TextureId::Stick,
        TextureId::PodzolMudTop,
        TextureId::Peat,
        TextureId::DuffTop,
        TextureId::DuffSide,
        TextureId::RootedFluvisolTop,
        TextureId::RootedPodzolTop,
        TextureId::TreeRoots,
        TextureId::KaolinUnderGrass,
        TextureId::RedKaolin,
        TextureId::PinkKaolin,
        TextureId::WhiteKaolin,
        TextureId::SeaIce,
        TextureId::VentSide,
        TextureId::VentTop,
        TextureId::Obsidian,
        TextureId::GrassSnowySide,
    ];

    /// The texture's layer in the texture array.
    ///
    /// Simple textures are numbered by hand, in [`TextureId::SIMPLE`] order (a test
    /// checks the two agree). Then every raw rock, in rock order; every rock gravel; and
    /// every ore overlay, in `Ore::all` order; then every wood's log side, log top and
    /// leaves, in that order and wood order.
    ///
    /// Called for every vertex, so it's a `match`, not a search through `SIMPLE`.
    ///
    /// # Panics
    ///
    /// Panics for the magma of a rock that isn't igneous: there's no such texture.
    pub fn layer(self) -> u32 {
        use TextureId::*;
        match self {
            Stone => 0,
            GrassTop => 1,
            GrassSideOverlay => 2,
            Lamp => 3,
            Sand => 4,
            Gravel => 5,
            Snow => 6,
            Ice => 7,
            YellowSand => 8,
            RedSand => 9,
            BrownSand => 10,
            WhiteSand => 11,
            PinkSand => 12,
            BlackSand => 13,
            GreenSand => 14,
            YellowSandstone => 15,
            RedSandstone => 16,
            BrownSandstone => 17,
            WhiteSandstone => 18,
            PinkSandstone => 19,
            BlackSandstone => 20,
            GreenSandstone => 21,
            FluvisolMudTop => 22,
            DryMud => 23,
            SaltedEarth => 24,
            TallGrass => 25,
            BituminousCoal => 26,
            Lignite => 27,
            Calcite => 28,
            Stick => 29,
            PodzolMudTop => 30,
            Peat => 31,
            DuffTop => 32,
            DuffSide => 33,
            RootedFluvisolTop => 34,
            RootedPodzolTop => 35,
            TreeRoots => 36,
            KaolinUnderGrass => 37,
            RedKaolin => 38,
            PinkKaolin => 39,
            WhiteKaolin => 40,
            SeaIce => 41,
            VentSide => 42,
            VentTop => 43,
            Obsidian => 44,
            GrassSnowySide => 45,
            RawRock(rock) => SIMPLE_COUNT + rock.index() as u32,
            RockGravel(rock) => SIMPLE_COUNT + ROCKS + rock.index() as u32,
            Ore(ore) => SIMPLE_COUNT + 2 * ROCKS + ore.index() as u32,
            LogSide(wood) => FIRST_WOOD + wood as u32,
            LogTop(wood) => FIRST_WOOD + WOODS + wood as u32,
            Leaves(wood) => FIRST_WOOD + 2 * WOODS + wood as u32,
            MossyCobble(rock) => FIRST_MOSSY + rock.index() as u32,
            ShortGrass(species, height) => FIRST_GRASS + 4 * species as u32 + height as u32,
            FountainGrassSeeds => FIRST_GRASS + GRASSES,
            Plant(index) => FIRST_PLANT + index as u32,
            SmallOre(metal) => FIRST_SMALL_ORE + metal as u32,
            Cobble(rock) => FIRST_COBBLE + rock.index() as u32,
            Dirt(soil) => FIRST_SOIL + soil as u32,
            CoarseDirt(soil) => FIRST_SOIL + SOILS + soil as u32,
            Clay(soil) => FIRST_SOIL + 2 * SOILS + soil as u32,
            Mud(soil) => FIRST_SOIL + 3 * SOILS + soil as u32,
            RootedDirt(soil) => FIRST_SOIL + 4 * SOILS + soil as u32,
            MuddyRootsSide(soil) => FIRST_SOIL + 5 * SOILS + soil as u32,
            MuddyRootsTop(soil) => FIRST_SOIL + 6 * SOILS + soil as u32,
            WaterStill(frame) => FIRST_WATER + frame as u32,
            WaterFlow(frame) => FIRST_WATER + WATER_FRAMES as u32 + frame as u32,
            Lava(frame) => FIRST_LAVA + frame as u32,
            Deposit(deposit) => FIRST_DEPOSIT + deposit as u32,
            Magma(rock) => {
                let index = Rock::IGNEOUS.iter().position(|&r| r == rock);
                FIRST_MAGMA + index.expect("only igneous rocks have magma") as u32
            }
        }
    }

    /// Every texture, in layer order: the simple ones, the raw rocks, the rock gravels,
    /// the ore overlays, the log sides, log tops and leaves, the mossy cobbles, the short
    /// grasses and fountain grass seeds, the plants, the small ores, the cobbles, the
    /// soils' dirts, coarse dirts, clays, muds, rooted dirts and muddy roots (sides, then
    /// ends), then still water's frames, flowing water's and lava's, the
    /// magmas, and the deposits.
    pub fn all() -> impl Iterator<Item = TextureId> {
        TextureId::SIMPLE
            .into_iter()
            .chain(Rock::ALL.into_iter().map(TextureId::RawRock))
            .chain(Rock::ALL.into_iter().map(TextureId::RockGravel))
            .chain(worldgen::ore::Ore::all().map(TextureId::Ore))
            .chain(Wood::ALL.into_iter().map(TextureId::LogSide))
            .chain(Wood::ALL.into_iter().map(TextureId::LogTop))
            .chain(Wood::ALL.into_iter().map(TextureId::Leaves))
            .chain(Rock::ALL.into_iter().map(TextureId::MossyCobble))
            .chain(GrassSpecies::ALL.into_iter().flat_map(|s| {
                GrassHeight::ALL
                    .into_iter()
                    .map(move |h| TextureId::ShortGrass(s, h))
            }))
            .chain(std::iter::once(TextureId::FountainGrassSeeds))
            .chain((0..PLANTS as u16).map(TextureId::Plant))
            .chain(Metal::ALL.into_iter().map(TextureId::SmallOre))
            .chain(Rock::ALL.into_iter().map(TextureId::Cobble))
            .chain(Soil::ALL.into_iter().map(TextureId::Dirt))
            .chain(Soil::ALL.into_iter().map(TextureId::CoarseDirt))
            .chain(Soil::ALL.into_iter().map(TextureId::Clay))
            .chain(Soil::ALL.into_iter().map(TextureId::Mud))
            .chain(Soil::ALL.into_iter().map(TextureId::RootedDirt))
            .chain(Soil::ALL.into_iter().map(TextureId::MuddyRootsSide))
            .chain(Soil::ALL.into_iter().map(TextureId::MuddyRootsTop))
            .chain((0..WATER_FRAMES).map(TextureId::WaterStill))
            .chain((0..WATER_FRAMES).map(TextureId::WaterFlow))
            .chain((0..LAVA_FRAMES).map(TextureId::Lava))
            .chain(Rock::IGNEOUS.into_iter().map(TextureId::Magma))
            .chain(Deposit::ALL.into_iter().map(TextureId::Deposit))
    }
}
