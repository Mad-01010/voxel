//! The shapes of the blocks that aren't full cubes, as boxes ([`Cuboid`]) the way a
//! Minecraft block model's elements are: rock spikes, calcite and icicles, loose rocks,
//! fallen leaves, twigs, sticks, pinecones and small ore pieces. Most come from TFC's
//! model JSON.
//!
//! Which block uses which shape is `BlockId::model`, in the parent module.

use worldgen::{
    ore::Metal,
    rock::{Pebbles, Rock, RockCategory},
    wood::MAX_FALLEN_LEAVES,
};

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

/// The snow layers' boxes, 1 to 7 layers: an eighth of a block each (Minecraft's
/// `snow_height2` to `snow_height14` models).
pub static SNOW_LAYERS: [[Cuboid; 1]; 7] = [
    [cuboid([0.0, 0.0, 0.0], [16.0, 2.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 4.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 6.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 8.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 10.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 12.0, 16.0])],
    [cuboid([0.0, 0.0, 0.0], [16.0, 14.0, 16.0])],
];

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

// ---- small ore pieces ----
//
// TFC's `groundcover/<metal>` models, one shape per metal, textured with the small ore
// item's texture. Converted from the JSON as they are: each element's `from`, `to`,
// `rotation` (always about y) and its faces' `uv` and `rotation`, faces in `Face::ALL`
// order (east, west, up, down, south, north).

/// TFC's small native copper (`groundcover/native_copper`).
pub const SMALL_NATIVE_COPPER: [Cuboid; 7] = [
    textured(
        [5.0, 0.0, 7.0],
        [10.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([4.0, 6.0, 5.0, 7.0], 0),
            uv([12.0, 7.0, 14.0, 8.0], 0),
            uv([6.0, 8.0, 11.0, 10.0], 0),
            uv([5.0, 5.0, 10.0, 7.0], 0),
            uv([6.0, 4.0, 11.0, 5.0], 0),
            uv([4.0, 6.0, 9.0, 7.0], 0),
        ],
    ),
    textured(
        [5.0, 1.0, 8.0],
        [10.0, 2.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([6.0, 8.0, 7.0, 9.0], 0),
            uv([7.0, 5.0, 8.0, 6.0], 0),
            uv([5.0, 9.0, 10.0, 10.0], 180),
            None,
            uv([6.0, 6.0, 11.0, 7.0], 0),
            uv([6.0, 7.0, 11.0, 8.0], 0),
        ],
    ),
    textured(
        [7.0, 1.0, 9.0],
        [10.0, 2.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([4.0, 6.0, 5.0, 7.0], 0),
            uv([7.0, 6.0, 8.0, 7.0], 0),
            uv([4.0, 6.0, 7.0, 7.0], 0),
            None,
            uv([6.0, 6.0, 9.0, 7.0], 0),
            None,
        ],
    ),
    textured(
        [5.0, 1.0, 7.0],
        [8.0, 2.0, 8.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([6.0, 8.0, 7.0, 9.0], 0),
            uv([7.0, 6.0, 8.0, 7.0], 0),
            uv([10.0, 7.0, 13.0, 8.0], 180),
            None,
            None,
            uv([6.0, 8.0, 9.0, 9.0], 0),
        ],
    ),
    textured(
        [7.0, 0.0, 9.0],
        [10.0, 1.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([4.0, 6.0, 5.0, 7.0], 0),
            uv([10.0, 11.0, 11.0, 12.0], 0),
            None,
            uv([5.0, 5.0, 8.0, 6.0], 0),
            uv([4.0, 12.0, 7.0, 13.0], 0),
            None,
        ],
    ),
    textured(
        [6.0, 0.0, 6.0],
        [9.0, 1.0, 7.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([4.0, 6.0, 5.0, 7.0], 0),
            uv([6.0, 6.0, 7.0, 7.0], 0),
            uv([7.0, 4.0, 10.0, 5.0], 0),
            uv([5.0, 5.0, 8.0, 6.0], 0),
            None,
            uv([5.0, 6.0, 8.0, 7.0], 0),
        ],
    ),
    textured(
        [10.0, 0.0, 8.0],
        [11.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([4.0, 6.0, 5.0, 7.0], 0),
            None,
            uv([4.0, 6.0, 5.0, 7.0], 0),
            uv([5.0, 5.0, 6.0, 6.0], 0),
            uv([6.0, 6.0, 7.0, 7.0], 0),
            uv([6.0, 7.0, 7.0, 8.0], 0),
        ],
    ),
];

