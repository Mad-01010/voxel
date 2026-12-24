//! Loads the block textures: decodes the embedded PNGs and builds their mip chains,
//! ready to upload to the GPU as one array. No wgpu here: it produces plain bytes
//! and the sizes needed to interpret them.

use crate::blocks::plants::table::PLANT_TEXTURES;
use crate::render::mipmaps::mip_chain;
use crate::render::texture::{TEXTURE_COUNT, TEXTURE_SIZE, TextureId};
use worldgen::{ore::Deposit, rock::Rock};

/// Builds the rock texture table from a list of rock names: for each, its raw, gravel,
/// mossy cobble and cobble PNGs (`rock/raw/<name>.png`, `rock/gravel/<name>.png`...). Also returns the
/// names, so a test can check the list matches `Rock::ALL`.
///
/// A macro because `include_bytes!` needs each path written out at compile time:
/// `concat!` and `stringify!` build them from the names.
macro_rules! rock_textures {
    ($($rock:ident),* $(,)?) => {
        (
            [$(
                [
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/rock/raw/", stringify!($rock), ".png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/rock/gravel/", stringify!($rock), ".png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/rock/mossy_cobble/", stringify!($rock), ".png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/rock/cobble/", stringify!($rock), ".png")) as &[u8],
                ]
            ),*],
            [$(stringify!($rock)),*],
        )
    };
}

/// Every rock's textures, indexed `[rock.index()][0 for raw, 1 for gravel, 2 for mossy
/// cobble, 3 for cobble]`, and the
/// rock names in the same order. Must list the rocks in `Rock::ALL` order (a test
/// checks).
const ROCK_TEXTURES: ([[&[u8]; 4]; 21], [&str; 21]) = rock_textures!(
    andesite,
    basalt,
    chalk,
    chert,
    claystone,
    conglomerate,
    dacite,
    diorite,
    dolomite,
    gabbro,
    gneiss,
    granite,
    limestone,
    marble,
    phyllite,
    quartzite,
    rhyolite,
    schist,
    shale,
    slate,
    tuff,
);

