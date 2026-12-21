//! Turns voxel data into mesh data. Depends on chunk and mesh, never the reverse.

use worldgen::{fill::MIN_Y, flow::Flow, fluid::Fluid, trees::forest::temperature_at};

use crate::{
    blocks::appearance::Part,
    blocks::liquid::{FULL, Liquid, LiquidState},
    blocks::models::Cuboid,
    blocks::plants::{self, Stage},
    blocks::{BlockId, Model, RenderLayer},
    meshing::ao::{ao_offsets, should_flip, vertex_ao},
    meshing::mesh::{ChunkMesh, Face, MeshData},
    meshing::mesh_input::MeshInput,
    render::vertex::Vertex,
    world::chunk::{CHUNK_X, CHUNK_Y, CHUNK_Z},
    world::light::smooth_level,
    world::visibility::{SECTION_HEIGHT, SECTIONS},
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

/// Whether the cell is the top layer of a body of water: a cell holding water (plain,
/// or held by its block) with none above it. Only that layer is drawn lower than a full
/// block. Water held by a plant counts both ways: under a waterlogged plant the water
/// goes on up, and a waterlogged plant on top is the surface.
///
/// * `input`: The chunk and its border.
/// * `x`, `y`, `z`: The cell, in the chunk's local coordinates (the border included).
fn is_water_surface(input: &MeshInput, x: isize, y: isize, z: isize) -> bool {
    input.fluid(x, y, z).is_some() && input.fluid(x, y + 1, z).is_none()
}

/// The liquid in a cell of the input, plain or held. `None` if there's none.
fn liquid_at(input: &MeshInput, x: isize, y: isize, z: isize) -> Option<LiquidState> {
    let held = || {
        Some(LiquidState::still(Liquid::Water(
            input.held_fluid(x, y, z)?,
        )))
    };
    input.block(x, y, z).liquid().or_else(held)
}

/// How high a liquid's level reaches in its cell, 0 to 1: in proportion, up to
/// [`WATER_SURFACE`] for a full cell.
fn depth(state: LiquidState) -> f32 {
    state.amount() as f32 / FULL as f32 * WATER_SURFACE
}

/// How high the top of a cell of liquid is at each corner, in blocks from its floor, as
/// `[low z, high z][low x, high x]`. `None` if the cell holds no liquid, or has more of the same
/// above it (then it's full).
///
/// Corners round flowing liquid are averaged over the four cells that meet there, so each cell's
/// surface meets its neighbours' and the whole runs downhill in slopes, not steps. As in
/// Minecraft, a nearly full cell counts ten times, so still water stays level up to its edge; a
/// cell with liquid above it makes the corner full; and an open cell pulls it down. Where nothing
/// flows, the surface is flat ([`WATER_SURFACE`]): that's a departure, Minecraft's still water
/// dips towards open air.
///
/// Still lava is drawn a whole block high, so a corner it touches is full.
///
/// * `input`: The chunk and its border.
/// * `x`, `y`, `z`: The cell, in the chunk (not its border: this looks one cell round it).
fn surface(input: &MeshInput, x: isize, y: isize, z: isize) -> Option<[[f32; 2]; 2]> {
    let own = liquid_at(input, x, y, z)?;
    let same = |x, y, z| liquid_at(input, x, y, z).filter(|l| l.liquid.mixes_with(own.liquid));
    if own.block() == BlockId::Lava || same(x, y + 1, z).is_some() {
        return None;
    }
    let corner = |dx: isize, dz: isize| {
        let cells = [(0, 0), (dx, 0), (0, dz), (dx, dz)].map(|(dx, dz)| (x + dx, z + dz));
        if !cells
            .iter()
            .any(|&(x, z)| same(x, y, z).is_some_and(|l| !l.is_still()))
        {
            return WATER_SURFACE;
        }
        let (mut sum, mut weights) = (0.0, 0.0);
        for (x, z) in cells {
            if let Some(there) = same(x, y, z) {
                if same(x, y + 1, z).is_some() || there.block() == BlockId::Lava {
                    return 1.0;
                }
                let height = depth(there);
                let weight = if there.amount() >= FULL - 1 {
                    10.0
                } else {
                    1.0
                };
                sum += height * weight;
                weights += weight;
            } else if !input.block(x, y, z).is_opaque() {
                weights += 1.0;
            }
        }
        sum / weights
    };
    Some([-1, 1].map(|dz| [-1, 1].map(|dx| corner(dx, dz))))
}

/// Which way flowing liquid runs: downhill, by how much lower it is in the cells beside it, or
/// under them if they're open (Minecraft's `FlowingFluid.getFlow`), to the nearest of sixteen
/// directions. `None` where it's level.
///
/// * `input`: The chunk and its border.
/// * `x`, `y`, `z`: The cell, in the chunk.
fn current(input: &MeshInput, x: isize, y: isize, z: isize) -> Flow {
    let Some(own) = liquid_at(input, x, y, z) else {
        return Flow::None;
    };
    let same = |x, y, z| liquid_at(input, x, y, z).filter(|l| l.liquid.mixes_with(own.liquid));
    let mut downhill = [0.0, 0.0];
    for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
        let drop = match same(x + dx, y, z + dz) {
            Some(there) => depth(own) - depth(there),
            None if input.block(x + dx, y, z + dz).is_opaque() => 0.0,
            // Over an edge, to what's below.
            None => same(x + dx, y - 1, z + dz)
                .map_or(0.0, |there| depth(own) - (depth(there) - WATER_SURFACE)),
        };
        downhill[0] += dx as f32 * drop;
        downhill[1] += dz as f32 * drop;
    }
    let [east, south] = downhill;
    if east.abs().max(south.abs()) < 1e-4 {
        return Flow::None;
    }
    // Anticlockwise from east, seen from above: north is -z.
    let sixteenths = (-south).atan2(east) / std::f32::consts::TAU * 16.0;
    Flow::ALL[(sixteenths.round() as i32).rem_euclid(16) as usize]
}

