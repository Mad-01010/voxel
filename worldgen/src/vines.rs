//! Column plants: TFC's `tfc:weeping_vines` and `tfc:twisting_vines` features in its
//! `land_plants` (`TFCWeepingVinesFeature`, `TFCTwistingVinesFeature`).
//!
//! Each is a column of one plant ([`ColumnPlant`]): a body block (`<plant>_plant`) along
//! it and a head (`<plant>`) at its end.
//!
//! - **Weeping** plants (hanging vines, spanish moss, lianas, flame vines) hang down. A
//!   try goes from the feature's position, up to 9 blocks away on x and z and 7 to 13
//!   blocks up (`triangle(radius)`, `triangle(4) + 10`, `triangle(radius)`); under a
//!   block of leaves, logs or stone ([`hangs_from`]) in air, a column of `height + 1`
//!   cells goes down, ending at the first cell with something under it.
//! - **Twisting** plants (tree ferns, cycads, arundo) grow up. A try goes from the
//!   feature's position up to 6 blocks away on x and z, at the same height: on grass
//!   soil (TFC's `grass_plantable_on`: [`grass_soil`]) into a cell a feature may replace
//!   ([`worldgen_replaceable`]), a column of `height` cells goes up, ending at the first
//!   cell with something over it.
//!
//! The features' positions come from their placements ([`crate::placement`]): most start
//! at the height of the world surface at the chunk's corner column and move to a random
//! column, keeping that height (`heightmap` comes before `in_square`: TFC's quirk, kept);
//! the cave hanging vines, lianas and flame vines start from the chunk's caves (one
//! carved block in 333).
//!
//! The blocks go in when the chunk is finished, one placement a cell
//! ([`Condition::Column`]), checked then against what's there: so vines hang from the
//! trees, which are in by then.
//!
//! Departures:
//!
//! - Each feature has its own random numbers ([`crate::placement::feature_rng`]), run
//!   before the crops (see [`crate::land_plants`]).
//! - A weeping try draws its height and its head's age every time, as the leaves it might
//!   hang from aren't there yet (TFC draws them only for a try that fits). A twisting try
//!   is checked against the terrain ([`Ground`]) first, as TFC does it; past the chunk
//!   edge any solid block counts as soil.
//! - The head's age (TFC's `GrowingPlantHeadBlock.AGE`, 17 to 25) isn't kept: it only
//!   says how long the plant has left to grow.
//!
//! The **jungle vines** (`TFCVinesFeature`, `tfc:plant/jungle_vines`) are different:
//! one block that clings to a side of its cell (Minecraft's `VineBlock`), tried 127
//! times a chunk at random heights from 48 to 110 ([`place_jungle_vines`]). In air, it
//! takes the first side, of north, east, south and west, with something to cling to
//! ([`vine_ground`]), and the same block hangs below it, up to 13 cells, while there's
//! air ([`Condition::Vines`], [`Condition::VineBelow`]). The random length is drawn
//! every time (TFC draws it only for a vine that finds a side).
//!
//! Must not depend on the engine.

use crate::{
    direction::{Direction, Directions},
    features::{Condition, Ground, Placement, Placements, Step, grass_soil, worldgen_replaceable},
    fill::TerrainBlock,
    land_plants::PlacedFeature,
    placement::{Context, Modifier, place},
    plants::{KelpPart, table::ColumnPlant},
    rng::Rng,
    rock::RockForm,
    wood::WoodPart,
};

/// Which way a column plant grows from where it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Grows {
    /// Down from what it hangs from (TFC's weeping vines).
    Down,
    /// Up from the soil it stands on (TFC's twisting vines).
    Up,
}

/// One of TFC's column plant features: its configured feature (`ColumnPlantConfig`) and
/// its placements.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnFeature {
    /// TFC's name for the placed feature.
    pub name: &'static str,
    /// The plant.
    pub plant: ColumnPlant,
    /// Which way it grows.
    pub grows: Grows,
    /// How many columns it tries.
    pub tries: u32,
    /// How far from the feature's position a try can go, on x and z: `triangle(radius)`.
    pub radius: u32,
    /// The bounds of a column's height (`nextInt(max - min) + min`: the top is never
    /// reached).
    pub height: (u32, u32),
    /// Where the feature is tried in a chunk (its placed feature's modifiers).
    pub placement: &'static [Modifier],
}

