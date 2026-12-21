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
//! Most metal veins also scatter **indicators** ([`Indicator`]): small pieces of their
//! ore on the ground above them, or on cave floors near them, so they can be found.
//! They're rolled with the vein, column by column, as in TFC, but can land in the next
//! chunk and depend on its ground, so they're kept on the chunk
//! ([`TerrainChunk::indicators`]) and placed later as features
//! ([`crate::features::Step::UndergroundOres`]).
//!
//! Most veins are in every biome's list; some are only in a few ([`VeinList`]): kaolin under
//! hot wet hills, amethyst and opal by lakes, a ruby-bearing marble belt in collisional
//! mountains. The montane veins are in both the common list and one of their own, so TFC
//! puts them in mountains twice over, which is kept: the veins are the same ones, filled in
//! a second time, so they're denser there.
//!
//! Departures from TFC: geodes, the last thing in its common list, are features here
//! ([`crate::geode`]), since they can cross into the next chunk; and a vein that needs lava
//! near it only looks in its own chunk, where TFC can see 4 blocks into the next.

use std::{collections::HashMap, ops::RangeInclusive};

use crate::{
    biome::Biome,
    biome_noise::clamped_map,
    features::{Condition, Placement},
    fill::{MIN_Y, TerrainBlock, TerrainChunk},
    noise::OpenSimplex2D,
    ore::{Deposit, Grade, Metal, Mineral, Ore},
    plants::Plant,
    rng::Rng,
    rock::{Rock, RockCategory, RockForm},
    soil::{Kaolin, SoilBlock},
    trees::forest::temperature_at,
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
    /// TFC's `Metaballs3D.simple`: a blob roughly `size` blocks across. That's
    /// [`Metaballs3D::with`]`(rng, 5, 7, 0.1 * size, 0.3 * size, 0.5 * size)`: 5 or 6
    /// balls, all positive, so a plain lump.
    ///
    /// * `rng`: Random numbers, used as [`Metaballs3D::with`] says.
    /// * `size`: Roughly how wide the blob is, in blocks.
    pub fn new(rng: &mut Rng, size: i32) -> Self {
        let size = size as f64;
        Self::with(rng, 5, 7, 0.1 * size, 0.3 * size, 0.5 * size)
    }

    /// TFC's `Metaballs3D` constructor.
    ///
    /// - `uniform(rng, min_balls, max_balls)` balls (so up to `max_balls - 1`).
    /// - If `min_strength` is negative, the first `count * -min / (max - min)` of them
    ///   (rounded down) are negative: they take away from the field and carve dents and
    ///   holes in the blob.
    /// - For each ball: its x, then y, then z, each `triangle(rng, radius)`; then its
    ///   strength, `min_strength + rng.next_f64() * -min_strength` for a negative ball
    ///   and `rng.next_f64() * max_strength` for a positive one. (`min_strength` only
    ///   matters for the negative ones, as in TFC.)
    ///
    /// * `rng`: Random numbers.
    /// * `min_balls`, `max_balls`: How many balls: from `min_balls` to
    ///   `max_balls - 1`.
    /// * `min_strength`, `max_strength`: The weakest (most negative) and strongest ball.
    /// * `radius`: How far each ball can be from the middle, on each axis.
    ///
    /// Returns the blob, centred on `(0, 0, 0)`.
    pub fn with(
        rng: &mut Rng,
        min_balls: i32,
        max_balls: i32,
        min_strength: f64,
        max_strength: f64,
        radius: f64,
    ) -> Self {
        let count = uniform(rng, min_balls, max_balls);
        let negative = if min_strength < 0.0 {
            (count as f64 * (-min_strength / (max_strength - min_strength))) as i32
        } else {
            0
        };
        let balls = (0..count)
            .map(|i| {
                let x = triangle(rng, radius);
                let y = triangle(rng, radius);
                let z = triangle(rng, radius);
                let strength = if i < negative {
                    rng.next_f64() * -min_strength + min_strength
                } else {
                    rng.next_f64() * max_strength
                };
                ([x, y, z], strength)
            })
            .collect();
        Self { balls }
    }

    /// Whether a point is inside the blob: the sum, over the balls, of
    /// `strength * |strength| / squared distance to the ball` is more than 1.
    ///
    /// Stops as soon as the total passes 1, as TFC does. The negative balls come first,
    /// so by then they've all been counted.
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

    /// Whether a point is inside (TFC's `inside`). Ask this rather than whether the sample is
    /// at most 1: in the very middle of an outline of size 0 the sample is NaN, which is neither
    /// over 1 nor at most 1, and TFC takes it for outside.
    pub fn contains(&self, x: f64, z: f64) -> bool {
        self.sample(x, z) > 1.0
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
    /// A lens of kaolin clay (TFC's `KaolinDiscVeinFeature`): a disc that doesn't thin
    /// towards its faces, and turns whatever is there to clay by its depth
    /// ([`kaolin_at`]) instead of going by the vein type's `blocks`.
    Kaolin { size: i32, height: i32 },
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
            Shape::Cluster { size } | Shape::Disc { size, .. } | Shape::Kaolin { size, .. } => {
                1 + (size >> 4)
            }
            Shape::Pipe { radius, .. } => 1 + (radius >> 4),
        }
    }

    /// How far a vein's centre is kept from the ends of its y range: `size` for clusters
    /// and discs, `height` for pipes (TFC's `verticalRadius`).
    pub fn vertical_radius(&self) -> i32 {
        match *self {
            Shape::Cluster { size } | Shape::Disc { size, .. } | Shape::Kaolin { size, .. } => size,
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
            (Shape::Disc { size, height } | Shape::Kaolin { size, height }, _) => {
                BlockBox::around(*size, *height)
            }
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

/// How far an indicator's ground may be from its vein's top, in blocks: TFC's `depth`,
/// which is 35 for every vein that has indicators.
pub const INDICATOR_DEPTH: u8 = 35;

/// Small pieces of a vein's ore, scattered near it so it can be found (TFC's
/// `Indicator`).
///
/// For every column of the vein that got at least one ore block, after its ore is in
/// (TFC's `VeinFeature.place`), with the same random numbers as the vein:
///
/// 1. **On the ground**: if `rarity > 0`, one time in `rarity`, pick a column
///    `x + below(15) - below(15)`, `z + below(15) - below(15)` (up to 14 blocks away,
///    so possibly in the next chunk). The piece goes on the ground there if that's within
///    `depth` of the vein's top in that column ([`Condition::OnSurfaceNear`]).
/// 2. **Underground**: `underground_count` times, each going ahead one time in
///    `underground_rarity` (no roll if that's 1): pick `x` as above, then
///    `y = min_y + below(max_y - min_y) + below(32) - below(8)` (the `below` only if
///    `max_y > min_y`; biased upwards, as TFC says), then `z`. The piece goes there if
///    it's a cave floor well under the surface ([`Condition::CaveFloor`]). `min_y` and
///    `max_y` are the vein's y range cut to its box.
///
/// TFC allows a weighted list of blocks and picks one only once a spot passes its
/// checks; every vein uses a single block, so there's no pick and no random number
/// spent on it, which is what lets the checks wait until the features are applied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Indicator {
    /// How far the ground may be from the vein's top, in blocks.
    pub depth: u8,
    /// One column of the vein in this many puts a piece on the ground; 0 for never.
    pub rarity: u32,
    /// Each underground try goes ahead one time in this many.
    pub underground_rarity: u32,
    /// How many underground tries each column of the vein makes.
    pub underground_count: u32,
    /// What the piece is.
    pub block: TerrainBlock,
}

impl Indicator {
    /// Pieces of `metal` on the ground above the vein, from one column in `rarity`.
    pub fn surface(metal: Metal, rarity: u32) -> Option<Self> {
        Some(Self {
            depth: INDICATOR_DEPTH,
            rarity,
            underground_rarity: 1,
            underground_count: 0,
            block: TerrainBlock::SmallOre(metal),
        })
    }

    /// Pieces of `metal` on cave floors near the vein, `count` tries per column. For
    /// the deep veins, whose tops are too far down for anything on the ground.
    pub fn underground(metal: Metal, count: u32) -> Option<Self> {
        Some(Self {
            depth: INDICATOR_DEPTH,
            rarity: 0,
            underground_rarity: 1,
            underground_count: count,
            block: TerrainBlock::SmallOre(metal),
        })
    }

    /// Rolls this indicator's pieces for one column of a vein, in TFC's order (see
    /// [`Indicator`]).
    ///
    /// * `x`, `z`: The column, in world blocks.
    /// * `vein_top`: The highest y an ore block went in, in this column.
    /// * `ys`: The vein's y range, cut to its box.
    /// * `rng`: The vein's random numbers, carried on from placing its ore.
    /// * `out`: Where the placements go.
    fn scatter(
        &self,
        x: i32,
        z: i32,
        vein_top: i32,
        ys: &RangeInclusive<i32>,
        rng: &mut Rng,
        out: &mut Vec<Placement>,
    ) {
        // `a + f() - g()` runs `f` before `g`, as Java does: the order matters, since
        // each call takes the next random number.
        let nearby = |rng: &mut Rng, c: i32| c + rng.below(15) as i32 - rng.below(15) as i32;
        if self.rarity > 0 && rng.below(self.rarity) == 0 {
            let ix = nearby(rng, x);
            let iz = nearby(rng, z);
            out.push(Placement {
                pos: [ix, vein_top, iz],
                block: self.block,
                condition: Condition::OnSurfaceNear { depth: self.depth },
            });
        }
        let (min_y, max_y) = (*ys.start(), *ys.end());
        for _ in 0..self.underground_count {
            if self.underground_rarity != 1 && rng.below(self.underground_rarity) != 0 {
                continue;
            }
            let ix = nearby(rng, x);
            let spread = if max_y > min_y {
                rng.below((max_y - min_y) as u32) as i32
            } else {
                0
            };
            let iy = min_y + spread + rng.below(32) as i32 - rng.below(8) as i32;
            let iz = nearby(rng, z);
            out.push(Placement {
                pos: [ix, iy, iz],
                block: self.block,
                condition: Condition::CaveFloor,
            });
        }
    }
}

/// Whether a vein's heights are heights, or measured from the surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Follows {
    /// They're heights.
    Nothing,
    /// They're measured from the first free block above the column's ground (TFC's
    /// `project`): y -1 is the top block.
    Surface,
    /// The same, but from the surface of a column up to 15 blocks away on each axis, the
    /// same way for the whole vein (TFC's `project_offset`): so a seam has the shape of the
    /// hills above it without running just under the grass everywhere.
    SurfaceNearby,
}