/// TFC's small native gold (`groundcover/native_gold`).
pub const SMALL_NATIVE_GOLD: [Cuboid; 7] = [
    textured(
        [7.0, 0.0, 7.0],
        [10.0, 1.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([8.0, 4.0, 11.0, 5.0], 0),
            uv([8.0, 5.0, 11.0, 6.0], 0),
            uv([6.0, 6.0, 9.0, 9.0], 0),
            uv([9.0, 3.0, 12.0, 6.0], 0),
            uv([10.0, 4.0, 13.0, 5.0], 0),
            uv([9.0, 5.0, 12.0, 6.0], 0),
        ],
    ),
    textured(
        [7.0, 1.0, 7.0],
        [10.0, 2.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([8.0, 6.0, 10.0, 7.0], 0),
            uv([6.0, 6.0, 8.0, 7.0], 0),
            uv([7.0, 6.0, 10.0, 8.0], 0),
            None,
            uv([8.0, 5.0, 11.0, 6.0], 0),
            uv([9.0, 5.0, 12.0, 6.0], 0),
        ],
    ),
    textured(
        [8.0, 1.0, 9.0],
        [10.0, 2.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 5.0, 8.0, 6.0], 0),
            uv([6.0, 6.0, 7.0, 7.0], 0),
            uv([9.0, 4.0, 11.0, 5.0], 0),
            None,
            uv([10.0, 4.0, 12.0, 5.0], 0),
            None,
        ],
    ),
    textured(
        [6.0, 1.0, 8.0],
        [7.0, 2.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([6.0, 6.0, 7.0, 7.0], 0),
            uv([7.0, 6.0, 8.0, 7.0], 0),
            None,
            uv([10.0, 4.0, 11.0, 5.0], 0),
            uv([9.0, 5.0, 10.0, 6.0], 0),
        ],
    ),
    textured(
        [7.0, 1.0, 6.0],
        [8.0, 2.0, 7.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 5.0, 8.0, 6.0], 0),
            uv([6.0, 6.0, 7.0, 7.0], 0),
            uv([6.0, 5.0, 7.0, 6.0], 0),
            None,
            None,
            uv([7.0, 5.0, 8.0, 6.0], 0),
        ],
    ),
    textured(
        [7.0, 0.0, 6.0],
        [9.0, 1.0, 7.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 5.0, 8.0, 6.0], 0),
            None,
            uv([4.0, 7.0, 6.0, 8.0], 0),
            uv([5.0, 6.0, 7.0, 7.0], 0),
            None,
            uv([7.0, 5.0, 9.0, 6.0], 0),
        ],
    ),
    textured(
        [6.0, 0.0, 6.0],
        [7.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([6.0, 6.0, 9.0, 7.0], 0),
            uv([5.0, 6.0, 6.0, 9.0], 0),
            uv([5.0, 6.0, 6.0, 9.0], 0),
            uv([10.0, 4.0, 11.0, 5.0], 0),
            uv([10.0, 5.0, 11.0, 6.0], 0),
        ],
    ),
];