/// The same for the igneous rocks' magma: `rock/magma/<name>.png` for each name, and the
/// names.
macro_rules! magma_textures {
    ($($rock:ident),* $(,)?) => {
        (
            [$(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/rock/magma/", stringify!($rock), ".png")) as &[u8]),*],
            [$(stringify!($rock)),*],
        )
    };
}

/// Every magma texture (a strip of three frames, the first of which is used), and the rock
/// names in the same order. Must list the rocks in `Rock::IGNEOUS` order (a test checks).
const MAGMA_TEXTURES: ([&[u8]; 7], [&str; 7]) =
    magma_textures!(andesite, basalt, dacite, diorite, gabbro, granite, rhyolite);

/// Builds the soil texture table from a list of soil names: for each, its dirt, coarse
/// dirt, clay and mud PNGs (`soil/dirt/<name>.png`...). Also returns the names, so a test can
/// check the list matches `Soil::ALL`.
macro_rules! soil_textures {
    ($($soil:ident),* $(,)?) => {
        (
            [$(
                [
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/soil/dirt/", stringify!($soil), ".png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/soil/coarse_dirt/", stringify!($soil), ".png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/soil/clay/", stringify!($soil), ".png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/soil/mud/", stringify!($soil), ".png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/soil/rooted_dirt/", stringify!($soil), ".png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/soil/muddy_roots_side/", stringify!($soil), ".png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/soil/muddy_roots_top/", stringify!($soil), ".png")) as &[u8],
                ]
            ),*],
            [$(stringify!($soil)),*],
        )
    };
}

/// Every soil's textures, indexed `[soil as usize][0 for dirt, 1 for coarse dirt, 2 for
/// clay, 3 for mud, 4 for rooted dirt, 5 for muddy roots' sides, 6 for their ends]`, and
/// the soil names in the same order. Must list the soils in `Soil::ALL`
/// order (a test checks).
const SOIL_TEXTURES: ([[&[u8]; 7]; 8], [&str; 8]) = soil_textures!(
    entisol, aridisol, oxisol, fluvisol, andisol, podzol, alfisol, mollisol,
);

/// The same for the ore overlays: `ore/<name>.png` for each name, and the names.
macro_rules! ore_textures {
    ($($ore:ident),* $(,)?) => {
        (
            [$(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/ore/", stringify!($ore), ".png")) as &[u8]),*],
            [$(stringify!($ore)),*],
        )
    };
}

/// Every ore overlay, indexed by `ore.index()`, and the ore names in the same order. Must
/// list the ores in `Ore::all` order (a test checks): each metal's poor, normal and rich,
/// then the minerals.
const ORE_TEXTURES: (
    [&[u8]; worldgen::ore::Ore::COUNT],
    [&str; worldgen::ore::Ore::COUNT],
) = ore_textures!(
    poor_native_copper,
    normal_native_copper,
    rich_native_copper,
    poor_native_gold,
    normal_native_gold,
    rich_native_gold,
    poor_native_silver,
    normal_native_silver,
    rich_native_silver,
    poor_hematite,
    normal_hematite,
    rich_hematite,
    poor_cassiterite,
    normal_cassiterite,
    rich_cassiterite,
    poor_bismuthinite,
    normal_bismuthinite,
    rich_bismuthinite,
    poor_garnierite,
    normal_garnierite,
    rich_garnierite,
    poor_malachite,
    normal_malachite,
    rich_malachite,
    poor_magnetite,
    normal_magnetite,
    rich_magnetite,
    poor_limonite,
    normal_limonite,
    rich_limonite,
    poor_sphalerite,
    normal_sphalerite,
    rich_sphalerite,
    poor_tetrahedrite,
    normal_tetrahedrite,
    rich_tetrahedrite,
    amethyst,
    borax,
    cinnabar,
    cryolite,
    diamond,
    emerald,
    graphite,
    gypsum,
    lapis_lazuli,
    opal,
    pyrite,
    ruby,
    saltpeter,
    sapphire,
    sulfur,
    sylvite,
    topaz,
);

/// The same for the small ore pieces: `ore/small/<metal>.png` for each metal, and the
/// names.
macro_rules! small_ore_textures {
    ($($metal:ident),* $(,)?) => {
        (
            [$(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/ore/small/", stringify!($metal), ".png")) as &[u8]),*],
            [$(stringify!($metal)),*],
        )
    };
}

/// Every small ore texture, indexed by `metal as usize`, and the metal names in the same
/// order. Must list the metals in `Metal::ALL` order (a test checks).
const SMALL_ORE_TEXTURES: (
    [&[u8]; worldgen::ore::Metal::ALL.len()],
    [&str; worldgen::ore::Metal::ALL.len()],
) = small_ore_textures!(
    native_copper,
    native_gold,
    native_silver,
    hematite,
    cassiterite,
    bismuthinite,
    garnierite,
    malachite,
    magnetite,
    limonite,
    sphalerite,
    tetrahedrite,
);

/// The same for the woods: for each, its log side, log top and leaves PNGs
/// (`wood/log/<name>.png`, `wood/log_top/<name>.png`, `wood/leaves/<name>.png`), and the
/// names.
macro_rules! wood_textures {
    ($($wood:ident),* $(,)?) => {
        (
            [$(
                [
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/wood/log/", stringify!($wood), ".png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/wood/log_top/", stringify!($wood), ".png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/wood/leaves/", stringify!($wood), ".png")) as &[u8],
                ]
            ),*],
            [$(stringify!($wood)),*],
        )
    };
}

/// Every wood's textures, indexed by `wood as usize`: [log side, log top, leaves]. Must
/// list the woods in `Wood::ALL` order (a test checks).
const WOOD_TEXTURES: ([[&[u8]; 3]; 20], [&str; 20]) = wood_textures!(
    acacia,
    ash,
    aspen,
    birch,
    blackwood,
    chestnut,
    douglas_fir,
    hickory,
    kapok,
    mangrove,
    maple,
    oak,
    palm,
    pine,
    rosewood,
    sequoia,
    spruce,
    sycamore,
    white_cedar,
    willow,
);

/// The same for the short grasses: for each species, its four heights
/// (`plant/<name>/{shortest,shorter,short,full}.png`, in `GrassHeight` order), and the
/// names.
macro_rules! grass_textures {
    ($($grass:ident),* $(,)?) => {
        (
            [$(
                [
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/plant/", stringify!($grass), "/shortest.png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/plant/", stringify!($grass), "/shorter.png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/plant/", stringify!($grass), "/short.png")) as &[u8],
                    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/plant/", stringify!($grass), "/full.png")) as &[u8],
                ]
            ),*],
            [$(stringify!($grass)),*],
        )
    };
}

/// Every short grass's textures, indexed by `species as usize` then `height as usize`.
/// Must list the species in `GrassSpecies::ALL` order (a test checks).
const GRASS_TEXTURES: ([[&[u8]; 4]; 9], [&str; 9]) = grass_textures!(
    bluegrass,
    bromegrass,
    fountain_grass,
    orchard_grass,
    ryegrass,
    scutch_grass,
    timothy_grass,
    raddia_grass,
    red_oat_grass,
);

/// The PNG file for a texture.
///
/// The images are embedded in the program when it's compiled, so there's nothing to
/// find at runtime, and a missing file is a compile error rather than a crash.
///
/// * `id`: The texture to get.
///
/// Returns the file's raw bytes, still encoded as PNG.
fn texture_bytes(id: TextureId) -> &'static [u8] {
    match id {
        TextureId::Stone => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/stone.png"
        )),
        TextureId::GrassTop => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/grass-top.png"
        )),
        TextureId::GrassSideOverlay => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/grass_side_mask.png"
        )),
        TextureId::Lamp => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/lamp.png"
        )),
        TextureId::Sand => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sand.png"
        )),
        TextureId::Gravel => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/gravel.png"
        )),
        TextureId::Snow => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/snow.png"
        )),
        TextureId::Ice => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/ice.png"
        )),
        TextureId::YellowSand => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sand_yellow.png"
        )),
        TextureId::RedSand => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sand_red.png"
        )),
        TextureId::BrownSand => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sand_brown.png"
        )),
        TextureId::WhiteSand => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sand_white.png"
        )),
        TextureId::PinkSand => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sand_pink.png"
        )),
        TextureId::BlackSand => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sand_black.png"
        )),
        TextureId::GreenSand => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sand_green.png"
        )),
        TextureId::YellowSandstone => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sandstone_yellow.png"
        )),
        TextureId::RedSandstone => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sandstone_red.png"
        )),
        TextureId::BrownSandstone => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sandstone_brown.png"
        )),
        TextureId::WhiteSandstone => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sandstone_white.png"
        )),
        TextureId::PinkSandstone => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sandstone_pink.png"
        )),
        TextureId::BlackSandstone => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sandstone_black.png"
        )),
        TextureId::GreenSandstone => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sandstone_green.png"
        )),
        TextureId::FluvisolMudTop => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/soil/mud_top/fluvisol.png"
        )),
        TextureId::DryMud => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/dry_mud.png"
        )),
        TextureId::SaltedEarth => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/salted_earth.png"
        )),
        TextureId::TallGrass => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/tall_grass.png"
        )),
        TextureId::BituminousCoal => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/bituminous_coal.png"
        )),
        TextureId::Lignite => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/lignite.png"
        )),
        TextureId::Calcite => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/calcite.png"
        )),
        TextureId::Stick => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/stick.png"
        )),
        TextureId::PodzolMudTop => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/soil/mud_top/podzol.png"
        )),
        TextureId::SeaIce => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/sea_ice.png"
        )),
        TextureId::Obsidian => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/obsidian.png"
        )),
        TextureId::VentSide => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/hydrothermal_vent_side.png"
        )),
        TextureId::VentTop => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/hydrothermal_vent_top.png"
        )),
        TextureId::Peat => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/peat.png"
        )),
        TextureId::DuffTop => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/duff_top.png"
        )),
        TextureId::GrassSnowySide => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/grass_snowy_side.png"
        )),
        TextureId::DuffSide => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/duff_side.png"
        )),
        TextureId::RootedFluvisolTop => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/soil/rooted_dirt_top/fluvisol.png"
        )),
        TextureId::RootedPodzolTop => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/soil/rooted_dirt_top/podzol.png"
        )),
        TextureId::KaolinUnderGrass => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/kaolin/kaolin_clay_grass.png"
        )),
        TextureId::RedKaolin => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/kaolin/red_kaolin_clay.png"
        )),
        TextureId::PinkKaolin => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/kaolin/pink_kaolin_clay.png"
        )),
        TextureId::WhiteKaolin => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/kaolin/white_kaolin_clay.png"
        )),
        TextureId::TreeRoots => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/tree_roots.png"
        )),
        TextureId::RawRock(rock) => ROCK_TEXTURES.0[rock.index()][0],
        TextureId::RockGravel(rock) => ROCK_TEXTURES.0[rock.index()][1],
        TextureId::Ore(ore) => ORE_TEXTURES.0[ore.index()],
        TextureId::LogSide(wood) => WOOD_TEXTURES.0[wood as usize][0],
        TextureId::LogTop(wood) => WOOD_TEXTURES.0[wood as usize][1],
        TextureId::Leaves(wood) => WOOD_TEXTURES.0[wood as usize][2],
        TextureId::MossyCobble(rock) => ROCK_TEXTURES.0[rock.index()][2],
        TextureId::Cobble(rock) => ROCK_TEXTURES.0[rock.index()][3],
        TextureId::Dirt(soil) => SOIL_TEXTURES.0[soil as usize][0],
        TextureId::CoarseDirt(soil) => SOIL_TEXTURES.0[soil as usize][1],
        TextureId::Clay(soil) => SOIL_TEXTURES.0[soil as usize][2],
        TextureId::Mud(soil) => SOIL_TEXTURES.0[soil as usize][3],
        TextureId::RootedDirt(soil) => SOIL_TEXTURES.0[soil as usize][4],
        TextureId::MuddyRootsSide(soil) => SOIL_TEXTURES.0[soil as usize][5],
        TextureId::MuddyRootsTop(soil) => SOIL_TEXTURES.0[soil as usize][6],
        TextureId::ShortGrass(species, height) => {
            GRASS_TEXTURES.0[species as usize][height as usize]
        }
        TextureId::FountainGrassSeeds => {
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/textures/plant/fountain_grass/seeds.png"
            ))
        }
        TextureId::Plant(index) => PLANT_TEXTURES[index as usize].png,
        TextureId::SmallOre(metal) => SMALL_ORE_TEXTURES.0[metal as usize],
        TextureId::WaterStill(_) => WATER_STILL,
        TextureId::WaterFlow(_) => WATER_FLOW,
        TextureId::Lava(_) => LAVA,
        TextureId::Deposit(deposit) => match deposit {
            Deposit::NativeCopper => include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/textures/deposit/native_copper.png"
            )),
            Deposit::NativeSilver => include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/textures/deposit/native_silver.png"
            )),
            Deposit::NativeGold => include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/textures/deposit/native_gold.png"
            )),
            Deposit::Cassiterite => include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/textures/deposit/cassiterite.png"
            )),
        },
        TextureId::Magma(rock) => {
            let index = Rock::IGNEOUS.iter().position(|&r| r == rock);
            MAGMA_TEXTURES.0[index.expect("only igneous rocks have magma")]
        }
    }
}

