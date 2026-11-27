use crate::chunk::BlockId;
use crate::light::MAX_LIGHT;
use crate::mesh::Face;
use crate::mesher::CornerLight;
use crate::texture::TextureId;
use crate::vertex::Vertex;

/// Flag bit: multiply the base texture by the tint colour.
///
/// The `FLAG_*` constants are packed into `Vertex::flags` and must match the
/// constants of the same name in `shader.wgsl`.
pub const FLAG_TINT_BASE: u32 = 1;
/// Flag bit: multiply the overlay texture by the tint colour (grass sides).
pub const FLAG_TINT_OVERLAY: u32 = 2;
/// How far the face index is shifted up in `Vertex::flags`, above the three flag
/// bits. The shader reads it back as `(flags >> FLAG_FACE_SHIFT) & 7` to pick the
/// face's brightness.
pub const FLAG_FACE_SHIFT: u32 = 3;
/// Flag bit: the face has an overlay texture drawn over its base.
pub const FLAG_HAS_OVERLAY: u32 = 4;

/// The colour multiplied into tinted textures, as linear RGB. Currently only
/// grass uses it, but it is written into every vertex.
pub const GRASS_TINT: [f32; 3] = [0.26, 0.52, 0.07];

/// How one face of one kind of block is textured.
pub struct FaceLook {
    /// The texture drawn across the whole face.
    pub base: TextureId,
    /// A second texture blended over the base, if any (the grass skirt on a side).
    pub overlay: Option<TextureId>,
    /// Whether the base texture is multiplied by the tint colour.
    pub tint_base: bool,
    /// Whether the overlay texture is multiplied by the tint colour.
    pub tint_overlay: bool,
}

impl FaceLook {
    /// A single untinted texture with no overlay.
    ///
    /// * `texture`: The texture for the whole face.
    const fn plain(texture: TextureId) -> Self {
        Self {
            base: texture,
            overlay: None,
            tint_base: false,
            tint_overlay: false,
        }
    }

    /// A single texture multiplied by the tint colour, with no overlay.
    ///
    /// * `texture`: The texture for the whole face, usually a grayscale one.
    const fn tinted(texture: TextureId) -> Self {
        Self {
            base: texture,
            overlay: None,
            tint_base: true,
            tint_overlay: false,
        }
    }
}

/// Looks up how a block's face should be textured.
///
/// Most blocks look the same on every face. Grass is the exception: the top is a
/// tinted grass texture, the bottom is plain dirt, and the four sides are dirt with
/// a tinted grass-skirt overlay.
///
/// * `block`: The block the face belongs to.
/// * `face`: Which of the block's six faces.
///
/// Returns `None` for `Air`, which has no faces to draw.
#[allow(dead_code)]
pub fn face_look(block: BlockId, face: Face) -> Option<FaceLook> {
    Some(match block {
        BlockId::Air => return None,
        BlockId::Stone => FaceLook::plain(TextureId::Stone),
        BlockId::Dirt => FaceLook::plain(TextureId::Dirt),
        BlockId::Grass => match face {
            Face::PosY => FaceLook::tinted(TextureId::GrassTop),
            Face::NegY => FaceLook::plain(TextureId::Dirt),
            _ => FaceLook {
                base: TextureId::Dirt,
                overlay: Some(TextureId::GrassSideOverlay),
                tint_base: false,
                tint_overlay: true,
            },
        },
        BlockId::Lamp => FaceLook::plain(TextureId::Lamp),
    })
}

/// Converts a light level from 0.0..=15.0 to a `Unorm8` byte (0..=255).
///
/// Rounded to the nearest byte, since smoothed light is fractional. Whole levels
/// land exactly on `level * 17`, because 17 divides 255.
///
/// * `level`: The light level, from `0.0` (dark) to `MAX_LIGHT` (full).
fn level_byte(level: f32) -> u8 {
    (level / MAX_LIGHT as f32 * 255.0).round() as u8
}

