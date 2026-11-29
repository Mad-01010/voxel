//! Ore veins: a port of TFC's vein features (`VeinFeature` and its cluster, disc and pipe
//! shapes, `Metaballs2D` and `Metaballs3D`), with TFC's vein table.
//!
//! A vein type ([`VeinType`]) says what goes where: which rocks it can replace and with
//! what, its shape, how rare it is, how full it is, and the y range it lives in. Every
//! chunk then, for every vein type in turn:
//!
//! 1. **Finds the veins that reach it** ([`VeinType::veins_near`]). Every chunk within
//!    the vein type's reach rolls, with random numbers seeded from that chunk and the
//!    vein type, whether a vein starts there; if one does, the same random numbers pick
//!    where and what shape ([`VeinType::create`]). Each chunk works this out for itself,
//!    and they all agree, so veins cross chunk borders seamlessly.
//! 2. **Fills in its part of each one** ([`VeinType::place`]). For every block that's
//!    both in this chunk and in the vein's bounding box, roll against the shape's chance
//!    there ([`VeinType::chance`]); on a hit, if the block is one the vein replaces, pick
//!    what it becomes from a weighted list ([`Weighted`]).
//!
//! The shapes ([`Shape`]):
//!
//! - **Clusters**: blobby lumps, made of 5 or 6 overlapping balls ([`Metaballs3D`]).
//! - **Discs**: flat sheets a few blocks thick, with a blobby outline ([`Metaballs2D`]),
//!   thinning towards their edges: coal seams, salt beds, gravel pockets.
//! - **Pipes**: tall, leaning, tapering columns with rough edges: diamond pipes and the
//!   big granite, diorite and gabbro dikes.
//!
//! Vein types run in TFC's order, and a later one can replace what an earlier one put
//! down: an ore vein can cut through a granite dike, if it's an ore granite can host.
//!
//! Left out for now: the surface indicators (small ore nuggets on the ground, which come
//! with loose rocks), gravel ore deposits and kaolin (no blocks for them yet), sulfur
//! near lava (no lava yet), and the veins TFC only puts in some biomes (amethyst and opal
//! by rivers, the ruby marble belt in collisional mountains). Veins that follow the
//! surface (`project`) follow it straight up, where TFC moves them up to 15 blocks
//! sideways first.

use std::{collections::HashMap, ops::RangeInclusive};

use crate::{
    biome_noise::clamped_map,
    fill::{MIN_Y, TerrainBlock, TerrainChunk},
    noise::OpenSimplex2D,
    ore::{Grade, Metal, Mineral, Ore},
    rng::Rng,
    rock::{Rock, RockForm},
};

use Rock as R;
use TerrainBlock as T;

// ---- random number helpers (TFC's `Helpers`) ----

/// A whole number in `min..max`, or `min` if they're equal (TFC's `Helpers.uniform`).
pub fn uniform(rng: &mut Rng, min: i32, max: i32) -> i32 {
    if min == max {
        min
    } else {
        min + rng.below((max - min) as u32) as i32
    }
}

/// A number in `(-delta, delta)`, most likely near 0 and less likely towards the ends: a
/// triangle-shaped distribution, from two random numbers (TFC's `Helpers.triangle`).
pub fn triangle(rng: &mut Rng, delta: f64) -> f64 {
    (rng.next_f64() - rng.next_f64()) * delta
}

// ---- weighted choices ----

/// A list of things to pick from at random, some more likely than others (TFC's
/// `IWeighted`). A thing with weight 6 comes up three times as often as one with
/// weight 2.
#[derive(Clone, Debug, PartialEq)]
pub struct Weighted<T> {
    /// Each thing with the total weight of it and everything before it, so the last
    /// entry's total is the total of all of them.
    running: Vec<(u32, T)>,
}

impl<T: Copy> Weighted<T> {
    /// Builds the list from `(weight, thing)` pairs. Things with weight 0 can never come
    /// up, so they're left out.
    ///
    /// Store the running total with each thing: weights `[3, 0, 5, 2]` become totals
    /// `[3, 8, 10]` (the 0 is dropped).
    pub fn new(items: impl IntoIterator<Item = (u32, T)>) -> Self {
        let mut total = 0;
        let running = items
            .into_iter()
            .filter(|&(weight, _)| weight > 0)
            .map(|(weight, item)| {
                total += weight;
                (total, item)
            })
            .collect();
        Self { running }
    }

    /// The total of all the weights.
    pub fn total(&self) -> u32 {
        self.running.last().map_or(0, |&(total, _)| total)
    }

    /// Picks one: a random number `r` in `0..total`, then the first thing whose running
    /// total is more than `r`. With totals `[3, 8, 10]`, `r` of 0 to 2 picks the first,
    /// 3 to 7 the second and 8 or 9 the third.
    ///
    /// The totals only go up, so the search can halve the list each step instead of
    /// walking it: slices have a method for exactly this.
    ///
    /// # Panics
    ///
    /// If the list is empty.
    pub fn pick(&self, rng: &mut Rng) -> T {
        let r = rng.below(self.total());
        let i = self.running.partition_point(|&(total, _)| total <= r);
        self.running[i].1
    }
}

// ---- metaballs ----

/// A blob in 3D: a few balls of different strengths, whose fields add up (TFC's
/// `Metaballs3D`). A point is inside when the total field there is over 1. Where two
/// balls are close their fields merge, so the blob bulges between them instead of
/// being two separate spheres.
#[derive(Clone, Debug, PartialEq)]
pub struct Metaballs3D {
    /// Each ball's centre, relative to the vein's, and its strength.
    balls: Vec<([f64; 3], f64)>,
}

impl Metaballs3D {
    /// TFC's `Metaballs3D.simple`: a blob roughly `size` blocks across.
    ///
    /// - `uniform(rng, 5, 7)` balls (so 5 or 6).
    /// - For each: its x, then y, then z, each `triangle(rng, 0.5 * size)`; then its
    ///   strength, `rng.next_f64() * 0.3 * size`. (TFC can also make negative balls
    ///   that carve holes, but never does for veins.)
    pub fn new(rng: &mut Rng, size: i32) -> Self {
        let size = size as f64;
        let count = uniform(rng, 5, 7);
        let balls = (0..count)
            .map(|_| {
                let x = triangle(rng, 0.5 * size);
                let y = triangle(rng, 0.5 * size);
                let z = triangle(rng, 0.5 * size);
                ([x, y, z], rng.next_f64() * 0.3 * size)
            })
            .collect();
        Self { balls }
    }

    /// Whether a point is inside the blob: the sum, over the balls, of
    /// `strength * |strength| / squared distance to the ball` is more than 1.
    ///
    /// The fields are all positive, so the total only grows: stop as soon as it passes
    /// 1 (TFC does).
    pub fn inside(&self, x: f64, y: f64, z: f64) -> bool {
        let mut field = 0.0;
        for &([bx, by, bz], strength) in &self.balls {
            let distance2 = (x - bx).powi(2) + (y - by).powi(2) + (z - bz).powi(2);
            field += strength * strength.abs() / distance2;
            if field > 1.0 {
                return true;
            }
        }
        false
    }
}

/// The same in 2D, for the outline of a disc (TFC's `Metaballs2D`).
#[derive(Clone, Debug, PartialEq)]
pub struct Metaballs2D {
    /// Each ball's centre, relative to the vein's, and its strength.
    balls: Vec<([f64; 2], f64)>,
}

impl Metaballs2D {
    /// TFC's `Metaballs2D.simple`: an outline roughly `size` blocks across.
    ///
    /// - `uniform(rng, 3, 8)` balls (3 to 7).
    /// - For each: its x, then z, each `triangle(rng, 0.5 * size)`; then its strength,
    ///   uniform from `0.1 * size` to `0.3 * size`.
    pub fn new(rng: &mut Rng, size: i32) -> Self {
        let size = size as f64;
        let count = uniform(rng, 3, 8);
        let balls = (0..count)
            .map(|_| {
                let x = triangle(rng, 0.5 * size);
                let z = triangle(rng, 0.5 * size);
                ([x, z], 0.1 * size + rng.next_f64() * 0.2 * size)
            })
            .collect();
        Self { balls }
    }

    /// The total field at a point: the sum over the balls of
    /// `strength * |strength| / squared distance`. Over 1 is inside; the disc also uses
    /// how far over.
    pub fn sample(&self, x: f64, z: f64) -> f64 {
        self.balls
            .iter()
            .map(|&([bx, bz], strength)| {
                strength * strength.abs() / ((x - bx).powi(2) + (z - bz).powi(2))
            })
            .sum()
    }
}