/// The still water strip: `WATER_FRAMES` frames of 16x16, top to bottom
/// (see `assets/textures/water/CREDITS.md`).
const WATER_STILL: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/textures/water/water_still.png"
));
/// The flowing water strip: `WATER_FRAMES` frames of 32x32, of which the top-left 16x16
/// tile is used. Ours, made by `engine/gen/water_flow_gen.py`.
const WATER_FLOW: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/textures/water/water_flow.png"
));

/// The lava strip: `LAVA_FRAMES` frames of 16x16, top to bottom. Ours, made by
/// `engine/gen/lava_gen.py`.
const LAVA: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/textures/lava.png"
));

/// Which 16x16 tile of its image a texture is, in tiles across and down: a plant's
/// own (TFC's few 32x32 plant textures are cut into tiles), a water frame's (each frame
/// is a tile, or a block of them, down a strip), or the image itself for the rest.
///
/// * `id`: The texture.
fn tile_of(id: TextureId) -> [u8; 2] {
    match id {
        TextureId::Plant(index) => PLANT_TEXTURES[index as usize].tile,
        TextureId::WaterStill(frame) | TextureId::Lava(frame) => [0, frame],
        // A flowing frame is 32x32: two tiles down per frame, the first of them.
        TextureId::WaterFlow(frame) => [0, 2 * frame],
        _ => [0, 0],
    }
}

