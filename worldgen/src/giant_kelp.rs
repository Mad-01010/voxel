//! TFC's giant kelp (`plant/giant_kelp_patch`, the first of its `ocean_decorations`):
//! tall branching stems in cold seas, each block joined to its neighbours
//! ([`TerrainBlock::GiantKelp`], TFC's `KelpTreeBlock`), with flowers at their ends
//! ([`TerrainBlock::GiantKelpFlower`]).
//!
//! The plant grows as TFC's `KelpTreeFlowerBlock.generatePlant` grows it: a stem a few
//! blocks up, then up to a few branches sideways from its top, each growing the same
//! way, four levels at most, and a flower wherever growth stops. Each block's joins are
//! worked out as it's put in, from what's around it then, and a block is put in again
//! when something grows next to it, just as in TFC; so they come out as TFC's do,
//! including a few that miss a later neighbour.
//!
//! The growing happens when the chunk's features are worked out, against the terrain
//! (and the plant's own blocks so far): see [`Grower`]. The finished blocks are then
//! placed into plain salt water only ([`Condition::GiantKelp`]).
//!
//! Must not depend on the engine: it only produces [`Placements`].

use std::collections::HashMap;

use crate::{
    coast::Climate,
    direction::{Direction, Directions},
    features::{Condition, Ground, Placement, Placements, Step, sea_bed},
    fill::{MIN_Y, SEA_LEVEL_Y, TerrainBlock},
    fluid::Fluid,
    rng::Rng,
    surface::ChunkClimate,
};

/// The climate at the patch's centre (fuzzy).
pub const CLIMATE: Climate = Climate {
    temperature: (-20.4, 15.6),
    groundwater: (0.0, 500.0),
    fuzzy: true,
};
/// How many plants a patch tries.
pub const TRIES: u32 = 6;
/// How far from the patch's centre each try lands, on x and z, at most.
pub const SPREAD: u32 = 10;
/// How far a branch can reach from the plant's root, on x and z: less than this.
pub const MAX_REACH: i32 = 8;
/// How many levels of branches a plant grows, at most.
pub const MAX_LEVELS: u32 = 4;
/// The age of a flower that's dead (TFC's `AGE_5` at its last).
pub const DEAD: u8 = 5;

/// A plant growing: the terrain around the chunk, and the blocks put in so far, each as
/// it stands now. The blocks are kept in the order they were first put in.
pub struct Grower<'g, G: Ground> {
    ground: &'g G,
    /// Each block's position and what's there now: `None` if it was put back as it was.
    placed: Vec<([i32; 3], Option<TerrainBlock>)>,
    /// Where each position is in `placed`.
    index: HashMap<[i32; 3], usize>,
}

impl<'g, G: Ground> Grower<'g, G> {
    /// Nothing grown yet, over this ground.
    ///
    /// * `ground`: The ground around the chunk.
    pub fn new(ground: &'g G) -> Self {
        Grower {
            ground,
            placed: Vec::new(),
            index: HashMap::new(),
        }
    }

    /// What the plant has put at a position, if anything: `None` for the terrain.
    fn placed_at(&self, pos: [i32; 3]) -> Option<TerrainBlock> {
        self.index.get(&pos).and_then(|&i| self.placed[i].1)
    }

    /// Puts a block in, over whatever's there.
    fn set(&mut self, pos: [i32; 3], block: Option<TerrainBlock>) {
        match self.index.get(&pos) {
            Some(&i) => self.placed[i].1 = block,
            None => {
                self.index.insert(pos, self.placed.len());
                self.placed.push((pos, block));
            }
        }
    }

    /// Whether a block is plain salt water (TFC's `isEmptyWaterBlock`).
    pub fn empty_water(&self, pos: [i32; 3]) -> bool {
        let [x, y, z] = pos;
        self.placed_at(pos).is_none() && self.ground.fluid(x, y, z) == Some(Fluid::Salt)
    }

