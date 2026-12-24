use std::collections::HashMap;

use worldgen::flow::Flow;

use super::*;
use crate::{
    render::particle_texture::ParticleTexture,
    world::{calendar::Calendar, climate::Weather},
};

/// A world of a flat stone floor at y 63, open sky, and whatever's put in it.
struct Fake {
    blocks: HashMap<[i32; 3], BlockId>,
}

impl Fake {
    fn new() -> Self {
        Self {
            blocks: HashMap::new(),
        }
    }
}

impl Surroundings for Fake {
    fn block(&self, pos: [i32; 3]) -> Option<BlockId> {
        Some(self.blocks.get(&pos).copied().unwrap_or(if pos[1] <= 63 {
            BlockId::Stone
        } else {
            BlockId::Air
        }))
    }
    fn fluid(&self, pos: [i32; 3]) -> Option<Fluid> {
        match self.block(pos) {
            Some(BlockId::Water(fluid)) => Some(fluid),
            _ => None,
        }
    }
    fn climate(&self, _: i32, _: i32) -> Option<ColumnClimate> {
        Some(ColumnClimate::MILD)
    }
    fn light(&self, _: [i32; 3]) -> [u8; 2] {
        [15, 0]
    }
    fn rain_lands_at(&self, _: i32, _: i32) -> Option<i32> {
        Some(64)
    }
}

/// Ticks of nothing but the particles already there: no spawning.
fn age(particles: &mut Particles, world: &Fake, ticks: u32) {
    for _ in 0..ticks {
        let rng = &mut particles.rng;
        particles.list.retain_mut(|p| p.update(world, rng));
    }
}

fn conditions(calendar: &Calendar) -> Conditions<'_> {
    Conditions {
        eye: [0.5, 70.0, 0.5],
        moved: false,
        calendar,
        weather: Weather::new(1),
        precipitating: false,
    }
}

#[test]
fn a_broken_block_bursts_into_bits_that_fall_and_are_gone() {
    let world = Fake::new();
    let mut particles = Particles::new(1);
    particles.broken(&world, [0, 70, 0], BlockId::Stone);
    assert_eq!(particles.sprites(1.0).len(), 64);
    for sprite in particles.sprites(1.0) {
        let [x, y, z] = sprite.position;
        assert!((0.0..1.0).contains(&x) && (70.0..71.0).contains(&y) && (0.0..1.0).contains(&z));
        assert!(matches!(sprite.image, SpriteImage::Block { .. }));
    }
    age(&mut particles, &world, 45);
    assert!(particles.sprites(1.0).is_empty());
}

#[test]
fn bits_come_to_rest_on_the_floor_not_under_it() {
    let world = Fake::new();
    let mut particles = Particles::new(2);
    particles.broken(&world, [0, 64, 0], BlockId::Stone);
    for _ in 0..40 {
        age(&mut particles, &world, 1);
        for sprite in particles.sprites(1.0) {
            assert!(sprite.position[1] >= 64.0, "{:?}", sprite.position);
        }
    }
}

#[test]
fn a_bit_is_drawn_between_where_it_was_and_where_it_is() {
    let world = Fake::new();
    let mut particles = Particles::new(3);
    particles.broken(&world, [0, 70, 0], BlockId::Stone);
    age(&mut particles, &world, 1);
    let at = |between: f32| particles.sprites(between)[0].position[1];
    assert!((at(0.5) - (at(0.0) + at(1.0)) / 2.0).abs() < 1e-5);
    assert_ne!(at(0.0), at(1.0));
}

#[test]
fn a_bubble_pops_when_it_leaves_the_water() {
    let mut world = Fake::new();
    world
        .blocks
        .insert([0, 64, 0], BlockId::Water(Fluid::Fresh));
    let mut particles = Particles::new(4);
    particles.bubble(&world, [0.5, 64.99, 0.5]);
    age(&mut particles, &world, 3);
    assert!(particles.list.is_empty());
}

