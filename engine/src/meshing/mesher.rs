//! Turns voxel data into mesh data. Depends on chunk and mesh, never the reverse.

use worldgen::{fill::MIN_Y, plants::Plant, trees::forest::temperature_at};

use crate::{
    meshing::ao::{ao_offsets, should_flip, vertex_ao},
    blocks::appearance::Part,
    world::calendar::TIME_OF_YEAR,
    world::chunk::{BlockId, CHUNK_X, CHUNK_Y, CHUNK_Z, Cuboid, Model, RenderLayer},
    world::light::smooth_level,
    meshing::mesh::{ChunkMesh, Face, MeshData},
    meshing::mesh_input::MeshInput,
    blocks::plants::{self, Stage},
    render::vertex::Vertex,
};

/// How high the top layer of water reaches in its cell: 14/16 of a block, as in
/// Minecraft. Ground level with the water then still stands visibly above it.
pub const WATER_SURFACE: f32 = 14.0 / 16.0;

/// The two diagonal quads of a cross model, corners counter-clockwise from the bottom
/// left, inside a unit block. Each is drawn from both sides.
const CROSS_QUADS: [[[f32; 3]; 4]; 2] = [
    [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 1.0, 0.0],
    ],
    [
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 1.0, 1.0],
        [1.0, 1.0, 0.0],
    ],
];

/// Texture coordinates for a quad whose corners go bottom left, bottom right, top
/// right, top left (the same as `Face::uvs`).
const QUAD_UVS: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];

/// The face a cross's vertices are tagged with. The shader shades faces by direction;
/// plants shouldn't be darkened like a cube's sides, and the top is drawn at full
/// brightness.
const CROSS_FACE: Face = Face::PosY;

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

/// Whether the cell is the top layer of a body of water: water with no water above it.
/// Only that layer is drawn lower than a full block.
///
/// * `input`: The chunk and its border.
/// * `x`, `y`, `z`: The cell, in the chunk's local coordinates (the border included).
fn is_water_surface(input: &MeshInput, x: isize, y: isize, z: isize) -> bool {
    input.block(x, y, z) == BlockId::Water && input.block(x, y + 1, z) != BlockId::Water
}

/// Whether a block's face is hidden by the cell in front of it.
///
/// The neighbour decides ([`BlockId::hides_face_of`]), with two exceptions:
/// - The top layer of water stops short of the top of its cell, so a face beside or
///   above it would leave a gap over the waterline. Those faces are drawn. A face
///   *under* surface water (`PosY`) is still hidden, since the water covers it
///   completely.
/// - Leaves are cutout, so they hide nothing, and a canopy would mesh every face
///   between every two leaves: most of its faces, all but invisible. A leaf face is
///   hidden by the leaf in front of it if there's another leaf (or something opaque)
///   behind *that* one too ([`buried_leaf_face`]). So the outer layer of a canopy still
///   shows the leaves behind it through its holes, but faces deeper in aren't drawn.
///
/// * `input`: The chunk and its border.
/// * `block`: The block the face belongs to.
/// * `face`: Which face.
/// * `x`, `y`, `z`: The block's cell.
fn face_hidden(
    input: &MeshInput,
    block: BlockId,
    face: Face,
    x: isize,
    y: isize,
    z: isize,
) -> bool {
    let [dx, dy, dz] = face.normal_offset();
    let (nx, ny, nz) = (x + dx, y + dy, z + dz);
    if buried_leaf_face(input, block, [dx, dy, dz], (nx, ny, nz)) {
        return true;
    }
    if !input.block(nx, ny, nz).hides_face_of(block) {
        return false;
    }
    let shows_above_water =
        block != BlockId::Water && face != Face::PosY && is_water_surface(input, nx, ny, nz);
    !shows_above_water
}