/// What filling a vein in needs to know past its own chunk.
pub struct Around<'a> {
    /// The pipes' edge noise.
    pub noise: &'a OpenSimplex2D,
    /// The top solid block of a column outside the chunk (TFC y), for veins that follow the
    /// surface somewhere else ([`Follows::SurfaceNearby`]): x, then z, in blocks.
    pub height: &'a dyn Fn(i32, i32) -> i32,
}

/// What a block in a lens of kaolin becomes (TFC's
/// `KaolinDiscVeinFeature.getStateToGenerate`): grass turns to kaolin grass; dirt, stone,
/// gravel and snow to red clay in the top of the lens, pink in the middle, white below.
///
/// * `block`: The block there.
/// * `dy`: How far above the lens's middle it is.
///
/// Returns the clay, or `None` if it's left alone (sand, other clays, ores).
pub fn kaolin_at(block: TerrainBlock, dy: i32) -> Option<TerrainBlock> {
    match block {
        T::Soil(SoilBlock::Grass, _) => Some(T::Kaolin(Kaolin::Grass)),
        T::Snow
        | T::Stone
        | T::Gravel
        | T::Rock(_, RockForm::Raw | RockForm::Hardened | RockForm::Gravel) => {
            Some(T::Kaolin(kaolin_band(dy)))
        }
        block if crate::features::dirt(block) => Some(T::Kaolin(kaolin_band(dy))),
        _ => None,
    }
}

