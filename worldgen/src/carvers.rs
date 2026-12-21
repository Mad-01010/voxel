//! Carvers: TFC's tunnel caves and canyons (`TFCCaveCarver` and `TFCCanyonCarver`, which
//! are Minecraft's `CaveWorldCarver` and `CanyonWorldCarver` with TFC's settings).
//!
//! A carver is a random walk that cuts as it goes. It starts somewhere in a chunk,
//! heads off in a random direction, and at every step carves an ellipsoid (a squashed
//! sphere) around where it is. Its direction drifts a little each step, so the tunnel
//! winds; its radius swells and shrinks along its length, so it's thin at both ends and
//! fattest in the middle.
//!
//! Like veins, each chunk works out for itself every carver that could reach it. Every
//! chunk within [`RANGE`] chunks rolls, with random numbers seeded from its position,
//! whether each carver starts there; if one does, the chunk replays the whole walk
//! with the same random numbers, but only carves the parts inside itself. Tunnels are
//! up to 112 steps long, which is why the range is so wide.
//!
//! Three carvers, from TFC's data, run in this order:
//!
//! - **cave**: tunnels anywhere from y = -56 to 126, starting in 2% of chunks, sometimes
//!   from a round room.
//! - **deep cave**: the same, wider, below y = 48, in 8% of chunks.
//! - **canyon**: deep narrow ravines from y = 10 to 67, in 1% of chunks.
//!
//! What a carved block becomes (air, water, lava, or still rock) is the aquifers' to say, as
//! for the noise caves ([`crate::caves::Filling`]).

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::{
    caves::{CarvingMask, Filling, carve},
    fill::{MIN_Y, TerrainChunk, WORLD_HEIGHT},
    rng::Rng,
};

/// How many chunks away a carver can start and still reach a chunk (Minecraft's 8).
pub const RANGE: i32 = 8;

/// A tunnel's full length in steps: `(4 * 2 - 1) * 16`, Minecraft's `getRange() * 2 - 1`
/// chunks of 16 blocks, one block per step.
const TUNNEL_LENGTH: i32 = 112;

// ---- random number helpers (Minecraft's) ----

fn next_f32(rng: &mut Rng) -> f32 {
    rng.next_f64() as f32
}

/// Uniform from `min` up to `max` (Minecraft's `UniformFloat` and `Mth.randomBetween`).
fn between(rng: &mut Rng, min: f32, max: f32) -> f32 {
    next_f32(rng) * (max - min) + min
}

/// A whole number from `min` to `max` inclusive (Minecraft's `UniformHeight`).
fn between_inclusive(rng: &mut Rng, min: i32, max: i32) -> i32 {
    min + rng.below((max - min + 1) as u32) as i32
}

/// Minecraft's `TrapezoidFloat`: from `min` to `max`, equally likely across a middle
/// `plateau` wide and tailing off linearly either side. The sum of two uniform numbers
/// whose ranges add up to the full width.
fn trapezoid(rng: &mut Rng, min: f32, max: f32, plateau: f32) -> f32 {
    let width = max - min;
    let tail = (width - plateau) / 2.0;
    min + next_f32(rng) * (width - tail) + next_f32(rng) * tail
}

// ---- carving an ellipsoid ----

/// The centre of the chunk `(chunk_x, chunk_z)`, in blocks: 8 in from its corner.
fn chunk_middle(chunk_x: i32, chunk_z: i32) -> (f64, f64) {
    ((16 * chunk_x + 8) as f64, (16 * chunk_z + 8) as f64)
}

/// Where a carver is on its walk, and the chunk it's carving into.
struct Carving<'a> {
    chunk: &'a mut TerrainChunk,
    /// Every block carved is marked here.
    mask: &'a mut CarvingMask,
    /// What each carved block becomes.
    filling: Filling<'a>,
    chunk_x: i32,
    chunk_z: i32,
    /// How many blocks have been carved.
    carved: usize,
}