/// Whether a leaf's face is deep inside a canopy: the cell in front of it is leaves, and
/// so is the cell beyond that (or it's opaque). Seen from outside, it's behind at least
/// two leaves, so it isn't drawn.
///
/// The cell beyond can be two cells out, past the input's border: there, the face is
/// drawn, to be safe.
///
/// * `block`: The block whose face it is.
/// * `[dx, dy, dz]`: Which way the face points.
/// * `(nx, ny, nz)`: The cell in front of it.
fn buried_leaf_face(
    input: &MeshInput,
    block: BlockId,
    [dx, dy, dz]: [isize; 3],
    (nx, ny, nz): (isize, isize, isize),
) -> bool {
    if !block.is_leaves() || !input.block(nx, ny, nz).is_leaves() {
        return false;
    }
    let (bx, by, bz) = (nx + dx, ny + dy, nz + dz);
    let inside = (-1..=CHUNK_X as isize).contains(&bx)
        && (-1..=CHUNK_Y as isize).contains(&by)
        && (-1..=CHUNK_Z as isize).contains(&bz);
    inside && {
        let beyond = input.block(bx, by, bz);
        beyond.is_leaves() || beyond.is_opaque()
    }
}

/// Adds a cross model: two diagonal quads, each from both sides (four quads in all).
///
/// A plant fills its own cell, which isn't opaque, so it's lit by that cell's light,
/// the same at every corner, with no ambient occlusion.
///
/// * `mesh`: The mesh to add to.
/// * `input`: The chunk and its border.
/// * `block`: The plant.
/// * `x`, `y`, `z`: Its cell.
/// * `make_vertex`: The vertex builder, as for [`build_chunk_mesh`].
fn push_cross(
    mesh: &mut MeshData,
    input: &MeshInput,
    block: BlockId,
    (x, y, z): (isize, isize, isize),
    make_vertex: &mut impl FnMut([f32; 3], Face, [f32; 2], Part, CornerLight) -> Vertex,
) {
    let light = CornerLight {
        ao: 3,
        block: input.light(x, y, z) as f32,
        sky: input.sky(x, y, z) as f32,
    };
    let offset = nudged(input, block, (x, y, z));
    for quad in CROSS_QUADS {
        // The back of the quad: the same corners in the other winding (swap each pair),
        // with the texture coordinates swapped to match, so it looks the same from behind.
        let back = [quad[1], quad[0], quad[3], quad[2]];
        let back_uvs = [QUAD_UVS[1], QUAD_UVS[0], QUAD_UVS[3], QUAD_UVS[2]];
        for (corners, uvs) in [(quad, QUAD_UVS), (back, back_uvs)] {
            mesh.push_quad(corners, uvs, offset, false, |position, uv, _| {
                make_vertex(position, CROSS_FACE, uv, block.into(), light)
            });
        }
    }
}

/// How far a block that's nudged off its cell's centre ([`BlockId::offset_xz`]) is
/// moved on x and z: each up to a quarter of a block either way, in 16 steps, picked by
/// hashing its column (as Minecraft's `OffsetType.XZ` does, which leaves y out so both
/// halves of a tall plant move together), so it's the same every time.
///
/// * `x`, `z`: The column, in world coordinates.
fn xz_nudge(x: i32, z: i32) -> [f32; 2] {
    let h = plants::column_hash(x, z, NUDGE_SALT);
    let step = |bits: u32| ((bits & 15) as f32 / 15.0 - 0.5) * 0.5;
    [step(h), step(h >> 8)]
}

/// Salts for [`plants::column_hash`], one per use, so they don't line up.
const NUDGE_SALT: u32 = 1;
const TURN_SALT: u32 = 2;
const STAGE_SALT: u32 = 3;
const VARIANT_SALT: u32 = 4;

/// Where a block's model is drawn from: its cell's corner, nudged by [`xz_nudge`] if
/// it's one that's nudged.
fn nudged(input: &MeshInput, block: BlockId, (x, y, z): (isize, isize, isize)) -> [f32; 3] {
    let offset = [x as f32, y as f32, z as f32];
    if !block.offset_xz() {
        return offset;
    }
    let [wx, _, wz] = input.world_pos(x, y, z);
    let [dx, dz] = xz_nudge(wx, wz);
    [offset[0] + dx, offset[1], offset[2] + dz]
}