/// The colour of kaolin `dy` blocks above its lens's middle.
fn kaolin_band(dy: i32) -> Kaolin {
    match dy {
        -1.. => Kaolin::Red,
        -3..=-2 => Kaolin::Pink,
        _ => Kaolin::White,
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
    /// Whether its heights are measured from the surface.
    pub follows: Follows,
    /// Whether it only goes in columns with lava near them at y -55 (TFC's `near_lava`:
    /// sulfur), within 4 blocks on x and z.
    pub near_lava: bool,
    /// What it replaces, and the weighted choice of what each becomes.
    pub blocks: HashMap<TerrainBlock, Weighted<TerrainBlock>>,
    /// The small pieces of ore it scatters to show where it is, if any.
    pub indicator: Option<Indicator>,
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
            Shape::Disc { size, .. } | Shape::Kaolin { size, .. } => {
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
            (Shape::Kaolin { height, .. }, VeinForm::Disc(balls)) => {
                let sample = balls.sample(x as f64, z as f64);
                if y.abs() <= *height && sample > 1.0 {
                    self.density * clamped_map(sample, 2.0, 1.0, 1.0, 0.6)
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
    ///    first free block above the ground (TFC's `OCEAN_FLOOR_WG` height) of the column,
    ///    or of one near it ([`Follows`]), else 0. A vein that needs lava skips the column
    ///    if there's none near. Then for each y in the box, bottom up:
    ///    - roll `rng.next_f64()`; carry on only if it's under `self.chance(vein, ...)`
    ///      at the block's offset from the centre (`x - pos[0]` and so on);
    ///    - the block is at height `y + lift`. If that's outside the world, skip it;
    ///    - if `self.blocks` has the block that's there, replace it with a pick from
    ///      that list.
    ///
    /// The roll comes first, for every block in the box, as in TFC. After each column,
    /// if any ore went into it, its indicator's pieces are rolled (see [`Indicator`]),
    /// from the same random numbers, and pushed onto `indicators`.
    ///
    /// * `chunk`: The chunk's blocks and heights.
    /// * `chunk_x`, `chunk_z`: The chunk, in chunks.
    /// * `vein`: The vein, from [`VeinType::veins_near`].
    /// * `rng`: This chunk's random numbers for this vein type.
    /// * `around`: The pipes' edge noise, and the heights of the chunks around this one.
    /// * `indicators`: Where the indicator placements go.
    #[expect(
        clippy::too_many_arguments,
        reason = "the chunk, the vein, and the shared state its rolls use; one caller"
    )]
    pub fn place(
        &self,
        chunk: &mut TerrainChunk,
        chunk_x: i32,
        chunk_z: i32,
        vein: &Vein,
        rng: &mut Rng,
        around: &Around,
        indicators: &mut Vec<Placement>,
    ) {
        let bounds = self.shape.bounds(&vein.form).moved(vein.pos);
        let (min_x, min_z) = (16 * chunk_x, 16 * chunk_z);
        let xs = bounds.min[0].max(min_x)..=bounds.max[0].min(min_x + 15);
        let ys = bounds.min[1].max(*self.y.start())..=bounds.max[1].min(*self.y.end());
        let zs = bounds.min[2].max(min_z)..=bounds.max[2].min(min_z + 15);
        let [shift_x, shift_z] = self.surface_shift(vein.pos);
        for x in xs {
            for z in zs.clone() {
                let (lx, lz) = ((x - min_x) as usize, (z - min_z) as usize);
                let lift = match self.follows {
                    Follows::Nothing => 0,
                    Follows::Surface | Follows::SurfaceNearby => {
                        let (sx, sz) = (x + shift_x, z + shift_z);
                        let (ox, oz) = (sx - min_x, sz - min_z);
                        let top = if (0..16).contains(&ox) && (0..16).contains(&oz) {
                            chunk.height(ox as usize, oz as usize)
                        } else {
                            (around.height)(sx, sz)
                        };
                        top + 1
                    }
                };
                if self.near_lava && !lava_near(chunk, lx, lz) {
                    continue;
                }
                // The highest ore block in this column so far (TFC's `maxVeinY`).
                let mut top = None;
                for y in ys.clone() {
                    let [cx, cy, cz] = vein.pos;
                    if rng.next_f64() >= self.chance(vein, x - cx, y - cy, z - cz, around.noise) {
                        continue;
                    }
                    let ly = y + lift - MIN_Y;
                    if !(0..crate::fill::WORLD_HEIGHT as i32).contains(&ly) {
                        continue;
                    }
                    let here = chunk.get(lx, ly as usize, lz);
                    let becomes = match self.shape {
                        Shape::Kaolin { .. } => kaolin_at(here, y - cy),
                        _ => self.blocks.get(&here).map(|choices| choices.pick(rng)),
                    };
                    if let Some(block) = becomes {
                        chunk.set(lx, ly as usize, lz, block);
                        top = Some(y + lift);
                    }
                }
                if let (Some(indicator), Some(top)) = (&self.indicator, top) {
                    indicator.scatter(x, z, top, &ys, rng, indicators);
                }
            }
        }
    }
}

impl VeinType {
    /// How far away the surface this vein follows is, on x and z: up to 15 blocks each way
    /// if it follows the surface nearby, the same for every chunk the vein is in, or none.
    ///
    /// * `pos`: The vein's centre, which seeds it.
    fn surface_shift(&self, pos: [i32; 3]) -> [i32; 2] {
        if self.follows != Follows::SurfaceNearby {
            return [0, 0];
        }
        let [x, y, z] = pos.map(|c| c as u32 as u64);
        let mut rng = Rng::from_parts(&[182_739_412_341, x, y, z]);
        [(); 2].map(|_| rng.below(16) as i32 - rng.below(16) as i32)
    }
}

/// Whether there's lava within 4 blocks of a column on x and z, at y -55, near the top of
/// the lava that fills the deepest caves (TFC's `VeinFeature.isNearLava`). Only this chunk
/// is looked at.
///
/// * `chunk`: The chunk.
/// * `lx`, `lz`: The column, in the chunk.
fn lava_near(chunk: &TerrainChunk, lx: usize, lz: usize) -> bool {
    let ly = (-55 - MIN_Y) as usize;
    let reach = |c: usize| c.saturating_sub(4)..=(c + 4).min(15);
    reach(lx).any(|x| reach(lz).any(|z| chunk.get(x, ly, z) == T::Lava))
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
    /// The common list.
    common: Vec<VeinType>,
    /// The lists only some biomes have, but the montane one, which is part of the common.
    kaolin: VeinType,
    river: [VeinType; 2],
    marble_belt: VeinType,
    /// TFC's `PipeVeinFeature.radiusEdgeNoise`: a fixed seed, so the same in every world.
    edge_noise: OpenSimplex2D,
}

/// One of TFC's lists of veins (its `in_biome/veins` tags), and the biomes that run it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VeinList {
    /// The veins every biome has.
    Common,
    /// Kaolin.
    Kaolin,
    /// The montane veins, which the common list has too.
    Montane,
    /// The montane veins again: some biomes (those with kaolin as well, say) have them a
    /// generation step later than others, so a chunk with both kinds near runs them twice.
    MontaneLater,
    /// Amethyst and opal, by lakes.
    River,
    /// Amethyst and opal a step later: rift lakes.
    RiverLater,
    /// The ruby marble belt.
    CollisionalMountains,
}

impl VeinList {
    /// Every list, in the order they run.
    pub const ALL: [VeinList; 7] = [
        VeinList::Common,
        VeinList::Kaolin,
        VeinList::Montane,
        VeinList::River,
        VeinList::MontaneLater,
        VeinList::RiverLater,
        VeinList::CollisionalMountains,
    ];

    /// Whether a biome has the list (from TFC's `worldgen/biome` files).
    ///
    /// * `biome`: The biome.
    pub fn in_biome(self, biome: Biome) -> bool {
        use Biome::*;
        match self {
            VeinList::Common => true,
            VeinList::Kaolin => matches!(
                biome,
                AncientShieldVolcano
                    | Badlands
                    | Buttes
                    | Canyons
                    | CenoteHighlands
                    | CenotePlateau
                    | CenoteRollingHills
                    | DolineHighlands
                    | DolinePlateau
                    | DolineRollingHills
                    | DormantShieldVolcano
                    | ExtinctShieldVolcano
                    | ExtremeDolineMountains
                    | ExtremeDolinePlateau
                    | Highlands
                    | Mesas
                    | OldMountains
                    | Plateau
                    | PlateauWide
                    | RiftLake
                    | RiftValley
                    | RollingHills
                    | ShilinHighlands
                    | ShilinHills
                    | ShilinPlateau
                    | StairStepCanyons
                    | TowerKarstHighlands
                    | TowerKarstHills
                    | VolcanicMountainIslands
            ),
            VeinList::Montane => matches!(
                biome,
                ActiveShieldVolcano
                    | CollisionalMountains
                    | GlaciallyCarvedMountains
                    | GlaciallyCarvedOceanicMountains
                    | GlaciallyCarvedVolcanicMountains
                    | GlaciallyCarvedVolcanicOceanicMountains
                    | GlaciatedMountains
                    | GlaciatedOceanicMountains
                    | GlaciatedShieldVolcano
                    | GlaciatedVolcanicMountains
                    | GlaciatedVolcanicOceanicMountains
                    | IceSheetMountains
                    | IceSheetMountainsEdge
                    | IceSheetOceanicMountains
                    | IceSheetOceanicMountainsEdge
                    | IceSheetShieldVolcano
                    | IceSheetVolcanicMountains
                    | IceSheetVolcanicOceanicMountains
                    | MountainLake
                    | Mountains
                    | OceanicMountains
                    | OceanicVolcanicArc
                    | OldMountainLake
                    | OldShieldVolcanoShore
                    | ShieldVolcanoShore
                    | SunkenShieldVolcano
                    | TowerKarstBay
                    | TowerKarstCanyons
                    | TowerKarstPlains
                    | VolcanicIsland
                    | VolcanicMountainLake
                    | VolcanicMountains
                    | VolcanicOceanicMountains
            ),
            VeinList::MontaneLater => matches!(
                biome,
                AncientShieldVolcano
                    | DormantShieldVolcano
                    | ExtinctShieldVolcano
                    | ExtremeDolineMountains
                    | OceanicMountainLake
                    | OldMountains
                    | TowerKarstHighlands
                    | TowerKarstHills
                    | TowerKarstLake
                    | VolcanicMountainIslands
                    | VolcanicOceanicMountainLake
            ),
            VeinList::River => matches!(
                biome,
                Lake | MeltwaterLake
                    | OceanicMountainLake
                    | River
                    | TowerKarstLake
                    | VolcanicOceanicMountainLake
            ),
            VeinList::RiverLater => biome == RiftLake,
            VeinList::CollisionalMountains => biome == CollisionalMountains,
        }
    }
}

impl Veins {
    /// TFC's veins, for a world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            common: tfc_veins(),
            kaolin: kaolin_disc(),
            river: [
                lake_gem(Mineral::Amethyst, &AMETHYST_HOSTS),
                lake_gem(Mineral::Opal, &OPAL_HOSTS),
            ],
            marble_belt: ruby_marble_belt(),
            edge_noise: OpenSimplex2D::new(15189385).octaves(2).scaled(0.0, -9.0),
        }
    }

    /// The vein types of a list, in the order they're placed.
    ///
    /// * `list`: Which list.
    pub fn types(&self, list: VeinList) -> impl Iterator<Item = &VeinType> {
        use std::slice::from_ref;
        let (types, montane_only) = match list {
            VeinList::Common => (&self.common[..], false),
            VeinList::Montane | VeinList::MontaneLater => (&self.common[..], true),
            VeinList::Kaolin => (from_ref(&self.kaolin), false),
            VeinList::River | VeinList::RiverLater => (&self.river[..], false),
            VeinList::CollisionalMountains => (from_ref(&self.marble_belt), false),
        };
        types
            .iter()
            .filter(move |t| !montane_only || t.name.starts_with("montane_"))
    }

    /// Puts the veins of every list the chunk's biomes have into the chunk
    /// `(chunk_x, chunk_z)`, in order.
    ///
    /// Each vein type gets its own rng for the chunk and list, seeded from the world seed,
    /// the vein type, the chunk and the list, so one vein type's rolls don't shift
    /// another's, and a montane vein placed twice isn't rolled the same both times.
    ///
    /// Kaolin also needs the chunk to be hot and wet, at its corner and at the bottom of the
    /// world: TFC's `climate` placement runs before anything moves the position. So a lens
    /// can be cut off at a chunk's edge, as in TFC.
    ///
    /// The veins' indicators are kept on the chunk ([`TerrainChunk::add_indicators`]).
    ///
    /// * `chunk`: The chunk, its caves carved.
    /// * `chunk_x`, `chunk_z`: Its position, in chunks.
    /// * `biomes`: The biomes in it and the 8 chunks around it.
    /// * `height`: The top solid block of a column outside the chunk.
    pub fn place(
        &self,
        chunk: &mut TerrainChunk,
        (chunk_x, chunk_z): (i32, i32),
        biomes: &[Biome],
        height: &dyn Fn(i32, i32) -> i32,
    ) {
        let around = Around {
            noise: &self.edge_noise,
            height,
        };
        let mut indicators = Vec::new();
        for (pass, list) in VeinList::ALL.into_iter().enumerate() {
            if !biomes.iter().any(|&biome| list.in_biome(biome))
                || (list == VeinList::Kaolin && !kaolin_climate(chunk))
            {
                continue;
            }
            for vein_type in self.types(list) {
                let mut rng = Rng::from_parts(&[
                    self.seed,
                    vein_type.seed(),
                    chunk_x as u32 as u64,
                    chunk_z as u32 as u64,
                    0x91ac_e5ee_d000_0001 + pass as u64,
                ]);
                for vein in vein_type.veins_near(self.seed, chunk_x, chunk_z) {
                    vein_type.place(
                        chunk,
                        chunk_x,
                        chunk_z,
                        &vein,
                        &mut rng,
                        &around,
                        &mut indicators,
                    );
                }
            }
        }
        chunk.add_indicators(indicators);
    }
}

