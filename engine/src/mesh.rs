use crate::vertex::Vertex;

/// The raw geometry of one mesh, ready to upload to the GPU: vertices, and indices
/// that join them into triangles.
#[derive(Default)]
pub struct MeshData {
    /// Every vertex in the mesh. Each face adds four.
    pub vertices: Vec<Vertex>,
    /// Triangles, three at a time, as positions in `vertices`. Each face adds six,
    /// for two triangles.
    pub indices: Vec<u32>,
}

/// One of the six faces of a block, named by the direction it faces.
#[derive(Clone, Copy, Debug)]
pub enum Face {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl Face {
    /// All six faces, in the order the shader's per-face brightness table is indexed.
    ///
    /// A face's position in this array is the number packed into `Vertex::flags`, so
    /// reordering it means changing the table in `shader.wgsl` to match.
    pub const ALL: [Face; 6] = [
        Face::PosX,
        Face::NegX,
        Face::PosY,
        Face::NegY,
        Face::PosZ,
        Face::NegZ,
    ];

    /// The four corners of the face, as positions inside a unit block (each
    /// coordinate 0.0 or 1.0).
    ///
    /// They go counter-clockwise as seen from outside the block, which is the winding
    /// the renderer treats as front-facing. The order matters elsewhere: the ambient
    /// occlusion and light values for a face are stored per corner, in this order.
    pub const fn corners(self) -> [[f32; 3]; 4] {
        match self {
            Face::PosX => [
                [1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [1.0, 1.0, 1.0],
            ],
            Face::NegX => [
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 1.0, 1.0],
                [0.0, 1.0, 0.0],
            ],
            Face::PosY => [
                [0.0, 1.0, 1.0],
                [1.0, 1.0, 1.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            Face::NegY => [
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0],
            ],
            Face::PosZ => [
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 1.0, 1.0],
                [0.0, 1.0, 1.0],
            ],
            Face::NegZ => [
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
        }
    }

    /// The texture coordinates of the four corners, in the same order as
    /// [`Face::corners`].
    ///
    /// The same for every face. v runs downward, so the two corners at the bottom of
    /// the face have v = 1.
    pub const fn uvs(self) -> [[f32; 2]; 4] {
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]
    }

