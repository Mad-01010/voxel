//! Loads the block textures: decodes the embedded PNGs and builds their mip chains,
//! ready to upload to the GPU as one array. No wgpu here: it produces plain bytes
//! and the sizes needed to interpret them.

use crate::mipmaps::mip_chain;
use crate::texture::{TEXTURE_COUNT, TEXTURE_SIZE, TextureId};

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
        TextureId::Stone => include_bytes!("../assets/textures/stone.png"),
        TextureId::Dirt => include_bytes!("../assets/textures/dirt.png"),
        TextureId::GrassTop => include_bytes!("../assets/textures/grass-top.png"),
        TextureId::GrassSideOverlay => include_bytes!("../assets/textures/grass_side_mask.png"),
        TextureId::Lamp => include_bytes!("../assets/textures/lamp.png"),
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
    /// is the textures' [`TextureId`] discriminant.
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

/// Decodes every texture and builds its mip chain.
///
/// Textures are visited in [`TextureId::ALL`] order, so each lands in the layer
/// given by its id. Each must be exactly `TEXTURE_SIZE` x `TEXTURE_SIZE`.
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
    for id in TextureId::ALL {
        let image = image::load_from_memory(texture_bytes(id))
            .map_err(|e| format!("{id:?}: {e}"))?
            .to_rgba8();
        let (w, h) = image.dimensions();
        if (w, h) != (TEXTURE_SIZE, TEXTURE_SIZE) {
            return Err(
                format!("{id:?}: expected {TEXTURE_SIZE}x{TEXTURE_SIZE}, got {w}x{h}").into(),
            );
        }

        // Level 0 is the decoded image itself; the rest are successive halvings.
        let chain = mip_chain(image.as_raw(), TEXTURE_SIZE);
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
#[cfg(test)]
mod tests {
    use super::*;

    /// A texture's PNG decoded to RGBA bytes, as `load_all` sees it.
    fn decode(id: TextureId) -> Vec<u8> {
        image::load_from_memory(texture_bytes(id))
            .unwrap()
            .to_rgba8()
            .into_raw()
    }

    #[test]
    fn texture_ids_match_their_layer_numbers() {
        for (i, id) in TextureId::ALL.iter().enumerate() {
            assert_eq!(*id as usize, i, "{id:?} is out of order");
        }
    }

    #[test]
    fn the_shaders_hard_coded_grass_top_layer_is_still_right() {
        assert_eq!(
            TextureId::GrassTop as u32,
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
        for id in TextureId::ALL {
            let start = id as usize * layer;
            let expected = mip_chain(&decode(id), TEXTURE_SIZE).concat();
            assert!(
                data.bytes[start..start + layer] == expected[..],
                "{id:?} isn't in layer {}",
                id as u32
            );
        }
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