/// Whether a block's face is hidden by the cell in front of it.
///
/// The neighbour decides ([`BlockId::hides_face_of`]), with four exceptions:
/// - A water face is hidden by water in front of it when either water joins the other
///   ([`Fluid::joins`]: the same kind, whatever its flow, or river water with fresh or
///   salt water), even when that's held by a block (a waterlogged plant), which
///   wouldn't hide it by itself: water against water it joins draws no face, whichever
///   cell's block it is. Departure: Minecraft's `LiquidBlockRenderer.shouldRenderFace`
///   asks only whether the neighbour's fluid `isSame` as this one, and TFC's `isSame`
///   goes one way (river water joins still water, not back), so TFC draws the river's
///   side where it meets still water. That shows as a pale wall along a river's edges;
///   here neither side draws one. Salt against fresh water still draws its face.
/// - The top layer of water stops short of the top of its cell, so a face beside or
///   above it would leave a gap over the waterline. Those faces are drawn. A face
///   *under* surface water (`PosY`) is still hidden, since the water covers it
///   completely.
/// - Leaves are cutout, so they hide nothing, and a canopy would mesh every face
///   between every two leaves: most of its faces, all but invisible. A leaf face is
///   hidden by the leaf in front of it if there's another leaf (or something opaque)
///   behind *that* one too ([`buried_leaf_face`]). So the outer layer of a canopy still
///   shows the leaves behind it through its holes, but faces deeper in aren't drawn.
/// - Tree roots are cutout too, but hide the top and bottom faces of tree roots above
///   and below them (TFC's `TreeRootsBlock.skipRendering`), so a column of roots shows
///   no floors inside it. Their sides still show each other, as in TFC.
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
    if block == BlockId::TreeRoots && dy != 0 && input.block(nx, ny, nz) == BlockId::TreeRoots {
        return true;
    }
    if let Some(LiquidState { liquid, level }) = block.liquid() {
        let there = input.block(nx, ny, nz);
        if liquid == Liquid::Lava && there.liquid().is_some_and(|l| l.liquid == liquid) {
            // Lava against lava draws nothing, but still lava shows over the edge of lower lava.
            return level.is_some() || there == BlockId::Lava || face == Face::PosY;
        }
        // Flowing liquid mostly doesn't reach the top of its cell: its surface shows under a
        // ceiling.
        if level.is_some() && face == Face::PosY && surface(input, x, y, z).is_some() {
            return input.fluid(nx, ny, nz).is_some();
        }
    }
    if let BlockId::Water(fluid) | BlockId::FlowingWater(fluid, _) = block
        && input
            .fluid(nx, ny, nz)
            .is_some_and(|other| fluid.joins(other) || other.joins(fluid))
    {
        return true;
    }
    if !input.block(nx, ny, nz).hides_face_of(block) {
        return false;
    }
    let shows_above_water =
        !block.is_water() && face != Face::PosY && is_water_surface(input, nx, ny, nz);
    !shows_above_water
}

/// Whether a leaf's face is deep inside a canopy: the cell in front of it is leaves, and
/// so is the cell beyond that (or it's opaque). Seen from outside, it's behind at least
/// two leaves, so it isn't drawn.
///
/// The cell beyond can be two cells out of the block's section, past the border its mesh is
/// allowed to read (`light::sections_affected_by` only remeshes a section for changes up to one
/// cell out, and the input may hold no more): there, the face is drawn, to be safe.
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
    let section_height = SECTION_HEIGHT as isize;
    let floor = (ny - dy).div_euclid(section_height) * section_height;
    let inside = (-1..=CHUNK_X as isize).contains(&bx)
        && (floor - 1..=floor + section_height).contains(&by)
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
const PARTS_SALT: u32 = 5;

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

/// One face of a box: which face, its four corners (inside a unit block), and their
/// texture coordinates.
type BoxFace = (Face, [[f32; 3]; 4], [[f32; 2]; 4]);

