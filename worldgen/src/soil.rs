//! TFC's soils: eight kinds of earth (its `SoilBlockType.Variant`), each made into
//! several blocks (its `SoilBlockType`): dirt, grass, coarse dirt, clay, clay grass, mud,
//! duff, and the rooted dirt and muddy roots trees' roots grow through.
//!
//! Which soil a column gets depends on its climate (see [`crate::surface`]): aridisol
//! where it's dry, entisol in the cold and temperate wet, oxisol in the hot wet,
//! fluvisol by flooding rivers, andisol on volcanoes. Podzol, alfisol and mollisol come
//! from forest features TFC places later.
//!
//! Depends on nothing else in the crate.

use serde::{Deserialize, Serialize};

/// One of TFC's soils (`SoilBlockType.Variant`), in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Soil {
    /// Young, barely weathered soil: cool and temperate wet ground.
    Entisol,
    /// Desert soil.
    Aridisol,
    /// Deeply weathered red tropical soil.
    Oxisol,
    /// River silt.
    Fluvisol,
    /// Volcanic soil.
    Andisol,
    /// Grey, leached soil under conifers.
    Podzol,
    /// Forest soil.
    Alfisol,
    /// Dark grassland soil.
    Mollisol,
}

impl Soil {
    /// Every soil, in TFC's order: the index is `soil as usize`.
    pub const ALL: [Soil; 8] = [
        Soil::Entisol,
        Soil::Aridisol,
        Soil::Oxisol,
        Soil::Fluvisol,
        Soil::Andisol,
        Soil::Podzol,
        Soil::Alfisol,
        Soil::Mollisol,
    ];

    /// TFC's name for it, as in its texture and block names (`dirt/entisol`).
    pub fn name(self) -> &'static str {
        match self {
            Soil::Entisol => "entisol",
            Soil::Aridisol => "aridisol",
            Soil::Oxisol => "oxisol",
            Soil::Fluvisol => "fluvisol",
            Soil::Andisol => "andisol",
            Soil::Podzol => "podzol",
            Soil::Alfisol => "alfisol",
            Soil::Mollisol => "mollisol",
        }
    }
}

/// The blocks a soil comes as (the part of TFC's `SoilBlockType` that worldgen places).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SoilBlock {
    /// Plain dirt.
    Dirt,
    /// Dirt with grass on top.
    Grass,
    /// Stony, poor dirt: between bare gravel and dirt where it's dry.
    CoarseDirt,
    /// Clay, in discs in wet ground.
    Clay,
    /// Clay with grass on top.
    ClayGrass,
    /// Wet mud: marshes, wet flats and the sea floor.
    Mud,
    /// Dirt under a layer of fallen needles and leaves: the floor of a forest, in place
    /// of grass (TFC's `duff`, from the forest's soil areas).
    Duff,
    /// Clay under the forest's litter (TFC's `clay_duff`): duff where there was clay
    /// grass.
    ClayDuff,
    /// Dirt laced with a tree's roots (TFC's `rooted_dirt`): what a tree's roots turn
    /// dirt and grass into. Still dirt, as far as what grows on it goes.
    RootedDirt,
    /// Mud laced with a tree's roots (TFC's `muddy_roots`): what roots turn mud into.
    /// Unlike rooted dirt, in none of TFC's soil tags, so nothing grows on it.
    MuddyRoots,
}

impl SoilBlock {
    /// Every soil block: the index is `block as usize`.
    pub const ALL: [SoilBlock; 10] = [
        SoilBlock::Dirt,
        SoilBlock::Grass,
        SoilBlock::CoarseDirt,
        SoilBlock::Clay,
        SoilBlock::ClayGrass,
        SoilBlock::Mud,
        SoilBlock::Duff,
        SoilBlock::ClayDuff,
        SoilBlock::RootedDirt,
        SoilBlock::MuddyRoots,
    ];

