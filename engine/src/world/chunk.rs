//! Voxel data only. No meshing, no vertices, no wgpu: nothing in here should
//! import from mesh, mesher, vertex or renderer.

use worldgen::{
    decoration::ThinSpike,
    litter::StickShape,
    plants::{GrassHeight, GrassSpecies, Plant},
    rock::{Pebbles, Rock, RockCategory, RockForm, SpikePart},
    surface::ColumnClimate,
    wood::{Axis, Layers, MAX_FALLEN_LEAVES, Wood, WoodPart},
};

/// How a block is drawn, which also decides how it hides and lights its neighbours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderLayer {
    /// A full opaque cube: hides the faces of the blocks around it, blocks light and
    /// casts ambient occlusion. Drawn in the main pass.
    Solid,
    /// Fully opaque or fully see-through per pixel (grass blades): pixels below the
    /// alpha cutoff are thrown away, so it needs no blending and can go in the main pass.
    /// Hides nothing, lets light through, casts no AO.
    Cutout,
    /// Partly see-through (water): blended over what's behind it, in a second pass.
    /// Hides only faces of the same block (water doesn't draw faces against water).
    Translucent,
}

/// The shape a block's geometry takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Model {
    /// Six faces, each drawn unless a neighbour hides it.
    Cube,
    /// Two quads crossed diagonally through the block, seen from both sides: plants.
    Cross,
    /// Boxes smaller than the block, each drawn as six faces with the texture cut to
    /// its size: spikes, and later slabs, loose rocks and the like. Faces on the edge of
    /// the block are hidden by an opaque neighbour, like a cube's.
    Boxes(&'static [Cuboid]),
    /// A plant's model, baked from TFC's into quads: which one depends on where the plant
    /// is and the time of year (see `crate::blocks::plants`). Never hidden by its neighbours.
    Plant(Plant),
}

/// A box inside a block, as in a Minecraft block model: from one corner to the other,
/// in sixteenths of a block (0 to 16 on each axis), optionally turned about a vertical
/// line through `origin`, as a model's element `rotation` is (TFC's twigs and sticks lie
/// at 22.5 and 45 degrees).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cuboid {
    pub from: [f32; 3],
    pub to: [f32; 3],
    /// How far the box is turned about the y axis, in degrees (Minecraft's sign: a
    /// right-handed turn about +y). 0 for most boxes.
    pub angle: f32,
    /// The point it turns about, in sixteenths. Unused when `angle` is 0.
    pub origin: [f32; 3],
    /// Which part of the texture each face shows, in `Face::ALL` order, as a model's
    /// `faces` give it; `None` for a face the model leaves out, which isn't drawn. With
    /// no table (`None`), every face is drawn showing the part of the texture its
    /// position covers, as for a full block.
    pub faces: Option<[Option<FaceUv>; 6]>,
}

/// The part of a texture one face of a box shows (a model face's `uv` and `rotation`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceUv {
    /// `[u0, v0, u1, v1]`, in sixteenths of the texture: the corners of the rectangle.
    pub uv: [f32; 4],
    /// How far the rectangle is turned on the face, in degrees: 0, 90, 180 or 270.
    pub rotation: u16,
}

impl FaceUv {
    /// The texture coordinates (0 to 1) for a face's four corners, from where each corner
    /// sits on a full face's texture (`unit`, 0 or 1 on each axis: `Face::uvs`).
    pub fn corner_uvs(&self, unit: [[f32; 2]; 4]) -> [[f32; 2]; 4] {
        let [u0, v0, u1, v1] = self.uv.map(|v| v / 16.0);
        unit.map(|[su, sv]| {
            // Turn the corner's place on the rectangle a quarter at a time.
            let (mut a, mut b) = (su, sv);
            for _ in 0..(self.rotation / 90) % 4 {
                (a, b) = (b, 1.0 - a);
            }
            [u0 + (u1 - u0) * a, v0 + (v1 - v0) * b]
        })
    }
}

impl Cuboid {
    /// Where a point of the box ends up once the box is turned by its `angle` about its
    /// `origin`. In sixteenths, like the box. Unchanged if `angle` is 0.
    pub fn turn_point(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        if self.angle == 0.0 {
            return [x, y, z];
        }
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let (dx, dz) = (x - self.origin[0], z - self.origin[2]);
        // A right-handed turn about +y, as Minecraft's models use.
        [
            self.origin[0] + dx * cos + dz * sin,
            y,
            self.origin[2] - dx * sin + dz * cos,
        ]
    }

    /// The box turned a quarter-turn clockwise (seen from above) about the block's
    /// centre, `turns` times. A box with an `angle` keeps it, about its turned origin:
    /// turning about two vertical lines one after the other gives the same box either
    /// way round.
    pub fn turned(self, turns: u8) -> Cuboid {
        let mut c = self;
        for _ in 0..turns % 4 {
            // Clockwise from above: +x goes to +z, so (x, z) -> (16 - z, x).
            let (x0, z0, x1, z1) = (16.0 - c.to[2], c.from[0], 16.0 - c.from[2], c.to[0]);
            let origin = [16.0 - c.origin[2], c.origin[1], c.origin[0]];
            // The side faces move round with the box: +x becomes +z, +z becomes -x, -x
            // becomes -z, -z becomes +x. The top and bottom turn with it.
            let faces = c.faces.map(|[pos_x, neg_x, pos_y, neg_y, pos_z, neg_z]| {
                let spin = |f: Option<FaceUv>, by: u16| {
                    f.map(|f| FaceUv {
                        rotation: (f.rotation + by) % 360,
                        ..f
                    })
                };
                [
                    neg_z,
                    pos_z,
                    spin(pos_y, 90),
                    spin(neg_y, 270),
                    pos_x,
                    neg_x,
                ]
            });
            c = Cuboid {
                from: [x0, c.from[1], z0],
                to: [x1, c.to[1], z1],
                origin,
                faces,
                ..c
            };
        }
        c
    }
}

/// A square post `width` sixteenths across, centred, full height.
const fn post(width: f32) -> Cuboid {
    let low = 8.0 - width / 2.0;
    let high = 8.0 + width / 2.0;
    Cuboid {
        from: [low, 0.0, low],
        to: [high, 16.0, high],
        angle: 0.0,
        origin: [8.0, 8.0, 8.0],
        faces: None,
    }
}

/// TFC's rock spike models: posts 12, 8 and 4 sixteenths across.
pub const SPIKE_BASE: [Cuboid; 1] = [post(12.0)];
pub const SPIKE_MIDDLE: [Cuboid; 1] = [post(8.0)];
pub const SPIKE_TIP: [Cuboid; 1] = [post(4.0)];

/// Shorthand for the thin spike tables.
const fn cuboid(from: [f32; 3], to: [f32; 3]) -> Cuboid {
    Cuboid {
        from,
        to,
        angle: 0.0,
        origin: [8.0, 8.0, 8.0],
        faces: None,
    }
}

/// A box turned `angle` degrees about a vertical line through `origin`.
#[cfg(test)]
const fn turned_cuboid(from: [f32; 3], to: [f32; 3], angle: f32, origin: [f32; 3]) -> Cuboid {
    Cuboid {
        from,
        to,
        angle,
        origin,
        faces: None,
    }
}

/// A box with a texture rectangle for each face (or `None` for faces left out), turned
/// `angle` degrees about `origin` (0 for not turned).
const fn textured(
    from: [f32; 3],
    to: [f32; 3],
    angle: f32,
    origin: [f32; 3],
    faces: [Option<FaceUv>; 6],
) -> Cuboid {
    Cuboid {
        from,
        to,
        angle,
        origin,
        faces: Some(faces),
    }
}

/// Shorthand for the textured tables: a face's rectangle and turn.
const fn uv(uv: [f32; 4], rotation: u16) -> Option<FaceUv> {
    Some(FaceUv { uv, rotation })
}