/// TFC's small native silver (`groundcover/native_silver`).
pub const SMALL_NATIVE_SILVER: [Cuboid; 6] = [
    textured(
        [7.0, 0.0, 7.0],
        [9.0, 1.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([8.0, 10.0, 11.0, 11.0], 0),
            uv([9.0, 12.0, 12.0, 13.0], 0),
            uv([6.0, 4.0, 8.0, 7.0], 0),
            uv([3.0, 4.0, 5.0, 7.0], 0),
            uv([8.0, 6.0, 10.0, 7.0], 0),
            uv([11.0, 4.0, 13.0, 5.0], 0),
        ],
    ),
    textured(
        [6.0, 1.0, 7.0],
        [9.0, 2.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([8.0, 10.0, 10.0, 11.0], 0),
            uv([9.0, 12.0, 11.0, 13.0], 0),
            uv([8.0, 8.0, 11.0, 10.0], 0),
            None,
            uv([8.0, 6.0, 11.0, 7.0], 0),
            uv([8.0, 6.0, 11.0, 7.0], 0),
        ],
    ),
    textured(
        [5.0, 0.0, 7.0],
        [7.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([9.0, 12.0, 11.0, 13.0], 0),
            uv([6.0, 4.0, 8.0, 6.0], 0),
            uv([3.0, 4.0, 5.0, 6.0], 0),
            uv([8.0, 6.0, 10.0, 7.0], 0),
            uv([8.0, 5.0, 10.0, 6.0], 0),
        ],
    ),
    textured(
        [4.0, 0.0, 7.0],
        [5.0, 1.0, 8.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([9.0, 12.0, 10.0, 13.0], 0),
            uv([6.0, 3.0, 7.0, 4.0], 0),
            uv([3.0, 4.0, 4.0, 5.0], 0),
            uv([8.0, 6.0, 9.0, 7.0], 0),
            uv([8.0, 5.0, 9.0, 6.0], 0),
        ],
    ),
    textured(
        [9.0, 0.0, 8.0],
        [10.0, 1.0, 11.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([8.0, 10.0, 11.0, 11.0], 0),
            uv([9.0, 12.0, 12.0, 13.0], 0),
            uv([7.0, 8.0, 8.0, 11.0], 0),
            uv([3.0, 4.0, 4.0, 7.0], 0),
            uv([8.0, 6.0, 9.0, 7.0], 0),
            uv([8.0, 5.0, 9.0, 6.0], 0),
        ],
    ),
    textured(
        [8.0, 1.0, 9.0],
        [10.0, 2.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([8.0, 10.0, 9.0, 11.0], 0),
            uv([9.0, 12.0, 10.0, 13.0], 0),
            uv([6.0, 4.0, 8.0, 5.0], 0),
            None,
            uv([8.0, 6.0, 10.0, 7.0], 0),
            uv([8.0, 5.0, 10.0, 6.0], 0),
        ],
    ),
];

/// TFC's small hematite (`groundcover/hematite`).
pub const SMALL_HEMATITE: [Cuboid; 4] = [
    textured(
        [6.0, 0.0, 6.0],
        [12.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 2.0, 10.0, 3.0], 0),
            uv([6.0, 6.0, 9.0, 7.0], 0),
            uv([3.0, 9.0, 9.0, 12.0], 0),
            uv([5.0, 6.0, 11.0, 9.0], 0),
            uv([4.0, 6.0, 10.0, 7.0], 0),
            uv([5.0, 12.0, 11.0, 13.0], 0),
        ],
    ),
    textured(
        [7.0, 1.0, 6.0],
        [11.0, 2.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 2.0, 10.0, 3.0], 0),
            uv([7.0, 6.0, 10.0, 7.0], 0),
            uv([8.0, 6.0, 12.0, 9.0], 0),
            None,
            uv([5.0, 8.0, 9.0, 9.0], 0),
            uv([5.0, 11.0, 9.0, 12.0], 0),
        ],
    ),
    textured(
        [7.0, 0.0, 5.0],
        [11.0, 1.0, 6.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 2.0, 8.0, 3.0], 0),
            uv([6.0, 6.0, 7.0, 7.0], 0),
            uv([7.0, 8.0, 11.0, 9.0], 0),
            uv([5.0, 6.0, 9.0, 7.0], 0),
            None,
            uv([5.0, 11.0, 9.0, 12.0], 0),
        ],
    ),
    textured(
        [7.0, 0.0, 9.0],
        [10.0, 1.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 2.0, 8.0, 3.0], 0),
            uv([6.0, 6.0, 7.0, 7.0], 0),
            uv([8.0, 12.0, 11.0, 13.0], 0),
            uv([5.0, 6.0, 8.0, 7.0], 0),
            uv([4.0, 6.0, 7.0, 7.0], 0),
            None,
        ],
    ),
];

