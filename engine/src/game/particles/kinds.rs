//! How each kind of particle starts out: its picture, size, speed and how long it lasts,
//! from TFC's particle classes. The broken-block bits are Minecraft's effect, written from
//! how it behaves.

use worldgen::{rng::Rng, surface::ColumnClimate};

use super::{Motion, Particle, Particles, Picture, Surroundings};
use crate::{
    blocks::{
        BlockId,
        appearance::{FLAG_HAS_OVERLAY, Part, make_vertex, part_look},
    },
    meshing::{mesh::Face, mesher::CornerLight},
    render::particle_texture::{ParticleTexture, WING_FRAMES},
    world::snapshot::SpriteImage,
};

/// A whole, still picture.
///
/// * `texture`: The picture.
fn still(texture: ParticleTexture) -> Picture {
    Picture::Still(SpriteImage::Particle(texture))
}

/// A butterfly's or moth's picture at an age: the next frame each tick.
pub(super) fn wings(moth: bool, kind: u8, age: u32) -> SpriteImage {
    let frame = (age % u32::from(WING_FRAMES)) as u8;
    SpriteImage::Particle(if moth {
        ParticleTexture::Moth(kind, frame)
    } else {
        ParticleTexture::Butterfly(kind, frame)
    })
}

/// Smoke's picture at an age.
pub(super) fn smoke(age: u32, lifetime: u32) -> SpriteImage {
    let frame = (age * 4 / lifetime.max(1)).min(3) as u8;
    SpriteImage::Particle(ParticleTexture::Smoke(frame))
}

/// A number from `low` to `high`.
fn between(rng: &mut Rng, low: f32, high: f32) -> f32 {
    low + rng.next_f64() as f32 * (high - low)
}

/// Minecraft's usual size for a particle: 0.2 to 0.4 blocks across.
fn usual_size(rng: &mut Rng) -> f32 {
    between(rng, 0.2, 0.4)
}

/// Minecraft's usual short, uneven life: `ticks / (0.1..1)`.
fn short_life(rng: &mut Rng, ticks: f32) -> u32 {
    (ticks / between(rng, 0.1, 1.0)) as u32
}

/// A particle with nothing special about it, for the others to start from.
///
/// * `position`: Where.
/// * `picture`: What it looks like.
fn plain(position: [f32; 3], picture: Picture) -> Particle {
    Particle {
        position,
        previous: position,
        velocity: [0.0; 3],
        age: 0,
        lifetime: 40,
        size: 0.3,
        roll: 0.0,
        gravity: 0.0,
        friction: 0.98,
        motion: Motion::Basic,
        picture,
        colour: [1.0; 4],
        tint: (0, [0; 4]),
        tint_at: position,
        glows: false,
        light: [15, 0],
        on_ground: false,
    }
}

/// The block shader's tint flags and climate for one of a block's faces, so a particle off
/// it takes the colour it has.
///
/// * `block`: The block.
/// * `face`: The face.
/// * `climate`: Its column's climate.
fn tint_of(block: BlockId, face: Face, climate: ColumnClimate) -> (u32, [u8; 4]) {
    let dark = CornerLight {
        sky: 0.0,
        block: 0.0,
        ao: 3,
    };
    let vertex = make_vertex([0.0; 3], face, [0.0; 2], block, dark, climate);
    (vertex.flags, vertex.climate)
}

/// An sRGB colour (0xRRGGBB) as linear RGB, which is what the shader works in.
fn linear(hex: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| {
        let c = ((hex >> shift) & 255) as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    })
}

impl Particles {
    /// Adds a particle, lit as the cell it starts in.
    fn start(&mut self, world: &impl Surroundings, mut particle: Particle) {
        particle.light = world.light(particle.position.map(|c| c.floor() as i32));
        self.add(particle);
    }

