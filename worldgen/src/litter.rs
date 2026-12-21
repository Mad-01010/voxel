//! Sticks and pinecones on the forest floor (TFC's `sticks_forest_patch` and
//! `pinecone_patch`, from its forest plants, in the surface decoration step).
//!
//! Unlike the twigs and fallen leaves the forest itself drops ([`crate::trees::forest`]),
//! these are their own features: a patch now and then in chunks that are wooded enough,
//! sticks almost anywhere, pinecones only where it's cold.

use crate::{
    features::{Condition, Placement, Placements, Step},
    fill::TerrainBlock,
    rng::Rng,
    surface::ChunkClimate,
    trees::forest::ForestType,
};
use serde::{Deserialize, Serialize};

/// Which of TFC's four stick models a stick on the ground is drawn with. Purely for
/// looks: TFC picks one at random for every stick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StickShape {
    One,
    Two,
    Three,
    Four,
}

impl StickShape {
    /// Every shape.
    pub const ALL: [StickShape; 4] = [
        StickShape::One,
        StickShape::Two,
        StickShape::Three,
        StickShape::Four,
    ];
}

/// One of TFC's litter patches: where, how rare, and how big.
struct Patch {
    /// One chunk in this many tries for a patch (Minecraft's rarity filter).
    rarity: u32,
    /// The climate the patch's centre must have: °C at sea level, and mm of rain.
    temperature: (f32, f32),
    groundwater: (f32, f32),
    /// How dense the chunk's forest must be, at least ([`crate::trees::forest::ForestStats::density`]).
    min_forest: u8,
    /// Tries, each up to `spread` blocks away on each axis.
    tries: u32,
    spread: u32,
}

/// TFC's `sticks_forest_patch`.
const STICKS: Patch = Patch {
    rarity: 3,
    temperature: (-20.0, 50.0),
    groundwater: (70.0, 500.0),
    min_forest: 3,
    tries: 20,
    spread: 15,
};
/// TFC's `pinecone_patch`.
const PINECONES: Patch = Patch {
    rarity: 5,
    temperature: (-14.0, 0.0),
    groundwater: (60.0, 320.0),
    min_forest: 3,
    tries: 10,
    spread: 15,
};

/// Tries one patch: the rarity roll, a random centre in the chunk, the climate and
/// forest checks there, then `tries` placements on the surface around it (each axis the
/// difference of two draws, as Minecraft's random patch does).
///
/// Returns how many it tried to place.
fn place_patch(
    out: &mut Placements,
    patch: &Patch,
    (chunk_x, chunk_z): (i32, i32),
    forest: ForestType,
    climate: &ChunkClimate,
    rng: &mut Rng,
    mut block: impl FnMut(&mut Rng) -> TerrainBlock,
) -> usize {
    if rng.next_f64() >= 1.0 / patch.rarity as f64 {
        return 0;
    }
    let x = 16 * chunk_x + rng.below(16) as i32;
    let z = 16 * chunk_z + rng.below(16) as i32;
    let here = climate.at(x, z);
    let fits = (patch.temperature.0..=patch.temperature.1).contains(&here.temperature)
        && (patch.groundwater.0..=patch.groundwater.1).contains(&here.average_groundwater())
        && forest.stats().density >= patch.min_forest;
    if !fits {
        return 0;
    }
    for _ in 0..patch.tries {
        let mut spread = |reach: u32| rng.below(reach + 1) as i32 - rng.below(reach + 1) as i32;
        let (dx, _dy, dz) = (spread(patch.spread), spread(1), spread(patch.spread));
        let block = block(rng);
        out.push(
            Step::SurfaceDecoration,
            Placement {
                pos: [x + dx, 0, z + dz],
                block,
                condition: Condition::OnSurface,
            },
        );
    }
    patch.tries as usize
}

/// A chunk's sticks and pinecones, as placements on the surface. Patches near the edge
/// spill into the chunks next door.
///
/// * `out`: Where they go.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `forest`: Its forest type.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers, for features.
///
/// Returns how many it tried to place.
pub fn place_litter(
    out: &mut Placements,
    chunk_x: i32,
    chunk_z: i32,
    forest: ForestType,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let sticks = place_patch(
        out,
        &STICKS,
        (chunk_x, chunk_z),
        forest,
        climate,
        rng,
        |rng| TerrainBlock::Stick(StickShape::ALL[rng.below(4) as usize]),
    );
    let pinecones = place_patch(
        out,
        &PINECONES,
        (chunk_x, chunk_z),
        forest,
        climate,
        rng,
        |_| TerrainBlock::Pinecone,
    );
    sticks + pinecones
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::ColumnClimate;

    fn climate(temperature: f32) -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature,
            rainfall: 200.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        })
    }

    /// Placements of each kind over many chunks.
    fn count(forest: ForestType, temperature: f32) -> (usize, usize) {
        let (mut sticks, mut cones) = (0, 0);
        for seed in 0..300 {
            let mut out = Placements::new(0, 0);
            place_litter(
                &mut out,
                0,
                0,
                forest,
                &climate(temperature),
                &mut Rng::new(seed),
            );
            for p in out.step(Step::SurfaceDecoration) {
                assert_eq!(p.condition, Condition::OnSurface);
                match p.block {
                    TerrainBlock::Stick(_) => sticks += 1,
                    TerrainBlock::Pinecone => cones += 1,
                    other => panic!("{other:?}"),
                }
            }
        }
        (sticks, cones)
    }

    #[test]
    fn dense_cold_forest_gets_both() {
        let (sticks, cones) = count(ForestType::PrimaryDiverse, -5.0);
        // About a third of chunks get 20 sticks; a fifth get 10 cones.
        assert!((1500..2500).contains(&sticks), "{sticks} sticks");
        assert!((350..850).contains(&cones), "{cones} pinecones");
    }

    #[test]
    fn warm_forest_has_no_pinecones() {
        let (sticks, cones) = count(ForestType::PrimaryDiverse, 15.0);
        assert!(sticks > 0);
        assert_eq!(cones, 0);
    }

    #[test]
    fn sparse_woods_get_neither() {
        assert_eq!(count(ForestType::Sparse, -5.0), (0, 0), "density 0");
        assert_eq!(count(ForestType::EdgeDiverse, -5.0), (0, 0), "density 2");
    }
}
