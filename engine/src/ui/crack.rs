//! The faces the cracks are drawn on while a block is being broken: the block's own, as the
//! mesher draws them. Pure geometry: no wgpu.

use crate::world::snapshot::ShapeQuad;

/// A [`CrackVertex::decal_layer`] for a face with none. Matches `NO_DECAL` in `crack.wgsl`.
pub const NO_DECAL: u32 = u32::MAX;

/// One corner of a cracked face.
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct CrackVertex {
    /// Where, in world space.
    pub position: [f32; 3],
    /// Where on the crack picture: 0 to 1 across the block's cell.
    pub uv: [f32; 2],
    /// Which crack picture.
    pub layer: u32,
    /// Where on the block's own texture, to leave out its see-through parts.
    pub block_uv: [f32; 2],
    /// The layer of that texture.
    pub block_layer: u32,
    /// The layer of the decal over it, or [`NO_DECAL`].
    pub decal_layer: u32,
}

/// The order a quad's corners make its two triangles in.
const TRIANGLES: [usize; 6] = [0, 1, 2, 2, 3, 0];

/// The two axes a face is flattest along, as indices into a position: the ones that aren't
/// closest to where it faces.
///
/// * `corners`: The face's corners.
fn face_axes(corners: &[[f32; 3]; 4]) -> [usize; 2] {
    let edge = |i: usize| -> [f32; 3] { std::array::from_fn(|a| corners[i][a] - corners[0][a]) };
    let (p, q) = (edge(1), edge(3));
    let normal = [
        (p[1] * q[2] - p[2] * q[1]).abs(),
        (p[2] * q[0] - p[0] * q[2]).abs(),
        (p[0] * q[1] - p[1] * q[0]).abs(),
    ];
    if normal[1] >= normal[0] && normal[1] >= normal[2] {
        [0, 2]
    } else if normal[0] >= normal[2] {
        [2, 1]
    } else {
        [0, 1]
    }
}

/// Builds the triangles for a block's cracks. The picture is laid over the cell, not over
/// each face, so a small block shows the part of it that falls there and the cracks keep
/// their size.
///
/// * `shape`: The block's faces.
/// * `cell`: The block's position, in world coordinates.
/// * `stage`: Which crack picture goes on them.
///
/// Returns six vertices a face, ready for a triangle-list draw.
pub fn crack_vertices(shape: &[ShapeQuad], cell: [i32; 3], stage: u8) -> Vec<CrackVertex> {
    let cell = cell.map(|c| c as f32);
    shape
        .iter()
        .flat_map(|quad| {
            let [u, v] = face_axes(&quad.corners);
            TRIANGLES.map(|i| {
                let position = quad.corners[i];
                // Upright on the sides: the picture's top is up.
                let down = |a: usize| {
                    let from_cell = position[a] - cell[a];
                    if a == 1 { 1.0 - from_cell } else { from_cell }
                };
                CrackVertex {
                    position,
                    uv: [down(u), down(v)],
                    layer: stage as u32,
                    block_uv: quad.uvs[i],
                    block_layer: quad.layer,
                    decal_layer: quad.decal.unwrap_or(NO_DECAL),
                }
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The top of a slab a quarter of a block high, in the block at (2, 5, -1).
    fn slab_top() -> ShapeQuad {
        ShapeQuad {
            corners: [
                [2.0, 5.25, -1.0],
                [2.0, 5.25, 0.0],
                [3.0, 5.25, 0.0],
                [3.0, 5.25, -1.0],
            ],
            uvs: [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
            layer: 7,
            decal: None,
        }
    }

    #[test]
    fn the_cracks_lie_on_the_blocks_own_faces() {
        let vertices = crack_vertices(&[slab_top()], [2, 5, -1], 3);
        assert_eq!(vertices.len(), 6);
        for vertex in vertices {
            assert!(slab_top().corners.contains(&vertex.position), "{vertex:?}");
            assert_eq!((vertex.layer, vertex.block_layer), (3, 7));
            assert_eq!(vertex.decal_layer, NO_DECAL);
        }
    }

    #[test]
    fn the_picture_is_laid_over_the_cell() {
        let mut small = slab_top();
        small.corners = small
            .corners
            .map(|[x, y, z]| [2.0 + (x - 2.0) / 4.0, y, -1.0 + (z + 1.0) / 2.0]);
        let vertices = crack_vertices(&[small], [2, 5, -1], 0);
        let most = |i: usize| vertices.iter().map(|v| v.uv[i]).fold(f32::MIN, f32::max);
        assert_eq!((most(0), most(1)), (0.25, 0.5));
    }

    #[test]
    fn a_side_face_has_the_picture_upright() {
        let mut side = slab_top();
        side.corners = [
            [2.0, 6.0, 0.0],
            [2.0, 5.0, 0.0],
            [3.0, 5.0, 0.0],
            [3.0, 6.0, 0.0],
        ];
        let vertices = crack_vertices(&[side], [2, 5, -1], 0);
        assert_eq!(vertices[0].uv, [0.0, 0.0], "top left");
        assert_eq!(vertices[1].uv, [0.0, 1.0], "bottom left");
    }

    #[test]
    fn the_vertex_is_tightly_packed() {
        assert_eq!(std::mem::size_of::<CrackVertex>(), 40);
    }
}