/// Whether a chunk is hot and wet enough for kaolin: 18 °C and 300 mm of groundwater (TFC's
/// placed `vein/kaolin_disc`).
///
/// * `chunk`: The chunk.
fn kaolin_climate(chunk: &TerrainChunk) -> bool {
    let corner = chunk.climate(0, 0);
    temperature_at(MIN_Y, corner.temperature) >= 18.0 && corner.average_groundwater() >= 300.0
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

/// [`graded`], with one block in eleven the rock's gravel with the metal in it: TFC's
/// deposits in some of its copper and tin veins (weight 10 to the ores' 100).
fn graded_with_deposits(
    metal: Metal,
    deposit: Deposit,
    weights: [u32; 3],
    hosts: &[Rock],
) -> HashMap<TerrainBlock, Weighted<TerrainBlock>> {
    hosts
        .iter()
        .map(|&rock| {
            let ores = Grade::ALL.into_iter().zip(weights).map(|(grade, weight)| {
                let ore = RockForm::Ore(Ore::Graded(metal, grade));
                (weight, T::Rock(rock, ore))
            });
            let deposit = (10, T::Rock(rock, RockForm::Deposit(deposit)));
            (
                T::Rock(rock, RockForm::Raw),
                Weighted::new(ores.chain([deposit])),
            )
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

/// Raw `rock` in place of every raw rock and gravel, and hardened in place of hardened: a
/// dike. The only veins that go in hardened rock.
fn dike(rock: Rock) -> HashMap<TerrainBlock, Weighted<TerrainBlock>> {
    Rock::ALL
        .into_iter()
        .flat_map(|host| {
            [
                (RockForm::Raw, RockForm::Raw),
                (RockForm::Gravel, RockForm::Raw),
                (RockForm::Hardened, RockForm::Hardened),
            ]
            .map(|(from, to)| (T::Rock(host, from), T::Rock(rock, to)))
        })
        .map(|(host, block)| (host, Weighted::new([(1, block)])))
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
/// `worldgen/configured_feature/vein` data. Its geodes, last in the list, are in
/// [`crate::geode`].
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
            blocks: dike(R::Gabbro),
        },
        VeinType {
            name: "surface_native_copper",
            shape: Shape::Cluster { size: 20 },
            rarity: 36,
            density: 0.25,
            y: 40..=100,
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::NativeCopper, 14),
            blocks: graded_with_deposits(
                Metal::NativeCopper,
                Deposit::NativeCopper,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Malachite, 14),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::NativeCopper, 14),
            blocks: graded_with_deposits(
                Metal::NativeCopper,
                Deposit::NativeCopper,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Malachite, 14),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Tetrahedrite, 8),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Malachite, 25),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Tetrahedrite, 25),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::NativeGold, 40),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::underground(Metal::NativeGold, 4),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::NativeSilver, 12),
            blocks: graded(Metal::NativeSilver, [70, 25, 5], &[R::Granite, R::Diorite]),
        },
        VeinType {
            name: "normal_native_silver",
            shape: Shape::Cluster { size: 25 },
            rarity: 25,
            density: 0.6,
            y: -80..=20,
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::underground(Metal::NativeSilver, 9),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Cassiterite, 12),
            blocks: graded_with_deposits(
                Metal::Cassiterite,
                Deposit::Cassiterite,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Bismuthinite, 14),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Bismuthinite, 14),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::underground(Metal::Bismuthinite, 4),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Sphalerite, 12),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Sphalerite, 12),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::underground(Metal::Sphalerite, 5),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Hematite, 24),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Magnetite, 24),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Limonite, 24),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Hematite, 24),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Magnetite, 24),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Limonite, 24),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::surface(Metal::Garnierite, 12),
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: Indicator::underground(Metal::Garnierite, 7),
            blocks: graded(Metal::Garnierite, [15, 25, 60], &[R::Gabbro]),
        },
        VeinType {
            name: "graphite",
            shape: Shape::Cluster { size: 20 },
            rarity: 20,
            density: 0.4,
            y: -30..=60,
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::SurfaceNearby,
            near_lava: false,
            indicator: None,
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
            follows: Follows::SurfaceNearby,
            near_lava: false,
            indicator: None,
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
            name: "sulfur",
            shape: Shape::Disc {
                size: 18,
                height: 5,
            },
            rarity: 4,
            density: 0.25,
            y: -64..=-45,
            follows: Follows::Nothing,
            near_lava: true,
            indicator: None,
            blocks: mineral(
                Mineral::Sulfur,
                &[
                    R::Granite,
                    R::Diorite,
                    R::Gabbro,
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
            name: "tuff_sulfur",
            shape: Shape::Disc {
                size: 18,
                height: 4,
            },
            rarity: 2,
            density: 0.45,
            y: 40..=200,
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
            blocks: mineral(Mineral::Sulfur, &[R::Tuff]),
        },
        VeinType {
            name: "cryolite",
            shape: Shape::Cluster { size: 18 },
            rarity: 16,
            density: 0.7,
            y: -70..=-10,
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
            blocks: mineral(Mineral::Cryolite, &[R::Granite, R::Diorite]),
        },
        VeinType {
            name: "normal_cinnabar",
            shape: Shape::Cluster { size: 18 },
            rarity: 14,
            density: 0.6,
            y: -70..=10,
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::SurfaceNearby,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
            blocks: mineral(Mineral::Emerald, &[R::Granite, R::Diorite, R::Gabbro]),
        },
        VeinType {
            name: "deep_ruby",
            shape: Shape::Cluster { size: 22 },
            rarity: 80,
            density: 0.2,
            y: -70..=-10,
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
            blocks: mineral(Mineral::Ruby, &[R::Marble]),
        },
    ]
}