    /// A leaf or snowflake drifting down (TFC's `FallingLeafParticle`).
    ///
    /// * `world`: The world.
    /// * `position`: Where.
    /// * `texture`: Which leaf or flake.
    /// * `tint`, `colour`: Its colour.
    /// * `wind`: The wind.
    fn falling(
        &mut self,
        world: &impl Surroundings,
        position: [f32; 3],
        texture: ParticleTexture,
        tint: (u32, [u8; 4]),
        colour: [f32; 3],
        wind: [f32; 2],
    ) {
        let rng = &mut self.rng;
        let size = if rng.next_bool() { 0.1 } else { 0.15 };
        let turn = |rng: &mut Rng, degrees: f32| {
            (if rng.next_bool() { -degrees } else { degrees }).to_radians()
        };
        let motion = Motion::Falling {
            spin: turn(rng, 30.0),
            spin_change: turn(rng, 5.0),
            drift: rng.next_f64() as f32,
            // As strong again as it blows: TFC scales the wind by its own strength.
            wind: wind.map(|w| w * wind[0].hypot(wind[1])),
        };
        let particle = Particle {
            lifetime: 300,
            size,
            gravity: 7.5e-4,
            friction: 1.0,
            motion,
            tint,
            // The block it came out of the bottom of.
            tint_at: [position[0], position[1] + 0.5, position[2]],
            colour: [colour[0], colour[1], colour[2], 1.0],
            ..plain(position, still(texture))
        };
        self.start(world, particle);
    }

    /// A leaf off a tree, in the leaves' colour.
    pub(super) fn falling_leaf(
        &mut self,
        world: &impl Surroundings,
        position: [f32; 3],
        block: BlockId,
        climate: ColumnClimate,
        wind: [f32; 2],
    ) {
        let texture = ParticleTexture::FallingLeaf(self.rng.below(12) as u8);
        let tint = tint_of(block, Face::PosX, climate);
        self.falling(world, position, texture, tint, [1.0; 3], wind);
    }

    /// A petal off a fruit tree in flower.
    ///
    /// * `flower`: The tree's blossom colour, 0xRRGGBB.
    pub(super) fn petal(
        &mut self,
        world: &impl Surroundings,
        position: [f32; 3],
        flower: u32,
        wind: [f32; 2],
    ) {
        let texture = ParticleTexture::FallingLeaf(self.rng.below(12) as u8);
        self.falling(world, position, texture, (0, [0; 4]), linear(flower), wind);
    }

    /// A snowflake.
    pub(super) fn snowflake(
        &mut self,
        world: &impl Surroundings,
        position: [f32; 3],
        wind: [f32; 2],
    ) {
        let texture = ParticleTexture::Snowflake(self.rng.below(4) as u8);
        self.falling(world, position, texture, (0, [0; 4]), [1.0; 3], wind);
    }

    /// A leaf knocked loose by brushing through (TFC's `LeafParticle`).
    pub(super) fn loose_leaf(
        &mut self,
        world: &impl Surroundings,
        position: [f32; 3],
        block: BlockId,
        climate: ColumnClimate,
        wind: [f32; 2],
    ) {
        let rng = &mut self.rng;
        let sign = |rng: &mut Rng| if rng.next_bool() { 1.0 } else { -1.0 };
        let strength = wind[0].hypot(wind[1]) * 0.4;
        let motion = Motion::Swaying {
            sign: [sign(rng), sign(rng)],
            lean: [0; 2].map(|_| between(rng, -0.5, 0.5) / 7.0),
            wind: wind.map(|w| w * strength),
        };
        let particle = Particle {
            velocity: [0; 3].map(|_| between(rng, -0.1, 0.1)),
            lifetime: 60 + rng.below(20),
            size: usual_size(rng) * between(rng, 1.8, 2.6) / 2.0,
            motion,
            tint: tint_of(block, Face::PosX, climate),
            ..plain(position, still(ParticleTexture::Leaf(rng.below(3) as u8)))
        };
        self.start(world, particle);
    }

    /// Steam off hot water (TFC's `SteamParticle`).
    pub(super) fn steam(&mut self, world: &impl Surroundings, position: [f32; 3], wind: [f32; 2]) {
        let rng = &mut self.rng;
        let strength = wind[0].hypot(wind[1]);
        let particle = Particle {
            velocity: [
                between(rng, -0.01, 0.01) + wind[0] * strength * 0.05,
                0.1,
                // TFC's bracket is in the wrong place along z; kept.
                between(rng, -0.01, 0.01) + (wind[1] * strength + 0.05 * 0.05),
            ],
            lifetime: short_life(rng, 12.0),
            size: usual_size(rng),
            colour: [1.0, 1.0, 1.0, 0.2],
            ..plain(position, still(ParticleTexture::Steam))
        };
        self.start(world, particle);
    }

