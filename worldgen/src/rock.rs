//! The rocks of the world: TFC's 21 rock types, and the forms each one comes in.
//!
//! Shared by worldgen (which decides which rock is where) and the engine (which turns
//! `Rock(rock, form)` into a block with a texture), so there's one list of rocks for
//! both.
//!
//! From TFC's rock settings (`data/tfc/tfc/worldgen/rock_settings`) and `constants.py`.

use crate::{
    fill::TerrainBlock,
    ore::{Deposit, Ore},
};
use serde::{Deserialize, Serialize};

/// One of TFC's rock types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Rock {
    Andesite,
    Basalt,
    Chalk,
    Chert,
    Claystone,
    Conglomerate,
    Dacite,
    Diorite,
    Dolomite,
    Gabbro,
    Gneiss,
    Granite,
    Limestone,
    Marble,
    Phyllite,
    Quartzite,
    Rhyolite,
    Schist,
    Shale,
    Slate,
    Tuff,
}

/// How a rock formed, which decides where it turns up in the layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RockCategory {
    /// Cooled from lava at the surface: basalt, andesite.
    IgneousExtrusive,
    /// Cooled from magma deep underground: granite, gabbro.
    IgneousIntrusive,
    /// Changed by heat and pressure: marble, slate, gneiss.
    Metamorphic,
    /// Laid down in layers of sediment: limestone, shale, chalk.
    Sedimentary,
}

impl Rock {
    /// Every rock, in declaration order. A rock's position here is [`Rock::index`].
    pub const ALL: [Rock; 21] = [
        Rock::Andesite,
        Rock::Basalt,
        Rock::Chalk,
        Rock::Chert,
        Rock::Claystone,
        Rock::Conglomerate,
        Rock::Dacite,
        Rock::Diorite,
        Rock::Dolomite,
        Rock::Gabbro,
        Rock::Gneiss,
        Rock::Granite,
        Rock::Limestone,
        Rock::Marble,
        Rock::Phyllite,
        Rock::Quartzite,
        Rock::Rhyolite,
        Rock::Schist,
        Rock::Shale,
        Rock::Slate,
        Rock::Tuff,
    ];

    /// The rock's position in [`Rock::ALL`], for indexing per-rock tables.
    pub fn index(self) -> usize {
        self as usize
    }

    /// The rock's name as TFC writes it (lower case), which is also its texture's file
    /// name: `rock/raw/<name>.png`.
    pub fn name(self) -> &'static str {
        use Rock::*;
        match self {
            Andesite => "andesite",
            Basalt => "basalt",
            Chalk => "chalk",
            Chert => "chert",
            Claystone => "claystone",
            Conglomerate => "conglomerate",
            Dacite => "dacite",
            Diorite => "diorite",
            Dolomite => "dolomite",
            Gabbro => "gabbro",
            Gneiss => "gneiss",
            Granite => "granite",
            Limestone => "limestone",
            Marble => "marble",
            Phyllite => "phyllite",
            Quartzite => "quartzite",
            Rhyolite => "rhyolite",
            Schist => "schist",
            Shale => "shale",
            Slate => "slate",
            Tuff => "tuff",
        }
    }

    /// How the rock formed.
    pub fn category(self) -> RockCategory {
        use Rock::*;
        use RockCategory::*;
        match self {
            Andesite | Basalt | Dacite | Rhyolite => IgneousExtrusive,
            Diorite | Gabbro | Granite => IgneousIntrusive,
            Gneiss | Marble | Phyllite | Quartzite | Schist | Slate => Metamorphic,
            Chalk | Chert | Claystone | Conglomerate | Dolomite | Limestone | Shale | Tuff => {
                Sedimentary
            }
        }
    }

    /// The igneous rocks, in rock order: the ones that come as magma too
    /// ([`RockForm::Magma`]).
    pub const IGNEOUS: [Rock; 7] = [
        Rock::Andesite,
        Rock::Basalt,
        Rock::Dacite,
        Rock::Diorite,
        Rock::Gabbro,
        Rock::Granite,
        Rock::Rhyolite,
    ];

    /// The sand this rock weathers into: beaches, deserts and river beds over it.
    pub fn sand(self) -> TerrainBlock {
        use Rock::*;
        use TerrainBlock as T;
        match self {
            Basalt | Gabbro => T::BlackSand,
            Chalk | Dolomite | Limestone | Marble | Quartzite => T::WhiteSand,
            Andesite | Chert | Dacite | Diorite => T::RedSand,
            Claystone | Conglomerate | Shale => T::BrownSand,
            Gneiss | Granite | Phyllite | Rhyolite | Schist | Slate => T::YellowSand,
            Tuff => T::GreenSand,
        }
    }

    /// The sandstone of the same colour as [`Rock::sand`].
    pub fn sandstone(self) -> TerrainBlock {
        use TerrainBlock as T;
        match self.sand() {
            T::BlackSand => T::BlackSandstone,
            T::WhiteSand => T::WhiteSandstone,
            T::RedSand => T::RedSandstone,
            T::BrownSand => T::BrownSandstone,
            T::GreenSand => T::GreenSandstone,
            T::PinkSand => T::PinkSandstone,
            _ => T::YellowSandstone,
        }
    }

    /// Dark, iron-rich rock: its coasts get black or green sand.
    pub fn is_mafic(self) -> bool {
        matches!(self, Rock::Basalt | Rock::Gabbro)
    }

    /// Rock that dissolves in water into caves and sinkholes: the karst biomes need it.
    pub fn is_karst(self) -> bool {
        matches!(
            self,
            Rock::Chalk | Rock::Dolomite | Rock::Limestone | Rock::Marble
        )
    }
}