/// A box's six faces, each with its corners (inside a unit block) and texture
/// coordinates, in [`Face::ALL`] order. Each face is a full face's corners squeezed onto
/// the box: every coordinate that's 0 becomes the box's `from` and every 1 its `to`.
///
/// * `cuboid`: The box, in sixteenths.
fn box_faces(cuboid: &Cuboid) -> [BoxFace; 6] {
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
/// position and the time of year, from its cell's corner (nudged, for most plants). Each
/// half of a tall plant is drawn this way, in its own cell, from its own look.
///
/// Which of its models (if it has several) is picked by hashing its column; which
/// stage it's at, by the time of year, its column's climate, and another hash. Like a
/// cross it's lit by its own cell, with no ambient occlusion; faces the model marks as
/// unshaded are drawn at full brightness. Nothing hides its faces.
///
/// * `mesh`: The mesh to add to.
/// * `input`: The chunk and its border.
/// * `block`: The plant's block.
/// * `look`: How it looks ([`BlockId::plant_look`]).
/// * `x`, `y`, `z`: Its cell.
/// * `make_vertex`: The vertex builder, as for [`build_chunk_mesh`].
fn push_plant(
    mesh: &mut MeshData,
    input: &MeshInput,
    block: BlockId,
    look: &'static plants::PlantLook,
    (x, y, z): (isize, isize, isize),
    make_vertex: &mut impl FnMut([f32; 3], Face, [f32; 2], Part, CornerLight) -> Vertex,
) {
    let light = CornerLight {
        ao: 3,
        block: input.light(x, y, z) as f32,
        sky: input.sky(x, y, z) as f32,
    };
    let offset = nudged(input, block, (x, y, z));
    for quad in plant_quads(input, look, (x, y, z)) {
        let part = Part {
            block,
            look: Some(look),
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
///
/// The variant and the stage's random shift go by the column only, so a tall plant's two
/// halves always agree on them. The stage also goes by the temperature at the cell's own
/// height, as TFC's `PlantBlockModel` does, so in rare spots the halves can be a stage
/// apart, as they can in TFC.
fn plant_quads(
    input: &MeshInput,
    look: &'static plants::PlantLook,
    (x, y, z): (isize, isize, isize),
) -> &'static [plants::PlantQuad] {
    let [wx, _, wz] = input.world_pos(x, y, z);
    let stage = plant_stage(input, look, (x, y, z));
    look.variant(plants::column_hash(wx, wz, VARIANT_SALT))[stage as usize]
}

/// The stage of the year a plant is at in a cell: by the time of year, the column's
/// climate (the temperature at the cell's own height) and a random shift by the column,
/// as TFC's `PlantBlockModel` picks it.
///
/// * `input`: The chunk and its border.
/// * `look`: The plant's look (its lifecycle).
/// * `x`, `y`, `z`: Its cell.
fn plant_stage(
    input: &MeshInput,
    look: &'static plants::PlantLook,
    (x, y, z): (isize, isize, isize),
) -> Stage {
    let [wx, wy, wz] = input.world_pos(x, y, z);
    let climate = input.climate(x, z);
    // TFC's y: world y 0 is its bottom, MIN_Y.
    let temperature = temperature_at(wy + MIN_Y, climate.temperature);
    let random = (plants::column_hash(wx, wz, STAGE_SALT) >> 8) as f32 / (1 << 24) as f32;
    look.lifecycle.stage(
        input.time_of_year(),
        random,
        temperature,
        climate.rain_variance,
    )
}

/// Adds a plant drawn in parts ([`plants::PlantParts`]): the part for each of its
/// directions, each drawn as [`push_plant`] draws a plant, from its cell's corner (these
/// are never nudged), lit by its own cell.
///
/// It's open (TFC's `open`) if its cell holds salt water: TFC sets `open` to that when
/// it places one. Every part picks its variant with the same number, from a hash of the
/// cell (Minecraft's `MultiPartBakedModel` gives every part the same random seed, from
/// the block's position), so a creeping plant's faces agree when they can. A part that
/// changes with the seasons (the morning glory's flowers) shows its stage, as a plant
/// does.
///
/// * `mesh`: The mesh to add to.
/// * `input`: The chunk and its border.
/// * `block`: The plant's block.
/// * `parts`: Its parts ([`Model::Parts`]).
/// * `x`, `y`, `z`: Its cell.
/// * `make_vertex`: The vertex builder, as for [`build_chunk_mesh`].
fn push_parts(
    mesh: &mut MeshData,
    input: &MeshInput,
    block: BlockId,
    parts: plants::PlantParts,
    (x, y, z): (isize, isize, isize),
    make_vertex: &mut impl FnMut([f32; 3], Face, [f32; 2], Part, CornerLight) -> Vertex,
) {
    let open = input.held_fluid(x, y, z) == Some(Fluid::Salt);
    push_looks(
        mesh,
        input,
        block,
        parts.looks(open).map(|(_, look)| look),
        (x, y, z),
        make_vertex,
    );
}

/// Adds several plant looks in one cell, each drawn as [`push_plant`] draws one but not
/// nudged, all picking their variant with one hash of the cell (as Minecraft's
/// `MultiPartBakedModel` does): the parts of a multipart plant.
///
/// * `mesh`: The mesh to add to.
/// * `input`: The chunk and its border.
/// * `block`: The block.
/// * `looks`: The looks to draw.
/// * `x`, `y`, `z`: Its cell.
/// * `make_vertex`: The vertex builder, as for [`build_chunk_mesh`].
fn push_looks(
    mesh: &mut MeshData,
    input: &MeshInput,
    block: BlockId,
    looks: impl Iterator<Item = &'static plants::PlantLook>,
    (x, y, z): (isize, isize, isize),
    make_vertex: &mut impl FnMut([f32; 3], Face, [f32; 2], Part, CornerLight) -> Vertex,
) {
    let light = CornerLight {
        ao: 3,
        block: input.light(x, y, z) as f32,
        sky: input.sky(x, y, z) as f32,
    };
    let offset = [x as f32, y as f32, z as f32];
    let [wx, wy, wz] = input.world_pos(x, y, z);
    let hash = plants::column_hash(wx, wz ^ wy.wrapping_mul(0x01F3_5A27), PARTS_SALT);
    for look in looks {
        let stage = plant_stage(input, look, (x, y, z));
        for quad in look.variant(hash)[stage as usize] {
            let part = Part {
                block,
                look: Some(look),
                texture: quad.texture,
                tinted: quad.tinted,
            };
            mesh.push_quad(quad.corners, quad.uvs, offset, false, |position, uv, _| {
                make_vertex(position, quad.face, uv, part, light)
            });
        }
    }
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

/// Adds a cube: each face that isn't hidden (see [`face_hidden`]), with ambient
/// occlusion and smoothed light at all four corners, from the blocks and light around
/// it. Faces are added in [`Face::ALL`] order, and each face's corners follow the order
/// of `Face::corners`. The top of water and flowing lava is drawn where its surface is
/// ([`surface`]): every corner at the top of its cell is moved down. Flowing water is drawn as
/// a river's, along its [`current`].
///
/// * `mesh`: The mesh to add to.
/// * `input`: The chunk and its border.
/// * `part`: The block the cube is of (for a waterlogged cell, its water), and the look
///   its faces take their texture from, if not the block's own (fruit tree leaves: the
///   month's).
/// * `xi`, `yi`, `zi`: Its cell.
/// * `make_vertex`: The vertex builder, as for [`build_chunk_mesh`].
fn push_cube(
    mesh: &mut MeshData,
    input: &MeshInput,
    part: Part,
    (xi, yi, zi): (isize, isize, isize),
    make_vertex: &mut impl FnMut([f32; 3], Face, [f32; 2], Part, CornerLight) -> Vertex,
) {
    let block = part.block;
    let offset = [xi as f32, yi as f32, zi as f32];
    // How high the cell's top is at each corner, [low z, high z][low x, high x].
    let tops = surface(input, xi, yi, zi)
        .filter(|_| block.liquid().is_some())
        .unwrap_or([[1.0; 2]; 2]);
    // Water on the move is drawn as a river's is, going the way it runs.
    let flowing = block.liquid().is_some_and(|liquid| !liquid.is_still());
    let part = match block {
        BlockId::FlowingWater(..) => {
            BlockId::Water(Fluid::River(current(input, xi, yi, zi))).into()
        }
        _ => part,
    };

    for face in Face::ALL {
        if face_hidden(input, block, face, xi, yi, zi) {
            continue;
        }
        let [dx, dy, dz] = face.normal_offset();

        // One AO value per corner, in Face::corners() order. Leaves cast
        // occlusion too (see `BlockId::casts_ao`), though light passes them.
        let offsets = ao_offsets(face);
        let solid = |[ox, oy, oz]: [isize; 3]| input.block(xi + ox, yi + oy, zi + oz).casts_ao();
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
            |mut position, f, mut uv, corner| {
                // Corners at the top of the cell drop to the liquid's surface.
                // Exact comparison is safe: push_face adds 0 or 1 to a whole number.
                if position[1] == offset[1] + 1.0 {
                    let high = |axis: usize| usize::from(position[axis] != offset[axis]);
                    let top = tops[high(2)][high(0)];
                    position[1] = offset[1] + top;
                    // A side of shallow water shows that much of its texture, not all of it
                    // squashed.
                    if flowing && dy == 0 {
                        uv[1] = 1.0 - top;
                    }
                }
                let light = CornerLight {
                    ao: ao[corner],
                    block: block_light[corner],
                    sky: sky_light[corner],
                };
                make_vertex(position, f, uv, part, light)
            },
        );
    }
}

/// Builds the mesh for one chunk.
///
/// Visits every block that's drawn (everything but air) and emits its geometry into
/// the part of the [`ChunkMesh`] for its render layer: translucent blocks into
/// `translucent`, everything else into `opaque`. By model:
///
/// - **Cubes**: see [`push_cube`].
/// - **Crosses** (plants): see [`push_cross`].
/// - **Boxes** (spikes): see [`push_boxes`].
/// - **Plants** (flowers, ferns, shrubs): see [`push_plant`].
/// - **Plants in parts** (ocean plants on rock, giant kelp): see [`push_parts`].
///
/// A cell whose block holds water (a waterlogged plant) also gets a cube of that water,
/// in `translucent`, drawn and hidden as a cell of plain water would be.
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
#[cfg_attr(not(test), allow(dead_code))] // the game meshes by section
pub fn build_chunk_mesh(
    input: &MeshInput,
    make_vertex: impl FnMut([f32; 3], Face, [f32; 2], Part, CornerLight) -> Vertex,
) -> ChunkMesh {
    build_mesh(input, 0..CHUNK_Y, make_vertex)
}

/// Builds the mesh for one section of a chunk: the blocks in its 16 layers, as
/// [`build_chunk_mesh`] would draw them. Faces between two sections belong to the
/// section their block is in, so the sections' meshes together are the chunk's mesh.
/// Positions are still the chunk's (y from 0 to 383), not the section's.
///
/// * `input`: A copy of the chunk and the one-cell border around it.
/// * `section`: Which section, 0 at the bottom, below [`SECTIONS`].
/// * `make_vertex`: Builds a vertex, as for [`build_chunk_mesh`].
///
/// Returns the section's mesh. Both parts are empty if it has no visible faces.
pub fn build_section_mesh(
    input: &MeshInput,
    section: usize,
    make_vertex: impl FnMut([f32; 3], Face, [f32; 2], Part, CornerLight) -> Vertex,
) -> ChunkMesh {
    debug_assert!(section < SECTIONS);
    let y0 = section * SECTION_HEIGHT;
    build_mesh(input, y0..y0 + SECTION_HEIGHT, make_vertex)
}

/// Builds the mesh for the chunk's layers in `layers`: what [`build_chunk_mesh`] and
/// [`build_section_mesh`] share.
///
/// * `input`: A copy of the chunk and the one-cell border around it.
/// * `layers`: The y values to mesh, within the chunk.
/// * `make_vertex`: Builds a vertex, as for [`build_chunk_mesh`].
fn build_mesh(
    input: &MeshInput,
    layers: std::ops::Range<usize>,
    mut make_vertex: impl FnMut([f32; 3], Face, [f32; 2], Part, CornerLight) -> Vertex,
) -> ChunkMesh {
    let mut out = ChunkMesh::default();

    for z in 0..CHUNK_Z {
        for y in layers.clone() {
            for x in 0..CHUNK_X {
                let (xi, yi, zi) = (x as isize, y as isize, z as isize);

                // Water a block holds (a waterlogged plant) is drawn as a cube of that
                // water around it, before the block itself.
                if let Some(fluid) = input.held_fluid(xi, yi, zi) {
                    let water = BlockId::Water(fluid);
                    push_cube(
                        &mut out.translucent,
                        input,
                        water.into(),
                        (xi, yi, zi),
                        &mut make_vertex,
                    );
                }

                let block = input.block(xi, yi, zi);
                let mesh = match block.render_layer() {
                    None => continue, // air
                    Some(RenderLayer::Translucent) => &mut out.translucent,
                    Some(RenderLayer::Solid | RenderLayer::Cutout) => &mut out.opaque,
                };
                match block.model() {
                    Model::Cube => {
                        push_cube(mesh, input, block.into(), (xi, yi, zi), &mut make_vertex)
                    }
                    Model::Cross => push_cross(mesh, input, block, (xi, yi, zi), &mut make_vertex),
                    Model::Boxes(boxes) => {
                        push_boxes(mesh, input, block, boxes, (xi, yi, zi), &mut make_vertex)
                    }
                    Model::Plant(look) => {
                        push_plant(mesh, input, block, look, (xi, yi, zi), &mut make_vertex)
                    }
                    Model::Parts(parts) => {
                        push_parts(mesh, input, block, parts, (xi, yi, zi), &mut make_vertex)
                    }
                    Model::Crop(looks) => {
                        let look = &looks[plants::crop_ripe(input.time_of_year()) as usize];
                        push_plant(mesh, input, block, look, (xi, yi, zi), &mut make_vertex)
                    }
                    Model::Seasonal { looks, year } => {
                        let life = plants::lifecycle_at(year, input.time_of_year());
                        let look = &looks[life as usize];
                        push_plant(mesh, input, block, look, (xi, yi, zi), &mut make_vertex)
                    }
                    Model::SeasonalCube { looks, year } => {
                        let life = plants::lifecycle_at(year, input.time_of_year());
                        let part = Part {
                            block,
                            look: Some(&looks[life as usize]),
                            texture: 0,
                            tinted: false,
                        };
                        push_cube(mesh, input, part, (xi, yi, zi), &mut make_vertex)
                    }
                    Model::Branch { looks, joins } => {
                        let [core, sides @ ..] = looks;
                        let parts =
                            std::iter::once(core).chain(joins.iter().map(|d| &sides[d as usize]));
                        push_looks(mesh, input, block, parts, (xi, yi, zi), &mut make_vertex)
                    }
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

    #[test]
    fn tree_roots_hide_the_floors_between_them_but_not_their_sides() {
        let faces = |cells: &[(isize, isize, isize)]| {
            let mut input = MeshInput::new();
            for &(x, y, z) in cells {
                input.set(x, y, z, BlockId::TreeRoots, 0);
            }
            build_chunk_mesh(&input, |_, _, _, _, _| Vertex::default())
                .opaque
                .vertices
                .len()
                / 4
        };
        assert_eq!(faces(&[(4, 100, 4)]), 6);
        // One on top of the other: the two faces between them go.
        assert_eq!(faces(&[(4, 100, 4), (4, 101, 4)]), 10);
        // Side by side: every face shows, the two between them included.
        assert_eq!(faces(&[(4, 100, 4), (5, 100, 4)]), 12);
    }
}

#[cfg(test)]
mod box_tests {
    use super::*;
    use crate::blocks::models::{SPIKE_TIP, THIN_SPIKE_TIP};
    use worldgen::plants::{Half, Plant, TallPlant};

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
        let quads = plant_quads(&input, plants::look(Plant::Poppy), (4, 64, 4));
        let vertices = mesh_plant_only(BlockId::Plant(Plant::Poppy), [0; 3], climate);
        assert_eq!(vertices.len(), 4 * quads.len());
    }

    /// The plant's vertices when the mesher draws one plant at (4, 64, 4) in a chunk at
    /// `origin`, with stone beside it (which hides none of its faces), and every column's
    /// climate `climate`. Each vertex's layer is the plant texture it asked for. A tall
    /// plant's lower half gets its upper half above it.
    fn mesh_plant_only(
        plant: BlockId,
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
        input.set(4, 64, 4, plant, 0);
        if let Some(([_, 65, _], upper)) = plant.other_half([4, 64, 4]) {
            input.set(4, 65, 4, upper, 0);
        }
        input.set(5, 64, 4, BlockId::Stone, 0);
        input.set(4, 64, 5, BlockId::Stone, 0);
        let mesh = build_chunk_mesh(&input, |position, face, uv, part, _| match part.block {
            BlockId::Plant(_) | BlockId::TallPlant(..) => Vertex::new(
                position,
                uv,
                part.texture as u32,
                0,
                [0.0; 4],
                face as u32,
                [0; 4],
            ),
            _ => Vertex::new([-0.5; 3], uv, 9999, 0, [0.0; 4], 0, [0; 4]),
        });
        mesh.opaque
            .vertices
            .into_iter()
            .filter(|v| v.layer() != 9999)
            .collect()
    }

    #[test]
    fn a_berry_bush_is_drawn_by_its_lifecycle_in_the_month() {
        use worldgen::berries::BerryBush;
        use worldgen::direction::Direction;
        // The looks a block's faces came from, at a time of year.
        let looks_at = |block: BlockId, time_of_year: f32| {
            let mut input = MeshInput::new();
            input.set_time_of_year(time_of_year);
            input.set(4, 64, 4, block, 0);
            let mut looks = std::collections::HashSet::new();
            build_chunk_mesh(&input, |position, face, uv, part, _| {
                looks.insert(part.look.map(|look| look as *const plants::PlantLook));
                Vertex::new(position, uv, 0, 0, [0.0; 4], face as u32, [0; 4])
            });
            looks
        };
        let bush = BlockId::BerryBush(BerryBush::Blackberry, 2);
        let looks = plants::bush_looks(BerryBush::Blackberry, 2);
        let only = |life: plants::FruitLifecycle| {
            std::collections::HashSet::from([Some(&looks[life as usize] as *const _)])
        };
        // August (fruiting), then January (dormant).
        assert_eq!(
            looks_at(bush, 7.5 / 12.0),
            only(plants::FruitLifecycle::Fruiting)
        );
        assert_eq!(
            looks_at(bush, 0.5 / 12.0),
            only(plants::FruitLifecycle::Dormant)
        );
        // A cane goes by its bush's year too.
        let cane = BlockId::Cane(BerryBush::Blackberry, Direction::East);
        let cane_looks = plants::cane_looks(BerryBush::Blackberry, Direction::East).unwrap();
        assert_eq!(
            looks_at(cane, 5.5 / 12.0),
            std::collections::HashSet::from([Some(
                &cane_looks[plants::FruitLifecycle::Flowering as usize] as *const _
            )])
        );
    }

    #[test]
    fn fruit_tree_leaves_are_a_cube_textured_by_the_month_with_buried_faces_hidden() {
        use worldgen::fruit_trees::FruitTree;
        let leaves = BlockId::FruitLeaves(FruitTree::Cherry);
        let layers_at = |time_of_year: f32, blocks: &[(isize, isize, isize)]| {
            let mut input = MeshInput::new();
            input.set_time_of_year(time_of_year);
            for &(x, y, z) in blocks {
                input.set(x, y, z, leaves, 0);
            }
            let mut layers = std::collections::HashSet::new();
            let mesh = build_chunk_mesh(&input, |position, face, uv, part, _| {
                let look = crate::blocks::appearance::part_look(part, face).unwrap();
                layers.insert(look.base.layer());
                Vertex::new(position, uv, 0, 0, [0.0; 4], face as u32, [0; 4])
            });
            (mesh.opaque.vertices.len() / 4, layers)
        };
        let looks = plants::fruit_leaves_looks(FruitTree::Cherry);
        let layer = |life: plants::FruitLifecycle| {
            crate::render::texture::TextureId::Plant(looks[life as usize].textures[0]).layer()
        };
        // April: in flower, all six faces.
        let (quads, layers) = layers_at(3.5 / 12.0, &[(4, 64, 4)]);
        assert_eq!(quads, 6);
        assert_eq!(
            layers,
            std::collections::HashSet::from([layer(plants::FruitLifecycle::Flowering)])
        );
        let (_, layers) = layers_at(10.5 / 12.0, &[(4, 64, 4)]);
        assert_eq!(
            layers,
            std::collections::HashSet::from([layer(plants::FruitLifecycle::Dormant)])
        );
        // A leaf buried in leaves on every side draws nothing (as other leaves).
        let mut blob = vec![];
        for x in 3..6 {
            for y in 63..66 {
                for z in 3..6 {
                    blob.push((x, y, z));
                }
            }
        }
        let (quads, _) = layers_at(0.5, &blob);
        assert!(quads < 27 * 6, "buried faces hidden: {quads}");
    }

    #[test]
    fn a_wild_crop_is_drawn_ripe_in_summer_and_unripe_in_winter() {
        use worldgen::crops::Crop;
        let wheat = BlockId::Crop(Crop::Wheat, Half::Lower);
        let quads_at = |time_of_year: f32| {
            let mut input = MeshInput::new();
            input.set_time_of_year(time_of_year);
            input.set(4, 64, 4, wheat, 0);
            let mesh = build_chunk_mesh(&input, |position, face, uv, _, _| {
                Vertex::new(position, uv, 0, 0, [0.0; 4], face as u32, [0; 4])
            });
            mesh.opaque.vertices.len() / 4
        };
        let [unripe, ripe] = plants::crop_looks(Crop::Wheat, Half::Lower);
        // July, then January.
        assert_eq!(quads_at(0.55), ripe.variant(0)[0].len());
        assert_eq!(quads_at(0.05), unripe.variant(0)[0].len());
        assert_ne!(ripe.variant(0)[0].len(), unripe.variant(0)[0].len());
    }

    #[test]
    fn plants_are_nudged_by_their_world_column() {
        // The same plant in the same cell of two chunks lands differently in its cell.
        let climate = worldgen::surface::ColumnClimate::MILD;
        let poppy = BlockId::Plant(Plant::Poppy);
        let a = mesh_plant_only(poppy, [0, 0, 0], climate);
        let b = mesh_plant_only(poppy, [16, 0, 0], climate);
        let c = mesh_plant_only(poppy, [32, 0, 48], climate);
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
            let quads = plant_quads(&input, plants::look(Plant::Kinnikinnick), (4, 64, 4));
            let vertices = mesh_plant_only(BlockId::Plant(Plant::Kinnikinnick), origin, climate);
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
    fn a_tall_plant_draws_each_half_in_its_own_cell_nudged_alike() {
        // A rose: a cross in each cell. Both halves are nudged by the same column, so the
        // upper cross sits exactly on the lower one: every corner of the upper is one
        // of the lower's, a block higher.
        let climate = worldgen::surface::ColumnClimate::MILD;
        let rose = BlockId::TallPlant(TallPlant::Rose, Half::Lower);
        let vertices = mesh_plant_only(rose, [16, 0, -32], climate);
        assert_eq!(vertices.len(), 2 * 4 * 4, "two crosses of four quads");
        // Each quad is four vertices; it's in the upper cell if its lowest corner is.
        let (upper, lower): (Vec<&[Vertex]>, Vec<&[Vertex]>) = vertices
            .chunks(4)
            .partition(|quad| quad.iter().all(|v| v.position()[1] > 64.5));
        let lower: Vec<[f32; 3]> = lower.concat().iter().map(|v| v.position()).collect();
        let upper: Vec<[f32; 3]> = upper.concat().iter().map(|v| v.position()).collect();
        assert_eq!(lower.len(), upper.len());
        for [x, y, z] in &upper {
            assert!(
                lower.iter().any(|[lx, ly, lz]| {
                    (x - lx).abs() < 1.0 / 32.0
                        && (y - 1.0 - ly).abs() < 1.0 / 32.0
                        && (z - lz).abs() < 1.0 / 32.0
                }),
                "{x} {y} {z}"
            );
        }
    }

    #[test]
    fn a_tall_grass_draws_only_from_its_lower_half() {
        // Switchgrass's upper half draws nothing; its lower half reaches up through both.
        let climate = worldgen::surface::ColumnClimate::MILD;
        let grass = BlockId::TallPlant(TallPlant::Switchgrass, Half::Lower);
        let vertices = mesh_plant_only(grass, [0, 0, 0], climate);
        assert!(!vertices.is_empty());
        let mut input = MeshInput::new();
        input.set(
            4,
            65,
            4,
            BlockId::TallPlant(TallPlant::Switchgrass, Half::Upper),
            0,
        );
        let mesh = build_chunk_mesh(&input, |_, _, _, _, _| Vertex::default());
        assert!(mesh.opaque.vertices.is_empty());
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

#[cfg(test)]
mod water_tests {
    use super::*;
    use crate::render::vertex::Vertex;
    use worldgen::fluid::Fluid;

    /// A tuft of grass: a cutout cross, so it can hold water.
    const GRASS: BlockId = BlockId::TallGrass;

    /// What the mesher draws for an input: the water's quads (translucent) and
    /// everything else's (opaque), as vertices carrying only their positions.
    fn mesh(setup: impl FnOnce(&mut MeshInput)) -> (Vec<Vertex>, Vec<Vertex>) {
        let mut input = MeshInput::new();
        setup(&mut input);
        let mesh = build_chunk_mesh(&input, |position, _, uv, _, _| {
            Vertex::new(position, uv, 0, 0, [0.0; 4], 0, [0; 4])
        });
        (mesh.translucent.vertices, mesh.opaque.vertices)
    }

    /// Puts a grass tuft holding water in a cell.
    fn waterlogged(input: &mut MeshInput, (x, y, z): (isize, isize, isize), fluid: Fluid) {
        input.set(x, y, z, GRASS, 0);
        input.set_held_fluid(x, y, z, Some(fluid));
    }

    #[test]
    fn a_plant_holding_water_is_drawn_inside_a_cube_of_it() {
        let (water, rest) = mesh(|i| waterlogged(i, (4, 100, 4), Fluid::Salt));
        assert_eq!(water.len() / 4, 6, "all six faces of the water");
        assert_eq!(rest.len() / 4, 4, "and the plant's cross, as without water");
        // Nothing above it, so it's the surface: its top is lowered.
        let top = water
            .iter()
            .map(|v| v.position()[1])
            .fold(f32::MIN, f32::max);
        assert_eq!(top, 100.0 + WATER_SURFACE);
    }

    #[test]
    fn no_face_between_two_cells_of_the_same_water_held_or_plain() {
        let (water, _) = mesh(|i| {
            waterlogged(i, (4, 100, 4), Fluid::Fresh);
            waterlogged(i, (5, 100, 4), Fluid::Fresh);
        });
        assert_eq!(water.len() / 4, 10, "two held");
        let (water, _) = mesh(|i| {
            waterlogged(i, (4, 100, 4), Fluid::Fresh);
            i.set(5, 100, 4, BlockId::Water(Fluid::Fresh), 0);
        });
        assert_eq!(water.len() / 4, 10, "held beside plain");
    }

    #[test]
    fn different_waters_show_a_face_where_they_meet() {
        let (water, _) = mesh(|i| {
            waterlogged(i, (4, 100, 4), Fluid::Fresh);
            waterlogged(i, (5, 100, 4), Fluid::Salt);
        });
        assert_eq!(water.len() / 4, 12);
    }

    #[test]
    fn a_river_draws_no_faces_inside_it_or_against_still_water() {
        use worldgen::flow::Flow;
        let river = |flow| BlockId::Water(Fluid::River(flow));
        // Two cells of a river bending: one water body, whatever the flows.
        let (water, _) = mesh(|i| {
            i.set(4, 100, 4, river(Flow::E), 0);
            i.set(5, 100, 4, river(Flow::Ne), 0);
        });
        assert_eq!(water.len() / 4, 10);
        // A river beside still fresh or salt water: no wall between them, either way
        // round (though TFC's `isSame` only goes one way).
        for still in [Fluid::Fresh, Fluid::Salt] {
            let (water, _) = mesh(|i| {
                i.set(4, 100, 4, river(Flow::E), 0);
                i.set(5, 100, 4, BlockId::Water(still), 0);
            });
            assert_eq!(water.len() / 4, 10, "{still:?}");
        }
        // Salt beside fresh still shows where they meet, from both sides.
        let (water, _) = mesh(|i| {
            i.set(4, 100, 4, BlockId::Water(Fluid::Salt), 0);
            i.set(5, 100, 4, BlockId::Water(Fluid::Fresh), 0);
        });
        assert_eq!(water.len() / 4, 12);
    }

    #[test]
    fn water_under_a_waterlogged_plant_is_not_the_surface() {
        let (water, _) = mesh(|i| {
            i.set(4, 99, 4, BlockId::Water(Fluid::Fresh), 0);
            waterlogged(i, (4, 100, 4), Fluid::Fresh);
        });
        assert_eq!(water.len() / 4, 10, "no faces between them");
        let ys: Vec<f32> = water.iter().map(|v| v.position()[1]).collect();
        assert!(
            !ys.contains(&(99.0 + WATER_SURFACE)),
            "the lower cell isn't lowered: the water goes on up"
        );
        assert!(
            ys.contains(&(100.0 + WATER_SURFACE)),
            "the plant's cell is the surface"
        );
    }

    #[test]
    fn the_ground_under_a_waterlogged_plant_still_shows() {
        let (water, rest) = mesh(|i| {
            i.set(4, 99, 4, BlockId::Stone, 0);
            waterlogged(i, (4, 100, 4), Fluid::Salt);
        });
        assert_eq!(rest.len() / 4, 6 + 4, "all of the stone, and the cross");
        assert_eq!(
            water.len() / 4,
            5,
            "the water's bottom is against the stone"
        );
    }

    #[test]
    fn a_plant_without_water_draws_no_water() {
        let (water, rest) = mesh(|i| i.set(4, 100, 4, GRASS, 0));
        assert!(water.is_empty());
        assert_eq!(rest.len() / 4, 4);
    }
}

#[cfg(test)]
mod parts_tests {
    use super::*;
    use crate::render::vertex::Vertex;
    use worldgen::{
        direction::{Direction, Directions},
        plants::{CreepingPlant, RotatablePlant},
    };

    /// The parts the mesher drew for one block at (4, 100, 4), maybe holding water: the
    /// look each of its quads came from, in order.
    fn drawn(block: BlockId, fluid: Option<Fluid>) -> Vec<&'static plants::PlantLook> {
        let mut input = MeshInput::new();
        input.set(4, 100, 4, block, 0);
        input.set_held_fluid(4, 100, 4, fluid);
        let mut looks = Vec::new();
        build_chunk_mesh(&input, |_, _, _, part, _| {
            if let Some(look) = part.look {
                looks.push(look);
            }
            Vertex::default()
        });
        // Four corners a quad.
        looks.into_iter().step_by(4).collect()
    }

    /// How many quads the model a look picks has, at any variant.
    fn quads_of(look: &plants::PlantLook) -> usize {
        look.variants[0].1[0].len()
    }

    #[test]
    fn a_creeping_plant_draws_a_part_on_each_face_it_clings_to() {
        let faces = Directions::only(Direction::Down).with(Direction::East, true);
        let block = BlockId::Creeping(CreepingPlant::Barnacles, faces);
        let parts = plants::creeping_parts(CreepingPlant::Barnacles, faces);
        let down = &parts.open[Direction::Down as usize];
        let east = &parts.open[Direction::East as usize];
        let looks = drawn(block, Some(Fluid::Salt));
        assert_eq!(looks.len(), quads_of(down) + quads_of(east));
        assert!(
            looks
                .iter()
                .all(|l| std::ptr::eq(*l, down) || std::ptr::eq(*l, east))
        );
    }

    #[test]
    fn an_anemone_is_open_only_in_salt_water() {
        let block = BlockId::Creeping(
            CreepingPlant::AnemoneGreen,
            Directions::only(Direction::Down),
        );
        let parts = plants::creeping_parts(CreepingPlant::AnemoneGreen, Directions::NONE);
        let open = &parts.open[0];
        let closed = &parts.closed[0];
        let all = |fluid, look: &plants::PlantLook| {
            let looks = drawn(block, fluid);
            !looks.is_empty() && looks.iter().all(|l| std::ptr::eq(*l, look))
        };
        assert!(all(Some(Fluid::Salt), open));
        assert!(all(None, closed));
        assert!(all(Some(Fluid::Fresh), closed));
    }

    #[test]
    fn a_starfish_draws_the_part_it_faces() {
        let block = BlockId::Rotatable(RotatablePlant::Starfish, Direction::Up);
        let parts = plants::rotatable_parts(RotatablePlant::Starfish, Direction::Up);
        let up = &parts.closed[Direction::Up as usize];
        let looks = drawn(block, None);
        assert_eq!(looks.len(), quads_of(up));
        assert!(looks.iter().all(|l| std::ptr::eq(*l, up)));
    }

    #[test]
    fn a_stem_with_no_joins_draws_nothing_and_flowers_draw_once() {
        assert!(drawn(BlockId::GiantKelp(Directions::NONE), Some(Fluid::Salt)).is_empty());
        let up_and_down = Directions::only(Direction::Down).with(Direction::Up, true);
        assert!(!drawn(BlockId::GiantKelp(up_and_down), Some(Fluid::Salt)).is_empty());
        let alive = drawn(
            BlockId::GiantKelpFlower(Direction::Up, 0),
            Some(Fluid::Salt),
        );
        let dead = drawn(
            BlockId::GiantKelpFlower(Direction::Up, 5),
            Some(Fluid::Salt),
        );
        assert!(!alive.is_empty() && !dead.is_empty());
        assert!(!std::ptr::eq(alive[0], dead[0]), "a dead flower looks dead");
    }
}

#[cfg(test)]
mod section_tests {
    use super::*;

    /// Every corner position a mesh build emits, in order.
    fn corners(build: impl FnOnce(&mut dyn FnMut([f32; 3]))) -> Vec<[f32; 3]> {
        let mut out = Vec::new();
        build(&mut |p| out.push(p));
        out
    }

    /// Every kind of block that looks at the cells round it, all jumbled up: each section
    /// meshed from a copy of just its own layers must neither read past them nor come out
    /// different.
    #[test]
    fn a_section_needs_only_its_own_layers_and_one_either_side() {
        use worldgen::wood::{Wood, WoodPart};
        const BLOCKS: [BlockId; 10] = [
            BlockId::Air,
            BlockId::Stone,
            BlockId::Wood(Wood::Oak, WoodPart::Leaves),
            BlockId::Wood(Wood::Oak, WoodPart::Leaves),
            BlockId::Wood(Wood::Oak, WoodPart::Leaves),
            BlockId::Water(Fluid::Fresh),
            BlockId::FlowingWater(Fluid::Fresh, 3),
            BlockId::FlowingLava(2),
            BlockId::Lava,
            BlockId::TreeRoots,
        ];
        let fill = |mut input: MeshInput| {
            for y in input.layers() {
                for z in -1..=CHUNK_Z as isize {
                    for x in -1..=CHUNK_X as isize {
                        let random = plants::column_hash(x as i32 + 999 * y as i32, z as i32, 7);
                        input.set(x, y, z, BLOCKS[random as usize % BLOCKS.len()], 0);
                    }
                }
            }
            input
        };
        let mesh = |input: &MeshInput, section| {
            corners(|f| {
                build_section_mesh(input, section, |p, _, _, _, _| {
                    f(p);
                    Vertex::default()
                });
            })
        };
        let whole = fill(MeshInput::new());
        for section in 0..SECTIONS {
            let own = fill(MeshInput::for_sections(1 << section));
            assert!(
                mesh(&own, section) == mesh(&whole, section),
                "section {section}"
            );
        }
    }

    #[test]
    fn a_chunks_sections_together_make_its_whole_mesh() {
        // A pillar of stone across two section boundaries, and water across one.
        let mut input = MeshInput::new();
        for y in 10..40 {
            input.set(3, y, 4, BlockId::Stone, 0);
        }
        for x in 6..9 {
            input.set(x, 31, 8, BlockId::Water(Fluid::Fresh), 0);
            input.set(x, 32, 8, BlockId::Water(Fluid::Fresh), 0);
        }
        let whole = corners(|f| {
            build_chunk_mesh(&input, |p, _, _, _, _| {
                f(p);
                Vertex::default()
            });
        });
        let mut by_section = Vec::new();
        for section in 0..SECTIONS {
            let mesh = corners(|f| {
                build_section_mesh(&input, section, |p, _, _, _, _| {
                    f(p);
                    Vertex::default()
                });
            });
            // Every corner of a section's mesh is in or on the edge of the section.
            let (lo, hi) = (
                (section * SECTION_HEIGHT) as f32,
                ((section + 1) * SECTION_HEIGHT) as f32,
            );
            assert!(
                mesh.iter().all(|p| p[1] >= lo && p[1] <= hi),
                "section {section}"
            );
            by_section.push(mesh);
        }
        let mut joined: Vec<[f32; 3]> = by_section.concat();
        let mut whole = whole;
        let key = |p: &[f32; 3]| p.map(|c| (c * 16.0) as i32);
        joined.sort_by_key(key);
        whole.sort_by_key(key);
        assert_eq!(joined, whole);
        assert!(
            !by_section[0].is_empty() && !by_section[1].is_empty() && !by_section[2].is_empty()
        );
        assert!(by_section[3..].iter().all(|m| m.is_empty()));
    }
}

#[cfg(test)]
mod flow_tests {
    use super::*;

    const WATER: BlockId = BlockId::Water(Fluid::Fresh);

    /// A stream running east from still water at x 4, along a stone floor, y 100.
    fn stream() -> MeshInput {
        let mut input = MeshInput::new();
        for x in 2..14 {
            for z in 3..8 {
                input.set(x, 99, z, BlockId::Stone, 0);
                if z != 5 {
                    input.set(x, 100, z, BlockId::Stone, 0);
                }
            }
        }
        input.set(3, 100, 5, BlockId::Stone, 0);
        input.set(4, 100, 5, WATER, 0);
        for level in 1..8 {
            let x = 12 - level as isize;
            input.set(x, 100, 5, BlockId::FlowingWater(Fluid::Fresh, level), 0);
        }
        input
    }

    #[test]
    fn a_streams_surface_slopes_without_steps() {
        let input = stream();
        let tops = |x| surface(&input, x, 100, 5).unwrap();
        for x in 4..11 {
            let ([[_, near], [_, far]], [[near2, _], [far2, _]]) = (tops(x), tops(x + 1));
            assert_eq!((near, far), (near2, far2), "between x {x} and the next");
            assert!(tops(x)[0][0] >= near, "downhill");
        }
        assert_eq!(
            tops(4)[0][0],
            WATER_SURFACE,
            "away from the stream it's flat"
        );
        assert!(tops(11)[0][1] < 0.1);
    }

    #[test]
    fn a_stream_runs_downhill_and_over_edges() {
        let mut input = stream();
        assert_eq!(current(&input, 6, 100, 5), Flow::E);
        // Over the edge at the end, south, into water below.
        input.set(8, 100, 6, BlockId::Air, 0);
        input.set(8, 99, 6, BlockId::FlowingWater(Fluid::Fresh, 8), 0);
        let turned = current(&input, 8, 100, 5);
        assert!(
            [Flow::Sse, Flow::Se, Flow::S].contains(&turned),
            "{turned:?}"
        );
        input.set(4, 102, 5, BlockId::FlowingWater(Fluid::Fresh, 8), 0);
        assert_eq!(current(&input, 4, 102, 5), Flow::None, "all open round it");
    }

    #[test]
    fn a_waterfall_is_full_height_and_lifts_the_pool_round_it() {
        let mut input = stream();
        input.set(6, 101, 5, BlockId::FlowingWater(Fluid::Fresh, 8), 0);
        assert_eq!(surface(&input, 6, 100, 5), None);
        assert_eq!(surface(&input, 7, 100, 5).unwrap()[0][0], 1.0);
    }

    #[test]
    fn flowing_lava_meets_still_lava_at_full_height_and_hides_its_side_there() {
        let mut input = MeshInput::new();
        input.set(4, 100, 5, BlockId::Lava, 0);
        input.set(5, 100, 5, BlockId::FlowingLava(6), 0);
        assert_eq!(surface(&input, 5, 100, 5).unwrap()[0][0], 1.0);
        let hidden = |block, face, x| face_hidden(&input, block, face, x, 100, 5);
        assert!(hidden(BlockId::FlowingLava(6), Face::NegX, 5));
        assert!(!hidden(BlockId::Lava, Face::PosX, 4));
    }

    #[test]
    fn flowing_water_shows_its_surface_under_a_ceiling() {
        let mut input = stream();
        input.set(8, 101, 5, BlockId::Stone, 0);
        let block = input.block(8, 100, 5);
        assert!(!face_hidden(&input, block, Face::PosY, 8, 100, 5));
        assert!(face_hidden(&input, block, Face::PosX, 8, 100, 5));
    }
}
