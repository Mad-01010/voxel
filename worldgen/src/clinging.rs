//! TFC's ocean plants that cling to rock and sand (the last of its `ocean_plants`, after
//! the sea grasses and seaweeds): the creeping ones ([`CreepingPlant`]: anemones,
//! barnacles, mussels), which cover whichever faces of their cell they can hold on to,
//! and the rotatable ones ([`RotatablePlant`]: starfish, large anemones), which face one
//! way, attached by their back.
//!
//! A creeping patch fills a short cylinder of cells around a spot on the sea floor at
//! random (TFC's `CreepingOceanPlantFeature`), up to a little above the high tide line
//! for barnacles and mussels, below it for anemones. Each cell gets the plant if it has
//! something to cling to: which faces is worked out when the chunk is finished (see
//! [`Condition::Creeping`]).
//!
//! A rotatable plant is tried once a chunk, at its corner column, if that column's top
//! is at or a little below the high tide line (TFC's `RotatableWaterPlantFeature`): a
//! random height up to 11 blocks above that, facing the first way, in a random order,
//! whose back it can attach to.
//!
//! The creeping plants on land (moss, ivy, reindeer lichen, morning glory, philodendron:
//! TFC's `CREEPING` plants) come from its `land_plants` instead: their covers and patches
//! ([`place_creeping_feature`], TFC's `CreepingPlantFeature`) fill a cylinder of cells
//! from the ground up, above the high tide line, with the plant on whatever faces it can
//! cling to: any whole face but packed ice and snow ([`land_creeping_ground`]).
//!
//! Must not depend on the engine: it only produces [`Placements`].

use crate::{
    coast::Climate,
    direction::{Direction, Directions},
    features::{
        Condition, Ground, Placement, Placements, Step, anemone_ground, creeping_stone, sturdy,
        worldgen_replaceable,
    },
    fill::{MIN_Y, TerrainBlock},
    fluid::Fluid,
    placement::{Context, Modifier, place},
    plants::{CreepingPlant, RotatablePlant},
    rng::Rng,
    surface::ChunkClimate,
};

/// Whether a creeping plant can cling to this block (TFC's `canCreepOn`): barnacles
/// and mussels (`OCEAN_ROCK_CREEPING`) only to stone, cobble and sandstone
/// ([`creeping_stone`]); anemones (`OCEAN_CREEPING`) to sand and gravel too
/// ([`anemone_ground`]). All of those are whole blocks, so Minecraft's sturdy face test
/// passes for every one. The lichens (`CREEPING_STONE`) to those too; the other
/// plants on land to any whole face but ice and snow ([`land_creeping_ground`]).
///
/// * `plant`: The plant.
/// * `block`: The neighbour it would cling to.
pub fn creeps_on(plant: CreepingPlant, block: TerrainBlock) -> bool {
    match plant {
        CreepingPlant::Barnacles | CreepingPlant::Mussels => creeping_stone(block),
        CreepingPlant::AnemonePurple | CreepingPlant::AnemoneGreen => anemone_ground(block),
        // TFC's `CREEPING_STONE` plants: its `creeping_stone_plantable_on`.
        _ if plant.on_stone() => creeping_stone(block),
        _ => land_creeping_ground(block),
    }
}

/// Whether a creeping plant on land can cling to a block (TFC's `CreepingPlantBlock`:
/// Minecraft's sturdy face, [`sturdy`], but not its `creeping_plant_not_plantable_on`:
/// packed, blue and sea ice, snow blocks and powder snow; worldgen's ice stands for those
/// ices).
///
/// * `block`: The neighbour it would cling to.
pub fn land_creeping_ground(block: TerrainBlock) -> bool {
    sturdy(block)
        && !matches!(
            block,
            TerrainBlock::Ice
                | TerrainBlock::SeaIce
                | TerrainBlock::Snow
                | TerrainBlock::PowderSnow
        )
}