/// The forms a rock comes in as a block. More to come: bricks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RockForm {
    /// Solid rock, as it is in the ground.
    Raw,
    /// Solid rock that won't cave in (TFC's `rock/hardened`): what's over caves, holds up
    /// loose ground, and makes their columns ([`crate::erosion`]). Drawn as the raw rock, as
    /// TFC draws it, but veins don't grow in it.
    Hardened,
    /// Broken-up rock: river beds, lake floors, cold beaches.
    Gravel,
    /// Rough stones packed into a block (TFC's `rock/cobble`): part of some boulders.
    Cobble,
    /// Cobble grown over with moss (TFC's `rock/mossy_cobble`): mossy boulders.
    MossyCobble,
    /// Rock still half molten, glowing in its cracks (TFC's `rock/magma`): the beds of
    /// volcanoes' rivulets. Only the igneous rocks ([`Rock::IGNEOUS`]) have one.
    Magma,
    /// The rock's gravel with specks of metal in it (TFC's `deposit/<ore>/<rock>`): drawn
    /// as the gravel with the specks over it.
    Deposit(Deposit),
    /// Rock with an ore in it: drawn as the raw rock with the ore over it.
    Ore(Ore),
    /// One block of a stalactite or stalagmite: a square post of the raw rock, thick at
    /// its base and thin at its tip.
    Spike(SpikePart),
    /// A few loose stones lying on the ground (TFC's `rock/loose`): little lumps of the
    /// raw rock, shaped by the rock's category.
    Loose(Pebbles),
    /// The same stones, grown over with moss (TFC's `rock/mossy_loose`), where it's wet.
    MossyLoose(Pebbles),
}

/// How many stones a loose rock block has (TFC's `count`, 1 to 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Pebbles {
    One,
    Two,
    Three,
}

impl Pebbles {
    /// Every count, fewest first.
    pub const ALL: [Pebbles; 3] = [Pebbles::One, Pebbles::Two, Pebbles::Three];
}

/// Which part of a rock spike a block is, and so how thick it's drawn (TFC's
/// `RockSpikeBlock.Part`): 12, 8 and 4 sixteenths of a block across.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SpikePart {
    Base,
    Middle,
    Tip,
}

impl SpikePart {
    /// Every part, thickest first.
    pub const ALL: [SpikePart; 3] = [SpikePart::Base, SpikePart::Middle, SpikePart::Tip];

    /// How wide the post is, in sixteenths of a block.
    pub fn width(self) -> u8 {
        match self {
            SpikePart::Base => 12,
            SpikePart::Middle => 8,
            SpikePart::Tip => 4,
        }
    }
}

impl RockForm {
    /// The forms that have a texture of their own, one per rock (`rock/<form>/<rock>.png`).
    /// Ores are drawn as the raw rock's texture with an overlay, so they're not here, nor
    /// is magma, which only the igneous rocks have.
    pub const TEXTURED: [RockForm; 4] = [
        RockForm::Raw,
        RockForm::Gravel,
        RockForm::Cobble,
        RockForm::MossyCobble,
    ];