/// TFC's small cassiterite (`groundcover/cassiterite`).
pub const SMALL_CASSITERITE: [Cuboid; 3] = [
    textured(
        [8.0, 0.0, 6.0],
        [10.0, 1.0, 9.0],
        0.0,
        [16.0, 8.0, 16.0],
        [
            uv([4.0, 5.0, 7.0, 7.0], 0),
            uv([4.0, 6.0, 7.0, 8.0], 0),
            uv([5.0, 6.0, 7.0, 9.0], 0),
            uv([10.0, 10.0, 12.0, 13.0], 0),
            uv([8.0, 8.0, 10.0, 9.0], 0),
            uv([11.0, 7.0, 13.0, 9.0], 0),
        ],
    ),
    textured(
        [6.0, 0.0, 5.0],
        [8.0, 2.0, 8.0],
        0.0,
        [14.0, 8.0, 15.0],
        [
            uv([4.0, 5.0, 7.0, 7.0], 0),
            uv([4.0, 6.0, 7.0, 8.0], 0),
            uv([9.0, 4.0, 11.0, 7.0], 0),
            uv([10.0, 10.0, 12.0, 13.0], 0),
            uv([8.0, 8.0, 10.0, 10.0], 0),
            uv([11.0, 7.0, 13.0, 9.0], 0),
        ],
    ),
    textured(
        [5.0, 0.0, 8.0],
        [8.0, 1.0, 10.0],
        0.0,
        [14.0, 8.0, 18.0],
        [
            uv([4.0, 5.0, 7.0, 7.0], 0),
            uv([4.0, 6.0, 7.0, 8.0], 0),
            uv([9.0, 7.0, 12.0, 9.0], 0),
            uv([10.0, 10.0, 12.0, 13.0], 0),
            uv([8.0, 8.0, 11.0, 9.0], 0),
            uv([11.0, 7.0, 13.0, 9.0], 0),
        ],
    ),
];

/// TFC's small bismuthinite (`groundcover/bismuthinite`).
pub const SMALL_BISMUTHINITE: [Cuboid; 5] = [
    textured(
        [7.0, 0.0, 6.0],
        [12.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 6.0, 10.0, 7.0], 0),
            uv([9.0, 5.0, 12.0, 6.0], 0),
            uv([6.0, 6.0, 11.0, 9.0], 0),
            uv([6.0, 9.0, 11.0, 12.0], 0),
            uv([6.0, 7.0, 11.0, 8.0], 0),
            uv([6.0, 12.0, 11.0, 13.0], 0),
        ],
    ),
    textured(
        [7.0, 1.0, 6.0],
        [11.0, 2.0, 8.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 6.0, 9.0, 7.0], 0),
            uv([9.0, 5.0, 11.0, 6.0], 0),
            uv([8.0, 4.0, 12.0, 6.0], 0),
            None,
            uv([6.0, 7.0, 10.0, 8.0], 0),
            uv([6.0, 12.0, 10.0, 13.0], 0),
        ],
    ),
    textured(
        [6.0, 0.0, 5.0],
        [7.0, 1.0, 8.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([9.0, 5.0, 12.0, 6.0], 0),
            uv([7.0, 6.0, 8.0, 9.0], 0),
            uv([6.0, 9.0, 7.0, 12.0], 0),
            uv([6.0, 7.0, 7.0, 8.0], 0),
            uv([6.0, 12.0, 7.0, 13.0], 0),
        ],
    ),
    textured(
        [7.0, 0.0, 5.0],
        [9.0, 1.0, 6.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 6.0, 8.0, 7.0], 0),
            None,
            uv([10.0, 5.0, 12.0, 6.0], 0),
            uv([6.0, 9.0, 8.0, 10.0], 0),
            None,
            uv([6.0, 12.0, 8.0, 13.0], 0),
        ],
    ),
    textured(
        [9.0, 0.0, 9.0],
        [11.0, 1.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 6.0, 8.0, 7.0], 0),
            uv([9.0, 5.0, 10.0, 6.0], 0),
            uv([6.0, 6.0, 8.0, 7.0], 0),
            uv([6.0, 9.0, 8.0, 10.0], 0),
            uv([6.0, 7.0, 8.0, 8.0], 0),
            None,
        ],
    ),
];