/// TFC's twig model: a stick lying along z with a stub at each end, and two side
/// twigs at 45 degrees. Its faces show set parts of the bark and ring textures.
pub const TWIG: [Cuboid; 7] = [
    textured(
        [7.0, 0.0, 3.0],
        [9.0, 2.0, 13.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 6.0, 9.0, 16.0], 90),
            uv([5.0, 6.0, 7.0, 16.0], 90),
            uv([3.0, 3.0, 5.0, 13.0], 0),
            uv([0.0, 0.0, 2.0, 10.0], 0),
            uv([2.0, 4.0, 4.0, 6.0], 0),
            uv([11.0, 2.0, 13.0, 4.0], 0),
        ],
    ),
    textured(
        [8.0, 0.0, 2.0],
        [9.0, 2.0, 3.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([0.0, 0.0, 2.0, 1.0], 90),
            uv([3.0, 3.0, 5.0, 4.0], 90),
            uv([0.0, 13.0, 1.0, 14.0], 0),
            uv([0.0, 0.0, 1.0, 1.0], 0),
            None,
            uv([9.0, 2.0, 10.0, 4.0], 0),
        ],
    ),
    textured(
        [7.0, 0.0, 2.0],
        [8.0, 1.0, 3.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([0.0, 0.0, 1.0, 1.0], 90),
            uv([1.0, 13.0, 2.0, 14.0], 0),
            uv([0.0, 0.0, 1.0, 1.0], 0),
            None,
            uv([10.0, 5.0, 11.0, 6.0], 0),
        ],
    ),
    textured(
        [8.0, 0.0, 13.0],
        [9.0, 2.0, 14.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([0.0, 0.0, 2.0, 1.0], 90),
            uv([1.0, 1.0, 3.0, 2.0], 90),
            uv([4.0, 5.0, 5.0, 6.0], 0),
            uv([0.0, 0.0, 1.0, 1.0], 0),
            uv([2.0, 6.0, 3.0, 8.0], 0),
            None,
        ],
    ),
    textured(
        [13.0, 0.0, 16.0],
        [18.0, 1.0, 17.0],
        45.0,
        [1.0, 8.0, 24.0],
        [
            None,
            uv([0.0, 0.0, 1.0, 1.0], 90),
            uv([0.0, 0.0, 5.0, 1.0], 0),
            uv([0.0, 0.0, 5.0, 1.0], 0),
            uv([0.0, 0.0, 5.0, 1.0], 0),
            uv([0.0, 0.0, 5.0, 1.0], 0),
        ],
    ),
    textured(
        [6.0, 0.0, -5.0],
        [10.0, 1.0, -4.0],
        -45.0,
        [-5.0, 8.0, 3.0],
        [
            uv([0.0, 0.0, 1.0, 1.0], 90),
            None,
            uv([0.0, 0.0, 4.0, 1.0], 0),
            uv([0.0, 0.0, 4.0, 1.0], 0),
            uv([0.0, 0.0, 4.0, 1.0], 0),
            uv([0.0, 0.0, 4.0, 1.0], 0),
        ],
    ),
    textured(
        [7.0, 0.0, 13.0],
        [8.0, 1.0, 14.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([0.0, 0.0, 1.0, 1.0], 0),
            uv([1.0, 1.0, 2.0, 2.0], 0),
            uv([0.0, 0.0, 1.0, 1.0], 0),
            uv([1.0, 1.0, 2.0, 2.0], 0),
            None,
        ],
    ),
];
/// TFC's `stick1` model: one of four ways a stick lies on the ground. Its faces show
/// the strips of the stick texture that hold the stick.
pub const STICK_1: [Cuboid; 3] = [
    textured(
        [7.0, 0.0, 5.0],
        [16.0, 1.0, 6.0],
        45.0,
        [13.0, 8.0, 13.0],
        [
            uv([0.0, 1.0, 1.0, 2.0], 0),
            uv([0.0, 1.0, 1.0, 2.0], 0),
            uv([6.0, 1.0, 15.0, 2.0], 0),
            uv([0.0, 0.0, 9.0, 1.0], 0),
            uv([1.0, 2.0, 10.0, 3.0], 0),
            uv([0.0, 0.0, 9.0, 1.0], 0),
        ],
    ),
    textured(
        [6.0, 0.0, 6.0],
        [7.0, 0.9, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([0.0, 0.0, 3.0, 0.9], 0),
            uv([0.0, 0.0, 3.0, 0.9], 0),
            uv([1.0, 1.0, 4.0, 2.0], 90),
            uv([0.0, 0.0, 1.0, 3.0], 0),
            uv([0.0, 0.0, 1.0, 0.9], 0),
            uv([0.0, 1.0, 1.0, 1.9], 0),
        ],
    ),
    textured(
        [8.0, 0.0, 7.0],
        [12.0, 0.9, 8.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([0.0, 1.0, 1.0, 1.9], 0),
            uv([0.0, 0.0, 1.0, 0.9], 0),
            uv([11.0, 1.0, 15.0, 2.0], 0),
            uv([0.0, 0.0, 4.0, 1.0], 0),
            uv([2.0, 2.0, 6.0, 2.9], 0),
            uv([0.0, 0.0, 4.0, 0.9], 0),
        ],
    ),
];
/// TFC's `stick2` model: one of four ways a stick lies on the ground. Its faces show
/// the strips of the stick texture that hold the stick.
pub const STICK_2: [Cuboid; 2] = [
    textured(
        [7.0, 0.0, 5.0],
        [16.0, 1.0, 6.0],
        22.5,
        [13.0, 8.0, 13.0],
        [
            uv([0.0, 1.0, 1.0, 2.0], 0),
            uv([0.0, 1.0, 1.0, 2.0], 0),
            uv([6.0, 1.0, 15.0, 2.0], 0),
            uv([0.0, 0.0, 9.0, 1.0], 0),
            uv([1.0, 2.0, 10.0, 3.0], 0),
            uv([0.0, 0.0, 9.0, 1.0], 0),
        ],
    ),
    textured(
        [5.0, 0.0, 7.0],
        [6.0, 0.9, 10.0],
        -22.5,
        [14.0, 8.0, 14.0],
        [
            uv([0.0, 0.0, 3.0, 0.9], 0),
            uv([0.0, 0.0, 3.0, 0.9], 0),
            uv([1.0, 1.0, 4.0, 2.0], 90),
            uv([0.0, 0.0, 1.0, 3.0], 0),
            uv([0.0, 0.0, 1.0, 0.9], 0),
            uv([0.0, 1.0, 1.0, 1.9], 0),
        ],
    ),
];
/// TFC's `stick3` model: one of four ways a stick lies on the ground. Its faces show
/// the strips of the stick texture that hold the stick.
pub const STICK_3: [Cuboid; 3] = [
    textured(
        [1.0, 0.0, 8.0],
        [10.0, 1.0, 9.0],
        -22.5,
        [7.0, 8.0, 16.0],
        [
            uv([0.0, 1.0, 1.0, 2.0], 0),
            uv([0.0, 1.0, 1.0, 2.0], 0),
            uv([6.0, 1.0, 15.0, 2.0], 0),
            uv([0.0, 0.0, 9.0, 1.0], 0),
            uv([1.0, 2.0, 10.0, 3.0], 0),
            uv([0.0, 0.0, 9.0, 1.0], 0),
        ],
    ),
    textured(
        [11.0, 0.0, 8.0],
        [14.0, 0.9, 9.0],
        22.5,
        [8.0, 8.0, 17.0],
        [
            uv([0.0, 1.0, 1.0, 1.9], 0),
            uv([0.0, 0.0, 1.0, 0.9], 0),
            uv([1.0, 1.0, 4.0, 2.0], 180),
            uv([0.0, 0.0, 1.0, 3.0], 270),
            uv([0.0, 0.0, 3.0, 0.9], 0),
            uv([0.0, 0.0, 3.0, 0.9], 0),
        ],
    ),
    textured(
        [13.0, 0.0, 10.0],
        [16.0, 0.9, 11.0],
        22.5,
        [8.0, 8.0, 17.0],
        [
            uv([0.0, 1.0, 1.0, 1.9], 0),
            uv([0.0, 0.0, 1.0, 0.9], 0),
            uv([1.0, 1.0, 4.0, 2.0], 180),
            uv([0.0, 0.0, 1.0, 3.0], 270),
            uv([0.0, 0.0, 3.0, 0.9], 0),
            uv([0.0, 0.0, 3.0, 0.9], 0),
        ],
    ),
];
/// TFC's `stick4` model: one of four ways a stick lies on the ground. Its faces show
/// the strips of the stick texture that hold the stick.
pub const STICK_4: [Cuboid; 3] = [
    textured(
        [-1.0, 0.0, 6.0],
        [8.0, 1.0, 7.0],
        -45.0,
        [5.0, 8.0, 14.0],
        [
            uv([0.0, 1.0, 1.0, 2.0], 0),
            uv([0.0, 1.0, 1.0, 2.0], 0),
            uv([6.0, 1.0, 15.0, 2.0], 0),
            uv([5.0, 0.0, 14.0, 1.0], 0),
            uv([1.0, 2.0, 10.0, 3.0], 0),
            uv([0.0, 0.0, 9.0, 1.0], 0),
        ],
    ),
    textured(
        [10.0, 0.0, 8.0],
        [13.0, 0.9, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([0.0, 1.0, 1.0, 1.9], 0),
            uv([0.0, 0.0, 1.0, 0.9], 0),
            uv([1.0, 1.0, 4.0, 2.0], 180),
            uv([4.0, 0.0, 1.0, 1.0], 0),
            uv([0.0, 0.0, 3.0, 0.9], 0),
            uv([0.0, 0.0, 3.0, 0.9], 0),
        ],
    ),
    textured(
        [8.0, 0.0, 7.0],
        [9.0, 0.9, 12.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([0.0, 0.0, 5.0, 0.9], 0),
            uv([0.0, 0.0, 5.0, 0.9], 0),
            uv([1.0, 1.0, 6.0, 2.0], 90),
            uv([6.0, 0.0, 1.0, 1.0], 0),
            uv([0.0, 0.0, 1.0, 0.9], 0),
            uv([0.0, 1.0, 1.0, 1.9], 0),
        ],
    ),
];
/// TFC's pinecone model: a little stack of boxes, showing set parts of the stick
/// texture. Faces TFC leaves out (hidden between boxes) aren't drawn.
pub const PINECONE: [Cuboid; 7] = [
    textured(
        [7.0, 0.0, 5.0],
        [8.0, 1.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([3.0, 0.0, 8.0, 1.0], 0),
            uv([6.0, 0.0, 11.0, 1.0], 0),
            uv([3.0, 2.0, 8.0, 3.0], 90),
            uv([1.0, 1.0, 6.0, 2.0], 90),
            uv([2.0, 0.0, 3.0, 1.0], 0),
            uv([3.0, 0.0, 4.0, 1.0], 0),
        ],
    ),
    textured(
        [6.0, 0.0, 8.0],
        [7.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([6.0, 0.0, 7.0, 1.0], 0),
            uv([4.0, 1.0, 5.0, 2.0], 90),
            uv([1.0, 1.0, 2.0, 2.0], 90),
            uv([2.0, 0.0, 3.0, 1.0], 0),
            uv([3.0, 0.0, 4.0, 1.0], 0),
        ],
    ),
    textured(
        [8.0, 0.0, 8.0],
        [9.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([3.0, 0.0, 4.0, 1.0], 0),
            None,
            uv([4.0, 1.0, 5.0, 2.0], 90),
            uv([1.0, 1.0, 2.0, 2.0], 90),
            uv([2.0, 0.0, 3.0, 1.0], 0),
            uv([3.0, 0.0, 4.0, 1.0], 0),
        ],
    ),
    textured(
        [8.0, 0.0, 6.0],
        [9.5, 1.0, 7.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([3.0, 0.0, 4.0, 1.0], 0),
            None,
            uv([4.0, 1.0, 5.0, 2.5], 270),
            uv([1.0, 1.0, 2.0, 2.5], 270),
            uv([2.0, 0.0, 3.5, 1.0], 0),
            uv([3.0, 0.0, 4.5, 1.0], 0),
        ],
    ),
    textured(
        [5.5, 0.0, 6.0],
        [7.0, 1.0, 7.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([6.0, 0.0, 7.0, 1.0], 0),
            uv([4.0, 1.0, 5.0, 2.5], 90),
            uv([1.0, 1.0, 2.0, 2.5], 90),
            uv([2.0, 0.0, 3.5, 1.0], 0),
            uv([3.0, 0.0, 4.5, 1.0], 0),
        ],
    ),
    textured(
        [7.0, 1.0, 8.0],
        [8.0, 2.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([3.0, 0.0, 4.0, 1.0], 0),
            uv([6.0, 0.0, 7.0, 1.0], 0),
            uv([4.0, 1.0, 5.0, 2.0], 90),
            None,
            uv([2.0, 0.0, 3.0, 1.0], 0),
            uv([3.0, 0.0, 4.0, 1.0], 0),
        ],
    ),
    textured(
        [7.0, 1.0, 6.0],
        [8.0, 2.5, 7.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([3.0, 0.0, 4.0, 1.5], 0),
            uv([6.0, 0.0, 7.0, 1.5], 0),
            uv([4.0, 1.0, 5.0, 2.0], 90),
            None,
            uv([2.0, 0.0, 3.0, 1.5], 0),
            uv([3.0, 0.0, 4.0, 1.5], 0),
        ],
    ),
];