    /// Every form: raw, gravel, cobble, mossy cobble, hardened, magma, every deposit, every ore, every
    /// spike part, then every count of loose stones, plain and then mossy.
    pub fn all() -> impl Iterator<Item = RockForm> {
        Self::TEXTURED
            .into_iter()
            .chain([RockForm::Hardened, RockForm::Magma])
            .chain(Deposit::ALL.into_iter().map(RockForm::Deposit))
            .chain(Ore::all().map(RockForm::Ore))
            .chain(SpikePart::ALL.into_iter().map(RockForm::Spike))
            .chain(Pebbles::ALL.into_iter().map(RockForm::Loose))
            .chain(Pebbles::ALL.into_iter().map(RockForm::MossyLoose))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_lists_every_rock_once_in_index_order() {
        for (i, rock) in Rock::ALL.iter().enumerate() {
            assert_eq!(rock.index(), i, "{rock:?}");
        }
        // Exhaustive: adding a rock without listing it here (and in ALL) won't compile.
        let _ = |r: Rock| match r {
            Rock::Andesite
            | Rock::Basalt
            | Rock::Chalk
            | Rock::Chert
            | Rock::Claystone
            | Rock::Conglomerate
            | Rock::Dacite
            | Rock::Diorite
            | Rock::Dolomite
            | Rock::Gabbro
            | Rock::Gneiss
            | Rock::Granite
            | Rock::Limestone
            | Rock::Marble
            | Rock::Phyllite
            | Rock::Quartzite
            | Rock::Rhyolite
            | Rock::Schist
            | Rock::Shale
            | Rock::Slate
            | Rock::Tuff => {}
        };
        assert_eq!(Rock::ALL.len(), Rock::Tuff.index() + 1);
    }

    #[test]
    fn names_are_lower_case_and_unique() {
        let names: std::collections::HashSet<_> = Rock::ALL.iter().map(|r| r.name()).collect();
        assert_eq!(names.len(), Rock::ALL.len());
        for rock in Rock::ALL {
            assert_eq!(rock.name(), format!("{rock:?}").to_lowercase());
        }
    }

    #[test]
    fn categories_match_tfc() {
        use RockCategory::*;
        let count = |c| Rock::ALL.iter().filter(|r| r.category() == c).count();
        assert_eq!(count(IgneousExtrusive), 4);
        assert_eq!(count(IgneousIntrusive), 3);
        assert_eq!(count(Metamorphic), 6);
        assert_eq!(count(Sedimentary), 8);
        assert_eq!(Rock::Granite.category(), IgneousIntrusive);
        let igneous = Rock::ALL
            .into_iter()
            .filter(|r| matches!(r.category(), IgneousExtrusive | IgneousIntrusive));
        assert!(igneous.eq(Rock::IGNEOUS), "in rock order");
        assert_eq!(Rock::Limestone.category(), Sedimentary);
    }

    #[test]
    fn sand_colours_match_tfc() {
        use TerrainBlock as T;
        assert_eq!(Rock::Basalt.sand(), T::BlackSand);
        assert_eq!(Rock::Limestone.sand(), T::WhiteSand);
        assert_eq!(Rock::Granite.sand(), T::YellowSand);
        assert_eq!(Rock::Shale.sand(), T::BrownSand);
        assert_eq!(Rock::Andesite.sand(), T::RedSand);
        assert_eq!(Rock::Tuff.sand(), T::GreenSand);
        assert_eq!(Rock::Basalt.sandstone(), T::BlackSandstone);
    }

    #[test]
    fn mafic_and_karst_rocks() {
        let mafic: Vec<Rock> = Rock::ALL.into_iter().filter(|r| r.is_mafic()).collect();
        assert_eq!(mafic, vec![Rock::Basalt, Rock::Gabbro]);
        let karst: Vec<Rock> = Rock::ALL.into_iter().filter(|r| r.is_karst()).collect();
        assert_eq!(
            karst,
            vec![Rock::Chalk, Rock::Dolomite, Rock::Limestone, Rock::Marble]
        );
    }

    #[test]
    fn every_form_is_listed_once() {
        let all: Vec<RockForm> = RockForm::all().collect();
        assert_eq!(
            all.len(),
            4 + 2 + Deposit::ALL.len() + Ore::COUNT + 3 + 3 + 3,
            "raw, gravel, cobbles, hardened, magma, deposits, ores, spike parts, loose and mossy counts"
        );
        let unique: std::collections::HashSet<RockForm> = all.iter().copied().collect();
        assert_eq!(unique.len(), all.len());
        assert_eq!(all[..4], RockForm::TEXTURED);
    }

    #[test]
    fn a_rock_form_is_still_two_bytes() {
        // Raw, Hardened, Gravel, the cobbles and magma fit in values the ore's bytes never use.
        assert_eq!(std::mem::size_of::<RockForm>(), 2);
    }
}
