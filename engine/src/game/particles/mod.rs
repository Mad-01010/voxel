//! Particles: the small things drifting about, from falling leaves to the bits of a block
//! being broken. This file keeps them and moves them a game tick at a time (Minecraft's
//! `Particle` and `ParticleEngine`); [`kinds`] says how each kind starts, and [`spawn`] when
//! blocks give them off (TFC's `animateTick`s).
//!
//! They're only for show: nothing in the world reads them and nothing is saved.
//!
//! Must not depend on the GPU: it makes [`ParticleSprite`]s for the renderer.

mod kinds;
mod spawn;

use worldgen::{flow::Flow, fluid::Fluid, rng::Rng, surface::ColumnClimate};

use crate::{
    blocks::BlockId,
    world::{
        World,
        snapshot::{ParticleSprite, SpriteImage},
    },
};

pub use spawn::Conditions;

/// The most particles there are at once. Past it, new ones aren't made.
const MAX_PARTICLES: usize = 4096;

/// What particles can see of the world. A trait, so the tests can make up a world of a few
/// blocks instead of generating one.
pub trait Surroundings {
    /// The block at `pos`, or `None` if it isn't loaded.
    fn block(&self, pos: [i32; 3]) -> Option<BlockId>;
    /// The water at `pos`, plain or held by a block.
    fn fluid(&self, pos: [i32; 3]) -> Option<Fluid>;
    /// The climate of the column at `x`, `z`.
    fn climate(&self, x: i32, z: i32) -> Option<ColumnClimate>;
    /// The sky light and block light at `pos`, each 0 to 15.
    fn light(&self, pos: [i32; 3]) -> [u8; 2];
    /// The first y open to the sky in a column: what rain would fall through.
    fn rain_lands_at(&self, x: i32, z: i32) -> Option<i32>;
}

impl Surroundings for World {
    fn block(&self, pos: [i32; 3]) -> Option<BlockId> {
        World::block(self, pos)
    }
    fn fluid(&self, pos: [i32; 3]) -> Option<Fluid> {
        World::fluid(self, pos)
    }
    fn climate(&self, x: i32, z: i32) -> Option<ColumnClimate> {
        self.climate_at(x, z)
    }
    fn light(&self, pos: [i32; 3]) -> [u8; 2] {
        [self.sky_light(pos), self.block_light(pos)]
    }
    fn rain_lands_at(&self, x: i32, z: i32) -> Option<i32> {
        World::rain_lands_at(self, x, z)
    }
}

/// How a particle moves and what ends it: one variant for each kind that does something of
/// its own. (A Rust `enum` whose variants carry data does the job of Java's subclasses:
/// `update` `match`es on it where Java would override `tick`.)
#[derive(Clone, Copy, Debug)]
enum Motion {
    /// Gravity, drag, and resting on the ground (Minecraft's `Particle.tick`): bits of a
    /// broken block, and butterflies and moths (which have no gravity).
    Basic,
    /// A leaf or flake drifting down, turning as it goes (Minecraft's `CherryParticle`).
    Falling {
        spin: f32,
        spin_change: f32,
        drift: f32,
        wind: [f32; 2],
    },
    /// A leaf knocked loose, swaying (TFC's `LeafParticle`).
    Swaying {
        sign: [f32; 2],
        lean: [f32; 2],
        wind: [f32; 2],
    },
    /// Rises, and pops on leaving the water (TFC's `BubbleParticle`).
    Bubble,
    /// Rides a river's surface (TFC's `WaterFlowParticle`).
    Foam { offset: f32 },
    /// Rises and fades away (TFC's `VariableHeightSmokeParticle`).
    Smoke,
    /// Arcs up and falls, reddening (TFC's `SparkParticle`).
    Spark,
    /// Hangs from its ceiling for `hang` ticks, then falls.
    Drip { hang: u32 },
    /// A streak blown along (TFC's `WindParticle`).
    Gust { push: [f32; 2], bob: f32 },
}

/// A particle's picture as it goes by.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Picture {
    /// The same one all along.
    Still(SpriteImage),
    /// A butterfly's or moth's wingbeat: whether it's a moth, and which kind.
    Wings { moth: bool, kind: u8 },
    /// Smoke, breaking up as it ages.
    Smoke,
}