/// TFC's `thin_spike` model: a cluster of eight thin posts, full height.
pub const THIN_SPIKE: [Cuboid; 8] = [
    cuboid([4.0, 0.0, 11.0], [7.0, 16.0, 14.0]),
    cuboid([8.0, 0.0, 1.0], [11.0, 16.0, 4.0]),
    cuboid([4.0, 0.0, 4.0], [8.0, 16.0, 8.0]),
    cuboid([11.0, 0.0, 8.0], [14.0, 16.0, 11.0]),
    cuboid([9.5, 0.0, 4.5], [11.5, 16.0, 6.5]),
    cuboid([2.5, 0.0, 8.5], [4.5, 16.0, 10.5]),
    cuboid([3.5, 0.0, 1.5], [5.5, 16.0, 3.5]),
    cuboid([9.5, 0.0, 12.5], [11.5, 16.0, 14.5]),
];

/// TFC's `thin_spike_tip` model: the same eight posts, each narrowing in steps to a
/// point below.
pub const THIN_SPIKE_TIP: [Cuboid; 20] = [
    cuboid([5.0, 4.0, 12.0], [6.0, 8.0, 13.0]),
    cuboid([4.0, 12.0, 11.0], [7.0, 16.0, 14.0]),
    cuboid([4.5, 8.0, 11.5], [6.5, 12.0, 13.5]),
    cuboid([9.0, 4.0, 2.0], [10.0, 8.0, 3.0]),
    cuboid([8.0, 12.0, 1.0], [11.0, 16.0, 4.0]),
    cuboid([8.5, 8.0, 1.5], [10.5, 12.0, 3.5]),
    cuboid([5.0, 2.0, 5.0], [7.0, 7.0, 7.0]),
    cuboid([4.0, 11.0, 4.0], [8.0, 16.0, 8.0]),
    cuboid([4.5, 6.0, 4.5], [7.5, 11.0, 7.5]),
    cuboid([12.0, 5.0, 9.0], [13.0, 9.0, 10.0]),
    cuboid([11.0, 13.0, 8.0], [14.0, 16.0, 11.0]),
    cuboid([11.5, 9.0, 8.5], [13.5, 13.0, 10.5]),
    cuboid([10.0, 6.0, 5.0], [11.0, 12.0, 6.0]),
    cuboid([9.5, 12.0, 4.5], [11.5, 16.0, 6.5]),
    cuboid([3.0, 10.0, 9.0], [4.0, 14.0, 10.0]),
    cuboid([2.5, 14.0, 8.5], [4.5, 16.0, 10.5]),
    cuboid([4.0, 10.0, 2.0], [5.0, 13.0, 3.0]),
    cuboid([3.5, 13.0, 1.5], [5.5, 16.0, 3.5]),
    cuboid([10.0, 9.0, 13.0], [11.0, 14.0, 14.0]),
    cuboid([9.5, 14.0, 12.5], [11.5, 16.0, 14.5]),
];

