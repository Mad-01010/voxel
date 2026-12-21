//! The ores and minerals found in rock: TFC's ore blocks.
//!
//! An ore is always *in* a rock: TFC has a native copper block for each rock it turns up
//! in, drawn as the rock's texture with the ore's overlay on top. So an ore block here is
//! [`RockForm::Ore`](crate::rock::RockForm::Ore) of a rock: `Rock(Basalt, Ore(...))`.
//!
//! The metal ores come in three grades, which decide how much metal you get from them.
//! The other minerals and gems have just one.

use serde::{Deserialize, Serialize};

/// How rich a piece of metal ore is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Grade {
    Poor,
    Normal,
    Rich,
}

impl Grade {
    /// Every grade, poorest first.
    pub const ALL: [Grade; 3] = [Grade::Poor, Grade::Normal, Grade::Rich];

    /// The grade as TFC writes it in block names: `poor`, `normal`, `rich`.
    pub fn name(self) -> &'static str {
        match self {
            Grade::Poor => "poor",
            Grade::Normal => "normal",
            Grade::Rich => "rich",
        }
    }
}

/// The ores that are smelted for metal, which come in grades.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Metal {
    /// Copper.
    NativeCopper,
    /// Gold.
    NativeGold,
    /// Silver.
    NativeSilver,
    /// Iron.
    Hematite,
    /// Tin.
    Cassiterite,
    /// Bismuth.
    Bismuthinite,
    /// Nickel.
    Garnierite,
    /// Copper.
    Malachite,
    /// Iron.
    Magnetite,
    /// Iron.
    Limonite,
    /// Zinc.
    Sphalerite,
    /// Copper.
    Tetrahedrite,
}

impl Metal {
    /// Every metal ore, in declaration order.
    pub const ALL: [Metal; 12] = [
        Metal::NativeCopper,
        Metal::NativeGold,
        Metal::NativeSilver,
        Metal::Hematite,
        Metal::Cassiterite,
        Metal::Bismuthinite,
        Metal::Garnierite,
        Metal::Malachite,
        Metal::Magnetite,
        Metal::Limonite,
        Metal::Sphalerite,
        Metal::Tetrahedrite,
    ];

    /// The ore's name as TFC writes it: `native_copper`, `hematite`...
    pub fn name(self) -> &'static str {
        match self {
            Metal::NativeCopper => "native_copper",
            Metal::NativeGold => "native_gold",
            Metal::NativeSilver => "native_silver",
            Metal::Hematite => "hematite",
            Metal::Cassiterite => "cassiterite",
            Metal::Bismuthinite => "bismuthinite",
            Metal::Garnierite => "garnierite",
            Metal::Malachite => "malachite",
            Metal::Magnetite => "magnetite",
            Metal::Limonite => "limonite",
            Metal::Sphalerite => "sphalerite",
            Metal::Tetrahedrite => "tetrahedrite",
        }
    }
}

/// The metals found loose in gravel (TFC's `OreDeposit`): specks of ore washed out of the
/// rock, for panning. Each comes in every rock's gravel ([`RockForm::Deposit`]).
///
/// [`RockForm::Deposit`]: crate::rock::RockForm::Deposit
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Deposit {
    NativeCopper,
    NativeSilver,
    NativeGold,
    Cassiterite,
}

impl Deposit {
    /// Every deposit, in declaration order.
    pub const ALL: [Deposit; 4] = [
        Deposit::NativeCopper,
        Deposit::NativeSilver,
        Deposit::NativeGold,
        Deposit::Cassiterite,
    ];

    /// The deposit's name as TFC writes it, which is also its texture's name
    /// (`deposit/<name>.png`).
    pub fn name(self) -> &'static str {
        match self {
            Deposit::NativeCopper => "native_copper",
            Deposit::NativeSilver => "native_silver",
            Deposit::NativeGold => "native_gold",
            Deposit::Cassiterite => "cassiterite",
        }
    }
}

/// Minerals and gems: one grade each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Mineral {
    Amethyst,
    Borax,
    /// Mercury ore.
    Cinnabar,
    Cryolite,
    Diamond,
    Emerald,
    Graphite,
    Gypsum,
    LapisLazuli,
    Opal,
    /// Fool's gold: turns up where gold might.
    Pyrite,
    Ruby,
    Saltpeter,
    Sapphire,
    Sulfur,
    Sylvite,
    Topaz,
}

