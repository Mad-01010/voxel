//! Items: what's carried ([`Hotbar`]), what breaking a block gives ([`drops`]) and what's
//! lying about ([`dropped`]). An item is a block (there's nothing else to hold yet). Pure:
//! no window, wgpu or world.

pub mod dropped;
pub mod drops;

use serde::{Deserialize, Serialize};

use crate::blocks::BlockId;

/// The tool to show beside the tooltip's tick: what's in hand, if the block has to be broken
/// with a tool to give anything and that's one that will do.
///
/// * `_held`: What's in hand.
/// * `_block`: The block looked at.
///
/// Returns `None` for now: there are no tools yet, so nothing in hand qualifies. This is
/// the place to say what does once there are.
pub fn needed_tool(_held: Option<BlockId>, _block: BlockId) -> Option<BlockId> {
    None
}

/// The most of one item that goes in a slot.
pub const MAX_STACK: u8 = 64;

/// How many slots the hotbar has.
pub const HOTBAR_SLOTS: usize = 9;

/// How the game treats blocks and items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GameMode {
    /// Breaking drops items, and placing uses them up.
    #[default]
    Survival,
    /// Blocks break at once and drop nothing, stacks don't run out, the middle button picks
    /// blocks, and a double tap of Space flies.
    Creative,
}

impl GameMode {
    /// The other mode.
    pub fn toggled(self) -> GameMode {
        match self {
            GameMode::Survival => GameMode::Creative,
            GameMode::Creative => GameMode::Survival,
        }
    }
}

/// Some of one item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemStack {
    /// The block.
    pub item: BlockId,
    /// How many, 1 to [`MAX_STACK`].
    pub count: u8,
}

/// The nine slots the player carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotbar(pub [Option<ItemStack>; HOTBAR_SLOTS]);

impl Hotbar {
    /// Takes in as many of a stack as there's room for: first onto slots already holding
    /// that item, then into empty ones, leftmost first.
    ///
    /// * `stack`: What's offered.
    ///
    /// Returns how many didn't fit.
    pub fn add(&mut self, stack: ItemStack) -> u8 {
        let mut left = stack.count;
        for slot in self.0.iter_mut().flatten() {
            if slot.item == stack.item {
                let moved = left.min(MAX_STACK.saturating_sub(slot.count));
                slot.count += moved;
                left -= moved;
            }
        }
        for slot in &mut self.0 {
            if left > 0 && slot.is_none() {
                let moved = left.min(MAX_STACK);
                *slot = Some(ItemStack {
                    item: stack.item,
                    count: moved,
                });
                left -= moved;
            }
        }
        left
    }

    /// Takes some out of a slot, emptying it if that's the last of them.
    ///
    /// * `slot`: Which slot, 0 to 8.
    /// * `count`: How many to take at most.
    ///
    /// Returns what was taken, or `None` if the slot was empty.
    pub fn take(&mut self, slot: usize, count: u8) -> Option<ItemStack> {
        let held = self.0[slot]?;
        let taken = count.min(held.count);
        self.0[slot] = (held.count > taken).then(|| ItemStack {
            count: held.count - taken,
            ..held
        });
        (taken > 0).then_some(ItemStack {
            item: held.item,
            count: taken,
        })
    }

    /// The first slot holding an item.
    ///
    /// * `item`: The item.
    pub fn slot_of(&self, item: BlockId) -> Option<usize> {
        self.0
            .iter()
            .position(|slot| slot.is_some_and(|stack| stack.item == item))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stone(count: u8) -> ItemStack {
        ItemStack {
            item: BlockId::Stone,
            count,
        }
    }

    #[test]
    fn like_items_stack_before_an_empty_slot_is_used() {
        let mut hotbar = Hotbar::default();
        hotbar.0[3] = Some(stone(60));
        assert_eq!(hotbar.add(stone(10)), 0);
        assert_eq!(hotbar.0[3], Some(stone(64)));
        assert_eq!(hotbar.0[0], Some(stone(6)));
    }

    #[test]
    fn a_full_hotbar_gives_back_what_it_cant_hold() {
        let mut hotbar = Hotbar([Some(stone(64)); HOTBAR_SLOTS]);
        hotbar.0[8] = Some(stone(63));
        assert_eq!(hotbar.add(stone(5)), 4);
    }

    #[test]
    fn taking_the_last_one_empties_the_slot() {
        let mut hotbar = Hotbar::default();
        hotbar.add(stone(2));
        assert_eq!(hotbar.take(0, 1), Some(stone(1)));
        assert_eq!(hotbar.take(0, 64), Some(stone(1)));
        assert_eq!(hotbar.0[0], None);
        assert_eq!(hotbar.take(0, 1), None);
    }
}
