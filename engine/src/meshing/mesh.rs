use crate::render::vertex::Vertex;

/// The raw geometry of one mesh, ready to upload to the GPU: four vertices per quad.
///
/// There are no indices: every quad is cut into the same two triangles (corners 0, 1,
/// 2 and 2, 3, 0, see [`QUAD_INDICES`]), so the renderer draws every mesh with one
/// shared index buffer instead of keeping one per chunk.
#[derive(Default)]
pub struct MeshData {
    /// Every vertex in the mesh, four per quad, in quad order.
    pub vertices: Vec<Vertex>,
}

/// How every quad is cut into two triangles, as positions among its four vertices:
/// along the diagonal from vertex 0 to vertex 2. Both wind the same way as the quad.
pub const QUAD_INDICES: [u32; 6] = [0, 1, 2, 2, 3, 0];

/// The shared index buffer's contents for `quads` quads: [`QUAD_INDICES`] for each,
/// offset by four vertices per quad.
pub fn quad_indices(quads: u32) -> Vec<u32> {
    (0..quads)
        .flat_map(|q| QUAD_INDICES.map(|i| 4 * q + i))
        .collect()
}

/// A chunk's geometry, split by how it's drawn.
///
/// Opaque and cutout faces go in the main pass with depth writes; translucent faces
/// (water) go in a second, blended pass after it. So each chunk keeps them apart.
#[derive(Default)]
pub struct ChunkMesh {
    /// Solid and cutout geometry: drawn first, in any order.
    pub opaque: MeshData,
    /// Translucent geometry: drawn after everything opaque, far chunks first.
    pub translucent: MeshData,
}

impl MeshData {
    /// How many quads there are: a quarter of the vertices.
    pub fn quad_count(&self) -> u32 {
        (self.vertices.len() / 4) as u32
    }
}

impl ChunkMesh {
    /// Whether there's nothing to draw at all.
    pub fn is_empty(&self) -> bool {
        self.opaque.vertices.is_empty() && self.translucent.vertices.is_empty()
    }
}

/// One of the six faces of a block, named by the direction it faces.
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// Adds one quad to the mesh: four vertices and two triangles.
    ///
    /// The vertices come from a callback, so this function knows nothing about
    /// materials or light: it only places the corners and joins them up. The corners
    /// should go counter-clockwise as seen from the side that's meant to be visible:
    /// the other side is culled.
    ///
    /// * `corners`: The four corners, inside a unit block (before `offset`).
    /// * `uvs`: Their texture coordinates, in the same order.
    /// * `offset`: The block's position, which is added to each corner.
    /// * `flip_diagonal`: Which way to cut the square into two triangles. `false`
    ///   cuts along corners 0 to 2, and `true` along corners 1 to 3. Ambient
    ///   occlusion picks the cut that keeps its gradient smooth (see
    ///   `ao::should_flip`). Every quad is cut along its vertices 0 to 2, so a flipped
    ///   quad stores its corners starting from corner 1: 1, 2, 3, 0.
    /// * `make_vertex`: Builds a vertex. Called once per corner, in order, with the
    ///   corner's position (offset already added), its texture coordinates, and its
    ///   index from 0 to 3 (in the corners' order, whichever order they're stored in).
    pub fn push_quad(
        &mut self,
        corners: [[f32; 3]; 4],
        uvs: [[f32; 2]; 4],
        offset: [f32; 3],
        flip_diagonal: bool,
        mut make_vertex: impl FnMut([f32; 3], [f32; 2], usize) -> Vertex,
    ) {
        // The shared cut runs from the first stored vertex to the third. Starting from
        // corner 1 instead of 0 moves it to the other diagonal, corners 1 to 3, with
        // the same winding: the triangles are 1, 2, 3 and 3, 0, 1.
        let order: [usize; 4] = if flip_diagonal {
            [1, 2, 3, 0]
        } else {
            [0, 1, 2, 3]
        };
        for corner in order {
            let [x, y, z] = corners[corner];
            let pos = [x + offset[0], y + offset[1], z + offset[2]];
            self.vertices.push(make_vertex(pos, uvs[corner], corner));
        }
    }

    /// Adds one block face to the mesh: [`MeshData::push_quad`] with the face's own
    /// corners and texture coordinates.
    ///
    /// * `face`: Which face of the block to add.
    /// * `offset`: The block's position, which is added to each corner.
    /// * `flip_diagonal`: Which way to cut the square into two triangles (see
    ///   [`MeshData::push_quad`]).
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
        self.push_quad(
            face.corners(),
            face.uvs(),
            offset,
            flip_diagonal,
            |pos, uv, corner| make_vertex(pos, face, uv, corner),
        );
    }
}
#[cfg(test)]
mod quad_tests {
    use super::*;

    /// The triangles of the one quad in `mesh`, as the corners each vertex came from.
    fn triangles(flip: bool) -> Vec<[usize; 3]> {
        let mut mesh = MeshData::default();
        let mut stored = Vec::new();
        mesh.push_face(Face::PosY, [0.0; 3], flip, |_, _, _, corner| {
            stored.push(corner);
            Vertex::default()
        });
        let indices = quad_indices(mesh.quad_count());
        indices
            .chunks(3)
            .map(|t| [t[0], t[1], t[2]].map(|i| stored[i as usize]))
            .collect()
    }

    #[test]
    fn the_cut_follows_the_flip() {
        assert_eq!(
            triangles(false),
            vec![[0, 1, 2], [2, 3, 0]],
            "along corners 0 to 2"
        );
        assert_eq!(
            triangles(true),
            vec![[1, 2, 3], [3, 0, 1]],
            "along corners 1 to 3"
        );
    }

    #[test]
    fn shared_indices_step_four_vertices_a_quad() {
        assert_eq!(quad_indices(2), vec![0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4]);
        assert!(quad_indices(0).is_empty());
    }
}