/// TFC's small garnierite (`groundcover/garnierite`).
pub const SMALL_GARNIERITE: [Cuboid; 4] = [
    textured(
        [8.0, 0.0, 4.0],
        [14.0, 1.0, 5.0],
        22.5,
        [18.0, 8.0, 13.0],
        [
            uv([5.0, 11.0, 6.0, 12.0], 0),
            uv([7.0, 9.0, 8.0, 10.0], 0),
            uv([5.0, 10.0, 11.0, 11.0], 0),
            uv([7.0, 9.0, 13.0, 10.0], 0),
            uv([4.0, 12.0, 10.0, 13.0], 0),
            uv([5.0, 11.0, 11.0, 12.0], 0),
        ],
    ),
    textured(
        [9.0, 0.0, 5.0],
        [12.0, 1.0, 6.0],
        22.5,
        [18.0, 8.0, 13.0],
        [
            uv([5.0, 11.0, 6.0, 12.0], 0),
            uv([7.0, 9.0, 8.0, 10.0], 0),
            uv([5.0, 10.0, 8.0, 11.0], 0),
            uv([7.0, 9.0, 13.0, 10.0], 0),
            uv([5.0, 9.0, 8.0, 10.0], 0),
            None,
        ],
    ),
    textured(
        [11.0, 0.0, 3.0],
        [13.0, 1.0, 4.0],
        22.5,
        [18.0, 8.0, 13.0],
        [
            uv([5.0, 11.0, 6.0, 12.0], 0),
            uv([7.0, 9.0, 8.0, 10.0], 0),
            uv([5.0, 10.0, 7.0, 11.0], 0),
            uv([7.0, 9.0, 13.0, 10.0], 0),
            None,
            uv([4.0, 12.0, 6.0, 13.0], 0),
        ],
    ),
    textured(
        [10.0, 1.0, 4.0],
        [13.0, 2.0, 5.0],
        22.5,
        [18.0, 8.0, 13.0],
        [
            uv([5.0, 11.0, 6.0, 12.0], 0),
            uv([7.0, 9.0, 8.0, 10.0], 0),
            uv([5.0, 10.0, 8.0, 11.0], 0),
            None,
            uv([5.0, 11.0, 8.0, 12.0], 0),
            uv([4.0, 12.0, 6.0, 13.0], 0),
        ],
    ),
];