const LOOSE_IGNEOUS_EXTRUSIVE_1: [Cuboid; 5] = [
    cuboid([6.0, 0.0, 5.0], [9.0, 1.0, 9.0]),
    cuboid([7.0, 1.0, 6.0], [10.0, 2.0, 9.0]),
    cuboid([7.0, 0.0, 9.0], [9.0, 1.0, 10.0]),
    cuboid([9.0, 0.0, 5.0], [10.0, 1.0, 10.0]),
    cuboid([10.0, 0.0, 5.0], [11.0, 1.0, 8.0]),
];
const LOOSE_IGNEOUS_EXTRUSIVE_2: [Cuboid; 10] = [
    cuboid([7.0, 0.0, 2.0], [10.0, 1.0, 7.0]),
    cuboid([7.0, 1.0, 4.0], [11.0, 2.0, 7.0]),
    cuboid([8.0, 0.0, 7.0], [10.0, 1.0, 8.0]),
    cuboid([10.0, 0.0, 3.0], [11.0, 1.0, 8.0]),
    cuboid([11.0, 0.0, 3.0], [12.0, 1.0, 6.0]),
    cuboid([3.0, 1.0, 8.0], [6.0, 2.0, 12.0]),
    cuboid([2.0, 0.0, 8.0], [5.0, 1.0, 12.0]),
    cuboid([5.0, 0.0, 8.0], [6.0, 1.0, 13.0]),
    cuboid([3.0, 0.0, 12.0], [5.0, 1.0, 13.0]),
    cuboid([6.0, 0.0, 8.0], [7.0, 1.0, 12.0]),
];
const LOOSE_IGNEOUS_EXTRUSIVE_3: [Cuboid; 10] = [
    cuboid([7.0, 0.0, 4.0], [10.0, 1.0, 11.0]),
    cuboid([7.0, 1.0, 6.0], [11.0, 2.0, 11.0]),
    cuboid([8.0, 0.0, 11.0], [10.0, 1.0, 12.0]),
    cuboid([10.0, 0.0, 5.0], [11.0, 1.0, 12.0]),
    cuboid([11.0, 0.0, 6.0], [12.0, 1.0, 10.0]),
    cuboid([3.0, 1.0, 6.0], [7.0, 2.0, 9.0]),
    cuboid([3.0, 0.0, 5.0], [7.0, 1.0, 8.0]),
    cuboid([2.0, 0.0, 8.0], [7.0, 1.0, 9.0]),
    cuboid([2.0, 0.0, 6.0], [3.0, 1.0, 8.0]),
    cuboid([3.0, 0.0, 9.0], [7.0, 1.0, 10.0]),
];
const LOOSE_IGNEOUS_INTRUSIVE_1: [Cuboid; 3] = [
    cuboid([5.0, 0.0, 6.0], [7.0, 2.0, 8.0]),
    cuboid([6.0, 0.0, 8.0], [10.0, 1.0, 10.0]),
    cuboid([6.0, 0.0, 7.0], [9.0, 2.0, 9.0]),
];
const LOOSE_IGNEOUS_INTRUSIVE_2: [Cuboid; 4] = [
    cuboid([5.0, 0.0, 5.0], [9.0, 2.0, 8.0]),
    cuboid([6.0, 0.0, 8.0], [10.0, 2.0, 11.0]),
    cuboid([4.0, 0.0, 7.0], [8.0, 1.0, 10.0]),
    cuboid([6.0, 0.0, 7.0], [9.0, 3.0, 9.0]),
];
const LOOSE_IGNEOUS_INTRUSIVE_3: [Cuboid; 4] = [
    cuboid([5.0, 0.0, 5.0], [10.0, 2.0, 9.0]),
    cuboid([6.0, 0.0, 9.0], [11.0, 2.0, 12.0]),
    cuboid([4.0, 0.0, 7.0], [8.0, 1.0, 10.0]),
    cuboid([6.0, 0.0, 7.0], [12.0, 3.0, 9.0]),
];
const LOOSE_METAMORPHIC_1: [Cuboid; 5] = [
    cuboid([6.0, 0.0, 6.0], [9.0, 1.0, 10.0]),
    cuboid([9.0, 0.0, 6.0], [10.0, 1.0, 9.0]),
    cuboid([5.0, 0.0, 5.0], [9.0, 1.0, 6.0]),
    cuboid([5.0, 0.0, 6.0], [6.0, 1.0, 9.0]),
    cuboid([6.0, 1.0, 5.0], [9.0, 2.0, 9.0]),
];
const LOOSE_METAMORPHIC_2: [Cuboid; 10] = [
    cuboid([3.0, 0.0, 10.0], [6.0, 1.0, 12.0]),
    cuboid([7.0, 0.0, 6.0], [10.0, 1.0, 9.0]),
    cuboid([8.0, 0.0, 5.0], [10.0, 1.0, 6.0]),
    cuboid([10.0, 0.0, 6.0], [11.0, 1.0, 8.0]),
    cuboid([8.0, 1.0, 6.0], [10.0, 2.0, 8.0]),
    cuboid([10.0, 0.0, 12.0], [11.0, 1.0, 14.0]),
    cuboid([9.0, 0.0, 13.0], [10.0, 1.0, 14.0]),
    cuboid([12.0, 0.0, 2.0], [14.0, 1.0, 4.0]),
    cuboid([14.0, 0.0, 9.0], [15.0, 1.0, 10.0]),
    cuboid([3.0, 0.0, 4.0], [5.0, 1.0, 6.0]),
];
const LOOSE_METAMORPHIC_3: [Cuboid; 7] = [
    cuboid([5.0, 0.0, 4.0], [11.0, 2.0, 10.0]),
    cuboid([5.0, 2.0, 5.0], [10.0, 3.0, 10.0]),
    cuboid([10.0, 2.0, 5.0], [11.0, 3.0, 9.0]),
    cuboid([6.0, 3.0, 6.0], [10.0, 4.0, 9.0]),
    cuboid([4.0, 0.0, 5.0], [5.0, 2.0, 9.0]),
    cuboid([11.0, 0.0, 5.0], [12.0, 1.0, 10.0]),
    cuboid([6.0, 0.0, 10.0], [10.0, 1.0, 11.0]),
];
const LOOSE_SEDIMENTARY_1: [Cuboid; 5] = [
    cuboid([4.0, 0.0, 5.0], [9.0, 1.0, 12.0]),
    cuboid([9.0, 0.0, 5.0], [11.0, 1.0, 11.0]),
    cuboid([5.0, 0.0, 4.0], [10.0, 1.0, 5.0]),
    cuboid([5.0, 1.0, 5.0], [10.0, 2.0, 10.0]),
    cuboid([5.0, 1.0, 10.0], [7.0, 2.0, 11.0]),
];
const LOOSE_SEDIMENTARY_2: [Cuboid; 7] = [
    cuboid([3.0, 0.0, 7.0], [9.0, 1.0, 13.0]),
    cuboid([4.0, 0.0, 6.0], [9.0, 1.0, 7.0]),
    cuboid([3.0, 1.0, 8.0], [8.0, 2.0, 12.0]),
    cuboid([9.0, 0.0, 7.0], [10.0, 1.0, 12.0]),
    cuboid([10.0, 0.0, 3.0], [13.0, 1.0, 5.0]),
    cuboid([1.0, 0.0, 2.0], [4.0, 1.0, 4.0]),
    cuboid([12.0, 0.0, 11.0], [14.0, 1.0, 13.0]),
];
const LOOSE_SEDIMENTARY_3: [Cuboid; 5] = [
    cuboid([4.0, 0.0, 2.0], [10.0, 1.0, 12.0]),
    cuboid([9.0, 0.0, 5.0], [12.0, 1.0, 11.0]),
    cuboid([5.0, 1.0, 3.0], [10.0, 3.0, 10.0]),
    cuboid([5.0, 1.0, 10.0], [7.0, 2.0, 11.0]),
    cuboid([10.0, 0.0, 2.0], [12.0, 2.0, 5.0]),
];

/// TFC's loose rock models, by the rock's category, then by how many stones: a few
/// lumps a sixteenth or two high.
static LOOSE_ROCKS: [[&[Cuboid]; 3]; 4] = [
    [
        &LOOSE_IGNEOUS_EXTRUSIVE_1,
        &LOOSE_IGNEOUS_EXTRUSIVE_2,
        &LOOSE_IGNEOUS_EXTRUSIVE_3,
    ],
    [
        &LOOSE_IGNEOUS_INTRUSIVE_1,
        &LOOSE_IGNEOUS_INTRUSIVE_2,
        &LOOSE_IGNEOUS_INTRUSIVE_3,
    ],
    [
        &LOOSE_METAMORPHIC_1,
        &LOOSE_METAMORPHIC_2,
        &LOOSE_METAMORPHIC_3,
    ],
    [
        &LOOSE_SEDIMENTARY_1,
        &LOOSE_SEDIMENTARY_2,
        &LOOSE_SEDIMENTARY_3,
    ],
];

/// The model for a rock's loose stones.
pub fn loose_rock_model(rock: Rock, pebbles: Pebbles) -> &'static [Cuboid] {
    let category = match rock.category() {
        RockCategory::IgneousExtrusive => 0,
        RockCategory::IgneousIntrusive => 1,
        RockCategory::Metamorphic => 2,
        RockCategory::Sedimentary => 3,
    };
    let count = match pebbles {
        Pebbles::One => 0,
        Pebbles::Two => 1,
        Pebbles::Three => 2,
    };
    LOOSE_ROCKS[category][count]
}

/// TFC's fallen leaves models, by layers: a full-width slab, 1/16 of a block deep for
/// one layer, then 2/16 more for each layer after (TFC's `fallen_leaves_height2` to
/// `_height14`).
pub static FALLEN_LEAVES: [[Cuboid; 1]; MAX_FALLEN_LEAVES as usize] = [
    [cuboid([0.0, 0.0, 0.0], [16.0, 1.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 4.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 6.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 8.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 10.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 12.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 14.0, 16.0])],
];