impl TextureData {
    /// For each layer, the rectangle round the pixels that show (an alpha of a half or
    /// more, as the shader draws): `[u_min, v_min, u_max, v_max]`, 0 to 1. Empty (its
    /// minimum past its maximum) if none do.
    pub fn opaque_bounds(&self) -> Vec<[f32; 4]> {
        let size = self.size as usize;
        self.bytes
            .chunks_exact(layer_chain_bytes())
            .map(|chain| {
                let mut bounds = [1.0f32, 1.0, 0.0, 0.0];
                // The largest mip level comes first.
                for (i, pixel) in chain[..size * size * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .enumerate()
                {
                    if pixel[3] >= 128 {
                        let (u, v) = (i % size, i / size);
                        let texel = |t: usize| t as f32 / size as f32;
                        bounds = [
                            bounds[0].min(texel(u)),
                            bounds[1].min(texel(v)),
                            bounds[2].max(texel(u + 1)),
                            bounds[3].max(texel(v + 1)),
                        ];
                    }
                }
                bounds
            })
            .collect()
    }
}

/// Every texture, decoded and mipmapped, laid out for uploading as a texture array.
pub struct TextureData {
    /// The width and height of the top level of every texture, in pixels.
    pub size: u32,
    /// How many textures there are: the number of array layers.
    pub count: u32,
    /// Levels per layer: 5 for 16x16 (16, 8, 4, 2, 1).
    pub mip_levels: u32,
    /// Layer-major: layer 0's whole chain (largest level first), then layer 1's, ...
    /// This matches wgpu's TextureDataOrder::LayerMajor.
    ///
    /// Four bytes per pixel (RGBA, sRGB-encoded colour and straight alpha). A layer
    /// is the texture's [`TextureId::layer`].
    pub bytes: Vec<u8>,
}

/// Bytes in one layer's full chain: the sum of every level's size.
fn layer_chain_bytes() -> usize {
    (0..TEXTURE_SIZE.ilog2() + 1)
        .map(|level| {
            let side = (TEXTURE_SIZE >> level) as usize;
            side * side * 4
        })
        .sum()
}

/// One texture, decoded, with its mip chain: `TEXTURE_SIZE` square first, then each
/// halving down to 1x1.
///
/// A plant texture is one 16x16 tile of its PNG (see `plants::PlantTexture`): TFC's few
/// 32x32 plant textures are cut into tiles rather than shrunk, so they keep every pixel.
/// A water texture is one frame of its strip ([`tile_of`]).
///
/// Returns the chain, or an error naming the texture if it can't be decoded or its
/// tile isn't `TEXTURE_SIZE` square inside the image.
fn texture_chain(id: TextureId) -> Result<Vec<Vec<u8>>, Box<dyn std::error::Error>> {
    let tile = tile_of(id);
    let image = image::load_from_memory(texture_bytes(id))
        .map_err(|e| format!("{id:?}: {e}"))?
        .to_rgba8();
    let (w, h) = image.dimensions();
    let (x, y) = (tile[0] as u32 * TEXTURE_SIZE, tile[1] as u32 * TEXTURE_SIZE);
    // Only plants and animation strips may be bigger than a tile, and the tile must be
    // inside the image.
    let fits = x + TEXTURE_SIZE <= w && y + TEXTURE_SIZE <= h;
    let tiled = matches!(
        id,
        TextureId::Plant(_)
            | TextureId::WaterStill(_)
            | TextureId::WaterFlow(_)
            | TextureId::Lava(_)
            | TextureId::Magma(_)
    );
    let sized = tiled || (w, h) == (TEXTURE_SIZE, TEXTURE_SIZE);
    if !fits || !sized {
        return Err(format!(
            "{id:?}: expected {TEXTURE_SIZE}x{TEXTURE_SIZE} (tile {tile:?}), got {w}x{h}"
        )
        .into());
    }
    let tile = image::imageops::crop_imm(&image, x, y, TEXTURE_SIZE, TEXTURE_SIZE).to_image();
    Ok(mip_chain(tile.as_raw(), TEXTURE_SIZE))
}

/// Decodes every texture and builds its mip chain.
///
/// Textures are visited in [`TextureId::all`] order, so each lands in the layer
/// given by its id. Each must be `TEXTURE_SIZE` x `TEXTURE_SIZE` (a plant texture's
/// tile, for the few larger plant images).
///
/// Returns the packed data, or an error naming the texture that couldn't be decoded
/// or is the wrong size.
///
/// # Panics
///
/// Panics if a mip chain comes out with the wrong number of levels, which would
/// otherwise scramble the textures silently.
pub fn load_all() -> Result<TextureData, Box<dyn std::error::Error>> {
    let mip_levels = TEXTURE_SIZE.ilog2() + 1;
    let mut bytes = Vec::with_capacity(layer_chain_bytes() * TEXTURE_COUNT as usize);

    // Layers on the OUTSIDE, mip levels on the INSIDE.
    for id in TextureId::all() {
        let chain = texture_chain(id)?;
        // A real assert, not debug_assert: a mismatch here means scrambled textures
        // with no error, it runs once per texture at startup, and it costs nothing.
        assert_eq!(
            chain.len() as u32,
            mip_levels,
            "{id:?}: wrong mip level count"
        );

        for level in chain {
            bytes.extend_from_slice(&level);
        }
    }

    Ok(TextureData {
        size: TEXTURE_SIZE,
        count: TEXTURE_COUNT,
        mip_levels,
        bytes,
    })
}
// ---- colour maps ----

/// The width and height of every colour map, in pixels: 256 steps of each climate
/// value (or of the season), as in TFC.
pub const COLOUR_MAP_SIZE: u32 = 256;

/// TFC's colour maps, in layer order: the layer is the index the shader reads. Each is
/// indexed by two numbers (see `shader.wgsl`): temperature and rainfall for grass,
/// tall grass, evergreen leaves and water; the season and rainfall for green leaves
/// (the foliage map again); the season and the species' autumn row for autumn leaves.
const COLOUR_MAPS: [(&str, &[u8]); 5] = [
    (
        "grass",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/colormap/grass.png"
        )),
    ),
    (
        "tall_grass",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/colormap/tall_grass.png"
        )),
    ),
    (
        "foliage",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/colormap/foliage.png"
        )),
    ),
    (
        "foliage_fall",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/colormap/foliage_fall.png"
        )),
    ),
    // TFC's `TFCColors.getWaterColor`.
    (
        "water",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/colormap/water.png"
        )),
    ),
];

