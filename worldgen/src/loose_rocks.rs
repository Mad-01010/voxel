//! Loose rocks lying about on the surface (TFC's `surface_loose_rocks`, in its
//! top-layer step): a patch of up to eight in every chunk, of the rock underneath, half
//! of them mossy where it's wet.

use crate::{
    features::{Condition, Placement, Placements, Step},
    fill::{MIN_Y, TerrainBlock, TerrainChunk},
    rng::Rng,
    rock::{Pebbles, Rock, RockForm},
    surface::ChunkClimate,
};

/// Wetter than this (mm of rain a year), half the loose rocks are mossy.
const MOSSY_RAINFALL: f32 = 250.0;

/// How far down to look for the rock under a column's soil.
const ROCK_SEARCH_DEPTH: i32 = 24;

/// The rock under a column's surface: the first raw rock (or its gravel) below the
/// soil, or `None` if there's none near the top (deep sand, say). TFC's "surface rock".
///
/// * `chunk`: The chunk.
/// * `x`, `z`: The column, local.
pub fn surface_rock(chunk: &TerrainChunk, x: usize, z: usize) -> Option<Rock> {
    let top = chunk.height(x, z) - MIN_Y;
    (0..ROCK_SEARCH_DEPTH)
        .filter(|d| top - d >= 0)
        .find_map(|d| match chunk.get(x, (top - d) as usize, z) {
            TerrainBlock::Rock(rock, RockForm::Raw | RockForm::Gravel) => Some(rock),
            _ => None,
        })
}

/// One chunk's loose rocks (TFC's `surface_loose_rocks`: a random patch around a random
/// column, 8 tries up to 7 blocks away on each axis), as placements on the surface. Each
/// is one or two stones of the rock under the patch's centre, mossy half the time where
/// the rain there is over [`MOSSY_RAINFALL`] (TFC's `LooseRockFeature`). A patch near the
/// edge spills into the chunks next door, which find their own ground for them.
///
/// * `out`: Where they go.
/// * `chunk`: The chunk, from `generate_proto`.
/// * `chunk_x`, `chunk_z`: Its position, in chunks.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers, for features.
///
/// Returns how many it tried to place.
pub fn place_loose_rocks(
    out: &mut Placements,
    chunk: &TerrainChunk,
    chunk_x: i32,
    chunk_z: i32,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let (lx, lz) = (rng.below(16) as usize, rng.below(16) as usize);
    let Some(rock) = surface_rock(chunk, lx, lz) else {
        return 0;
    };
    let (x, z) = (16 * chunk_x + lx as i32, 16 * chunk_z + lz as i32);
    // Minecraft's random patch: each axis is the difference of two draws.
    let mut spread = |reach: u32| rng.below(reach + 1) as i32 - rng.below(reach + 1) as i32;
    let mut tries = Vec::with_capacity(8);
    for _ in 0..8 {
        let dx = spread(7);
        let _dy = spread(1); // the height map decides y
        let dz = spread(7);
        tries.push((dx, dz));
    }
    for &(dx, dz) in &tries {
        // TFC asks about the rain where each rock lands, and only rolls for moss where
        // it's wet enough.
        let mossy = climate.at(x + dx, z + dz).rainfall > MOSSY_RAINFALL && rng.next_bool();
        let pebbles = if rng.next_bool() {
            Pebbles::Two
        } else {
            Pebbles::One
        };
        let form = if mossy {
            RockForm::MossyLoose(pebbles)
        } else {
            RockForm::Loose(pebbles)
        };
        out.push(
            Step::TopLayer,
            Placement {
                pos: [x + dx, 0, z + dz],
                block: TerrainBlock::Rock(rock, form),
                condition: Condition::OnSurface,
            },
        );
    }
    tries.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{features::apply, surface::ColumnClimate};

    fn climate(rainfall: f32) -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature: 10.0,
            rainfall,
            rain_variance: 0.0,
        })
    }

    /// Granite, then 3 dirt, then grass at y 63.
    fn hillside() -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                for y in 40..60 {
                    chunk.set(
                        x,
                        (y - MIN_Y) as usize,
                        z,
                        TerrainBlock::Rock(Rock::Granite, RockForm::Raw),
                    );
                }
                for y in 60..63 {
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::Dirt);
                }
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::Grass);
                chunk.set_height(x, z, 63);
            }
        }
        chunk
    }

    #[test]
    fn the_surface_rock_is_under_the_soil() {
        assert_eq!(surface_rock(&hillside(), 3, 3), Some(Rock::Granite));
        assert_eq!(
            surface_rock(&TerrainChunk::new(), 3, 3),
            None,
            "nothing but air"
        );
    }

    #[test]
    fn a_patch_lands_on_the_grass_of_the_rock_below() {
        let mut chunk = hillside();
        let mut placements = Placements::new(0, 0);
        let mut rng = Rng::new(4);
        assert_eq!(
            place_loose_rocks(&mut placements, &chunk, 0, 0, &climate(100.0), &mut rng),
            8
        );
        let placed = apply(&mut chunk, 0, 0, &[&placements]);
        assert!(placed >= 1, "some land in this chunk");
        let mut found = 0;
        for z in 0..16 {
            for x in 0..16 {
                if let TerrainBlock::Rock(rock, RockForm::Loose(_)) =
                    chunk.get(x, (64 - MIN_Y) as usize, z)
                {
                    assert_eq!(rock, Rock::Granite);
                    found += 1;
                }
            }
        }
        assert_eq!(found, placed, "all of them on top of the grass");
    }

    #[test]
    fn about_half_are_mossy_where_its_wet_and_none_where_its_dry() {
        let chunk = hillside();
        let mossy_share = |rainfall: f32| {
            let (mut mossy, mut all) = (0, 0);
            for seed in 0..100 {
                let mut placements = Placements::new(0, 0);
                place_loose_rocks(
                    &mut placements,
                    &chunk,
                    0,
                    0,
                    &climate(rainfall),
                    &mut Rng::new(seed),
                );
                for p in placements.step(Step::TopLayer) {
                    all += 1;
                    mossy +=
                        matches!(p.block, TerrainBlock::Rock(_, RockForm::MossyLoose(_))) as usize;
                }
            }
            mossy as f32 / all as f32
        };
        assert_eq!(mossy_share(200.0), 0.0);
        assert!(
            (0.4..0.6).contains(&mossy_share(300.0)),
            "{}",
            mossy_share(300.0)
        );
    }

    #[test]
    fn patches_stay_within_seven_blocks() {
        let chunk = hillside();
        for seed in 0..50 {
            let mut placements = Placements::new(0, 0);
            place_loose_rocks(
                &mut placements,
                &chunk,
                0,
                0,
                &climate(100.0),
                &mut Rng::new(seed),
            );
            for p in placements.step(Step::TopLayer) {
                assert!(
                    (-7..23).contains(&p.pos[0]) && (-7..23).contains(&p.pos[2]),
                    "{:?}",
                    p.pos
                );
            }
        }
    }
}