/// One of TFC's `tfc:creeping_plant` features in `land_plants` (`CreepingPlantConfig`)
/// and its placements.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CreepingFeature {
    /// TFC's name for the placed feature.
    pub name: &'static str,
    /// The plant (one that grows on land: [`CreepingPlant::on_land`]).
    pub plant: CreepingPlant,
    /// The cylinder's radius: it covers the columns less than this far from its centre.
    pub radius: i32,
    /// How many cells tall the cylinder is, from the feature's position up.
    pub height: i32,
    /// The chance each cell is tried.
    pub integrity: f32,
    /// How far above the high tide line a cell must be, at least, in blocks (TFC's
    /// `tide_height`: the cell's y must be over this plus a half plus the tide line).
    pub tide_height: i32,
    /// Where the feature is tried in a chunk (its placed feature's modifiers).
    pub placement: &'static [Modifier],
}

/// Runs one land creeping plant feature in a chunk (TFC's `CreepingPlantFeature`): at
/// each position its placements give, for each cell of the cylinder over it (x outer,
/// then z, then y up), a cell inside the circle draws a number from 0 to 1; if it's under
/// the `integrity`, and the cell could take a feature's block and is above the tide
/// height, the plant goes there, on the faces it can cling to (worked out when the chunk
/// is finished: [`Condition::Creeping`]; those past the chunk's edge here, against the
/// terrain).
///
/// * `out`: Where the blocks go.
/// * `feature`: The feature.
/// * `ctx`: The chunk and what's around it.
/// * `rng`: The feature's random numbers in this chunk.
///
/// Returns how many patches it started.
pub fn place_creeping_feature<G: Ground>(
    out: &mut Placements,
    feature: &CreepingFeature,
    ctx: &Context<G>,
    rng: &mut Rng,
) -> usize {
    let ground = ctx.ground;
    let r = feature.radius;
    let mut started = 0;
    place(feature.placement, ctx, rng, &mut |[x, y, z], rng| {
        started += 1;
        for dx in -r..=r {
            for dz in -r..=r {
                for dy in 0..feature.height {
                    // Java's `nextFloat()`, drawn only inside the circle.
                    if dx * dx + dz * dz >= r * r || rng.next_f64() as f32 >= feature.integrity {
                        continue;
                    }
                    let pos = [x + dx, y + dy, z + dz];
                    let [px, py, pz] = pos;
                    let open = match ground.block(px, py, pz) {
                        Some(block) => worldgen_replaceable(block),
                        None => !ground.solid(px, py, pz) && !ground.water(px, py, pz),
                    };
                    let above_tide =
                        py as f64 > feature.tide_height as f64 + 0.5 + ground.tide(px, pz);
                    if !open || !above_tide {
                        continue;
                    }
                    let here = chunk_of(pos);
                    let outside = Direction::HORIZONTAL
                        .into_iter()
                        .filter(|d| {
                            let next = d.step(pos);
                            chunk_of(next) != here
                                && holds_on(ground, next, |b| creeps_on(feature.plant, b))
                        })
                        .collect::<Directions>();
                    out.push(
                        Step::SurfaceDecoration,
                        Placement {
                            pos,
                            block: TerrainBlock::Creeping(feature.plant, Directions::NONE),
                            condition: Condition::Creeping { outside },
                        },
                    );
                }
            }
        }
    });
    started
}

/// How often a creeping patch is tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tries {
    /// One chunk in this many (Minecraft's `rarity_filter`).
    OneIn(u32),
    /// This many times in every chunk (Minecraft's `count`).
    Times(u32),
}

/// One of TFC's creeping ocean plant features (`plant/<plant>_patch`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CreepingPatch {
    /// The plant.
    pub plant: CreepingPlant,
    /// How often.
    pub tries: Tries,
    /// The climate the chunk's corner needs (never fuzzy).
    pub climate: Climate,
    /// The chance each cell of the patch is tried (TFC's `integrity`).
    pub integrity: f64,
    /// How high above the high tide line it can grow, at most, in blocks (TFC's
    /// `tide_height`): below it, if negative.
    pub tide_height: i32,
}

/// How many cells tall a creeping patch is, from the sea floor up.
pub const CREEPING_HEIGHT: i32 = 5;
/// A creeping patch's radius: it covers the columns less than this far from its centre.
pub const CREEPING_RADIUS: i32 = 3;

