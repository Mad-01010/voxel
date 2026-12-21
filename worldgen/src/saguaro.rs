//! The saguaro: TFC's `plant/saguaro_patch` in its `land_plants`, a `random_patch` of
//! three tries of the `tfc:branching_cactus` feature (`BranchingCactusFeature`, which
//! calls `GrowingBranchingCactusBlock.growRecursively` with a height of 8).
//!
//! Each try lands on its column's surface (`heightmap` after the patch's offset), in a
//! cell a feature may replace, over a block a saguaro can stand on ([`saguaro_survives`]:
//! TFC's `would_survive` filter). There it grows ([`grow_saguaro`]): a stem of up to 8
//! blocks with a fruit on top; past its third block, each block but the top has a 6 in
//! 10 chance of an arm, in a random direction not used yet, if there's room: a block out
//! joining the stem, a second turning up, and an arm 3 blocks tall above that, with its
//! own fruit. A cell is grown into only if it's air and no stem touches it but the one it
//! grows from (`canGrowInto`).
//!
//! The stems are TFC's `saguaro_plant` (`BranchingCactusBlock`) and, where an arm turns
//! up, its growing `saguaro`; both look the same, joined to the sides that say so
//! ([`TerrainBlock::Saguaro`]). The fruit is `saguaro_fruit`.
//!
//! TFC's bug, kept: `growRecursively` tests the ground under a stem with its own state
//! (`testDown(state)`, which a saguaro always passes), so only the `would_survive`
//! filter checks the ground, and an arm never does.
//!
//! Departures: the saguaro is grown against the terrain ([`Ground`]) when the chunk's
//! features are worked out, not against the trees, plants or other saguaros; when the
//! chunk is finished each block goes in only if its cell is still free
//! ([`Condition::Saguaro`]).
//!
//! Must not depend on the engine.

use crate::{
    direction::{Direction, Directions},
    features::{Condition, Ground, Placement, Placements, Step, dry, worldgen_replaceable},
    fill::TerrainBlock,
    land_plants::PlacedFeature,
    placement::{Context, place},
    rng::Rng,
};

/// The saguaro's stem's height (`growRecursively(.., 8)`).
pub const SAGUARO_HEIGHT: i32 = 8;
/// An arm's height above where it turns up.
pub const ARM_HEIGHT: i32 = 3;
/// The chance a stem block past the third grows an arm.
const ARM_CHANCE: f64 = 0.6;

/// What the growth puts in a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grown {
    /// A stem, joined to these sides.
    Stem(Directions),
    /// A fruit.
    Fruit,
}

/// A saguaro growing: the terrain, and the blocks it has put in so far, in order.
struct Cactus<'a, G: Ground> {
    ground: &'a G,
    blocks: Vec<([i32; 3], Grown)>,
}

