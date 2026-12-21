//! The data the game hands to the renderer: plain values with nothing in them that
//! points back into the game. It's what keeps the two sides separate: the renderer
//! needs only this module's types, and the game never sees wgpu.

use crate::{
    blocks::BlockId,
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
    /// The block to draw the outline around, in world coordinates, or `None` for no
    /// outline.
    pub target_block: Option<[i32; 3]>,
    /// The block being broken, and how cracked it is, or `None` if none is.
    pub crack: Option<Crack>,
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
    /// Where the camera is, in world coordinates.
    pub eye: [f32; 3],
    /// How far terrain fades into the distance.
    pub fog: FogSnapshot,
    /// The weather round the camera.
    pub weather: WeatherSnapshot,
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
}

/// What the HUD shows this frame. Plain values, like the rest of the snapshot.
pub struct HudSnapshot {
    /// The block in each of the nine hotbar slots, or `None` for an empty slot.
    pub hotbar: [Option<BlockId>; 9],
    /// Which slot is selected, 0 to 8.
    pub selected: usize,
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
