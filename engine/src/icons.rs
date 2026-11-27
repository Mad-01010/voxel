//! How blocks are drawn in the HUD. Bridges the world's block appearance
//! ([`crate::appearance`]) and the HUD layout ([`crate::ui`]), which don't know about
//! each other.

use crate::{
    appearance::{GRASS_TINT, face_look},
    chunk::BlockId,
    mesh::Face,
    ui::Icon,
};

/// How a block is drawn in a hotbar slot: its top face, flat.
///
/// Uses the same texture and tint the world uses for that face, so a grass block's
/// icon is the tinted grass top and not the grayscale texture.
///
/// * `block`: The block in the slot.
///
/// # Panics
/// If `block` is `Air`, which has no faces. The hotbar never holds it: an empty slot is
/// `None`.
pub fn block_icon(block: BlockId) -> Icon {
    let look = face_look(block, Face::PosY).expect("only real blocks go in the hotbar");
    Icon {
        // A texture's layer number in the array is its `TextureId` discriminant.
        layer: look.base as u32,
        tint: if look.tint_base { GRASS_TINT } else { [1.0; 3] },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texture::TextureId;

    /// A plain block shows its own texture, untinted.
    #[test]
    fn stone_icon_is_stone_untinted() {
        let icon = block_icon(BlockId::Stone);
        assert_eq!(icon.layer, TextureId::Stone as u32);
        assert_eq!(icon.tint, [1.0; 3]);
    }

    /// Grass shows its top texture, with the grass tint applied.
    #[test]
    fn grass_icon_is_the_tinted_top() {
        let icon = block_icon(BlockId::Grass);
        assert_eq!(icon.layer, TextureId::GrassTop as u32);
        assert_eq!(icon.tint, GRASS_TINT);
    }

    /// Every solid block has an icon.
    #[test]
    fn every_real_block_has_an_icon() {
        for block in [BlockId::Stone, BlockId::Dirt, BlockId::Grass, BlockId::Lamp] {
            block_icon(block); // would panic if it had no look
        }
    }

    /// Air has no icon, and asking for one is a bug.
    #[test]
    #[should_panic]
    fn air_has_no_icon() {
        block_icon(BlockId::Air);
    }
}
