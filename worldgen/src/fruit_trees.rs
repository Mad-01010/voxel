//! Wild fruit trees and bananas: TFC's `fruit_trees` features, the last of its
//! `land_plants`.
//!
//! - The **banana** (`BananaFeature`): on soil at the world surface (TFC's
//!   `bush_plantable_on`), a stack of `banana_plant` blocks: stage 0, 1 or 2 blocks of it
//!   (`nextInt(2, 3) - 1`), then stage 1 the same, then one of stage 2 (the leafy top).
//!   TFC puts them in over whatever is there, unchecked, so they are here too
//!   ([`Condition::Always`]).
//! - The eight **fruit trees** (`FruitTreeFeature`): on soil at the world surface, with
//!   the 10 blocks above it free (`isWorldgenReplaceable`), one growing branch
//!   (`GrowingFruitTreeBranchBlock`, `natural`, with 2 to 4 `saplings`) whose growth
//!   counter is set 300 days on. Its first tick grows the whole tree at once: each cycle
//!   of growth places the next growing branch, which grows at once with one cycle fewer
//!   (60 cycles, far more than a tree needs). See [`grow_fruit_tree`] for the rules.
//!
//! Every one checks the climate first, at the chunk's corner and the bottom of the world
//! (as the berry bushes do: see [`crate::berries`]), then its column, then a one in 50
//! chance. The plant starts at the height of the world surface at the chunk's corner
//! column, not its own: `heightmap` comes before `in_square`, which moves x and z but
//! keeps y (TFC's quirk, kept: on uneven ground most plants don't find soil there).
//!
//! Leaves and the banana are drawn by their lifecycle, which goes by the month (the
//! engine's `blocks::plants::fruit_lifecycle`), so it isn't kept.
//!
//! Departures:
//!
//! - Each feature has its own random numbers ([`fruit_rng`]), run after the berry bushes.
//!   TFC grows a tree with the level's random numbers when the chunk is next ticked; here
//!   the same ones as its feature.
//! - A tree is grown against the terrain ([`Ground`]) when the chunk's features are
//!   worked out, so trees, boulders and plants aren't seen (in TFC they block a branch).
//!   Each block is checked again when it goes in ([`Condition::FruitTree`]): one that's
//!   in the way of something keeps its place, and the tree grows round the gap. Past the
//!   chunk's edge only the terrain's shape is known.
//! - The world surface is the terrain's, not the trees' tops.
//!
//! Must not depend on the engine.

use std::collections::HashMap;

use crate::{
    direction::{Direction, Directions},
    features::{Condition, Ground, Placement, Placements, Step, soil, worldgen_replaceable},
    fill::{MIN_Y, TerrainBlock, WORLD_HEIGHT},
    plants::PlantClimate,
    rng::Rng,
    surface::ChunkClimate,
    trees::forest::{ForestType, temperature_at},
};

pub use crate::plants::table::{BANANA_PATCH, FruitTree};

/// Where and how often a fruit tree (or the banana) grows: TFC's placed feature for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FruitPatch {
    /// One chunk in this many that pass the climate tries it.
    pub rarity: u32,
    /// The climate at the chunk's corner (at the bottom of the world).
    pub climate: PlantClimate,
    /// The forest density at the chunk, 0 (none) to 4 (thickest): inclusive bounds.
    pub forest: (u8, u8),
}

/// The highest stage a banana plant has: its leafy top.
pub const BANANA_TOP: u8 = 2;

/// How many cycles of growth a fruit tree's first tick gives it: its counter, 300 days,
/// over TFC's `fruitBranchGrowthTicks`, 5 days.
pub const GROWTH_CYCLES: u32 = 300 / 5;

/// How many blocks above a fruit tree's spot must be free (`FruitTreeFeature`).
pub const FREE_ABOVE: i32 = 10;

/// Salt for the fruit trees' random numbers.
const FRUIT_SALT: u64 = 0x6672_7569_7421_2121; // "fruit!!!"

