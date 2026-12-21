//! Bamboo: Minecraft's, where it's hot, and TFC's golden bamboo where it's mild (TFC's
//! `TFCBambooFeature`, in its `large_features` after the forest). A few stalks in any dense wet
//! forest ([`BAMBOO`]'s rare ones), and thickets in the forest types named for it.
//!
//! A stalk is 5 to 16 blocks of cane with leaves on its top three, two large and one small. How
//! many a chunk gets goes by a slow noise, so thickets come in patches, and one stalk in four or
//! five has rooted dirt round it.
//!
//! Departures from TFC: the patches' noise is ours ([`crate::placement::patchiness`]); and the
//! dirt is rooted under trees and other stalks too, not only where it's open to the sky.
//!
//! Must not depend on the engine.

use crate::{
    biome::Biome,
    features::{Condition, Ground, Placement, Placements, SoilChange, Step, dirt},
    fill::{TerrainBlock, TerrainChunk, WORLD_HEIGHT},
    placement::{Context, FeatureClimate, Modifier, feature_rng, place},
    trees::forest::ForestType,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// A kind of bamboo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Bamboo {
    /// Minecraft's, green.
    Green,
    /// TFC's golden bamboo.
    Golden,
}

impl Bamboo {
    /// Both kinds.
    pub const ALL: [Bamboo; 2] = [Bamboo::Green, Bamboo::Golden];
}

/// The leaves on one block of a stalk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BambooLeaves {
    None,
    Small,
    Large,
}

impl BambooLeaves {
    /// All of them.
    pub const ALL: [BambooLeaves; 3] =
        [BambooLeaves::None, BambooLeaves::Small, BambooLeaves::Large];
}

/// One of TFC's bamboo features.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BambooFeature {
    /// TFC's name for it.
    pub name: &'static str,
    /// What grows.
    pub kind: Bamboo,
    /// How likely a stalk is to have rooted dirt round it (the config's `probability`).
    pub roots: f64,
    /// Where it's tried.
    pub modifiers: [Modifier; 5],
}

/// The bamboo forests.
const THICKETS: &[ForestType] = &[
    ForestType::DeadBamboo,
    ForestType::EdgeBamboo,
    ForestType::SecondaryBamboo,
];

/// How far a stalk is from its chunk's corner.
const SCATTER: Modifier = Modifier::NormalOffset {
    mean: 3.0,
    deviation: 4.0,
    bounds: (-8, 15),
};

/// A few stalks in some dense forests.
const fn rare(name: &'static str, kind: Bamboo, temperature: (f32, f32)) -> BambooFeature {
    BambooFeature {
        name,
        kind,
        roots: 0.2,
        modifiers: [
            Modifier::Rarity(30),
            Modifier::Climate(FeatureClimate {
                temperature,
                groundwater: (300.0, 500.0),
                forest: (3, 4),
                fuzzy: true,
                ..FeatureClimate::ANY
            }),
            Modifier::NoiseCount {
                ratio: 80.0,
                factor: 80.0,
                offset: 0.3,
            },
            SCATTER,
            Modifier::Heightmap,
        ],
    }
}

/// The thickets of a bamboo forest.
const fn thicket(name: &'static str, kind: Bamboo, temperature: (f32, f32)) -> BambooFeature {
    BambooFeature {
        name,
        kind,
        roots: 0.25,
        modifiers: [
            Modifier::Count(6),
            Modifier::Climate(FeatureClimate {
                temperature,
                groundwater: (320.0, 500.0),
                forest_types: THICKETS,
                fuzzy: true,
                ..FeatureClimate::ANY
            }),
            Modifier::NoiseCount {
                ratio: 110.0,
                factor: 80.0,
                offset: 0.3,
            },
            SCATTER,
            Modifier::Heightmap,
        ],
    }
}

/// Every bamboo feature, in TFC's order.
pub const BAMBOO: [BambooFeature; 4] = [
    rare("rare_bamboo", Bamboo::Green, GREEN),
    thicket("bamboo", Bamboo::Green, GREEN),
    rare("rare_bamboo_golden", Bamboo::Golden, GOLDEN),
    thicket("bamboo_golden", Bamboo::Golden, GOLDEN),
];

/// How warm it is where each grows, °C.
const GREEN: (f32, f32) = (21.0, 40.0);
/// See [`GREEN`].
const GOLDEN: (f32, f32) = (14.0, 21.5);

/// Whether a biome has bamboo: every one on land but dunes, shores, flats and ice sheets. They
/// are the ones with mossy caves too ([`crate::cave_vegetation`]).
///
/// * `biome`: The biome.
pub fn has_bamboo(biome: Biome) -> bool {
    use Biome::*;
    !matches!(
        biome,
        CoastalDunes
            | DeepOcean
            | DeepOceanAtolls
            | DeepOceanTrench
            | DuneSea
            | GuanoIsland
            | IceSheet
            | IceSheetMountains
            | IceSheetOceanic
            | IceSheetOceanicMountains
            | IceSheetShieldVolcano
            | IceSheetTuyas
            | IceSheetVolcanicMountains
            | IceSheetVolcanicOceanicMountains
            | MudFlats
            | Ocean
            | OceanAtolls
            | OceanReef
            | OceanRidge
            | OldShieldVolcanoShore
            | RockyShores
            | SaltFlats
            | ShieldVolcanoShore
            | Shore
            | SubglacialLake
            | TidalFlats
    )
}