// ---- shapes and veins ----

/// A vein type's shape and its settings: what kind of vein to make.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A blob about `size` blocks across.
    Cluster { size: i32 },
    /// A sheet about `size` blocks across and `2 * height + 1` thick.
    Disc { size: i32, height: i32 },
    /// A column `2 * height` tall and `2 * radius` across, leaning by a random `skew`
    /// in blocks over its height and narrowing by a random `slant` from one end to the
    /// other. `sign` is the chance its narrow end is at the bottom, not the top.
    Pipe {
        height: i32,
        radius: i32,
        skew: RangeInclusive<i32>,
        slant: RangeInclusive<i32>,
        sign: f64,
    },
}

/// One actual vein: where its centre is, and the random details of its shape.
#[derive(Clone, Debug, PartialEq)]
pub struct Vein {
    /// The centre, in blocks. For a vein that follows the surface, `y` is relative to
    /// the surface rather than a height.
    pub pos: [i32; 3],
    pub form: VeinForm,
}

/// The random details of one vein's shape, which depend on its [`Shape`].
#[derive(Clone, Debug, PartialEq)]
pub enum VeinForm {
    Cluster(Metaballs3D),
    Disc(Metaballs2D),
    Pipe(Pipe),
}

/// One pipe's random details.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pipe {
    /// 1 or -1: which end is narrower.
    pub sign: f64,
    /// The direction it leans, as a unit vector `(cos, sin)` of a random angle.
    pub lean: (f64, f64),
    /// How far it leans, in blocks, from the middle to either end.
    pub skew: i32,
    /// How much narrower its narrow end is, in blocks of radius.
    pub slant: i32,
}

/// A box of blocks, from `min` to `max` inclusive on every axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockBox {
    pub min: [i32; 3],
    pub max: [i32; 3],
}

impl BlockBox {
    /// A box reaching `horizontal` either way along x and z and `vertical` either way
    /// along y, around the origin.
    pub fn around(horizontal: i32, vertical: i32) -> Self {
        Self {
            min: [-horizontal, -vertical, -horizontal],
            max: [horizontal, vertical, horizontal],
        }
    }

    /// The same box moved by `offset`.
    pub fn moved(self, offset: [i32; 3]) -> Self {
        Self {
            min: std::array::from_fn(|i| self.min[i] + offset[i]),
            max: std::array::from_fn(|i| self.max[i] + offset[i]),
        }
    }
}

impl Shape {
    /// How many chunks away a vein of this shape can start and still reach a chunk:
    /// `1 + size / 16` for clusters and discs, `1 + radius / 16` for pipes (TFC's
    /// `chunkRadius`, which ignores a pipe's lean).
    pub fn chunk_radius(&self) -> i32 {
        match *self {
            Shape::Cluster { size } | Shape::Disc { size, .. } => 1 + (size >> 4),
            Shape::Pipe { radius, .. } => 1 + (radius >> 4),
        }
    }

    /// How far a vein's centre is kept from the ends of its y range: `size` for clusters
    /// and discs, `height` for pipes (TFC's `verticalRadius`).
    pub fn vertical_radius(&self) -> i32 {
        match *self {
            Shape::Cluster { size } | Shape::Disc { size, .. } => size,
            Shape::Pipe { height, .. } => height,
        }
    }

    /// The box a vein of this shape can reach, around its centre:
    /// - cluster: `size` every way;
    /// - disc: `size` along x and z, `height` along y;
    /// - pipe: `radius + skew` (this pipe's skew) along x and z, `height` along y.
    ///
    /// * `form`: The vein's details (only pipes need them).
    pub fn bounds(&self, form: &VeinForm) -> BlockBox {
        match (self, form) {
            (Shape::Cluster { size }, _) => BlockBox::around(*size, *size),
            (Shape::Disc { size, height }, _) => BlockBox::around(*size, *height),
            (Shape::Pipe { height, radius, .. }, VeinForm::Pipe(pipe)) => {
                BlockBox::around(radius + pipe.skew, *height)
            }
            (Shape::Pipe { .. }, _) => unreachable!("a pipe shape always makes a pipe"),
        }
    }
}

/// A y for a vein's centre, `shrink` clear of both ends of `y` (TFC's `defaultYPos`):
/// uniformly from `y.start() + shrink` up to (not including) `y.end() - shrink`, or the
/// middle of the range if that leaves no room.
pub fn centre_y(rng: &mut Rng, y: &RangeInclusive<i32>, shrink: i32) -> i32 {
    let room = y.end() - y.start() - 2 * shrink;
    if room > 0 {
        y.start() + shrink + rng.below(room as u32) as i32
    } else {
        (y.start() + y.end()) / 2
    }
}

/// One kind of vein: TFC's vein config.
#[derive(Clone, Debug)]
pub struct VeinType {
    /// TFC's name for it. Also seeds its random numbers.
    pub name: &'static str,
    pub shape: Shape,
    /// One chunk in `rarity` starts a vein.
    pub rarity: u32,
    /// The chance each block inside the shape is actually ore.
    pub density: f64,
    /// The heights it can be at. For a vein that follows the surface, blocks below the
    /// surface: `-35..=-12` is 12 to 35 blocks down.
    pub y: RangeInclusive<i32>,
    /// Whether it follows the surface (TFC's `project`): coal and salt seams.
    pub project: bool,
    /// What it replaces, and the weighted choice of what each becomes.
    pub blocks: HashMap<TerrainBlock, Weighted<TerrainBlock>>,
}