    /// A bubble rising through water (TFC's `BubbleParticle`).
    pub(super) fn bubble(&mut self, world: &impl Surroundings, position: [f32; 3]) {
        let rng = &mut self.rng;
        let mut velocity = [0; 3].map(|_| between(rng, -0.02, 0.02));
        velocity[1] += 0.008;
        let particle = Particle {
            velocity,
            lifetime: (8.0 / between(rng, 0.2, 1.0)) as u32,
            size: usual_size(rng) * between(rng, 0.2, 0.8),
            motion: Motion::Bubble,
            ..plain(position, still(ParticleTexture::Bubble))
        };
        self.start(world, particle);
    }

    /// Foam on a river (TFC's `WaterFlowParticle`).
    pub(super) fn foam(&mut self, world: &impl Surroundings, position: [f32; 3]) {
        let rng = &mut self.rng;
        // TFC's three foams, and the bubble.
        let texture = match rng.below(4) {
            3 => ParticleTexture::Bubble,
            n => ParticleTexture::Foam(n as u8),
        };
        let particle = Particle {
            lifetime: 80 + rng.below(20),
            size: usual_size(rng) * between(rng, 0.2, 0.8),
            motion: Motion::Foam {
                offset: between(rng, -0.5, 0.5),
            },
            ..plain(position, still(texture))
        };
        self.start(world, particle);
    }

    /// Smoke from a hydrothermal vent (TFC's `smoke_2`).
    pub(super) fn smoke(&mut self, world: &impl Surroundings, position: [f32; 3]) {
        let rng = &mut self.rng;
        let particle = Particle {
            velocity: [0.0, 0.07 + between(rng, 0.0, 0.002), 0.0],
            lifetime: 170 + rng.below(50),
            size: usual_size(rng) * 3.0,
            gravity: 3.0e-6,
            motion: Motion::Smoke,
            colour: [1.0, 1.0, 1.0, 0.92],
            ..plain(position, Picture::Smoke)
        };
        self.start(world, particle);
    }

    /// A spark spat out by lava (Minecraft's lava pop, in TFC's spark's colours).
    pub(super) fn spark(&mut self, world: &impl Surroundings, position: [f32; 3]) {
        let rng = &mut self.rng;
        let red = between(rng, 0.6, 0.9);
        let particle = Particle {
            velocity: [
                between(rng, -0.08, 0.08),
                between(rng, 0.15, 0.35),
                between(rng, -0.08, 0.08),
            ],
            lifetime: 60 + rng.below(40),
            size: usual_size(rng) * between(rng, 0.7, 0.9),
            motion: Motion::Spark,
            colour: [red, red - between(rng, 0.0, 0.2), 0.0, 1.0],
            glows: true,
            ..plain(position, still(ParticleTexture::Spark))
        };
        self.start(world, particle);
    }

    /// A drop that gathers, then falls.
    ///
    /// * `world`: The world.
    /// * `position`: Just under what it drips from.
    /// * `liquid`: What's dripping: water or lava.
    /// * `climate`: The column's climate, which tints water.
    pub(super) fn drip(
        &mut self,
        world: &impl Surroundings,
        position: [f32; 3],
        liquid: BlockId,
        climate: ColumnClimate,
    ) {
        let lava = matches!(liquid, BlockId::Lava | BlockId::FlowingLava(_));
        let particle = Particle {
            lifetime: 200,
            size: 0.125,
            gravity: if lava { 0.03 } else { 0.06 },
            motion: Motion::Drip { hang: 40 },
            tint: if lava {
                (0, [0; 4])
            } else {
                tint_of(liquid, Face::PosY, climate)
            },
            colour: if lava {
                [1.0, 0.15, 0.0, 1.0]
            } else {
                [1.0; 4]
            },
            glows: lava,
            ..plain(position, still(ParticleTexture::Drop))
        };
        self.start(world, particle);
    }

    /// A butterfly or moth by a flower (TFC's `AnimatedParticle`).
    ///
    /// * `moth`: Whether it's a moth.
    /// * `kind`: Which one.
    pub(super) fn insect(
        &mut self,
        world: &impl Surroundings,
        position: [f32; 3],
        moth: bool,
        kind: u8,
    ) {
        let rng = &mut self.rng;
        let particle = Particle {
            velocity: [
                between(rng, -0.1, 0.1),
                between(rng, -0.05, 0.1),
                between(rng, -0.1, 0.1),
            ],
            lifetime: 40 + rng.below(60),
            size: usual_size(rng) * between(rng, 0.5, 1.5),
            ..plain(position, Picture::Wings { moth, kind })
        };
        self.start(world, particle);
    }