#[test]
fn foam_rides_the_river_the_way_it_flows() {
    let mut world = Fake::new();
    for x in -3..30 {
        world.blocks.insert(
            [x, 64, 0],
            BlockId::Water(Fluid::River(Flow::from_index(0))),
        );
    }
    let mut particles = Particles::new(5);
    particles.foam(&world, [0.5, 64.875, 0.5]);
    age(&mut particles, &world, 10);
    let [east, _] = Flow::from_index(0).vector();
    assert!((particles.list[0].position[0] - 0.5) * east > 1.0);
}

#[test]
fn hot_water_steams_and_bubbles() {
    let mut world = Fake::new();
    for x in -8..8 {
        for z in -8..8 {
            world
                .blocks
                .insert([x, 64, z], BlockId::Water(Fluid::Spring));
        }
    }
    let calendar = Calendar::new(60);
    let mut particles = Particles::new(6);
    for _ in 0..20 {
        particles.tick(
            &world,
            &Conditions {
                eye: [0.5, 66.0, 0.5],
                ..conditions(&calendar)
            },
        );
    }
    let shows = |texture| {
        particles
            .sprites(1.0)
            .iter()
            .any(|s| s.image == SpriteImage::Particle(texture))
    };
    assert!(shows(ParticleTexture::Steam) && shows(ParticleTexture::Bubble));
}

#[test]
fn water_over_a_ceiling_drips_through_it() {
    let mut world = Fake::new();
    for x in -8..8 {
        for z in -8..8 {
            world.blocks.insert([x, 72, z], BlockId::Stone);
            world
                .blocks
                .insert([x, 73, z], BlockId::Water(Fluid::Fresh));
        }
    }
    let calendar = Calendar::new(60);
    let mut particles = Particles::new(7);
    for _ in 0..20 {
        particles.tick(&world, &conditions(&calendar));
    }
    let drop = SpriteImage::Particle(ParticleTexture::Drop);
    let drops: Vec<_> = particles
        .sprites(1.0)
        .into_iter()
        .filter(|s| s.image == drop)
        .collect();
    assert!(!drops.is_empty());
    assert!(drops.iter().all(|d| d.position[1] < 72.0));
}

#[test]
fn there_are_never_more_than_the_most() {
    let world = Fake::new();
    let mut particles = Particles::new(8);
    for _ in 0..100 {
        particles.broken(&world, [0, 70, 0], BlockId::Stone);
    }
    assert_eq!(particles.list.len(), MAX_PARTICLES);
}

/// A weather whose wind on the first day, well above the sea (TFC's y 66), passes `wanted`.
fn weather_with_wind(calendar: &Calendar, wanted: impl Fn(f32) -> bool) -> Weather {
    (0..)
        .map(Weather::new)
        .find(|weather| {
            let [x, z] = weather.wind(&ColumnClimate::MILD, 66, calendar);
            wanted(x.hypot(z))
        })
        .expect("some seed has such a day")
}

#[test]
fn leaves_fall_in_autumn_and_not_on_a_still_summer_day() {
    let mut world = Fake::new();
    for x in -8..8 {
        for z in -8..8 {
            world.blocks.insert(
                [x, 72, z],
                BlockId::Wood(worldgen::wood::Wood::Oak, worldgen::wood::WoodPart::Leaves),
            );
        }
    }
    let mut calendar = Calendar::new(60);
    let count = |calendar: &Calendar| {
        let mut particles = Particles::new(9);
        let conditions = Conditions {
            weather: weather_with_wind(calendar, |wind| wind < 0.07),
            ..conditions(calendar)
        };
        for _ in 0..20 {
            particles.tick(&world, &conditions);
        }
        particles.list.len()
    };
    assert_eq!(count(&calendar), 0, "June");
    calendar.skip_days(4 * calendar.days_in_month());
    assert!(count(&calendar) > 0, "October");
}

#[test]
fn a_windy_day_shows_streaks_under_the_open_sky() {
    let calendar = Calendar::new(60);
    let mut particles = Particles::new(10);
    let conditions = Conditions {
        eye: [0.5, 130.0, 0.5],
        weather: weather_with_wind(&calendar, |wind| wind > 0.3),
        ..conditions(&calendar)
    };
    for _ in 0..10 {
        particles.tick(&Fake::new(), &conditions);
    }
    let streak = SpriteImage::Particle(ParticleTexture::Wind);
    assert!(particles.sprites(1.0).iter().any(|s| s.image == streak));
}
