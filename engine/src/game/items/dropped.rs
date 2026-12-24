//! Items lying about: they fall, float, slide to a stop, gather into stacks, are picked up
//! by a player who comes close, and go after five minutes. Moved once a game tick, as
//! Minecraft's item entities are. Reads the ground through a closure: no world.

use serde::{Deserialize, Serialize};

use crate::{
    blocks::{BlockId, Model},
    game::{
        items::{Hotbar, ItemStack, MAX_STACK},
        physics::river_current,
    },
    world::flow::TICKS_PER_SECOND,
};

/// Ticks before what a broken block dropped can be picked up (Minecraft's).
pub const BREAK_DELAY: u32 = 10;
/// Ticks before what the player threw can be picked up again (Minecraft's).
pub const THROW_DELAY: u32 = 40;
/// Ticks an item lies before it goes: five minutes.
const LIFETIME: u32 = 6000;
/// The most items lying about at once: past it, the oldest go.
const MOST: usize = 1000;
/// How fast a falling item gains speed, blocks a tick a tick.
const GRAVITY: f32 = 0.04;
/// How much of its speed an item keeps each tick in the air, and in water.
const AIR_DRAG: f32 = 0.98;
const WATER_DRAG: f32 = 0.8;
/// How much of its speed along the ground an item on it keeps.
const FRICTION: f32 = 0.55;
/// How fast an item rises in water, blocks a tick a tick.
const BUOYANCY: f32 = 0.01;
/// How much of the gap to a river's speed an item closes each tick.
const CURRENT_PULL: f32 = 0.2;
/// How far an item's middle sits above what it rests on.
const REST: f32 = 0.125;
/// How near two stacks of one item must be to become one.
const MERGE: f32 = 0.75;
/// How near, along the ground, an item must be to be picked up.
const REACH_ACROSS: f32 = 1.3;
/// How far below and above the eye an item can be and still be picked up.
const REACH_DOWN: f32 = 2.1;
const REACH_UP: f32 = 0.6;

/// One stack on the ground, or on its way there.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DroppedItem {
    /// What it is and how many.
    pub stack: ItemStack,
    /// Its middle, in world blocks.
    pub position: [f32; 3],
    /// Blocks a tick.
    #[serde(default)]
    pub velocity: [f32; 3],
    /// Ticks it's been about.
    pub age: u32,
    /// Ticks until it can be picked up.
    #[serde(default)]
    pub delay: u32,
    /// Where it was a tick ago, to draw it between ticks.
    #[serde(skip)]
    pub previous: [f32; 3],
}

impl DroppedItem {
    /// A new item.
    ///
    /// * `stack`: What it is.
    /// * `position`: Where.
    /// * `velocity`: Which way it's going, blocks a tick.
    /// * `delay`: Ticks until it can be picked up.
    pub fn new(stack: ItemStack, position: [f32; 3], velocity: [f32; 3], delay: u32) -> Self {
        Self {
            stack,
            position,
            velocity,
            age: 0,
            delay,
            previous: position,
        }
    }
}

/// Whether an item rests on a block: whole blocks and lying snow hold it up.
fn holds(block: BlockId) -> bool {
    matches!(block, BlockId::SnowLayers(3..))
        || block != BlockId::Air && block.liquid().is_none() && matches!(block.model(), Model::Cube)
}

/// The cell a position is in.
fn cell(p: [f32; 3]) -> [i32; 3] {
    p.map(|v| v.floor() as i32)
}

/// Every item lying about.
#[derive(Clone, Debug, Default)]
pub struct DroppedItems(Vec<DroppedItem>);

impl DroppedItems {
    /// The items saved with a game.
    pub fn restore(mut items: Vec<DroppedItem>) -> Self {
        for item in &mut items {
            item.previous = item.position;
        }
        Self(items)
    }

    /// The items, oldest first.
    pub fn all(&self) -> &[DroppedItem] {
        &self.0
    }

    /// Adds an item, dropping the oldest if there are too many.
    pub fn spawn(&mut self, item: DroppedItem) {
        if self.0.len() >= MOST {
            self.0.remove(0);
        }
        self.0.push(item);
    }