/// What a cell of the world is made of.
///
/// Most blocks are a single named kind. Rocks come in 21 types and many forms each (raw,
/// gravel, and every ore), so they're `Rock(rock, form)` rather than a separate name for
/// every combination. The enum is 3 bytes and `Copy`, stored once per cell in a chunk:
/// one byte for the rock, two for the form (a graded ore needs both its ore and its
/// grade), and every other block packed into rock values that are never used.
///
/// There are no fixed numbers any more: an enum carrying data can't be cast with `as`.
/// When blocks are saved to disk, that will need an explicit numbering function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockId {
    /// Empty space. Transparent, and the default contents of a new chunk.
    Air,
    /// The placeholder stone, until worldgen places real rock everywhere.
    Stone,
    Dirt,
    /// Dirt with grass on top. Tinted by the biome colour.
    Grass,
    /// A light source: opaque, and gives off full-strength block light.
    Lamp,
    /// The placeholder sand, until worldgen uses each rock's own sand.
    Sand,
    /// The placeholder gravel, until worldgen uses each rock's own gravel.
    Gravel,
    /// Translucent: drawn in the blended pass, and dims sky light with depth.
    Water,
    Snow,
    Ice,
    // Beach sands, by colour.
    YellowSand,
    RedSand,
    BrownSand,
    WhiteSand,
    PinkSand,
    BlackSand,
    GreenSand,
    // The sandstone under each colour of beach.
    YellowSandstone,
    RedSandstone,
    BrownSandstone,
    WhiteSandstone,
    PinkSandstone,
    BlackSandstone,
    GreenSandstone,
    /// Wet mud: sea floors and marshes.
    Mud,
    /// Mud dried hard: dry marshes and mud flats (TFC's hardened clay).
    DryMud,
    /// Salt crust on salt flats (TFC's halite).
    SaltedEarth,
    /// A tuft of grass: a cutout cross, tinted like the grass top.
    TallGrass,
    /// Coal, in seams underground.
    BituminousCoal,
    /// Softer, browner coal, in shallower seams.
    Lignite,
    /// Thin spikes of calcite hanging from cave ceilings. Cutout boxes.
    Calcite(ThinSpike),
    /// Icicles, drawn like calcite with the ice texture.
    Icicle(ThinSpike),
    /// One of the 21 rocks, in one of its forms (raw stone, gravel, an ore...).
    Rock(Rock, RockForm),
    /// Part of a tree: a log (solid), bark (solid), leaves (cutout, tinted by climate),
    /// or a twig on the ground (cutout boxes).
    Wood(Wood, WoodPart),
    /// A drift of a tree's fallen leaves on the ground: a slab of its leaves, deeper
    /// with more layers.
    FallenLeaves(Wood, Layers),
    /// A stick on the forest floor, in one of TFC's four shapes. Cutout boxes.
    Stick(StickShape),
    /// A pinecone on the floor of a cold forest. Cutout boxes.
    Pinecone,
    /// A tuft of one of TFC's short grasses, at one of four heights: a tinted cutout
    /// cross, nudged off the grid.
    ShortGrass(GrassSpecies, GrassHeight),
    /// A flower, fern or shrub: one of TFC's single-block plants, in cutout quads from its
    /// own model (see `crate::blocks::plants`).
    Plant(Plant),
}

impl BlockId {
    /// How the block is drawn, or `None` for `Air`, which isn't drawn at all.
    ///
    /// Every block is listed (no `_` arm), so adding a block means deciding this for it.
    pub fn render_layer(self) -> Option<RenderLayer> {
        use BlockId::*;
        Some(match self {
            Air => return None,
            Stone | Dirt | Grass | Lamp | Sand | Gravel | Snow | Ice => RenderLayer::Solid,
            Water => RenderLayer::Translucent,
            YellowSand | RedSand | BrownSand | WhiteSand | PinkSand | BlackSand | GreenSand => {
                RenderLayer::Solid
            }
            YellowSandstone | RedSandstone | BrownSandstone | WhiteSandstone | PinkSandstone
            | BlackSandstone | GreenSandstone => RenderLayer::Solid,
            Mud | DryMud | SaltedEarth | BituminousCoal | Lignite => RenderLayer::Solid,
            TallGrass | Calcite(_) | Icicle(_) | Stick(_) | Pinecone | ShortGrass(..)
            | Plant(_) => RenderLayer::Cutout,
            // Spikes are only partly in their cell, so like plants they hide nothing and
            // let light through. They're opaque where they are, which cutout handles.
            Rock(_, RockForm::Spike(_) | RockForm::Loose(_) | RockForm::MossyLoose(_)) => {
                RenderLayer::Cutout
            }
            Rock(..) => RenderLayer::Solid,
            // Leaves have holes you can see through, so they hide nothing and let light
            // through, like plants. Twigs and fallen leaves only partly fill their cell.
            Wood(_, WoodPart::Leaves | WoodPart::Twig) | FallenLeaves(..) => RenderLayer::Cutout,
            Wood(..) => RenderLayer::Solid,
        })
    }

    /// The shape of the block's geometry. Most blocks are cubes, so this one has a
    /// default arm.
    pub fn model(self) -> Model {
        match self {
            BlockId::TallGrass | BlockId::ShortGrass(..) => Model::Cross,
            BlockId::Plant(plant) => Model::Plant(plant),
            BlockId::Rock(_, RockForm::Spike(SpikePart::Base)) => Model::Boxes(&SPIKE_BASE),
            BlockId::Rock(_, RockForm::Spike(SpikePart::Middle)) => Model::Boxes(&SPIKE_MIDDLE),
            BlockId::Rock(_, RockForm::Spike(SpikePart::Tip)) => Model::Boxes(&SPIKE_TIP),
            BlockId::Calcite(ThinSpike::Pillar) | BlockId::Icicle(ThinSpike::Pillar) => {
                Model::Boxes(&THIN_SPIKE)
            }
            BlockId::Calcite(ThinSpike::Tip) | BlockId::Icicle(ThinSpike::Tip) => {
                Model::Boxes(&THIN_SPIKE_TIP)
            }
            BlockId::Rock(rock, RockForm::Loose(pebbles) | RockForm::MossyLoose(pebbles)) => {
                Model::Boxes(loose_rock_model(rock, pebbles))
            }
            BlockId::Stick(StickShape::One) => Model::Boxes(&STICK_1),
            BlockId::Stick(StickShape::Two) => Model::Boxes(&STICK_2),
            BlockId::Stick(StickShape::Three) => Model::Boxes(&STICK_3),
            BlockId::Stick(StickShape::Four) => Model::Boxes(&STICK_4),
            BlockId::Pinecone => Model::Boxes(&PINECONE),
            BlockId::Wood(_, WoodPart::Twig) => Model::Boxes(&TWIG),
            BlockId::FallenLeaves(_, layers) => {
                Model::Boxes(&FALLEN_LEAVES[layers.count() as usize - 1])
            }
            _ => Model::Cube,
        }
    }

    /// Whether each block of this kind is drawn turned a random quarter-turn, picked by
    /// where it is, so a field of them doesn't look stamped out (as Minecraft picks
    /// among a block's turned models). Loose rocks, twigs, sticks and pinecones.
    pub fn turns_randomly(self) -> bool {
        matches!(
            self,
            BlockId::Rock(_, RockForm::Loose(_) | RockForm::MossyLoose(_))
                | BlockId::Wood(_, WoodPart::Twig)
                | BlockId::Stick(_)
                | BlockId::Pinecone
        )
    }

    /// Whether the block is a full opaque cube: it stops light, casts ambient occlusion,
    /// and a face against it is never drawn. True exactly for the `Solid` layer.
    pub fn is_opaque(self) -> bool {
        self.render_layer() == Some(RenderLayer::Solid)
    }

    /// Whether this block, sitting in front of a face of `other`, hides that face.
    ///
    /// Solid blocks hide every face. Translucent blocks hide only faces of the same
    /// block, so water doesn't draw its insides but the seabed under it still shows.
    /// Air and cutout blocks hide nothing.
    ///
    /// * `other`: The block whose face it is.
    pub fn hides_face_of(self, other: BlockId) -> bool {
        match self.render_layer() {
            Some(RenderLayer::Solid) => true,
            Some(RenderLayer::Translucent) => self == other,
            Some(RenderLayer::Cutout) | None => false,
        }
    }

    /// Whether light passing down through this block dims with depth instead of
    /// falling at full strength: water (the translucent layer), and leaves. As in
    /// Minecraft, sunlight loses a level in each leaf it falls through, so a canopy
    /// is darker inside and shades the ground under it.
    pub fn dims_sky(self) -> bool {
        self.render_layer() == Some(RenderLayer::Translucent) || self.is_leaves()
    }

    /// Whether it's leaves, of any wood.
    pub fn is_leaves(self) -> bool {
        matches!(self, BlockId::Wood(_, WoodPart::Leaves))
    }

    /// Whether it darkens the corners of the faces next to it (ambient occlusion):
    /// opaque blocks, and leaves. Leaves let light through, but a canopy without
    /// occlusion is one flat colour: this gives it creases, as in Minecraft.
    pub fn casts_ao(self) -> bool {
        self.is_opaque() || self.is_leaves()
    }

    /// The block light level the block gives off, from 0 (none) to `MAX_LIGHT`.
    ///
    /// This is the level of the block's own cell, which then spreads outward and
    /// weakens by one for each block it travels.
    pub fn emission(self) -> u8 {
        match self {
            BlockId::Lamp => 15,
            _ => 0,
        }
    }

