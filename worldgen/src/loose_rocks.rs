//! Loose rocks lying about on the surface (TFC's `surface_loose_rocks`, in its
//! top-layer step): a patch of up to eight in every chunk, of the rock underneath, half
//! of them mossy where it's wet. And now and then a pile of them on the floor of a carved
//! tunnel (its `underground_loose_rocks`: [`place_cave_rocks`]).

use crate::{
    caves::CarvingMask,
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
            TerrainBlock::Rock(rock, RockForm::Raw | RockForm::Hardened | RockForm::Gravel) => {
                Some(rock)
            }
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
        let form = loose(mossy, rng);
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

/// TFC tries loose rocks underground in one chunk in this many...
const CAVE_ROCKS_RARITY: u32 = 20;
/// ...this many times...
const CAVE_ROCKS_TRIES: u32 = 25;
/// ...each from a height between these (TFC y, inclusive).
const CAVE_ROCKS_HEIGHTS: (i32, i32) = (-32, 59);
/// How far down each try looks for a floor.
const CAVE_FLOOR_SEARCH: i32 = 12;

/// The floor under a spot (Minecraft's `environment_scan` down, as TFC sets it): the first
/// solid block within [`CAVE_FLOOR_SEARCH`] below, with nothing but plain air on the way,
/// the spot included.
///
/// * `y`: The spot (TFC y).
/// * `block_at`: The block at a height (TFC y) and whether it's plain air, not cave air.
///
/// Returns the floor's height.
fn scan_down(y: i32, block_at: impl Fn(i32) -> (TerrainBlock, bool)) -> Option<i32> {
    if !block_at(y).1 {
        return None;
    }
    for below in (y - CAVE_FLOOR_SEARCH..y).rev() {
        if below < MIN_Y {
            return None;
        }
        let (block, plain_air) = block_at(below);
        if !plain_air {
            return crate::features::sturdy(block).then_some(below);
        }
    }
    None
}

/// One chunk's loose rocks underground (TFC's `underground_loose_rocks`).
///
/// Two things about TFC's placement are easy to miss, and kept. It never moves off the
/// chunk's corner (there's no `in_square`), so all the tries are in that one column. And it
/// looks for Minecraft's plain `air`, which the carvers leave; the noise caves are full of
/// `cave_air`, so they get none. So they're rare: piles of a few stones in tunnels and
/// ravines that cross a chunk's corner.
///
/// * `chunk`: The chunk, finished but for its features.
/// * `cave_air`: What the noise opened.
/// * `chunk_x`, `chunk_z`: Its position, in chunks.
/// * `surface_rock`: The rock at the surface of the corner's column, which they're made of.
/// * `rainfall`: The rain there, mm.
/// * `rng`: Random numbers.
///
/// Returns them, as placements at their own heights.
pub fn place_cave_rocks(
    chunk: &TerrainChunk,
    cave_air: &CarvingMask,
    (chunk_x, chunk_z): (i32, i32),
    surface_rock: Rock,
    rainfall: f32,
    rng: &mut Rng,
) -> Vec<Placement> {
    let mut out = Vec::new();
    if rng.below(CAVE_ROCKS_RARITY) != 0 {
        return out;
    }
    let (low, high) = CAVE_ROCKS_HEIGHTS;
    for _ in 0..CAVE_ROCKS_TRIES {
        let from = low + rng.below((high - low + 1) as u32) as i32;
        let floor = scan_down(from, |y| {
            let ly = (y - MIN_Y) as usize;
            let block = chunk.get(0, ly, 0);
            (block, block == TerrainBlock::Air && !cave_air.get(0, ly, 0))
        });
        let Some(floor) = floor else { continue };
        // Never on ice (TFC's `canGenerateOn`).
        if chunk.get(0, (floor - MIN_Y) as usize, 0) == TerrainBlock::Ice {
            continue;
        }
        let mossy = rainfall > MOSSY_RAINFALL && rng.next_bool();
        out.push(Placement {
            pos: [16 * chunk_x, floor + 1, 16 * chunk_z],
            block: TerrainBlock::Rock(surface_rock, loose(mossy, rng)),
            condition: Condition::ForestGroundcover,
        });
    }
    out
}

/// One or two loose stones, at random.
///
/// * `mossy`: Whether they're mossy.
/// * `rng`: Random numbers: one is drawn.
fn loose(mossy: bool, rng: &mut Rng) -> RockForm {
    let pebbles = if rng.next_bool() {
        Pebbles::Two
    } else {
        Pebbles::One
    };
    if mossy {
        RockForm::MossyLoose(pebbles)
    } else {
        RockForm::Loose(pebbles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cave_rocks_lie_in_carved_tunnels_at_the_chunks_corner_not_in_noise_caves() {
        // A shaft from y 0 to 9 all over the chunk, granite round it.
        let mut chunk = hillside();
        let mut opened = CarvingMask::new();
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
            for y in -20..40 {
                let open = (0..10).contains(&y);
                let rock = TerrainBlock::Rock(Rock::Granite, RockForm::Raw);
                let block = if open { TerrainBlock::Air } else { rock };
                chunk.set(x, (y - MIN_Y) as usize, z, block);
                if open {
                    opened.set(x, (y - MIN_Y) as usize, z);
                }
            }
        }
        let rocks = |cave_air: &CarvingMask| -> Vec<Placement> {
            (0..400)
                .flat_map(|seed| {
                    let rng = &mut Rng::new(seed);
                    place_cave_rocks(&chunk, cave_air, (2, -1), Rock::Chalk, 100.0, rng)
                })
                .collect()
        };
        let found = rocks(&CarvingMask::new());
        assert!(found.len() > 10, "{}", found.len());
        for p in &found {
            assert_eq!(p.pos, [32, 0, -16], "on the floor of the corner's column");
            assert!(matches!(
                p.block,
                TerrainBlock::Rock(Rock::Chalk, RockForm::Loose(_))
            ));
        }
        assert!(rocks(&opened).is_empty(), "cave air");
    }
    use crate::{features::apply, surface::ColumnClimate};

    fn climate(rainfall: f32) -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature: 10.0,
            rainfall,
            rain_variance: 0.0,
            base_groundwater: 0.0,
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
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::DIRT);
                }
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::GRASS);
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
