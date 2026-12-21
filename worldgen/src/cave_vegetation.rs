//! Moss in warm, damp caves: patches of mossy cobble on their floors, a little guano, and water
//! dripping from their ceilings (TFC's `CaveVegetationFeature`, in its `large_features` after the
//! bamboo).
//!
//! It's tried round one carved block in 100 between y 15 and 100, 128 times over an area 29 wide,
//! so a chunk it's warm enough in usually has a lot of it.
//!
//! Departures from TFC: no cobwebs or hanging roots, which are Minecraft's textures (their random
//! numbers are still drawn); and the caves of the chunks around aren't known until they're
//! finished, so the floor is looked for then ([`Condition::CaveMoss`]).
//!
//! Must not depend on the engine.

use crate::{
    features::{Condition, Ground, Placement, Placements, Step, sturdy},
    fill::{MIN_Y, TerrainBlock, TerrainChunk},
    fluid::Fluid,
    placement::{Context, FeatureClimate, Modifier, feature_rng, place},
    plants::Groundcover,
    rock::RockForm,
};

/// Where it's tried (TFC's placed feature): the climate is the chunk's corner's, at the bottom of
/// the world.
const MODIFIERS: [Modifier; 3] = [
    Modifier::Climate(FeatureClimate {
        temperature: (16.0, 32.0),
        groundwater: (150.0, 470.0),
        fuzzy: true,
        ..FeatureClimate::ANY
    }),
    Modifier::CarvingMask(15, 100),
    Modifier::Rarity(100),
];

/// How many times each tries everything.
const TRIES: u32 = 128;

/// Guano lies on floors under this height (TFC y).
pub const GUANO_TOP: i32 = 40;

/// How far down a floor is looked for.
const FLOOR_REACH: usize = 7;

/// Whether a block is stone (Minecraft's `base_stone_overworld` tag, which TFC fills with its raw
/// and hardened rock).
///
/// * `block`: The block.
pub fn is_stone(block: TerrainBlock) -> bool {
    matches!(
        block,
        TerrainBlock::Rock(_, RockForm::Raw | RockForm::Hardened) | TerrainBlock::Stone
    )
}

/// A chunk's cave moss, as [`Condition::CaveMoss`] and [`Condition::CaveSpring`] placements.
///
/// * `out`: Where the placements go.
/// * `ctx`: The chunk and what's around it.
/// * `seed`: The world seed.
pub fn place_cave_vegetation<G: Ground>(out: &mut Placements, ctx: &Context<G>, seed: u64) {
    let (chunk_x, chunk_z) = ctx.chunk;
    let rng = &mut feature_rng(seed, "cave_vegetation", chunk_x, chunk_z);
    place(&MODIFIERS, ctx, rng, &mut |[x, y, z], rng| {
        // Known to fail: a block of this chunk that isn't air.
        let blocked = |[x, y, z]: [i32; 3]| {
            let there = ctx.ground.block(x, y, z);
            there.is_some_and(|block| block != TerrainBlock::Air)
        };
        for _ in 0..TRIES {
            if rng.next_f64() < 0.8 {
                let dx = rng.below(15) as i32 - rng.below(15) as i32;
                let dy = -(rng.below(2) as i32) - 1;
                let dz = rng.below(15) as i32 - rng.below(15) as i32;
                let pos = [x + dx, y + dy, z + dz];
                let mossy = rng.below(10) < 8;
                let guano = rng.next_f64() < 0.06;
                if !blocked(pos) {
                    out.push(
                        Step::LargeFeatures,
                        Placement {
                            pos,
                            block: TerrainBlock::Air,
                            condition: Condition::CaveMoss { mossy, guano },
                        },
                    );
                }
            }
            let mut ceiling = || {
                let dx = rng.below(15) as i32 - rng.below(15) as i32;
                let dy = 4 + rng.below(7) as i32;
                let dz = rng.below(15) as i32 - rng.below(15) as i32;
                [x + dx, y + dy, z + dz]
            };
            let drips = ceiling();
            if rng.next_f64() < 0.003 && !blocked(drips) {
                let [x, y, z] = drips;
                out.push(
                    Step::LargeFeatures,
                    Placement {
                        pos: [x, y + 1, z],
                        block: TerrainBlock::Water(Fluid::Fresh),
                        condition: Condition::CaveSpring,
                    },
                );
            }
        }
    });
}

/// Grows moss on the floor under a cell of a chunk (see [`Condition::CaveMoss`]).
///
/// * `chunk`: The chunk.
/// * `at`: The cell to look down from, local, which is air.
/// * `mossy`: Whether the cobble is mossy.
/// * `guano`: Whether guano lies on it, if it's deep enough.
pub fn grow_moss(
    chunk: &mut TerrainChunk,
    (x, y, z): (usize, usize, usize),
    mossy: bool,
    guano: bool,
) {
    let floor = (1..=FLOOR_REACH)
        .filter_map(|down| y.checked_sub(down))
        .find(|&y| chunk.get(x, y, z) != TerrainBlock::Air);
    let Some(floor) = floor else { return };
    if let TerrainBlock::Rock(rock, RockForm::Raw) = chunk.get(x, floor, z) {
        let form = if mossy {
            RockForm::MossyCobble
        } else {
            RockForm::Cobble
        };
        chunk.set(x, floor, z, TerrainBlock::Rock(rock, form));
    }
    let deep = (floor as i32 + MIN_Y) < GUANO_TOP;
    if guano && deep && sturdy(chunk.get(x, floor, z)) {
        let guano = TerrainBlock::Groundcover(Groundcover::Guano);
        chunk.set(x, floor + 1, z, guano);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rock::Rock;

    const RAW: TerrainBlock = TerrainBlock::Rock(Rock::Marble, RockForm::Raw);

    /// A cave with its floor at local y 60.
    fn cave() -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        chunk.set(3, 60, 3, RAW);
        chunk
    }

    #[test]
    fn moss_grows_on_a_floor_up_to_seven_down() {
        let mut chunk = cave();
        grow_moss(&mut chunk, (3, 68, 3), true, true);
        assert_eq!(chunk.get(3, 60, 3), RAW, "too far down");
        grow_moss(&mut chunk, (3, 67, 3), true, true);
        let mossy = TerrainBlock::Rock(Rock::Marble, RockForm::MossyCobble);
        assert_eq!(chunk.get(3, 60, 3), mossy);
        let guano = TerrainBlock::Groundcover(Groundcover::Guano);
        assert_eq!(chunk.get(3, 61, 3), guano);
    }

    #[test]
    fn only_raw_rock_turns_to_cobble_and_guano_stays_low() {
        let mut chunk = cave();
        chunk.set(3, 60, 3, TerrainBlock::DIRT);
        grow_moss(&mut chunk, (3, 62, 3), false, false);
        assert_eq!(chunk.get(3, 60, 3), TerrainBlock::DIRT);
        let high = (GUANO_TOP - MIN_Y) as usize;
        chunk.set(5, high, 5, RAW);
        grow_moss(&mut chunk, (5, high + 2, 5), false, true);
        let cobble = TerrainBlock::Rock(Rock::Marble, RockForm::Cobble);
        assert_eq!(chunk.get(5, high, 5), cobble);
        assert_eq!(chunk.get(5, high + 1, 5), TerrainBlock::Air);
    }
}