/// A chunk's random numbers for its fruit trees and bananas.
///
/// * `seed`: The world seed.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
pub fn fruit_rng(seed: u64, chunk_x: i32, chunk_z: i32) -> Rng {
    Rng::from_parts(&[
        seed,
        FRUIT_SALT,
        chunk_x as u32 as u64,
        chunk_z as u32 as u64,
    ])
}

/// Whether a fruit tree's block (a branch or leaves) can go in a cell when the chunk's
/// features are applied: one a feature can replace, with no water in it.
///
/// * `cell`, `fluid`: The block in the cell, and any water there.
pub fn fruit_tree_fits(cell: TerrainBlock, fluid: Option<crate::fluid::Fluid>) -> bool {
    worldgen_replaceable(cell) && fluid.is_none()
}

/// A banana plant (`BananaFeature`), from its bottom block up: stage 0 for 1 or 2 blocks,
/// stage 1 the same, then one block of stage 2.
///
/// * `rng`: The random numbers.
///
/// Returns each block's stage, bottom up.
pub fn banana_stages(rng: &mut Rng) -> Vec<u8> {
    let mut stages = vec![];
    for stage in 0..=BANANA_TOP {
        // `Mth.nextInt(random, 2, 3)`: 2 or 3.
        let height = 2 + rng.below(2);
        for _ in 1..height {
            stages.push(stage);
            if stage == BANANA_TOP {
                return stages;
            }
        }
    }
    stages
}

/// One block of a fruit tree as it grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grown {
    /// A branch: a body (`FruitTreeBranchBlock`, done growing) or a growing branch
    /// (`GrowingFruitTreeBranchBlock`), with its stage (how far from the trunk).
    Branch { growing: bool, stage: u8 },
    /// Leaves.
    Leaves,
}

/// A fruit tree growing against the terrain: its blocks so far.
struct Tree<'a, G: Ground> {
    ground: &'a G,
    blocks: HashMap<[i32; 3], Grown>,
    /// The blocks in the order they were first put in.
    order: Vec<[i32; 3]>,
    saplings: u8,
}

