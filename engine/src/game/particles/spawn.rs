//! When blocks give off particles: each tick Minecraft picks random spots round the player
//! and lets whatever block is there have a go (its `animateTick`; TFC's blocks' own). The
//! wind's streaks and snow come the same way they do in TFC's `ClientForgeEventHandler`.
//!
//! Departures: butterflies come by the clock's hour, not the sun's height at that latitude;
//! there's no Minecraft bubble pop where foam ends.

use worldgen::{
    decoration::ThinSpike, flow::Flow, fluid::Fluid, fruit_trees::FruitTree, plants::CreepingPlant,
    surface::ColumnClimate,
};

use super::{Particles, Surroundings};
use crate::{
    blocks::{BlockId, plants},
    world::{
        calendar::{Calendar, Season},
        climate::Weather,
    },
};

/// How far engine y is above TFC's y.
const TFC_Y_OFFSET: i32 = 64;
/// How many spots are tried each tick at each distance (Minecraft's 667).
const SPOTS: u32 = 667;
/// The two distances: thick close by, thinner to twice as far.
const REACH: [i32; 2] = [16, 32];
/// The wind it takes to blow leaves down out of season (TFC's).
const LEAF_WIND: f32 = 0.42;
/// The wind it takes to see it (about 8 km/h).
const GUST_WIND: f32 = 0.07;

/// The flowers butterflies come to: Minecraft's `flowers` tags, as TFC fills them.
const FLOWERS: &[&str] = &[
    "allium",
    "anthurium",
    "azalea",
    "bear_grass",
    "black_orchid",
    "blood_lily",
    "blue_ginger",
    "blue_orchid",
    "bur_reed",
    "buttercup",
    "butterfly_milkweed",
    "calendula",
    "canna",
    "cornflower",
    "dandelion",
    "desert_flame",
    "edelweiss",
    "field_horsetail",
    "foxglove",
    "goldenrod",
    "grape_hyacinth",
    "guzmania",
    "heather",
    "heliconia",
    "hibiscus",
    "houstonia",
    "kangaroo_paw",
    "kinnikinnick",
    "labrador_tea",
    "lilac",
    "lily_of_the_valley",
    "lotus",
    "maiden_pink",
    "marigold",
    "meads_milkweed",
    "morning_glory",
    "moss_campion",
    "mountain_hullwort",
    "nasturtium",
    "oxeye_daisy",
    "palash",
    "penwortel",
    "perovskia",
    "phragmite",
    "pickerelweed",
    "pistia",
    "poppy",
    "primrose",
    "pulsatilla",
    "purple_water_lily",
    "qantu",
    "ramirezella",
    "ramunda",
    "rose",
    "sacred_datura",
    "sapphire_tower",
    "sargassum",
    "sea_lavender",
    "silver_spurflower",
    "snapdragon_pink",
    "snapdragon_red",
    "snapdragon_white",
    "snapdragon_yellow",
    "strelitzia",
    "sunflower",
    "tank_bromeliad",
    "trillium",
    "tropical_milkweed",
    "tulip_orange",
    "tulip_pink",
    "tulip_red",
    "tulip_white",
    "vriesea",
    "water_canna",
    "white_water_lily",
    "yellow_saxifrage",
    "yellow_water_lily",
    "yucca",
];

/// Each butterfly's climate, in TFC's order: coldest, warmest, driest, wettest.
const BUTTERFLY_CLIMATES: [[f32; 4]; 8] = [
    [23.0, 30.0, 300.0, 500.0], // golden birdwing
    [20.0, 30.0, 400.0, 500.0], // papilio rumanzovia
    [21.0, 30.0, 300.0, 500.0], // papilio palinurus
    [10.0, 30.0, 120.0, 410.0], // peacock
    [15.0, 18.0, 150.0, 400.0], // sericinus
    [18.0, 24.0, 300.0, 500.0], // papilio blumei
    [10.0, 20.0, 150.0, 400.0], // adonis blue
    [9.0, 15.0, 150.0, 250.0],  // silverwashed fritillary
];
/// Each moth's, likewise.
const MOTH_CLIMATES: [[f32; 4]; 6] = [
    [4.0, 16.0, 150.0, 400.0],  // saturnia
    [15.0, 30.0, 300.0, 500.0], // argema
    [14.0, 30.0, 330.0, 500.0], // attacus
    [4.0, 30.0, 100.0, 500.0],  // luna
    [6.0, 16.0, 150.0, 400.0],  // diaphora
    [14.0, 30.0, 330.0, 500.0], // trosia
];