/// Builds one mesh vertex, packing a face corner's material and lighting into the
/// GPU vertex format.
///
/// The material comes from [`face_look`]: texture layers, the tint colour, and flag
/// bits (see the `FLAG_*` constants) along with the face index. The lighting is
/// packed into four `Unorm8` channels, which the shader reads as 0..1:
///
/// | channel | contents                     |
/// |---------|------------------------------|
/// | `x`     | sky light, scaled to 0..=255 |
/// | `y`     | block light, likewise        |
/// | `z`     | ambient occlusion, `ao * 85` |
/// | `w`     | unused                       |
///
/// * `position`: The corner's position, relative to its chunk.
/// * `face`: Which face of the block the corner belongs to.
/// * `uv`: The corner's texture coordinates.
/// * `block`: The block the face belongs to.
/// * `light`: The smoothed light and ambient occlusion at this corner.
///
/// Returns the finished vertex.
///
/// # Panics
///
/// Panics if `block` is `Air`: the mesher never emits faces for it. In debug builds
/// it also panics if `light.ao` is above 3, or `light.block` or `light.sky` is
/// outside `0.0..=MAX_LIGHT`.
pub fn make_vertex(
    position: [f32; 3],
    face: Face,
    uv: [f32; 2],
    block: BlockId,
    light: CornerLight,
) -> Vertex {
    debug_assert!(light.ao <= 3);
    debug_assert!((0.0..=MAX_LIGHT as f32).contains(&light.block));
    debug_assert!((0.0..=MAX_LIGHT as f32).contains(&light.sky));
    let look = face_look(block, face).expect("the mesher never asks for faces of air");
    let mut flags = 0;
    if look.tint_base {
        flags |= FLAG_TINT_BASE;
    }
    if look.tint_overlay {
        flags |= FLAG_TINT_OVERLAY;
    }
    if look.overlay.is_some() {
        flags |= FLAG_HAS_OVERLAY;
    }
    flags |= (face as u32) << FLAG_FACE_SHIFT;

    Vertex {
        position,
        uv,
        layer: look.base as u32,
        overlay_layer: look.overlay.unwrap_or(look.base) as u32,
        tint: GRASS_TINT,
        flags,
        // [sky, block, ao, unused], each a Unorm8.
        light: [
            level_byte(light.sky),
            level_byte(light.block),
            light.ao * 85,
            0,
        ],
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn air_has_no_look() {
        for face in Face::ALL {
            assert!(face_look(BlockId::Air, face).is_none());
        }
    }

    #[test]
    fn grass_top_is_tinted_and_bottom_is_plain_dirt() {
        let top = face_look(BlockId::Grass, Face::PosY).unwrap();
        assert_eq!(top.base, TextureId::GrassTop);
        assert!(top.tint_base);

        let bottom = face_look(BlockId::Grass, Face::NegY).unwrap();
        assert_eq!(bottom.base, TextureId::Dirt);
        assert!(!bottom.tint_base && bottom.overlay.is_none());
    }

    #[test]
    fn grass_sides_tint_only_the_overlay() {
        for face in [Face::PosX, Face::NegX, Face::PosZ, Face::NegZ] {
            let look = face_look(BlockId::Grass, face).unwrap();
            assert!(look.overlay.is_some());
            assert!(look.tint_overlay && !look.tint_base);
        }
    }

    #[test]
    fn every_solid_block_has_a_look_for_every_face() {
        for block in [BlockId::Stone, BlockId::Dirt, BlockId::Grass, BlockId::Lamp] {
            for face in Face::ALL {
                assert!(face_look(block, face).is_some(), "{block:?} {face:?}");
            }
        }
    }

    #[test]
    fn face_index_matches_position_in_all() {
        // The shader's brightness table is indexed by this, in this order.
        for (i, face) in Face::ALL.iter().enumerate() {
            assert_eq!(*face as u32, i as u32);
        }
    }

    // The shader reads `flags` bit by bit, so the layout itself is part of the contract.
    #[test]
    fn flag_bits_are_distinct_and_below_the_face_index() {
        let flags = [FLAG_TINT_BASE, FLAG_TINT_OVERLAY, FLAG_HAS_OVERLAY];
        for (i, a) in flags.iter().enumerate() {
            assert_eq!(a.count_ones(), 1, "flag {a} should be a single bit");
            assert!(
                *a < 1 << FLAG_FACE_SHIFT,
                "flag {a} overlaps the face index"
            );
            for b in &flags[i + 1..] {
                assert_eq!(a & b, 0, "flags {a} and {b} share a bit");
            }
        }
        assert!(
            Face::ALL.len() <= 8,
            "the face index only has 3 bits (the shader masks with & 7)"
        );
    }

    const LIT: CornerLight = CornerLight {
        ao: 3,
        block: 0.0,
        sky: 0.0,
    };

    fn light(ao: u8, block: f32, sky: f32) -> CornerLight {
        CornerLight { ao, block, sky }
    }

    fn vertex_with(light: CornerLight) -> Vertex {
        make_vertex([0.0; 3], Face::PosY, [0.0; 2], BlockId::Stone, light)
    }

    #[test]
    fn make_vertex_packs_the_face_without_disturbing_material_flags() {
        let v = make_vertex([0.0; 3], Face::PosY, [0.0; 2], BlockId::Grass, LIT);
        assert_eq!(v.flags & 0b111, FLAG_TINT_BASE); // grass top: tinted base
        assert_eq!((v.flags >> FLAG_FACE_SHIFT) & 0b111, Face::PosY as u32);
    }

    #[test]
    fn every_face_survives_the_round_trip_through_flags() {
        for face in Face::ALL {
            let v = make_vertex([0.0; 3], face, [0.0; 2], BlockId::Grass, LIT);
            assert_eq!(
                (v.flags >> FLAG_FACE_SHIFT) & 0b111,
                face as u32,
                "{face:?}"
            );
        }
    }

    #[test]
    fn grass_side_vertex_has_a_tinted_overlay_on_dirt() {
        let v = make_vertex([0.0; 3], Face::PosX, [0.0; 2], BlockId::Grass, LIT);
        assert_eq!(v.flags & 0b111, FLAG_TINT_OVERLAY | FLAG_HAS_OVERLAY);
        assert_eq!(v.layer, TextureId::Dirt as u32);
        assert_eq!(v.overlay_layer, TextureId::GrassSideOverlay as u32);
    }

    #[test]
    fn plain_block_vertex_has_no_flags_and_reuses_its_base_as_overlay() {
        let v = make_vertex([1.0, 2.0, 3.0], Face::NegZ, [0.5, 1.0], BlockId::Stone, LIT);
        assert_eq!(v.flags & 0b111, 0);
        assert_eq!(v.layer, TextureId::Stone as u32);
        assert_eq!(
            v.overlay_layer, v.layer,
            "no overlay: the shader samples the base twice"
        );
        assert_eq!(
            (v.position, v.uv),
            ([1.0, 2.0, 3.0], [0.5, 1.0]),
            "passed through untouched"
        );
    }

    #[test]
    #[should_panic(expected = "never asks for faces of air")]
    fn make_vertex_refuses_air() {
        make_vertex([0.0; 3], Face::PosY, [0.0; 2], BlockId::Air, LIT);
    }

    // The shader reads these bytes as 0..1, so the scale factors are part of the contract.
    #[test]
    fn make_vertex_scales_every_channel_to_the_full_byte_range() {
        let dark = vertex_with(light(0, 0.0, 0.0));
        assert_eq!(dark.light, [0, 0, 0, 0]);

        let bright = vertex_with(light(3, 15.0, 15.0));
        assert_eq!(bright.light, [255, 255, 255, 0]);
    }

    #[test]
    fn make_vertex_keeps_sky_block_and_ao_in_their_own_channels() {
        let v = vertex_with(light(2, 9.0, 4.0));
        assert_eq!(v.light[0], 4 * 17); // sky light: channel x
        assert_eq!(v.light[1], 9 * 17); // block light: channel y
        assert_eq!(v.light[2], 2 * 85); // ao: channel z
        assert_eq!(v.light[3], 0); // unused
    }

    #[test]
    fn every_whole_light_level_maps_to_exactly_level_times_17() {
        // 17 divides 255, so whole levels land exactly on a byte and come out of
        // the shader as n / 15.
        for level in 0..=MAX_LIGHT {
            let v = vertex_with(light(3, level as f32, level as f32));
            assert_eq!(v.light[0], level * 17, "sky level {level}");
            assert_eq!(v.light[1], level * 17, "block level {level}");
        }
    }

    #[test]
    fn fractional_light_rounds_to_the_nearest_byte() {
        let v = vertex_with(light(3, 7.5, 7.5));
        assert_eq!(v.light[0], 128); // 127.5 -> 128
        assert_eq!(v.light[1], 128);

        let v = vertex_with(light(3, 0.02, 0.02));
        assert_eq!(v.light[0], 0); // below half a step
        assert_eq!(v.light[1], 0);
    }

    #[test]
    fn brighter_light_never_packs_to_a_smaller_byte() {
        let mut previous = (0, 0);
        for step in 0..=150 {
            let level = step as f32 / 10.0; // 0.0, 0.1, ... 15.0
            let v = vertex_with(light(3, level, level));
            assert!(v.light[0] >= previous.0, "sky level {level}");
            assert!(v.light[1] >= previous.1, "block level {level}");
            previous = (v.light[0], v.light[1]);
        }
    }
}