    /// Whether a block is part of a giant kelp's stem (TFC's `kelp_branches` tag).
    fn stem(&self, pos: [i32; 3]) -> bool {
        matches!(self.placed_at(pos), Some(TerrainBlock::GiantKelp(_)))
    }

    /// Whether a block is any part of a giant kelp (TFC's `kelp_trees` tag).
    fn kelp(&self, pos: [i32; 3]) -> bool {
        matches!(
            self.placed_at(pos),
            Some(TerrainBlock::GiantKelp(_) | TerrainBlock::GiantKelpFlower(..))
        )
    }

    /// Whether a block is one a sea plant can stand on (TFC's `sea_bush_plantable_on`,
    /// [`sea_bed`]): exactly in the feature's chunk; past it, any solid terrain (only its
    /// shape is known there).
    fn bed(&self, pos: [i32; 3]) -> bool {
        let [x, y, z] = pos;
        if self.placed_at(pos).is_some() {
            return false;
        }
        match self.ground.block(x, y, z) {
            Some(block) => sea_bed(block),
            None => self.ground.solid(x, y, z),
        }
    }

    /// Whether a stem can stand on this block (`KelpTreeBlock.testDown`): more stem, or
    /// the sea bed.
    fn holds_up(&self, pos: [i32; 3]) -> bool {
        self.stem(pos) || self.bed(pos)
    }

    /// A stem block as it would be put in at `pos` now, joined to what's around it
    /// (`PipePlantBlock.getStateForPlacement`): down to stem or the bed, up and sideways
    /// to any kelp.
    fn stem_at(&self, pos: [i32; 3]) -> TerrainBlock {
        let joins = Direction::ALL
            .into_iter()
            .filter(|&d| {
                let next = d.step(pos);
                match d {
                    Direction::Down => self.holds_up(next),
                    _ => self.kelp(next),
                }
            })
            .collect::<Directions>();
        TerrainBlock::GiantKelp(joins)
    }

    /// Puts a stem block in at `pos`, joined to what's around it now (TFC's
    /// `setBodyBlockWithFluid`).
    fn set_stem(&mut self, pos: [i32; 3]) {
        let stem = self.stem_at(pos);
        self.set(pos, Some(stem));
    }

    /// Whether a stem block at `pos` could stay (`PipePlantBlock.canSurvive`): kelp
    /// beside it standing on something, or something under it.
    fn stem_stays(&self, pos: [i32; 3]) -> bool {
        let below = |p: [i32; 3]| Direction::Down.step(p);
        Direction::HORIZONTAL.into_iter().any(|d| {
            let next = d.step(pos);
            self.kelp(next) && self.holds_up(below(next))
        }) || self.holds_up(below(pos))
    }

    /// Whether a flower facing up could stay at `pos`, holding salt water
    /// (`KelpTreeFlowerBlock.canSurvive`): on a stem or the bed, or else over open water
    /// with a stem on exactly one side and open water on the others.
    pub fn flower_stays(&self, pos: [i32; 3]) -> bool {
        let below = Direction::Down.step(pos);
        if self.stem(below) || self.bed(below) {
            return true;
        }
        if !self.empty_water(below) {
            return false;
        }
        let mut stems = 0;
        for d in Direction::HORIZONTAL {
            let next = d.step(pos);
            if self.stem(next) {
                stems += 1;
            } else if !self.empty_water(next) {
                return false;
            }
        }
        stems == 1
    }

    /// Whether the four blocks beside `pos` are plain salt water, but for the side
    /// `except` (TFC's `allNeighborsEmpty`).
    fn open_around(&self, pos: [i32; 3], except: Option<Direction>) -> bool {
        Direction::HORIZONTAL
            .into_iter()
            .filter(|&d| Some(d) != except)
            .all(|d| self.empty_water(d.step(pos)))
    }