impl VeinType {
    /// This vein type's own seed: a hash of its name (FNV-1a), so adding or reordering
    /// vein types doesn't move any other type's veins.
    pub fn seed(&self) -> u64 {
        self.name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// Makes a vein starting in the chunk whose minimum corner is `(min_x, min_z)` (TFC's
    /// `createVein` for each shape). The random numbers are used in exactly this order:
    ///
    /// - **Cluster**: the centre (below), then `Metaballs3D::new(rng, size)`.
    /// - **Disc**: the centre, then `Metaballs2D::new(rng, size)`.
    /// - **Pipe**: an angle, `rng.next_f64() * TAU`; then the centre; then the sign, 1 if
    ///   `sign < rng.next_f64()` and -1 otherwise; then the skew, `uniform(rng,
    ///   skew.start, skew.end + 1)`; then the slant, the same from the slant range. The
    ///   lean is `(cos, sin)` of the angle.
    ///
    /// The centre is x, then y, then z: `min_x + rng.below(16)`, then
    /// `centre_y(rng, &self.y, shape.vertical_radius())`, then `min_z + rng.below(16)`.
    pub fn create(&self, rng: &mut Rng, min_x: i32, min_z: i32) -> Vein {
        let centre = |rng: &mut Rng| {
            let x = min_x + rng.below(16) as i32;
            let y = centre_y(rng, &self.y, self.shape.vertical_radius());
            let z = min_z + rng.below(16) as i32;
            [x, y, z]
        };
        match &self.shape {
            Shape::Cluster { size } => {
                let pos = centre(rng);
                Vein {
                    pos,
                    form: VeinForm::Cluster(Metaballs3D::new(rng, *size)),
                }
            }
            Shape::Disc { size, .. } => {
                let pos = centre(rng);
                Vein {
                    pos,
                    form: VeinForm::Disc(Metaballs2D::new(rng, *size)),
                }
            }
            Shape::Pipe {
                skew, slant, sign, ..
            } => {
                let angle = rng.next_f64() * std::f64::consts::TAU;
                let pos = centre(rng);
                let sign = if *sign < rng.next_f64() { 1.0 } else { -1.0 };
                let skew = uniform(rng, *skew.start(), skew.end() + 1);
                let slant = uniform(rng, *slant.start(), slant.end() + 1);
                Vein {
                    pos,
                    form: VeinForm::Pipe(Pipe {
                        sign,
                        lean: (angle.cos(), angle.sin()),
                        skew,
                        slant,
                    }),
                }
            }
        }
    }

    /// The chance that the block `(x, y, z)` blocks from a vein's centre is ore (TFC's
    /// `getChanceToGenerate` for each shape):
    ///
    /// - **Cluster**: `density` if the metaballs have the point inside, else 0.
    /// - **Disc**: with `sample` the metaballs' field at `(x, z)`: if `|y| <= height` and
    ///   `sample > 1`, then `density`, times `clamped_map(|y|, 0.7 * height, height,
    ///   1, 0.4)` (thinner towards its top and bottom faces), times `clamped_map(sample,
    ///   2, 1, 1, 0.6)` (thinner towards its outline). Else 0.
    /// - **Pipe**: see [`pipe_chance`].
    ///
    /// * `noise`: The pipes' edge noise.
    pub fn chance(&self, vein: &Vein, x: i32, y: i32, z: i32, noise: &OpenSimplex2D) -> f64 {
        match (&self.shape, &vein.form) {
            (Shape::Cluster { .. }, VeinForm::Cluster(balls)) => {
                if balls.inside(x as f64, y as f64, z as f64) {
                    self.density
                } else {
                    0.0
                }
            }
            (Shape::Disc { height, .. }, VeinForm::Disc(balls)) => {
                let sample = balls.sample(x as f64, z as f64);
                let (h, ay) = (*height as f64, y.abs() as f64);
                if y.abs() <= *height && sample > 1.0 {
                    self.density
                        * clamped_map(ay, 0.7 * h, h, 1.0, 0.4)
                        * clamped_map(sample, 2.0, 1.0, 1.0, 0.6)
                } else {
                    0.0
                }
            }
            (Shape::Pipe { height, radius, .. }, VeinForm::Pipe(pipe)) => {
                if pipe_inside(*height, *radius, pipe, x, y, z, noise) {
                    self.density
                } else {
                    0.0
                }
            }
            _ => unreachable!("a vein's form always matches its type's shape"),
        }
    }

    /// The veins that reach the chunk `(chunk_x, chunk_z)` (TFC's `getNearbyVeins`).
    ///
    /// For every chunk `(cx, cz)` within `shape.chunk_radius()` of it (a square, both
    /// axes from `-radius` to `radius`, x outer):
    /// - seed an rng with `Rng::from_parts(&[world_seed, self.seed(), cx as u32 as u64,
    ///   cz as u32 as u64])`;
    /// - if `rng.below(rarity) == 0`, a vein starts there: `self.create(&mut rng,
    ///   16 * cx, 16 * cz)` with the same rng.
    ///
    /// * `world_seed`: The world seed.
    /// * `chunk_x`, `chunk_z`: The chunk, in chunks.
    pub fn veins_near(&self, world_seed: u64, chunk_x: i32, chunk_z: i32) -> Vec<Vein> {
        let radius = self.shape.chunk_radius();
        let mut veins = Vec::new();
        for cx in chunk_x - radius..=chunk_x + radius {
            for cz in chunk_z - radius..=chunk_z + radius {
                let mut rng =
                    Rng::from_parts(&[world_seed, self.seed(), cx as u32 as u64, cz as u32 as u64]);
                if rng.below(self.rarity) == 0 {
                    veins.push(self.create(&mut rng, 16 * cx, 16 * cz));
                }
            }
        }
        veins
    }

    /// Puts this chunk's part of `vein` into `chunk` (TFC's `VeinFeature.place`).
    ///
    /// 1. The vein's box: `shape.bounds(&vein.form)` moved to `vein.pos`.
    /// 2. Cut it down to this chunk along x and z (`16 * chunk_x` to `16 * chunk_x + 15`),
    ///    and to `self.y` along y.
    /// 3. For each x, then z, in the box: if the vein follows the surface, `lift` is the
    ///    column's height (`chunk.height`), else 0. Then for each y in the box, bottom up:
    ///    - roll `rng.next_f64()`; carry on only if it's under `self.chance(vein, ...)`
    ///      at the block's offset from the centre (`x - pos[0]` and so on);
    ///    - the block is at height `y + lift`. If that's outside the world, skip it;
    ///    - if `self.blocks` has the block that's there, replace it with a pick from
    ///      that list.
    ///
    /// The roll comes first, for every block in the box, as in TFC.
    ///
    /// * `chunk`: The chunk's blocks and heights.
    /// * `chunk_x`, `chunk_z`: The chunk, in chunks.
    /// * `vein`: The vein, from [`VeinType::veins_near`].
    /// * `rng`: This chunk's random numbers for this vein type.
    /// * `noise`: The pipes' edge noise.
    pub fn place(
        &self,
        chunk: &mut TerrainChunk,
        chunk_x: i32,
        chunk_z: i32,
        vein: &Vein,
        rng: &mut Rng,
        noise: &OpenSimplex2D,
    ) {
        let bounds = self.shape.bounds(&vein.form).moved(vein.pos);
        let (min_x, min_z) = (16 * chunk_x, 16 * chunk_z);
        let xs = bounds.min[0].max(min_x)..=bounds.max[0].min(min_x + 15);
        let ys = bounds.min[1].max(*self.y.start())..=bounds.max[1].min(*self.y.end());
        let zs = bounds.min[2].max(min_z)..=bounds.max[2].min(min_z + 15);
        for x in xs {
            for z in zs.clone() {
                let (lx, lz) = ((x - min_x) as usize, (z - min_z) as usize);
                let lift = if self.project {
                    chunk.height(lx, lz)
                } else {
                    0
                };
                for y in ys.clone() {
                    let [cx, cy, cz] = vein.pos;
                    if rng.next_f64() >= self.chance(vein, x - cx, y - cy, z - cz, noise) {
                        continue;
                    }
                    let ly = y + lift - MIN_Y;
                    if !(0..crate::fill::WORLD_HEIGHT as i32).contains(&ly) {
                        continue;
                    }
                    let here = chunk.get(lx, ly as usize, lz);
                    if let Some(choices) = self.blocks.get(&here) {
                        chunk.set(lx, ly as usize, lz, choices.pick(rng));
                    }
                }
            }
        }
    }
}

/// Whether the block `(x, y, z)` from a pipe's centre is inside it (TFC's
/// `PipeVeinFeature.getChanceToGenerate`, which is `density` inside and 0 outside):
///
/// 1. `edge = noise.get_3d(0.25 * x, 0.05 * y, 0.25 * z)`: roughness for the edge.
/// 2. `t = y / height` (as floats).
/// 3. Lean: `x += skew * lean.0 * t` and `z += skew * lean.1 * t`, each truncated back to
///    a whole number (Java's `x += float` on an `int` does that).
/// 4. `end = sign * t + 0.5`: 0 to 1 from one end to the other, flipped by `sign`.
/// 5. Outside if `|y| >= height`.
/// 6. `r = radius * (1 - end) + (radius - slant) * end + edge`: the radius here.
/// 7. Taper: with `taper_start = height - 3 * radius`, if `|y| > taper_start`, the
///    radius goes linearly (not clamped) from `r` at `taper_start` to `-radius` at
///    `height`, using `map` from `biome_noise`.
/// 8. Inside if `x * x + z * z < r * r`.
///
/// The taper aims past zero, at `-radius`, and step 8 squares the radius, so once `r`
/// goes negative the pipe widens again: TFC's pipes narrow to a waist and flare back
/// out at their very ends. Kept as TFC has it.
pub fn pipe_inside(
    height: i32,
    radius: i32,
    pipe: &Pipe,
    x: i32,
    y: i32,
    z: i32,
    noise: &OpenSimplex2D,
) -> bool {
    let edge = noise.get_3d(0.25 * x as f64, 0.05 * y as f64, 0.25 * z as f64);
    let t = y as f64 / height as f64;
    let x = (x as f64 + pipe.skew as f64 * pipe.lean.0 * t) as i32;
    let z = (z as f64 + pipe.skew as f64 * pipe.lean.1 * t) as i32;
    let end = pipe.sign * t + 0.5;
    if y.abs() >= height {
        return false;
    }
    let mut r = radius as f64 * (1.0 - end) + (radius - pipe.slant) as f64 * end + edge;
    let taper_start = height - 3 * radius;
    if y.abs() > taper_start {
        r = crate::biome_noise::map(
            y.abs() as f64,
            taper_start as f64,
            height as f64,
            r,
            -radius as f64,
        );
    }
    ((x * x + z * z) as f64) < r * r
}

// ---- every vein type ----

/// Every vein type, with the noise pipes use: everything needed to put the ores into a
/// chunk.
pub struct Veins {
    seed: u64,
    types: Vec<VeinType>,
    /// TFC's `PipeVeinFeature.radiusEdgeNoise`: a fixed seed, so the same in every world.
    edge_noise: OpenSimplex2D,
}

impl Veins {
    /// TFC's veins, for a world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            types: tfc_veins(),
            edge_noise: OpenSimplex2D::new(15189385).octaves(2).scaled(0.0, -9.0),
        }
    }

    /// The vein types, in the order they're placed.
    pub fn types(&self) -> &[VeinType] {
        &self.types
    }

    /// Puts every vein type's veins into the chunk `(chunk_x, chunk_z)`, in order.
    ///
    /// Each vein type gets its own rng for the chunk, seeded from the world seed, the
    /// vein type and the chunk, so one vein type's rolls don't shift another's.
    pub fn place(&self, chunk: &mut TerrainChunk, chunk_x: i32, chunk_z: i32) {
        for vein_type in &self.types {
            let mut rng = Rng::from_parts(&[
                self.seed,
                vein_type.seed(),
                chunk_x as u32 as u64,
                chunk_z as u32 as u64,
                0x91ac_e5ee_d000_0001,
            ]);
            for vein in vein_type.veins_near(self.seed, chunk_x, chunk_z) {
                vein_type.place(chunk, chunk_x, chunk_z, &vein, &mut rng, &self.edge_noise);
            }
        }
    }
}