impl Carving<'_> {
    /// Whether a walk at `(x, z)`, with `steps_left` to go, could still reach this chunk
    /// (Minecraft's `canReach`): if even walking straight at the chunk for the rest of
    /// its steps it would stay further than `thickness + 18` from the chunk's middle,
    /// the rest of the walk can be skipped.
    fn can_reach(&self, x: f64, z: f64, steps_left: i32, thickness: f32) -> bool {
        let (mx, mz) = chunk_middle(self.chunk_x, self.chunk_z);
        let (dx, dz) = (x - mx, z - mz);
        let left = steps_left as f64;
        let reach = thickness as f64 + 2.0 + 16.0;
        dx * dx + dz * dz - left * left <= reach * reach
    }

    /// Carves the part of an ellipsoid inside this chunk (Minecraft's `carveEllipsoid`).
    ///
    /// For every block in this chunk whose centre is inside the ellipse across (x and
    /// z), going down from the top of the ellipsoid: `skip` is given the block's offset
    /// from the centre in units of the radii (so the ellipsoid's surface is at 1) and
    /// its height, and says whether to leave it.
    ///
    /// * `centre`: The ellipsoid's centre.
    /// * `horizontal`, `vertical`: Its radii across and up.
    fn ellipsoid(
        &mut self,
        centre: [f64; 3],
        horizontal: f64,
        vertical: f64,
        skip: &dyn Fn(f64, f64, f64, i32) -> bool,
    ) {
        let [x, y, z] = centre;
        let (mx, mz) = chunk_middle(self.chunk_x, self.chunk_z);
        let reach = 16.0 + horizontal * 2.0;
        if (x - mx).abs() > reach || (z - mz).abs() > reach {
            return;
        }
        let (min_x, min_z) = (16 * self.chunk_x, 16 * self.chunk_z);
        let x_from = ((x - horizontal).floor() as i32 - min_x - 1).max(0);
        let x_to = ((x + horizontal).floor() as i32 - min_x).min(15);
        let z_from = ((z - horizontal).floor() as i32 - min_z - 1).max(0);
        let z_to = ((z + horizontal).floor() as i32 - min_z).min(15);
        // Minecraft keeps a block clear of the bottom, and 7 clear of the top.
        let y_from = ((y - vertical).floor() as i32 - 1).max(MIN_Y + 1);
        let y_to = ((y + vertical).floor() as i32 + 1).min(MIN_Y + WORLD_HEIGHT as i32 - 1 - 7);

        for lx in x_from..=x_to {
            let rel_x = ((min_x + lx) as f64 + 0.5 - x) / horizontal;
            for lz in z_from..=z_to {
                let rel_z = ((min_z + lz) as f64 + 0.5 - z) / horizontal;
                if rel_x * rel_x + rel_z * rel_z >= 1.0 {
                    continue;
                }
                for by in (y_from + 1..=y_to).rev() {
                    let rel_y = (by as f64 - 0.5 - y) / vertical;
                    if skip(rel_x, rel_y, rel_z, by) {
                        continue;
                    }
                    let (lx, ly, lz) = (lx as usize, (by - MIN_Y) as usize, lz as usize);
                    if carve(self.chunk, [lx, ly, lz], 0.0, self.filling) {
                        self.mask.set(lx, ly, lz);
                        self.carved += 1;
                    }
                }
            }
        }
    }
}

// ---- tunnel caves ----

/// A tunnel cave carver's settings (Minecraft's `CaveCarverConfiguration`).
#[derive(Clone, Debug, PartialEq)]
pub struct CaveCarver {
    /// The chance a chunk starts one.
    pub probability: f32,
    /// The heights its tunnels start at.
    pub y: (i32, i32),
    /// Rooms' vertical squash, from this range.
    pub room_y_scale: (f32, f32),
    /// How much wider and taller than usual its tunnels are, each from these ranges.
    pub horizontal_multiplier: (f32, f32),
    pub vertical_multiplier: (f32, f32),
    /// How flat its floors are: blocks below this fraction of the tunnel's height under
    /// its centre aren't carved. From this range.
    pub floor_level: (f32, f32),
}