    /// A streak of wind (TFC's `WindParticle`).
    pub(super) fn gust(&mut self, world: &impl Surroundings, position: [f32; 3], wind: [f32; 2]) {
        let rng = &mut self.rng;
        let bob = between(rng, 0.0, 0.034);
        let speed = 0.4 * (wind[0].hypot(wind[1]) * 0.2 + 0.9) + bob;
        let particle = Particle {
            age: rng.below(20),
            lifetime: 100,
            size: usual_size(rng) * between(rng, 0.1, 0.5),
            motion: Motion::Gust {
                push: wind.map(|w| w * speed * 2.0),
                bob,
            },
            ..plain(position, still(ParticleTexture::Wind))
        };
        self.start(world, particle);
    }

    /// One bit of a block: a random quarter of its texture, tumbling.
    ///
    /// * `world`: The world.
    /// * `block`: The block it's a bit of.
    /// * `climate`: The column's climate.
    /// * `position`: Where.
    /// * `velocity`: Which way it's thrown.
    /// * `scale`: How big, against the usual.
    fn bit(
        &mut self,
        world: &impl Surroundings,
        block: BlockId,
        climate: ColumnClimate,
        position: [f32; 3],
        velocity: [f32; 3],
        scale: f32,
    ) {
        // A grass block's bits are its dirt, as in Minecraft: its side is the face with
        // the green fringe over it.
        let side = tint_of(block, Face::PosX, climate);
        let face = if side.0 & FLAG_HAS_OVERLAY != 0 {
            Face::NegY
        } else {
            Face::PosX
        };
        let Some(look) = part_look(Part::from(block), face) else {
            return;
        };
        let rng = &mut self.rng;
        let corner = [0; 2].map(|_| rng.below(13) as f32 / 16.0);
        let tint = tint_of(block, face, climate);
        let particle = Particle {
            velocity,
            lifetime: short_life(rng, 4.0),
            size: usual_size(rng) / 2.0 * scale,
            gravity: 1.0,
            tint,
            // Minecraft darkens them a little.
            colour: [0.6_f32.powf(2.2), 0.6_f32.powf(2.2), 0.6_f32.powf(2.2), 1.0],
            ..plain(
                position,
                Picture::Still(SpriteImage::Block {
                    layer: look.base.layer(),
                    corner,
                }),
            )
        };
        self.start(world, particle);
    }

    /// The burst of bits when a block breaks: 4 by 4 by 4 of them.
    ///
    /// * `world`: The world.
    /// * `cell`: Where the block was.
    /// * `block`: What it was.
    pub fn broken(&mut self, world: &impl Surroundings, cell: [i32; 3], block: BlockId) {
        let Some(climate) = world.climate(cell[0], cell[2]) else {
            return;
        };
        for n in 0..64 {
            // Spread evenly through the cell, each thrown away from its middle.
            let part = [n % 4, n / 4 % 4, n / 16].map(|i: i32| (i as f32 + 0.5) / 4.0);
            let position = std::array::from_fn(|i| cell[i] as f32 + part[i]);
            let rng = &mut self.rng;
            let out: [f32; 3] = std::array::from_fn(|i| part[i] - 0.5 + between(rng, -0.4, 0.4));
            let length = out.iter().map(|v| v * v).sum::<f32>().sqrt().max(0.01);
            let speed = (between(rng, 0.0, 1.0) + between(rng, 0.0, 1.0) + 1.0) * 0.15;
            let mut velocity = out.map(|v| v / length * speed * 0.4);
            velocity[1] += 0.1;
            self.bit(world, block, climate, position, velocity, 1.0);
        }
    }

    /// One bit flying off the face being dug.
    ///
    /// * `world`: The world.
    /// * `cell`: The block.
    /// * `block`: What it is.
    /// * `normal`: Which way the face points.
    pub fn chip(
        &mut self,
        world: &impl Surroundings,
        cell: [i32; 3],
        block: BlockId,
        normal: [i32; 3],
    ) {
        let Some(climate) = world.climate(cell[0], cell[2]) else {
            return;
        };
        let rng = &mut self.rng;
        let position = std::array::from_fn(|i| {
            cell[i] as f32
                + match normal[i] {
                    1 => 1.1,
                    -1 => -0.1,
                    _ => between(rng, 0.1, 0.9),
                }
        });
        let velocity = [
            between(rng, -0.03, 0.03),
            between(rng, 0.0, 0.1),
            between(rng, -0.03, 0.03),
        ];
        self.bit(world, block, climate, position, velocity, 0.6);
    }
}
