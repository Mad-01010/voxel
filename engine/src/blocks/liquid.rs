//! Water and lava as the things that flow: what fills a cell, and how deep. A cell of plain
//! liquid is a block ([`crate::blocks::BlockId::Water`], `FlowingWater`, `Lava`,
//! `FlowingLava`), and [`crate::blocks::BlockId::liquid`] reads it as one of these; a block can
//! hold still water as well, which is one of these too.
//!
//! What they do, and when, is `crate::world::flow`; what they look like is the mesher's. Must
//! not depend on either.

use worldgen::fluid::Fluid;

use super::BlockId;

/// The level of liquid falling from the cell above: as deep as still, and it spreads as still
/// liquid does when it lands.
pub const FALLING: u8 = 8;

/// The depth of a full cell, in levels.
pub const FULL: u8 = 8;

/// What a liquid is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Liquid {
    /// Water, of one of worldgen's kinds.
    Water(Fluid),
    /// Lava.
    Lava,
}

impl Liquid {
    /// Whether two liquids run together: any water with any water, and lava with lava
    /// (`Fluid.isSame`, which TFC makes true between all its waters).
    ///
    /// * `other`: The other liquid.
    pub fn mixes_with(self, other: Liquid) -> bool {
        (self == Liquid::Lava) == (other == Liquid::Lava)
    }

    /// How many levels it loses for every block it runs.
    pub fn drop_off(self) -> u8 {
        match self {
            Liquid::Water(_) => 1,
            Liquid::Lava => 2,
        }
    }

    /// How many blocks away it can tell there's a way down.
    pub fn slope_reach(self) -> u32 {
        match self {
            Liquid::Water(_) => 4,
            Liquid::Lava => 2,
        }
    }

    /// How long it takes to move a block, in game ticks (20 a second).
    pub fn delay(self) -> u64 {
        match self {
            Liquid::Water(_) => 5,
            Liquid::Lava => 30,
        }
    }
}

/// The liquid in a cell, and how much of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiquidState {
    /// What it is.
    pub liquid: Liquid,
    /// `None` if it's still (a source, as Minecraft calls it: it never runs dry). Otherwise
    /// its level, 1 to 7, or [`FALLING`].
    pub level: Option<u8>,
}

impl LiquidState {
    /// Still liquid.
    ///
    /// * `liquid`: What it is.
    pub fn still(liquid: Liquid) -> Self {
        Self {
            liquid,
            level: None,
        }
    }

    /// Liquid on the move. What runs out of a river is fresh water.
    ///
    /// * `liquid`: What it is.
    /// * `level`: How deep, 1 to 7, or [`FALLING`].
    pub fn flowing(liquid: Liquid, level: u8) -> Self {
        let liquid = match liquid {
            Liquid::Water(Fluid::River(_)) => Liquid::Water(Fluid::Fresh),
            other => other,
        };
        Self {
            liquid,
            level: Some(level),
        }
    }

    /// Whether it's still.
    pub fn is_still(self) -> bool {
        self.level.is_none()
    }

    /// Whether it's falling from the cell above.
    pub fn is_falling(self) -> bool {
        self.level == Some(FALLING)
    }

    /// How deep it is in its cell, 1 to [`FULL`].
    pub fn amount(self) -> u8 {
        self.level.unwrap_or(FULL)
    }

    /// The block that is this liquid and nothing else.
    pub fn block(self) -> BlockId {
        match (self.liquid, self.level) {
            (Liquid::Water(fluid), None) => BlockId::Water(fluid),
            (Liquid::Water(fluid), Some(level)) => BlockId::FlowingWater(fluid, level),
            (Liquid::Lava, None) => BlockId::Lava,
            (Liquid::Lava, Some(level)) => BlockId::FlowingLava(level),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use worldgen::flow::Flow;

    #[test]
    fn a_liquid_and_its_block_say_the_same() {
        for liquid in [
            Liquid::Water(Fluid::Fresh),
            Liquid::Water(Fluid::Spring),
            Liquid::Lava,
        ] {
            for state in [
                LiquidState::still(liquid),
                LiquidState::flowing(liquid, 3),
                LiquidState::flowing(liquid, FALLING),
            ] {
                assert_eq!(state.block().liquid(), Some(state));
            }
        }
        assert_eq!(BlockId::Stone.liquid(), None);
    }

    #[test]
    fn a_river_runs_out_as_fresh_water() {
        let river = Liquid::Water(Fluid::River(Flow::N));
        let out = LiquidState::flowing(river, 7);
        assert_eq!(out.block(), BlockId::FlowingWater(Fluid::Fresh, 7));
    }

    #[test]
    fn waters_mix_and_lava_keeps_to_itself() {
        let [fresh, salt] = [Fluid::Fresh, Fluid::Salt].map(Liquid::Water);
        assert!(fresh.mixes_with(salt));
        assert!(Liquid::Lava.mixes_with(Liquid::Lava));
        assert!(!fresh.mixes_with(Liquid::Lava) && !Liquid::Lava.mixes_with(salt));
    }
}