/// A climate on the temperature (°C) and groundwater (mm), not fuzzy.
const fn climate(temperature: (f32, f32), groundwater: (f32, f32)) -> Climate {
    Climate {
        temperature,
        groundwater,
        fuzzy: false,
    }
}

/// TFC's creeping ocean plants, in its `ocean_plants` order.
pub const CREEPING_PATCHES: [CreepingPatch; 4] = [
    CreepingPatch {
        plant: CreepingPlant::AnemonePurple,
        tries: Tries::OneIn(10),
        climate: climate((-10.0, 16.0), (0.0, 500.0)),
        integrity: 0.45,
        tide_height: -1,
    },
    CreepingPatch {
        plant: CreepingPlant::AnemoneGreen,
        tries: Tries::OneIn(10),
        climate: climate((-16.0, 10.0), (0.0, 500.0)),
        integrity: 0.45,
        tide_height: -1,
    },
    CreepingPatch {
        plant: CreepingPlant::Barnacles,
        tries: Tries::Times(2),
        climate: climate((-25.0, 20.0), (0.0, 500.0)),
        integrity: 0.6,
        tide_height: 2,
    },
    CreepingPatch {
        plant: CreepingPlant::Mussels,
        tries: Tries::OneIn(2),
        climate: climate((-15.0, 10.0), (0.0, 500.0)),
        integrity: 0.6,
        tide_height: 2,
    },
];

/// How far above or below the high tide line a rotatable plant's column top must be,
/// in whole blocks: inclusive bounds (TFC's `intertidal` placement).
pub const ROTATABLE_TIDE: (i32, i32) = (-15, 0);
/// How far above the column's top a rotatable plant can go: less than this.
pub const ROTATABLE_RISE: u32 = 12;

/// A chunk's anemones, barnacles, mussels and starfish: TFC's creeping ocean plants
/// ([`place_creeping`]), then its rotatable ones ([`place_rotatable`]), in its
/// `ocean_plants` order, after the sea grasses and seaweeds.
///
/// * `out`: Where they go.
/// * `ground`: The ground around the chunk.
/// * `chunk`: Its position, in chunks.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers, for features.
///
/// Returns how many blocks it tried to place.
pub fn place_clinging_plants(
    out: &mut Placements,
    ground: &impl Ground,
    chunk: (i32, i32),
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let mut tried = 0;
    for patch in &CREEPING_PATCHES {
        tried += place_creeping(out, ground, chunk, patch, climate, rng);
    }
    for plant in RotatablePlant::ALL {
        tried += place_rotatable(out, ground, chunk, plant, rng);
    }
    tried
}

/// Whether something can cling to a block, as the feature sees it: exactly, by
/// `test`, in the feature's own chunk; past it, where only the terrain's shape is
/// known, any solid block counts (a departure: TFC sees the block itself).
///
/// * `ground`: The ground around the chunk.
/// * `pos`: The block.
/// * `test`: Which blocks count.
fn holds_on(
    ground: &impl Ground,
    [x, y, z]: [i32; 3],
    test: impl Fn(TerrainBlock) -> bool,
) -> bool {
    match ground.block(x, y, z) {
        Some(block) => test(block),
        None => ground.solid(x, y, z),
    }
}

/// The chunk a block is in.
fn chunk_of([x, _, z]: [i32; 3]) -> (i32, i32) {
    (x.div_euclid(16), z.div_euclid(16))
}

