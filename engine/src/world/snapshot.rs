//! The data the game hands to the renderer: plain values with nothing in them that
//! points back into the game. It's what keeps the two sides separate: the renderer
//! needs only this module's types, and the game never sees wgpu.

use crate::render::particle_texture::ParticleTexture;
use crate::{
    blocks::BlockId,
    game::items::ItemStack,
    meshing::mesh::{ChunkMesh, MeshData},
    world::visibility::SectionPos,
};

/// How many crack pictures there are, from barely scratched to nearly through.
pub const CRACK_STAGES: u8 = 10;

/// A block being broken, and how cracked it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crack {
    /// The block's cell.
    pub cell: [i32; 3],
    /// Which crack picture, 0 to [`CRACK_STAGES`] - 1.
    pub stage: u8,
}

/// One face of the targeted block's shape, just as the mesher draws it: for the outline and
/// the cracks to follow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeQuad {
    /// Its corners in world space, in order round it.
    pub corners: [[f32; 3]; 4],
    /// Where each corner is on its textures, 0 to 1.
    pub uvs: [[f32; 2]; 4],
    /// The texture array layer drawn on it.
    pub layer: u32,
    /// The layer of a decal drawn over that, which can show where the base is see-through.
    pub decal: Option<u32>,
}

/// A dropped item to draw: a small block, turning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemSprite {
    /// What it is.
    pub item: BlockId,
    /// Its middle, in world blocks.
    pub position: [f32; 3],
    /// How far round it's turned, in radians.
    pub angle: f32,
    /// The climate there, for tinted textures: temperature, rainfall, rain variance and
    /// base groundwater, as in a chunk's vertices.
    pub climate: [f32; 4],
    /// The sky and block light where it is, 0 to 1.
    pub light: [f32; 2],
}

/// Everything the renderer needs to draw one frame.
///
/// Built fresh each frame by `Game::snapshot`. It describes the frame without
/// including the world's data: the geometry reaches the renderer separately, through
/// [`MeshUpdate`]s, only when it changes.
pub struct FrameSnapshot {
    /// The camera's matrix, taking world space to clip space (in OpenGL's depth
    /// range: the renderer converts it).
    pub view_proj: cgmath::Matrix4<f32>,
    /// The sections to draw. A section listed here that has no uploaded mesh is
    /// skipped.
    pub visible_sections: Vec<SectionPos>,
    /// The shape of the block to draw the outline around: empty for no outline.
    pub target_shape: Vec<ShapeQuad>,
    /// The block being broken, and how cracked it is, or `None` if none is.
    pub crack: Option<Crack>,
    /// The shape of the block being broken, for the cracks to go on: empty if none is.
    pub crack_shape: Vec<ShapeQuad>,
    /// Fraction of full sky light reaching the ground this frame, 0.0..=1.0.
    pub daylight: f32,
    /// The sky colour straight overhead this frame, as linear RGB. Also the colour the
    /// frame is cleared to before the sky is drawn.
    pub sky_colour: [f32; 3],
    /// Unit vector from the player towards the sun. The moon is the opposite direction,
    /// and the stars turn with it.
    pub sun_direction: [f32; 3],
    /// How far through the year it is, 0 (the start of January) to 1: the shader
    /// colours leaves by it.
    pub time_of_year: f32,
    /// How warm the time of year is in the northern hemisphere, -1 to 1: the shader colours
    /// grass, evergreens and water by it.
    pub warmth_of_year: f32,
    /// The items in the HUD this frame.
    pub hud: HudSnapshot,
    /// The items lying in the world near the camera.
    pub items: Vec<ItemSprite>,
    /// Where the camera is, in world coordinates.
    pub eye: [f32; 3],
    /// How far terrain fades into the distance.
    pub fog: FogSnapshot,
    /// The weather round the camera.
    pub weather: WeatherSnapshot,
    /// The particles about.
    pub particles: Vec<ParticleSprite>,
    /// The debug screen's lines of text, top to bottom. Empty when it's hidden.
    pub debug_lines: Vec<String>,
    /// Physical pixels per logical pixel (the window's scale factor), so text is the
    /// same size on a high-DPI screen.
    pub ui_scale: f32,
}

/// What the renderer reports back about what it holds, for the debug screen. The
/// one piece of data that goes from the renderer to the game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuStats {
    /// Bytes of vertex buffers holding section meshes.
    pub mesh_bytes: u64,
    /// Whether the frame rate is unlocked (vsync off).
    pub unlocked: bool,
}

/// What the HUD shows this frame. Plain values, like the rest of the snapshot.
pub struct HudSnapshot {
    /// What's in each of the nine hotbar slots, or `None` for an empty slot.
    pub hotbar: [Option<ItemStack>; 9],
    /// Which slot is selected, 0 to 8.
    pub selected: usize,
    /// Whether to show how many are in each slot (not in creative, where they don't run
    /// out).
    pub counts: bool,
    /// The box about the block looked at, or `None` if none is.
    pub tooltip: Option<Tooltip>,
    /// The passing message over the hotbar, or `None` if there's none.
    pub status: Option<StatusMessage>,
}

/// A message shown for a moment over the hotbar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatusMessage {
    /// What it says.
    pub text: &'static str,
    /// How solid it is, 0 to 1: it fades out at the end.
    pub opacity: f32,
}