    /// The offset from a block to the neighbour this face looks at.
    ///
    /// A unit step along one axis, as whole numbers so it can be added straight onto
    /// block coordinates. Used to find the block in front of a face, to decide
    /// whether it's hidden and where to read its light from.
    pub fn normal_offset(self) -> [isize; 3] {
        match self {
            Face::PosX => [1, 0, 0],
            Face::NegX => [-1, 0, 0],
            Face::PosY => [0, 1, 0],
            Face::NegY => [0, -1, 0],
            Face::PosZ => [0, 0, 1],
            Face::NegZ => [0, 0, -1],
        }
    }
}

impl MeshData {
    /// Adds one block face to the mesh: four vertices and two triangles.
    ///
    /// The vertices come from a callback, so this function knows nothing about
    /// materials or light: it only places the corners and joins them up.
    ///
    /// * `face`: Which face of the block to add.
    /// * `offset`: The block's position, which is added to each corner.
    /// * `flip_diagonal`: Which way to cut the square into two triangles. `false`
    ///   cuts along corners 0 to 2, and `true` along corners 1 to 3. Ambient
    ///   occlusion picks the cut that keeps its gradient smooth (see
    ///   `ao::should_flip`).
    /// * `make_vertex`: Builds a vertex. Called once per corner, in order, with the
    ///   corner's position (offset already added), the face, the corner's texture
    ///   coordinates, and its index from 0 to 3.
    pub fn push_face(
        &mut self,
        face: Face,
        offset: [f32; 3],
        flip_diagonal: bool,
        mut make_vertex: impl FnMut([f32; 3], Face, [f32; 2], usize) -> Vertex,
    ) {
        let base = self.vertices.len() as u32;

        for (corner, ([x, y, z], uv)) in face.corners().into_iter().zip(face.uvs()).enumerate() {
            let pos = [x + offset[0], y + offset[1], z + offset[2]];
            self.vertices.push(make_vertex(pos, face, uv, corner));
        }

        // Default cut: along corners 0-2. Flipped: along corners 1-3.
        // Both triangles of each pattern still wind the same way (counter-clockwise).
        let pattern: [u32; 6] = if flip_diagonal {
            [1, 2, 3, 3, 0, 1]
        } else {
            [0, 1, 2, 2, 3, 0]
        };
        for idx in pattern {
            self.indices.push(base + idx);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    fn expected_normal(face: Face) -> [f32; 3] {
        match face {
            Face::PosX => [1.0, 0.0, 0.0],
            Face::NegX => [-1.0, 0.0, 0.0],
            Face::PosY => [0.0, 1.0, 0.0],
            Face::NegY => [0.0, -1.0, 0.0],
            Face::PosZ => [0.0, 0.0, 1.0],
            Face::NegZ => [0.0, 0.0, -1.0],
        }
    }

    /// (right, up) as seen by someone standing outside the face. Top and bottom have
    /// no natural "up", so these are the orientations the uv table is built for.
    fn view_axes(face: Face) -> ([f32; 3], [f32; 3]) {
        match face {
            Face::PosX => ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
            Face::NegX => ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            Face::PosZ => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            Face::NegZ => ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            Face::PosY => ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
            Face::NegY => ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        }
    }

    // Only `position` is set; every other field is zeroed, so these tests keep
    // compiling however Vertex grows (colour, uv, layer, tint, flags, light...).
    fn vertex(position: [f32; 3], _face: Face, _uv: [f32; 2], _corner: usize) -> Vertex {
        Vertex {
            position,
            ..bytemuck::Zeroable::zeroed()
        }
    }

    // CHANGED: also checks the flipped triangle pair (1,2,3) and (3,0,1).
    #[test]
    fn both_triangles_wind_outward() {
        for face in Face::ALL {
            let c = face.corners();
            // Normal split: (0,1,2) + (2,3,0). Flipped split: (1,2,3) + (3,0,1).
            for [a, b, d] in [[0usize, 1, 2], [2, 3, 0], [1, 2, 3], [3, 0, 1]] {
                let normal = cross(sub(c[b], c[a]), sub(c[d], c[b]));
                assert_eq!(
                    normal,
                    expected_normal(face),
                    "face {face:?}, triangle {a},{b},{d}"
                );
            }
        }
    }

    #[test]
    fn corners_lie_on_the_correct_plane() {
        for face in Face::ALL {
            let n = expected_normal(face);
            let axis = n.iter().position(|v| *v != 0.0).unwrap();
            let plane = if n[axis] > 0.0 { 1.0 } else { 0.0 };
            for corner in face.corners() {
                assert_eq!(corner[axis], plane, "face {face:?}");
            }
        }
    }

    #[test]
    fn normal_offset_matches_face_normal() {
        for face in Face::ALL {
            let o = face.normal_offset();
            let n = expected_normal(face);
            for i in 0..3 {
                assert_eq!(o[i] as f32, n[i], "face {face:?}");
            }
        }
    }

    #[test]
    fn uvs_are_upright_and_unmirrored_seen_from_outside() {
        for face in Face::ALL {
            let (right, up) = view_axes(face);
            let c = face.corners();
            let uv = face.uvs();
            for i in 0..4 {
                for j in 0..4 {
                    let d = sub(c[j], c[i]);
                    // Moving right across the face must move right in u.
                    assert_eq!(uv[j][0] - uv[i][0], dot(d, right), "face {face:?} u");
                    // Moving up must move UP the image, which means v DECREASES.
                    assert_eq!(uv[j][1] - uv[i][1], -dot(d, up), "face {face:?} v");
                }
            }
        }
    }

    // CHANGED: new `false` argument and a 4-argument closure.
    #[test]
    fn push_face_passes_each_corners_uv_to_the_vertex_builder() {
        for face in Face::ALL {
            let mut seen = Vec::new();
            let mut mesh = MeshData::default();
            mesh.push_face(face, [0.0; 3], false, |position, _face, uv, _corner| {
                seen.push(uv);
                Vertex {
                    position,
                    ..bytemuck::Zeroable::zeroed()
                }
            });
            assert_eq!(seen, face.uvs().to_vec(), "face {face:?}");
        }
    }

    // NEW: the closure is called once per corner, in order 0..4, whichever way
    // the quad is split. The mesher relies on this to pick ao[corner].
    #[test]
    fn push_face_passes_corner_indices_in_order() {
        for flip in [false, true] {
            let mut seen = Vec::new();
            let mut mesh = MeshData::default();
            mesh.push_face(
                Face::PosY,
                [0.0; 3],
                flip,
                |position, _face, _uv, corner| {
                    seen.push(corner);
                    Vertex {
                        position,
                        ..bytemuck::Zeroable::zeroed()
                    }
                },
            );
            assert_eq!(seen, vec![0, 1, 2, 3], "flip {flip}");
        }
    }

    // CHANGED: new `false` argument.
    #[test]
    fn indices_are_offset_by_vertices_already_pushed() {
        let mut mesh = MeshData::default();
        mesh.push_face(Face::PosX, [0.0; 3], false, vertex);
        mesh.push_face(Face::NegX, [0.0; 3], false, vertex);
        assert_eq!(mesh.vertices.len(), 8);
        assert_eq!(mesh.indices, vec![0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4]);
    }

    // NEW: flipping changes only the index pattern, and the offset still applies.
    #[test]
    fn flipped_face_uses_the_other_diagonal() {
        let mut mesh = MeshData::default();
        mesh.push_face(Face::PosX, [0.0; 3], true, vertex);
        mesh.push_face(Face::NegX, [0.0; 3], true, vertex);
        assert_eq!(mesh.vertices.len(), 8);
        assert_eq!(mesh.indices, vec![1, 2, 3, 3, 0, 1, 5, 6, 7, 7, 4, 5]);
    }

    // CHANGED: new `false` argument.
    #[test]
    fn offset_translates_every_corner() {
        let mut mesh = MeshData::default();
        mesh.push_face(Face::PosZ, [2.0, 3.0, 4.0], false, vertex);
        for (v, c) in mesh.vertices.iter().zip(Face::PosZ.corners()) {
            assert_eq!(v.position, [c[0] + 2.0, c[1] + 3.0, c[2] + 4.0]);
        }
    }
}
