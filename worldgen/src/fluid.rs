//! The kinds of water: those a cell can hold, TFC's `fluid` block state property
//! (`TFCBlockStateProperties.ALL_WATER`: empty, `minecraft:water`, `tfc:salt_water`,
//! `tfc:spring_water`), without the empty value, which is `Option::None` here; and river
//! water (`tfc:river_water`), which flows, and which nothing can hold.
//!
//! A cell of plain water is `TerrainBlock::Water(fluid)`; a block sharing its cell with
//! water (a waterlogged plant) carries its fluid too.
//!
//! Depends only on [`crate::flow`].

use crate::flow::Flow;
use serde::{Deserialize, Serialize};

/// A kind of water, in TFC's order (after its empty value).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Fluid {
    /// Fresh water: rivers, lakes (TFC's `minecraft:water`).
    Fresh,
    /// Sea water (TFC's `tfc:salt_water`).
    Salt,
    /// Hot spring water (TFC's `tfc:spring_water`).
    Spring,
    /// The water of a river where it flows, and which way (TFC's `tfc:river_water`,
    /// with its `flow` property). Fresh, but a fluid of its own: no block can hold it,
    /// so no water plant grows in it.
    River(Flow),
}

impl Fluid {
    /// Every fluid a block can hold, in TFC's order (river water, which none can, isn't
    /// here).
    pub const ALL: [Fluid; 3] = [Fluid::Fresh, Fluid::Salt, Fluid::Spring];

    /// TFC's name for it, as in its fluid ids (`salt_water`).
    pub fn name(self) -> &'static str {
        match self {
            Fluid::Fresh => "water",
            Fluid::Salt => "salt_water",
            Fluid::Spring => "spring_water",
            Fluid::River(_) => "river_water",
        }
    }

    /// Which way it flows: only river water does.
    pub fn flow(self) -> Flow {
        match self {
            Fluid::River(flow) => flow,
            _ => Flow::None,
        }
    }

    /// Whether water of this kind joins up with `other`'s, so no surface shows between
    /// them (Minecraft's `Fluid.isSame`, asked of this fluid). Each kind joins its own,
    /// whatever the flow. River water also joins fresh and salt water
    /// (`RiverWaterFluid.isSame`), but they don't join it back (Minecraft's and TFC's
    /// own fluids only list themselves), so where a river meets a lake, the lake's side
    /// draws the surface between them and the river's doesn't.
    ///
    /// * `other`: The water next to it.
    pub fn joins(self, other: Fluid) -> bool {
        match (self, other) {
            (Fluid::River(_), Fluid::River(_) | Fluid::Fresh | Fluid::Salt) => true,
            (a, b) => a == b,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fluid_is_one_byte_and_so_is_no_fluid() {
        // The niche: `Option<Fluid>` uses an unused value of the byte for `None`.
        assert_eq!(std::mem::size_of::<Fluid>(), 1);
        assert_eq!(std::mem::size_of::<Option<Fluid>>(), 1);
    }

    #[test]
    fn river_water_is_still_one_byte() {
        assert_eq!(std::mem::size_of::<Fluid>(), 1);
        assert_eq!(std::mem::size_of::<Option<Fluid>>(), 1);
        assert_eq!(Fluid::River(Flow::N).flow(), Flow::N);
        assert_eq!(Fluid::Fresh.flow(), Flow::None);
        assert_eq!(Fluid::River(Flow::S).name(), "river_water");
    }

    #[test]
    fn rivers_join_fresh_and_salt_water_but_not_the_other_way() {
        let river = Fluid::River(Flow::E);
        assert!(river.joins(Fluid::River(Flow::W)), "whatever the flow");
        assert!(river.joins(Fluid::Fresh) && river.joins(Fluid::Salt));
        assert!(!river.joins(Fluid::Spring));
        assert!(!Fluid::Fresh.joins(river) && !Fluid::Salt.joins(river));
        assert!(!Fluid::Fresh.joins(Fluid::Salt));
        assert!(Fluid::Salt.joins(Fluid::Salt));
    }

    #[test]
    fn every_fluid_has_its_own_name() {
        let names: std::collections::HashSet<_> = Fluid::ALL.map(Fluid::name).into();
        assert_eq!(names.len(), Fluid::ALL.len());
    }
}