/// TFC's `vein/kaolin_disc`: a lens of kaolin 8 or 9 blocks thick just under the surface of
/// hot, wet hills, with blood lilies growing over it.
pub fn kaolin_disc() -> VeinType {
    VeinType {
        name: "kaolin",
        shape: Shape::Kaolin {
            size: 18,
            height: 6,
        },
        rarity: 50,
        density: 1.0,
        y: -7..=1,
        follows: Follows::Surface,
        near_lava: false,
        indicator: Some(Indicator {
            depth: INDICATOR_DEPTH,
            rarity: 10,
            underground_rarity: 1,
            underground_count: 0,
            block: T::Plant(Plant::BloodLily),
        }),
        blocks: HashMap::new(),
    }
}

/// The rocks TFC's `vein/amethyst` goes in: the sedimentary and metamorphic ones.
pub const AMETHYST_HOSTS: [Rock; 14] = [
    R::Shale,
    R::Claystone,
    R::Limestone,
    R::Conglomerate,
    R::Dolomite,
    R::Chert,
    R::Chalk,
    R::Tuff,
    R::Quartzite,
    R::Slate,
    R::Phyllite,
    R::Schist,
    R::Gneiss,
    R::Marble,
];

/// The rocks TFC's `vein/opal` goes in: the sedimentary and extrusive ones.
pub const OPAL_HOSTS: [Rock; 12] = [
    R::Shale,
    R::Claystone,
    R::Limestone,
    R::Conglomerate,
    R::Dolomite,
    R::Chert,
    R::Chalk,
    R::Tuff,
    R::Rhyolite,
    R::Basalt,
    R::Andesite,
    R::Dacite,
];

