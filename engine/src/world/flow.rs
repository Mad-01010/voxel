//! How water and lava flow: the rules Minecraft and TFC use, a cell at a time, and the queue that
//! says which cells are due when.
//!
//! **The idea.** Nothing looks at the whole world. A cell of liquid is only thought about when its
//! turn comes up in the [`FlowQueue`], and it only gets a turn when something happened next to it
//! (a block broken, liquid arriving or leaving) or when worldgen asked for one (a spring). On its
//! turn ([`tick`]) it does two things:
//!
//! 1. If it's flowing, it works out afresh what it should be ([`settled`]): falling, if there's
//!    liquid above; otherwise one level less than the deepest liquid beside it (two for lava); or
//!    nothing, if that's none. Two still waters beside it, over something solid, make it still.
//! 2. It spreads ([`spread`]): down if it can, and if not, sideways, towards the nearest way down
//!    within reach, or every way if there isn't one.
//!
//! Every cell it changes wakes the cells round it, so a flood, or a stream drying up, works its
//! way along block by block. Once nothing changes, nothing is queued, and still water costs
//! nothing.
//!
//! Sources: TFC's `MixingFluid` and `FluidHelpers.getNewFluidWithMixing` (EUPL-1.2), which run
//! its waters together; what they leave to Minecraft's `FlowingFluid` is written from how that
//! works. Lava meeting water: TFC's `TFCFluids.registerFluidInteractions` and
//! `ForgeEventHandler.onFluidPlaceBlock`.
//!
//! Departures:
//! - Water only mixes with water. (TFC's mixing counts any fluid beside a cell, so lava beside
//!   running water can push it aside for a moment, until the two meet and turn to rock.)
//! - Lava rising in a cell waits four times as long on three turns in four, as in Minecraft, but
//!   which turns goes by the cell and the time, not by chance.
//! - Plants swept away drop nothing, and nothing burns.
//!
//! This module works on anything that has cells ([`Cells`]), so it can be tried out on a handful
//! of blocks. It must not depend on chunks, lighting or meshing.

use std::collections::{BTreeMap, HashSet, VecDeque};

use worldgen::{
    direction::Direction,
    flow::Flow,
    fluid::Fluid,
    rock::{Rock, RockForm},
};

use crate::blocks::{
    BlockId,
    liquid::{FALLING, FULL, Liquid, LiquidState},
};

/// Game ticks a second, as Minecraft has it.
pub const TICKS_PER_SECOND: u64 = 20;

/// A cell's position, in world blocks.
pub type Cell = [i32; 3];

/// How far from a cell its turn can look, in blocks across: to the cell beside it, and
/// [`Liquid::slope_reach`] more.
pub const REACH: i32 = 5;

/// How far from a cell its turn can change blocks, in blocks across: the cell beside it, and lava
/// beside that turned to rock.
pub const CHANGES: i32 = 2;

/// The world as flowing liquid sees it.
pub trait Cells {
    /// The block in a cell, or `None` if there's no such cell (past the top or bottom of the
    /// world, or not loaded): nothing flows into it.
    ///
    /// * `cell`: The cell.
    fn block(&self, cell: Cell) -> Option<BlockId>;

    /// The still water a block holds (a waterlogged plant), or `None`.
    ///
    /// * `cell`: The cell.
    fn held(&self, cell: Cell) -> Option<Fluid>;

    /// Replaces the block in a cell.
    ///
    /// * `cell`: The cell, which exists.
    /// * `block`: What to put there.
    fn set(&mut self, cell: Cell, block: BlockId);
}

/// Which cells of liquid have a turn coming, and when. A cell has at most one at a time, as
/// Minecraft's scheduled ticks have.
#[derive(Default)]
pub struct FlowQueue {
    /// Game ticks gone by.
    now: u64,
    /// The cells due at each tick, in the order they were added. Nothing's in a list twice.
    due: BTreeMap<u64, VecDeque<Cell>>,
    /// Every cell in `due`.
    waiting: HashSet<Cell>,
}

impl FlowQueue {
    /// Moves time on by a game tick (a twentieth of a second).
    pub fn advance(&mut self) {
        self.now += 1;
    }

    /// Gives a cell a turn, unless it has one coming already.
    ///
    /// * `cell`: The cell.
    /// * `delay`: How many ticks from now.
    pub fn schedule(&mut self, cell: Cell, delay: u64) {
        if self.waiting.insert(cell) {
            self.due
                .entry(self.now + delay)
                .or_default()
                .push_back(cell);
        }
    }