/// What the tooltip says about the block looked at.
#[derive(Clone, Debug, PartialEq)]
pub struct Tooltip {
    /// The block, as an item, for its icon.
    pub item: BlockId,
    /// What it's called.
    pub name: String,
    /// The tool in hand, if the block needs one and it's the right kind: shown beside
    /// the tick.
    pub tool: Option<BlockId>,
    /// Whether breaking the block with what's in hand gives anything.
    pub gives: bool,
}

/// The picture a particle shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpriteImage {
    /// One of the particle textures.
    Particle(ParticleTexture),
    /// A 4x4 piece of a block texture, for a bit broken off a block.
    Block {
        /// The layer in the block texture array.
        layer: u32,
        /// The piece's top-left corner, in texture coordinates.
        corner: [f32; 2],
    },
}

/// One particle to draw: a square facing the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleSprite {
    /// Its middle, in world coordinates.
    pub position: [f32; 3],
    /// How wide it is, in blocks.
    pub size: f32,
    /// How far it's turned, in radians.
    pub roll: f32,
    /// Its picture.
    pub image: SpriteImage,
    /// Multiplies the picture: linear RGB and how solid it is.
    pub colour: [f32; 4],
    /// The block shader's tint flags (see `blocks/appearance.rs`), 0 for none.
    pub tint: u32,
    /// The climate the tint goes by, packed as a vertex's.
    pub climate: [u8; 4],
    /// The spot the tint is worked out for: it needn't be where the particle is now.
    pub tint_at: [f32; 3],
    /// The sky and block light on it, each 0 to 1.
    pub light: [f32; 2],
}

/// The weather round the camera, as it's drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeatherSnapshot {
    /// How far it's clouded over, 0 to 1: hides the sun, moon and stars, and fades rain in and
    /// out.
    pub level: f32,
    /// How hard it's falling, 0 to 1.
    pub intensity: f32,
    /// Where it's falling.
    pub columns: Vec<FallingColumn>,
}

/// A column of blocks with rain or snow falling in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FallingColumn {
    /// The column, in world blocks.
    pub x: i32,
    /// The column, in world blocks.
    pub z: i32,
    /// The height it falls to.
    pub bottom: i32,
    /// The height it's drawn from.
    pub top: i32,
    /// Whether it's snow.
    pub snow: bool,
    /// The block light where it falls, 0 to 15.
    pub block_light: u8,
}

/// How terrain fades with distance, so the edge of the loaded world isn't visible.
pub struct FogSnapshot {
    /// The colour distant terrain fades to, linear RGB. The sky's colour at the horizon.
    pub colour: [f32; 3],
    /// Distance from the camera, in blocks, where the fade begins.
    pub start: f32,
    /// Distance from the camera, in blocks, where the fade is complete. Must be
    /// greater than `start`.
    pub end: f32,
    /// Whether the camera is in water or lava: everything past `end` is then `colour`,
    /// the sky included.
    pub submerged: bool,
}

/// A change to one section's meshes on the GPU. Replaces whatever the section had.
///
/// Each part is `None` when it would be empty, so the renderer never uploads an empty
/// buffer. Both `None` means the section has nothing to draw any more (it's all air or
/// hidden rock, or it was unloaded or is out of sight), and the renderer drops it.
pub struct MeshUpdate {
    /// The section the update is for.
    pub pos: SectionPos,
    /// Solid and cutout geometry, for the main pass.
    pub opaque: Option<MeshData>,
    /// Translucent geometry (water), for the blended pass.
    pub translucent: Option<MeshData>,
}

impl MeshUpdate {
    /// An update that removes the section's meshes.
    ///
    /// * `pos`: The section.
    pub fn removed(pos: SectionPos) -> Self {
        Self {
            pos,
            opaque: None,
            translucent: None,
        }
    }

    /// An update carrying a freshly built mesh, with empty parts turned into `None`.
    ///
    /// * `pos`: The section.
    /// * `mesh`: Its new geometry.
    pub fn from_mesh(pos: SectionPos, mesh: ChunkMesh) -> Self {
        let non_empty = |m: MeshData| (!m.vertices.is_empty()).then_some(m);
        Self {
            pos,
            opaque: non_empty(mesh.opaque),
            translucent: non_empty(mesh.translucent),
        }
    }

    /// Whether the update leaves the section with nothing to draw.
    pub fn is_removal(&self) -> bool {
        self.opaque.is_none() && self.translucent.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_vertex() -> MeshData {
        let mut m = MeshData::default();
        m.vertices.push(bytemuck::Zeroable::zeroed());
        m
    }

    #[test]
    fn empty_parts_become_none() {
        let mesh = ChunkMesh {
            opaque: one_vertex(),
            translucent: MeshData::default(),
        };
        let update = MeshUpdate::from_mesh([1, 0, 2], mesh);
        assert!(update.opaque.is_some());
        assert!(update.translucent.is_none());
        assert!(!update.is_removal());
    }

    #[test]
    fn an_empty_mesh_is_a_removal() {
        assert!(MeshUpdate::from_mesh([0, 0, 0], ChunkMesh::default()).is_removal());
        assert!(MeshUpdate::removed([0, 0, 0]).is_removal());
    }
}