impl Mineral {
    /// Every mineral, in declaration order.
    pub const ALL: [Mineral; 17] = [
        Mineral::Amethyst,
        Mineral::Borax,
        Mineral::Cinnabar,
        Mineral::Cryolite,
        Mineral::Diamond,
        Mineral::Emerald,
        Mineral::Graphite,
        Mineral::Gypsum,
        Mineral::LapisLazuli,
        Mineral::Opal,
        Mineral::Pyrite,
        Mineral::Ruby,
        Mineral::Saltpeter,
        Mineral::Sapphire,
        Mineral::Sulfur,
        Mineral::Sylvite,
        Mineral::Topaz,
    ];

    /// The mineral's name as TFC writes it: `lapis_lazuli`, `sulfur`...
    pub fn name(self) -> &'static str {
        match self {
            Mineral::Amethyst => "amethyst",
            Mineral::Borax => "borax",
            Mineral::Cinnabar => "cinnabar",
            Mineral::Cryolite => "cryolite",
            Mineral::Diamond => "diamond",
            Mineral::Emerald => "emerald",
            Mineral::Graphite => "graphite",
            Mineral::Gypsum => "gypsum",
            Mineral::LapisLazuli => "lapis_lazuli",
            Mineral::Opal => "opal",
            Mineral::Pyrite => "pyrite",
            Mineral::Ruby => "ruby",
            Mineral::Saltpeter => "saltpeter",
            Mineral::Sapphire => "sapphire",
            Mineral::Sulfur => "sulfur",
            Mineral::Sylvite => "sylvite",
            Mineral::Topaz => "topaz",
        }
    }
}

/// Any ore that can sit in a rock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Ore {
    /// A metal ore, at some grade.
    Graded(Metal, Grade),
    /// A mineral or gem.
    Mineral(Mineral),
}

impl Ore {
    /// How many ores there are: every metal at every grade, then every mineral.
    pub const COUNT: usize = Metal::ALL.len() * Grade::ALL.len() + Mineral::ALL.len();

    /// Every ore, in [`Ore::index`] order: each metal's three grades together, poorest
    /// first, then the minerals.
    pub fn all() -> impl Iterator<Item = Ore> {
        let graded = Metal::ALL.into_iter().flat_map(|metal| {
            Grade::ALL
                .into_iter()
                .map(move |grade| Ore::Graded(metal, grade))
        });
        graded.chain(Mineral::ALL.into_iter().map(Ore::Mineral))
    }

    /// The ore's position in [`Ore::all`], for per-ore tables such as textures.
    pub fn index(self) -> usize {
        match self {
            Ore::Graded(metal, grade) => metal as usize * Grade::ALL.len() + grade as usize,
            Ore::Mineral(mineral) => Metal::ALL.len() * Grade::ALL.len() + mineral as usize,
        }
    }

    /// The ore's name as TFC writes it, which is also its texture's name
    /// (`ore/<name>.png`): `rich_hematite`, `lapis_lazuli`...
    pub fn name(self) -> String {
        match self {
            Ore::Graded(metal, grade) => format!("{}_{}", grade.name(), metal.name()),
            Ore::Mineral(mineral) => mineral.name().to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_lists_every_ore_once_in_index_order() {
        let all: Vec<Ore> = Ore::all().collect();
        assert_eq!(all.len(), Ore::COUNT);
        for (i, ore) in all.iter().enumerate() {
            assert_eq!(ore.index(), i, "{ore:?}");
        }
    }

    #[test]
    fn the_lists_are_complete_and_in_order() {
        for (i, metal) in Metal::ALL.iter().enumerate() {
            assert_eq!(*metal as usize, i);
        }
        for (i, deposit) in Deposit::ALL.iter().enumerate() {
            assert_eq!(*deposit as usize, i);
        }
        assert_eq!(Deposit::ALL.len(), Deposit::Cassiterite as usize + 1);
        for (i, mineral) in Mineral::ALL.iter().enumerate() {
            assert_eq!(*mineral as usize, i);
        }
        assert_eq!(Metal::ALL.len(), Metal::Tetrahedrite as usize + 1);
        assert_eq!(Mineral::ALL.len(), Mineral::Topaz as usize + 1);
    }

    #[test]
    fn names_match_tfcs_texture_names() {
        assert_eq!(
            Ore::Graded(Metal::NativeCopper, Grade::Poor).name(),
            "poor_native_copper"
        );
        assert_eq!(
            Ore::Graded(Metal::Hematite, Grade::Rich).name(),
            "rich_hematite"
        );
        assert_eq!(Ore::Mineral(Mineral::LapisLazuli).name(), "lapis_lazuli");
        let names: std::collections::HashSet<String> = Ore::all().map(Ore::name).collect();
        assert_eq!(names.len(), Ore::COUNT, "two ores share a name");
    }

    #[test]
    fn an_ore_is_two_bytes() {
        // A tag byte (graded or which mineral) and a grade byte.
        assert_eq!(std::mem::size_of::<Ore>(), 2);
    }
}
