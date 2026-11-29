//! The block textures: which ones exist, and where each sits in the GPU texture array.
//! Just identifiers and sizes. Loading the images is `texture_assets`, and which
//! block uses which texture is `appearance`.

use crate::blocks::plants::table::PLANT_TEXTURES;
use worldgen::{
    ore::Ore,
    plants::{GrassHeight, GrassSpecies},
    rock::Rock,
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
    Dirt,
    /// A grayscale grass texture. It gets its colour from the tint, and the shader
    /// also uses it to colour the grass skirt on the sides of grass blocks.
    GrassTop,
    /// A mask for the grass skirt on the sides of grass blocks: black where the grass
    /// is, white elsewhere.
    GrassSideOverlay,
    Lamp,
    Sand,
    Gravel,
    /// Already coloured blue (not tinted), and 62% opaque.
    Water,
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
    /// TFC's mud/fluvisol.png.
    Mud,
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
    /// A rock's mossy cobble (TFC's rock/mossy_cobble/<rock>.png): mossy loose stones.
    MossyCobble(Rock),
    /// A short grass at one height (TFC's plant/<species>/...): grayscale, tinted.
    ShortGrass(GrassSpecies, GrassHeight),
    /// Fountain grass's seed heads, drawn untinted over its blades (TFC's
    /// plant/fountain_grass/fountain_grass_0b.png).
    FountainGrassSeeds,
    /// One of the flowers', ferns' and shrubs' textures (TFC's plant/<plant>/...): an
    /// index into `plants::table::PLANT_TEXTURES`. Each plant lists its own.
    Plant(u16),
}

/// How many simple (named) textures there are.
const SIMPLE_COUNT: u32 = 32;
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

/// How many textures there are: the number of layers in the texture array. More than
/// wgpu's default limit of 256, so the renderer asks for the adapter's own limit.
pub const TEXTURE_COUNT: u32 = FIRST_PLANT + PLANTS;

/// The width and height of every texture, in pixels. They're all square and the same
/// size, since they share one array. Must be a power of two, so the mip chain halves
/// evenly down to 1x1.
pub const TEXTURE_SIZE: u32 = 16;

impl TextureId {
    /// Every simple texture, in layer order: the index in this array is the layer.
    pub const SIMPLE: [TextureId; SIMPLE_COUNT as usize] = [
        TextureId::Stone,
        TextureId::Dirt,
        TextureId::GrassTop,
        TextureId::GrassSideOverlay,
        TextureId::Lamp,
        TextureId::Sand,
        TextureId::Gravel,
        TextureId::Water,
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
        TextureId::Mud,
        TextureId::DryMud,
        TextureId::SaltedEarth,
        TextureId::TallGrass,
        TextureId::BituminousCoal,
        TextureId::Lignite,
        TextureId::Calcite,
        TextureId::Stick,
    ];

    /// The texture's layer in the texture array.
    ///
    /// Simple textures are numbered by hand, in [`TextureId::SIMPLE`] order (a test
    /// checks the two agree). Then every raw rock, in rock order; every rock gravel; and
    /// every ore overlay, in `Ore::all` order; then every wood's log side, log top and
    /// leaves, in that order and wood order.
    ///
    /// Called for every vertex, so it's a `match`, not a search through `SIMPLE`.
    pub fn layer(self) -> u32 {
        use TextureId::*;
        match self {
            Stone => 0,
            Dirt => 1,
            GrassTop => 2,
            GrassSideOverlay => 3,
            Lamp => 4,
            Sand => 5,
            Gravel => 6,
            Water => 7,
            Snow => 8,
            Ice => 9,
            YellowSand => 10,
            RedSand => 11,
            BrownSand => 12,
            WhiteSand => 13,
            PinkSand => 14,
            BlackSand => 15,
            GreenSand => 16,
            YellowSandstone => 17,
            RedSandstone => 18,
            BrownSandstone => 19,
            WhiteSandstone => 20,
            PinkSandstone => 21,
            BlackSandstone => 22,
            GreenSandstone => 23,
            Mud => 24,
            DryMud => 25,
            SaltedEarth => 26,
            TallGrass => 27,
            BituminousCoal => 28,
            Lignite => 29,
            Calcite => 30,
            Stick => 31,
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
        }
    }

    /// Every texture, in layer order: the simple ones, the raw rocks, the rock gravels,
    /// the ore overlays, then the log sides, log tops and leaves.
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
    }
}