/// A tunnel's random size, before branching (Minecraft's `getThickness`): `2 * r + r`,
/// 0 to 3, and one time in ten up to 4 times that.
fn tunnel_thickness(rng: &mut Rng) -> f32 {
    let mut thickness = next_f32(rng) * 2.0 + next_f32(rng);
    if rng.below(10) == 0 {
        thickness *= next_f32(rng) * next_f32(rng) * 3.0 + 1.0;
    }
    thickness
}

/// Whether a cave leaves a block: below its floor, or outside the ellipsoid (Minecraft's
/// `CaveWorldCarver.shouldSkip`).
fn cave_skip(rel_x: f64, rel_y: f64, rel_z: f64, floor: f64) -> bool {
    rel_y <= floor || rel_x * rel_x + rel_y * rel_y + rel_z * rel_z >= 1.0
}

/// The settings of one tunnel, which stay the same along it and its branches.
#[derive(Clone, Copy)]
struct Tunnel {
    horizontal_multiplier: f64,
    vertical_multiplier: f64,
    floor: f64,
}

impl CaveCarver {
    /// Carves the caves starting in chunk `(start_x, start_z)` into `carving`'s chunk
    /// (Minecraft's `CaveWorldCarver.carve`).
    ///
    /// Up to 14 cave systems, usually 0 to 2 (three nested `below`s pile the odds
    /// towards small numbers). Each has a start point, its size multipliers and floor;
    /// one time in four a round room there, and then 1 to 4 tunnels from it instead of
    /// one. Each tunnel heads off in a random direction, a little up or down, for 84 to
    /// 112 steps.
    fn carve(&self, carving: &mut Carving, rng: &mut Rng, start_x: i32, start_z: i32) {
        let a = rng.below(15) + 1;
        let b = rng.below(a) + 1;
        let systems = rng.below(b);
        for _ in 0..systems {
            let x = (16 * start_x + rng.below(16) as i32) as f64;
            let y = between_inclusive(rng, self.y.0, self.y.1) as f64;
            let z = (16 * start_z + rng.below(16) as i32) as f64;
            let tunnel = Tunnel {
                horizontal_multiplier: between(
                    rng,
                    self.horizontal_multiplier.0,
                    self.horizontal_multiplier.1,
                ) as f64,
                vertical_multiplier: between(
                    rng,
                    self.vertical_multiplier.0,
                    self.vertical_multiplier.1,
                ) as f64,
                floor: between(rng, self.floor_level.0, self.floor_level.1) as f64,
            };
            let mut tunnels = 1;
            if rng.below(4) == 0 {
                let y_scale = between(rng, self.room_y_scale.0, self.room_y_scale.1) as f64;
                let radius = 1.0 + next_f32(rng) as f64 * 6.0;
                // Minecraft's `createRoom`: radius 1.5 + radius, squashed by y_scale.
                let horizontal = 1.5 + radius;
                let floor = tunnel.floor;
                carving.ellipsoid(
                    [x + 1.0, y, z],
                    horizontal,
                    horizontal * y_scale,
                    &|rx, ry, rz, _| cave_skip(rx, ry, rz, floor),
                );
                tunnels += rng.below(4);
            }
            for _ in 0..tunnels {
                let yaw = next_f32(rng) * TAU;
                let pitch = (next_f32(rng) - 0.5) / 4.0;
                let thickness = tunnel_thickness(rng);
                let length = TUNNEL_LENGTH - rng.below((TUNNEL_LENGTH / 4) as u32) as i32;
                let seed = rng.next_u64();
                carve_tunnel(
                    carving,
                    seed,
                    tunnel,
                    [x, y, z],
                    thickness,
                    yaw,
                    pitch,
                    0,
                    length,
                    1.0,
                );
            }
        }
    }
}