/// TFC's `vein/amethyst` and `vein/opal`, which only differ by their gem and rocks: small
/// sparse discs about the level of the lake beds they're found in.
///
/// * `gem`: The gem, whose name is the vein's.
/// * `hosts`: The rocks it goes in.
fn lake_gem(gem: Mineral, hosts: &[Rock]) -> VeinType {
    VeinType {
        name: gem.name(),
        shape: Shape::Disc { size: 8, height: 4 },
        rarity: 25,
        density: 0.2,
        y: 40..=60,
        follows: Follows::Nothing,
        near_lava: false,
        indicator: None,
        blocks: mineral(gem, hosts),
    }
}

/// TFC's `vein/ruby_marble_belt`: wide sheets of marble with rubies in it, in place of any
/// igneous or metamorphic rock under collisional mountains.
pub fn ruby_marble_belt() -> VeinType {
    let marble = T::Rock(R::Marble, RockForm::Raw);
    let ruby = T::Rock(R::Marble, RockForm::Ore(Ore::Mineral(Mineral::Ruby)));
    let hosts = Rock::ALL
        .into_iter()
        .filter(|r| r.category() != RockCategory::Sedimentary);
    VeinType {
        name: "ruby_marble_belt",
        shape: Shape::Disc {
            size: 50,
            height: 5,
        },
        rarity: 16,
        density: 1.0,
        y: -40..=-4,
        follows: Follows::SurfaceNearby,
        near_lava: false,
        indicator: None,
        blocks: hosts
            .map(|rock| {
                let choices = Weighted::new([(94, marble), (6, ruby)]);
                (T::Rock(rock, RockForm::Raw), choices)
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    // ---- weighted ----

    #[test]
    fn an_outline_of_no_size_holds_nothing_not_even_its_middle() {
        // 0/0 is NaN, which isn't over 1 (nor at most 1: hence `contains`).
        let nothing = Metaballs2D::new(&mut Rng::new(1), 0);
        assert!(nothing.sample(0.0, 0.0).is_nan());
        assert!(!nothing.contains(0.0, 0.0));
    }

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
    fn negative_balls_come_first_in_proportion_to_the_negative_range() {
        // A boulder's blob: 6 or 7 balls from -0.12 * 8 to 0.3 * 8, so 6 * 2/7 = 1
        // negative ball for 6, and 2 for 7.
        let mut counts = HashSet::new();
        for seed in 0..200 {
            let blob = Metaballs3D::with(&mut Rng::new(seed), 6, 8, -0.96, 2.4, 2.4);
            let n = blob.balls.len();
            counts.insert(n);
            let negative = if n == 6 { 1 } else { 2 };
            for (i, &(_, strength)) in blob.balls.iter().enumerate() {
                if i < negative {
                    assert!((-0.96..=0.0).contains(&strength), "{seed} {i} {strength}");
                } else {
                    assert!((0.0..2.4).contains(&strength), "{seed} {i} {strength}");
                }
            }
        }
        assert_eq!(counts, [6, 7].into());
    }

    #[test]
    fn a_negative_ball_cuts_a_hole_in_a_positive_one() {
        let blob = Metaballs3D {
            balls: vec![([0.0; 3], -1.0), ([0.0, 0.0, 2.0], 3.0)],
        };
        assert!(blob.inside(0.0, 0.0, 2.5), "inside the positive ball");
        assert!(!blob.inside(0.0, 0.0, 0.5), "next to the negative one");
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
            follows: Follows::Nothing,
            near_lava: false,
            indicator: None,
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

    /// Nothing around the chunk but the pipes' noise: for veins that stay inside it.
    fn alone(noise: &OpenSimplex2D) -> Around<'_> {
        Around {
            noise,
            height: &|_, _| unreachable!("no vein here looks outside its chunk"),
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
        t.place(
            &mut chunk,
            0,
            0,
            &vein,
            &mut Rng::new(1),
            &alone(&noise()),
            &mut Vec::new(),
        );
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
        t.place(
            &mut chunk,
            0,
            0,
            &vein,
            &mut Rng::new(1),
            &alone(&noise()),
            &mut Vec::new(),
        );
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
        t.place(
            &mut chunk,
            1,
            1,
            &vein,
            &mut Rng::new(1),
            &alone(&noise()),
            &mut Vec::new(),
        );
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
            follows: Follows::Surface,
            near_lava: false,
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
        t.place(
            &mut chunk,
            0,
            0,
            &vein,
            &mut Rng::new(1),
            &alone(&noise()),
            &mut Vec::new(),
        );
        let block = |y: i32| chunk.get(9, (y - MIN_Y) as usize, 8);
        // The first free block is at 101, so the disc is round 86.
        assert_eq!(block(86), T::Rock(R::Basalt, RockForm::Gravel));
        assert_eq!(block(-15), T::Rock(R::Basalt, RockForm::Raw));
    }

    /// Places one solid disc at (8, `y`, 8) in a chunk of `rock` at chunk (0, 0).
    fn place_disc(
        t: &VeinType,
        y: i32,
        chunk: &mut TerrainChunk,
        height: &dyn Fn(i32, i32) -> i32,
    ) {
        let vein = Vein {
            pos: [8, y, 8],
            form: VeinForm::Disc(Metaballs2D {
                balls: vec![([0.0, 0.0], 6.0)],
            }),
        };
        let around = Around {
            noise: &noise(),
            height,
        };
        t.place(
            chunk,
            0,
            0,
            &vein,
            &mut Rng::new(1),
            &around,
            &mut Vec::new(),
        );
    }

    #[test]
    fn a_seam_follows_the_surface_of_somewhere_else() {
        let t = VeinType {
            density: 1.0,
            follows: Follows::SurfaceNearby,
            y: -20..=-10,
            ..vein_type(Shape::Disc {
                size: 10,
                height: 3,
            })
        };
        let pos = (0..500)
            .map(|i| [8, -15, i])
            .find(|&pos| t.surface_shift(pos)[0] >= 12)
            .expect("shifts reach 15");
        assert_eq!(t.surface_shift(pos), t.surface_shift(pos), "fixed");
        for i in 0..200 {
            let shift = t.surface_shift([i, 3, -i]);
            assert!(shift.iter().all(|s| s.abs() <= 15), "{shift:?}");
        }
        // Its own chunk is 100 high and the next ones 60, so it's 40 lower than its ground.
        let vein = Vein {
            pos,
            form: VeinForm::Disc(Metaballs2D {
                balls: vec![([0.0, 0.0], 6.0)],
            }),
        };
        let chunk_z = pos[2].div_euclid(16);
        let mut chunk = rock_chunk(R::Basalt);
        let around = Around {
            noise: &noise(),
            height: &|_, _| 60,
        };
        t.place(
            &mut chunk,
            0,
            chunk_z,
            &vein,
            &mut Rng::new(1),
            &around,
            &mut Vec::new(),
        );
        let z = pos[2].rem_euclid(16) as usize;
        let block = |y: i32| chunk.get(8, (y - MIN_Y) as usize, z);
        assert_eq!(block(46), T::Rock(R::Basalt, RockForm::Gravel));
        assert_eq!(block(86), T::Rock(R::Basalt, RockForm::Raw));
    }

    #[test]
    fn sulfur_only_goes_in_columns_near_lava() {
        let t = VeinType {
            density: 1.0,
            near_lava: true,
            ..vein_type(Shape::Disc {
                size: 10,
                height: 3,
            })
        };
        let gravel = |b| b == T::Rock(R::Basalt, RockForm::Gravel);
        let mut chunk = rock_chunk(R::Basalt);
        place_disc(&t, -50, &mut chunk, &|_, _| 0);
        assert_eq!(count(&chunk, gravel), 0, "no lava");
        chunk.set(3, (-55 - MIN_Y) as usize, 8, T::Lava);
        place_disc(&t, -50, &mut chunk, &|_, _| 0);
        let y = (-50 - MIN_Y) as usize;
        assert!(gravel(chunk.get(7, y, 8)), "4 blocks away");
        assert!(!gravel(chunk.get(8, y, 8)), "5 blocks away");
    }

    // ---- the lists ----

    #[test]
    fn kaolin_is_red_over_pink_over_white_with_grass_on_top() {
        use crate::soil::Soil;
        let stone = T::Rock(R::Granite, RockForm::Raw);
        let turn = |dy| kaolin_at(stone, dy).unwrap();
        assert_eq!([6, -1].map(turn), [T::Kaolin(Kaolin::Red); 2]);
        assert_eq!([-2, -3].map(turn), [T::Kaolin(Kaolin::Pink); 2]);
        assert_eq!([-4, -6].map(turn), [T::Kaolin(Kaolin::White); 2]);
        for soil in Soil::ALL {
            let grass = T::Soil(SoilBlock::Grass, soil);
            assert_eq!(kaolin_at(grass, 0), Some(T::Kaolin(Kaolin::Grass)));
        }
        assert_eq!(kaolin_at(T::DIRT, 0), Some(T::Kaolin(Kaolin::Red)));
        let clay = T::Soil(SoilBlock::Clay, Soil::Entisol);
        assert_eq!(kaolin_at(clay, 0), None);
        assert_eq!(kaolin_at(T::Air, 0), None);
    }

    #[test]
    fn a_lens_of_kaolin_is_solid_to_its_top_and_bottom() {
        let t = kaolin_disc();
        let mut chunk = rock_chunk(R::Granite);
        place_disc(&t, -3, &mut chunk, &|_, _| 0);
        // The first free block is at 101, so its middle is at 98, under 100's ground.
        let block = |y: i32| chunk.get(8, (y - MIN_Y) as usize, 8);
        assert_eq!(block(100), T::Kaolin(Kaolin::Red));
        assert_eq!(block(97), T::Kaolin(Kaolin::Red));
        assert_eq!(block(96), T::Kaolin(Kaolin::Pink));
        assert_eq!(block(94), T::Kaolin(Kaolin::White));
        // Its range ends 7 under the first free block, so that's as deep as it goes.
        assert_eq!(block(93), T::Rock(R::Granite, RockForm::Raw));
    }

    #[test]
    fn each_list_has_its_veins() {
        let veins = Veins::new(42);
        let names = |list| veins.types(list).map(|v| v.name).collect::<Vec<_>>();
        assert_eq!(names(VeinList::Common).len(), 48);
        assert_eq!(names(VeinList::Montane).len(), 11);
        assert_eq!(names(VeinList::Montane), names(VeinList::MontaneLater));
        assert_eq!(names(VeinList::Kaolin), ["kaolin"]);
        assert_eq!(names(VeinList::River), ["amethyst", "opal"]);
        let belt = ["ruby_marble_belt"];
        assert_eq!(names(VeinList::CollisionalMountains), belt);
    }

    #[test]
    fn only_some_biomes_have_the_extra_lists() {
        let lists = |biome: Biome| {
            let has = VeinList::ALL.into_iter().filter(|l| l.in_biome(biome));
            has.collect::<Vec<_>>()
        };
        use VeinList::*;
        assert_eq!(lists(Biome::Plains), [Common]);
        assert_eq!(lists(Biome::Highlands), [Common, Kaolin]);
        assert_eq!(lists(Biome::OldMountains), [Common, Kaolin, MontaneLater]);
        assert_eq!(lists(Biome::Lake), [Common, River]);
        assert_eq!(lists(Biome::RiftLake), [Common, Kaolin, RiverLater]);
        let collisional = [Common, Montane, VeinList::CollisionalMountains];
        assert_eq!(lists(Biome::CollisionalMountains), collisional);
    }

    #[test]
    fn kaolin_needs_a_hot_wet_chunk() {
        let chunk = |temperature, rainfall| {
            let mut chunk = TerrainChunk::new();
            chunk.set_climate(
                0,
                0,
                crate::surface::ColumnClimate {
                    temperature,
                    rainfall,
                    rain_variance: 0.0,
                    base_groundwater: 0.0,
                },
            );
            chunk
        };
        assert!(kaolin_climate(&chunk(18.0, 300.0)));
        assert!(!kaolin_climate(&chunk(17.9, 300.0)));
        assert!(!kaolin_climate(&chunk(18.0, 299.0)));
    }

    #[test]
    fn a_marble_belt_has_a_few_rubies() {
        let belt = ruby_marble_belt();
        assert_eq!(belt.blocks.len(), 13);
        let choices = &belt.blocks[&T::Rock(R::Granite, RockForm::Raw)];
        let rng = &mut Rng::new(1);
        let picked: Vec<_> = (0..1000).map(|_| choices.pick(rng)).collect();
        let marble = T::Rock(R::Marble, RockForm::Raw);
        let rubies = picked.iter().filter(|&&b| b != marble).count();
        assert!((30..=100).contains(&rubies), "{rubies}");
    }

    // ---- indicators ----

    /// A hematite cluster of radius 5 at (8, 40, 8) in basalt, with `indicator`.
    fn hematite_ball(indicator: Option<Indicator>) -> (VeinType, Vein) {
        let t = VeinType {
            density: 0.5,
            blocks: graded(Metal::Hematite, [1, 1, 1], &[R::Basalt]),
            indicator,
            ..vein_type(Shape::Cluster { size: 10 })
        };
        let vein = Vein {
            pos: [8, 40, 8],
            form: VeinForm::Cluster(Metaballs3D {
                balls: vec![([0.0; 3], 5.0)],
            }),
        };
        (t, vein)
    }

    /// How many columns of the chunk have any ore in them.
    fn ore_columns(chunk: &TerrainChunk) -> usize {
        let mut n = 0;
        for z in 0..16 {
            for x in 0..16 {
                n += (0..crate::fill::WORLD_HEIGHT)
                    .any(|y| matches!(chunk.get(x, y, z), T::Rock(_, RockForm::Ore(_))))
                    as usize;
            }
        }
        n
    }

    #[test]
    fn every_column_with_ore_can_put_a_piece_on_the_ground_nearby() {
        // Rarity 1: every column with ore rolls a piece.
        let (t, vein) = hematite_ball(Indicator::surface(Metal::Hematite, 1));
        let mut chunk = rock_chunk(R::Basalt);
        let mut out = Vec::new();
        t.place(
            &mut chunk,
            0,
            0,
            &vein,
            &mut Rng::new(1),
            &alone(&noise()),
            &mut out,
        );
        assert_eq!(out.len(), ore_columns(&chunk));
        for p in &out {
            assert_eq!(p.block, T::SmallOre(Metal::Hematite));
            assert_eq!(p.condition, Condition::OnSurfaceNear { depth: 35 });
            // Within 14 of a column of the ball (x and z 3 to 13), and y is the top
            // of the ore in that column, inside the ball.
            assert!((3 - 14..=13 + 14).contains(&p.pos[0]), "{p:?}");
            assert!((3 - 14..=13 + 14).contains(&p.pos[2]), "{p:?}");
            assert!((35..=45).contains(&p.pos[1]), "{p:?}");
        }
        assert!(
            out.iter().any(|p| !(0..16).contains(&p.pos[0])),
            "some land in the next chunk"
        );
    }

    #[test]
    fn no_ore_means_no_indicators() {
        let (t, vein) = hematite_ball(Indicator::surface(Metal::Hematite, 1));
        let mut chunk = rock_chunk(R::Granite); // hematite here only replaces basalt
        let mut out = Vec::new();
        t.place(
            &mut chunk,
            0,
            0,
            &vein,
            &mut Rng::new(1),
            &alone(&noise()),
            &mut out,
        );
        assert!(out.is_empty());
    }

    #[test]
    fn underground_indicators_try_count_times_per_column_biased_upwards() {
        let (t, vein) = hematite_ball(Indicator::underground(Metal::Hematite, 3));
        let mut chunk = rock_chunk(R::Basalt);
        let mut out = Vec::new();
        t.place(
            &mut chunk,
            0,
            0,
            &vein,
            &mut Rng::new(1),
            &alone(&noise()),
            &mut out,
        );
        assert_eq!(out.len(), 3 * ore_columns(&chunk));
        // The vein's y range cut to its box, then up to 31 above and 7 below.
        let bounds = t.shape.bounds(&vein.form).moved(vein.pos);
        let (min_y, max_y) = (bounds.min[1], bounds.max[1]);
        for p in &out {
            assert_eq!(p.condition, Condition::CaveFloor);
            assert!((min_y - 7..max_y + 31).contains(&p.pos[1]), "{p:?}");
        }
        let mean = out.iter().map(|p| p.pos[1]).sum::<i32>() as f64 / out.len() as f64;
        assert!(
            mean > (min_y + max_y) as f64 / 2.0,
            "biased upwards: {mean}"
        );
    }

    #[test]
    fn rolling_indicators_does_not_change_where_the_ore_goes_without_them() {
        // The indicator's rolls come after each column's ore, so a vein's first column
        // is the same with or without; later ones move, as in TFC.
        let (with, vein) = hematite_ball(Indicator::surface(Metal::Hematite, 1));
        let (without, _) = hematite_ball(None);
        let (mut a, mut b) = (rock_chunk(R::Basalt), rock_chunk(R::Basalt));
        with.place(
            &mut a,
            0,
            0,
            &vein,
            &mut Rng::new(7),
            &alone(&noise()),
            &mut Vec::new(),
        );
        without.place(
            &mut b,
            0,
            0,
            &vein,
            &mut Rng::new(7),
            &alone(&noise()),
            &mut Vec::new(),
        );
        // The box starts at x = 3; x = 3, z = 3 is the first column filled.
        for y in 0..crate::fill::WORLD_HEIGHT {
            assert_eq!(a.get(3, y, 3), b.get(3, y, 3));
        }
    }

    #[test]
    fn the_metal_veins_point_to_their_own_metal() {
        let with: Vec<VeinType> = tfc_veins()
            .into_iter()
            .filter(|v| v.indicator.is_some())
            .collect();
        assert_eq!(with.len(), 26, "every TFC metal vein but fake gold");
        for v in &with {
            let i = v.indicator.unwrap();
            let T::SmallOre(metal) = i.block else {
                panic!("{}: {:?}", v.name, i.block)
            };
            assert!(v.name.ends_with(metal.name()), "{} shows {metal:?}", v.name);
            assert_eq!(i.depth, INDICATOR_DEPTH);
            assert!(
                (i.rarity > 0) != (i.underground_count > 0),
                "{}: on the ground or underground, not both",
                v.name
            );
        }
    }

    // ---- the table ----

    #[test]
    fn the_table_is_sensible() {
        let veins = tfc_veins();
        assert_eq!(veins.len(), 48);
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
            let T::Rock(
                R::Basalt,
                RockForm::Ore(Ore::Graded(Metal::NativeCopper, _))
                | RockForm::Deposit(Deposit::NativeCopper),
            ) = in_basalt.pick(&mut rng)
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
        assert_eq!(
            dike.blocks.len(),
            63,
            "every rock, raw, gravel and hardened"
        );
    }

    #[test]
    fn real_chunks_get_some_ore() {
        let veins = Veins::new(42);
        let mut ore = 0;
        for (cx, cz) in [(0, 0), (5, -3), (-8, 12), (20, 20)] {
            let mut chunk = rock_chunk(R::Granite);
            veins.place(&mut chunk, (cx, cz), &[Biome::Plains], &|_, _| 319);
            ore += count(&chunk, |b| matches!(b, T::Rock(_, RockForm::Ore(_))));
        }
        assert!(ore > 0, "four granite chunks with no ore at all");
    }
}