    /// Takes the next cell whose turn has come, or `None` if none has.
    pub fn next_due(&mut self) -> Option<Cell> {
        let mut first = self.due.first_entry()?;
        if *first.key() > self.now {
            return None;
        }
        let cell = first.get_mut().pop_front();
        if first.get().is_empty() {
            first.remove();
        }
        if let Some(cell) = cell {
            self.waiting.remove(&cell);
        }
        cell
    }

    /// Every cell with a turn coming, soonest first.
    pub fn cells(&self) -> impl Iterator<Item = Cell> + '_ {
        self.due.values().flatten().copied()
    }

    /// How many cells have a turn coming.
    pub fn len(&self) -> usize {
        self.waiting.len()
    }
}

/// The liquid in a cell: plain, or still water its block holds.
fn liquid_at(cells: &impl Cells, cell: Cell) -> Option<LiquidState> {
    let held = || Some(LiquidState::still(Liquid::Water(cells.held(cell)?)));
    cells.block(cell)?.liquid().or_else(held)
}

/// Whether flowing liquid could get into a cell, as far as its block goes: air, liquid, and
/// plants that wash away.
fn lets_in(cells: &impl Cells, cell: Cell) -> bool {
    cells.block(cell).is_some_and(|block| {
        block == BlockId::Air || block.liquid().is_some() || block.washes_away()
    })
}

/// What a cell of flowing liquid should be, going by the cells round it (TFC's
/// `getNewFluidWithMixing`; for lava, Minecraft's `getNewLiquid`).
///
/// * `cells`: The world.
/// * `asking`: The liquid asking, the cell's own or what would spread into it: only liquids it
///   mixes with count.
/// * `cell`: The cell.
///
/// Returns `None` if nothing feeds it.
fn settled(cells: &impl Cells, asking: LiquidState, cell: Cell) -> Option<LiquidState> {
    let liquid = asking.liquid;
    let fed_by = |cell| liquid_at(cells, cell).filter(|there| there.liquid.mixes_with(liquid));
    let mut deepest = None;
    let mut depth = 0;
    // The still waters beside it, each kind once, and how many there are of each.
    let mut still: Vec<(Liquid, u32)> = Vec::new();
    for side in Direction::HORIZONTAL {
        let Some(there) = fed_by(side.step(cell)) else {
            continue;
        };
        if there.is_still() && liquid != Liquid::Lava {
            let kind = kind(there.liquid);
            match still.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, count)) => *count += 1,
                None => still.push((kind, 1)),
            }
        }
        // The last of the deepest, as TFC's loop leaves it.
        if there.amount() >= depth {
            depth = there.amount();
            deepest = Some(there.liquid);
        }
    }

    if still.iter().map(|(_, count)| count).sum::<u32>() >= 2 {
        let below = Direction::Down.step(cell);
        let under = liquid_at(cells, below).filter(|under| under.is_still());
        let under = under.map(|under| kind(under.liquid));
        if let Some(&(kind, _)) = still
            .iter()
            .find(|&&(kind, count)| Some(kind) == under && count >= 2)
        {
            return Some(new_still(cells, cell, kind));
        }
        if cells.block(below).is_some_and(BlockId::is_opaque) {
            let mut most = (liquid, 0);
            for &(kind, count) in &still {
                // Still water's own kind wins however little there is of it. (Flowing water's
                // doesn't: to Minecraft it's a different fluid.)
                let own = asking.is_still() && kind == self::kind(liquid);
                if count > most.1 || own {
                    most = (kind, count);
                }
            }
            if most.1 >= 2 {
                return Some(new_still(cells, cell, most.0));
            }
        }
    }

    if let Some(above) = fed_by(Direction::Up.step(cell)) {
        return Some(LiquidState::flowing(above.liquid, FALLING));
    }
    let level = depth.saturating_sub(liquid.drop_off());
    (level > 0).then(|| LiquidState::flowing(deepest.unwrap_or(liquid), level))
}

/// A liquid with its current left out, to compare kinds: all river water is one kind.
fn kind(liquid: Liquid) -> Liquid {
    match liquid {
        Liquid::Water(Fluid::River(_)) => Liquid::Water(Fluid::River(Flow::None)),
        other => other,
    }
}