impl<G: Ground> Cactus<'_, G> {
    /// What the growth has put in a cell, if anything.
    fn grown(&self, pos: [i32; 3]) -> Option<Grown> {
        self.blocks.iter().find(|(p, _)| *p == pos).map(|&(_, g)| g)
    }

    /// Puts a block in a cell, over what was grown there before.
    fn set(&mut self, pos: [i32; 3], grown: Grown) {
        match self.blocks.iter_mut().find(|(p, _)| *p == pos) {
            Some(slot) => slot.1 = grown,
            None => self.blocks.push((pos, grown)),
        }
    }

    /// Whether a cell holds a stem (`testHorizontal`: a `BranchingCactusBlock`).
    fn stem(&self, pos: [i32; 3]) -> bool {
        matches!(self.grown(pos), Some(Grown::Stem(_)))
    }

    /// Whether a cell is air.
    fn air(&self, [x, y, z]: [i32; 3]) -> bool {
        if self.grown([x, y, z]).is_some() {
            return false;
        }
        match self.ground.block(x, y, z) {
            Some(block) => block == TerrainBlock::Air,
            None => !self.ground.solid(x, y, z) && !self.ground.water(x, y, z),
        }
    }

    /// TFC's `canGrowInto`: the cell is air, and no stem touches it but on the side it's
    /// grown into from (against `direction`).
    fn can_grow_into(&self, pos: [i32; 3], direction: Direction) -> bool {
        self.air(pos)
            && Direction::ALL
                .into_iter()
                .filter(|&d| d != direction.opposite())
                .all(|d| !self.stem(d.step(pos)))
    }

    /// TFC's `tryFruit`: a fruit, if the cell can be replaced (air, water or a plant a
    /// feature may replace).
    fn try_fruit(&mut self, pos: [i32; 3]) {
        let [x, y, z] = pos;
        let free = self.grown(pos).is_none()
            && match self.ground.block(x, y, z) {
                Some(block) => block.is_water() || worldgen_replaceable(block),
                None => !self.ground.solid(x, y, z),
            };
        if free {
            self.set(pos, Grown::Fruit);
        }
    }

    /// TFC's `growRecursively`: a stem `height` tall from `pos` up, with arms if
    /// `branches` (see the module docs).
    ///
    /// Returns whether it grew at all.
    fn grow(&mut self, pos: [i32; 3], branches: bool, height: i32, rng: &mut Rng) -> bool {
        let up = Direction::Up;
        if !self.can_grow_into(pos, up) || !self.can_grow_into(up.step(pos), up) {
            return false;
        }
        let along = Directions::only(Direction::Down).with(up, true);
        let mut used = Directions::NONE;
        for i in 0..height {
            let [x, y, z] = pos;
            let cell = [x, y + i, z];
            if i == height - 1 {
                self.try_fruit(up.step(cell));
            }
            if !self.can_grow_into(cell, up) {
                return true;
            }
            self.set(cell, Grown::Stem(along));
            // `nextFloat()` is drawn only past the third block, as Java's `&&` runs.
            if branches && i > 2 && rng.next_f64() < ARM_CHANCE && i < height - 1 {
                let dir = Direction::HORIZONTAL[rng.below(4) as usize];
                if used.contains(dir) {
                    continue;
                }
                let out = dir.step(cell);
                let turn = dir.step(out);
                let top = up.step(turn);
                if self.can_grow_into(out, dir)
                    && self.can_grow_into(turn, dir)
                    && self.can_grow_into(top, up)
                {
                    used = used.with(dir, true);
                    let back = dir.opposite();
                    self.set(out, Grown::Stem(Directions::only(dir).with(back, true)));
                    self.set(turn, Grown::Stem(Directions::only(back).with(up, true)));
                    self.grow(top, false, ARM_HEIGHT, rng);
                    // Back to the stem, to join it to the arm.
                    self.set(cell, Grown::Stem(along.with(dir, true)));
                }
            }
        }
        true
    }
}

/// Grows a saguaro from a cell (TFC's `growRecursively(level, pos, saguaro, 8)`, with
/// branches), against the terrain.
///
/// * `ground`: The terrain.
/// * `origin`: The stem's bottom cell.
/// * `rng`: Random numbers.
///
/// Returns its blocks, in the order TFC sets them (a cell set again keeps its first
/// place), or none if it couldn't start.
pub fn grow_saguaro(
    ground: &impl Ground,
    origin: [i32; 3],
    rng: &mut Rng,
) -> Vec<([i32; 3], TerrainBlock)> {
    let mut cactus = Cactus {
        ground,
        blocks: Vec::new(),
    };
    cactus.grow(origin, true, SAGUARO_HEIGHT, rng);
    cactus
        .blocks
        .into_iter()
        .map(|(pos, grown)| {
            let block = match grown {
                Grown::Stem(joins) => TerrainBlock::Saguaro(joins),
                Grown::Fruit => TerrainBlock::SaguaroFruit,
            };
            (pos, block)
        })
        .collect()
}

/// Whether a new saguaro could stand in a cell (its `canSurvive`, for TFC's
/// `would_survive` filter): with no stem beside it, the block under it must be one a
/// desert plant grows on ([`dry`]: TFC's `dry_plant_plantable_on`). Past the chunk's
/// edge, any solid block.
///
/// * `ground`: The terrain.
/// * `at`: The cell.
pub fn saguaro_survives(ground: &impl Ground, [x, y, z]: [i32; 3]) -> bool {
    match ground.block(x, y - 1, z) {
        Some(block) => dry(block),
        None => ground.solid(x, y - 1, z),
    }
}

/// Whether a saguaro's block can go in a cell when the chunk is finished
/// ([`Condition::Saguaro`]): a stem into air, its fruit into air or a plant a feature may
/// replace.
///
/// * `block`: The saguaro's block.
/// * `here`: What's in the cell.
pub fn saguaro_fits(block: TerrainBlock, here: TerrainBlock) -> bool {
    match block {
        TerrainBlock::SaguaroFruit => worldgen_replaceable(here),
        _ => here == TerrainBlock::Air,
    }
}