    /// Moves every item on a tick, joins stacks that have come together, and lets the
    /// player pick up what's within reach.
    ///
    /// * `block`: The block at a cell, or `None` if it isn't loaded: an item there waits.
    /// * `eye`: The player's eye.
    /// * `hotbar`: What the player carries.
    pub fn tick(
        &mut self,
        block: impl Fn([i32; 3]) -> Option<BlockId>,
        eye: [f32; 3],
        hotbar: &mut Hotbar,
    ) {
        for item in &mut self.0 {
            item.previous = item.position;
            if block(cell(item.position)).is_none() {
                continue;
            }
            item.age += 1;
            item.delay = item.delay.saturating_sub(1);
            step(item, &block);
        }
        self.merge();
        for item in &mut self.0 {
            let [x, y, z] = std::array::from_fn(|i| item.position[i] - eye[i]);
            let near = x.hypot(z) <= REACH_ACROSS && (-REACH_DOWN..=REACH_UP).contains(&y);
            if near && item.delay == 0 {
                item.stack.count = hotbar.add(item.stack);
            }
        }
        self.0
            .retain(|item| item.stack.count > 0 && item.age < LIFETIME);
    }

    /// Puts stacks of one item that are close together into the older one.
    fn merge(&mut self) {
        for i in 0..self.0.len() {
            for j in i + 1..self.0.len() {
                let (a, b) = (self.0[i], self.0[j]);
                let close = (0..3).all(|k| (a.position[k] - b.position[k]).abs() < MERGE);
                if a.stack.item == b.stack.item
                    && close
                    && a.stack.count > 0
                    && a.stack.count + b.stack.count <= MAX_STACK
                {
                    self.0[i].stack.count += b.stack.count;
                    self.0[i].delay = a.delay.max(b.delay);
                    self.0[j].stack.count = 0;
                }
            }
        }
        self.0.retain(|item| item.stack.count > 0);
    }
}

