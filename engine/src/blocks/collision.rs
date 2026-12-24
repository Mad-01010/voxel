//! What a body bumps into: the boxes of each block that are solid to walk against
//! (Minecraft's `getCollisionShape`, following TFC's block classes).
//!
//! This is not the block's mesh: tall grass is drawn but walked through, and a saguaro's
//! boxes are simpler than its model. Must not depend on the world, rendering or the game.

use std::ops::Deref;

use worldgen::{
    decoration::ThinSpike,
    direction::Directions,
    plants::{KelpPart, table::ColumnPlant},
    rock::{RockForm, SpikePart},
};

use crate::blocks::BlockId;

/// An axis-aligned box inside one cell, in block units: `[0, 0, 0]` is the cell's lowest
/// corner and `[1, 1, 1]` its highest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    /// The lowest corner, `[x, y, z]`.
    pub min: [f32; 3],
    /// The highest corner.
    pub max: [f32; 3],
}

/// The most boxes any block has: a pipe's core and six arms.
const MOST: usize = 7;

/// A block's collision boxes: a small list kept on the stack, so asking for them (many
/// times a step) never allocates. It dereferences to a slice, so it can be looped over.
#[derive(Clone, Copy, Debug)]
pub struct Boxes {
    boxes: [Aabb; MOST],
    len: usize,
}

impl Boxes {
    /// No boxes: the block is walked through.
    const NONE: Boxes = Boxes {
        boxes: [Aabb {
            min: [0.0; 3],
            max: [0.0; 3],
        }; MOST],
        len: 0,
    };

    /// Adds a box, given in sixteenths of a block, as TFC's Java gives them.
    ///
    /// * `from`: The lowest corner.
    /// * `to`: The highest corner.
    fn push(&mut self, from: [f32; 3], to: [f32; 3]) {
        self.boxes[self.len] = Aabb {
            min: from.map(|v| v / 16.0),
            max: to.map(|v| v / 16.0),
        };
        self.len += 1;
    }
}

impl Deref for Boxes {
    type Target = [Aabb];

    fn deref(&self) -> &[Aabb] {
        &self.boxes[..self.len]
    }
}

/// One box, in sixteenths.
fn one(from: [f32; 3], to: [f32; 3]) -> Boxes {
    let mut boxes = Boxes::NONE;
    boxes.push(from, to);
    boxes
}

/// A square post up the middle of the cell, `width` sixteenths wide, to `height`.
fn post(width: f32, height: f32) -> Boxes {
    let edge = (16.0 - width) / 2.0;
    one([edge, 0.0, edge], [16.0 - edge, height, 16.0 - edge])
}

/// Minecraft's `PipeBlock` shape: a cube in the middle, and an arm from it to each face in
/// `joins`.
///
/// * `radius`: Half the core's width, in sixteenths.
/// * `joins`: The directions it has arms in.
fn pipe(radius: f32, joins: Directions) -> Boxes {
    let (low, high) = (8.0 - radius, 8.0 + radius);
    let mut boxes = one([low; 3], [high; 3]);
    for direction in joins.iter() {
        let offset = direction.offset();
        let from = std::array::from_fn(|i| match offset[i] {
            -1 => 0.0,
            1 => high,
            _ => low,
        });
        let to = std::array::from_fn(|i| match offset[i] {
            -1 => low,
            1 => 16.0,
            _ => high,
        });
        boxes.push(from, to);
    }
    boxes
}

