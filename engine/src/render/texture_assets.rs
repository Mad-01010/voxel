//! Loads the block textures: decodes the embedded PNGs and builds their mip chains,
//! ready to upload to the GPU as one array. No wgpu here: it produces plain bytes
//! and the sizes needed to interpret them.

use crate::render::mipmaps::mip_chain;
use crate::blocks::plants::table::PLANT_TEXTURES;
use crate::render::texture::{TEXTURE_COUNT, TEXTURE_SIZE, TextureId};

/// Builds the rock texture table from a list of rock names: for each, its raw and
/// gravel PNGs (`rock/raw/<name>.png`, `rock/gravel/<name>.png`). Also returns the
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
                ]
            ),*],
            [$(stringify!($rock)),*],
        )
    };
}

/// Every rock's textures, indexed `[rock.index()][0 for raw, 1 for gravel]`, and the
/// rock names in the same order. Must list the rocks in `Rock::ALL` order (a test
/// checks).
const ROCK_TEXTURES: ([[&[u8]; 3]; 21], [&str; 21]) = rock_textures!(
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
    sulfur,
    sylvite,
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
const WOOD_TEXTURES: ([[&[u8]; 3]; 19], [&str; 19]) = wood_textures!(
    acacia,
    ash,
    aspen,
    birch,
    blackwood,
    chestnut,
    douglas_fir,
    hickory,
    kapok,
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
        TextureId::Stone => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/stone.png")),
        TextureId::Dirt => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/dirt.png")),
        TextureId::GrassTop => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/grass-top.png")),
        TextureId::GrassSideOverlay => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/grass_side_mask.png")),
        TextureId::Lamp => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/lamp.png")),
        TextureId::Sand => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sand.png")),
        TextureId::Gravel => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/gravel.png")),
        TextureId::Water => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/water.png")),
        TextureId::Snow => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/snow.png")),
        TextureId::Ice => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/ice.png")),
        TextureId::YellowSand => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sand_yellow.png")),
        TextureId::RedSand => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sand_red.png")),
        TextureId::BrownSand => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sand_brown.png")),
        TextureId::WhiteSand => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sand_white.png")),
        TextureId::PinkSand => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sand_pink.png")),
        TextureId::BlackSand => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sand_black.png")),
        TextureId::GreenSand => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sand_green.png")),
        TextureId::YellowSandstone => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sandstone_yellow.png")),
        TextureId::RedSandstone => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sandstone_red.png")),
        TextureId::BrownSandstone => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sandstone_brown.png")),
        TextureId::WhiteSandstone => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sandstone_white.png")),
        TextureId::PinkSandstone => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sandstone_pink.png")),
        TextureId::BlackSandstone => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sandstone_black.png")),
        TextureId::GreenSandstone => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/sandstone_green.png")),
        TextureId::Mud => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/mud.png")),
        TextureId::DryMud => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/dry_mud.png")),
        TextureId::SaltedEarth => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/salted_earth.png")),
        TextureId::TallGrass => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/tall_grass.png")),
        TextureId::BituminousCoal => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/bituminous_coal.png")),
        TextureId::Lignite => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/lignite.png")),
        TextureId::Calcite => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/calcite.png")),
        TextureId::Stick => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/stick.png")),
        TextureId::RawRock(rock) => ROCK_TEXTURES.0[rock.index()][0],
        TextureId::RockGravel(rock) => ROCK_TEXTURES.0[rock.index()][1],
        TextureId::Ore(ore) => ORE_TEXTURES.0[ore.index()],
        TextureId::LogSide(wood) => WOOD_TEXTURES.0[wood as usize][0],
        TextureId::LogTop(wood) => WOOD_TEXTURES.0[wood as usize][1],
        TextureId::Leaves(wood) => WOOD_TEXTURES.0[wood as usize][2],
        TextureId::MossyCobble(rock) => ROCK_TEXTURES.0[rock.index()][2],
        TextureId::ShortGrass(species, height) => {
            GRASS_TEXTURES.0[species as usize][height as usize]
        }
        TextureId::FountainGrassSeeds => {
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/textures/plant/fountain_grass/seeds.png"))
        }
        TextureId::Plant(index) => PLANT_TEXTURES[index as usize].png,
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
///
/// Returns the chain, or an error naming the texture if it can't be decoded or its
/// tile isn't `TEXTURE_SIZE` square inside the image.
fn texture_chain(id: TextureId) -> Result<Vec<Vec<u8>>, Box<dyn std::error::Error>> {
    let tile = match id {
        TextureId::Plant(index) => PLANT_TEXTURES[index as usize].tile,
        _ => [0, 0],
    };
    let image = image::load_from_memory(texture_bytes(id))
        .map_err(|e| format!("{id:?}: {e}"))?
        .to_rgba8();
    let (w, h) = image.dimensions();
    let (x, y) = (tile[0] as u32 * TEXTURE_SIZE, tile[1] as u32 * TEXTURE_SIZE);
    // Only plant images may be bigger than a tile, and the tile must be inside the image.
    let fits = x + TEXTURE_SIZE <= w && y + TEXTURE_SIZE <= h;
    let sized = matches!(id, TextureId::Plant(_)) || (w, h) == (TEXTURE_SIZE, TEXTURE_SIZE);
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
/// tall grass and evergreen leaves; the season and rainfall for green leaves (the
/// foliage map again); the season and the species' autumn row for autumn leaves.
const COLOUR_MAPS: [(&str, &[u8]); 4] = [
    ("grass", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/colormap/grass.png"))),
    (
        "tall_grass",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/colormap/tall_grass.png")),
    ),
    ("foliage", include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/colormap/foliage.png"))),
    (
        "foliage_fall",
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/colormap/foliage_fall.png")),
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
            | TextureId::Dirt
            | TextureId::GrassTop
            | TextureId::GrassSideOverlay
            | TextureId::Lamp
            | TextureId::Sand
            | TextureId::Gravel
            | TextureId::Water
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
            | TextureId::Mud
            | TextureId::DryMud
            | TextureId::SaltedEarth
            | TextureId::TallGrass
            | TextureId::BituminousCoal
            | TextureId::Lignite
            | TextureId::Calcite
            | TextureId::Stick => {}
            TextureId::RawRock(_) | TextureId::RockGravel(_) | TextureId::Ore(_) => {}
            TextureId::LogSide(_) | TextureId::LogTop(_) | TextureId::Leaves(_) => {}
            TextureId::MossyCobble(_)
            | TextureId::ShortGrass(..)
            | TextureId::FountainGrassSeeds => {}
            TextureId::Plant(_) => {}
        };
        assert_eq!(
            TextureId::SIMPLE.len(),
            TextureId::Stick.layer() as usize + 1
        );
        for (i, id) in TextureId::SIMPLE.iter().enumerate() {
            assert_eq!(id.layer() as usize, i, "{id:?}");
        }
    }

    #[test]
    fn the_rock_texture_list_is_in_rock_order() {
        let names: Vec<&str> = Rock::ALL.iter().map(|r| r.name()).collect();
        assert_eq!(ROCK_TEXTURES.1.to_vec(), names);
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
        assert_eq!(maps.count, 4);
        assert_eq!(maps.bytes.len(), (256 * 256 * 4 * 4) as usize);
        // Mild and wet is green: grass.png at (10 °C, 250 mm), as the shader indexes it.
        let x = 255 - ((10.0f32 + 20.0) * 255.0 / 50.0) as usize;
        let y = 255 - (250.0f32 * 255.0 / 500.0) as usize;
        let i = (x + 256 * y) * 4;
        let [r, g, b] = [maps.bytes[i], maps.bytes[i + 1], maps.bytes[i + 2]];
        assert!(g > r && g > b, "grass at 10 °C, 250 mm is ({r}, {g}, {b})");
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
    fn the_shaders_hard_coded_grass_top_layer_is_still_right() {
        assert_eq!(
            TextureId::GrassTop.layer(),
            2,
            "update LAYER_GRASS_TOP in shader.wgsl"
        );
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