/// One tunnel's random walk (Minecraft's `CaveWorldCarver.createTunnel`).
///
/// At each step from `step` up to `length`:
///
/// - The radius: `1.5 + sin(pi * step / length) * thickness`: thin at both ends, fattest
///   halfway. Times `y_scale` for the vertical radius.
/// - Move one block along the direction (`yaw` around, `pitch` up).
/// - Steer: the pitch relaxes towards level (by 0.92 or 0.7 a step, one tunnel in six
///   staying steep), and both angles drift by a velocity that's itself nudged randomly
///   and damped every step, so the tunnel curves smoothly instead of jittering.
/// - At one random step in its middle half, a thick enough tunnel splits: two narrower
///   branches go off at right angles, and this tunnel stops.
/// - Three steps in four, carve the ellipsoid there, unless the rest of the walk can't
///   reach this chunk, in which case stop.
#[allow(clippy::too_many_arguments)]
fn carve_tunnel(
    carving: &mut Carving,
    seed: u64,
    tunnel: Tunnel,
    start: [f64; 3],
    thickness: f32,
    mut yaw: f32,
    mut pitch: f32,
    step: i32,
    length: i32,
    y_scale: f64,
) {
    let mut rng = Rng::new(seed);
    let branch_at = rng.below((length / 2) as u32) as i32 + length / 4;
    let steep = rng.below(6) == 0;
    let (mut yaw_speed, mut pitch_speed) = (0.0f32, 0.0f32);
    let [mut x, mut y, mut z] = start;

    for i in step..length {
        let horizontal = 1.5 + (PI * i as f32 / length as f32).sin() as f64 * thickness as f64;
        let vertical = horizontal * y_scale;
        let level = pitch.cos();
        x += (yaw.cos() * level) as f64;
        y += pitch.sin() as f64;
        z += (yaw.sin() * level) as f64;
        pitch *= if steep { 0.92 } else { 0.7 };
        pitch += pitch_speed * 0.1;
        yaw += yaw_speed * 0.1;
        pitch_speed *= 0.9;
        yaw_speed *= 0.75;
        pitch_speed += (next_f32(&mut rng) - next_f32(&mut rng)) * next_f32(&mut rng) * 2.0;
        yaw_speed += (next_f32(&mut rng) - next_f32(&mut rng)) * next_f32(&mut rng) * 4.0;

        if i == branch_at && thickness > 1.0 {
            for turn in [-FRAC_PI_2, FRAC_PI_2] {
                let branch_thickness = next_f32(&mut rng) * 0.5 + 0.5;
                let branch_seed = rng.next_u64();
                carve_tunnel(
                    carving,
                    branch_seed,
                    tunnel,
                    [x, y, z],
                    branch_thickness,
                    yaw + turn,
                    pitch / 3.0,
                    i,
                    length,
                    1.0,
                );
            }
            return;
        }

        if rng.below(4) != 0 {
            if !carving.can_reach(x, z, length - i, thickness) {
                return;
            }
            let floor = tunnel.floor;
            carving.ellipsoid(
                [x, y, z],
                horizontal * tunnel.horizontal_multiplier,
                vertical * tunnel.vertical_multiplier,
                &|rx, ry, rz, _| cave_skip(rx, ry, rz, floor),
            );
        }
    }
}

// ---- canyons ----

/// A canyon carver's settings (Minecraft's `CanyonCarverConfiguration`).
#[derive(Clone, Debug, PartialEq)]
pub struct CanyonCarver {
    pub probability: f32,
    /// The heights it starts at.
    pub y: (i32, i32),
    /// How much taller than wide it is.
    pub y_scale: f64,
    /// How steeply it starts, up or down, from this range.
    pub vertical_rotation: (f32, f32),
    /// Its thickness, from a trapezoid: `(min, max, plateau)`.
    pub thickness: (f32, f32, f32),
    /// Its length, as a fraction of a full 112 steps, from this range.
    pub distance_factor: (f32, f32),
    /// How often the width changes going down its walls: one block in this many.
    pub width_smoothness: u32,
    /// Each step's width is multiplied by a random factor from this range.
    pub horizontal_radius_factor: (f32, f32),
}