/// The time, weather and place the particles come by.
#[derive(Clone, Copy)]
pub struct Conditions<'a> {
    /// The player's eye, in blocks.
    pub eye: [f32; 3],
    /// Whether the player has moved since the last tick.
    pub moved: bool,
    /// The time.
    pub calendar: &'a Calendar,
    /// The world's weather.
    pub weather: Weather,
    /// Whether it's raining or snowing where the player is.
    pub precipitating: bool,
}

/// What every spot of a tick shares.
struct Tick<'a> {
    conditions: Conditions<'a>,
    /// The wind where the player is.
    wind: [f32; 2],
}

/// A tree's blossom colour (TFC's `floweringLeavesColor`).
fn blossom(tree: FruitTree) -> u32 {
    match tree {
        FruitTree::Cherry => 0x00FB_87FF,
        FruitTree::GreenApple | FruitTree::RedApple => 0x00FC_ABFF,
        FruitTree::Lemon => 0x00D7_89D9,
        FruitTree::Olive => 0x00CE_C6CF,
        FruitTree::Orange => 0x00FB_F2FC,
        FruitTree::Peach => 0x00E6_7EBC,
        FruitTree::Plum => 0x00A5_46BD,
    }
}

/// Whether a block is one of the flowers.
fn is_flower(block: BlockId) -> bool {
    let name = match block {
        BlockId::Plant(plant) => plant.name(),
        BlockId::TallPlant(plant, _) => plant.name(),
        BlockId::Creeping(CreepingPlant::MorningGlory, _) => "morning_glory",
        _ => return false,
    };
    FLOWERS.contains(&name)
}

/// The temperature at a cell now.
fn temperature(tick: &Tick, climate: &ColumnClimate, [_, y, z]: [i32; 3]) -> f32 {
    let Conditions {
        weather, calendar, ..
    } = tick.conditions;
    weather.temperature(climate, y - TFC_Y_OFFSET, z, calendar)
}

/// Gives the blocks round the player, and the wind, a tick's chance to make particles.
///
/// * `particles`: Where they go.
/// * `world`: The world.
/// * `conditions`: The time, weather and place.
pub(super) fn around(
    particles: &mut Particles,
    world: &impl Surroundings,
    conditions: &Conditions,
) {
    let eye = conditions.eye.map(|c| c.floor() as i32);
    let Some(climate) = world.climate(eye[0], eye[2]) else {
        return;
    };
    let wind = conditions
        .weather
        .wind(&climate, eye[1] - TFC_Y_OFFSET, conditions.calendar);
    let tick = Tick {
        conditions: *conditions,
        wind,
    };

    for _ in 0..SPOTS {
        for reach in REACH {
            // The difference of two draws: more often near than far.
            let pos = eye.map(|c| {
                c + particles.rng.below(reach as u32) as i32
                    - particles.rng.below(reach as u32) as i32
            });
            animate(particles, world, &tick, pos);
        }
    }
    gusts(particles, world, &tick, &climate);
    brush_leaves(particles, world, &tick, eye, climate);
}