impl<G: Ground> Tree<'_, G> {
    fn set(&mut self, pos: [i32; 3], block: Grown) {
        if self.blocks.insert(pos, block).is_none() {
            self.order.push(pos);
        }
    }

    /// Whether the terrain's cell is air (TFC's `isAir`; at features time the terrain
    /// has no plants, so open and dry).
    fn terrain_air(&self, [x, y, z]: [i32; 3]) -> bool {
        match self.ground.block(x, y, z) {
            Some(block) => block == TerrainBlock::Air,
            None => !self.ground.solid(x, y, z) && !self.ground.water(x, y, z),
        }
    }

    /// TFC's `canGrowInto`: air, or fruit tree leaves.
    fn can_grow_into(&self, pos: [i32; 3]) -> bool {
        match self.blocks.get(&pos) {
            Some(Grown::Leaves) => true,
            Some(Grown::Branch { .. }) => false,
            None => self.terrain_air(pos),
        }
    }

    /// `level.isEmptyBlock`: air only.
    fn empty(&self, pos: [i32; 3]) -> bool {
        !self.blocks.contains_key(&pos) && self.terrain_air(pos)
    }

    /// TFC's `allNeighborsEmpty`: the four cells beside `pos` (but one) can be grown into.
    fn all_neighbours_empty(&self, pos: [i32; 3], excluding: Option<Direction>) -> bool {
        Direction::HORIZONTAL
            .into_iter()
            .filter(|&d| Some(d) != excluding)
            .all(|d| self.can_grow_into(d.step(pos)))
    }

    /// Whether the block below a cell is soil (TFC's `bush_plantable_on`). Past the
    /// chunk's edge, any solid ground counts.
    fn soil_below(&self, [x, y, z]: [i32; 3]) -> bool {
        if self.blocks.contains_key(&[x, y - 1, z]) {
            return false;
        }
        match self.ground.block(x, y - 1, z) {
            Some(block) => soil(block),
            None => self.ground.solid(x, y - 1, z) && !self.ground.water(x, y - 1, z),
        }
    }

    fn is_body(&self, pos: [i32; 3]) -> bool {
        matches!(
            self.blocks.get(&pos),
            Some(Grown::Branch { growing: false, .. })
        )
    }

    /// TFC's `couldBranchInDirection`: the cell beside `from` and the one under it can be
    /// grown into, and the cell's other neighbours too.
    fn could_branch(&self, from: [i32; 3], dir: Direction) -> bool {
        let side = dir.step(from);
        self.can_grow_into(side)
            && self.can_grow_into(Direction::Down.step(side))
            && self.all_neighbours_empty(side, Some(dir.opposite()))
    }

    /// TFC's `addLeaves`: leaves in the empty cells beside and above `centre`, unless the
    /// cell two below it is something other than air, leaves or a branch.
    fn add_leaves(&mut self, [x, y, z]: [i32; 3]) {
        let two_down = [x, y - 2, z];
        if !(self.blocks.contains_key(&two_down) || self.terrain_air(two_down)) {
            return;
        }
        // `NOT_DOWN`: west, east, south, north, up.
        for d in [
            Direction::West,
            Direction::East,
            Direction::South,
            Direction::North,
            Direction::Up,
        ] {
            let at = d.step([x, y, z]);
            if self.empty(at) {
                self.set(at, Grown::Leaves);
            }
        }
    }

    /// TFC's `placeBody`.
    fn place_body(&mut self, pos: [i32; 3], stage: u8) {
        self.set(
            pos,
            Grown::Branch {
                growing: false,
                stage,
            },
        );
        self.add_leaves(pos);
    }

    /// TFC's `placeGrownFlower`: a growing branch, which then grows at once.
    fn place_grown_flower(&mut self, pos: [i32; 3], stage: u8, cycles: u32, rng: &mut Rng) {
        self.set(
            pos,
            Grown::Branch {
                growing: true,
                stage,
            },
        );
        self.add_leaves(pos);
        // Its counter is `cycles * 5` days, one cycle each 5 days.
        if cycles >= 1 {
            self.grow(pos, stage, cycles, rng);
        }
    }

    /// TFC's `GrowingFruitTreeBranchBlock.grow`, for the growing branch at `pos`.
    fn grow(&mut self, pos: [i32; 3], stage: u8, cycles: u32, rng: &mut Rng) {
        let cycles_left = cycles - 1;
        let above = Direction::Up.step(pos);
        let in_world = above[1] - MIN_Y < WORLD_HEIGHT as i32 - 1;
        if !(self.can_grow_into(above) && in_world) {
            return;
        }
        if stage >= 3 {
            self.place_body(pos, stage);
            return;
        }
        let below = Direction::Down.step(pos);
        let will_grow_upward = if self.soil_below(pos) {
            true
        } else if self.is_body(below) {
            // How many bodies are stacked below: grow up unless 2 or more.
            let mut j = 1;
            for _ in 0..4 {
                if !self.is_body([pos[0], pos[1] - (j + 1), pos[2]]) {
                    break;
                }
                j += 1;
            }
            j < 2
        } else {
            self.can_grow_into(below)
        };
        if will_grow_upward
            && self.all_neighbours_empty(above, None)
            && self.can_grow_into(Direction::Up.step(above))
        {
            self.place_body(pos, stage);
            self.place_grown_flower(above, stage, cycles_left, rng);
        } else if stage < 2 {
            let mut branches = self.saplings.saturating_sub(stage);
            let mut directions = Direction::HORIZONTAL.to_vec();
            while branches > 0 {
                let test = Direction::HORIZONTAL[rng.below(4) as usize];
                let Some(i) = directions.iter().position(|&d| d == test) else {
                    continue;
                };
                if self.could_branch(pos, test) {
                    let side = test.step(pos);
                    // TFC means to branch two blocks out (a body, then the growing
                    // branch), but `couldBranchInDirection` starts again from `pos`, so
                    // it checks the same cell, and the body goes in at `pos` itself:
                    // kept, so a "double branch" is the single one with `pos` made a
                    // body (and given its leaves) first.
                    if rng.below(2) == 1 && self.could_branch(pos, test) {
                        self.place_body(pos, stage);
                    }
                    self.place_grown_flower(side, stage + 1, cycles_left, rng);
                }
                directions.remove(i);
                branches -= 1;
            }
            self.place_body(pos, stage);
        }
    }

    /// A branch's joins (TFC's `PipePlantBlock` connections): down to a branch or soil,
    /// up and sideways to a branch.
    fn joins(&self, pos: [i32; 3]) -> Directions {
        let branch = |p: [i32; 3]| matches!(self.blocks.get(&p), Some(Grown::Branch { .. }));
        let mut joins = Directions::NONE;
        for d in Direction::ALL {
            let next = d.step(pos);
            let on = branch(next) || (d == Direction::Down && self.soil_below(pos));
            joins = joins.with(d, on);
        }
        joins
    }
}