/// The texture coordinates of a point on a face, from its position in the block (0 to
/// 1 on each axis): the two axes across the face, oriented so a full face gets exactly
/// [`Face::uvs`]. A box's face then shows the part of the texture it covers, as
/// Minecraft does for its block models, instead of the whole texture squashed onto it.
fn box_uv(face: Face, [x, y, z]: [f32; 3]) -> [f32; 2] {
    match face {
        Face::PosX => [1.0 - z, 1.0 - y],
        Face::NegX => [z, 1.0 - y],
        Face::PosZ => [x, 1.0 - y],
        Face::NegZ => [1.0 - x, 1.0 - y],
        Face::PosY => [x, z],
        Face::NegY => [x, 1.0 - z],
    }
}

/// Whether a box's face is hidden: only if it lies on the edge of the block, and the
/// neighbour that way is opaque. A face inside the block is always drawn.
///
/// * `from`, `to`: The box's corners, in blocks (0 to 1).
fn box_face_hidden(
    input: &MeshInput,
    face: Face,
    from: [f32; 3],
    to: [f32; 3],
    (x, y, z): (isize, isize, isize),
) -> bool {
    // (A turned box never lies flat on an edge: `push_boxes` doesn't ask.)
    let on_edge = match face {
        Face::PosX => to[0] == 1.0,
        Face::NegX => from[0] == 0.0,
        Face::PosY => to[1] == 1.0,
        Face::NegY => from[1] == 0.0,
        Face::PosZ => to[2] == 1.0,
        Face::NegZ => from[2] == 0.0,
    };
    let [dx, dy, dz] = face.normal_offset();
    on_edge && input.block(x + dx, y + dy, z + dz).is_opaque()
}

/// A box's six faces, each with its corners (inside a unit block) and texture
/// coordinates, in [`Face::ALL`] order. Each face is a full face's corners squeezed onto
/// the box: every coordinate that's 0 becomes the box's `from` and every 1 its `to`.
///
/// * `cuboid`: The box, in sixteenths.
fn box_faces(cuboid: &Cuboid) -> [(Face, [[f32; 3]; 4], [[f32; 2]; 4]); 6] {
    let from = cuboid.from.map(|v| v / 16.0);
    let to = cuboid.to.map(|v| v / 16.0);
    Face::ALL.map(|face| {
        let corners = face.corners().map(|corner| {
            std::array::from_fn(|axis| {
                if corner[axis] == 0.0 {
                    from[axis]
                } else {
                    to[axis]
                }
            })
        });
        (face, corners, corners.map(|corner| box_uv(face, corner)))
    })
}

/// How many quarter-turns a block that turns randomly ([`BlockId::turns_randomly`])
/// gets in this cell: 0 to 3, the same every time the chunk is meshed.
///
/// * `world`: The cell, in world coordinates.
fn quarter_turns([x, y, z]: [i32; 3]) -> u8 {
    (plants::column_hash(x, z ^ y.wrapping_mul(0x01F3_5A27), TURN_SALT) >> 30) as u8
}

/// Adds a plant's model ([`crate::blocks::plants`]): the quads of the model it shows at its
/// position and the time of year, from its cell's corner (nudged, for most plants).
///
/// Which of its models (if it has several) is picked by hashing its column; which
/// stage it's at, by the time of year, its column's climate, and another hash. Like a
/// cross it's lit by its own cell, with no ambient occlusion; faces the model marks as
/// unshaded are drawn at full brightness. Nothing hides its faces.
///
/// * `mesh`: The mesh to add to.
/// * `input`: The chunk and its border.
/// * `plant`: The plant.
/// * `x`, `y`, `z`: Its cell.
/// * `make_vertex`: The vertex builder, as for [`build_chunk_mesh`].
fn push_plant(
    mesh: &mut MeshData,
    input: &MeshInput,
    plant: Plant,
    (x, y, z): (isize, isize, isize),
    make_vertex: &mut impl FnMut([f32; 3], Face, [f32; 2], Part, CornerLight) -> Vertex,
) {
    let block = BlockId::Plant(plant);
    let light = CornerLight {
        ao: 3,
        block: input.light(x, y, z) as f32,
        sky: input.sky(x, y, z) as f32,
    };
    let offset = nudged(input, block, (x, y, z));
    for quad in plant_quads(input, plant, (x, y, z)) {
        let part = Part {
            block,
            texture: quad.texture,
            tinted: quad.tinted,
        };
        mesh.push_quad(quad.corners, quad.uvs, offset, false, |position, uv, _| {
            make_vertex(position, quad.face, uv, part, light)
        });
    }
}