    /// Whether the block is drawn nudged off the centre of its cell, by up to a quarter
    /// of a block on x and z, picked by where it is (Minecraft's `OffsetType.XZ`), so a
    /// field of grass doesn't stand in rows. Grasses, and most plants (not shrubs or
    /// flowerbeds).
    pub fn offset_xz(self) -> bool {
        match self {
            BlockId::TallGrass | BlockId::ShortGrass(..) => true,
            BlockId::Plant(plant) => crate::blocks::plants::look(plant).offset,
            _ => false,
        }
    }

    /// Every block that isn't a rock, in declaration order (calcite and icicles in both
    /// their shapes).
    pub const SIMPLE: [BlockId; 35] = [
        BlockId::Air,
        BlockId::Stone,
        BlockId::Dirt,
        BlockId::Grass,
        BlockId::Lamp,
        BlockId::Sand,
        BlockId::Gravel,
        BlockId::Water,
        BlockId::Snow,
        BlockId::Ice,
        BlockId::YellowSand,
        BlockId::RedSand,
        BlockId::BrownSand,
        BlockId::WhiteSand,
        BlockId::PinkSand,
        BlockId::BlackSand,
        BlockId::GreenSand,
        BlockId::YellowSandstone,
        BlockId::RedSandstone,
        BlockId::BrownSandstone,
        BlockId::WhiteSandstone,
        BlockId::PinkSandstone,
        BlockId::BlackSandstone,
        BlockId::GreenSandstone,
        BlockId::Mud,
        BlockId::DryMud,
        BlockId::SaltedEarth,
        BlockId::TallGrass,
        BlockId::BituminousCoal,
        BlockId::Lignite,
        BlockId::Calcite(ThinSpike::Pillar),
        BlockId::Calcite(ThinSpike::Tip),
        BlockId::Icicle(ThinSpike::Pillar),
        BlockId::Icicle(ThinSpike::Tip),
        BlockId::Pinecone,
    ];

    /// Every part of a tree, in order: a log along each axis, bark, leaves, a twig.
    pub const WOOD_PARTS: [WoodPart; 6] = [
        WoodPart::Log(Axis::X),
        WoodPart::Log(Axis::Y),
        WoodPart::Log(Axis::Z),
        WoodPart::Bark,
        WoodPart::Leaves,
        WoodPart::Twig,
    ];

    /// Every block: the simple ones, then every rock in every form, ores included, then
    /// every wood in every part, every wood's fallen leaves at every depth, the sticks,
    /// the short grasses, and the plants.
    pub fn all() -> impl Iterator<Item = BlockId> {
        let rocks = Rock::ALL
            .into_iter()
            .flat_map(|rock| RockForm::all().map(move |form| BlockId::Rock(rock, form)));
        let woods = Wood::ALL.into_iter().flat_map(|wood| {
            BlockId::WOOD_PARTS
                .into_iter()
                .map(move |part| BlockId::Wood(wood, part))
        });
        let fallen = Wood::ALL.into_iter().flat_map(|wood| {
            Layers::ALL
                .into_iter()
                .map(move |layers| BlockId::FallenLeaves(wood, layers))
        });
        let sticks = StickShape::ALL.into_iter().map(BlockId::Stick);
        let grasses = GrassSpecies::ALL.into_iter().flat_map(|s| {
            GrassHeight::ALL
                .into_iter()
                .map(move |h| BlockId::ShortGrass(s, h))
        });
        let plants = Plant::ALL.into_iter().map(BlockId::Plant);
        BlockId::SIMPLE
            .into_iter()
            .chain(rocks)
            .chain(woods)
            .chain(fallen)
            .chain(sticks)
            .chain(grasses)
            .chain(plants)
    }
}

/// Width of a chunk, in blocks, along x.
pub const CHUNK_X: usize = 16;
/// Height of a chunk, in blocks, along y.
pub const CHUNK_Y: usize = 384;
/// Depth of a chunk, in blocks, along z.
pub const CHUNK_Z: usize = 16;

/// A chunk's position in chunk coordinates (not blocks): chunk [1, 0, 0]
/// covers world blocks x = 16..32 when CHUNK_X is 16.
pub type ChunkPos = [i32; 3];

/// A fixed-size block of the world: `CHUNK_X` x `CHUNK_Y` x `CHUNK_Z` cells, plus the
/// climate of each of its `CHUNK_X` x `CHUNK_Z` columns.
///
/// Positions inside a chunk are local, from 0 up to (but not including) the chunk
/// size on each axis. Converting from world positions is done by
/// `world::split_world_pos`.
#[derive(Clone)]
pub struct Chunk {
    /// One block per cell, laid out by [`Chunk::index`].
    blocks: Vec<BlockId>,
    /// One climate per column, x fastest. It colours grass and leaves.
    climates: Vec<ColumnClimate>,
}

impl Chunk {
    /// Creates a chunk of all `Air`.
    pub fn new() -> Self {
        Self::filled(BlockId::Air)
    }

    /// Creates a chunk with every cell set to `block`. Every column starts with a mild
    /// climate ([`ColumnClimate::MILD`]).
    ///
    /// * `block`: The block to fill the chunk with.
    pub fn filled(block: BlockId) -> Self {
        Self {
            blocks: vec![block; CHUNK_X * CHUNK_Y * CHUNK_Z],
            climates: vec![ColumnClimate::MILD; CHUNK_X * CHUNK_Z],
        }
    }

    /// Where a local position lives in `blocks`.
    ///
    /// x varies fastest, so loops should nest z outermost and x innermost to walk
    /// memory in order. Doesn't check the range: callers do.
    ///
    /// * `x`, `y`, `z`: The local position.
    fn index(x: usize, y: usize, z: usize) -> usize {
        x + CHUNK_X * (y + CHUNK_Y * z)
    }

    /// Reads the block at a local position.
    ///
    /// * `x`, `y`, `z`: The local position.
    ///
    /// Returns `None` if the position is outside the chunk.
    pub fn get(&self, x: usize, y: usize, z: usize) -> Option<BlockId> {
        if x < CHUNK_X && y < CHUNK_Y && z < CHUNK_Z {
            Some(self.blocks[Self::index(x, y, z)])
        } else {
            None
        }
    }

    /// Writes the block at a local position.
    ///
    /// * `x`, `y`, `z`: The local position.
    /// * `block`: The block to put there.
    ///
    /// # Panics
    ///
    /// Panics if the position is outside the chunk: writing outside a chunk is a
    /// bug, not a normal case.
    pub fn set(&mut self, x: usize, y: usize, z: usize, block: BlockId) {
        assert!(
            x < CHUNK_X && y < CHUNK_Y && z < CHUNK_Z,
            "set out of range"
        );
        self.blocks[Self::index(x, y, z)] = block;
    }

    /// A column's climate.
    ///
    /// * `x`, `z`: The column, local.
    ///
    /// # Panics
    ///
    /// Panics if the column is outside the chunk.
    pub fn climate(&self, x: usize, z: usize) -> ColumnClimate {
        assert!(x < CHUNK_X && z < CHUNK_Z, "climate out of range");
        self.climates[x + CHUNK_X * z]
    }