/// The block at a spot having its go.
fn animate(particles: &mut Particles, world: &impl Surroundings, tick: &Tick, pos: [i32; 3]) {
    let Some(block) = world.block(pos) else {
        return;
    };
    let [x, y, z] = pos.map(|c| c as f32);
    let above = [pos[0], pos[1] + 1, pos[2]];
    let below = [pos[0], pos[1] - 1, pos[2]];
    let open = |cell| world.block(cell) == Some(BlockId::Air);
    // Two random numbers across the cell, for wherever it comes off.
    let (u, v) = (
        particles.rng.next_f64() as f32,
        particles.rng.next_f64() as f32,
    );

    match block {
        BlockId::Air => return,
        BlockId::Water(_) | BlockId::FlowingWater(..) | BlockId::Lava | BlockId::FlowingLava(_) => {
            drip_through(particles, world, pos, block);
        }
        _ => {}
    }

    if let Some(fluid) = world.fluid(pos) {
        match fluid {
            Fluid::Spring => {
                if open(above) {
                    particles.steam(world, [x + u, y + 1.0, z + v], tick.wind);
                }
                if particles.rng.one_in(3) {
                    let up = particles.rng.next_f64() as f32;
                    particles.bubble(world, [x + u, y + up, z + v]);
                }
            }
            Fluid::River(flow) if flow != Flow::None && particles.rng.one_in(34) && open(above) => {
                for _ in 0..3 {
                    let (a, b) = (
                        particles.rng.next_f64() as f32,
                        particles.rng.next_f64() as f32,
                    );
                    particles.foam(world, [x + a, y + 0.875, z + b]);
                }
            }
            _ => {}
        }
    }

    match block {
        BlockId::Lava | BlockId::FlowingLava(_) => {
            if particles.rng.one_in(100) && open(above) {
                particles.spark(world, [x + u, y + 1.0, z + v]);
            }
        }
        BlockId::HydrothermalVent => {
            if world.block(above).is_some_and(|b| !b.is_opaque()) {
                for _ in 0..=particles.rng.below(3) {
                    // Minecraft's triangle: bunched round the middle.
                    let mut spread =
                        || (particles.rng.next_f64() - particles.rng.next_f64()) as f32 * 0.3;
                    let (a, b) = (spread(), spread());
                    particles.smoke(world, [x + 0.5 + a, y + 1.0, z + 0.5 + b]);
                }
            }
        }
        BlockId::Icicle(ThinSpike::Tip) => {
            let Some(climate) = world.climate(pos[0], pos[2]) else {
                return;
            };
            if particles.rng.next_f64() < 0.15 * 0.15 && temperature(tick, &climate, pos) > 0.0 {
                let water = BlockId::Water(Fluid::Fresh);
                particles.drip(world, [x + 0.5, y - 0.05, z + 0.5], water, climate);
            }
        }
        BlockId::FruitLeaves(tree) => {
            let year = plants::fruit_tree_year(tree);
            let flowering = plants::lifecycle_at(year, tick.conditions.calendar.fraction_of_year())
                == plants::FruitLifecycle::Flowering;
            if flowering && particles.rng.one_in(10) && open(below) {
                let at = [x + u, y - 0.05, z + v];
                if snow_shaken(particles, world, above) {
                    particles.snowflake(world, at, tick.wind);
                } else {
                    particles.petal(world, at, blossom(tree), tick.wind);
                }
            }
            drip_from_leaves(particles, world, tick, pos);
        }
        _ if block.is_leaves() => {
            let calendar = tick.conditions.calendar;
            if particles.rng.one_in(30)
                && (calendar.month().season() == Season::Autumn
                    || tick.wind[0].hypot(tick.wind[1]) > LEAF_WIND)
                && open(below)
                && let Some(climate) = world.climate(pos[0], pos[2])
            {
                let at = [x + u, y - 0.05, z + v];
                if snow_shaken(particles, world, above) {
                    particles.snowflake(world, at, tick.wind);
                } else {
                    particles.falling_leaf(world, at, block, climate, tick.wind);
                }
            }
            drip_from_leaves(particles, world, tick, pos);
        }
        _ => {
            if particles.rng.one_in(200) && is_flower(block) && !tick.conditions.precipitating {
                insect(particles, world, tick, pos);
            }
        }
    }
}

/// Whether what falls from under `above` is snow off it, not a leaf.
fn snow_shaken(particles: &mut Particles, world: &impl Surroundings, above: [i32; 3]) -> bool {
    world.block(above).is_some_and(BlockId::is_snow) && particles.rng.next_bool()
}

/// Rain dripping on through a tree's leaves (TFC's `dripRainwater`).
fn drip_from_leaves(
    particles: &mut Particles,
    world: &impl Surroundings,
    tick: &Tick,
    pos: [i32; 3],
) {
    let [x, y, z] = pos;
    if !tick.conditions.precipitating
        || !particles.rng.one_in(15)
        || world.rain_lands_at(x, z) != Some(y + 1)
        || world.block([x, y - 1, z]).is_none_or(BlockId::is_opaque)
    {
        return;
    }
    let Some(climate) = world.climate(x, z) else {
        return;
    };
    // It's rain, not snow.
    if temperature(tick, &climate, pos) > 0.0 {
        let (u, v) = (
            particles.rng.next_f64() as f32,
            particles.rng.next_f64() as f32,
        );
        let water = BlockId::Water(Fluid::Fresh);
        let at = [x as f32 + u, y as f32 - 0.05, z as f32 + v];
        particles.drip(world, at, water, climate);
    }
}