    /// Grows a whole plant from its root at `pos` (TFC's `generatePlant`): a stem block
    /// there, then, if it can stay, the plant up from it ([`Grower::grow`]). If either
    /// fails, the root is put back as it was, but the rest stays: a TFC bug, kept, so a
    /// plant that reaches near the surface (where [`Grower::grow`] says it failed) loses
    /// its lowest block.
    ///
    /// * `pos`: The root, in plain salt water.
    /// * `sea_level`: The height its stems stop under.
    /// * `rng`: Random numbers.
    pub fn plant(&mut self, pos: [i32; 3], sea_level: i32, rng: &mut Rng) {
        self.set_stem(pos);
        if !(self.stem_stays(pos) && self.grow(pos, pos, 0, sea_level, rng)) {
            self.set(pos, None);
        }
    }

    /// Grows one branch up from `branch` (TFC's `growTreeRecursive`), and returns
    /// whether to call it a success.
    ///
    /// The stem goes up 1 to 5 blocks (one more for the trunk), each into plain salt
    /// water with open water on all four sides, putting the block under it in again so it
    /// joins up. It stops early (failing) at a block that isn't open, or at
    /// `sea_level - 2`; at `sea_level - 3` it puts in a dead flower instead of stem.
    /// Then, on the first four levels, a few tries at a branch: a random side of the top,
    /// within [`MAX_REACH`] of the root, open, over open water, and with open water
    /// round it, each growing on in turn. If none grew, a flower goes on the top: one in
    /// ten young (age 3), the rest dead.
    ///
    /// TFC returns a flag it never sets when the stem stops early, so it fails then
    /// even if blocks went in; it's kept, for [`Grower::plant`].
    ///
    /// * `branch`: Where the branch starts.
    /// * `root`: The plant's root.
    /// * `level`: How many branchings down from the trunk it is.
    /// * `sea_level`: The height its stems stop under.
    /// * `rng`: Random numbers.
    fn grow(
        &mut self,
        branch: [i32; 3],
        root: [i32; 3],
        level: u32,
        sea_level: i32,
        rng: &mut Rng,
    ) -> bool {
        let up = |p: [i32; 3], n: i32| [p[0], p[1] + n, p[2]];
        let mut height = rng.below(5) as i32 + 1;
        if level == 0 {
            height += 1;
        }
        for j in 0..height {
            let pos = up(branch, j + 1);
            if !self.empty_water(pos) || !self.open_around(pos, None) || pos[1] >= sea_level - 2 {
                return false;
            }
            if pos[1] == sea_level - 3 {
                if !self.flower_stays(pos) {
                    return false;
                }
                self.set(
                    pos,
                    Some(TerrainBlock::GiantKelpFlower(Direction::Up, DEAD)),
                );
            } else {
                self.set_stem(pos);
            }
            self.set_stem(up(pos, -1));
        }

        let top = up(branch, height);
        let mut branched = false;
        if level < MAX_LEVELS {
            let mut attempts = rng.below(4);
            if level == 0 {
                attempts += 1;
            }
            for _ in 0..attempts {
                let side = Direction::HORIZONTAL[rng.below(4) as usize];
                let next = side.step(top);
                if (next[0] - root[0]).abs() < MAX_REACH
                    && (next[2] - root[2]).abs() < MAX_REACH
                    && self.empty_water(next)
                    && self.empty_water(up(next, -1))
                    && self.open_around(next, Some(side.opposite()))
                {
                    branched = true;
                    self.set_stem(next);
                    self.set_stem(side.opposite().step(next));
                    self.grow(next, root, level + 1, sea_level, rng);
                }
            }
        }
        if !branched {
            let age = if rng.below(10) == 1 { 3 } else { DEAD };
            self.set(top, Some(TerrainBlock::GiantKelpFlower(Direction::Up, age)));
        }
        true
    }

    /// Every block the plants put in, as they stand now, in the order first put in.
    pub fn blocks(&self) -> impl Iterator<Item = ([i32; 3], TerrainBlock)> + '_ {
        self.placed
            .iter()
            .filter_map(|&(pos, block)| block.map(|b| (pos, b)))
    }
}

