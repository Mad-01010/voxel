//! The data the game hands to the renderer: plain values with nothing in them that
//! points back into the game. It's what keeps the two sides separate: the renderer
//! needs only this module's types, and the game never sees wgpu.

use crate::{
    world::chunk::{BlockId, ChunkPos},
    meshing::mesh::{ChunkMesh, MeshData},
};

/// Everything the renderer needs to draw one frame.
///
/// Built fresh each frame by `Game::snapshot`. It describes the frame without
/// including the world's data: the geometry reaches the renderer separately, through
/// [`MeshUpdate`]s, only when it changes.
pub struct FrameSnapshot {
    /// The camera's matrix, taking world space to clip space (in OpenGL's depth
    /// range: the renderer converts it).
    pub view_proj: cgmath::Matrix4<f32>,
    /// The chunks to draw. A chunk listed here that has no uploaded mesh is skipped.
    pub visible_chunks: Vec<ChunkPos>,
    /// The block to draw the outline around, in world coordinates, or `None` for no
    /// outline.
    pub target_block: Option<[i32; 3]>,
    /// Fraction of full sky light reaching the ground this frame, 0.0..=1.0.
    pub daylight: f32,
    /// The sky colour straight overhead this frame, as linear RGB. Also the colour the
    /// frame is cleared to before the sky is drawn.
    pub sky_colour: [f32; 3],
    /// Unit vector from the player towards the sun. The moon is the opposite direction,
    /// and the stars turn with it.
    pub sun_direction: [f32; 3],
    /// The items in the HUD this frame.
    pub hud: HudSnapshot,
    /// Where the camera is, in world coordinates.
    pub eye: [f32; 3],
    /// How far terrain fades into the distance.
    pub fog: FogSnapshot,
}

/// What the HUD shows this frame. Plain values, like the rest of the snapshot.
pub struct HudSnapshot {
    /// The block in each of the nine hotbar slots, or `None` for an empty slot.
    pub hotbar: [Option<BlockId>; 9],
    /// Which slot is selected, 0 to 8.
    pub selected: usize,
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

/// A change to one chunk's meshes on the GPU. Replaces whatever the chunk had.
///
/// Each part is `None` when it would be empty, so the renderer never uploads an empty
/// buffer. Both `None` means the chunk has nothing to draw any more (it's all air, or
/// it was unloaded), and the renderer drops it.
pub struct MeshUpdate {
    /// The chunk the update is for.
    pub pos: ChunkPos,
    /// Solid and cutout geometry, for the main pass.
    pub opaque: Option<MeshData>,
    /// Translucent geometry (water), for the blended pass.
    pub translucent: Option<MeshData>,
}

impl MeshUpdate {
    /// An update that removes the chunk's meshes.
    ///
    /// * `pos`: The chunk.
    pub fn removed(pos: ChunkPos) -> Self {
        Self {
            pos,
            opaque: None,
            translucent: None,
        }
    }

    /// An update carrying a freshly built mesh, with empty parts turned into `None`.
    ///
    /// * `pos`: The chunk.
    /// * `mesh`: Its new geometry.
    pub fn from_mesh(pos: ChunkPos, mesh: ChunkMesh) -> Self {
        let non_empty = |m: MeshData| (!m.vertices.is_empty()).then_some(m);
        Self {
            pos,
            opaque: non_empty(mesh.opaque),
            translucent: non_empty(mesh.translucent),
        }
    }

    /// Whether the update leaves the chunk with nothing to draw.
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