/// One particle. Distances are in blocks and times in game ticks.
#[derive(Clone, Copy, Debug)]
struct Particle {
    position: [f32; 3],
    /// Where it was a tick ago: it's drawn somewhere between.
    previous: [f32; 3],
    velocity: [f32; 3],
    age: u32,
    lifetime: u32,
    /// How wide it's drawn.
    size: f32,
    /// How far it's turned, in radians.
    roll: f32,
    /// How fast it falls: blocks a tick, each tick, over 0.04 (Minecraft's `gravity`).
    gravity: f32,
    /// How much of its speed it keeps each tick.
    friction: f32,
    motion: Motion,
    picture: Picture,
    /// Multiplies the picture: linear RGB and how solid it is.
    colour: [f32; 4],
    /// The block shader's tint flags and climate, for pictures that take a climate colour.
    tint: (u32, [u8; 4]),
    /// Where the tint is worked out: where it came from, for good. Autumn colours differ from
    /// block to block, so a leaf going by where it is now would flicker as it fell.
    tint_at: [f32; 3],
    /// Whether it shines by itself.
    glows: bool,
    /// The sky and block light on it, 0 to 15.
    light: [u8; 2],
    on_ground: bool,
}

/// Whether particles stop at a cell.
///
/// * `world`: The world.
/// * `point`: Somewhere in the cell.
fn solid(world: &impl Surroundings, point: [f32; 3]) -> bool {
    world
        .block(point.map(|c| c.floor() as i32))
        .is_some_and(BlockId::is_opaque)
}

impl Particle {
    /// Moves it, an axis at a time, stopping at solid blocks on the ones that run into one
    /// (Minecraft's `Particle.move`, against whole blocks).
    ///
    /// * `world`: The world.
    /// * `by`: How far.
    fn advance(&mut self, world: &impl Surroundings, by: [f32; 3]) {
        self.on_ground = false;
        for axis in [1, 0, 2] {
            if by[axis] == 0.0 {
                continue;
            }
            let mut to = self.position;
            to[axis] += by[axis];
            // One already inside a block (a bit of the block just broken, say) moves freely.
            if solid(world, to) && !solid(world, self.position) {
                self.on_ground |= axis == 1 && by[axis] < 0.0;
                self.velocity[axis] = 0.0;
            } else {
                self.position = to;
            }
        }
    }

    /// Ages and moves it by a tick.
    ///
    /// * `world`: The world.
    /// * `rng`: Random numbers.
    ///
    /// Returns whether it's still there.
    fn update(&mut self, world: &impl Surroundings, rng: &mut Rng) -> bool {
        self.previous = self.position;
        self.age += 1;
        if self.age > self.lifetime {
            return false;
        }
        match self.motion {
            Motion::Basic => {
                self.velocity[1] -= 0.04 * self.gravity;
                self.advance(world, self.velocity);
                self.slow();
            }
            Motion::Falling {
                ref mut spin,
                spin_change,
                drift,
                wind,
            } => {
                let along = (self.age as f32 / 300.0).min(1.0).powf(1.25) * 2.0;
                let angle = (drift * 60.0).to_radians();
                *spin += spin_change / 20.0;
                self.roll += *spin / 20.0;
                self.velocity[0] += angle.cos() * along * 0.0025;
                self.velocity[2] += angle.sin() * along * 0.0025;
                self.velocity[1] -= self.gravity;
                let [x, y, z] = self.velocity;
                self.advance(world, [x + wind[0], y, z + wind[1]]);
                // Gone when it lands or hits a wall.
                if self.on_ground
                    || (self.age > 1 && (self.velocity[0] == 0.0 || self.velocity[2] == 0.0))
                {
                    return false;
                }
            }
            Motion::Swaying { sign, lean, wind } => {
                let wave = (self.age as f32 / 12.5).sin();
                self.roll = 0.1 * wave * sign[0];
                self.velocity[1] -= 0.001;
                self.advance(world, self.velocity);
                self.velocity[0] = 0.03 * wave * sign[0] + lean[0] + wind[0];
                self.velocity[1] *= 0.96;
                self.velocity[2] = 0.03 * wave * sign[1] + lean[1] + wind[1];
                // TFC fades it up from fully solid, so it goes the moment it lands.
                if self.on_ground {
                    return false;
                }
            }
            Motion::Bubble => {
                self.velocity[1] += 0.002;
                self.advance(world, self.velocity);
                self.velocity = self.velocity.map(|v| v * 0.85);
                if world
                    .fluid(self.position.map(|c| c.floor() as i32))
                    .is_none()
                {
                    return false;
                }
            }
            Motion::Foam { offset } => {
                let cell = self.position.map(|c| c.floor() as i32);
                let above = [cell[0], cell[1] + 1, cell[2]];
                match world.fluid(cell) {
                    Some(Fluid::River(flow)) if flow != Flow::None => {
                        let [x, z] = flow.vector();
                        self.velocity = [x * 0.18, 0.0, z * 0.18];
                        self.roll += offset * 0.01;
                        if world.block(above) != Some(BlockId::Air) {
                            self.lifetime = self.lifetime.min(self.age + 10);
                        }
                    }
                    // Off the river: it soon dies.
                    _ => self.lifetime = self.lifetime.min(self.age + 10),
                }
                self.advance(world, self.velocity);
            }
            Motion::Smoke => {
                // Minecraft's triangle(): the difference of two numbers.
                let mut jitter = || (rng.next_f64() - rng.next_f64()) as f32 / 5000.0;
                self.velocity[0] += jitter();
                self.velocity[2] += jitter();
                self.velocity[1] -= self.gravity;
                self.advance(world, self.velocity);
                if self.age + 60 >= self.lifetime {
                    self.colour[3] -= 0.015;
                }
                if self.colour[3] <= 0.01 {
                    return false;
                }
            }
            Motion::Spark => {
                self.advance(world, self.velocity);
                self.velocity[0] *= 0.9;
                self.velocity[1] = self.velocity[1] * 0.7 - 0.03;
                self.velocity[2] *= 0.9;
                // Yellow to red (TFC lerps red to full and takes green away).
                self.colour[0] += (1.0 - self.colour[0]) * 0.01;
                self.colour[1] *= 0.98;
                if self.on_ground {
                    self.velocity = [0.0; 3];
                }
            }
            Motion::Drip { ref mut hang } => {
                if *hang > 0 {
                    *hang -= 1;
                } else {
                    self.velocity[1] -= 0.04 * self.gravity;
                    self.advance(world, self.velocity);
                    self.velocity = self.velocity.map(|v| v * 0.98);
                    let cell = self.position.map(|c| c.floor() as i32);
                    if self.on_ground || world.fluid(cell).is_some() {
                        return false;
                    }
                }
            }
            Motion::Gust { push, bob } => {
                self.advance(world, self.velocity);
                self.slow();
                let wanted = (self.age as f32 * 0.05).sin() * bob;
                // TFC passes `Mth.lerp` its arguments in the wrong order; kept.
                let y = self.velocity[1];
                self.velocity = [
                    push[0],
                    if self.on_ground {
                        0.09
                    } else {
                        wanted + y * (0.1 - wanted)
                    },
                    push[1],
                ];
            }
        }
        self.light = world.light(self.position.map(|c| c.floor() as i32));
        true
    }

