//! How long blocks take to break: what each is made of, how hard it is, and what a tool
//! does about it. Pure data and arithmetic; knows nothing about input, time or rendering,
//! so the game decides when a block is being broken and this only says how long it takes.
//!
//! The cost of breaking a block is `seconds / tool speed`. Both halves are meant to be
//! changed: a block's hardness is a number in [`BlockId::break_cost`], and a better tool is
//! a [`Tool`] with a bigger speed for the materials it's good at.

use worldgen::{rock::RockForm, wood::WoodPart};

use crate::blocks::{BlockId, RenderLayer};

/// What a block is made of, as far as tools care: each tool has a speed for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Material {
    /// Things that come away at a touch: plants, flowers, loose stones, sticks.
    Plant,
    /// Dirt, grass, sand, gravel, clay, peat and snow: what a shovel is for.
    Soil,
    /// Logs, bark and roots: what an axe is for.
    Wood,
    /// Leaves.
    Leaves,
    /// Ice.
    Ice,
    /// Rock, ore and everything as hard: what a pickaxe is for.
    Stone,
}

impl Material {
    /// How many materials there are.
    pub const COUNT: usize = 6;

    /// Every material, in the order of the tools' speed tables.
    #[cfg(test)]
    pub const ALL: [Material; Material::COUNT] = [
        Material::Plant,
        Material::Soil,
        Material::Wood,
        Material::Leaves,
        Material::Ice,
        Material::Stone,
    ];

    /// This material's place in a speed table.
    const fn index(self) -> usize {
        self as usize
    }
}

/// What it takes to break one kind of block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreakCost {
    /// What the block is made of: picks which of a tool's speeds applies.
    pub material: Material,
    /// How long it takes with bare hands, in seconds. 0 breaks the moment it's clicked.
    pub seconds: f32,
}

/// What the player breaks blocks with: a speed for each material, as a multiplier on the
/// bare-hand time. A better pickaxe is a [`Tool`] with a bigger [`Material::Stone`] speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tool {
    /// The speed for each material, indexed by [`Material::ALL`]'s order. 1 is bare hands,
    /// 2 takes half the time.
    speeds: [f32; Material::COUNT],
}

impl Tool {
    /// Bare hands: every material at its listed time.
    pub const HAND: Tool = Tool {
        speeds: [1.0; Material::COUNT],
    };

    /// This tool, but with a different speed for one material.
    ///
    /// * `material`: The material to change.
    /// * `speed`: The new multiplier on the bare-hand speed: above 1 is faster. Must be
    ///   above 0 (a speed of 0 would never break anything).
    ///
    /// Returns the changed tool.
    ///
    /// # Panics
    /// If `speed` isn't above 0.
    // Nothing builds a tool yet: the game's only one is `Tool::HAND`. This is how tiers are made.
    #[allow(dead_code)]
    pub const fn with_speed(mut self, material: Material, speed: f32) -> Tool {
        assert!(speed > 0.0, "a tool's speed must be above 0");
        self.speeds[material.index()] = speed;
        self
    }

    /// How fast the tool works on a material, as a multiplier on the bare-hand speed.
    ///
    /// * `material`: The material.
    pub fn speed(&self, material: Material) -> f32 {
        self.speeds[material.index()]
    }

    /// How long this tool takes to break a block.
    ///
    /// * `cost`: The block's cost (see [`BlockId::break_cost`]).
    ///
    /// Returns the time in seconds: the bare-hand time over this tool's speed for the
    /// block's material. 0 stays 0.
    pub fn seconds_for(&self, cost: BreakCost) -> f32 {
        cost.seconds / self.speed(cost.material)
    }
}