/// Whether a weeping plant can start under this block: TFC checks Minecraft's `leaves`
/// tag (every tree's leaves, fallen leaves and fruit tree leaves), `logs` (logs and bark)
/// and `base_stone_overworld` (raw and hardened stone).
///
/// * `block`: The block above the column's top.
pub fn hangs_from(block: TerrainBlock) -> bool {
    matches!(
        block,
        TerrainBlock::Wood(_, WoodPart::Leaves | WoodPart::Log(_) | WoodPart::Bark)
            | TerrainBlock::FallenLeaves(..)
            | TerrainBlock::FruitLeaves(_)
            | TerrainBlock::Stone
            | TerrainBlock::Rock(_, RockForm::Raw | RockForm::Hardened)
    )
}

/// TFC's `Helpers.triangle(random, range)`: `nextInt(range) - nextInt(range)`, from
/// `1 - range` to `range - 1`, most often 0.
///
/// * `rng`: Random numbers: two are drawn.
/// * `range`: The range.
fn triangle(rng: &mut Rng, range: u32) -> i32 {
    rng.below(range) as i32 - rng.below(range) as i32
}

/// Runs one column plant feature in a chunk: its placements, then each try at each
/// position they give (see the module docs).
///
/// * `out`: Where the blocks go.
/// * `feature`: The feature.
/// * `ctx`: The chunk and what's around it.
/// * `rng`: The feature's random numbers in this chunk.
///
/// Returns how many columns it started.
pub fn place_column_feature<G: Ground>(
    out: &mut Placements,
    feature: &ColumnFeature,
    ctx: &Context<G>,
    rng: &mut Rng,
) -> usize {
    let mut started = 0;
    place(feature.placement, ctx, rng, &mut |pos, rng| {
        for _ in 0..feature.tries {
            started += try_column(out, feature, ctx.ground, pos, rng) as usize;
        }
    });
    started
}

/// One try of a column plant feature: its offset, and if it might grow there, its
/// height and a placement a cell.
///
/// Returns whether it put down a column.
fn try_column(
    out: &mut Placements,
    feature: &ColumnFeature,
    ground: &impl Ground,
    [x, y, z]: [i32; 3],
    rng: &mut Rng,
) -> bool {
    let r = feature.radius;
    let (min, max) = feature.height;
    let (start, cells, step) = match feature.grows {
        Grows::Down => {
            let dx = triangle(rng, r);
            let dy = triangle(rng, 4) + 10;
            let dz = triangle(rng, r);
            let height = rng.below(max - min) + min;
            (
                [x + dx, y + dy, z + dz],
                // `placeColumn` goes from 0 to `height`, both included.
                height + 1,
                -1,
            )
        }
        Grows::Up => {
            let (sx, sz) = (x + triangle(rng, r), z + triangle(rng, r));
            if !might_stand(ground, [sx, y, sz]) {
                return false;
            }
            // From 1 to `height`, both included.
            ([sx, y, sz], rng.below(max - min) + min, 1)
        }
    };
    // The head's age (`Mth.nextInt(rand, 17, 25)`): drawn, not kept.
    rng.below(9);
    for i in 0..cells {
        let [sx, sy, sz] = start;
        let part = if i + 1 == cells {
            KelpPart::Head
        } else {
            KelpPart::Body
        };
        out.push(
            Step::SurfaceDecoration,
            Placement {
                pos: [sx, sy + step * i as i32, sz],
                block: TerrainBlock::ColumnPlant(feature.plant, part),
                condition: Condition::Column {
                    grows: feature.grows,
                    first: i == 0,
                },
            },
        );
    }
    true
}

/// Whether jungle vines can cling to a block (Minecraft's `VineBlock.isAcceptableNeighbour`:
/// a whole face for support or collision): a sturdy block ([`crate::features::sturdy`]), or
/// leaves (no support shape, but a whole collision shape).
///
/// * `block`: The block beside the vine.
pub fn vine_ground(block: TerrainBlock) -> bool {
    crate::features::sturdy(block)
        || matches!(
            block,
            TerrainBlock::Wood(_, WoodPart::Leaves) | TerrainBlock::FruitLeaves(_)
        )
}