/// One creeping patch (TFC's placement: how often, then the climate at the chunk's
/// corner, then `in_square`, then the `OCEAN_FLOOR_WG` height; then
/// `CreepingOceanPlantFeature`).
///
/// For each cell of the cylinder over the centre (columns less than
/// [`CREEPING_RADIUS`] away, [`CREEPING_HEIGHT`] tall, x outer, then z, then y up), a
/// random number from 0 to 1 is drawn, and if it's under the patch's `integrity`, the
/// cell is tried: if it's open (air or water) and no higher than `tide_height` above the
/// high tide line, the plant goes there, holding the faces it can cling to (see
/// [`Condition::Creeping`]). The faces past the edge of the chunk the cell is in are
/// worked out here, against the ground; the rest when that chunk is finished.
///
/// The climate is read at the bottom of the world (the placement has no height yet),
/// where the temperature isn't cooled.
///
/// * `out`: Where it goes.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `patch`: The plant's patch.
/// * `climate`: The chunk's climate.
/// * `rng`: Random numbers.
///
/// Returns how many cells it tried.
pub fn place_creeping(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    patch: &CreepingPatch,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let (x0, z0) = (16 * chunk_x, 16 * chunk_z);
    let copies = match patch.tries {
        Tries::OneIn(n) => u32::from(rng.next_f64() < 1.0 / n as f64),
        Tries::Times(n) => n,
    };
    let radius = CREEPING_RADIUS;
    let mut tried = 0;
    for _ in 0..copies {
        if !patch.climate.fits_column(climate.at(x0, z0), MIN_Y, rng) {
            continue;
        }
        let (x, z) = (x0 + rng.below(16) as i32, z0 + rng.below(16) as i32);
        let y = ground.height(x, z) + 1;
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                for dy in 0..CREEPING_HEIGHT {
                    // Only cells inside the circle draw a number.
                    if dx * dx + dz * dz >= radius * radius || rng.next_f64() >= patch.integrity {
                        continue;
                    }
                    let pos = [x + dx, y + dy, z + dz];
                    let [px, py, pz] = pos;
                    if ground.solid(px, py, pz)
                        || py as f64 > patch.tide_height as f64 + ground.tide(px, pz)
                    {
                        continue;
                    }
                    let here = chunk_of(pos);
                    let outside = Direction::HORIZONTAL
                        .into_iter()
                        .filter(|d| {
                            let next = d.step(pos);
                            chunk_of(next) != here
                                && holds_on(ground, next, |b| creeps_on(patch.plant, b))
                        })
                        .collect::<Directions>();
                    out.push(
                        Step::SurfaceDecoration,
                        Placement {
                            pos,
                            block: TerrainBlock::Creeping(patch.plant, Directions::NONE),
                            condition: Condition::Creeping { outside },
                        },
                    );
                    tried += 1;
                }
            }
        }
    }
    tried
}

/// The six directions in a random order (Minecraft's `Direction.allShuffled`, which is
/// `Util.shuffle`: from the last place down to the second, swap it with a random place
/// at or before it).
///
/// * `rng`: Random numbers: five are drawn.
pub fn shuffled_directions(rng: &mut Rng) -> [Direction; 6] {
    let mut order = Direction::ALL;
    for i in (2..=order.len()).rev() {
        let j = rng.below(i as u32) as usize;
        order.swap(i - 1, j);
    }
    order
}