/// Runs the saguaro's patch in a chunk: at each position its placements give that a
/// saguaro could stand in ([`saguaro_survives`]), a saguaro ([`grow_saguaro`]), a
/// placement a block.
///
/// * `out`: Where the blocks go.
/// * `feature`: The patch's placements.
/// * `ctx`: The chunk and what's around it.
/// * `rng`: The feature's random numbers in this chunk.
///
/// Returns how many saguaros it grew.
pub fn place_saguaros<G: Ground>(
    out: &mut Placements,
    feature: &PlacedFeature,
    ctx: &Context<G>,
    rng: &mut Rng,
) -> usize {
    let mut grown = 0;
    place(feature.placement, ctx, rng, &mut |pos, rng| {
        if !saguaro_survives(ctx.ground, pos) {
            return;
        }
        let blocks = grow_saguaro(ctx.ground, pos, rng);
        grown += usize::from(!blocks.is_empty());
        for (pos, block) in blocks {
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos,
                    block,
                    condition: Condition::Saguaro,
                },
            );
        }
    });
    grown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fill::SEA_LEVEL_Y, fluid::Fluid, rock::Rock};

    /// Flat sand at y 70, air above.
    struct Desert;

    impl Ground for Desert {
        fn height(&self, _: i32, _: i32) -> i32 {
            70
        }
        fn solid(&self, _: i32, y: i32, _: i32) -> bool {
            y <= 70
        }
        fn fluid(&self, _: i32, _: i32, _: i32) -> Option<Fluid> {
            None
        }
        fn block(&self, _: i32, y: i32, _: i32) -> Option<TerrainBlock> {
            Some(if y <= 70 {
                TerrainBlock::Sand
            } else {
                TerrainBlock::Air
            })
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Granite
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            SEA_LEVEL_Y as f64
        }
    }

    fn stems(blocks: &[([i32; 3], TerrainBlock)]) -> usize {
        blocks
            .iter()
            .filter(|(_, b)| matches!(b, TerrainBlock::Saguaro(_)))
            .count()
    }

    #[test]
    fn a_saguaro_is_a_stem_of_eight_with_a_fruit_on_top() {
        for seed in 0..20 {
            let blocks = grow_saguaro(&Desert, [0, 71, 0], &mut Rng::new(seed));
            for y in 71..79 {
                assert!(
                    matches!(
                        blocks.iter().find(|(p, _)| *p == [0, y, 0]),
                        Some((_, TerrainBlock::Saguaro(j))) if j.contains(Direction::Down) && j.contains(Direction::Up)
                    ),
                    "seed {seed}, y {y}"
                );
            }
            assert!(blocks.contains(&([0, 79, 0], TerrainBlock::SaguaroFruit)));
            // Each arm is 5 stems and a fruit.
            assert_eq!((stems(&blocks) - 8) % 5, 0, "seed {seed}");
        }
    }

    #[test]
    fn arms_join_the_stem_and_turn_up_with_a_fruit() {
        let blocks = (0..50)
            .map(|seed| grow_saguaro(&Desert, [0, 71, 0], &mut Rng::new(seed)))
            .find(|b| stems(b) > 8)
            .expect("some saguaro grows an arm");
        let (dir, at) = Direction::HORIZONTAL
            .into_iter()
            .find_map(|d| {
                blocks.iter().find_map(|&(p, b)| match b {
                    TerrainBlock::Saguaro(j) if p[0] == 0 && p[2] == 0 && j.contains(d) => {
                        Some((d, p))
                    }
                    _ => None,
                })
            })
            .expect("the stem joins its arm");
        assert!(at[1] >= 71 + 3, "arms start past the third block");
        let out = dir.step(at);
        let turn = dir.step(out);
        let find = |p: [i32; 3]| blocks.iter().find(|(q, _)| *q == p).map(|&(_, b)| b);
        assert_eq!(
            find(out),
            Some(TerrainBlock::Saguaro(
                Directions::only(dir).with(dir.opposite(), true)
            ))
        );
        assert_eq!(
            find(turn),
            Some(TerrainBlock::Saguaro(
                Directions::only(dir.opposite()).with(Direction::Up, true)
            ))
        );
        let [tx, ty, tz] = turn;
        assert_eq!(
            find([tx, ty + ARM_HEIGHT + 1, tz]),
            Some(TerrainBlock::SaguaroFruit)
        );
    }

    #[test]
    fn a_saguaro_needs_room_to_start_and_desert_ground_to_stand_on() {
        assert!(grow_saguaro(&Desert, [0, 70, 0], &mut Rng::new(1)).is_empty());
        assert!(saguaro_survives(&Desert, [0, 71, 0]));
        assert!(!saguaro_survives(&Desert, [0, 75, 0]));
    }

    #[test]
    fn a_stem_goes_only_into_air_and_its_fruit_over_small_plants() {
        let stem = TerrainBlock::Saguaro(Directions::NONE);
        assert!(saguaro_fits(stem, TerrainBlock::Air));
        assert!(!saguaro_fits(stem, TerrainBlock::Sand));
        assert!(saguaro_fits(TerrainBlock::SaguaroFruit, TerrainBlock::Air));
    }
}