/// TFC's small malachite (`groundcover/malachite`).
pub const SMALL_MALACHITE: [Cuboid; 6] = [
    textured(
        [6.0, 0.0, 5.0],
        [8.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([9.0, 4.0, 13.0, 5.0], 0),
            uv([7.0, 9.0, 9.0, 13.0], 0),
            uv([7.0, 4.0, 9.0, 8.0], 0),
            uv([9.0, 9.0, 11.0, 10.0], 0),
            uv([7.0, 5.0, 9.0, 6.0], 0),
        ],
    ),
    textured(
        [8.0, 0.0, 5.0],
        [9.0, 1.0, 11.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 4.0, 13.0, 5.0], 0),
            uv([8.0, 3.0, 14.0, 4.0], 0),
            uv([7.0, 9.0, 8.0, 15.0], 0),
            uv([7.0, 4.0, 8.0, 10.0], 0),
            uv([9.0, 7.0, 10.0, 8.0], 0),
            uv([7.0, 8.0, 8.0, 9.0], 0),
        ],
    ),
    textured(
        [8.0, 1.0, 5.0],
        [9.0, 2.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([9.0, 4.0, 14.0, 5.0], 0),
            uv([9.0, 4.0, 14.0, 5.0], 0),
            uv([9.0, 8.0, 10.0, 13.0], 0),
            None,
            uv([9.0, 9.0, 10.0, 10.0], 0),
            uv([7.0, 9.0, 8.0, 10.0], 0),
        ],
    ),
    textured(
        [7.0, 1.0, 5.0],
        [8.0, 2.0, 8.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([9.0, 4.0, 12.0, 5.0], 0),
            uv([7.0, 9.0, 8.0, 12.0], 0),
            None,
            uv([9.0, 9.0, 10.0, 10.0], 0),
            uv([7.0, 9.0, 8.0, 10.0], 0),
        ],
    ),
    textured(
        [6.0, 1.0, 6.0],
        [7.0, 2.0, 8.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([9.0, 4.0, 11.0, 5.0], 0),
            uv([7.0, 9.0, 8.0, 11.0], 0),
            None,
            uv([9.0, 9.0, 10.0, 10.0], 0),
            uv([7.0, 9.0, 8.0, 10.0], 0),
        ],
    ),
    textured(
        [9.0, 0.0, 7.0],
        [10.0, 1.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([9.0, 4.0, 12.0, 5.0], 0),
            None,
            uv([7.0, 9.0, 8.0, 12.0], 0),
            uv([7.0, 4.0, 8.0, 7.0], 0),
            uv([9.0, 9.0, 10.0, 10.0], 0),
            uv([7.0, 9.0, 8.0, 10.0], 0),
        ],
    ),
];

/// TFC's small magnetite (`groundcover/magnetite`).
pub const SMALL_MAGNETITE: [Cuboid; 3] = [
    textured(
        [6.0, 0.0, 7.0],
        [9.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([9.0, 7.0, 11.0, 8.0], 0),
            uv([9.0, 8.0, 11.0, 9.0], 0),
            uv([7.0, 7.0, 10.0, 9.0], 0),
            uv([9.0, 6.0, 12.0, 8.0], 0),
            uv([8.0, 6.0, 11.0, 7.0], 0),
            uv([8.0, 6.0, 11.0, 7.0], 0),
        ],
    ),
    textured(
        [7.0, 1.0, 7.0],
        [9.0, 2.0, 8.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([9.0, 7.0, 10.0, 8.0], 0),
            uv([9.0, 8.0, 10.0, 9.0], 0),
            uv([8.0, 5.0, 10.0, 6.0], 0),
            None,
            uv([8.0, 6.0, 10.0, 7.0], 0),
            uv([8.0, 6.0, 10.0, 7.0], 0),
        ],
    ),
    textured(
        [7.0, 0.0, 6.0],
        [9.0, 1.0, 7.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([9.0, 7.0, 10.0, 8.0], 0),
            uv([9.0, 8.0, 10.0, 9.0], 0),
            uv([11.0, 6.0, 13.0, 7.0], 0),
            uv([9.0, 6.0, 11.0, 7.0], 0),
            None,
            uv([8.0, 6.0, 10.0, 7.0], 0),
        ],
    ),
];