/// One tick of an item's movement.
fn step(item: &mut DroppedItem, block: &impl Fn([i32; 3]) -> Option<BlockId>) {
    // Unloaded counts as solid: nothing falls into what isn't there yet.
    let solid = |p: [f32; 3]| block(cell(p)).is_none_or(holds);
    // Something's been put where it is: up and out.
    if solid(item.position) {
        item.position[1] = item.position[1].floor() + 1.0 + REST;
        item.velocity = [0.0; 3];
        return;
    }
    let wet = block(cell(item.position)).is_some_and(|b| b.liquid().is_some());
    if wet {
        item.velocity[1] += BUOYANCY;
    } else {
        item.velocity[1] -= GRAVITY;
    }
    // A floating item bobs just out of the water, so feel for a river under it too.
    let [x, y, z] = item.position;
    let current = [[x, y, z], [x, y - 2.0 * REST, z]]
        .into_iter()
        .find_map(|p| block(cell(p)).and_then(river_current));
    if let Some(current) = current {
        for (axis, speed) in [0, 2].into_iter().zip(current) {
            let per_tick = speed / TICKS_PER_SECOND as f32;
            item.velocity[axis] += (per_tick - item.velocity[axis]) * CURRENT_PULL;
        }
    }
    let mut grounded = false;
    for axis in [1, 0, 2] {
        let mut next = item.position;
        next[axis] += item.velocity[axis];
        // The floor is felt for by the item's underside.
        let mut probe = next;
        if axis == 1 && item.velocity[1] <= 0.0 {
            probe[1] -= REST;
        }
        if solid(probe) {
            if axis == 1 && item.velocity[1] <= 0.0 {
                item.position[1] = probe[1].floor() + 1.0 + REST;
                grounded = true;
            }
            item.velocity[axis] = 0.0;
        } else {
            item.position = next;
        }
    }
    let drag = if wet { WATER_DRAG } else { AIR_DRAG };
    item.velocity[1] *= drag;
    // A river sets the speed along the ground itself.
    if current.is_none() {
        item.velocity[0] *= drag;
        item.velocity[2] *= drag;
    }
    if grounded && current.is_none() {
        item.velocity[0] *= FRICTION;
        item.velocity[2] *= FRICTION;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use worldgen::{flow::Flow, fluid::Fluid};

    /// Stone below y 10, air above, everything loaded.
    fn floor(cell: [i32; 3]) -> Option<BlockId> {
        Some(if cell[1] < 10 {
            BlockId::Stone
        } else {
            BlockId::Air
        })
    }

    fn stone(count: u8) -> ItemStack {
        ItemStack {
            item: BlockId::Stone,
            count,
        }
    }

    /// Far from anywhere the tests put items.
    const AWAY: [f32; 3] = [100.0, 100.0, 100.0];

    fn run(items: &mut DroppedItems, ticks: u32, eye: [f32; 3], hotbar: &mut Hotbar) {
        for _ in 0..ticks {
            items.tick(floor, eye, hotbar);
        }
    }

    #[test]
    fn an_item_falls_to_the_ground_and_rests_on_it() {
        let mut items = DroppedItems::default();
        items.spawn(DroppedItem::new(
            stone(1),
            [0.5, 14.0, 0.5],
            [0.05, 0.0, 0.0],
            0,
        ));
        run(&mut items, 100, AWAY, &mut Hotbar::default());
        let item = items.all()[0];
        assert_eq!(item.position[1], 10.0 + REST);
        assert!(item.velocity[0].abs() < 1e-3, "{item:?}");
    }

    #[test]
    fn an_item_floats_up_through_water() {
        let mut items = DroppedItems::default();
        items.spawn(DroppedItem::new(stone(1), [0.5, 2.5, 0.5], [0.0; 3], 0));
        let water = |c: [i32; 3]| {
            Some(match c[1] {
                ..0 => BlockId::Stone,
                0..8 => BlockId::Water(Fluid::Fresh),
                _ => BlockId::Air,
            })
        };
        for _ in 0..300 {
            items.tick(water, AWAY, &mut Hotbar::default());
        }
        assert!((items.all()[0].position[1] - 8.0).abs() < 0.3);
    }

    #[test]
    fn a_river_carries_an_item_along() {
        let river = |c: [i32; 3]| {
            Some(match c[1] {
                ..0 => BlockId::Stone,
                0..8 => BlockId::Water(Fluid::River(Flow::E)),
                _ => BlockId::Air,
            })
        };
        let mut items = DroppedItems::default();
        items.spawn(DroppedItem::new(stone(1), [0.5, 7.8, 0.5], [0.0; 3], 0));
        for _ in 0..100 {
            items.tick(river, AWAY, &mut Hotbar::default());
        }
        // Five seconds at 5 blocks a second, less the time taken to get going.
        let x = items.all()[0].position[0];
        assert!((21.0..26.0).contains(&x), "{x}");
    }

    #[test]
    fn an_item_close_by_is_picked_up_once_its_delay_is_over() {
        let mut items = DroppedItems::default();
        items.spawn(DroppedItem::new(stone(3), [0.5, 10.2, 0.5], [0.0; 3], 10));
        let mut hotbar = Hotbar::default();
        run(&mut items, 9, [0.5, 11.6, 0.5], &mut hotbar);
        assert_eq!(hotbar, Hotbar::default());
        run(&mut items, 1, [0.5, 11.6, 0.5], &mut hotbar);
        assert_eq!(hotbar.0[0], Some(stone(3)));
        assert!(items.all().is_empty());
    }

    #[test]
    fn stacks_that_meet_become_one() {
        let mut items = DroppedItems::default();
        items.spawn(DroppedItem::new(stone(3), [0.5, 10.2, 0.5], [0.0; 3], 0));
        items.spawn(DroppedItem::new(stone(4), [0.9, 10.2, 0.5], [0.0; 3], 0));
        run(&mut items, 1, AWAY, &mut Hotbar::default());
        assert_eq!(items.all().len(), 1);
        assert_eq!(items.all()[0].stack, stone(7));
    }

    #[test]
    fn an_item_goes_in_time_but_waits_where_nothing_is_loaded() {
        let mut items = DroppedItems::default();
        items.spawn(DroppedItem::new(stone(1), [0.5, 10.2, 0.5], [0.0; 3], 0));
        for _ in 0..LIFETIME + 1 {
            items.tick(|_| None, AWAY, &mut Hotbar::default());
        }
        assert_eq!(items.all()[0].age, 0);
        run(&mut items, LIFETIME, AWAY, &mut Hotbar::default());
        assert!(items.all().is_empty());
    }
}