/// Grows a fruit tree from its spot (TFC's `FruitTreeFeature` and the first tick of its
/// growing branch), against the terrain.
///
/// The growing branch grows up from the ground: a branch with 2 or more bodies under it
/// (or that can't go up) branches out instead, if it's at stage 0 or 1, in `saplings -
/// stage` of the four directions picked at random, each a growing branch of the next
/// stage one block out, which grows on in turn (TFC's "double branch", two out, never
/// happens: see the code). A branch needs the cells round it free to grow into. Every branch puts leaves
/// in the free cells beside and above it, once it's off the ground (2 or more up).
///
/// * `ground`: The terrain round the tree.
/// * `origin`: The tree's spot: the world surface at its column, `[x, y, z]`.
/// * `rng`: The random numbers.
///
/// Returns its blocks, in the order they were put in, each a branch (with its joins) or
/// leaves; or `None` if the spot doesn't suit a tree (not on soil, or something in the
/// 10 blocks above).
pub fn grow_fruit_tree(
    ground: &impl Ground,
    tree: FruitTree,
    origin: [i32; 3],
    rng: &mut Rng,
) -> Option<Vec<([i32; 3], TerrainBlock)>> {
    let [x, y, z] = origin;
    let free = |y: i32| match ground.block(x, y, z) {
        Some(block) => worldgen_replaceable(block),
        None => !ground.solid(x, y, z) && !ground.water(x, y, z),
    };
    let on_soil = match ground.block(x, y - 1, z) {
        Some(block) => soil(block),
        None => ground.solid(x, y - 1, z),
    };
    if !on_soil || !(y..y + FREE_ABOVE).all(free) {
        return None;
    }
    // `Mth.nextInt(random, 2, 4)`.
    let saplings = 2 + rng.below(3) as u8;
    let mut grown = Tree {
        ground,
        blocks: HashMap::new(),
        order: vec![],
        saplings,
    };
    grown.set(
        origin,
        Grown::Branch {
            growing: true,
            stage: 0,
        },
    );
    grown.grow(origin, 0, GROWTH_CYCLES, rng);
    Some(
        grown
            .order
            .iter()
            .map(|&pos| {
                let block = match grown.blocks[&pos] {
                    Grown::Branch { .. } => TerrainBlock::FruitBranch(tree, grown.joins(pos)),
                    Grown::Leaves => TerrainBlock::FruitLeaves(tree),
                };
                (pos, block)
            })
            .collect(),
    )
}