/// The quads a plant shows in a cell: its model for its stage, of the variant its
/// position picks (see [`push_plant`]).
fn plant_quads(
    input: &MeshInput,
    plant: Plant,
    (x, y, z): (isize, isize, isize),
) -> &'static [plants::PlantQuad] {
    let look = plants::look(plant);
    let [wx, wy, wz] = input.world_pos(x, y, z);
    let climate = input.climate(x, z);
    // TFC's y: world y 0 is its bottom, MIN_Y.
    let temperature = temperature_at(wy + MIN_Y, climate.temperature);
    let random = (plants::column_hash(wx, wz, STAGE_SALT) >> 8) as f32 / (1 << 24) as f32;
    let stage: Stage =
        look.lifecycle
            .stage(TIME_OF_YEAR, random, temperature, climate.rain_variance);
    look.variant(plants::column_hash(wx, wz, VARIANT_SALT))[stage as usize]
}

/// Adds a boxes model: each box's faces ([`box_faces`]), unless hidden (see
/// [`box_face_hidden`]). Blocks that turn randomly are turned first
/// ([`quarter_turns`]).
///
/// Like a plant, the block only partly
/// fills its cell, so it's lit by the cell's own light with no ambient occlusion. Its
/// faces keep their real direction, so the shader shades the sides like a cube's.
///
/// * `mesh`: The mesh to add to.
/// * `input`: The chunk and its border.
/// * `block`: The block.
/// * `boxes`: Its boxes, in sixteenths.
/// * `x`, `y`, `z`: Its cell.
/// * `make_vertex`: The vertex builder, as for [`build_chunk_mesh`].
fn push_boxes(
    mesh: &mut MeshData,
    input: &MeshInput,
    block: BlockId,
    boxes: &[Cuboid],
    (x, y, z): (isize, isize, isize),
    make_vertex: &mut impl FnMut([f32; 3], Face, [f32; 2], Part, CornerLight) -> Vertex,
) {
    let light = CornerLight {
        ao: 3,
        block: input.light(x, y, z) as f32,
        sky: input.sky(x, y, z) as f32,
    };
    let offset = [x as f32, y as f32, z as f32];
    let turns = if block.turns_randomly() {
        quarter_turns(input.world_pos(x, y, z))
    } else {
        0
    };
    for cuboid in boxes {
        let cuboid = cuboid.turned(turns);
        let (from, to) = (cuboid.from.map(|v| v / 16.0), cuboid.to.map(|v| v / 16.0));
        for (i, (face, corners, uvs)) in box_faces(&cuboid).into_iter().enumerate() {
            if cuboid.angle == 0.0 && box_face_hidden(input, face, from, to, (x, y, z)) {
                continue;
            }
            // A model's own texture rectangles, if it has them; faces it leaves out
            // aren't drawn.
            let uvs = match cuboid.faces {
                Some(faces) => match faces[i] {
                    Some(rect) => rect.corner_uvs(face.uvs()),
                    None => continue,
                },
                None => uvs,
            };
            // Turned about its origin, if it has an angle. The texture stays where it was
            // on the face: box_faces worked it out before the turn.
            let corners = corners.map(|c| cuboid.turn_point(c.map(|v| v * 16.0)).map(|v| v / 16.0));
            mesh.push_quad(corners, uvs, offset, false, |position, uv, _| {
                make_vertex(position, face, uv, block.into(), light)
            });
        }
    }
}