    /// The drag after a move, and more of it on the ground.
    fn slow(&mut self) {
        self.velocity = self.velocity.map(|v| v * self.friction);
        if self.on_ground {
            self.velocity[0] *= 0.7;
            self.velocity[2] *= 0.7;
        }
    }

    /// What the renderer needs to draw it.
    ///
    /// * `between`: How far the moment is from the last tick to the next, 0 to 1.
    fn sprite(&self, between: f32) -> ParticleSprite {
        let position = std::array::from_fn(|i| {
            self.previous[i] + (self.position[i] - self.previous[i]) * between
        });
        let image = match self.picture {
            Picture::Still(image) => image,
            Picture::Wings { moth, kind } => kinds::wings(moth, kind, self.age),
            Picture::Smoke => kinds::smoke(self.age, self.lifetime),
        };
        let [sky, block] = self.light.map(|level| f32::from(level) / 15.0);
        ParticleSprite {
            position,
            size: self.size,
            roll: self.roll,
            image,
            colour: self.colour,
            tint: self.tint.0,
            climate: self.tint.1,
            tint_at: self.tint_at,
            light: if self.glows { [sky, 1.0] } else { [sky, block] },
        }
    }
}

/// Every particle there is.
pub struct Particles {
    list: Vec<Particle>,
    rng: Rng,
}

impl Particles {
    /// None yet.
    ///
    /// * `seed`: Seeds their random numbers.
    pub fn new(seed: u64) -> Self {
        Self {
            list: Vec::new(),
            rng: Rng::new(seed),
        }
    }

    /// Moves them all on by a game tick, then gives the blocks round the player the chance
    /// to make more.
    ///
    /// * `world`: The world.
    /// * `conditions`: The time, weather and place.
    pub fn tick(&mut self, world: &impl Surroundings, conditions: &Conditions) {
        let rng = &mut self.rng;
        // `retain_mut` keeps the ones `update` says are still there, in one pass.
        self.list.retain_mut(|particle| particle.update(world, rng));
        spawn::around(self, world, conditions);
    }

    /// Adds one, unless there are too many.
    fn add(&mut self, particle: Particle) {
        if self.list.len() < MAX_PARTICLES {
            self.list.push(particle);
        }
    }

    /// What the renderer needs to draw them.
    ///
    /// * `between`: How far the moment is from the last tick to the next, 0 to 1.
    pub fn sprites(&self, between: f32) -> Vec<ParticleSprite> {
        self.list.iter().map(|p| p.sprite(between)).collect()
    }
}

#[cfg(test)]
mod tests;