// ---- TFC's table ----

/// A metal ore in each of `hosts`, at three grades weighted `[poor, normal, rich]`.
fn graded(
    metal: Metal,
    weights: [u32; 3],
    hosts: &[Rock],
) -> HashMap<TerrainBlock, Weighted<TerrainBlock>> {
    hosts
        .iter()
        .map(|&rock| {
            let ores = Grade::ALL.into_iter().zip(weights).map(|(grade, weight)| {
                (
                    weight,
                    T::Rock(rock, RockForm::Ore(Ore::Graded(metal, grade))),
                )
            });
            (T::Rock(rock, RockForm::Raw), Weighted::new(ores))
        })
        .collect()
}

/// A mineral in each of `hosts`.
fn mineral(mineral: Mineral, hosts: &[Rock]) -> HashMap<TerrainBlock, Weighted<TerrainBlock>> {
    hosts
        .iter()
        .map(|&rock| {
            (
                T::Rock(rock, RockForm::Raw),
                Weighted::new([(1, T::Rock(rock, RockForm::Ore(Ore::Mineral(mineral))))]),
            )
        })
        .collect()
}

/// `block` in place of any of `hosts`: coal and salt seams.
fn replace_with(
    block: TerrainBlock,
    hosts: &[Rock],
) -> HashMap<TerrainBlock, Weighted<TerrainBlock>> {
    hosts
        .iter()
        .map(|&rock| (T::Rock(rock, RockForm::Raw), Weighted::new([(1, block)])))
        .collect()
}

/// Raw `rock` in place of every rock and gravel: a dike. (TFC mixes in its hardened
/// form, which is the same rock here.)
fn dike(rock: Rock) -> HashMap<TerrainBlock, Weighted<TerrainBlock>> {
    Rock::ALL
        .into_iter()
        .flat_map(|host| {
            [
                T::Rock(host, RockForm::Raw),
                T::Rock(host, RockForm::Gravel),
            ]
        })
        .map(|host| (host, Weighted::new([(1, T::Rock(rock, RockForm::Raw))])))
        .collect()
}

/// Every rock turned to its own gravel: pockets of loose gravel underground.
fn gravel_pockets() -> HashMap<TerrainBlock, Weighted<TerrainBlock>> {
    Rock::ALL
        .into_iter()
        .map(|rock| {
            (
                T::Rock(rock, RockForm::Raw),
                Weighted::new([(1, T::Rock(rock, RockForm::Gravel))]),
            )
        })
        .collect()
}

