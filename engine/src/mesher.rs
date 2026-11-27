//! Turns voxel data into mesh data. Depends on chunk and mesh, never the reverse.

use crate::{
    ao::{ao_offsets, should_flip, vertex_ao},
    chunk::{BlockId, CHUNK_X, CHUNK_Y, CHUNK_Z},
    light::smooth_level,
    mesh::{Face, MeshData},
    mesh_input::MeshInput,
    vertex::Vertex,
};

/// The lighting at one corner of one block face: what the vertex builder is given
/// to turn into a vertex.
///
/// Block light and sky light are kept separate so the shader can combine them (and
/// scale the sky with the time of day). Both are fractional because they're
/// smoothed across the corner's neighbouring cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerLight {
    /// Ambient occlusion: how enclosed the corner is, from 0 (darkest) to 3 (open).
    pub ao: u8,
    /// Smoothed block light, in levels from 0 to 15.
    pub block: f32,
    /// Smoothed sky light, in levels from 0 to 15.
    pub sky: f32,
}

/// Builds the mesh for one chunk.
///
/// Visits every non-air block and emits each face that isn't hidden, meaning a face
/// whose neighbour is opaque is skipped. For each face it works out ambient
/// occlusion and smoothed light at all four corners, from the blocks and light around
/// it. The faces are added in [`Face::ALL`] order, and each face's corners follow the
/// order of `Face::corners`.
///
/// Only reads `input`, never the world, so it can run on a worker thread. It looks at
/// most one cell beyond the chunk, which is what the border in `MeshInput` is for.
///
/// * `input`: A copy of the chunk and the one-cell border around it.
/// * `make_vertex`: Builds a vertex. Called once per corner of each visible face,
///   with the corner's position inside the chunk, the face, the corner's texture
///   coordinates, the block the face belongs to, and the corner's lighting. Passing
///   it in keeps this function free of materials and of the GPU vertex format.
///
/// Returns the mesh. It's empty if the chunk has no visible faces.
pub fn build_chunk_mesh(
    input: &MeshInput,
    mut make_vertex: impl FnMut([f32; 3], Face, [f32; 2], BlockId, CornerLight) -> Vertex,
) -> MeshData {
    let mut mesh = MeshData::default();

    for z in 0..CHUNK_Z {
        for y in 0..CHUNK_Y {
            for x in 0..CHUNK_X {
                let (xi, yi, zi) = (x as isize, y as isize, z as isize);

                let block = input.block(xi, yi, zi);
                if block == BlockId::Air {
                    continue;
                }

                let offset = [x as f32, y as f32, z as f32];

                for face in Face::ALL {
                    let [dx, dy, dz] = face.normal_offset();
                    if input.block(xi + dx, yi + dy, zi + dz).is_opaque() {
                        continue; // hidden face
                    }

                    // One AO value per corner, in Face::corners() order.
                    let offsets = ao_offsets(face);
                    let solid = |[ox, oy, oz]: [isize; 3]| {
                        input.block(xi + ox, yi + oy, zi + oz).is_opaque()
                    };
                    let ao: [u8; 4] = std::array::from_fn(|corner| {
                        let [side1, side2, diagonal] = offsets[corner];
                        vertex_ao(solid(side1), solid(side2), solid(diagonal))
                    });

                    // One smoothed light value per corner, same order as `ao`, for
                    // whichever channel `read` looks up. The front cell is the air in
                    // front of the face; the cells around each corner are None if
                    // opaque, so they're left out of the average.
                    let smoothed = |read: fn(&MeshInput, isize, isize, isize) -> u8| -> [f32; 4] {
                        let front = read(input, xi + dx, yi + dy, zi + dz);
                        let cell = |[ox, oy, oz]: [isize; 3]| {
                            let (cx, cy, cz) = (xi + ox, yi + oy, zi + oz);
                            if input.block(cx, cy, cz).is_opaque() {
                                None
                            } else {
                                Some(read(input, cx, cy, cz))
                            }
                        };
                        std::array::from_fn(|corner| {
                            let [side1, side2, diagonal] = offsets[corner];
                            smooth_level(front, cell(side1), cell(side2), cell(diagonal))
                        })
                    };
                    let block_light = smoothed(MeshInput::light);
                    let sky_light = smoothed(MeshInput::sky);

                    mesh.push_face(face, offset, should_flip(ao), |position, f, uv, corner| {
                        let light = CornerLight {
                            ao: ao[corner],
                            block: block_light[corner],
                            sky: sky_light[corner],
                        };
                        make_vertex(position, f, uv, block, light)
                    });
                }
            }
        }
    }

    mesh
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::Chunk;

    /// Faces on the outside of a completely solid chunk: two of each side.
    const SHELL: usize = 2 * (CHUNK_X * CHUNK_Y + CHUNK_Y * CHUNK_Z + CHUNK_X * CHUNK_Z);

    /// Only `position` is set; other Vertex fields are zeroed, so this keeps
    /// compiling however Vertex changes.
    fn vertex(position: [f32; 3]) -> Vertex {
        Vertex {
            position,
            ..bytemuck::Zeroable::zeroed()
        }
    }

    /// Meshes `input`, showing every corner to `look`. Returns the mesh, and whatever
    /// `look` kept, in the order the corners were built.
    fn mesh_with<T>(
        input: &MeshInput,
        mut look: impl FnMut([f32; 3], Face, BlockId, CornerLight) -> Option<T>,
    ) -> (MeshData, Vec<T>) {
        let mut kept = Vec::new();
        let mesh = build_chunk_mesh(input, |position, face, _uv, block, light| {
            kept.extend(look(position, face, block, light));
            vertex(position)
        });
        (mesh, kept)
    }

    fn mesh(input: &MeshInput) -> MeshData {
        mesh_with(input, |_, _, _, _| None::<()>).0
    }

    /// `pick` applied to each corner of the top face of the block at `[x, y, z]`, in
    /// corner order. Panics unless there are exactly four, which also catches another
    /// block's face sharing the spot.
    fn top_face<T>(
        input: &MeshInput,
        [x, y, z]: [usize; 3],
        pick: impl Fn([f32; 3], CornerLight) -> T,
    ) -> Vec<T> {
        let (x, y, z) = (x as f32, y as f32, z as f32);
        let (_, corners) = mesh_with(input, |p, face, _, light| {
            let on_top = matches!(face, Face::PosY)
                && p[1] == y + 1.0
                && (x..=x + 1.0).contains(&p[0])
                && (z..=z + 1.0).contains(&p[2]);
            on_top.then(|| pick(p, light))
        });
        assert_eq!(corners.len(), 4, "expected one top face");
        corners
    }

    /// A MeshInput holding just this chunk: border cells are air and dark.
    fn input_from(chunk: &Chunk) -> MeshInput {
        let mut i = MeshInput::new();
        for z in 0..CHUNK_Z {
            for y in 0..CHUNK_Y {
                for x in 0..CHUNK_X {
                    let block = chunk.get(x, y, z).unwrap();
                    i.set(x as isize, y as isize, z as isize, block, 0);
                }
            }
        }
        i
    }

    /// The chunk with a single stone block at (5, 5, 5), as a MeshInput.
    fn lone_block() -> MeshInput {
        let mut chunk = Chunk::new();
        chunk.set(5, 5, 5, BlockId::Stone);
        input_from(&chunk)
    }

    /// Each face is 4 vertices and 6 indices.
    fn assert_face_count(mesh: &MeshData, faces: usize) {
        assert_eq!(mesh.vertices.len(), faces * 4, "vertices");
        assert_eq!(mesh.indices.len(), faces * 6, "indices");
    }

    // ---- which faces are drawn ----

    #[test]
    fn empty_chunk_has_no_faces() {
        assert_face_count(&mesh(&input_from(&Chunk::new())), 0);
    }

    #[test]
    fn single_block_has_six_faces() {
        assert_face_count(&mesh(&lone_block()), 6);
    }

    #[test]
    fn adjacent_blocks_hide_their_shared_face() {
        let mut chunk = Chunk::new();
        chunk.set(5, 5, 5, BlockId::Stone);
        chunk.set(6, 5, 5, BlockId::Stone);
        // 12 faces minus the two touching ones.
        assert_face_count(&mesh(&input_from(&chunk)), 10);
    }

    #[test]
    fn solid_chunk_only_draws_its_outer_shell() {
        // Fails if boundary faces get skipped, or interior ones drawn.
        assert_face_count(&mesh(&input_from(&Chunk::filled(BlockId::Stone))), SHELL);
    }

    #[test]
    fn a_solid_neighbour_hides_the_border_faces_facing_it() {
        let mut i = input_from(&Chunk::filled(BlockId::Stone));
        for z in 0..CHUNK_Z as isize {
            for y in 0..CHUNK_Y as isize {
                i.set(CHUNK_X as isize, y, z, BlockId::Stone, 0); // the whole +x neighbour face
            }
        }
        assert_face_count(&mesh(&i), SHELL - CHUNK_Y * CHUNK_Z);
    }

    #[test]
    fn corners_are_in_chunk_local_block_coordinates() {
        let (x, y, z) = (CHUNK_X - 1, CHUNK_Y - 1, CHUNK_Z - 1);
        let mut chunk = Chunk::new();
        chunk.set(x, y, z, BlockId::Stone);
        let (_, positions) = mesh_with(&input_from(&chunk), |p, _, _, _| Some(p));
        assert_eq!(positions.len(), 24);
        for p in positions {
            assert!((x as f32..=x as f32 + 1.0).contains(&p[0]), "{p:?}");
            assert!((y as f32..=y as f32 + 1.0).contains(&p[1]), "{p:?}");
            assert!((z as f32..=z as f32 + 1.0).contains(&p[2]), "{p:?}");
        }
    }

    #[test]
    fn the_vertex_builder_is_told_which_block_each_face_belongs_to() {
        let mut chunk = Chunk::new();
        chunk.set(2, 2, 2, BlockId::Stone);
        chunk.set(10, 10, 10, BlockId::Dirt);
        let (_, seen) = mesh_with(&input_from(&chunk), |_, _, block, _| Some(block));

        // Two isolated blocks: 6 faces x 4 vertices each.
        assert_eq!(seen.len(), 48);
        assert_eq!(seen.iter().filter(|b| **b == BlockId::Stone).count(), 24);
        assert_eq!(seen.iter().filter(|b| **b == BlockId::Dirt).count(), 24);
    }

    // ---- ambient occlusion ----

    #[test]
    fn an_isolated_block_has_no_occlusion_and_the_default_diagonal() {
        let (mesh, aos) = mesh_with(&lone_block(), |_, _, _, light| Some(light.ao));
        assert!(aos.iter().all(|&ao| ao == 3), "{aos:?}");
        for (face, tri) in mesh.indices.chunks(6).enumerate() {
            let base = 4 * face as u32;
            assert_eq!(tri, [0, 1, 2, 2, 3, 0].map(|i| base + i), "face {face}");
        }
    }

    #[test]
    fn a_wall_beside_the_top_face_darkens_only_the_corners_next_to_it() {
        let mut chunk = Chunk::new();
        chunk.set(5, 5, 5, BlockId::Stone);
        chunk.set(6, 6, 5, BlockId::Stone); // up and over: touches the top face's +x edge

        for (x, ao) in top_face(&input_from(&chunk), [5, 5, 5], |p, l| (p[0], l.ao)) {
            assert_eq!(ao, if x == 6.0 { 2 } else { 3 }, "corner at x = {x}");
        }
    }

    #[test]
    fn ao_sees_across_the_chunk_border() {
        let edge = CHUNK_X - 1;
        let mut chunk = Chunk::new();
        chunk.set(edge, 5, 5, BlockId::Stone);
        let mut i = input_from(&chunk);
        i.set(CHUNK_X as isize, 6, 5, BlockId::Stone, 0); // wall in the next chunk, up and over

        for (x, ao) in top_face(&i, [edge, 5, 5], |p, l| (p[0], l.ao)) {
            assert_eq!(
                ao,
                if x == CHUNK_X as f32 { 2 } else { 3 },
                "corner at x = {x}"
            );
        }
    }

    #[test]
    fn the_diagonal_follows_the_occlusion() {
        // One block diagonally above the top face's +x +z corner (corner 1) darkens
        // only that corner, which makes the quad split along the other diagonal.
        let mut chunk = Chunk::new();
        chunk.set(5, 5, 5, BlockId::Stone);
        chunk.set(6, 6, 6, BlockId::Stone);
        let input = input_from(&chunk);

        let ao: Vec<u8> = top_face(&input, [5, 5, 5], |_, l| l.ao);
        assert_eq!(ao, [3, 2, 3, 3]);
        assert!(
            should_flip([3, 2, 3, 3]),
            "this test assumes this pattern flips"
        );

        // (5,5,5) is meshed first; its faces go PosX, NegX, PosY, so the top is quad 2.
        let mesh = mesh(&input);
        assert_eq!(&mesh.indices[12..18], [1, 2, 3, 3, 0, 1].map(|i| 8 + i));
    }

    // ---- block light ----

    /// Sets every cell in the 3x3x3 box around (5, 5, 5), except the block itself.
    fn light_around(i: &mut MeshInput, block: u8, sky: u8) {
        for z in 4..=6 {
            for y in 4..=6 {
                for x in 4..=6 {
                    if (x, y, z) != (5, 5, 5) {
                        i.set(x, y, z, BlockId::Air, block);
                        i.set_sky(x, y, z, sky);
                    }
                }
            }
        }
    }

    #[test]
    fn uniform_light_gives_every_corner_that_level() {
        let mut i = lone_block();
        light_around(&mut i, 9, 0);
        let (_, lights) = mesh_with(&i, |_, _, _, light| Some(light));
        assert_eq!(lights.len(), 24);
        assert!(
            lights.iter().all(|l| l.block == 9.0 && l.sky == 0.0),
            "{lights:?}"
        );
    }

    #[test]
    fn light_varies_smoothly_across_a_face() {
        let mut i = lone_block();
        // The layer above the block: light depends on x only: 4, 8, 12 at x = 4, 5, 6.
        for z in 4..=6 {
            for (x, level) in [(4, 4), (5, 8), (6, 12)] {
                i.set(x, 6, z, BlockId::Air, level);
            }
        }
        // x = 6 corners average cells at x = 5 and 6 (8, 12); x = 5 corners average 4 and 8.
        for (x, level) in top_face(&i, [5, 5, 5], |p, l| (p[0], l.block)) {
            assert_eq!(
                level,
                if x == 6.0 { 10.0 } else { 6.0 },
                "corner at x = {x}"
            );
        }
    }

    #[test]
    fn an_opaque_neighbour_does_not_drag_the_corners_beside_it_dark() {
        let mut i = lone_block();
        for z in 4..=6 {
            for x in 4..=6 {
                i.set(x, 6, z, BlockId::Air, 10);
            }
        }
        i.set(6, 6, 5, BlockId::Stone, 0); // opaque cell in the layer above, beside the top face

        // The stone is skipped, not averaged in as 0, so the whole face stays at 10.
        let levels = top_face(&i, [5, 5, 5], |_, l| l.block);
        assert!(levels.iter().all(|&l| l == 10.0), "{levels:?}");
    }

    // ---- sky light ----

    #[test]
    fn uniform_sky_light_gives_every_corner_that_level() {
        let mut i = lone_block();
        light_around(&mut i, 0, 12);
        let (_, lights) = mesh_with(&i, |_, _, _, light| Some(light));
        assert_eq!(lights.len(), 24);
        // Sky doesn't leak into the block channel.
        assert!(
            lights.iter().all(|l| l.sky == 12.0 && l.block == 0.0),
            "{lights:?}"
        );
    }

    #[test]
    fn sky_and_block_light_are_smoothed_independently() {
        let mut i = lone_block();
        light_around(&mut i, 4, 14);
        let corners = top_face(&i, [5, 5, 5], |_, l| (l.block, l.sky));
        assert!(
            corners.iter().all(|&(b, s)| b == 4.0 && s == 14.0),
            "{corners:?}"
        );
    }

    #[test]
    fn sky_light_varies_smoothly_across_a_face() {
        let mut i = lone_block();
        // Sky depends on x only: 4, 8, 12 at x = 4, 5, 6. Block light stays 0.
        for z in 4..=6 {
            for (x, level) in [(4, 4), (5, 8), (6, 12)] {
                i.set_sky(x, 6, z, level);
            }
        }
        for (x, level) in top_face(&i, [5, 5, 5], |p, l| (p[0], l.sky)) {
            assert_eq!(
                level,
                if x == 6.0 { 10.0 } else { 6.0 },
                "corner at x = {x}"
            );
        }
    }

    #[test]
    fn an_opaque_neighbour_does_not_drag_sky_light_dark_either() {
        let mut i = lone_block();
        for z in 4..=6 {
            for x in 4..=6 {
                i.set_sky(x, 6, z, 15);
            }
        }
        i.set(6, 6, 5, BlockId::Stone, 0); // opaque cell above, beside the top face
        i.set_sky(6, 6, 5, 0);

        let levels = top_face(&i, [5, 5, 5], |_, l| l.sky);
        assert!(levels.iter().all(|&l| l == 15.0), "{levels:?}");
    }
}