/// One rotatable plant (TFC's placement: the `WORLD_SURFACE_WG` height at the chunk's
/// corner, open there, on a block a starfish facing up could sit on, and within
/// [`ROTATABLE_TIDE`] of the high tide line; then `RotatableWaterPlantFeature`).
///
/// It goes a random height (below [`ROTATABLE_RISE`]) above the column's top, if
/// that's open, facing the first of the six directions, in a random order, whose back
/// it can attach to ([`anemone_ground`]). It holds the cell's water, which can only be
/// salt (in fresh water, none fits). TFC sets its `open` to whether it's in salt water:
/// here that's the same as whether it holds water.
///
/// * `out`: Where it goes.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `plant`: The plant.
/// * `rng`: Random numbers.
///
/// Returns 1 if it tried to place it, else 0.
pub fn place_rotatable(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    plant: RotatablePlant,
    rng: &mut Rng,
) -> usize {
    let (x, z) = (16 * chunk_x, 16 * chunk_z);
    let y = ground.world_surface(x, z);
    let elevation = (y as f64 - ground.tide(x, z)) as i32;
    if ground.solid(x, y, z)
        || !holds_on(ground, [x, y - 1, z], anemone_ground)
        || !(ROTATABLE_TIDE.0..=ROTATABLE_TIDE.1).contains(&elevation)
    {
        return 0;
    }
    let pos = [x, y + rng.below(ROTATABLE_RISE) as i32, z];
    let [px, py, pz] = pos;
    if ground.solid(px, py, pz) {
        return 0;
    }
    for facing in shuffled_directions(rng) {
        if !holds_on(ground, facing.opposite().step(pos), anemone_ground) {
            continue;
        }
        // It can only hold salt water: in any other, every facing fails the same way.
        if matches!(ground.fluid(px, py, pz), Some(Fluid::Fresh | Fluid::Spring)) {
            return 0;
        }
        out.push(
            Step::SurfaceDecoration,
            Placement {
                pos,
                block: TerrainBlock::Rotatable(plant, facing),
                condition: Condition::Rotatable,
            },
        );
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        features::apply,
        fill::{SEA_LEVEL_Y, TerrainChunk},
        rock::{Rock, RockForm},
        surface::ColumnClimate,
    };

    /// Raw granite: what barnacles and mussels cling to.
    const STONE: TerrainBlock = TerrainBlock::Rock(Rock::Granite, RockForm::Raw);

    /// A sea for tests: a stone floor at `floor`, salt water over it up to sea level, the
    /// high tide line at sea level, and, if `wall` is set, stone all the way up from
    /// x = `wall` eastwards. Blocks are known in chunk (0, 0) only, as for a real
    /// feature.
    struct Sea {
        floor: i32,
        wall: Option<i32>,
    }

    impl Sea {
        /// Whether a block is stone.
        fn stone(&self, x: i32, y: i32) -> bool {
            y <= self.floor || self.wall.is_some_and(|wall| x >= wall)
        }
    }

    impl Ground for Sea {
        fn height(&self, x: i32, _: i32) -> i32 {
            if self.stone(x, crate::fill::MAX_Y) {
                crate::fill::MAX_Y
            } else {
                self.floor
            }
        }
        fn solid(&self, x: i32, y: i32, _: i32) -> bool {
            self.stone(x, y)
        }
        fn fluid(&self, x: i32, y: i32, _: i32) -> Option<Fluid> {
            (!self.stone(x, y) && y < SEA_LEVEL_Y).then_some(Fluid::Salt)
        }
        fn block(&self, x: i32, y: i32, z: i32) -> Option<TerrainBlock> {
            if !(0..16).contains(&x) || !(0..16).contains(&z) {
                return None;
            }
            Some(match self.fluid(x, y, z) {
                _ if self.stone(x, y) => STONE,
                Some(fluid) => TerrainBlock::Water(fluid),
                None => TerrainBlock::Air,
            })
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Granite
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            SEA_LEVEL_Y as f64
        }
    }

    /// A climate every creeping plant fits: 0 °C, 200 mm.
    fn cold() -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature: 0.0,
            rainfall: 200.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        })
    }

    /// Every placement one creeping patch makes in chunk (0, 0), over many seeds.
    fn creeping(sea: &Sea, patch: &CreepingPatch, seeds: u64) -> Vec<Placement> {
        let mut all = Vec::new();
        for seed in 0..seeds {
            let mut out = Placements::new(0, 0);
            place_creeping(&mut out, sea, (0, 0), patch, &cold(), &mut Rng::new(seed));
            all.extend_from_slice(out.step(Step::SurfaceDecoration));
        }
        all
    }

    #[test]
    fn barnacles_cling_to_stone_but_anemones_to_sand_too() {
        assert!(creeps_on(CreepingPlant::Barnacles, STONE));
        assert!(creeps_on(
            CreepingPlant::Mussels,
            TerrainBlock::YellowSandstone
        ));
        assert!(!creeps_on(CreepingPlant::Barnacles, TerrainBlock::Sand));
        assert!(creeps_on(CreepingPlant::AnemonePurple, TerrainBlock::Sand));
        assert!(creeps_on(CreepingPlant::AnemoneGreen, STONE));
        assert!(!creeps_on(
            CreepingPlant::AnemoneGreen,
            TerrainBlock::OCEAN_MUD
        ));
        assert!(!creeps_on(
            CreepingPlant::AnemoneGreen,
            TerrainBlock::Water(Fluid::Salt)
        ));
    }

    #[test]
    fn shuffled_directions_use_each_direction_once() {
        let mut orders = std::collections::HashSet::new();
        for seed in 0..50 {
            let order = shuffled_directions(&mut Rng::new(seed));
            let mut sorted = order;
            sorted.sort();
            assert_eq!(sorted, Direction::ALL);
            orders.insert(order);
        }
        assert!(orders.len() > 40, "only {} orders", orders.len());
    }

    #[test]
    fn barnacles_fill_open_cells_from_the_floor_to_just_above_the_tide() {
        let sea = Sea {
            floor: 60,
            wall: None,
        };
        let barnacles = &CREEPING_PATCHES[2];
        assert_eq!(barnacles.plant, CreepingPlant::Barnacles);
        let placed = creeping(&sea, barnacles, 20);
        assert!(!placed.is_empty());
        let top = SEA_LEVEL_Y + barnacles.tide_height;
        for p in &placed {
            let [x, y, z] = p.pos;
            assert!(!sea.solid(x, y, z), "{p:?}");
            assert!((sea.floor + 1..=top).contains(&y), "{p:?}");
            assert_eq!(
                p.block,
                TerrainBlock::Creeping(CreepingPlant::Barnacles, Directions::NONE)
            );
        }
        // The patch reaches past the water, which is only two deep.
        assert!(placed.iter().any(|p| p.pos[1] == top));
    }

    #[test]
    fn anemones_stay_under_the_tide_line() {
        let sea = Sea {
            floor: 60,
            wall: None,
        };
        let anemones = &CREEPING_PATCHES[0];
        assert_eq!(anemones.tide_height, -1);
        let placed = creeping(&sea, anemones, 200);
        assert!(!placed.is_empty());
        assert!(placed.iter().all(|p| p.pos[1] < SEA_LEVEL_Y), "{placed:?}");
    }

    #[test]
    fn cells_on_the_chunk_edge_know_which_faces_past_it_they_cling_to() {
        // Stone from x = 16, the next chunk east.
        let sea = Sea {
            floor: 40,
            wall: Some(16),
        };
        let placed = creeping(&sea, &CREEPING_PATCHES[2], 40);
        let mut on_edge = 0;
        for p in placed {
            let Condition::Creeping { outside } = p.condition else {
                panic!("{p:?}");
            };
            let in_chunk = (0..16).contains(&p.pos[0]) && (0..16).contains(&p.pos[2]);
            if p.pos[0] == 15 {
                assert_eq!(outside, Directions::only(Direction::East));
                on_edge += 1;
            } else if in_chunk {
                assert_eq!(outside, Directions::NONE, "{p:?}");
            }
        }
        assert!(on_edge > 0);
    }

    #[test]
    fn creeping_plants_cling_to_what_is_around_them_when_the_chunk_is_finished() {
        // Stone up to TFC y 60, salt water to 62, and a stone block at (6, 64, 5) in the
        // air.
        let local = |y: i32| (y - MIN_Y) as usize;
        let mut chunk = TerrainChunk::new();
        for x in 0..16 {
            for z in 0..16 {
                for y in MIN_Y..=62 {
                    let block = if y <= 60 {
                        STONE
                    } else {
                        TerrainBlock::Water(Fluid::Salt)
                    };
                    chunk.set(x, local(y), z, block);
                }
                chunk.set_height(x, z, 60);
            }
        }
        chunk.set(6, local(64), 5, STONE);
        let barnacles = TerrainBlock::Creeping(CreepingPlant::Barnacles, Directions::NONE);
        let mut out = Placements::new(0, 0);
        for pos in [[5, 61, 5], [5, 64, 5], [9, 64, 9], [15, 62, 3]] {
            let outside = if pos[0] == 15 {
                Directions::only(Direction::East)
            } else {
                Directions::NONE
            };
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos,
                    block: barnacles,
                    condition: Condition::Creeping { outside },
                },
            );
        }
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), 3);
        // On the floor, under water: held, and open.
        assert_eq!(
            chunk.get(5, local(61), 5),
            TerrainBlock::Creeping(CreepingPlant::Barnacles, Directions::only(Direction::Down))
        );
        assert_eq!(chunk.fluid(5, local(61), 5), Some(Fluid::Salt));
        // In the air, against the stone block: dry.
        assert_eq!(
            chunk.get(5, local(64), 5),
            TerrainBlock::Creeping(CreepingPlant::Barnacles, Directions::only(Direction::East))
        );
        assert_eq!(chunk.fluid(5, local(64), 5), None);
        // Nothing to cling to: nothing placed.
        assert_eq!(chunk.get(9, local(64), 9), TerrainBlock::Air);
        // On the edge: the face past it, which the feature found.
        assert_eq!(
            chunk.get(15, local(62), 3),
            TerrainBlock::Creeping(CreepingPlant::Barnacles, Directions::only(Direction::East))
        );
    }

    #[test]
    fn a_starfish_on_a_beach_faces_up_from_the_ground_it_sits_on() {
        // Ground up to 62: the beach is at the tide line.
        let beach = Sea {
            floor: 62,
            wall: None,
        };
        let mut placed = 0;
        for seed in 0..200 {
            let mut out = Placements::new(0, 0);
            let tried = place_rotatable(
                &mut out,
                &beach,
                (0, 0),
                RotatablePlant::Starfish,
                &mut Rng::new(seed),
            );
            for p in out.step(Step::SurfaceDecoration) {
                // Higher up, nothing is near enough to attach to.
                assert_eq!(p.pos, [0, 63, 0]);
                assert_eq!(
                    p.block,
                    TerrainBlock::Rotatable(RotatablePlant::Starfish, Direction::Up)
                );
                assert_eq!(p.condition, Condition::Rotatable);
            }
            placed += tried;
        }
        // About one try in twelve lands on the ground.
        assert!((5..40).contains(&placed), "{placed}");
    }

    #[test]
    fn a_starfish_isnt_placed_over_deep_water() {
        // The column's top is the sea's surface, over water.
        let sea = Sea {
            floor: 30,
            wall: None,
        };
        for seed in 0..100 {
            let mut out = Placements::new(0, 0);
            let tried = place_rotatable(
                &mut out,
                &sea,
                (0, 0),
                RotatablePlant::Starfish,
                &mut Rng::new(seed),
            );
            assert_eq!(tried, 0);
        }
    }

    #[test]
    fn moss_clings_to_any_whole_face_but_ice_and_snow_and_lichen_only_to_stone() {
        assert!(creeps_on(CreepingPlant::Moss, TerrainBlock::GRASS));
        assert!(creeps_on(CreepingPlant::Moss, STONE));
        assert!(!creeps_on(CreepingPlant::Moss, TerrainBlock::Ice));
        assert!(!creeps_on(CreepingPlant::Ivy, TerrainBlock::Snow));
        assert!(!creeps_on(CreepingPlant::Moss, TerrainBlock::Air));
        assert!(creeps_on(CreepingPlant::CobblestoneLichen, STONE));
        assert!(!creeps_on(
            CreepingPlant::CobblestoneLichen,
            TerrainBlock::GRASS
        ));
        assert!(CreepingPlant::Moss.on_land() && !CreepingPlant::Barnacles.on_land());
        assert!(CreepingPlant::ElegantSunburstLichen.on_stone());
    }

    #[test]
    fn moss_on_land_covers_the_faces_it_touches_and_never_holds_water() {
        let mut chunk = TerrainChunk::new();
        let grass_y = (64 - MIN_Y) as usize;
        for x in 0..16 {
            for z in 0..16 {
                chunk.set(x, grass_y, z, TerrainBlock::GRASS);
            }
        }
        chunk.set(6, grass_y + 1, 5, STONE);
        let mut out = Placements::new(0, 0);
        for pos in [[5, 65, 5], [5, 70, 5]] {
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos,
                    block: TerrainBlock::Creeping(CreepingPlant::Moss, Directions::NONE),
                    condition: Condition::Creeping {
                        outside: Directions::NONE,
                    },
                },
            );
        }
        // Up in the air, with nothing to cling to, it isn't placed.
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), 1);
        let faces: Directions = [Direction::Down, Direction::East].into_iter().collect();
        assert_eq!(
            chunk.get(5, grass_y + 1, 5),
            TerrainBlock::Creeping(CreepingPlant::Moss, faces)
        );
        let moss = TerrainBlock::Creeping(CreepingPlant::Moss, faces);
        assert!(!moss.can_hold(Fluid::Salt) && !moss.can_hold(Fluid::Fresh));
    }
}