impl CanyonCarver {
    /// Carves the canyon starting in chunk `(start_x, start_z)` into `carving`'s chunk
    /// (Minecraft's `CanyonWorldCarver.carve` and `doCarve`).
    ///
    /// A canyon is a single tunnel, not a system: much taller than wide, straighter (its
    /// steering is weaker and damped harder), and with no branches. Its walls are
    /// ragged: a table gives every height its own width factor, changing every few
    /// blocks going up, so the walls step in and out.
    fn carve(&self, carving: &mut Carving, rng: &mut Rng, start_x: i32, start_z: i32) {
        let mut x = (16 * start_x + rng.below(16) as i32) as f64;
        let mut y = between_inclusive(rng, self.y.0, self.y.1) as f64;
        let mut z = (16 * start_z + rng.below(16) as i32) as f64;
        let mut yaw = next_f32(rng) * TAU;
        let mut pitch = between(rng, self.vertical_rotation.0, self.vertical_rotation.1);
        let y_scale = self.y_scale;
        let thickness = trapezoid(rng, self.thickness.0, self.thickness.1, self.thickness.2);
        let length = (TUNNEL_LENGTH as f32
            * between(rng, self.distance_factor.0, self.distance_factor.1))
            as i32;

        let mut rng = Rng::new(rng.next_u64());
        // Minecraft's `initWidthFactors`: a factor for every height of the world.
        let mut widths = vec![0.0f32; WORLD_HEIGHT];
        let mut factor = 1.0f32;
        for (i, width) in widths.iter_mut().enumerate() {
            if i == 0 || rng.below(self.width_smoothness) == 0 {
                factor = 1.0 + next_f32(&mut rng) * next_f32(&mut rng);
            }
            *width = factor * factor;
        }

        let (mut yaw_speed, mut pitch_speed) = (0.0f32, 0.0f32);
        for i in 0..length {
            let mut horizontal =
                1.5 + (i as f32 * PI / length as f32).sin() as f64 * thickness as f64;
            let mut vertical = horizontal * y_scale;
            horizontal *= between(
                &mut rng,
                self.horizontal_radius_factor.0,
                self.horizontal_radius_factor.1,
            ) as f64;
            // Minecraft's `updateVerticalRadius`, with TFC's default 1 and centre 0
            // factors: just a random 0.75 to 1 times.
            vertical *= between(&mut rng, 0.75, 1.0) as f64;
            let level = pitch.cos();
            x += (yaw.cos() * level) as f64;
            y += pitch.sin() as f64;
            z += (yaw.sin() * level) as f64;
            pitch *= 0.7;
            pitch += pitch_speed * 0.05;
            yaw += yaw_speed * 0.05;
            pitch_speed *= 0.8;
            yaw_speed *= 0.5;
            pitch_speed += (next_f32(&mut rng) - next_f32(&mut rng)) * next_f32(&mut rng) * 2.0;
            yaw_speed += (next_f32(&mut rng) - next_f32(&mut rng)) * next_f32(&mut rng) * 4.0;

            if rng.below(4) != 0 {
                if !carving.can_reach(x, z, length - i, thickness) {
                    return;
                }
                let widths = &widths;
                // Minecraft's `CanyonWorldCarver.shouldSkip`: an ellipsoid stretched by
                // this height's width factor, and 6 times taller than its radius says.
                let skip = move |rx: f64, ry: f64, rz: f64, by: i32| {
                    let index = ((by - MIN_Y) as usize).saturating_sub(1);
                    (rx * rx + rz * rz) * widths[index] as f64 + ry * ry / 6.0 >= 1.0
                };
                carving.ellipsoid([x, y, z], horizontal, vertical, &skip);
            }
        }
    }
}