impl BlockId {
    /// What it takes to break this block, or `None` if it can't be broken: air, and water
    /// and lava, which aren't broken but pushed aside.
    ///
    /// Times are for bare hands, in seconds, near Minecraft's. Rock is very slow barehanded
    /// (as in TerraFirmaCraft, where you need a tool), so a pickaxe's speed matters most.
    /// Anything not listed is by what it's drawn as: see-through plants come away at once,
    /// full blocks count as stone.
    pub fn break_cost(self) -> Option<BreakCost> {
        use BlockId::*;
        use Material as M;
        let (material, seconds) = match self {
            Air => return None,
            _ if self.liquid().is_some() => return None,
            // Loose ground.
            Soil(..) | Peat | PeatGrass | Kaolin(_) => (M::Soil, 0.75),
            Sand | YellowSand | RedSand | BrownSand | WhiteSand | PinkSand | BlackSand
            | GreenSand => (M::Soil, 0.75),
            Gravel => (M::Soil, 0.9),
            Snow => (M::Soil, 0.2),
            // One layer comes off at a time.
            SnowLayers(_) => (M::Soil, 0.15),
            PowderSnow => (M::Soil, 0.25),
            FallenLeaves(..) => (M::Plant, 0.0),
            // Ice.
            Ice | FrozenWater | SeaIce => (M::Ice, 0.75),
            Icicle(_) => (M::Ice, 0.5),
            // Wood.
            Wood(_, WoodPart::Log(_) | WoodPart::Bark) => (M::Wood, 3.0),
            Wood(_, WoodPart::Leaves) | FruitLeaves(_) => (M::Leaves, 0.3),
            Wood(_, WoodPart::Twig) => (M::Plant, 0.0),
            TreeRoots => (M::Wood, 1.5),
            Bamboo(..) => (M::Wood, 0.9),
            Saguaro(_) | SaguaroFruit => (M::Plant, 0.6),
            FruitBranch(..) => (M::Wood, 1.5),
            // Rock and what's as hard.
            Rock(_, form) => match form {
                RockForm::Raw | RockForm::Hardened => (M::Stone, 7.5),
                RockForm::Cobble | RockForm::MossyCobble => (M::Stone, 10.0),
                RockForm::Magma => (M::Stone, 2.5),
                RockForm::Ore(_) => (M::Stone, 15.0),
                RockForm::Spike(_) => (M::Stone, 1.5),
                RockForm::Gravel | RockForm::Deposit(_) => (M::Soil, 0.9),
                RockForm::Loose(_) | RockForm::MossyLoose(_) => (M::Plant, 0.0),
            },
            Stone | HydrothermalVent | CoralBlock(_) => (M::Stone, 7.5),
            Calcite(_) => (M::Stone, 1.5),
            BituminousCoal | Lignite => (M::Stone, 15.0),
            YellowSandstone | RedSandstone | BrownSandstone | WhiteSandstone | PinkSandstone
            | BlackSandstone | GreenSandstone => (M::Stone, 4.0),
            DryMud => (M::Stone, 6.25),
            SaltedEarth => (M::Stone, 3.0),
            Lamp => (M::Stone, 1.5),
            Obsidian => (M::Stone, 250.0),
            // Everything else by how it's drawn.
            _ => match self.render_layer() {
                Some(RenderLayer::Solid) => (M::Stone, 7.5),
                _ => (M::Plant, 0.0),
            },
        };
        Some(BreakCost { material, seconds })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn air_and_liquids_cannot_be_broken() {
        assert_eq!(BlockId::Air.break_cost(), None);
        assert_eq!(BlockId::Lava.break_cost(), None);
        assert_eq!(BlockId::FlowingLava(4).break_cost(), None);
    }

    #[test]
    fn every_other_block_has_a_finite_cost() {
        for block in BlockId::all() {
            match block.break_cost() {
                None => assert!(
                    block == BlockId::Air || block.liquid().is_some(),
                    "{block:?} can't be broken"
                ),
                Some(cost) => assert!(
                    cost.seconds.is_finite() && cost.seconds >= 0.0,
                    "{block:?}: {cost:?}"
                ),
            }
        }
    }

    #[test]
    fn plants_break_at_once_and_rock_takes_a_while() {
        assert_eq!(BlockId::TallGrass.break_cost().unwrap().seconds, 0.0);
        assert_eq!(BlockId::DIRT.break_cost().unwrap().material, Material::Soil);
        assert!(
            BlockId::Stone.break_cost().unwrap().seconds
                > BlockId::DIRT.break_cost().unwrap().seconds
        );
        assert!(
            BlockId::Obsidian.break_cost().unwrap().seconds
                > BlockId::Stone.break_cost().unwrap().seconds
        );
    }

    #[test]
    fn a_tool_divides_the_time_of_the_materials_it_is_good_at() {
        let pickaxe = Tool::HAND.with_speed(Material::Stone, 4.0);
        let stone = BlockId::Stone.break_cost().unwrap();
        let dirt = BlockId::DIRT.break_cost().unwrap();
        assert_eq!(Tool::HAND.seconds_for(stone), stone.seconds);
        assert_eq!(pickaxe.seconds_for(stone), stone.seconds / 4.0);
        assert_eq!(
            pickaxe.seconds_for(dirt),
            dirt.seconds,
            "a pickaxe digs dirt no faster"
        );
    }

    #[test]
    fn instant_blocks_stay_instant_with_any_tool() {
        let tool = Tool::HAND.with_speed(Material::Plant, 0.5);
        let grass = BlockId::TallGrass.break_cost().unwrap();
        assert_eq!(tool.seconds_for(grass), 0.0);
    }

    #[test]
    #[should_panic(expected = "above 0")]
    fn a_tool_that_never_breaks_anything_is_rejected() {
        let _ = Tool::HAND.with_speed(Material::Stone, 0.0);
    }

    #[test]
    fn the_materials_list_matches_the_count() {
        for (i, material) in Material::ALL.into_iter().enumerate() {
            assert_eq!(material.index(), i);
        }
    }
}