/// How tall a stalk must grow to have leaves.
const LEAFY: usize = 3;

/// A chunk's bamboo: a [`Condition::Bamboo`] placement for each stalk, the dirt round some of them
/// rooted first.
///
/// * `out`: Where the placements go.
/// * `ctx`: The chunk and what's around it.
/// * `seed`: The world seed.
pub fn place_bamboo<G: Ground>(out: &mut Placements, ctx: &Context<G>, seed: u64) {
    let (chunk_x, chunk_z) = ctx.chunk;
    // The columns with a stalk: a thicket tries many more than it has room for.
    let mut grown = HashSet::new();
    for feature in &BAMBOO {
        let rng = &mut feature_rng(seed, feature.name, chunk_x, chunk_z);
        place(&feature.modifiers, ctx, rng, &mut |pos, rng| {
            let [x, y, z] = pos;
            let below = ctx.block([x, y - 1, z]);
            let rooted = dirt(below) || below == TerrainBlock::Stone;
            if grown.contains(&[x, z]) || ctx.block(pos) != TerrainBlock::Air || !rooted {
                return;
            }
            let height = 5 + rng.below(12) as u8;
            if rng.next_f64() < feature.roots {
                let radius = 1 + rng.below(4) as i32;
                for (dx, dz) in (-radius..=radius)
                    .flat_map(|dx| (-radius..=radius).map(move |dz| (dx, dz)))
                    .filter(|(dx, dz)| dx * dx + dz * dz <= radius * radius)
                {
                    let (rx, rz) = (x + dx, z + dz);
                    out.push(
                        Step::LargeFeatures,
                        Placement {
                            pos: [rx, ctx.ground.height(rx, rz), rz],
                            block: TerrainBlock::Air,
                            condition: Condition::Soil(SoilChange::RootedDirt),
                        },
                    );
                }
            }
            grown.insert([x, z]);
            out.push(
                Step::LargeFeatures,
                Placement {
                    pos,
                    block: TerrainBlock::Bamboo(feature.kind, BambooLeaves::None),
                    condition: Condition::Bamboo { height },
                },
            );
        });
    }
}

/// Grows one stalk in a chunk (the end of TFC's `TFCBambooFeature.place`): up through air, then
/// its leaves. The topmost goes over whatever stopped it, as TFC's does.
///
/// * `chunk`: The chunk.
/// * `at`: The stalk's foot, local.
/// * `stalk`: Its block, with no leaves. Nothing grows if it isn't bamboo.
/// * `height`: How tall it is, without its top.
pub fn grow(
    chunk: &mut TerrainChunk,
    (x, y, z): (usize, usize, usize),
    stalk: TerrainBlock,
    height: u8,
) {
    let TerrainBlock::Bamboo(kind, _) = stalk else {
        return;
    };
    let grown = (y..WORLD_HEIGHT)
        .take(height.into())
        .take_while(|&y| chunk.get(x, y, z) == TerrainBlock::Air)
        .count();
    for y in y..y + grown {
        chunk.set(x, y, z, stalk);
    }
    let top = y + grown;
    if grown >= LEAFY && top < WORLD_HEIGHT {
        let leaves = [
            BambooLeaves::Large,
            BambooLeaves::Large,
            BambooLeaves::Small,
        ];
        for (down, leaves) in leaves.into_iter().enumerate() {
            chunk.set(x, top - down, z, TerrainBlock::Bamboo(kind, leaves));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STALK: TerrainBlock = TerrainBlock::Bamboo(Bamboo::Golden, BambooLeaves::None);

    fn leaves(leaves: BambooLeaves) -> TerrainBlock {
        TerrainBlock::Bamboo(Bamboo::Golden, leaves)
    }

    #[test]
    fn a_stalk_ends_in_three_blocks_of_leaves() {
        let mut chunk = TerrainChunk::new();
        grow(&mut chunk, (4, 100, 4), STALK, 6);
        let column: Vec<_> = (100..108).map(|y| chunk.get(4, y, 4)).collect();
        assert_eq!(column[..4], [STALK; 4]);
        assert_eq!(column[4], leaves(BambooLeaves::Small));
        assert_eq!(column[5..7], [leaves(BambooLeaves::Large); 2]);
        assert_eq!(column[7], TerrainBlock::Air);
    }

    #[test]
    fn a_stalk_stops_at_what_it_meets_and_puts_its_top_there() {
        let mut chunk = TerrainChunk::new();
        chunk.set(4, 103, 4, TerrainBlock::Stone);
        grow(&mut chunk, (4, 100, 4), STALK, 9);
        assert_eq!(chunk.get(4, 100, 4), STALK);
        assert_eq!(chunk.get(4, 103, 4), leaves(BambooLeaves::Large));
        // Too short for leaves.
        chunk.set(8, 102, 8, TerrainBlock::Stone);
        grow(&mut chunk, (8, 100, 8), STALK, 9);
        assert_eq!(chunk.get(8, 101, 8), STALK);
        assert_eq!(chunk.get(8, 102, 8), TerrainBlock::Stone);
    }
}