    /// Whether it has grass growing on top.
    pub fn is_grassy(self) -> bool {
        matches!(self, SoilBlock::Grass | SoilBlock::ClayGrass)
    }

    /// The block under its grass (TFC's `transform` from grass to dirt): dirt for grass,
    /// clay for clay grass, itself for the rest (duff included: see [`Self::bare`]).
    pub fn without_grass(self) -> SoilBlock {
        match self {
            SoilBlock::Grass => SoilBlock::Dirt,
            SoilBlock::ClayGrass => SoilBlock::Clay,
            other => other,
        }
    }

    /// The bare block under whatever covers it: dirt for grass and duff, clay for clay
    /// grass and clay duff, itself for the rest (rooted dirt and muddy roots included:
    /// the roots are in it, not on it).
    pub fn bare(self) -> SoilBlock {
        match self {
            SoilBlock::Grass | SoilBlock::Duff => SoilBlock::Dirt,
            SoilBlock::ClayGrass | SoilBlock::ClayDuff => SoilBlock::Clay,
            other => other,
        }
    }
}

/// Kaolin, the white clay porcelain is made from (TFC's `kaolin_clay` blocks): lenses of
/// it lie under hot, wet hills, banded from red at the top to white at the bottom
/// ([`crate::veins`]). It isn't one of the [`Soil`]s' clays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kaolin {
    /// Red kaolin clay with grass on top, at the surface.
    Grass,
    /// The top of a lens.
    Red,
    /// Its middle.
    Pink,
    /// The bottom, and the best of it.
    White,
}

impl Kaolin {
    /// Every kind, in declaration order.
    pub const ALL: [Kaolin; 4] = [Kaolin::Grass, Kaolin::Red, Kaolin::Pink, Kaolin::White];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_lists_every_soil_once_in_index_order() {
        for (i, soil) in Soil::ALL.iter().enumerate() {
            assert_eq!(*soil as usize, i, "{soil:?}");
        }
        for (i, block) in SoilBlock::ALL.iter().enumerate() {
            assert_eq!(*block as usize, i, "{block:?}");
        }
    }

    #[test]
    fn grass_grows_on_dirt_and_clay_grass_on_clay() {
        assert_eq!(SoilBlock::Grass.without_grass(), SoilBlock::Dirt);
        assert_eq!(SoilBlock::ClayGrass.without_grass(), SoilBlock::Clay);
        assert_eq!(SoilBlock::CoarseDirt.without_grass(), SoilBlock::CoarseDirt);
        assert_eq!(SoilBlock::Mud.without_grass(), SoilBlock::Mud);
        let grassy: Vec<_> = SoilBlock::ALL
            .into_iter()
            .filter(|b| b.is_grassy())
            .collect();
        assert_eq!(grassy, [SoilBlock::Grass, SoilBlock::ClayGrass]);
    }

    #[test]
    fn duff_covers_dirt_and_clay_duff_covers_clay() {
        assert_eq!(SoilBlock::Duff.bare(), SoilBlock::Dirt);
        assert_eq!(SoilBlock::ClayDuff.bare(), SoilBlock::Clay);
        assert_eq!(SoilBlock::Grass.bare(), SoilBlock::Dirt);
        assert_eq!(SoilBlock::ClayGrass.bare(), SoilBlock::Clay);
        assert_eq!(SoilBlock::Mud.bare(), SoilBlock::Mud);
        assert_eq!(SoilBlock::RootedDirt.bare(), SoilBlock::RootedDirt);
        assert_eq!(SoilBlock::MuddyRoots.bare(), SoilBlock::MuddyRoots);
        assert!(!SoilBlock::Duff.is_grassy(), "duff isn't grass");
        assert_eq!(SoilBlock::Duff.without_grass(), SoilBlock::Duff);
    }

    #[test]
    fn names_are_tfcs() {
        assert_eq!(Soil::Entisol.name(), "entisol");
        assert_eq!(Soil::Mollisol.name(), "mollisol");
    }
}