/// Runs the jungle vines' feature in a chunk (TFC's `TFCVinesFeature`): at each position
/// its placements give, a vine that will cling to the first side it can when the chunk
/// is finished ([`Condition::Vines`]; the sides past the chunk's edge are worked out here,
/// against the terrain), and up to 13 more below it ([`Condition::VineBelow`]).
///
/// * `out`: Where the blocks go.
/// * `feature`: The feature's placements.
/// * `ctx`: The chunk and what's around it.
/// * `rng`: The feature's random numbers in this chunk.
///
/// Returns how many vines it tried.
pub fn place_jungle_vines<G: Ground>(
    out: &mut Placements,
    feature: &PlacedFeature,
    ctx: &Context<G>,
    rng: &mut Rng,
) -> usize {
    let ground = ctx.ground;
    let mut tried = 0;
    place(feature.placement, ctx, rng, &mut |pos, rng| {
        tried += 1;
        let [x, y, z] = pos;
        let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
        let outside: Directions = Direction::HORIZONTAL
            .into_iter()
            .filter(|d| {
                let [nx, ny, nz] = d.step(pos);
                (nx.div_euclid(16), nz.div_euclid(16)) != (cx, cz) && ground.solid(nx, ny, nz)
            })
            .collect();
        out.push(
            Step::SurfaceDecoration,
            Placement {
                pos,
                block: TerrainBlock::Vines(Directions::NONE),
                condition: Condition::Vines { outside },
            },
        );
        // `placeColumnBelow(.., nextInt(14))`.
        for k in 1..=rng.below(14) as i32 {
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos: [x, y - k, z],
                    block: TerrainBlock::Vines(Directions::NONE),
                    condition: Condition::VineBelow,
                },
            );
        }
    });
    tried
}

/// The side a jungle vine clings to when the chunk is finished: the first of north, east,
/// south and west (Minecraft's horizontal order) with something it can cling to beside
/// it ([`vine_ground`]), `None` if none has.
///
/// * `beside`: The block beside the cell in a direction: `None` past the chunk's edge.
/// * `outside`: The sides past the chunk's edge the feature found it could cling to.
pub fn vine_side(
    beside: impl Fn(Direction) -> Option<TerrainBlock>,
    outside: Directions,
) -> Option<Direction> {
    Direction::HORIZONTAL
        .into_iter()
        .find(|&d| match beside(d) {
            Some(block) => vine_ground(block),
            None => outside.contains(d),
        })
}

/// Whether a twisting plant might start in a cell, as far as the terrain shows: soil
/// under it (past the chunk's edge, any solid block) and a cell a feature may replace.
///
/// * `ground`: The terrain.
/// * `at`: The cell.
fn might_stand(ground: &impl Ground, [x, y, z]: [i32; 3]) -> bool {
    let under = match ground.block(x, y - 1, z) {
        Some(block) => grass_soil(block),
        None => ground.solid(x, y - 1, z),
    };
    let open = match ground.block(x, y, z) {
        Some(block) => worldgen_replaceable(block),
        None => !ground.solid(x, y, z) && !ground.water(x, y, z),
    };
    under && open
}

/// Whether a column plant's cell fits when the chunk is finished
/// ([`Condition::Column`]): TFC's checks in `placeColumn`, against what's there now.
///
/// A weeping plant's cell must be air; a twisting plant's one a feature may replace. The
/// first cell of a column needs what it grows from behind it (leaves, logs or stone above
/// a weeping plant: [`hangs_from`]; grass soil under a twisting one: [`grass_soil`]); the
/// others the body of the same plant (a head there means the column has ended).
///
/// * `grows`: Which way the plant grows.
/// * `first`: Whether it's the first cell of the column.
/// * `plant`: The plant.
/// * `here`: The block in the cell.
/// * `behind`: The block it grows from: above it for a weeping plant, under it for a
///   twisting one.
pub fn column_fits(
    grows: Grows,
    first: bool,
    plant: ColumnPlant,
    here: TerrainBlock,
    behind: TerrainBlock,
) -> bool {
    let room = match grows {
        Grows::Down => here == TerrainBlock::Air,
        Grows::Up => worldgen_replaceable(here),
    };
    let held = if first {
        match grows {
            Grows::Down => hangs_from(behind),
            Grows::Up => grass_soil(behind),
        }
    } else {
        behind == TerrainBlock::ColumnPlant(plant, KelpPart::Body)
    };
    room && held
}