// ---- running them ----

/// Any of the carvers.
#[derive(Clone, Debug, PartialEq)]
pub enum Carver {
    Cave(CaveCarver),
    Canyon(CanyonCarver),
}

impl Carver {
    fn probability(&self) -> f32 {
        match self {
            Carver::Cave(cave) => cave.probability,
            Carver::Canyon(canyon) => canyon.probability,
        }
    }
}

/// TFC's carvers, in order: `cave`, `deep_cave`, `canyon`.
pub fn tfc_carvers() -> Vec<Carver> {
    vec![
        Carver::Cave(CaveCarver {
            probability: 0.02,
            y: (-56, 126),
            room_y_scale: (0.1, 0.9),
            horizontal_multiplier: (1.5, 2.5),
            vertical_multiplier: (1.5, 2.5),
            floor_level: (-1.0, 0.3),
        }),
        Carver::Cave(CaveCarver {
            probability: 0.08,
            y: (-56, 48),
            room_y_scale: (0.1, 0.9),
            horizontal_multiplier: (2.0, 3.5),
            vertical_multiplier: (2.0, 3.5),
            floor_level: (-1.0, 0.3),
        }),
        Carver::Canyon(CanyonCarver {
            probability: 0.01,
            y: (10, 67),
            y_scale: 3.0,
            vertical_rotation: (-0.125, 0.125),
            thickness: (0.0, 6.0, 2.0),
            distance_factor: (0.75, 1.0),
            width_smoothness: 3,
            horizontal_radius_factor: (0.75, 1.0),
        }),
    ]
}

/// Every carver, ready to carve chunks.
pub struct Carvers {
    seed: u64,
    carvers: Vec<Carver>,
}