/// The still water that forms in a cell. A river's goes the way the rivers beside it do, and is
/// plain fresh water if they have no current (TFC's `RiverWaterFluid.getSource`).
fn new_still(cells: &impl Cells, cell: Cell, liquid: Liquid) -> LiquidState {
    if !matches!(liquid, Liquid::Water(Fluid::River(_))) {
        return LiquidState::still(liquid);
    }
    let flow = |side: Direction| match liquid_at(cells, side.step(cell)) {
        Some(LiquidState {
            liquid: Liquid::Water(fluid),
            ..
        }) => fluid.flow(),
        _ => Flow::None,
    };
    use Direction::*;
    let flow = Flow::lerp4(flow(North), flow(East), flow(West), flow(South), 0.5, 0.5);
    LiquidState::still(Liquid::Water(match flow {
        Flow::None => Fluid::Fresh,
        flow => Fluid::River(flow),
    }))
}

/// Whether liquid in a cell would fall out of it: there's more of the same below, or room.
fn falls_from(cells: &impl Cells, liquid: Liquid, cell: Cell) -> bool {
    let below = Direction::Down.step(cell);
    liquid_at(cells, below).is_some_and(|under| under.liquid.mixes_with(liquid))
        || lets_in(cells, below)
}

/// Whether a search for a way down can go through a cell: liquid gets in, and it isn't already
/// full of the same.
fn passes_through(cells: &impl Cells, liquid: Liquid, cell: Cell) -> bool {
    let full = liquid_at(cells, cell)
        .is_some_and(|there| there.is_still() && there.liquid.mixes_with(liquid));
    !full && lets_in(cells, cell)
}

/// How many more steps it is to a way down, or `None` if there's none within reach.
///
/// * `cells`: The world.
/// * `liquid`: What's looking.
/// * `cell`: Where from.
/// * `steps`: How many steps the next cell is from where the search began.
/// * `back`: The way it came.
fn slope_distance(
    cells: &impl Cells,
    liquid: Liquid,
    cell: Cell,
    steps: u32,
    back: Direction,
) -> Option<u32> {
    let mut nearest = None;
    for side in Direction::HORIZONTAL {
        let next = side.step(cell);
        if side == back || !passes_through(cells, liquid, next) {
            continue;
        }
        if falls_from(cells, liquid, next) {
            return Some(steps);
        }
        if steps < liquid.slope_reach()
            && let Some(found) = slope_distance(cells, liquid, next, steps + 1, side.opposite())
        {
            nearest = Some(nearest.map_or(found, |nearest: u32| nearest.min(found)));
        }
    }
    nearest
}

/// Which ways liquid in a cell spreads, and what it would be there: towards the nearest way down,
/// or all of them if several are as near or there's none (`FlowingFluid.getSpread`).
fn ways_to_spread(
    cells: &impl Cells,
    state: LiquidState,
    cell: Cell,
) -> Vec<(Direction, Option<LiquidState>)> {
    let liquid = state.liquid;
    let mut ways = Vec::with_capacity(4);
    let mut nearest = u32::MAX;
    for side in Direction::HORIZONTAL {
        let there = side.step(cell);
        if !passes_through(cells, liquid, there) {
            continue;
        }
        let becomes = settled(cells, state, there);
        let distance = if falls_from(cells, liquid, there) {
            0
        } else {
            slope_distance(cells, liquid, there, 1, side.opposite()).unwrap_or(u32::MAX)
        };
        if distance < nearest {
            ways.clear();
            nearest = distance;
        }
        if distance == nearest {
            ways.push((side, becomes));
        }
    }
    ways
}

/// Whether new liquid can go into a cell, over what liquid is there already. Over its own kind it
/// can't: that cell sees to itself on its own turn. Lava falls on water, and water on lava; water
/// also runs sideways into lava at least half as deep as a block.
fn can_enter(cells: &impl Cells, cell: Cell, down: bool, new: Liquid) -> bool {
    let gives_way = match liquid_at(cells, cell) {
        None => true,
        Some(there) if there.liquid.mixes_with(new) => false,
        Some(there) => match there.liquid {
            Liquid::Water(_) => down,
            Liquid::Lava => there.amount() >= FULL / 2,
        },
    };
    gives_way && lets_in(cells, cell)
}