/// Builds the mesh for one chunk.
///
/// Visits every block that's drawn (everything but air) and emits its geometry into
/// the part of the [`ChunkMesh`] for its render layer: translucent blocks into
/// `translucent`, everything else into `opaque`. By model:
///
/// - **Cubes**: each face that isn't hidden (see [`face_hidden`]), with ambient
///   occlusion and smoothed light at all four corners, from the blocks and light
///   around it. Faces are added in [`Face::ALL`] order, and each face's corners follow
///   the order of `Face::corners`. The top layer of water is drawn [`WATER_SURFACE`]
///   high: every corner at the top of its cell is moved down.
/// - **Crosses** (plants): see [`push_cross`].
/// - **Boxes** (spikes): see [`push_boxes`].
/// - **Plants** (flowers, ferns, shrubs): see [`push_plant`].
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
/// Returns the mesh. Both parts are empty if the chunk has no visible faces.
pub fn build_chunk_mesh(
    input: &MeshInput,
    mut make_vertex: impl FnMut([f32; 3], Face, [f32; 2], Part, CornerLight) -> Vertex,
) -> ChunkMesh {
    let mut out = ChunkMesh::default();

    for z in 0..CHUNK_Z {
        for y in 0..CHUNK_Y {
            for x in 0..CHUNK_X {
                let (xi, yi, zi) = (x as isize, y as isize, z as isize);

                let block = input.block(xi, yi, zi);
                let mesh = match block.render_layer() {
                    None => continue, // air
                    Some(RenderLayer::Translucent) => &mut out.translucent,
                    Some(RenderLayer::Solid | RenderLayer::Cutout) => &mut out.opaque,
                };
                match block.model() {
                    Model::Cube => {}
                    Model::Cross => {
                        push_cross(mesh, input, block, (xi, yi, zi), &mut make_vertex);
                        continue;
                    }
                    Model::Boxes(boxes) => {
                        push_boxes(mesh, input, block, boxes, (xi, yi, zi), &mut make_vertex);
                        continue;
                    }
                    Model::Plant(plant) => {
                        push_plant(mesh, input, plant, (xi, yi, zi), &mut make_vertex);
                        continue;
                    }
                }

                let offset = [x as f32, y as f32, z as f32];
                // The height of this cell's top, for the corners that sit there.
                let top = if is_water_surface(input, xi, yi, zi) {
                    offset[1] + WATER_SURFACE
                } else {
                    offset[1] + 1.0
                };

                for face in Face::ALL {
                    if face_hidden(input, block, face, xi, yi, zi) {
                        continue;
                    }
                    let [dx, dy, dz] = face.normal_offset();

                    // One AO value per corner, in Face::corners() order. Leaves cast
                    // occlusion too (see `BlockId::casts_ao`), though light passes them.
                    let offsets = ao_offsets(face);
                    let solid = |[ox, oy, oz]: [isize; 3]| {
                        input.block(xi + ox, yi + oy, zi + oz).casts_ao()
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

                    mesh.push_face(
                        face,
                        offset,
                        should_flip(ao),
                        |mut position, f, uv, corner| {
                            // Corners at the top of the cell drop to the water's surface.
                            // Exact comparison is safe: push_face adds 0 or 1 to a whole number.
                            if position[1] == offset[1] + 1.0 {
                                position[1] = top;
                            }
                            let light = CornerLight {
                                ao: ao[corner],
                                block: block_light[corner],
                                sky: sky_light[corner],
                            };
                            make_vertex(position, f, uv, block.into(), light)
                        },
                    );
                }
            }
        }
    }

    out
}

#[cfg(test)]
mod leaf_tests {
    use super::*;
    use crate::render::vertex::Vertex;
    use worldgen::wood::{Wood, WoodPart};

    /// How many faces the mesher draws for an `n`-cube of oak leaves in mid-air.
    fn faces_of_a_canopy(n: isize) -> usize {
        let mut input = MeshInput::new();
        for z in 4..4 + n {
            for y in 100..100 + n {
                for x in 4..4 + n {
                    input.set(x, y, z, BlockId::Wood(Wood::Oak, WoodPart::Leaves), 0);
                }
            }
        }
        let mesh = build_chunk_mesh(&input, |_, _, _, _, _| Vertex::default());
        mesh.opaque.vertices.len() / 4
    }

    #[test]
    fn a_canopy_draws_its_surface_and_one_layer_in() {
        // A 5x5x5 block of leaves: 150 surface faces. Of the 600 faces between leaves,
        // only those facing a leaf on the surface layer are drawn: 25 per direction.
        assert_eq!(faces_of_a_canopy(5), 150 + 6 * 25);
        // Two leaves thick, nothing is buried: every face shows.
        assert_eq!(faces_of_a_canopy(2), 8 * 6);
    }
}

#[cfg(test)]
mod box_tests {
    use super::*;
    use crate::world::chunk::{SPIKE_TIP, THIN_SPIKE_TIP};

    #[test]
    fn a_full_box_is_a_cube() {
        // Corners and texture coordinates exactly a cube's, so boxes and cubes line up.
        let full = Cuboid {
            from: [0.0; 3],
            to: [16.0; 3],
            angle: 0.0,
            origin: [8.0; 3],
            faces: None,
        };
        for (face, corners, uvs) in box_faces(&full) {
            assert_eq!(corners, face.corners(), "{face:?}");
            assert_eq!(uvs, face.uvs(), "{face:?}");
        }
    }

    #[test]
    fn a_box_face_shows_only_its_part_of_the_texture() {
        // The tip post is 6 to 10 sixteenths across: its sides show that strip of the
        // texture, its full height.
        for (face, _, uvs) in box_faces(&SPIKE_TIP[0]) {
            for [u, v] in uvs {
                assert!((0.375..=0.625).contains(&u), "{face:?} u {u}");
                if face != Face::PosY && face != Face::NegY {
                    assert!(v == 0.0 || v == 1.0, "{face:?} v {v}");
                }
            }
        }
    }

    #[test]
    fn grass_is_nudged_by_at_most_a_quarter() {
        let mut moved = 0;
        for x in 0..16 {
            for z in 0..16 {
                let [dx, dz] = xz_nudge(x, z);
                assert!(dx.abs() <= 0.25 && dz.abs() <= 0.25);
                assert_eq!([dx, dz], xz_nudge(x, z));
                moved += (dx != 0.0 || dz != 0.0) as usize;
            }
        }
        assert!(moved > 200, "nearly all of them move");
    }

    #[test]
    fn the_nudge_doesnt_repeat_from_chunk_to_chunk() {
        let same = (0..16)
            .filter(|&x| xz_nudge(x, 3) == xz_nudge(x + 16, 3))
            .count();
        assert!(same < 4, "{same} of 16 columns match the next chunk's");
    }

    #[test]
    fn a_plant_draws_the_quads_of_its_stage_and_variant() {
        let climate = worldgen::surface::ColumnClimate::MILD;
        let input = {
            let mut i = MeshInput::new();
            for x in -1..=CHUNK_X as isize {
                for z in -1..=CHUNK_Z as isize {
                    i.set_climate(x, z, climate);
                }
            }
            i
        };
        let quads = plant_quads(&input, Plant::Poppy, (4, 64, 4));
        let vertices = mesh_plant_only(Plant::Poppy, [0; 3], climate);
        assert_eq!(vertices.len(), 4 * quads.len());
    }

    /// The plant's vertices when the mesher draws one plant at (4, 64, 4) in a chunk at
    /// `origin`, with stone beside it (which hides none of its faces), and every column's
    /// climate `climate`. Each vertex's layer is the plant texture it asked for.
    fn mesh_plant_only(
        plant: Plant,
        origin: [i32; 3],
        climate: worldgen::surface::ColumnClimate,
    ) -> Vec<Vertex> {
        let mut input = MeshInput::new();
        input.set_origin(origin);
        for x in -1..=CHUNK_X as isize {
            for z in -1..=CHUNK_Z as isize {
                input.set_climate(x, z, climate);
            }
        }
        input.set(4, 64, 4, BlockId::Plant(plant), 0);
        input.set(5, 64, 4, BlockId::Stone, 0);
        input.set(4, 64, 5, BlockId::Stone, 0);
        let mesh = build_chunk_mesh(&input, |position, face, uv, part, _| match part.block {
            BlockId::Plant(_) => Vertex::new(
                position,
                uv,
                part.texture as u32,
                0,
                [0.0; 3],
                face as u32,
                [0; 4],
            ),
            _ => Vertex::new([-0.5; 3], uv, 9999, 0, [0.0; 3], 0, [0; 4]),
        });
        mesh.opaque
            .vertices
            .into_iter()
            .filter(|v| v.layer() != 9999)
            .collect()
    }

    #[test]
    fn plants_are_nudged_by_their_world_column() {
        // The same plant in the same cell of two chunks lands differently in its cell.
        let climate = worldgen::surface::ColumnClimate::MILD;
        let a = mesh_plant_only(Plant::Poppy, [0, 0, 0], climate);
        let b = mesh_plant_only(Plant::Poppy, [16, 0, 0], climate);
        let c = mesh_plant_only(Plant::Poppy, [32, 0, 48], climate);
        let first = |v: &Vec<Vertex>| v[0].position();
        assert!(first(&a) != first(&b) || first(&a) != first(&c));
    }

    #[test]
    fn shrubs_and_flowerbeds_stay_on_the_grid() {
        // Kinnikinnick (a short shrub) isn't nudged: its corners are its model's, in its
        // cell, wherever the chunk is. (To the vertex's 1/64 of a block.)
        let climate = worldgen::surface::ColumnClimate::MILD;
        for origin in [[0, 0, 0], [16, 0, 0], [-32, 0, 80]] {
            let mut input = MeshInput::new();
            input.set_origin(origin);
            let quads = plant_quads(&input, Plant::Kinnikinnick, (4, 64, 4));
            let vertices = mesh_plant_only(Plant::Kinnikinnick, origin, climate);
            let expected = quads.iter().flat_map(|q| q.corners);
            for (v, [x, y, z]) in vertices.iter().zip(expected) {
                let [vx, vy, vz] = v.position();
                assert!(
                    (vx - 4.0 - x).abs() < 1.0 / 64.0
                        && (vy - 64.0 - y).abs() < 1.0 / 64.0
                        && (vz - 4.0 - z).abs() < 1.0 / 64.0
                );
            }
        }
    }

    #[test]
    fn a_meadow_of_one_flower_isnt_all_at_one_stage_in_the_warm() {
        // At 22 °C a stage can shift by about a third of a year: across a field the
        // poppies differ. In the cold, they barely shift, so mid-autumn they agree.
        let stages = |temperature: f32| {
            let climate = worldgen::surface::ColumnClimate {
                temperature,
                rainfall: 250.0,
                rain_variance: 0.0,
            };
            let mut input = MeshInput::new();
            for x in -1..=CHUNK_X as isize {
                for z in -1..=CHUNK_Z as isize {
                    input.set_climate(x, z, climate);
                }
            }
            let mut seen = std::collections::HashSet::new();
            for x in 0..16 {
                for z in 0..16 {
                    seen.insert(plant_quads(&input, Plant::Poppy, (x, 64, z)).as_ptr());
                }
            }
            seen.len()
        };
        assert!(stages(22.0) > 1);
        assert_eq!(stages(2.0), 1);
    }

    #[test]
    fn random_turns_use_all_four_and_never_change() {
        let mut seen = [0; 4];
        for x in 0..16 {
            for z in 0..16 {
                let t = quarter_turns([x, 64, z]);
                assert_eq!(t, quarter_turns([x, 64, z]));
                seen[t as usize] += 1;
            }
        }
        assert!(seen.iter().all(|&n| n > 20), "{seen:?}");
    }

    #[test]
    fn box_corners_stay_inside_the_box() {
        for cuboid in &THIN_SPIKE_TIP {
            for (face, corners, _) in box_faces(cuboid) {
                for corner in corners {
                    for axis in 0..3 {
                        let v = corner[axis] * 16.0;
                        assert!(
                            v == cuboid.from[axis] || v == cuboid.to[axis],
                            "{face:?} {corner:?} {cuboid:?}"
                        );
                    }
                }
            }
        }
    }
}
