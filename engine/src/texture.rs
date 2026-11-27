//! The block textures: which ones exist, and where each sits in the GPU texture array.
//! Just identifiers and sizes. Loading the images is `texture_assets`, and which
//! block uses which texture is `appearance`.

/// A block texture, identified by its layer in the texture array.
///
/// The discriminant is the layer index: `TextureId::Dirt as u32` is the layer written
/// into each vertex and sampled in the shader. The numbers must match the order the
/// images are loaded in, and the shader hard-codes one of them (`LAYER_GRASS_TOP`),
/// so renumbering or reordering these means updating both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum TextureId {
    Stone = 0,
    Dirt = 1,
    /// A grayscale grass texture. It gets its colour from the tint, and the shader
    /// also uses it to colour the grass skirt on the sides of grass blocks.
    GrassTop = 2,
    /// A mask for the grass skirt on the sides of grass blocks: black where the grass
    /// is, white elsewhere.
    GrassSideOverlay = 3,
    Lamp = 4,
}

/// How many textures there are: the number of layers in the texture array.
pub const TEXTURE_COUNT: u32 = 5;
/// The width and height of every texture, in pixels. They're all square and the same
/// size, since they share one array. Must be a power of two, so the mip chain halves
/// evenly down to 1x1.
pub const TEXTURE_SIZE: u32 = 16;

impl TextureId {
    /// Every texture, in layer order: the index in this array is the layer.
    pub const ALL: [TextureId; TEXTURE_COUNT as usize] = [
        TextureId::Stone,
        TextureId::Dirt,
        TextureId::GrassTop,
        TextureId::GrassSideOverlay,
        TextureId::Lamp,
    ];
}