/// Water or lava over a ceiling dripping through it (Minecraft's `trySpawnDripParticles`).
fn drip_through(
    particles: &mut Particles,
    world: &impl Surroundings,
    [x, y, z]: [i32; 3],
    liquid: BlockId,
) {
    if particles.rng.one_in(10)
        && world.block([x, y - 1, z]).is_some_and(BlockId::is_opaque)
        && world.block([x, y - 2, z]) == Some(BlockId::Air)
        && let Some(climate) = world.climate(x, z)
    {
        let (u, v) = (
            particles.rng.next_f64() as f32,
            particles.rng.next_f64() as f32,
        );
        let at = [x as f32 + u, (y - 1) as f32 - 0.05, z as f32 + v];
        particles.drip(world, at, liquid, climate);
    }
}

/// A butterfly by day or a moth by night, if one that likes this climate is drawn.
fn insect(particles: &mut Particles, world: &impl Surroundings, tick: &Tick, pos: [i32; 3]) {
    let eye = tick.conditions.eye.map(|c| c.floor() as i32);
    let Some(climate) = world.climate(eye[0], eye[2]) else {
        return;
    };
    let hour = tick.conditions.calendar.date().hour;
    let moth = !(6..18).contains(&hour);
    let climates: &[[f32; 4]] = if moth {
        &MOTH_CLIMATES
    } else {
        &BUTTERFLY_CLIMATES
    };
    let kind = particles.rng.below(climates.len() as u32) as usize;
    let [cold, warm, dry, wet] = climates[kind];
    let temperature = temperature(tick, &climate, eye);
    let water = climate.average_groundwater();
    if cold < temperature && temperature < warm && dry < water && water < wet {
        let at = pos.map(|c| c as f32 + particles.rng.next_f64() as f32);
        particles.insect(world, at, moth, kind as u8);
    }
}

/// Streaks of wind round the player, or snow driven on it (TFC's `ClientForgeEventHandler`).
fn gusts(
    particles: &mut Particles,
    world: &impl Surroundings,
    tick: &Tick,
    climate: &ColumnClimate,
) {
    let strength = tick.wind[0].hypot(tick.wind[1]);
    // None round midnight, so as not to hide the stars.
    let hour = tick.conditions.calendar.date().hour;
    if strength <= GUST_WIND || hour == 0 || hour == 23 {
        return;
    }
    let eye = tick.conditions.eye.map(|c| c.floor() as i32);
    let cold = temperature(tick, climate, eye) < 0.0;
    let raining = tick.conditions.precipitating;
    if raining && !cold {
        return; // no streaks in the rain
    }
    // More of them upwind, so they blow past.
    let [bias_x, bias_z] = tick.wind.map(|w| if w > 0.0 { 6.0 } else { -6.0 });
    for _ in 0..(strength * 8.0) as u32 {
        let mut draw = |low: f32, high: f32| low + particles.rng.next_f64() as f32 * (high - low);
        let at = [
            eye[0] as f32 + draw(-12.0 - bias_x, 12.0 - bias_x),
            eye[1] as f32 + draw(-1.0, 6.0),
            eye[2] as f32 + draw(-12.0 - bias_z, 12.0 - bias_z),
        ];
        let [x, y, z] = at.map(|c| c.floor() as i32);
        // Only under the open sky.
        if world.rain_lands_at(x, z).is_none_or(|ground| y < ground) {
            continue;
        }
        if raining {
            particles.snowflake(world, at, tick.wind);
        } else {
            particles.gust(world, at, tick.wind);
        }
    }
}

/// Leaves knocked loose as the player pushes through a tree (TFC's leaves' `onEntityInside`).
fn brush_leaves(
    particles: &mut Particles,
    world: &impl Surroundings,
    tick: &Tick,
    eye: [i32; 3],
    climate: ColumnClimate,
) {
    let Some(block) = world.block(eye).filter(|b| b.is_leaves()) else {
        return;
    };
    if tick.conditions.moved && particles.rng.one_in(20) {
        for _ in 0..3 {
            let [x, y, z] = tick.conditions.eye;
            particles.loose_leaf(world, [x, y - 0.25, z], block, climate, tick.wind);
        }
    }
}