/// TFC's veins, in TFC's order (its `in_biome/veins` tag), generated from its
/// `worldgen/configured_feature/vein` data. Gravel ore deposits are left out of the
/// weights, which shifts a little more towards the ores.
pub fn tfc_veins() -> Vec<VeinType> {
    vec![
        VeinType {
            name: "gravel",
            shape: Shape::Disc {
                size: 44,
                height: 2,
            },
            rarity: 30,
            density: 0.98,
            y: -64..=100,
            project: false,
            blocks: gravel_pockets(),
        },
        VeinType {
            name: "granite_dike",
            shape: Shape::Pipe {
                height: 150,
                radius: 18,
                skew: 7..=20,
                slant: 2..=5,
                sign: 0.0,
            },
            rarity: 300,
            density: 0.98,
            y: -64..=180,
            project: false,
            blocks: dike(R::Granite),
        },
        VeinType {
            name: "diorite_dike",
            shape: Shape::Pipe {
                height: 150,
                radius: 18,
                skew: 7..=20,
                slant: 2..=5,
                sign: 0.0,
            },
            rarity: 300,
            density: 0.98,
            y: -64..=180,
            project: false,
            blocks: dike(R::Diorite),
        },
        VeinType {
            name: "gabbro_dike",
            shape: Shape::Pipe {
                height: 150,
                radius: 18,
                skew: 7..=20,
                slant: 2..=5,
                sign: 0.0,
            },
            rarity: 300,
            density: 0.98,
            y: -64..=180,
            project: false,
            blocks: dike(R::Gabbro),
        },
        VeinType {
            name: "surface_native_copper",
            shape: Shape::Cluster { size: 20 },
            rarity: 36,
            density: 0.25,
            y: 40..=100,
            project: false,
            blocks: graded(
                Metal::NativeCopper,
                [70, 25, 5],
                &[R::Rhyolite, R::Basalt, R::Andesite, R::Dacite],
            ),
        },
        VeinType {
            name: "surface_malachite",
            shape: Shape::Cluster { size: 20 },
            rarity: 48,
            density: 0.25,
            y: 40..=100,
            project: false,
            blocks: graded(
                Metal::Malachite,
                [70, 25, 5],
                &[R::Marble, R::Limestone, R::Chalk, R::Dolomite],
            ),
        },
        VeinType {
            name: "montane_native_copper",
            shape: Shape::Cluster { size: 20 },
            rarity: 16,
            density: 0.25,
            y: 100..=300,
            project: false,
            blocks: graded(
                Metal::NativeCopper,
                [70, 25, 5],
                &[R::Rhyolite, R::Basalt, R::Andesite, R::Dacite],
            ),
        },
        VeinType {
            name: "montane_malachite",
            shape: Shape::Cluster { size: 20 },
            rarity: 11,
            density: 0.25,
            y: 40..=300,
            project: false,
            blocks: graded(
                Metal::Malachite,
                [70, 25, 5],
                &[R::Marble, R::Limestone, R::Chalk, R::Dolomite],
            ),
        },
        VeinType {
            name: "montane_tetrahedrite",
            shape: Shape::Cluster { size: 20 },
            rarity: 3,
            density: 0.25,
            y: 90..=270,
            project: false,
            blocks: graded(
                Metal::Tetrahedrite,
                [70, 25, 5],
                &[
                    R::Quartzite,
                    R::Slate,
                    R::Phyllite,
                    R::Schist,
                    R::Gneiss,
                    R::Marble,
                ],
            ),
        },
        VeinType {
            name: "normal_malachite",
            shape: Shape::Cluster { size: 30 },
            rarity: 45,
            density: 0.5,
            y: -30..=70,
            project: false,
            blocks: graded(
                Metal::Malachite,
                [35, 40, 25],
                &[R::Marble, R::Limestone, R::Chalk, R::Dolomite],
            ),
        },
        VeinType {
            name: "normal_tetrahedrite",
            shape: Shape::Cluster { size: 30 },
            rarity: 40,
            density: 0.5,
            y: -30..=70,
            project: false,
            blocks: graded(
                Metal::Tetrahedrite,
                [35, 40, 25],
                &[
                    R::Quartzite,
                    R::Slate,
                    R::Phyllite,
                    R::Schist,
                    R::Gneiss,
                    R::Marble,
                ],
            ),
        },
        VeinType {
            name: "normal_native_gold",
            shape: Shape::Cluster { size: 15 },
            rarity: 90,
            density: 0.25,
            y: 0..=70,
            project: false,
            blocks: graded(
                Metal::NativeGold,
                [35, 40, 25],
                &[
                    R::Rhyolite,
                    R::Basalt,
                    R::Andesite,
                    R::Dacite,
                    R::Granite,
                    R::Diorite,
                    R::Gabbro,
                ],
            ),
        },
        VeinType {
            name: "rich_native_gold",
            shape: Shape::Cluster { size: 40 },
            rarity: 50,
            density: 0.5,
            y: -80..=20,
            project: false,
            blocks: graded(
                Metal::NativeGold,
                [15, 25, 60],
                &[R::Granite, R::Diorite, R::Gabbro],
            ),
        },
        VeinType {
            name: "fake_native_gold",
            shape: Shape::Cluster { size: 15 },
            rarity: 16,
            density: 0.35,
            y: -50..=70,
            project: false,
            blocks: mineral(
                Mineral::Pyrite,
                &[
                    R::Rhyolite,
                    R::Basalt,
                    R::Andesite,
                    R::Dacite,
                    R::Granite,
                    R::Diorite,
                    R::Gabbro,
                ],
            ),
        },
        VeinType {
            name: "montane_native_silver",
            shape: Shape::Cluster { size: 10 },
            rarity: 7,
            density: 0.2,
            y: 90..=280,
            project: false,
            blocks: graded(Metal::NativeSilver, [70, 25, 5], &[R::Granite, R::Diorite]),
        },
        VeinType {
            name: "normal_native_silver",
            shape: Shape::Cluster { size: 25 },
            rarity: 25,
            density: 0.6,
            y: -80..=20,
            project: false,
            blocks: graded(
                Metal::NativeSilver,
                [15, 25, 60],
                &[R::Granite, R::Diorite, R::Gneiss, R::Schist],
            ),
        },
        VeinType {
            name: "montane_cassiterite",
            shape: Shape::Cluster { size: 15 },
            rarity: 2,
            density: 0.4,
            y: 80..=300,
            project: false,
            blocks: graded(
                Metal::Cassiterite,
                [35, 40, 25],
                &[R::Granite, R::Diorite, R::Gabbro],
            ),
        },
        VeinType {
            name: "surface_bismuthinite",
            shape: Shape::Cluster { size: 20 },
            rarity: 48,
            density: 0.3,
            y: 40..=100,
            project: false,
            blocks: graded(
                Metal::Bismuthinite,
                [70, 25, 5],
                &[
                    R::Shale,
                    R::Claystone,
                    R::Limestone,
                    R::Conglomerate,
                    R::Dolomite,
                    R::Chert,
                    R::Chalk,
                    R::Tuff,
                ],
            ),
        },
        VeinType {
            name: "montane_bismuthinite",
            shape: Shape::Cluster { size: 20 },
            rarity: 24,
            density: 0.3,
            y: 100..=220,
            project: false,
            blocks: graded(
                Metal::Bismuthinite,
                [70, 25, 5],
                &[
                    R::Shale,
                    R::Claystone,
                    R::Limestone,
                    R::Conglomerate,
                    R::Dolomite,
                    R::Chert,
                    R::Chalk,
                    R::Tuff,
                ],
            ),
        },
        VeinType {
            name: "normal_bismuthinite",
            shape: Shape::Cluster { size: 40 },
            rarity: 45,
            density: 0.6,
            y: -80..=20,
            project: false,
            blocks: graded(
                Metal::Bismuthinite,
                [15, 25, 60],
                &[R::Granite, R::Diorite, R::Gabbro],
            ),
        },
        VeinType {
            name: "surface_sphalerite",
            shape: Shape::Cluster { size: 20 },
            rarity: 40,
            density: 0.3,
            y: 40..=100,
            project: false,
            blocks: graded(
                Metal::Sphalerite,
                [70, 25, 5],
                &[R::Rhyolite, R::Basalt, R::Andesite, R::Dacite],
            ),
        },
        VeinType {
            name: "montane_sphalerite",
            shape: Shape::Cluster { size: 20 },
            rarity: 20,
            density: 0.3,
            y: 100..=220,
            project: false,
            blocks: graded(
                Metal::Sphalerite,
                [70, 25, 5],
                &[R::Rhyolite, R::Basalt, R::Andesite, R::Dacite],
            ),
        },
        VeinType {
            name: "normal_sphalerite",
            shape: Shape::Cluster { size: 40 },
            rarity: 45,
            density: 0.6,
            y: -80..=20,
            project: false,
            blocks: graded(
                Metal::Sphalerite,
                [15, 25, 60],
                &[R::Granite, R::Diorite, R::Gabbro],
            ),
        },
        VeinType {
            name: "surface_hematite",
            shape: Shape::Cluster { size: 20 },
            rarity: 45,
            density: 0.4,
            y: 10..=90,
            project: false,
            blocks: graded(
                Metal::Hematite,
                [35, 40, 25],
                &[R::Rhyolite, R::Basalt, R::Andesite, R::Dacite],
            ),
        },
        VeinType {
            name: "surface_magnetite",
            shape: Shape::Cluster { size: 20 },
            rarity: 90,
            density: 0.4,
            y: 10..=90,
            project: false,
            blocks: graded(
                Metal::Magnetite,
                [35, 40, 25],
                &[
                    R::Shale,
                    R::Claystone,
                    R::Limestone,
                    R::Conglomerate,
                    R::Dolomite,
                    R::Chert,
                    R::Chalk,
                    R::Tuff,
                ],
            ),
        },
        VeinType {
            name: "surface_limonite",
            shape: Shape::Cluster { size: 20 },
            rarity: 90,
            density: 0.4,
            y: 10..=90,
            project: false,
            blocks: graded(
                Metal::Limonite,
                [35, 40, 25],
                &[
                    R::Shale,
                    R::Claystone,
                    R::Limestone,
                    R::Conglomerate,
                    R::Dolomite,
                    R::Chert,
                    R::Chalk,
                    R::Tuff,
                ],
            ),
        },
        VeinType {
            name: "montane_hematite",
            shape: Shape::Cluster { size: 20 },
            rarity: 25,
            density: 0.4,
            y: 90..=250,
            project: false,
            blocks: graded(
                Metal::Hematite,
                [35, 40, 25],
                &[R::Rhyolite, R::Basalt, R::Andesite, R::Dacite],
            ),
        },
        VeinType {
            name: "montane_magnetite",
            shape: Shape::Cluster { size: 20 },
            rarity: 45,
            density: 0.4,
            y: 90..=250,
            project: false,
            blocks: graded(
                Metal::Magnetite,
                [35, 40, 25],
                &[
                    R::Shale,
                    R::Claystone,
                    R::Limestone,
                    R::Conglomerate,
                    R::Dolomite,
                    R::Chert,
                    R::Chalk,
                    R::Tuff,
                ],
            ),
        },
        VeinType {
            name: "montane_limonite",
            shape: Shape::Cluster { size: 20 },
            rarity: 45,
            density: 0.4,
            y: 90..=250,
            project: false,
            blocks: graded(
                Metal::Limonite,
                [35, 40, 25],
                &[
                    R::Shale,
                    R::Claystone,
                    R::Limestone,
                    R::Conglomerate,
                    R::Dolomite,
                    R::Chert,
                    R::Chalk,
                    R::Tuff,
                ],
            ),
        },
        VeinType {
            name: "normal_garnierite",
            shape: Shape::Cluster { size: 18 },
            rarity: 25,
            density: 0.3,
            y: -80..=0,
            project: false,
            blocks: graded(
                Metal::Garnierite,
                [35, 40, 25],
                &[R::Granite, R::Diorite, R::Gabbro],
            ),
        },
        VeinType {
            name: "gabbro_garnierite",
            shape: Shape::Cluster { size: 30 },
            rarity: 20,
            density: 0.6,
            y: -80..=0,
            project: false,
            blocks: graded(Metal::Garnierite, [15, 25, 60], &[R::Gabbro]),
        },
        VeinType {
            name: "graphite",
            shape: Shape::Cluster { size: 20 },
            rarity: 20,
            density: 0.4,
            y: -30..=60,
            project: false,
            blocks: mineral(
                Mineral::Graphite,
                &[R::Gneiss, R::Marble, R::Quartzite, R::Schist],
            ),
        },
        VeinType {
            name: "lignite",
            shape: Shape::Disc {
                size: 40,
                height: 2,
            },
            rarity: 160,
            density: 0.85,
            y: -20..=-8,
            project: true,
            blocks: replace_with(
                T::Lignite,
                &[
                    R::Shale,
                    R::Claystone,
                    R::Limestone,
                    R::Conglomerate,
                    R::Dolomite,
                    R::Chert,
                    R::Chalk,
                    R::Tuff,
                ],
            ),
        },
        VeinType {
            name: "bituminous_coal",
            shape: Shape::Disc {
                size: 50,
                height: 3,
            },
            rarity: 210,
            density: 0.9,
            y: -35..=-12,
            project: true,
            blocks: replace_with(
                T::BituminousCoal,
                &[
                    R::Shale,
                    R::Claystone,
                    R::Limestone,
                    R::Conglomerate,
                    R::Dolomite,
                    R::Chert,
                    R::Chalk,
                    R::Tuff,
                ],
            ),
        },
        VeinType {
            name: "tuff_sulfur",
            shape: Shape::Disc {
                size: 18,
                height: 4,
            },
            rarity: 2,
            density: 0.45,
            y: 40..=200,
            project: false,
            blocks: mineral(Mineral::Sulfur, &[R::Tuff]),
        },
        VeinType {
            name: "cryolite",
            shape: Shape::Cluster { size: 18 },
            rarity: 16,
            density: 0.7,
            y: -70..=-10,
            project: false,
            blocks: mineral(Mineral::Cryolite, &[R::Granite, R::Diorite]),
        },
        VeinType {
            name: "normal_cinnabar",
            shape: Shape::Cluster { size: 18 },
            rarity: 14,
            density: 0.6,
            y: -70..=10,
            project: false,
            blocks: mineral(
                Mineral::Cinnabar,
                &[R::Quartzite, R::Phyllite, R::Gneiss, R::Schist],
            ),
        },
        VeinType {
            name: "montane_cinnabar",
            shape: Shape::Cluster { size: 14 },
            rarity: 14,
            density: 0.6,
            y: 120..=280,
            project: false,
            blocks: mineral(
                Mineral::Cinnabar,
                &[R::Quartzite, R::Phyllite, R::Gneiss, R::Schist],
            ),
        },
        VeinType {
            name: "saltpeter",
            shape: Shape::Disc {
                size: 35,
                height: 5,
            },
            rarity: 110,
            density: 0.4,
            y: 40..=100,
            project: false,
            blocks: mineral(
                Mineral::Saltpeter,
                &[
                    R::Shale,
                    R::Claystone,
                    R::Limestone,
                    R::Conglomerate,
                    R::Dolomite,
                    R::Chert,
                    R::Chalk,
                    R::Tuff,
                ],
            ),
        },
        VeinType {
            name: "sylvite",
            shape: Shape::Disc {
                size: 35,
                height: 5,
            },
            rarity: 60,
            density: 0.35,
            y: 40..=100,
            project: false,
            blocks: mineral(Mineral::Sylvite, &[R::Shale, R::Claystone, R::Chert]),
        },
        VeinType {
            name: "borax",
            shape: Shape::Disc {
                size: 23,
                height: 3,
            },
            rarity: 40,
            density: 0.2,
            y: 40..=100,
            project: false,
            blocks: mineral(Mineral::Borax, &[R::Claystone, R::Limestone, R::Shale]),
        },
        VeinType {
            name: "gypsum",
            shape: Shape::Disc {
                size: 25,
                height: 5,
            },
            rarity: 70,
            density: 0.3,
            y: 40..=100,
            project: false,
            blocks: mineral(
                Mineral::Gypsum,
                &[
                    R::Shale,
                    R::Claystone,
                    R::Limestone,
                    R::Conglomerate,
                    R::Dolomite,
                    R::Chert,
                    R::Chalk,
                    R::Tuff,
                ],
            ),
        },
        VeinType {
            name: "halite",
            shape: Shape::Disc {
                size: 35,
                height: 4,
            },
            rarity: 110,
            density: 0.85,
            y: -45..=-12,
            project: true,
            blocks: replace_with(
                T::SaltedEarth,
                &[
                    R::Shale,
                    R::Claystone,
                    R::Limestone,
                    R::Conglomerate,
                    R::Dolomite,
                    R::Chert,
                    R::Chalk,
                    R::Tuff,
                ],
            ),
        },
        VeinType {
            name: "lapis_lazuli",
            shape: Shape::Cluster { size: 30 },
            rarity: 30,
            density: 0.12,
            y: -20..=80,
            project: false,
            blocks: mineral(Mineral::LapisLazuli, &[R::Limestone, R::Marble]),
        },
        VeinType {
            name: "diamond",
            shape: Shape::Pipe {
                height: 60,
                radius: 5,
                skew: 5..=13,
                slant: 0..=2,
                sign: 0.0,
            },
            rarity: 30,
            density: 0.15,
            y: -64..=100,
            project: false,
            blocks: mineral(Mineral::Diamond, &[R::Gabbro]),
        },
        VeinType {
            name: "emerald",
            shape: Shape::Pipe {
                height: 60,
                radius: 5,
                skew: 5..=13,
                slant: 0..=2,
                sign: 0.0,
            },
            rarity: 80,
            density: 0.15,
            y: -64..=100,
            project: false,
            blocks: mineral(Mineral::Emerald, &[R::Granite, R::Diorite, R::Gabbro]),
        },
        VeinType {
            name: "deep_ruby",
            shape: Shape::Cluster { size: 22 },
            rarity: 80,
            density: 0.2,
            y: -70..=-10,
            project: false,
            blocks: mineral(Mineral::Ruby, &[R::Marble]),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    // ---- weighted ----

    #[test]
    fn weights_become_running_totals_without_the_zeros() {
        let w = Weighted::new([(3, 'a'), (0, 'b'), (5, 'c'), (2, 'd')]);
        assert_eq!(w.running, vec![(3, 'a'), (8, 'c'), (10, 'd')]);
        assert_eq!(w.total(), 10);
        assert_eq!(Weighted::<char>::new([]).total(), 0);
    }

    #[test]
    fn picks_come_up_in_proportion_to_their_weights() {
        let w = Weighted::new([(70, 'p'), (25, 'n'), (5, 'r')]);
        let mut rng = Rng::new(3);
        let mut counts = HashMap::new();
        for _ in 0..20_000 {
            *counts.entry(w.pick(&mut rng)).or_insert(0) += 1;
        }
        assert!((13_400..14_600).contains(&counts[&'p']), "{counts:?}");
        assert!((4_600..5_400).contains(&counts[&'n']), "{counts:?}");
        assert!((800..1_200).contains(&counts[&'r']), "{counts:?}");
    }

    #[test]
    fn a_weight_zero_thing_never_comes_up() {
        let w = Weighted::new([(0, 'x'), (1, 'y')]);
        let mut rng = Rng::new(9);
        assert!((0..1000).all(|_| w.pick(&mut rng) == 'y'));
    }

    // ---- metaballs ----

    #[test]
    fn a_cluster_has_5_or_6_balls_within_half_its_size() {
        let mut counts = HashSet::new();
        for seed in 0..200 {
            let balls = Metaballs3D::new(&mut Rng::new(seed), 20);
            counts.insert(balls.balls.len());
            for &(centre, strength) in &balls.balls {
                assert!(centre.iter().all(|c| c.abs() < 10.0), "{centre:?}");
                assert!((0.0..6.0).contains(&strength), "{strength}");
            }
        }
        assert_eq!(counts, [5, 6].into());
    }

    #[test]
    fn a_disc_has_3_to_7_balls_of_middling_strength() {
        let mut counts = HashSet::new();
        for seed in 0..300 {
            let balls = Metaballs2D::new(&mut Rng::new(seed), 30);
            counts.insert(balls.balls.len());
            for &(centre, strength) in &balls.balls {
                assert!(centre.iter().all(|c| c.abs() < 15.0), "{centre:?}");
                assert!((3.0..9.0).contains(&strength), "{strength}");
            }
        }
        assert_eq!(counts, (3..8).collect());
    }

    #[test]
    fn one_ball_is_a_sphere() {
        let ball = Metaballs3D {
            balls: vec![([1.0, 2.0, 3.0], 4.0)],
        };
        assert!(ball.inside(1.0, 2.0, 6.9), "just inside a radius of 4");
        assert!(!ball.inside(1.0, 2.0, 7.1), "just outside");
        let flat = Metaballs2D {
            balls: vec![([0.0, 0.0], 3.0)],
        };
        assert!(
            (flat.sample(3.0, 0.0) - 1.0).abs() < 1e-12,
            "exactly 1 at the radius"
        );
        assert!(
            (flat.sample(0.0, 1.5) - 4.0).abs() < 1e-12,
            "four times as strong at half the distance"
        );
    }

    #[test]
    fn two_balls_merge_between_them() {
        // Two balls of radius 2, 6 apart: alone, the midpoint is 3 from each, outside
        // both. Together their fields add: 4/9 + 4/9 = 0.89, still outside; at 5 apart,
        // 4/6.25 * 2 = 1.28: inside, a bridge between them.
        let apart = Metaballs3D {
            balls: vec![([-3.0, 0.0, 0.0], 2.0), ([3.0, 0.0, 0.0], 2.0)],
        };
        assert!(!apart.inside(0.0, 0.0, 0.0));
        let close = Metaballs3D {
            balls: vec![([-2.5, 0.0, 0.0], 2.0), ([2.5, 0.0, 0.0], 2.0)],
        };
        assert!(close.inside(0.0, 0.0, 0.0));
    }

    // ---- shapes ----

    fn pipe_shape() -> Shape {
        Shape::Pipe {
            height: 60,
            radius: 5,
            skew: 5..=13,
            slant: 0..=2,
            sign: 0.0,
        }
    }

    #[test]
    fn reach_and_vertical_radius_by_shape() {
        assert_eq!(Shape::Cluster { size: 15 }.chunk_radius(), 1);
        assert_eq!(Shape::Cluster { size: 40 }.chunk_radius(), 3);
        assert_eq!(
            Shape::Disc {
                size: 50,
                height: 3
            }
            .chunk_radius(),
            4
        );
        assert_eq!(pipe_shape().chunk_radius(), 1);
        assert_eq!(
            Shape::Disc {
                size: 50,
                height: 3
            }
            .vertical_radius(),
            50
        );
        assert_eq!(pipe_shape().vertical_radius(), 60);
    }

    #[test]
    fn bounds_by_shape() {
        let any = VeinForm::Cluster(Metaballs3D { balls: vec![] });
        assert_eq!(
            Shape::Cluster { size: 7 }.bounds(&any),
            BlockBox {
                min: [-7; 3],
                max: [7; 3]
            }
        );
        assert_eq!(
            Shape::Disc { size: 9, height: 2 }.bounds(&any),
            BlockBox {
                min: [-9, -2, -9],
                max: [9, 2, 9]
            }
        );
        let pipe = VeinForm::Pipe(Pipe {
            sign: 1.0,
            lean: (1.0, 0.0),
            skew: 8,
            slant: 1,
        });
        assert_eq!(
            pipe_shape().bounds(&pipe),
            BlockBox {
                min: [-13, -60, -13],
                max: [13, 60, 13]
            }
        );
        assert_eq!(
            BlockBox::around(2, 1).moved([10, 20, 30]),
            BlockBox {
                min: [8, 19, 28],
                max: [12, 21, 32]
            }
        );
    }

    #[test]
    fn centres_keep_clear_of_the_ends_of_the_range() {
        let mut rng = Rng::new(1);
        for _ in 0..1000 {
            let y = centre_y(&mut rng, &(-80..=20), 25);
            assert!((-55..-5).contains(&y), "{y}");
        }
        assert_eq!(
            centre_y(&mut rng, &(40..=60), 25),
            50,
            "no room: the middle"
        );
    }

    // ---- vein types ----

    fn vein_type(shape: Shape) -> VeinType {
        VeinType {
            name: "test",
            shape,
            rarity: 1,
            density: 0.5,
            y: -64..=100,
            project: false,
            blocks: gravel_pockets(),
        }
    }

    #[test]
    fn veins_start_inside_their_chunk_and_y_range() {
        for shape in [
            Shape::Cluster { size: 20 },
            Shape::Disc {
                size: 30,
                height: 3,
            },
            pipe_shape(),
        ] {
            let t = vein_type(shape);
            for seed in 0..50 {
                let vein = t.create(&mut Rng::new(seed), 32, -48);
                assert!(
                    (32..48).contains(&vein.pos[0]) && (-48..-32).contains(&vein.pos[2]),
                    "{:?}",
                    vein.pos
                );
                assert!(t.y.contains(&vein.pos[1]));
                let matches = matches!(
                    (&t.shape, &vein.form),
                    (Shape::Cluster { .. }, VeinForm::Cluster(_))
                        | (Shape::Disc { .. }, VeinForm::Disc(_))
                        | (Shape::Pipe { .. }, VeinForm::Pipe(_))
                );
                assert!(matches, "{:?} made {:?}", t.shape, vein.form);
            }
        }
    }

    #[test]
    fn pipes_get_their_details_from_their_ranges() {
        let t = vein_type(pipe_shape());
        let (mut skews, mut slants) = (HashSet::new(), HashSet::new());
        for seed in 0..500 {
            let VeinForm::Pipe(pipe) = t.create(&mut Rng::new(seed), 0, 0).form else {
                panic!()
            };
            assert_eq!(pipe.sign, 1.0, "sign 0 is always below the roll");
            assert!(((pipe.lean.0.powi(2) + pipe.lean.1.powi(2)) - 1.0).abs() < 1e-9);
            skews.insert(pipe.skew);
            slants.insert(pipe.slant);
        }
        assert_eq!(skews, (5..=13).collect());
        assert_eq!(slants, (0..=2).collect());
    }

    #[test]
    fn creating_a_vein_is_deterministic() {
        for shape in [
            Shape::Cluster { size: 20 },
            Shape::Disc {
                size: 30,
                height: 3,
            },
            pipe_shape(),
        ] {
            let t = vein_type(shape);
            assert_eq!(
                t.create(&mut Rng::new(77), 0, 0),
                t.create(&mut Rng::new(77), 0, 0)
            );
        }
    }

    fn noise() -> OpenSimplex2D {
        OpenSimplex2D::new(15189385).octaves(2).scaled(0.0, -9.0)
    }

    #[test]
    fn a_cluster_is_dense_inside_its_balls_and_empty_outside() {
        let t = vein_type(Shape::Cluster { size: 20 });
        let vein = Vein {
            pos: [0; 3],
            form: VeinForm::Cluster(Metaballs3D {
                balls: vec![([0.0; 3], 4.0)],
            }),
        };
        assert_eq!(t.chance(&vein, 0, 3, 0, &noise()), 0.5);
        assert_eq!(t.chance(&vein, 0, 5, 0, &noise()), 0.0);
    }

    #[test]
    fn a_disc_thins_towards_its_faces_and_its_outline() {
        let t = vein_type(Shape::Disc {
            size: 30,
            height: 10,
        });
        let vein = Vein {
            pos: [0; 3],
            form: VeinForm::Disc(Metaballs2D {
                balls: vec![([0.0, 0.0], 10.0)],
            }),
        };
        let n = noise();
        // At the middle the field is infinite; one block out it's 100: full strength.
        assert!((t.chance(&vein, 1, 0, 0, &n) - 0.5).abs() < 1e-12);
        // 7 to 10 blocks up it fades from 1 to 0.4.
        assert!((t.chance(&vein, 1, 7, 0, &n) - 0.5).abs() < 1e-12);
        assert!((t.chance(&vein, 1, 10, 0, &n) - 0.2).abs() < 1e-12);
        assert_eq!(t.chance(&vein, 1, 11, 0, &n), 0.0, "past its height");
        // Field 1.5 (radius 10 * sqrt(2/3) out): halfway from 0.6 to 1.
        let x = (100.0f64 / 1.5).sqrt();
        let expected = 0.5 * 0.8;
        let chance = t.density * clamped_map(1.5, 2.0, 1.0, 1.0, 0.6);
        assert!((chance - expected).abs() < 1e-12);
        assert!(
            t.chance(&vein, x.floor() as i32, 0, 0, &n) > 0.4
                && t.chance(&vein, x.floor() as i32, 0, 0, &n) < 0.5
        );
        assert_eq!(t.chance(&vein, 11, 0, 0, &n), 0.0, "outside the outline");
    }

    #[test]
    fn a_pipe_is_a_column_that_tapers_at_its_ends() {
        let straight = Pipe {
            sign: 1.0,
            lean: (1.0, 0.0),
            skew: 0,
            slant: 0,
        };
        let n = noise();
        // The edge noise only ever shrinks the radius (0 to -9), so the core is always in.
        assert!(pipe_inside(60, 10, &straight, 0, 0, 0, &n));
        assert!(
            !pipe_inside(60, 10, &straight, 11, 0, 0, &n),
            "past the radius"
        );
        assert!(
            !pipe_inside(60, 10, &straight, 0, 60, 0, &n),
            "past its height"
        );
        // The taper starts 30 blocks out (height - 3 * radius) and narrows it to a waist.
        let across = |y| {
            (-12..=12)
                .filter(|&x| pipe_inside(60, 10, &straight, x, y, 0, &n))
                .count()
        };
        assert!(
            across(0) > across(40),
            "{} across at the middle, {} near the end",
            across(0),
            across(40)
        );
        assert!(across(0) >= 3, "the middle reaches out a fair way");
    }

    #[test]
    fn a_pipe_leans_the_way_it_points() {
        let leaning = Pipe {
            sign: 1.0,
            lean: (1.0, 0.0),
            skew: 20,
            slant: 0,
        };
        let n = noise();
        // Near the top (t = 0.5), the column is shifted 10 blocks: x = -10 is its middle.
        let at = |x| pipe_inside(60, 6, &leaning, x, 30, 0, &n);
        assert!(at(-10) && !at(10));
    }

    #[test]
    fn veins_near_finds_the_same_vein_from_every_chunk_it_reaches() {
        let t = VeinType {
            rarity: 4,
            ..vein_type(Shape::Cluster { size: 40 })
        };
        let here: Vec<Vein> = t.veins_near(42, 0, 0);
        let next_door: Vec<Vein> = t.veins_near(42, 1, 0);
        let shared = here.iter().filter(|v| next_door.contains(v)).count();
        assert!(
            shared > 0,
            "{} and {} veins, none shared",
            here.len(),
            next_door.len()
        );
        assert_eq!(t.veins_near(42, 0, 0), here, "deterministic");
        // Radius 3 is a 7x7 square of chunks; 1 in 4 start one.
        let many: usize = (0..20).map(|i| t.veins_near(i, 0, 0).len()).sum();
        assert!(
            (150..350).contains(&many),
            "{many} veins in 20 squares of 49 chunks"
        );
    }

    #[test]
    fn a_vein_starts_one_chunk_in_rarity() {
        let t = VeinType {
            rarity: 10,
            ..vein_type(Shape::Cluster { size: 10 })
        };
        let found: usize = (0..300).map(|c| t.veins_near(7, c * 3, 0).len()).sum();
        // 300 squares of 3x3 chunks: 2700 chunks, so about 270 veins.
        assert!((200..340).contains(&found), "{found}");
    }

    fn rock_chunk(rock: Rock) -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set_height(x, z, 100);
                for y in 0..crate::fill::WORLD_HEIGHT {
                    chunk.set(x, y, z, T::Rock(rock, RockForm::Raw));
                }
            }
        }
        chunk
    }

    fn count(chunk: &TerrainChunk, test: impl Fn(TerrainBlock) -> bool) -> usize {
        let mut n = 0;
        for z in 0..16 {
            for x in 0..16 {
                for y in 0..crate::fill::WORLD_HEIGHT {
                    n += test(chunk.get(x, y, z)) as usize;
                }
            }
        }
        n
    }

    #[test]
    fn place_fills_a_cluster_at_about_its_density() {
        let t = VeinType {
            density: 0.5,
            blocks: graded(Metal::Hematite, [1, 1, 1], &[R::Basalt]),
            ..vein_type(Shape::Cluster { size: 10 })
        };
        let vein = Vein {
            pos: [8, 40, 8],
            form: VeinForm::Cluster(Metaballs3D {
                balls: vec![([0.0; 3], 5.0)],
            }),
        };
        let mut chunk = rock_chunk(R::Basalt);
        t.place(&mut chunk, 0, 0, &vein, &mut Rng::new(1), &noise());
        let ore = count(&chunk, |b| matches!(b, T::Rock(_, RockForm::Ore(_))));
        // A ball of radius 5 is about 515 blocks; half of them.
        assert!((200..320).contains(&ore), "{ore}");
        let block = |x: usize, y: i32, z: usize| chunk.get(x, (y - MIN_Y) as usize, z);
        assert_eq!(
            block(8, 50, 8),
            T::Rock(R::Basalt, RockForm::Raw),
            "outside the ball"
        );
        assert_eq!(
            block(0, 40, 0),
            T::Rock(R::Basalt, RockForm::Raw),
            "outside the ball"
        );
    }

    #[test]
    fn place_only_replaces_its_host_rocks() {
        let t = VeinType {
            density: 1.0,
            blocks: graded(Metal::Hematite, [1, 1, 1], &[R::Basalt]),
            ..vein_type(Shape::Cluster { size: 10 })
        };
        let vein = Vein {
            pos: [8, 40, 8],
            form: VeinForm::Cluster(Metaballs3D {
                balls: vec![([0.0; 3], 5.0)],
            }),
        };
        let mut chunk = rock_chunk(R::Granite);
        t.place(&mut chunk, 0, 0, &vein, &mut Rng::new(1), &noise());
        assert_eq!(
            count(&chunk, |b| matches!(b, T::Rock(_, RockForm::Ore(_)))),
            0
        );
    }

    #[test]
    fn place_only_touches_its_own_chunk_and_y_range() {
        // A vein centred on the corner of chunk (0, 0): from chunk (1, 1) only a corner is
        // in reach, and y is cut off at 42.
        let t = VeinType {
            density: 1.0,
            y: -64..=42,
            ..vein_type(Shape::Cluster { size: 10 })
        };
        let vein = Vein {
            pos: [16, 40, 16],
            form: VeinForm::Cluster(Metaballs3D {
                balls: vec![([0.0; 3], 5.0)],
            }),
        };
        let mut chunk = rock_chunk(R::Basalt);
        t.place(&mut chunk, 1, 1, &vein, &mut Rng::new(1), &noise());
        let gravel = |x: usize, y: i32, z: usize| {
            chunk.get(x, (y - MIN_Y) as usize, z) == T::Rock(R::Basalt, RockForm::Gravel)
        };
        assert!(gravel(0, 40, 0) && gravel(3, 40, 0) && gravel(0, 37, 0));
        assert!(
            gravel(0, 42, 0) && !gravel(0, 43, 0),
            "nothing above the range"
        );
        assert!(!gravel(6, 40, 0), "outside the ball");
    }

    #[test]
    fn surface_veins_are_measured_down_from_the_surface() {
        let t = VeinType {
            density: 1.0,
            project: true,
            y: -20..=-10,
            ..vein_type(Shape::Disc {
                size: 10,
                height: 3,
            })
        };
        let vein = Vein {
            pos: [8, -15, 8],
            form: VeinForm::Disc(Metaballs2D {
                balls: vec![([0.0, 0.0], 6.0)],
            }),
        };
        let mut chunk = rock_chunk(R::Basalt);
        t.place(&mut chunk, 0, 0, &vein, &mut Rng::new(1), &noise());
        let block = |y: i32| chunk.get(9, (y - MIN_Y) as usize, 8);
        // The surface is at 100, so the disc is 85 +- 3.
        assert_eq!(block(85), T::Rock(R::Basalt, RockForm::Gravel));
        assert_eq!(block(-15), T::Rock(R::Basalt, RockForm::Raw));
    }

    // ---- the table ----

    #[test]
    fn the_table_is_sensible() {
        let veins = tfc_veins();
        assert_eq!(veins.len(), 47);
        let names: HashSet<&str> = veins.iter().map(|v| v.name).collect();
        assert_eq!(names.len(), veins.len(), "names (and so seeds) are unique");
        for v in &veins {
            assert!(
                v.rarity > 0 && (0.0..=1.0).contains(&v.density),
                "{}",
                v.name
            );
            assert!(v.y.start() < v.y.end(), "{}", v.name);
            assert!(!v.blocks.is_empty(), "{}", v.name);
            assert!(v.blocks.values().all(|w| w.total() > 0), "{}", v.name);
        }
    }

    #[test]
    fn veins_put_ore_in_the_right_rocks() {
        let veins = tfc_veins();
        let copper = veins
            .iter()
            .find(|v| v.name == "surface_native_copper")
            .unwrap();
        let in_basalt = &copper.blocks[&T::Rock(R::Basalt, RockForm::Raw)];
        let mut rng = Rng::new(5);
        for _ in 0..50 {
            let T::Rock(R::Basalt, RockForm::Ore(Ore::Graded(Metal::NativeCopper, _))) =
                in_basalt.pick(&mut rng)
            else {
                panic!("not copper in basalt")
            };
        }
        assert!(
            !copper
                .blocks
                .contains_key(&T::Rock(R::Granite, RockForm::Raw)),
            "no copper in granite"
        );
        let dike = veins.iter().find(|v| v.name == "granite_dike").unwrap();
        assert_eq!(dike.blocks.len(), 42, "every rock, raw and gravel");
    }

    #[test]
    fn real_chunks_get_some_ore() {
        let veins = Veins::new(42);
        let mut ore = 0;
        for (cx, cz) in [(0, 0), (5, -3), (-8, 12), (20, 20)] {
            let mut chunk = rock_chunk(R::Granite);
            veins.place(&mut chunk, cx, cz);
            ore += count(&chunk, |b| matches!(b, T::Rock(_, RockForm::Ore(_))));
        }
        assert!(ore > 0, "four granite chunks with no ore at all");
    }
}