    /// Sets a column's climate.
    ///
    /// * `x`, `z`: The column, local.
    /// * `climate`: Its climate.
    ///
    /// # Panics
    ///
    /// Panics if the column is outside the chunk.
    pub fn set_climate(&mut self, x: usize, z: usize, climate: ColumnClimate) {
        assert!(x < CHUNK_X && z < CHUNK_Z, "set_climate out of range");
        self.climates[x + CHUNK_X * z] = climate;
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use std::collections::HashSet;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    // BlockId: the list

    /// Never called: it's here so adding a block is a compile error until you've
    /// looked at this file. Add the new variant here *and* to `BlockId::SIMPLE`
    /// (bumping its length), unless it carries data like `Rock`.
    #[allow(dead_code)]
    fn simple_must_list_every_block(b: BlockId) {
        use BlockId::*;
        match b {
            Air | Stone | Dirt | Grass | Lamp | Sand | Gravel | Water | Snow | Ice | YellowSand
            | RedSand | BrownSand | WhiteSand | PinkSand | BlackSand | GreenSand
            | YellowSandstone | RedSandstone | BrownSandstone | WhiteSandstone | PinkSandstone
            | BlackSandstone | GreenSandstone | Mud | DryMud | SaltedEarth | TallGrass
            | BituminousCoal | Lignite | Pinecone => {}
            Calcite(_) | Icicle(_) => {}
            Rock(..) | Wood(..) | FallenLeaves(..) | Stick(_) | ShortGrass(..) | Plant(_) => {}
        }
    }

    #[test]
    fn simple_lists_every_non_rock_block_once() {
        let unique: HashSet<BlockId> = BlockId::SIMPLE.into_iter().collect();
        assert_eq!(
            unique.len(),
            BlockId::SIMPLE.len(),
            "a block is listed twice"
        );
        for block in BlockId::SIMPLE {
            assert!(!matches!(block, BlockId::Rock(..)), "{block:?} is a rock");
        }
    }

    #[test]
    fn all_is_the_simple_blocks_then_every_rock_in_every_form() {
        let all: Vec<BlockId> = BlockId::all().collect();
        let rocks = Rock::ALL.len() * RockForm::all().count();
        let woods = Wood::ALL.len() * BlockId::WOOD_PARTS.len();
        let fallen = Wood::ALL.len() * Layers::ALL.len();
        let sticks = StickShape::ALL.len();
        let grasses = GrassSpecies::ALL.len() * GrassHeight::ALL.len();
        let plants = Plant::ALL.len();
        assert_eq!(
            all.len(),
            BlockId::SIMPLE.len() + rocks + woods + fallen + sticks + grasses + plants
        );
        assert_eq!(all[..BlockId::SIMPLE.len()], BlockId::SIMPLE);
        let unique: HashSet<BlockId> = all.iter().copied().collect();
        assert_eq!(unique.len(), all.len(), "a block appears twice");
    }

    #[test]
    fn a_block_is_three_bytes() {
        // One byte for the rock, two for its form (a graded ore is an ore and a grade).
        // Every other block fits in rock values that are never used, so needs no more.
        assert_eq!(std::mem::size_of::<BlockId>(), 3);
    }

    // BlockId: how it's drawn

    #[test]
    fn only_air_has_no_layer() {
        for block in BlockId::all() {
            assert_eq!(
                block.render_layer().is_none(),
                block == BlockId::Air,
                "{block:?}"
            );
        }
    }

    #[test]
    fn every_rock_but_spikes_and_loose_stones_is_a_solid_cube() {
        let solid_rock = |b: &BlockId| {
            matches!(b, BlockId::Rock(..))
                && !matches!(
                    b,
                    BlockId::Rock(
                        _,
                        RockForm::Spike(_) | RockForm::Loose(_) | RockForm::MossyLoose(_)
                    )
                )
        };
        for block in BlockId::all().filter(solid_rock) {
            assert_eq!(block.render_layer(), Some(RenderLayer::Solid), "{block:?}");
            assert_eq!(block.model(), Model::Cube, "{block:?}");
        }
    }

    #[test]
    fn opaque_means_solid() {
        for block in BlockId::all() {
            assert_eq!(
                block.is_opaque(),
                block.render_layer() == Some(RenderLayer::Solid),
                "{block:?}"
            );
        }
        assert!(BlockId::Stone.is_opaque());
        assert!(!BlockId::Air.is_opaque());
        assert!(!BlockId::Water.is_opaque(), "you can see through water");
        assert!(
            !BlockId::TallGrass.is_opaque(),
            "light passes through grass"
        );
    }

    #[test]
    fn what_hides_what() {
        use BlockId::*;
        assert!(Stone.hides_face_of(Grass));
        assert!(!Air.hides_face_of(Stone));
        assert!(
            !TallGrass.hides_face_of(Grass),
            "the grass block under a tuft keeps its top"
        );
        assert!(!TallGrass.hides_face_of(TallGrass));
        assert!(
            Water.hides_face_of(Water),
            "no faces between two water cells"
        );
        assert!(!Water.hides_face_of(Sand), "the seabed shows through water");
        assert!(Sand.hides_face_of(Water));
    }

    #[test]
    fn spikes_are_boxes_that_hide_nothing() {
        let tip = BlockId::Rock(Rock::Basalt, RockForm::Spike(SpikePart::Tip));
        assert_eq!(tip.model(), Model::Boxes(&SPIKE_TIP));
        assert_eq!(tip.render_layer(), Some(RenderLayer::Cutout));
        assert!(!tip.is_opaque() && !tip.hides_face_of(BlockId::Stone));
        assert_eq!(
            BlockId::Icicle(ThinSpike::Tip).model(),
            Model::Boxes(&THIN_SPIKE_TIP)
        );
        // Thinner going down the spike.
        let width = |c: &Cuboid| c.to[0] - c.from[0];
        assert!(
            width(&SPIKE_BASE[0]) > width(&SPIKE_MIDDLE[0])
                && width(&SPIKE_MIDDLE[0]) > width(&SPIKE_TIP[0])
        );
    }

    #[test]
    fn every_box_is_inside_its_block() {
        // Turned boxes can start outside the block and turn into it, and may poke a
        // little past its edge, as TFC's twigs do: those are checked once turned, with a
        // sixteenth of slack.
        for block in BlockId::all() {
            if let Model::Boxes(boxes) = block.model() {
                for c in boxes {
                    for axis in 0..3 {
                        assert!(c.from[axis] < c.to[axis], "{block:?} {c:?}");
                    }
                    for corner in 0..8 {
                        let pick = |axis: usize| {
                            if corner >> axis & 1 == 0 {
                                c.from[axis]
                            } else {
                                c.to[axis]
                            }
                        };
                        let p = c.turn_point([pick(0), pick(1), pick(2)]);
                        let slack = if c.angle == 0.0 { 0.0 } else { 1.0 };
                        for v in p {
                            assert!(
                                (-slack..=16.0 + slack).contains(&v),
                                "{block:?} {c:?} -> {p:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn face_rectangles_map_onto_the_corners() {
        let full = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        let strip = FaceUv {
            uv: [0.0, 0.0, 16.0, 2.0],
            rotation: 0,
        };
        assert_eq!(
            strip.corner_uvs(full),
            [[0.0, 0.125], [1.0, 0.125], [1.0, 0.0], [0.0, 0.0]]
        );
        // A turn keeps the same rectangle, starting from another corner.
        let turned = FaceUv {
            rotation: 90,
            ..strip
        }
        .corner_uvs(full);
        let mut a = turned.to_vec();
        let mut b = strip.corner_uvs(full).to_vec();
        a.sort_by(|x, y| x.partial_cmp(y).unwrap());
        b.sort_by(|x, y| x.partial_cmp(y).unwrap());
        assert_eq!(a, b);
        assert_ne!(turned, strip.corner_uvs(full));
        assert_eq!(
            FaceUv {
                rotation: 360,
                ..strip
            }
            .corner_uvs(full),
            strip.corner_uvs(full)
        );
    }

    #[test]
    fn a_quarter_turn_moves_each_face_round() {
        let box_ = PINECONE[1];
        let once = box_.turned(1);
        let (before, after) = (box_.faces.unwrap(), once.faces.unwrap());
        assert_eq!(after[4], before[0], "+x is now +z");
        assert_eq!(after[1], before[4], "+z is now -x");
        assert_eq!(box_.turned(4), box_, "and all the way round");
    }

    #[test]
    fn turning_a_point_turns_it_about_the_origin() {
        let c = turned_cuboid([0.0; 3], [1.0; 3], 90.0, [8.0, 8.0, 8.0]);
        let p = c.turn_point([16.0, 3.0, 8.0]);
        assert!(
            (p[0] - 8.0).abs() < 1e-5 && (p[2] - 0.0).abs() < 1e-5 && p[1] == 3.0,
            "{p:?}"
        );
        assert_eq!(
            cuboid([0.0; 3], [1.0; 3]).turn_point([3.0, 4.0, 5.0]),
            [3.0, 4.0, 5.0]
        );
        // A quarter-turn of the whole box keeps its own angle, about a turned origin.
        let t = c.turned(1);
        assert_eq!((t.angle, t.origin), (90.0, [8.0, 8.0, 8.0]));
    }

    #[test]
    fn plants_are_crosses_and_everything_else_cubes() {
        assert_eq!(BlockId::TallGrass.model(), Model::Cross);
        for block in BlockId::all() {
            if block.render_layer() == Some(RenderLayer::Solid) {
                assert_eq!(block.model(), Model::Cube, "{block:?}");
            }
        }
    }

    #[test]
    fn logs_and_bark_are_solid_and_leaves_are_cutout_cubes() {
        for wood in Wood::ALL {
            assert_eq!(
                BlockId::Wood(wood, WoodPart::Log(Axis::X)).render_layer(),
                Some(RenderLayer::Solid)
            );
            assert_eq!(
                BlockId::Wood(wood, WoodPart::Bark).render_layer(),
                Some(RenderLayer::Solid)
            );
            let leaves = BlockId::Wood(wood, WoodPart::Leaves);
            assert_eq!(leaves.render_layer(), Some(RenderLayer::Cutout));
            assert_eq!(leaves.model(), Model::Cube);
            assert!(!leaves.is_opaque());
        }
    }

    #[test]
    fn only_water_and_leaves_dim_sky_light() {
        for block in BlockId::all() {
            let expected =
                block == BlockId::Water || matches!(block, BlockId::Wood(_, WoodPart::Leaves));
            assert_eq!(block.dims_sky(), expected, "{block:?}");
        }
    }

    #[test]
    fn opaque_blocks_and_leaves_cast_ambient_occlusion() {
        for block in BlockId::all() {
            assert_eq!(
                block.casts_ao(),
                block.is_opaque() || block.is_leaves(),
                "{block:?}"
            );
        }
        assert!(BlockId::Wood(Wood::Oak, WoodPart::Leaves).casts_ao());
        assert!(!BlockId::TallGrass.casts_ao());
    }

    #[test]
    fn the_forest_floor_is_cutout_boxes() {
        let loose = BlockId::Rock(Rock::Granite, RockForm::Loose(Pebbles::Two));
        let twig = BlockId::Wood(Wood::Oak, WoodPart::Twig);
        let leaves = |n| BlockId::FallenLeaves(Wood::Oak, Layers::from_count(n));
        for block in [loose, twig, leaves(1), leaves(7)] {
            assert_eq!(block.render_layer(), Some(RenderLayer::Cutout), "{block:?}");
            assert!(matches!(block.model(), Model::Boxes(_)), "{block:?}");
            assert!(!block.casts_ao() && !block.dims_sky(), "{block:?}");
        }
        assert!(loose.turns_randomly() && twig.turns_randomly() && !leaves(3).turns_randomly());
        for block in [
            BlockId::Stick(StickShape::Three),
            BlockId::Pinecone,
            BlockId::Rock(Rock::Shale, RockForm::MossyLoose(Pebbles::One)),
        ] {
            assert_eq!(block.render_layer(), Some(RenderLayer::Cutout), "{block:?}");
            assert!(
                matches!(block.model(), Model::Boxes(_)) && block.turns_randomly(),
                "{block:?}"
            );
        }
        // Deeper drifts are taller.
        let top = |b: BlockId| match b.model() {
            Model::Boxes(boxes) => boxes[0].to[1],
            _ => unreachable!(),
        };
        assert!(top(leaves(1)) < top(leaves(2)) && top(leaves(6)) < top(leaves(7)));
        // Granite is intrusive; basalt extrusive: different shapes.
        assert_ne!(
            BlockId::Rock(Rock::Granite, RockForm::Loose(Pebbles::One)).model(),
            BlockId::Rock(Rock::Basalt, RockForm::Loose(Pebbles::One)).model()
        );
    }

    #[test]
    fn four_quarter_turns_come_back_round() {
        for c in TWIG.iter().chain(LOOSE_SEDIMENTARY_2.iter()) {
            assert_eq!(c.turned(4), *c);
            let once = c.turned(1);
            for axis in 0..3 {
                assert!(once.from[axis] < once.to[axis], "{c:?} -> {once:?}");
            }
            // A turn keeps the box's size, swapping its width and depth.
            assert_eq!(once.to[0] - once.from[0], c.to[2] - c.from[2]);
            assert_eq!(once.to[1] - once.from[1], c.to[1] - c.from[1]);
        }
    }

    #[test]
    fn only_lamps_give_off_light() {
        for block in BlockId::all() {
            let expected = if block == BlockId::Lamp { 15 } else { 0 };
            assert_eq!(block.emission(), expected, "{block:?}");
        }
    }

    // Chunk layout

    #[test]
    fn index_gives_every_cell_its_own_slot() {
        // A wrong stride (CHUNK_X where CHUNK_Y belongs, say) makes two cells
        // share a slot or runs past the end; this catches both.
        let len = CHUNK_X * CHUNK_Y * CHUNK_Z;
        let mut seen = vec![false; len];
        for z in 0..CHUNK_Z {
            for y in 0..CHUNK_Y {
                for x in 0..CHUNK_X {
                    let i = Chunk::index(x, y, z);
                    assert!(i < len, "({x}, {y}, {z}) -> {i} is past the end");
                    assert!(!seen[i], "({x}, {y}, {z}) -> {i} is already taken");
                    seen[i] = true;
                }
            }
        }
    }

    #[test]
    fn x_varies_fastest_then_y_then_z() {
        // The doc tells callers to loop z, y, x for memory order; this pins it.
        assert_eq!(Chunk::index(1, 0, 0), 1);
        assert_eq!(Chunk::index(0, 1, 0), CHUNK_X);
        assert_eq!(Chunk::index(0, 0, 1), CHUNK_X * CHUNK_Y);
    }

    // Chunk contents

    const FAR_CORNER: (usize, usize, usize) = (CHUNK_X - 1, CHUNK_Y - 1, CHUNK_Z - 1);

    #[test]
    fn a_new_chunk_is_all_air() {
        let c = Chunk::new();
        let (x, y, z) = FAR_CORNER;
        assert_eq!(c.get(0, 0, 0), Some(BlockId::Air));
        assert_eq!(c.get(x, y, z), Some(BlockId::Air));
    }

    #[test]
    fn filled_sets_every_cell() {
        let c = Chunk::filled(BlockId::Stone);
        let (x, y, z) = FAR_CORNER;
        assert_eq!(c.get(0, 0, 0), Some(BlockId::Stone));
        assert_eq!(c.get(x, y, z), Some(BlockId::Stone));
    }

    #[test]
    fn set_changes_only_its_own_cell() {
        let mut c = Chunk::new();
        c.set(3, 70, 9, BlockId::Grass);
        assert_eq!(c.get(3, 70, 9), Some(BlockId::Grass));
        // The neighbours along every axis, including the ones a wrong stride would hit.
        for (x, y, z) in [
            (2, 70, 9),
            (4, 70, 9),
            (3, 69, 9),
            (3, 71, 9),
            (3, 70, 8),
            (3, 70, 10),
        ] {
            assert_eq!(c.get(x, y, z), Some(BlockId::Air), "({x}, {y}, {z})");
        }
    }

    #[test]
    fn an_ore_round_trips_through_a_chunk() {
        use worldgen::ore::{Grade, Metal, Ore};
        let mut c = Chunk::new();
        let rich = BlockId::Rock(
            Rock::Basalt,
            RockForm::Ore(Ore::Graded(Metal::NativeCopper, Grade::Rich)),
        );
        let poor = BlockId::Rock(
            Rock::Basalt,
            RockForm::Ore(Ore::Graded(Metal::NativeCopper, Grade::Poor)),
        );
        c.set(1, 2, 3, rich);
        assert_eq!(c.get(1, 2, 3), Some(rich));
        assert_ne!(c.get(1, 2, 3), Some(poor));
        assert!(rich.is_opaque());
    }

    #[test]
    fn a_rock_round_trips_through_a_chunk() {
        let mut c = Chunk::new();
        let granite = BlockId::Rock(Rock::Granite, RockForm::Raw);
        c.set(5, 10, 5, granite);
        assert_eq!(c.get(5, 10, 5), Some(granite));
        assert_ne!(
            c.get(5, 10, 5),
            Some(BlockId::Rock(Rock::Granite, RockForm::Gravel))
        );
    }

    #[test]
    fn columns_keep_their_own_climate() {
        let mut c = Chunk::new();
        assert_eq!(c.climate(15, 15), ColumnClimate::MILD);
        let cold = ColumnClimate {
            temperature: -12.0,
            rainfall: 80.0,
            rain_variance: 0.3,
        };
        c.set_climate(3, 9, cold);
        assert_eq!(c.climate(3, 9), cold);
        assert_eq!(
            c.climate(9, 3),
            ColumnClimate::MILD,
            "x and z aren't swapped"
        );
    }

    #[test]
    fn the_far_corner_is_inside_the_chunk() {
        let mut c = Chunk::new();
        let (x, y, z) = FAR_CORNER;
        c.set(x, y, z, BlockId::Lamp);
        assert_eq!(c.get(x, y, z), Some(BlockId::Lamp));
    }

    #[test]
    fn get_is_none_one_past_the_edge_on_each_axis() {
        let c = Chunk::new();
        assert_eq!(c.get(CHUNK_X, 0, 0), None);
        assert_eq!(c.get(0, CHUNK_Y, 0), None);
        assert_eq!(c.get(0, 0, CHUNK_Z), None);
    }

    #[test]
    fn set_panics_one_past_the_edge_on_each_axis() {
        for (x, y, z) in [(CHUNK_X, 0, 0), (0, CHUNK_Y, 0), (0, 0, CHUNK_Z)] {
            let mut c = Chunk::new();
            let result = catch_unwind(AssertUnwindSafe(|| c.set(x, y, z, BlockId::Stone)));
            assert!(result.is_err(), "set({x}, {y}, {z}) should panic");
        }
    }
}
