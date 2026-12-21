//! Tree blocks: TFC's 20 kinds of wood, and the parts of a tree.

use serde::{Deserialize, Serialize};

/// A kind of tree, and so of wood (TFC's `Wood`, in its order). Mangrove grows only in
/// salt marshes, in its own forest; the rest in the forest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Wood {
    Acacia,
    Ash,
    Aspen,
    Birch,
    Blackwood,
    Chestnut,
    DouglasFir,
    Hickory,
    Kapok,
    Mangrove,
    Maple,
    Oak,
    Palm,
    Pine,
    Rosewood,
    Sequoia,
    Spruce,
    Sycamore,
    WhiteCedar,
    Willow,
}

impl Wood {
    /// Every wood, in declaration order (so `Wood::ALL[w as usize] == w`).
    pub const ALL: [Wood; 20] = [
        Wood::Acacia,
        Wood::Ash,
        Wood::Aspen,
        Wood::Birch,
        Wood::Blackwood,
        Wood::Chestnut,
        Wood::DouglasFir,
        Wood::Hickory,
        Wood::Kapok,
        Wood::Mangrove,
        Wood::Maple,
        Wood::Oak,
        Wood::Palm,
        Wood::Pine,
        Wood::Rosewood,
        Wood::Sequoia,
        Wood::Spruce,
        Wood::Sycamore,
        Wood::WhiteCedar,
        Wood::Willow,
    ];

    /// TFC's name for it, as in `tfc:wood/log/<name>` and the texture file names.
    pub fn name(self) -> &'static str {
        match self {
            Wood::Acacia => "acacia",
            Wood::Ash => "ash",
            Wood::Aspen => "aspen",
            Wood::Birch => "birch",
            Wood::Blackwood => "blackwood",
            Wood::Chestnut => "chestnut",
            Wood::DouglasFir => "douglas_fir",
            Wood::Hickory => "hickory",
            Wood::Kapok => "kapok",
            Wood::Mangrove => "mangrove",
            Wood::Maple => "maple",
            Wood::Oak => "oak",
            Wood::Palm => "palm",
            Wood::Pine => "pine",
            Wood::Rosewood => "rosewood",
            Wood::Sequoia => "sequoia",
            Wood::Spruce => "spruce",
            Wood::Sycamore => "sycamore",
            Wood::WhiteCedar => "white_cedar",
            Wood::Willow => "willow",
        }
    }

    /// Whether it's a conifer: evergreen, its leaves the same colour all year (TFC's
    /// `Wood.isConifer`).
    pub fn is_conifer(self) -> bool {
        matches!(
            self,
            Wood::DouglasFir | Wood::Pine | Wood::Sequoia | Wood::Spruce | Wood::WhiteCedar
        )
    }

    /// Its row in TFC's autumn colour map (`foliage_fall.png`): which colours its leaves
    /// turn (TFC's `Wood.autumnIndex`). Conifers have 0, but never turn.
    pub const fn autumn_index(self) -> u8 {
        match self {
            Wood::Acacia => 210,
            Wood::Ash => 10,
            Wood::Aspen => 250,
            Wood::Birch => 145,
            Wood::Blackwood => 80,
            Wood::Chestnut => 40,
            Wood::Hickory => 230,
            Wood::Kapok => 30,
            Wood::Mangrove => 100,
            Wood::Maple => 0,
            Wood::Oak => 120,
            Wood::Palm => 255,
            Wood::Rosewood => 170,
            Wood::Sycamore => 200,
            Wood::Willow => 225,
            Wood::DouglasFir | Wood::Pine | Wood::Sequoia | Wood::Spruce | Wood::WhiteCedar => 0,
        }
    }

    /// The wood with this TFC name, if there is one.
    pub fn from_name(name: &str) -> Option<Wood> {
        Wood::ALL.into_iter().find(|w| w.name() == name)
    }
}

/// Which way a log's grain runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Axis {
    X,
    Y,
    Z,
}

/// A part of a tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WoodPart {
    /// A log (TFC's `wood/log`): bark on the sides, rings on the two ends its axis
    /// points through.
    Log(Axis),
    /// Bark on every side (TFC's `wood/wood`). TFC draws these as branches joining
    /// diagonally (their `branch_direction`); here they're plain blocks for now.
    Bark,
    /// Leaves (TFC's `wood/leaves`).
    Leaves,
    /// A twig lying on the ground (TFC's `wood/twig`).
    Twig,
}

/// The most layers of fallen leaves in one block.
pub const MAX_FALLEN_LEAVES: u8 = 7;

/// How many layers deep a drift of fallen leaves is (`TerrainBlock::FallenLeaves`), 1
/// to 7. Eight layers would be a full block of leaves.
///
/// An enum, not a `u8`, so the compiler knows only seven values are used: the spare
/// values give it room to store which kind of block it is, so the engine's blocks stay
/// three bytes (the same way `Option<&T>` costs nothing over `&T`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum Layers {
    One = 1,
    Two,
    Three,
    Four,
    Five,
    Six,
    Seven,
}

impl Layers {
    /// Every depth, shallowest first.
    pub const ALL: [Layers; MAX_FALLEN_LEAVES as usize] = [
        Layers::One,
        Layers::Two,
        Layers::Three,
        Layers::Four,
        Layers::Five,
        Layers::Six,
        Layers::Seven,
    ];

    /// How many layers: 1 to 7.
    pub fn count(self) -> u8 {
        self as u8
    }

    /// The depth with this many layers, clamped to 1 to 7.
    pub fn from_count(count: u8) -> Layers {
        Layers::ALL[(count.clamp(1, MAX_FALLEN_LEAVES) - 1) as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_is_in_declaration_order() {
        for (i, w) in Wood::ALL.into_iter().enumerate() {
            assert_eq!(w as usize, i);
        }
    }

    #[test]
    fn names_round_trip() {
        for w in Wood::ALL {
            assert_eq!(Wood::from_name(w.name()), Some(w));
        }
        assert_eq!(Wood::from_name("mangrove"), Some(Wood::Mangrove));
        assert_eq!(Wood::from_name("cypress"), None);
    }

    #[test]
    fn layers_count_from_one_to_seven() {
        for (i, layers) in Layers::ALL.into_iter().enumerate() {
            assert_eq!(layers.count() as usize, i + 1);
            assert_eq!(Layers::from_count(layers.count()), layers);
        }
        assert_eq!(Layers::from_count(0), Layers::One);
        assert_eq!(Layers::from_count(200), Layers::Seven);
        assert_eq!(
            std::mem::size_of::<Option<Layers>>(),
            1,
            "spare values to spare"
        );
        assert_eq!(std::mem::size_of::<WoodPart>(), 1);
    }

    #[test]
    fn five_conifers() {
        let conifers: Vec<Wood> = Wood::ALL.into_iter().filter(|w| w.is_conifer()).collect();
        assert_eq!(
            conifers,
            [
                Wood::DouglasFir,
                Wood::Pine,
                Wood::Sequoia,
                Wood::Spruce,
                Wood::WhiteCedar
            ]
        );
    }
}