/// TFC's small limonite (`groundcover/limonite`).
pub const SMALL_LIMONITE: [Cuboid; 4] = [
    textured(
        [6.0, 0.0, 6.0],
        [10.0, 1.0, 9.0],
        0.0,
        [7.0, 8.0, 8.0],
        [
            uv([6.0, 9.0, 9.0, 10.0], 0),
            uv([5.0, 8.0, 8.0, 9.0], 0),
            uv([5.0, 7.0, 9.0, 10.0], 0),
            uv([5.0, 7.0, 9.0, 9.0], 0),
            uv([4.0, 6.0, 8.0, 7.0], 0),
            uv([6.0, 7.0, 10.0, 8.0], 0),
        ],
    ),
    textured(
        [7.0, 1.0, 7.0],
        [9.0, 2.0, 9.0],
        0.0,
        [7.0, 8.0, 8.0],
        [
            uv([6.0, 9.0, 8.0, 10.0], 0),
            uv([5.0, 8.0, 7.0, 9.0], 0),
            uv([5.0, 5.0, 7.0, 7.0], 0),
            None,
            uv([4.0, 6.0, 6.0, 7.0], 0),
            uv([6.0, 7.0, 8.0, 8.0], 0),
        ],
    ),
    textured(
        [7.0, 0.0, 9.0],
        [9.0, 1.0, 10.0],
        0.0,
        [7.0, 8.0, 8.0],
        [
            uv([6.0, 9.0, 7.0, 10.0], 0),
            uv([5.0, 8.0, 6.0, 9.0], 0),
            uv([5.0, 7.0, 7.0, 8.0], 0),
            uv([5.0, 7.0, 7.0, 8.0], 0),
            uv([4.0, 6.0, 6.0, 7.0], 0),
            None,
        ],
    ),
    textured(
        [9.0, 0.0, 5.0],
        [10.0, 1.0, 6.0],
        0.0,
        [17.0, 8.0, 13.0],
        [
            uv([10.0, 7.0, 11.0, 8.0], 0),
            uv([4.0, 8.0, 5.0, 9.0], 0),
            uv([6.0, 10.0, 7.0, 11.0], 0),
            uv([4.0, 10.0, 5.0, 11.0], 0),
            None,
            uv([8.0, 8.0, 9.0, 9.0], 0),
        ],
    ),
];

/// TFC's small sphalerite (`groundcover/sphalerite`).
pub const SMALL_SPHALERITE: [Cuboid; 3] = [
    textured(
        [7.0, 0.0, 7.0],
        [10.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([4.0, 8.0, 6.0, 9.0], 0),
            uv([5.0, 6.0, 7.0, 7.0], 0),
            uv([3.0, 12.0, 6.0, 14.0], 0),
            uv([3.0, 5.0, 6.0, 7.0], 0),
            uv([6.0, 10.0, 9.0, 11.0], 0),
            uv([5.0, 14.0, 8.0, 15.0], 0),
        ],
    ),
    textured(
        [7.0, 1.0, 7.0],
        [9.0, 2.0, 8.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([4.0, 8.0, 5.0, 9.0], 0),
            uv([5.0, 6.0, 6.0, 7.0], 0),
            uv([6.0, 7.0, 8.0, 8.0], 0),
            None,
            uv([6.0, 7.0, 8.0, 8.0], 0),
            uv([4.0, 12.0, 6.0, 13.0], 0),
        ],
    ),
    textured(
        [6.0, 0.0, 7.0],
        [7.0, 1.0, 8.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            None,
            uv([4.0, 5.0, 5.0, 6.0], 0),
            uv([4.0, 7.0, 5.0, 8.0], 0),
            uv([5.0, 7.0, 6.0, 8.0], 0),
            uv([6.0, 7.0, 7.0, 8.0], 0),
            uv([5.0, 7.0, 6.0, 8.0], 0),
        ],
    ),
];