/// Every colour map, decoded, for uploading as a texture array.
pub struct ColourMapData {
    /// The width and height of every map, in pixels.
    pub size: u32,
    /// How many maps there are: the number of array layers.
    pub count: u32,
    /// One map after another, four bytes per pixel (RGBA, sRGB-encoded colour). No mip
    /// levels: the shader reads exact pixels, never filtered.
    pub bytes: Vec<u8>,
}

/// Decodes every colour map.
///
/// Returns them all, or an error naming any map that won't decode or isn't
/// [`COLOUR_MAP_SIZE`] square.
pub fn load_colour_maps() -> Result<ColourMapData, Box<dyn std::error::Error>> {
    let mut bytes =
        Vec::with_capacity((COLOUR_MAP_SIZE * COLOUR_MAP_SIZE * 4) as usize * COLOUR_MAPS.len());
    for (name, png) in COLOUR_MAPS {
        let image = image::load_from_memory(png)
            .map_err(|e| format!("colour map {name}: {e}"))?
            .to_rgba8();
        let (w, h) = image.dimensions();
        if (w, h) != (COLOUR_MAP_SIZE, COLOUR_MAP_SIZE) {
            return Err(format!(
                "colour map {name}: expected {COLOUR_MAP_SIZE}x{COLOUR_MAP_SIZE}, got {w}x{h}"
            )
            .into());
        }
        bytes.extend_from_slice(image.as_raw());
    }
    Ok(ColourMapData {
        size: COLOUR_MAP_SIZE,
        count: COLOUR_MAPS.len() as u32,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::texture::WATER_FRAMES;
    use worldgen::rock::Rock;

    #[test]
    fn texture_ids_match_their_layer_numbers() {
        let all: Vec<TextureId> = TextureId::all().collect();
        assert_eq!(
            all.len(),
            TEXTURE_COUNT as usize,
            "all() and TEXTURE_COUNT disagree"
        );
        for (i, id) in all.iter().enumerate() {
            assert_eq!(id.layer() as usize, i, "{id:?} is out of order");
        }
    }

    #[test]
    fn simple_lists_every_simple_texture() {
        // Exhaustive: adding a texture without listing it here won't compile. Add it
        // to SIMPLE and to `layer` too.
        let _ = |t: TextureId| match t {
            TextureId::Stone
            | TextureId::GrassTop
            | TextureId::GrassSideOverlay
            | TextureId::Lamp
            | TextureId::Sand
            | TextureId::Gravel
            | TextureId::Snow
            | TextureId::Ice
            | TextureId::YellowSand
            | TextureId::RedSand
            | TextureId::BrownSand
            | TextureId::WhiteSand
            | TextureId::PinkSand
            | TextureId::BlackSand
            | TextureId::GreenSand
            | TextureId::YellowSandstone
            | TextureId::RedSandstone
            | TextureId::BrownSandstone
            | TextureId::WhiteSandstone
            | TextureId::PinkSandstone
            | TextureId::BlackSandstone
            | TextureId::GreenSandstone
            | TextureId::FluvisolMudTop
            | TextureId::DryMud
            | TextureId::SaltedEarth
            | TextureId::TallGrass
            | TextureId::BituminousCoal
            | TextureId::Lignite
            | TextureId::Calcite
            | TextureId::Stick
            | TextureId::PodzolMudTop
            | TextureId::Peat
            | TextureId::DuffTop
            | TextureId::DuffSide
            | TextureId::RootedFluvisolTop
            | TextureId::RootedPodzolTop
            | TextureId::TreeRoots
            | TextureId::KaolinUnderGrass
            | TextureId::RedKaolin
            | TextureId::PinkKaolin
            | TextureId::WhiteKaolin
            | TextureId::SeaIce
            | TextureId::VentSide
            | TextureId::VentTop
            | TextureId::Obsidian
            | TextureId::GrassSnowySide => {}
            TextureId::Dirt(_) | TextureId::CoarseDirt(_) | TextureId::Clay(_) => {}
            TextureId::Mud(_) => {}
            TextureId::RootedDirt(_)
            | TextureId::MuddyRootsSide(_)
            | TextureId::MuddyRootsTop(_) => {}
            TextureId::RawRock(_) | TextureId::RockGravel(_) | TextureId::Ore(_) => {}
            TextureId::LogSide(_) | TextureId::LogTop(_) | TextureId::Leaves(_) => {}
            TextureId::MossyCobble(_)
            | TextureId::ShortGrass(..)
            | TextureId::FountainGrassSeeds => {}
            TextureId::Plant(_) | TextureId::SmallOre(_) | TextureId::Cobble(_) => {}
            TextureId::WaterStill(_) | TextureId::WaterFlow(_) | TextureId::Lava(_) => {}
            TextureId::Magma(_) | TextureId::Deposit(_) => {}
        };
        assert_eq!(
            TextureId::SIMPLE.len(),
            TextureId::GrassSnowySide.layer() as usize + 1
        );
        for (i, id) in TextureId::SIMPLE.iter().enumerate() {
            assert_eq!(id.layer() as usize, i, "{id:?}");
        }
    }

    #[test]
    fn the_soil_texture_list_is_in_soil_order() {
        let names: Vec<&str> = worldgen::soil::Soil::ALL.iter().map(|s| s.name()).collect();
        assert_eq!(SOIL_TEXTURES.1.to_vec(), names);
    }

    #[test]
    fn the_shader_samples_the_grass_top_from_its_layer() {
        let shader = include_str!("shaders/block.wgsl");
        let line = format!(
            "const LAYER_GRASS_TOP: u32 = {}u;",
            TextureId::GrassTop.layer()
        );
        assert!(shader.contains(&line), "block.wgsl should have `{line}`");
    }

    #[test]
    fn the_rock_texture_list_is_in_rock_order() {
        let names: Vec<&str> = Rock::ALL.iter().map(|r| r.name()).collect();
        assert_eq!(ROCK_TEXTURES.1.to_vec(), names);
    }

    #[test]
    fn the_small_ore_texture_list_is_in_metal_order() {
        let names: Vec<&str> = worldgen::ore::Metal::ALL.iter().map(|m| m.name()).collect();
        assert_eq!(SMALL_ORE_TEXTURES.1.to_vec(), names);
    }

    #[test]
    fn the_ore_texture_list_is_in_ore_order() {
        let names: Vec<String> = worldgen::ore::Ore::all().map(|o| o.name()).collect();
        assert_eq!(ORE_TEXTURES.1.to_vec(), names);
    }

    #[test]
    fn the_wood_texture_list_is_in_wood_order() {
        let names: Vec<&str> = worldgen::wood::Wood::ALL.iter().map(|w| w.name()).collect();
        assert_eq!(WOOD_TEXTURES.1.to_vec(), names);
    }

    #[test]
    fn colour_maps_load_one_layer_each() {
        let maps = load_colour_maps().unwrap();
        assert_eq!(maps.count, 5);
        assert_eq!(maps.bytes.len(), (256 * 256 * 4 * 5) as usize);
        // Mild and wet is green: grass.png at (10 °C, 250 mm), as the shader indexes it.
        let x = 255 - ((10.0f32 + 20.0) * 255.0 / 50.0) as usize;
        let y = 255 - (250.0f32 * 255.0 / 500.0) as usize;
        let i = (x + 256 * y) * 4;
        let [r, g, b] = [maps.bytes[i], maps.bytes[i + 1], maps.bytes[i + 2]];
        assert!(g > r && g > b, "grass at 10 °C, 250 mm is ({r}, {g}, {b})");
    }

    #[test]
    fn the_shader_reads_the_water_colour_map_from_its_layer() {
        let layer = COLOUR_MAPS
            .iter()
            .position(|(name, _)| *name == "water")
            .unwrap();
        let shader = include_str!("shaders/block.wgsl");
        let line = format!("const MAP_WATER: u32 = {layer}u;");
        assert!(shader.contains(&line), "block.wgsl should have `{line}`");
    }

    #[test]
    fn the_water_strips_hold_a_tile_for_every_frame() {
        let still = image::load_from_memory(WATER_STILL).unwrap();
        let flow = image::load_from_memory(WATER_FLOW).unwrap();
        let frames = WATER_FRAMES as u32;
        assert_eq!((still.width(), still.height()), (16, 16 * frames));
        assert_eq!((flow.width(), flow.height()), (32, 32 * frames));
        // Every frame loads, as its own layer.
        for frame in 0..WATER_FRAMES {
            texture_chain(TextureId::WaterStill(frame)).unwrap();
            texture_chain(TextureId::WaterFlow(frame)).unwrap();
        }
    }

    #[test]
    fn each_flowing_frame_moves_the_last_a_pixel_down() {
        // What the shader relies on to send the pattern downstream: +v is down the
        // texture, so a river's v runs downstream. Allows a few pixels to be redrawn
        // as well (some packs shimmer as they flow; ours doesn't).
        let top = |frame| {
            texture_chain(TextureId::WaterFlow(frame))
                .unwrap()
                .swap_remove(0)
        };
        let pixel = |tile: &[u8], x: usize, y: usize| {
            let i = (16 * (y % 16) + x % 16) * 4;
            tile[i..i + 4].to_vec()
        };
        for frame in 0..WATER_FRAMES {
            let (a, b) = (top(frame), top((frame + 1) % WATER_FRAMES));
            let same = (0..16)
                .flat_map(|y| (0..16).map(move |x| (x, y)))
                .filter(|&(x, y)| pixel(&b, x, y + 1) == pixel(&a, x, y))
                .count();
            assert!(
                same >= 230,
                "frame {frame}: {same} of 256 moved down a pixel"
            );
        }
    }

    #[test]
    fn water_frame_times_match_the_mcmeta_and_the_shader() {
        // 2 ticks and 1 tick of 1/20 s.
        const WATER_STILL_FRAME_SECONDS: f32 = 0.1;
        const WATER_FLOW_FRAME_SECONDS: f32 = 0.05;
        const TICK: f32 = 0.05;
        // Minecraft's `AnimationMetadataSection`: one tick a frame unless it says.
        let frametime = |mcmeta: &str| -> f32 {
            let Some(at) = mcmeta.find("\"frametime\"") else {
                return TICK;
            };
            let after = &mcmeta[at..];
            let digits: String = after
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            digits.parse::<f32>().unwrap() * TICK
        };
        let still = include_str!("../../assets/textures/water/water_still.png.mcmeta");
        let flow = include_str!("../../assets/textures/water/water_flow.png.mcmeta");
        assert_eq!(frametime(still), WATER_STILL_FRAME_SECONDS);
        // Blended into the next frame only if the strip asks for it.
        let blend = if still.contains("\"interpolate\": true") {
            "1.0"
        } else {
            "0.0"
        };
        assert_eq!(frametime(flow), WATER_FLOW_FRAME_SECONDS);

        let shader = include_str!("shaders/block.wgsl");
        for line in [
            format!("const STILL_FRAME_SECONDS: f32 = {WATER_STILL_FRAME_SECONDS};"),
            format!("const FLOW_FRAME_SECONDS: f32 = {WATER_FLOW_FRAME_SECONDS};"),
            format!("const WATER_FRAMES: u32 = {WATER_FRAMES}u;"),
            format!("const STILL_BLEND: f32 = {blend};"),
        ] {
            assert!(shader.contains(&line), "block.wgsl should have `{line}`");
        }
        // When the shader's clock wraps, each animation must be back at frame 0.
        // (0.05 isn't exact as an f32, so "whole" is to within a thousandth of a frame.)
        for seconds in [WATER_STILL_FRAME_SECONDS, WATER_FLOW_FRAME_SECONDS] {
            let frames = crate::render::CLOCK_WRAP / seconds as f64;
            assert!(
                (frames - frames.round()).abs() < 1e-3
                    && (frames.round() as u64).is_multiple_of(WATER_FRAMES as u64),
                "{seconds} s frames don't fit the clock: {frames} of them"
            );
        }
    }

    #[test]
    fn the_lava_strip_holds_a_tile_for_every_frame_and_fits_the_shaders_clock() {
        use crate::render::texture::LAVA_FRAMES;
        const LAVA_FRAME_SECONDS: f32 = 0.2;
        let strip = image::load_from_memory(LAVA).unwrap();
        let frames = LAVA_FRAMES as u32;
        assert_eq!((strip.width(), strip.height()), (16, 16 * frames));
        let first = texture_chain(TextureId::Lava(0)).unwrap();
        let last = texture_chain(TextureId::Lava(LAVA_FRAMES - 1)).unwrap();
        assert_ne!(first[0], last[0], "it moves");

        let shader = include_str!("shaders/block.wgsl");
        for line in [
            format!("const LAVA_FRAME_SECONDS: f32 = {LAVA_FRAME_SECONDS};"),
            format!("const LAVA_FRAMES: u32 = {LAVA_FRAMES}u;"),
        ] {
            assert!(shader.contains(&line), "block.wgsl should have `{line}`");
        }
        let shown = crate::render::CLOCK_WRAP / LAVA_FRAME_SECONDS as f64;
        assert!(
            (shown - shown.round()).abs() < 1e-3
                && (shown.round() as u64).is_multiple_of(LAVA_FRAMES as u64),
            "the clock wraps mid-loop: {shown} frames"
        );
    }

    #[test]
    fn the_magma_texture_list_is_the_igneous_rocks_in_order() {
        let names: Vec<&str> = Rock::IGNEOUS.iter().map(|r| r.name()).collect();
        assert_eq!(MAGMA_TEXTURES.1.to_vec(), names);
    }

    #[test]
    fn the_grass_texture_list_is_in_species_order() {
        let names: Vec<&str> = worldgen::plants::GrassSpecies::ALL
            .iter()
            .map(|s| s.name())
            .collect();
        assert_eq!(GRASS_TEXTURES.1.to_vec(), names);
    }

    #[test]
    fn there_are_few_enough_layers_for_desktop_gpus() {
        // Past wgpu's default limit (256, the least any GPU must allow), so the renderer
        // asks for the adapter's own. Desktop GPUs allow 2048 (the GTX 1650 does).
        const { assert!(TEXTURE_COUNT <= 2048, "too many texture layers") };
    }

    #[test]
    fn a_layers_chain_holds_a_third_more_than_its_top_level() {
        // n² + n²/4 + n²/16 + ... + 1 = (4n² - 1) / 3 pixels, for any power of two n.
        let n = TEXTURE_SIZE as usize;
        assert_eq!(layer_chain_bytes(), (4 * n * n - 1) / 3 * 4);
    }

    #[test]
    fn load_all_reports_the_layout_it_used() {
        let data = load_all().unwrap();
        assert_eq!(data.size, TEXTURE_SIZE);
        assert_eq!(data.count, TEXTURE_COUNT);
        assert_eq!(data.mip_levels, TEXTURE_SIZE.ilog2() + 1);
        assert_eq!(
            TEXTURE_SIZE >> (data.mip_levels - 1),
            1,
            "the chain ends at 1x1"
        );
        assert_eq!(
            data.bytes.len(),
            layer_chain_bytes() * TEXTURE_COUNT as usize
        );
    }

    #[test]
    fn each_layer_holds_its_own_textures_full_chain() {
        // Layer-major: texture i's levels, largest first, start at i * layer size.
        // This is the layout the renderer walks with a running offset.
        let data = load_all().unwrap();
        let layer = layer_chain_bytes();
        for id in TextureId::all() {
            let start = id.layer() as usize * layer;
            let expected = texture_chain(id).unwrap().concat();
            assert!(
                data.bytes[start..start + layer] == expected[..],
                "{id:?} isn't in layer {}",
                id.layer()
            );
        }
    }

    #[test]
    fn large_plant_textures_are_cut_into_tiles_not_shrunk() {
        // Each of heather's tiles is the matching 16x16 square of its 32x32 image, pixel
        // for pixel.
        let look = crate::blocks::plants::look(worldgen::plants::Plant::Heather);
        let mut checked = 0;
        for &index in look.textures {
            let texture = PLANT_TEXTURES[index as usize];
            let image = image::load_from_memory(texture.png).unwrap().to_rgba8();
            if image.width() == TEXTURE_SIZE {
                continue;
            }
            let chain = texture_chain(TextureId::Plant(index)).unwrap();
            let (x0, y0) = (
                texture.tile[0] as u32 * TEXTURE_SIZE,
                texture.tile[1] as u32 * TEXTURE_SIZE,
            );
            for y in 0..TEXTURE_SIZE {
                for x in 0..TEXTURE_SIZE {
                    let i = ((y * TEXTURE_SIZE + x) * 4) as usize;
                    assert_eq!(
                        &chain[0][i..i + 4],
                        &image.get_pixel(x0 + x, y0 + y).0,
                        "{:?} ({x}, {y})",
                        texture.tile
                    );
                }
            }
            checked += 1;
        }
        assert!(
            checked >= 4,
            "heather has two 32x32 textures, a few tiles each"
        );
    }

    #[test]
    fn the_grass_mask_is_fully_opaque() {
        let image = image::load_from_memory(texture_bytes(TextureId::GrassSideOverlay))
            .unwrap()
            .to_rgba8();
        assert!(
            image.pixels().all(|p| p[3] == 255),
            "grass_side_mask.png has transparent pixels"
        );
    }
}