/// A cell's turn: it settles, then spreads (`FlowingFluid.tick`).
///
/// * `cells`: The world. Every cell within [`REACH`] across should be loaded.
/// * `queue`: The queue, which gets the turns this gives other cells.
/// * `cell`: The cell. Nothing happens if there's no liquid in it any more.
pub fn tick(cells: &mut impl Cells, queue: &mut FlowQueue, cell: Cell) {
    let Some(mut state) = liquid_at(cells, cell) else {
        return;
    };
    if !state.is_still() {
        let Some(new) = settled(cells, state, cell) else {
            put(cells, queue, cell, BlockId::Air);
            return;
        };
        if new != state {
            // Before `put`, which would give it a turn at the usual time.
            let delay = new.liquid.delay();
            queue.schedule(cell, delay * slowed(state, new, cell, queue.now));
            put(cells, queue, cell, new.block());
            state = new;
        }
    }
    spread(cells, queue, cell, state);
}

/// How many times longer than usual a cell waits for its next turn: lava welling up is slow.
fn slowed(old: LiquidState, new: LiquidState, cell: Cell, now: u64) -> u64 {
    let rising = new.liquid == Liquid::Lava
        && !old.is_falling()
        && !new.is_falling()
        && new.amount() > old.amount();
    let [x, y, z] = cell;
    let mix = (x ^ z.rotate_left(16) ^ y.rotate_left(8)) as u32 as u64 ^ now;
    let quick = mix.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 62 == 0;
    if rising && !quick { 4 } else { 1 }
}

/// Spreads a cell's liquid: down if it can; sideways if it can't (TFC's `MixingFluid.spread`).
fn spread(cells: &mut impl Cells, queue: &mut FlowQueue, cell: Cell, state: LiquidState) {
    let liquid = state.liquid;
    let below = Direction::Down.step(cell);
    let falls =
        settled(cells, state, below).filter(|new| can_enter(cells, below, true, new.liquid));
    if let Some(new) = falls {
        enter(cells, queue, below, true, new);
        let still = |side: &Direction| {
            liquid_at(cells, side.step(cell))
                .is_some_and(|there| there.is_still() && there.liquid.mixes_with(liquid))
        };
        // In among still water it spreads as well as falling.
        if Direction::HORIZONTAL
            .iter()
            .filter(|side| still(side))
            .count()
            >= 3
        {
            spread_sideways(cells, queue, cell, state);
        }
    } else if state.is_still() || !falls_from(cells, liquid, cell) {
        spread_sideways(cells, queue, cell, state);
    }
}

/// Spreads a cell's liquid sideways, if there's enough of it (TFC's `spreadToSides`).
fn spread_sideways(cells: &mut impl Cells, queue: &mut FlowQueue, cell: Cell, state: LiquidState) {
    if state.amount() <= state.liquid.drop_off() {
        return;
    }
    for (side, new) in ways_to_spread(cells, state, cell) {
        let there = side.step(cell);
        if let Some(new) = new
            && can_enter(cells, there, false, new.liquid)
        {
            enter(cells, queue, there, false, new);
        }
    }
}

/// Puts liquid into a cell it can enter. Lava falling on water turns it to rock.
fn enter(cells: &mut impl Cells, queue: &mut FlowQueue, cell: Cell, down: bool, new: LiquidState) {
    let on_water = down
        && new.liquid == Liquid::Lava
        && liquid_at(cells, cell).is_some_and(|there| there.liquid != Liquid::Lava);
    let block = if on_water {
        // Minecraft's stone, which TFC makes gabbro.
        BlockId::Rock(Rock::Gabbro, RockForm::Hardened)
    } else {
        new.block()
    };
    put(cells, queue, cell, block);
}

/// Changes a cell and tells it and the cells round it.
fn put(cells: &mut impl Cells, queue: &mut FlowQueue, cell: Cell, block: BlockId) {
    cells.set(cell, block);
    disturbed(cells, queue, cell);
    drop_unsupported(cells, queue, Direction::Up.step(cell));
}

/// Takes away what's in a cell if it can't be there over what's now below it
/// ([`BlockId::rests_on`]): a lily whose water has drained, or the top of a tall plant
/// whose bottom was washed away. It leaves any water it held, and drops nothing, as what
/// water washes away doesn't.
///
/// * `cells`: The world.
/// * `queue`: The queue.
/// * `cell`: The cell to check.
pub fn drop_unsupported(cells: &mut impl Cells, queue: &mut FlowQueue, cell: Cell) {
    let below = cells.block(Direction::Down.step(cell));
    let (Some(block), Some(below)) = (cells.block(cell), below) else {
        return;
    };
    if !block.rests_on(below) {
        let left = cells.held(cell).map_or(BlockId::Air, BlockId::Water);
        put(cells, queue, cell, left);
    }
}