impl Carvers {
    /// TFC's carvers, for a world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            carvers: tfc_carvers(),
        }
    }

    /// Carves every carver's caves that reach chunk `(chunk_x, chunk_z)` into it
    /// (TFC's `applyCarvers`), marking each carved block in `mask`. Returns how many
    /// blocks were carved.
    ///
    /// For every chunk within [`RANGE`], and every carver in turn: seed an rng from the
    /// world seed, the carver's index and that chunk; if `next_f64() <= probability`, the
    /// carver starts there, and is replayed with the same rng.
    ///
    /// * `filling`: What each carved block becomes.
    pub fn carve(
        &self,
        chunk: &mut TerrainChunk,
        mask: &mut CarvingMask,
        filling: Filling,
        chunk_x: i32,
        chunk_z: i32,
    ) -> usize {
        let mut carving = Carving {
            chunk,
            mask,
            filling,
            chunk_x,
            chunk_z,
            carved: 0,
        };
        for start_x in chunk_x - RANGE..=chunk_x + RANGE {
            for start_z in chunk_z - RANGE..=chunk_z + RANGE {
                for (index, carver) in self.carvers.iter().enumerate() {
                    let mut rng = Rng::from_parts(&[
                        self.seed,
                        0xca_57e5_0000 + index as u64,
                        start_x as u32 as u64,
                        start_z as u32 as u64,
                    ]);
                    if next_f32(&mut rng) > carver.probability() {
                        continue;
                    }
                    match carver {
                        Carver::Cave(cave) => cave.carve(&mut carving, &mut rng, start_x, start_z),
                        Carver::Canyon(canyon) => {
                            canyon.carve(&mut carving, &mut rng, start_x, start_z)
                        }
                    }
                }
            }
        }
        carving.carved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fill::TerrainBlock,
        rock::{Rock, RockForm},
    };

    /// Caves with no aquifers.
    const DRY: Filling = &|_, _| Some(TerrainBlock::Air);

    fn rock_chunk(height: i32) -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set_height(x, z, height);
                for y in MIN_Y..=height {
                    chunk.set(
                        x,
                        (y - MIN_Y) as usize,
                        z,
                        TerrainBlock::Rock(Rock::Granite, RockForm::Raw),
                    );
                }
            }
        }
        chunk
    }

    fn air_at(chunk: &TerrainChunk, x: usize, y: i32, z: usize) -> bool {
        chunk.get(x, (y - MIN_Y) as usize, z) == TerrainBlock::Air
    }

    #[test]
    fn trapezoid_stays_in_range_and_favours_the_middle() {
        let mut rng = Rng::new(1);
        let samples: Vec<f32> = (0..20_000)
            .map(|_| trapezoid(&mut rng, 0.0, 6.0, 2.0))
            .collect();
        assert!(samples.iter().all(|&s| (0.0..6.0).contains(&s)));
        let middle = samples.iter().filter(|&&s| (2.0..4.0).contains(&s)).count();
        let edge = samples.iter().filter(|&&s| s < 1.0).count();
        assert!(
            middle > edge * 4,
            "{middle} in the middle, {edge} at the edge"
        );
    }

    #[test]
    fn an_ellipsoid_carves_a_ball_inside_the_chunk_only() {
        let mut chunk = rock_chunk(100);
        let mut carving = Carving {
            chunk: &mut chunk,
            mask: &mut CarvingMask::new(),
            filling: DRY,
            chunk_x: 0,
            chunk_z: 0,
            carved: 0,
        };
        // A ball of radius 4 centred on the chunk's east edge: only its west half is in.
        carving.ellipsoid([16.0, 40.0, 8.0], 4.0, 4.0, &|rx, ry, rz, _| {
            rx * rx + ry * ry + rz * rz >= 1.0
        });
        let carved = carving.carved;
        assert!(air_at(&chunk, 15, 40, 8) && air_at(&chunk, 13, 40, 8));
        assert!(!air_at(&chunk, 11, 40, 8), "past the radius");
        assert!(!air_at(&chunk, 15, 45, 8), "above the radius");
        // Half a ball of radius 4 is about 134 blocks.
        assert!((100..170).contains(&carved), "{carved}");
    }

    #[test]
    fn a_cave_floor_is_flat() {
        let mut chunk = rock_chunk(100);
        let mut carving = Carving {
            chunk: &mut chunk,
            mask: &mut CarvingMask::new(),
            filling: DRY,
            chunk_x: 0,
            chunk_z: 0,
            carved: 0,
        };
        // Floor at 0: nothing below the centre is carved.
        carving.ellipsoid([8.0, 40.0, 8.0], 5.0, 5.0, &|rx, ry, rz, _| {
            cave_skip(rx, ry, rz, 0.0)
        });
        assert!(air_at(&chunk, 8, 41, 8));
        for x in 0..16 {
            for z in 0..16 {
                assert!(
                    !air_at(&chunk, x, 40, z),
                    "({x}, 40, {z}) is below the floor"
                );
            }
        }
    }

    #[test]
    fn far_away_walks_are_skipped() {
        let mut chunk = rock_chunk(100);
        let carving = Carving {
            chunk: &mut chunk,
            mask: &mut CarvingMask::new(),
            filling: DRY,
            chunk_x: 0,
            chunk_z: 0,
            carved: 0,
        };
        assert!(carving.can_reach(8.0, 8.0, 0, 2.0));
        assert!(
            carving.can_reach(100.0, 8.0, 90, 2.0),
            "90 steps can cover 92 blocks"
        );
        assert!(
            !carving.can_reach(200.0, 8.0, 50, 2.0),
            "50 steps can't cover 192"
        );
    }

    #[test]
    fn a_tunnel_carves_a_trail_through_the_chunk() {
        // Thin enough not to branch, heading east from 20 blocks west of the chunk. It
        // wanders, so try a few seeds and look at the best: it should cross the chunk.
        let tunnel = Tunnel {
            horizontal_multiplier: 1.0,
            vertical_multiplier: 1.0,
            floor: -1.0,
        };
        let best = (0..10)
            .map(|seed| {
                let mut chunk = rock_chunk(150);
                let mut carving = Carving {
                    chunk: &mut chunk,
                    mask: &mut CarvingMask::new(),
                    filling: DRY,
                    chunk_x: 0,
                    chunk_z: 0,
                    carved: 0,
                };
                carve_tunnel(
                    &mut carving,
                    seed,
                    tunnel,
                    [-20.0, 40.0, 8.0],
                    0.9,
                    0.0,
                    0.0,
                    0,
                    112,
                    1.0,
                );
                let carved = carving.carved;
                let columns = (0..16)
                    .filter(|&x| (0..16).any(|z| (20..60).any(|y| air_at(&chunk, x, y, z))))
                    .count();
                (carved, columns)
            })
            .max()
            .unwrap();
        assert!(
            best.0 > 60 && best.1 >= 12,
            "{} blocks carved, across {} of 16 columns",
            best.0,
            best.1
        );
    }

    #[test]
    fn carving_is_deterministic_and_seamless() {
        let carvers = Carvers::new(42);
        let mut a = rock_chunk(120);
        let mut b = rock_chunk(120);
        assert_eq!(
            carvers.carve(&mut a, &mut CarvingMask::new(), DRY, 3, -2),
            carvers.carve(&mut b, &mut CarvingMask::new(), DRY, 3, -2)
        );
        for z in 0..16 {
            for x in 0..16 {
                for y in 0..WORLD_HEIGHT {
                    assert_eq!(a.get(x, y, z), b.get(x, y, z));
                }
            }
        }
    }

    #[test]
    fn tunnels_cross_chunk_borders() {
        // Find a chunk with carving on its east edge; its neighbour should have carving
        // on its west edge, in the same rows.
        let carvers = Carvers::new(42);
        for cx in 0..60 {
            let mut here = rock_chunk(120);
            if carvers.carve(&mut here, &mut CarvingMask::new(), DRY, cx, 0) == 0 {
                continue;
            }
            let edge: Vec<(usize, usize)> = (0..WORLD_HEIGHT)
                .flat_map(|y| (0..16).map(move |z| (y, z)))
                .filter(|&(y, z)| here.get(15, y, z) == TerrainBlock::Air)
                .collect();
            if edge.len() < 10 {
                continue;
            }
            let mut next = rock_chunk(120);
            carvers.carve(&mut next, &mut CarvingMask::new(), DRY, cx + 1, 0);
            let matched = edge
                .iter()
                .filter(|&&(y, z)| next.get(0, y, z) == TerrainBlock::Air)
                .count();
            assert!(
                matched * 2 > edge.len(),
                "only {matched} of {} edge blocks continue",
                edge.len()
            );
            return;
        }
        panic!("no chunk in 60 had a tunnel crossing its east edge");
    }

    #[test]
    fn about_the_right_number_of_chunks_get_carved() {
        let carvers = Carvers::new(42);
        let carved_chunks = (0..100)
            .filter(|&i| {
                let mut chunk = rock_chunk(120);
                carvers.carve(&mut chunk, &mut CarvingMask::new(), DRY, i * 5, i * -3) > 0
            })
            .count();
        // About 11% of chunks start a carver, and each reaches several chunks around.
        assert!(
            (15..95).contains(&carved_chunks),
            "{carved_chunks} of 100 chunks carved"
        );
    }

    #[test]
    fn carvers_never_touch_the_top_of_the_world() {
        let carvers = Carvers::new(42);
        for i in 0..30 {
            let mut chunk = rock_chunk(MIN_Y + WORLD_HEIGHT as i32 - 1);
            carvers.carve(&mut chunk, &mut CarvingMask::new(), DRY, i * 7, i);
            for z in 0..16 {
                for x in 0..16 {
                    assert_ne!(chunk.get(x, WORLD_HEIGHT - 1, z), TerrainBlock::Air);
                    assert_ne!(chunk.get(x, 0, z), TerrainBlock::Air);
                }
            }
        }
    }
}