impl BlockId {
    /// The boxes of this block that bodies can't pass through, in its own cell.
    ///
    /// Departures from TFC: powder snow is solid (you don't sink in), snowy krummholz has
    /// no slab of snow at its foot, and bamboo isn't nudged off the middle of its cell.
    pub fn collision_boxes(self) -> Boxes {
        let full = || one([0.0; 3], [16.0; 3]);
        match self {
            // Lava is drawn as a solid block, but it's a liquid.
            _ if self.liquid().is_some() => Boxes::NONE,
            // Minecraft's `SnowLayerBlock`: one layer less than what's drawn, so a single
            // layer is walked over as if it weren't there.
            BlockId::SnowLayers(layers) => match layers.saturating_sub(1) {
                0 => Boxes::NONE,
                solid => one([0.0; 3], [16.0, f32::from(solid) * 2.0, 16.0]),
            },
            BlockId::Rock(_, RockForm::Spike(part)) => post(
                match part {
                    SpikePart::Base => 12.0,
                    SpikePart::Middle => 8.0,
                    SpikePart::Tip => 4.0,
                },
                16.0,
            ),
            BlockId::Calcite(shape) | BlockId::Icicle(shape) => match shape {
                ThinSpike::Pillar => post(12.0, 16.0),
                ThinSpike::Tip => {
                    let mut boxes = one([2.0, 5.0, 2.0], [14.0, 16.0, 14.0]);
                    boxes.push([4.0, 2.0, 4.0], [12.0, 5.0, 12.0]);
                    boxes
                }
            },
            BlockId::Krummholz(_, tip) | BlockId::SnowyKrummholz(_, tip) => {
                if tip {
                    post(3.0, 12.0)
                } else {
                    post(4.0, 16.0)
                }
            }
            BlockId::FruitBranch(_, joins) => pipe(4.0, joins),
            BlockId::Saguaro(joins) => pipe(5.0, joins),
            // The two young stages of a banana are a trunk; the grown one is all leaves.
            BlockId::Banana(0) => post(8.0, 16.0),
            BlockId::Banana(1) => post(6.0, 16.0),
            BlockId::ColumnPlant(ColumnPlant::TreeFern | ColumnPlant::Cycad, part) => match part {
                KelpPart::Body => post(14.0, 16.0),
                KelpPart::Head => post(8.0, 15.0),
            },
            BlockId::Bamboo(..) => post(3.0, 16.0),
            // A full block that's drawn with holes in it.
            BlockId::TreeRoots => full(),
            // Every other block is either a full cube or walked through: leaves, plants,
            // loose rocks, sticks, fallen leaves, corals and the rest.
            _ if self.is_opaque() => full(),
            _ => Boxes::NONE,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use worldgen::{direction::Direction, fluid::Fluid, rock::Rock, wood::Wood, wood::WoodPart};

    #[test]
    fn solid_blocks_fill_their_cell_and_liquids_dont() {
        for block in [BlockId::Stone, BlockId::GRASS, BlockId::TreeRoots] {
            let boxes = block.collision_boxes();
            assert_eq!(boxes.len(), 1, "{block:?}");
            assert_eq!(boxes[0].max, [1.0; 3]);
        }
        for block in [
            BlockId::Air,
            BlockId::Lava,
            BlockId::Water(Fluid::Salt),
            BlockId::TallGrass,
            BlockId::Wood(Wood::Oak, WoodPart::Leaves),
            BlockId::Wood(Wood::Oak, WoodPart::Twig),
        ] {
            assert!(block.collision_boxes().is_empty(), "{block:?}");
        }
    }

    #[test]
    fn snow_is_solid_one_layer_less_than_it_looks() {
        assert!(BlockId::SnowLayers(1).collision_boxes().is_empty());
        assert_eq!(BlockId::SnowLayers(5).collision_boxes()[0].max[1], 0.5);
    }

    #[test]
    fn a_branch_has_its_core_and_an_arm_each_way_it_joins() {
        let joins: Directions = [Direction::Down, Direction::East].into_iter().collect();
        let boxes = BlockId::Saguaro(joins).collision_boxes();
        assert_eq!(boxes.len(), 3);
        assert_eq!(boxes[1].min[1], 0.0, "the arm down reaches the floor");
        assert_eq!(boxes[2].max[0], 1.0, "the arm east reaches that face");
    }

    #[test]
    fn every_box_of_every_block_is_inside_its_cell_and_the_right_way_out() {
        let all_spikes = SpikePart::ALL.map(|p| BlockId::Rock(Rock::Granite, RockForm::Spike(p)));
        for block in BlockId::all().chain(all_spikes) {
            for b in block.collision_boxes().iter() {
                for i in 0..3 {
                    assert!(0.0 <= b.min[i] && b.min[i] < b.max[i] && b.max[i] <= 1.0);
                }
            }
        }
    }
}