/// The block a column plant's cell gets: a body becomes the head if the next cell along
/// isn't air, as TFC ends the column there.
///
/// * `block`: The placement's block.
/// * `ahead`: The next cell along the column (below a weeping plant, above a twisting
///   one), or `None` past the world's top or bottom.
pub fn column_block(block: TerrainBlock, ahead: Option<TerrainBlock>) -> TerrainBlock {
    match block {
        TerrainBlock::ColumnPlant(plant, KelpPart::Body) if ahead != Some(TerrainBlock::Air) => {
            TerrainBlock::ColumnPlant(plant, KelpPart::Head)
        }
        _ => block,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        features::apply,
        fill::{MIN_Y, TerrainChunk},
        plants::table::COLUMN_FEATURES,
        wood::Wood,
    };

    const LEAVES: TerrainBlock = TerrainBlock::Wood(Wood::Oak, WoodPart::Leaves);

    /// A chunk of grass at y 64 (dirt under it), air above.
    fn meadow() -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for x in 0..16 {
            for z in 0..16 {
                for y in 60..64 {
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::DIRT);
                }
                chunk.set(x, (64 - MIN_Y) as usize, z, TerrainBlock::GRASS);
            }
        }
        chunk
    }

    fn column(grows: Grows, plant: ColumnPlant, top: [i32; 3], cells: usize) -> Placements {
        let mut out = Placements::new(0, 0);
        let step = if grows == Grows::Down { -1 } else { 1 };
        for i in 0..cells {
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos: [top[0], top[1] + step * i as i32, top[2]],
                    block: TerrainBlock::ColumnPlant(
                        plant,
                        if i + 1 == cells {
                            KelpPart::Head
                        } else {
                            KelpPart::Body
                        },
                    ),
                    condition: Condition::Column {
                        grows,
                        first: i == 0,
                    },
                },
            );
        }
        out
    }

    fn at(chunk: &TerrainChunk, x: usize, y: i32, z: usize) -> TerrainBlock {
        chunk.get(x, (y - MIN_Y) as usize, z)
    }

    #[test]
    fn weeping_plants_hang_from_leaves_logs_and_stone_only() {
        assert!(hangs_from(LEAVES));
        assert!(hangs_from(TerrainBlock::Stone));
        assert!(hangs_from(TerrainBlock::Wood(Wood::Oak, WoodPart::Bark)));
        assert!(!hangs_from(TerrainBlock::Air));
        assert!(!hangs_from(TerrainBlock::GRASS));
    }

    #[test]
    fn a_hanging_vine_hangs_from_leaves_and_ends_with_a_head_above_the_ground() {
        let mut chunk = meadow();
        chunk.set(4, (75 - MIN_Y) as usize, 4, LEAVES);
        // 20 cells from 74 down would reach the grass at 64: it stops at 65.
        let out = column(Grows::Down, ColumnPlant::HangingVines, [4, 74, 4], 20);
        apply(&mut chunk, 0, 0, &[&out]);
        for y in 66..=74 {
            assert_eq!(
                at(&chunk, 4, y, 4),
                TerrainBlock::ColumnPlant(ColumnPlant::HangingVines, KelpPart::Body),
                "{y}"
            );
        }
        assert_eq!(
            at(&chunk, 4, 65, 4),
            TerrainBlock::ColumnPlant(ColumnPlant::HangingVines, KelpPart::Head)
        );
        assert_eq!(at(&chunk, 4, 64, 4), TerrainBlock::GRASS);
    }

    #[test]
    fn a_hanging_vine_with_nothing_above_it_isnt_placed() {
        let mut chunk = meadow();
        let out = column(Grows::Down, ColumnPlant::HangingVines, [4, 74, 4], 5);
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), 0);
    }

    #[test]
    fn a_tree_fern_grows_up_from_soil_to_its_head() {
        let mut chunk = meadow();
        let out = column(Grows::Up, ColumnPlant::TreeFern, [3, 65, 3], 4);
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), 4);
        for y in 65..68 {
            assert_eq!(
                at(&chunk, 3, y, 3),
                TerrainBlock::ColumnPlant(ColumnPlant::TreeFern, KelpPart::Body)
            );
        }
        assert_eq!(
            at(&chunk, 3, 68, 3),
            TerrainBlock::ColumnPlant(ColumnPlant::TreeFern, KelpPart::Head)
        );
    }

    #[test]
    fn a_twisting_plant_stops_with_its_head_under_a_block() {
        let mut chunk = meadow();
        chunk.set(3, (67 - MIN_Y) as usize, 3, LEAVES);
        let out = column(Grows::Up, ColumnPlant::Arundo, [3, 65, 3], 6);
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), 2);
        assert_eq!(
            at(&chunk, 3, 66, 3),
            TerrainBlock::ColumnPlant(ColumnPlant::Arundo, KelpPart::Head)
        );
        assert_eq!(at(&chunk, 3, 67, 3), LEAVES);
    }

    #[test]
    fn a_twisting_plant_needs_soil_under_it() {
        let mut chunk = meadow();
        // Starting in the air, a block over the grass.
        let out = column(Grows::Up, ColumnPlant::Cycad, [3, 66, 3], 3);
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), 0);
    }

    #[test]
    fn a_jungle_vine_takes_the_first_side_it_can_cling_to_and_hangs_below() {
        let mut chunk = meadow();
        // A trunk to the west and leaves to the south of (5, 80, 5).
        for y in 70..=80 {
            chunk.set(
                4,
                (y - MIN_Y) as usize,
                5,
                TerrainBlock::Wood(Wood::Oak, WoodPart::Bark),
            );
        }
        chunk.set(5, (80 - MIN_Y) as usize, 6, LEAVES);
        let mut out = Placements::new(0, 0);
        let vine = |condition| Placement {
            pos: [5, 80, 5],
            block: TerrainBlock::Vines(Directions::NONE),
            condition,
        };
        out.push(
            Step::SurfaceDecoration,
            vine(Condition::Vines {
                outside: Directions::NONE,
            }),
        );
        for k in 1..=20 {
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos: [5, 80 - k, 5],
                    ..vine(Condition::VineBelow)
                },
            );
        }
        apply(&mut chunk, 0, 0, &[&out]);
        // South comes before west: the leaves.
        let south = TerrainBlock::Vines(Directions::only(Direction::South));
        assert_eq!(at(&chunk, 5, 80, 5), south);
        // Every cell below takes the same side, down to the grass.
        assert_eq!(at(&chunk, 5, 65, 5), south);
        assert_eq!(at(&chunk, 5, 64, 5), TerrainBlock::GRASS);
    }

    #[test]
    fn a_jungle_vine_with_nothing_beside_it_isnt_placed() {
        assert_eq!(
            vine_side(|_| Some(TerrainBlock::Air), Directions::NONE),
            None
        );
        assert_eq!(
            vine_side(|_| None, Directions::only(Direction::West)),
            Some(Direction::West)
        );
        assert!(!vine_ground(TerrainBlock::Air));
        assert!(vine_ground(LEAVES));
    }

    #[test]
    fn the_column_features_are_tfcs_land_plants_in_order() {
        let names: Vec<&str> = COLUMN_FEATURES.iter().map(|f| f.name).collect();
        assert_eq!(
            names,
            [
                "hanging_vines",
                "hanging_vines_cave",
                "spanish_moss",
                "liana",
                "tree_fern",
                "arundo",
                "flame_vine",
                "cycad",
                "arundo_forest"
            ]
        );
        let hanging = COLUMN_FEATURES[0];
        assert_eq!(
            (hanging.grows, hanging.tries, hanging.radius, hanging.height),
            (Grows::Down, 90, 10, (14, 21))
        );
        assert_eq!(COLUMN_FEATURES[4].grows, Grows::Up);
    }
}