/// A chunk's giant kelp (TFC's `giant_kelp_patch`: `in_square`, then the fuzzy climate,
/// then a `random_patch` of [`TRIES`]).
///
/// The climate is read at the bottom of the world (the placement has no height), where
/// the temperature isn't cooled. Each try lands at an offset `below(11) - below(11)` on
/// x, then `below(3) - below(3)` on y (unused), then on z, on the column's floor (TFC's
/// `OCEAN_FLOOR_WG`), and grows a plant if that's plain salt water over the sea bed
/// (TFC's `matching_blocks` and `would_survive_with_fluid` for the flower), stopping
/// under a sea level 0 to 5 below the real one ([`Grower::plant`]). Plants see the ones
/// before them.
///
/// * `out`: Where they go.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `climate`: The chunk's climate.
/// * `rng`: Random numbers.
///
/// Returns how many blocks it placed.
pub fn place_giant_kelp(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let x = 16 * chunk_x + rng.below(16) as i32;
    let z = 16 * chunk_z + rng.below(16) as i32;
    if !CLIMATE.fits_column(climate.at(x, z), MIN_Y, rng) {
        return 0;
    }
    let mut grower = Grower::new(ground);
    for _ in 0..TRIES {
        let mut spread = |reach: u32| rng.below(reach + 1) as i32 - rng.below(reach + 1) as i32;
        let (dx, _dy, dz) = (spread(SPREAD), spread(2), spread(SPREAD));
        let (tx, tz) = (x + dx, z + dz);
        let root = [tx, ground.height(tx, tz) + 1, tz];
        if !grower.empty_water(root) || !grower.flower_stays(root) {
            continue;
        }
        let sea_level = SEA_LEVEL_Y - rng.below(6) as i32;
        grower.plant(root, sea_level, rng);
    }
    let mut placed = 0;
    for (pos, block) in grower.blocks() {
        out.push(
            Step::SurfaceDecoration,
            Placement {
                pos,
                block,
                condition: Condition::GiantKelp,
            },
        );
        placed += 1;
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rock::Rock, surface::ColumnClimate};

    /// A sea for tests: flat ground at `floor`, `water` over it up to sea level. Only the
    /// shape is known (as past a chunk's edge), so any solid block is the sea bed.
    struct Sea {
        floor: i32,
        water: Fluid,
    }

    impl Ground for Sea {
        fn height(&self, _: i32, _: i32) -> i32 {
            self.floor
        }
        fn solid(&self, _: i32, y: i32, _: i32) -> bool {
            y <= self.floor
        }
        fn fluid(&self, _: i32, y: i32, _: i32) -> Option<Fluid> {
            (y > self.floor && y < SEA_LEVEL_Y).then_some(self.water)
        }
        fn block(&self, _: i32, _: i32, _: i32) -> Option<TerrainBlock> {
            None
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Granite
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            SEA_LEVEL_Y as f64
        }
    }

    /// Salt water over a floor at `floor`.
    fn salt(floor: i32) -> Sea {
        Sea {
            floor,
            water: Fluid::Salt,
        }
    }

    /// A climate in the middle of giant kelp's: -2 °C, 250 mm.
    fn cold() -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature: -2.0,
            rainfall: 250.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        })
    }

    /// Every block the patches of many chunks place, one list per seed.
    fn patches(sea: &Sea, seeds: u64) -> Vec<Vec<Placement>> {
        (0..seeds)
            .map(|seed| {
                let mut out = Placements::new(0, 0);
                place_giant_kelp(&mut out, sea, (0, 0), &cold(), &mut Rng::new(seed));
                out.step(Step::SurfaceDecoration).to_vec()
            })
            .collect()
    }

    #[test]
    fn a_flower_stands_on_the_bed_or_hangs_beside_exactly_one_stem() {
        let sea = salt(30);
        let mut grower = Grower::new(&sea);
        assert!(grower.flower_stays([0, 31, 0]), "on the bed");
        assert!(!grower.flower_stays([0, 40, 0]), "in open water");
        grower.set_stem([1, 40, 0]);
        assert!(grower.flower_stays([0, 40, 0]), "beside a stem");
        grower.set_stem([0, 39, 0]);
        assert!(grower.flower_stays([0, 40, 0]), "on a stem");
        grower.set([0, 39, 0], None);
        grower.set_stem([-1, 40, 0]);
        assert!(!grower.flower_stays([0, 40, 0]), "between two stems");
    }

    #[test]
    fn a_stem_joins_down_to_the_bed_and_sideways_to_kelp() {
        let sea = salt(30);
        let mut grower = Grower::new(&sea);
        grower.set_stem([0, 31, 0]);
        assert_eq!(
            grower.placed_at([0, 31, 0]),
            Some(TerrainBlock::GiantKelp(Directions::only(Direction::Down)))
        );
        // A block above, then the first put in again: they join each other.
        grower.set_stem([0, 32, 0]);
        grower.set_stem([0, 31, 0]);
        let both = Directions::only(Direction::Down).with(Direction::Up, true);
        assert_eq!(
            grower.placed_at([0, 31, 0]),
            Some(TerrainBlock::GiantKelp(both))
        );
        grower.set_stem([1, 32, 0]);
        assert_eq!(
            grower.placed_at([1, 32, 0]),
            Some(TerrainBlock::GiantKelp(Directions::only(Direction::West)))
        );
        assert!(!grower.empty_water([0, 32, 0]));
    }

    #[test]
    fn giant_kelp_grows_from_the_bed_and_stops_under_the_surface() {
        let sea = salt(30);
        let all: Vec<Placement> = patches(&sea, 40).into_iter().flatten().collect();
        assert!(all.len() > 100, "{} blocks", all.len());
        let mut flowers = 0;
        let mut trunks = 0;
        for p in &all {
            assert_eq!(p.condition, Condition::GiantKelp);
            let y = p.pos[1];
            assert!(y > sea.floor && y < SEA_LEVEL_Y - 2, "{p:?}");
            match p.block {
                TerrainBlock::GiantKelp(joins) => {
                    assert!(!joins.is_empty(), "{p:?}");
                    let up_and_down = Directions::only(Direction::Down).with(Direction::Up, true);
                    trunks += usize::from(joins == up_and_down);
                }
                TerrainBlock::GiantKelpFlower(facing, age) => {
                    assert_eq!(facing, Direction::Up);
                    assert!(age == 3 || age == DEAD, "{p:?}");
                    flowers += 1;
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(
            flowers > 0 && trunks > 0,
            "{flowers} flowers, {trunks} trunk blocks"
        );
    }

    #[test]
    fn giant_kelp_stays_near_its_patch() {
        // The patch is centred in the chunk; each plant's root is up to SPREAD from it,
        // and its branches less than MAX_REACH from the root.
        let reach = 16 + SPREAD as i32 + MAX_REACH;
        for p in patches(&salt(30), 40).into_iter().flatten() {
            let [x, _, z] = p.pos;
            assert!(
                (-reach..reach).contains(&x) && (-reach..reach).contains(&z),
                "{p:?}"
            );
        }
    }

    #[test]
    fn giant_kelp_doesnt_grow_in_fresh_water() {
        let lake = Sea {
            floor: 30,
            water: Fluid::Fresh,
        };
        assert!(patches(&lake, 40).iter().all(Vec::is_empty));
    }

    #[test]
    fn giant_kelp_keeps_to_its_climate() {
        let warm = ChunkClimate::uniform(ColumnClimate {
            temperature: 25.0,
            rainfall: 250.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        });
        for seed in 0..40 {
            let mut out = Placements::new(0, 0);
            let placed = place_giant_kelp(&mut out, &salt(30), (0, 0), &warm, &mut Rng::new(seed));
            assert_eq!(placed, 0);
        }
    }
}