/// TFC's small tetrahedrite (`groundcover/tetrahedrite`).
pub const SMALL_TETRAHEDRITE: [Cuboid; 6] = [
    textured(
        [7.0, 0.0, 7.0],
        [10.0, 1.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([5.0, 9.0, 7.0, 10.0], 0),
            uv([10.0, 11.0, 12.0, 12.0], 0),
            uv([7.0, 6.0, 10.0, 8.0], 0),
            uv([10.0, 11.0, 13.0, 13.0], 0),
            uv([5.0, 9.0, 8.0, 10.0], 0),
            uv([8.0, 4.0, 11.0, 5.0], 0),
        ],
    ),
    textured(
        [8.0, 1.0, 7.0],
        [9.0, 2.0, 9.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([5.0, 9.0, 7.0, 10.0], 0),
            uv([10.0, 11.0, 12.0, 12.0], 0),
            uv([4.0, 6.0, 5.0, 8.0], 0),
            None,
            uv([5.0, 9.0, 6.0, 10.0], 0),
            uv([8.0, 4.0, 9.0, 5.0], 0),
        ],
    ),
    textured(
        [9.0, 1.0, 6.0],
        [10.0, 2.0, 8.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([7.0, 4.0, 9.0, 5.0], 0),
            uv([10.0, 11.0, 12.0, 12.0], 0),
            uv([7.0, 6.0, 8.0, 8.0], 0),
            None,
            uv([5.0, 9.0, 6.0, 10.0], 0),
            uv([8.0, 4.0, 9.0, 5.0], 0),
        ],
    ),
    textured(
        [6.0, 0.0, 9.0],
        [9.0, 1.0, 10.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([5.0, 9.0, 6.0, 10.0], 0),
            uv([10.0, 11.0, 11.0, 12.0], 0),
            uv([11.0, 5.0, 14.0, 6.0], 0),
            uv([10.0, 11.0, 13.0, 12.0], 0),
            uv([5.0, 9.0, 8.0, 10.0], 0),
            uv([8.0, 4.0, 11.0, 5.0], 0),
        ],
    ),
    textured(
        [8.0, 0.0, 6.0],
        [10.0, 1.0, 7.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([5.0, 9.0, 6.0, 10.0], 0),
            uv([10.0, 11.0, 11.0, 12.0], 0),
            uv([4.0, 6.0, 6.0, 7.0], 0),
            uv([10.0, 11.0, 12.0, 12.0], 0),
            None,
            uv([8.0, 4.0, 10.0, 5.0], 0),
        ],
    ),
    textured(
        [9.0, 0.0, 5.0],
        [10.0, 1.0, 6.0],
        0.0,
        [8.0, 8.0, 8.0],
        [
            uv([5.0, 9.0, 6.0, 10.0], 0),
            uv([10.0, 11.0, 11.0, 12.0], 0),
            uv([4.0, 4.0, 5.0, 5.0], 0),
            uv([10.0, 11.0, 11.0, 12.0], 0),
            None,
            uv([8.0, 4.0, 9.0, 5.0], 0),
        ],
    ),
];

/// The shape of a metal's small ore piece.
///
/// * `metal`: Which metal's ore.
pub fn small_ore_model(metal: Metal) -> &'static [Cuboid] {
    match metal {
        Metal::NativeCopper => &SMALL_NATIVE_COPPER,
        Metal::NativeGold => &SMALL_NATIVE_GOLD,
        Metal::NativeSilver => &SMALL_NATIVE_SILVER,
        Metal::Hematite => &SMALL_HEMATITE,
        Metal::Cassiterite => &SMALL_CASSITERITE,
        Metal::Bismuthinite => &SMALL_BISMUTHINITE,
        Metal::Garnierite => &SMALL_GARNIERITE,
        Metal::Malachite => &SMALL_MALACHITE,
        Metal::Magnetite => &SMALL_MAGNETITE,
        Metal::Limonite => &SMALL_LIMONITE,
        Metal::Sphalerite => &SMALL_SPHALERITE,
        Metal::Tetrahedrite => &SMALL_TETRAHEDRITE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