/// Tells a cell that has just changed, and the six round it: any lava among them that touches
/// water turns to rock, and any other liquid gets a turn.
///
/// * `cells`: The world.
/// * `queue`: The queue.
/// * `cell`: The cell that changed.
pub fn disturbed(cells: &mut impl Cells, queue: &mut FlowQueue, cell: Cell) {
    let around = Direction::ALL.map(|side| side.step(cell));
    for cell in std::iter::once(cell).chain(around) {
        let Some(state) = liquid_at(cells, cell) else {
            continue;
        };
        if state.liquid == Liquid::Lava && touches_water(cells, cell) {
            let rock = if state.is_still() {
                BlockId::Obsidian
            } else {
                // Minecraft's cobblestone, which TFC makes rhyolite.
                BlockId::Rock(Rock::Rhyolite, RockForm::Hardened)
            };
            put(cells, queue, cell, rock);
        } else {
            queue.schedule(cell, state.liquid.delay());
        }
    }
}

/// Whether there's water beside a cell or over it. (Not under it: lava falls onto that.)
fn touches_water(cells: &impl Cells, cell: Cell) -> bool {
    Direction::HORIZONTAL
        .into_iter()
        .chain([Direction::Up])
        .filter_map(|side| liquid_at(cells, side.step(cell)))
        .any(|there| there.liquid != Liquid::Lava)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use worldgen::plants::{Half, Plant, TallPlant};

    const WATER: BlockId = BlockId::Water(Fluid::Fresh);
    const SALT: BlockId = BlockId::Water(Fluid::Salt);

    fn flowing(level: u8) -> BlockId {
        BlockId::FlowingWater(Fluid::Fresh, level)
    }

    /// Open air over a stone floor at y 0, 31 blocks across, with some cells changed.
    #[derive(Default)]
    struct Tank {
        blocks: HashMap<Cell, BlockId>,
        held: HashMap<Cell, Fluid>,
        queue: FlowQueue,
    }

    impl Cells for Tank {
        fn block(&self, cell: Cell) -> Option<BlockId> {
            let [x, y, z] = cell;
            if x.abs() > 15 || z.abs() > 15 || !(-20..40).contains(&y) {
                return None;
            }
            let ground = if y <= 0 { BlockId::Stone } else { BlockId::Air };
            Some(self.blocks.get(&cell).copied().unwrap_or(ground))
        }
        fn held(&self, cell: Cell) -> Option<Fluid> {
            self.held.get(&cell).copied()
        }
        fn set(&mut self, cell: Cell, block: BlockId) {
            self.held.remove(&cell);
            self.blocks.insert(cell, block);
        }
    }

    impl Tank {
        fn with(blocks: &[(Cell, BlockId)]) -> Self {
            let blocks = blocks.iter().copied().collect();
            Self {
                blocks,
                ..Self::default()
            }
        }

        /// Puts a block in and tells the cells round it, as the game does.
        fn put(&mut self, cell: Cell, block: BlockId) {
            let mut queue = std::mem::take(&mut self.queue);
            super::put(self, &mut queue, cell, block);
            self.queue = queue;
        }

        fn at(&self, cell: Cell) -> BlockId {
            self.block(cell).unwrap()
        }

        /// Runs a number of game ticks.
        fn run(&mut self, ticks: u64) {
            let mut queue = std::mem::take(&mut self.queue);
            for _ in 0..ticks {
                queue.advance();
                while let Some(cell) = queue.next_due() {
                    tick(self, &mut queue, cell);
                }
            }
            self.queue = queue;
        }

        /// Runs until nothing is left to do, and returns how many ticks that took.
        fn settle(&mut self) -> u64 {
            for ticks in 0..5000 {
                if self.queue.len() == 0 {
                    return ticks;
                }
                self.run(1);
            }
            panic!("still flowing");
        }
    }

    #[test]
    fn water_takes_both_halves_of_a_tall_plant() {
        let dry = TallPlant::ALL.into_iter().find(|p| p.holds().is_none());
        let plant = |half| BlockId::TallPlant(dry.unwrap(), half);
        let mut tank = Tank::with(&[
            ([1, 1, 0], plant(Half::Lower)),
            ([1, 2, 0], plant(Half::Upper)),
        ]);
        tank.put([0, 1, 0], WATER);
        tank.settle();
        assert_eq!(tank.at([1, 2, 0]), BlockId::Air, "no top left hanging");
    }

    #[test]
    fn a_lily_goes_when_its_water_does() {
        let lily = BlockId::Plant(Plant::Duckweed);
        let mut tank = Tank::with(&[([0, 1, 0], WATER), ([0, 2, 0], lily)]);
        tank.put([0, 1, 0], BlockId::Air);
        assert_eq!(tank.at([0, 2, 0]), BlockId::Air);
    }

    #[test]
    fn water_on_a_floor_spreads_seven_blocks_a_level_a_block() {
        let mut tank = Tank::default();
        tank.put([0, 1, 0], WATER);
        tank.run(5);
        assert_eq!(tank.at([1, 1, 0]), flowing(7));
        assert_eq!(tank.at([2, 1, 0]), BlockId::Air, "a block every 5 ticks");
        tank.settle();
        for x in 1..=7 {
            assert_eq!(tank.at([x, 1, 0]), flowing(8 - x as u8));
            assert_eq!(tank.at([0, 1, -x]), flowing(8 - x as u8));
        }
        assert_eq!(tank.at([8, 1, 0]), BlockId::Air);
        assert_eq!(
            tank.at([3, 1, 4]),
            flowing(1),
            "by steps, not as the crow flies"
        );
        assert_eq!(tank.at([4, 1, 4]), BlockId::Air);
    }

    #[test]
    fn it_all_dries_up_when_the_spring_is_stopped() {
        let mut tank = Tank::default();
        tank.put([0, 5, 0], WATER);
        tank.settle();
        assert_eq!(tank.at([0, 3, 0]), flowing(FALLING));
        assert_eq!(tank.at([0, 1, 4]), flowing(5), "it spreads where it lands");
        assert_eq!(
            tank.at([1, 5, 0]),
            flowing(7),
            "still water spreads up there too"
        );
        tank.put([0, 5, 0], BlockId::Stone);
        tank.settle();
        let wet = tank.blocks.values().filter(|b| b.is_water()).count();
        assert_eq!(wet, 0);
    }

    #[test]
    fn it_heads_for_the_nearest_way_down() {
        let mut tank = Tank::with(&[([3, 0, 0], BlockId::Air), ([3, -1, 0], BlockId::Air)]);
        tank.put([0, 1, 0], WATER);
        tank.settle();
        assert_eq!(tank.at([2, 1, 0]), flowing(6));
        assert_eq!(tank.at([-1, 1, 0]), BlockId::Air, "not the other way");
        assert_eq!(tank.at([3, -1, 0]), flowing(FALLING));
        // Too far off to notice: every way alike.
        let mut tank = Tank::with(&[([7, 0, 0], BlockId::Air)]);
        tank.put([0, 1, 0], WATER);
        tank.settle();
        assert_eq!(tank.at([-1, 1, 0]), flowing(7));
    }

    #[test]
    fn two_still_waters_fill_the_gap_between_them() {
        let mut tank = Tank::default();
        tank.put([-1, 1, 0], WATER);
        tank.put([1, 1, 0], WATER);
        tank.settle();
        assert_eq!(tank.at([0, 1, 0]), WATER);
        // Over a drop they don't.
        let mut tank = Tank::with(&[([0, 0, 0], BlockId::Air)]);
        tank.put([-1, 1, 0], WATER);
        tank.put([1, 1, 0], WATER);
        tank.settle();
        assert_eq!(tank.at([0, 1, 0]), flowing(7));
        // Nor does lava.
        let mut tank = Tank::default();
        tank.put([-1, 1, 0], BlockId::Lava);
        tank.put([1, 1, 0], BlockId::Lava);
        tank.settle();
        assert_eq!(tank.at([0, 1, 0]), BlockId::FlowingLava(6));
    }

    #[test]
    fn salt_and_fresh_water_need_two_of_a_kind() {
        let walls = [[0, 1, 1], [0, 1, -1]].map(|cell| (cell, BlockId::Stone));
        let mut tank = Tank::with(&walls);
        tank.put([-1, 1, 0], WATER);
        tank.put([1, 1, 0], SALT);
        tank.settle();
        assert!(!tank.at([0, 1, 0]).liquid().unwrap().is_still());
        tank.put([0, 1, -1], SALT);
        tank.settle();
        assert_eq!(tank.at([0, 1, 0]), SALT);
    }

    #[test]
    fn plants_wash_away_unless_they_stand_in_water_and_rock_stops_it() {
        use worldgen::plants::Plant;
        let wet = Plant::ALL.into_iter().find(|p| p.holds().is_some());
        let wet = BlockId::Plant(wet.unwrap());
        let mut tank = Tank::with(&[
            ([1, 1, 0], BlockId::TallGrass),
            ([-1, 1, 0], wet),
            ([0, 1, 1], BlockId::Stone),
        ]);
        tank.put([0, 1, 0], WATER);
        tank.settle();
        assert_eq!(tank.at([1, 1, 0]), flowing(7));
        assert_eq!(tank.at([-1, 1, 0]), wet);
        assert_eq!(tank.at([0, 1, 1]), BlockId::Stone);
    }

    #[test]
    fn water_a_plant_holds_feeds_the_cells_round_it() {
        let mut tank = Tank::with(&[([0, 1, 0], BlockId::TreeRoots)]);
        tank.held.insert([0, 1, 0], Fluid::Salt);
        tank.put([1, 1, 0], BlockId::Air);
        tank.settle();
        let salt = BlockId::FlowingWater(Fluid::Salt, 7);
        assert_eq!(tank.at([1, 1, 0]), salt);
        assert_eq!(tank.at([0, 1, 0]), BlockId::TreeRoots);
    }

    #[test]
    fn lava_is_slower_and_goes_three_blocks() {
        let mut tank = Tank::default();
        tank.put([0, 1, 0], BlockId::Lava);
        tank.run(29);
        assert_eq!(tank.at([1, 1, 0]), BlockId::Air);
        tank.run(1);
        assert_eq!(tank.at([1, 1, 0]), BlockId::FlowingLava(6));
        tank.settle();
        assert_eq!(tank.at([3, 1, 0]), BlockId::FlowingLava(2));
        assert_eq!(tank.at([4, 1, 0]), BlockId::Air);
    }

    #[test]
    fn lava_and_water_make_rock() {
        // Water running up to still lava, and to flowing lava.
        let mut tank = Tank::with(&[([3, 1, 0], BlockId::Lava)]);
        tank.put([0, 1, 0], WATER);
        tank.settle();
        assert_eq!(tank.at([3, 1, 0]), BlockId::Obsidian);
        let mut tank = Tank::default();
        tank.put([4, 1, 0], BlockId::Lava);
        tank.settle();
        tank.put([0, 1, 0], WATER);
        tank.settle();
        let rhyolite = BlockId::Rock(Rock::Rhyolite, RockForm::Hardened);
        assert!((1..4).any(|x| tank.at([x, 1, 0]) == rhyolite));
        // Lava falling on water.
        let mut tank = Tank::with(&[([0, 0, 0], WATER)]);
        tank.put([0, 4, 0], BlockId::Lava);
        tank.settle();
        let gabbro = BlockId::Rock(Rock::Gabbro, RockForm::Hardened);
        assert_eq!(tank.at([0, 0, 0]), gabbro);
    }

    #[test]
    fn a_river_stays_a_river_and_runs_out_fresh() {
        let river = BlockId::Water(Fluid::River(Flow::E));
        let mut tank = Tank::default();
        tank.put([0, 1, 0], river);
        tank.settle();
        assert_eq!(tank.at([0, 1, 0]), river);
        assert_eq!(tank.at([1, 1, 0]), flowing(7));
        // A gap in one closes with its current.
        tank.put([2, 1, 0], river);
        tank.settle();
        assert_eq!(tank.at([1, 1, 0]), river);
    }

    #[test]
    fn a_cell_has_one_turn_at_a_time() {
        let mut queue = FlowQueue::default();
        queue.schedule([1, 2, 3], 2);
        queue.schedule([1, 2, 3], 1);
        queue.schedule([4, 5, 6], 2);
        assert_eq!(queue.len(), 2);
        queue.advance();
        assert_eq!(queue.next_due(), None);
        queue.advance();
        assert_eq!(queue.next_due(), Some([1, 2, 3]), "in the order they came");
        assert_eq!(queue.next_due(), Some([4, 5, 6]));
        assert_eq!((queue.next_due(), queue.len()), (None, 0));
    }
}