/// Whether a chunk's climate and forest suit a patch (TFC's `tfc:climate`, read at the
/// chunk's corner and the bottom of the world).
fn suits(patch: &FruitPatch, density: u8, climate: &ChunkClimate, (x0, z0): (i32, i32)) -> bool {
    let column = climate.at(x0, z0);
    (patch.forest.0..=patch.forest.1).contains(&density)
        && patch.climate.fits(
            temperature_at(MIN_Y, column.temperature),
            column.average_groundwater(),
            column.rain_variance,
        )
}

/// A chunk's bananas and fruit trees: each of TFC's `fruit_trees` features in its order
/// (the banana first). For each: if the climate at the chunk's corner and its forest
/// density suit it, a random column, then a one in `rarity` chance; then the plant there,
/// at the height of the world surface at the chunk's corner column
/// ([`Ground::world_surface`]: `heightmap` comes before `in_square`, which keeps its y).
///
/// * `out`: Where the blocks go.
/// * `ground`: The terrain round the chunk.
/// * `chunk`: Its position, in chunks.
/// * `forest`: Its forest type.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers for fruit trees ([`fruit_rng`]).
///
/// Returns how many blocks it placed.
pub fn place_fruit_trees(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    forest: ForestType,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let (x0, z0) = (16 * chunk_x, 16 * chunk_z);
    let density = forest.stats().density;
    let mut placed = 0;
    let spot = |patch: &FruitPatch, rng: &mut Rng| {
        if !suits(patch, density, climate, (x0, z0)) {
            return None;
        }
        let (x, z) = (x0 + rng.below(16) as i32, z0 + rng.below(16) as i32);
        // `heightmap` before `in_square`: the corner column's height (TFC's quirk).
        (rng.below(patch.rarity) == 0).then(|| [x, ground.world_surface(x0, z0), z])
    };
    if let Some([x, y, z]) = spot(&BANANA_PATCH, rng) {
        let on_soil = match ground.block(x, y - 1, z) {
            Some(block) => soil(block),
            None => ground.solid(x, y - 1, z),
        };
        if on_soil {
            for (i, stage) in banana_stages(rng).into_iter().enumerate() {
                out.push(
                    Step::SurfaceDecoration,
                    Placement {
                        pos: [x, y + i as i32, z],
                        block: TerrainBlock::Banana(stage),
                        condition: Condition::Always,
                    },
                );
                placed += 1;
            }
        }
    }
    for tree in FruitTree::ALL {
        let Some(origin) = spot(&tree.patch(), rng) else {
            continue;
        };
        let Some(blocks) = grow_fruit_tree(ground, tree, origin, rng) else {
            continue;
        };
        placed += blocks.len();
        for (pos, block) in blocks {
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos,
                    block,
                    condition: Condition::FruitTree,
                },
            );
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        features::apply, fill::TerrainChunk, fluid::Fluid, rock::Rock, surface::ColumnClimate,
    };
    use std::collections::HashSet;

    /// The ground's top, everywhere: grass at y 63 (TFC).
    const TOP: i32 = 63;

    fn cell(y: i32) -> usize {
        (y - MIN_Y) as usize
    }

    /// Flat grass at y 63, everywhere.
    fn meadow() -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                for y in TOP - 4..TOP {
                    chunk.set(x, cell(y), z, TerrainBlock::DIRT);
                }
                chunk.set(x, cell(TOP), z, TerrainBlock::GRASS);
                chunk.set_height(x, z, TOP);
            }
        }
        chunk
    }

    /// The ground the features see: chunk `(0, 0)` block by block, flat grass at y 63
    /// everywhere else.
    struct Field<'a>(&'a TerrainChunk);

    impl Ground for Field<'_> {
        fn height(&self, _: i32, _: i32) -> i32 {
            TOP
        }
        fn solid(&self, x: i32, y: i32, z: i32) -> bool {
            match self.block(x, y, z) {
                Some(b) => !matches!(b, TerrainBlock::Air | TerrainBlock::Water(_)),
                None => y <= TOP,
            }
        }
        fn fluid(&self, x: i32, y: i32, z: i32) -> Option<Fluid> {
            match self.block(x, y, z) {
                Some(TerrainBlock::Water(fluid)) => Some(fluid),
                _ => None,
            }
        }
        fn block(&self, x: i32, y: i32, z: i32) -> Option<TerrainBlock> {
            ((0..16).contains(&x) && (0..16).contains(&z))
                .then(|| self.0.get(x as usize, cell(y), z as usize))
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Granite
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            64.0
        }
    }

    fn grow(chunk: &TerrainChunk, seed: u64) -> Vec<([i32; 3], TerrainBlock)> {
        grow_fruit_tree(
            &Field(chunk),
            FruitTree::Cherry,
            [8, TOP + 1, 8],
            &mut Rng::new(seed),
        )
        .expect("open meadow suits a tree")
    }

    #[test]
    fn a_banana_is_one_or_two_blocks_of_each_trunk_stage_then_its_top() {
        for seed in 0..50 {
            let stages = banana_stages(&mut Rng::new(seed));
            assert_eq!(stages.last(), Some(&BANANA_TOP), "{stages:?}");
            for stage in [0, 1] {
                let n = stages.iter().filter(|&&s| s == stage).count();
                assert!((1..=2).contains(&n), "{stages:?}");
            }
            assert!(stages.windows(2).all(|w| w[0] <= w[1]), "{stages:?}");
            assert_eq!(stages.iter().filter(|&&s| s == BANANA_TOP).count(), 1);
        }
    }

    #[test]
    fn a_fruit_tree_grows_a_trunk_branches_and_leaves_off_the_ground() {
        let chunk = meadow();
        for seed in 0..30 {
            let blocks = grow(&chunk, seed);
            let at: HashMap<[i32; 3], TerrainBlock> = blocks.iter().copied().collect();
            assert_eq!(at.len(), blocks.len(), "each cell once");
            // A trunk of at least three branches, its foot joined to the soil.
            for y in TOP + 1..=TOP + 3 {
                assert!(
                    matches!(at.get(&[8, y, 8]), Some(TerrainBlock::FruitBranch(..))),
                    "{seed} {y}"
                );
            }
            let Some(TerrainBlock::FruitBranch(_, foot)) = at.get(&[8, TOP + 1, 8]) else {
                unreachable!()
            };
            assert!(foot.contains(Direction::Down));
            let branches = blocks
                .iter()
                .filter(|(_, b)| matches!(b, TerrainBlock::FruitBranch(..)));
            assert!(branches.count() > 4, "it branches out: {seed}");
            for (pos, block) in &blocks {
                match block {
                    TerrainBlock::FruitLeaves(tree) => {
                        assert_eq!(*tree, FruitTree::Cherry);
                        assert!(pos[1] >= TOP + 3, "leaves only off the ground: {pos:?}");
                    }
                    // Joins go both ways between branches.
                    TerrainBlock::FruitBranch(_, joins) => {
                        for d in joins.iter() {
                            match at.get(&d.step(*pos)) {
                                Some(TerrainBlock::FruitBranch(_, back)) => {
                                    assert!(back.contains(d.opposite()))
                                }
                                _ => assert_eq!(d, Direction::Down, "{pos:?} {d:?}"),
                            }
                        }
                    }
                    other => unreachable!("{other:?}"),
                }
            }
        }
    }

    #[test]
    fn a_fruit_tree_needs_soil_and_ten_free_blocks_above() {
        let mut chunk = meadow();
        assert!(
            grow_fruit_tree(
                &Field(&chunk),
                FruitTree::Plum,
                [8, TOP + 2, 8],
                &mut Rng::new(1)
            )
            .is_none()
        );
        chunk.set(8, cell(TOP + 10), 8, TerrainBlock::Ice);
        assert!(
            grow_fruit_tree(
                &Field(&chunk),
                FruitTree::Plum,
                [8, TOP + 1, 8],
                &mut Rng::new(1)
            )
            .is_none()
        );
        chunk.set(8, cell(TOP + 10), 8, TerrainBlock::Air);
        chunk.set(8, cell(TOP + 11), 8, TerrainBlock::Ice);
        // Free for 10 blocks (the ice is the 11th): it grows, and not into the ice.
        let blocks = grow_fruit_tree(
            &Field(&chunk),
            FruitTree::Plum,
            [8, TOP + 1, 8],
            &mut Rng::new(1),
        )
        .unwrap();
        assert!(blocks.iter().all(|(pos, _)| *pos != [8, TOP + 11, 8]));
        chunk.set(8, cell(TOP), 8, TerrainBlock::Sand);
        assert!(
            grow_fruit_tree(
                &Field(&chunk),
                FruitTree::Plum,
                [8, TOP + 1, 8],
                &mut Rng::new(1)
            )
            .is_none()
        );
    }

    #[test]
    fn a_fruit_tree_grows_round_what_is_in_its_way_when_it_goes_in() {
        let mut chunk = meadow();
        let blocks = grow(&chunk, 4);
        let mut out = Placements::new(0, 0);
        for &(pos, block) in &blocks {
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos,
                    block,
                    condition: Condition::FruitTree,
                },
            );
        }
        // A boulder where one leaf would go keeps its place.
        let (leaf, _) = *blocks
            .iter()
            .find(|(p, b)| {
                matches!(b, TerrainBlock::FruitLeaves(_))
                    && (0..16).contains(&p[0])
                    && (0..16).contains(&p[2])
            })
            .unwrap();
        let rock = TerrainBlock::Rock(Rock::Granite, crate::rock::RockForm::Raw);
        chunk.set(leaf[0] as usize, cell(leaf[1]), leaf[2] as usize, rock);
        let inside = blocks
            .iter()
            .filter(|(p, _)| (0..16).contains(&p[0]) && (0..16).contains(&p[2]))
            .count();
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), inside - 1);
        assert_eq!(
            chunk.get(leaf[0] as usize, cell(leaf[1]), leaf[2] as usize),
            rock
        );
    }

    /// Which fruit features a 40x40-chunk flat land of one climate grows.
    fn grown(temperature: f32, rainfall: f32) -> HashSet<TerrainBlock> {
        let climate = ChunkClimate::uniform(ColumnClimate {
            temperature,
            rainfall,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        });
        let chunk = meadow();
        let mut seen = HashSet::new();
        for cx in 0..40 {
            for cz in 0..40 {
                let mut out = Placements::new(cx, cz);
                place_fruit_trees(
                    &mut out,
                    &Field(&chunk),
                    (cx, cz),
                    ForestType::Sparse,
                    &climate,
                    &mut fruit_rng(3, cx, cz),
                );
                seen.extend(
                    out.step(Step::SurfaceDecoration)
                        .iter()
                        .map(|p| match p.block {
                            TerrainBlock::FruitBranch(tree, _) => TerrainBlock::FruitLeaves(tree),
                            TerrainBlock::Banana(_) => TerrainBlock::Banana(0),
                            other => other,
                        }),
                );
            }
        }
        seen
    }

    #[test]
    fn bananas_grow_in_hot_wet_land_and_cherries_in_cool_land() {
        let hot = grown(25.0, 400.0);
        assert!(hot.contains(&TerrainBlock::Banana(0)));
        assert!(!hot.contains(&TerrainBlock::FruitLeaves(FruitTree::Cherry)));
        let cool = grown(5.0, 200.0);
        assert!(cool.contains(&TerrainBlock::FruitLeaves(FruitTree::Cherry)));
        assert!(!cool.contains(&TerrainBlock::Banana(0)));
    }
}
