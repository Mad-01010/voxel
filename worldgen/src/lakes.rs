//! Lakes: fresh water filling the hollows of the land (TFC's `flood_fill_lake`,
//! `FloodFillLakeFeature`, in every biome's `large_features` but the burren and shilin
//! karst, always last).
//!
//! One chunk in five tries one, at a random column whose climate is mild and wet
//! enough. From one block above the column's surface, a flood fill spreads through every
//! open, dry block it can reach at that level or below (sideways and down, never up).
//! If it stays within the chunk and 14 blocks around it, and fills at least 20 blocks,
//! all of them become fresh water, and the grass under the lake loses its grass. On flat
//! ground or a slope the fill runs out of the box and there's no lake: only a hollow
//! with a rim all round holds one.
//!
//! The fill reads the ground through [`Ground`]: in the chunk itself its blocks, past its
//! edge only the terrain's shape (solid up to the surface, water to the sea). So a cave
//! that opens in a neighbouring chunk isn't seen, where TFC would pour the lake into it
//! (or give up, if it led out of the box); nor are the trees the forests have just
//! placed, whose logs and leaves TFC's water goes round. At apply time each block is
//! filled only if it's still open and dry ([`Condition::Lake`]).
//!
//! TFC's lakes don't get their water plants: those are worked out with the rest of the
//! decoration from the terrain before any feature, so they don't see the lake. (Also a
//! departure: the sea's and rivers' plants are unaffected.)
//!
//! Depends on the features' [`Ground`] and placements, the climate, and the biomes.

use crate::{
    biome::Biome,
    features::{self, Condition, Ground, Placement, Placements, SoilChange, Step},
    fill::{MIN_Y, TerrainBlock, WORLD_HEIGHT},
    fluid::Fluid,
    rng::Rng,
    soil_surface::temperature_at,
    surface::ChunkClimate,
    wood::WoodPart,
};
use std::collections::HashSet;

/// One chunk in this many tries a lake (the placed feature's `rarity_filter`).
pub const RARITY: u32 = 5;

/// How far past the chunk's edge a lake may reach (TFC's bounding box, the chunk and 14
/// blocks round it).
pub const REACH: i32 = 14;

/// The fewest blocks a lake can have: smaller hollows are left dry.
pub const MIN_BLOCKS: usize = 20;

/// The coldest a lake's column may be, °C, cooled for its height (the placed feature's
/// `tfc:climate` filter).
pub const MIN_TEMPERATURE: f32 = -17.0;

/// The least average groundwater a lake's column may have, mm.
pub const MIN_GROUNDWATER: f32 = 125.0;

/// The lowest TFC y the search for the column's ground goes down to (TFC stops at 11).
const LOWEST_START: i32 = 11;

/// Salt for [`lake_rng`].
const LAKE_SALT: u64 = 0x6c61_6b65_7321_2121; // "lakes!!!"

/// Whether a biome has lakes (TFC's `#tfc:feature/surface_flood_fill_lakes` in its
/// `large_features`): all but the burren and shilin karst.
///
/// * `biome`: The biome.
pub fn has_lakes(biome: Biome) -> bool {
    use Biome::*;
    !matches!(
        biome,
        BurrenBadlands
            | BurrenBadlandsTall
            | BurrenPlains
            | BurrenPlateau
            | BurrenRocheMoutonee
            | ShilinCanyons
            | ShilinHighlands
            | ShilinHills
            | ShilinPlains
            | ShilinPlateau
    )
}

/// The lake's random numbers for one chunk: its own stream, as TFC gives each placed
/// feature one.
///
/// * `seed`: The world seed.
/// * `chunk_x`, `chunk_z`: The chunk.
pub fn lake_rng(seed: u64, chunk_x: i32, chunk_z: i32) -> Rng {
    Rng::from_parts(&[
        seed,
        LAKE_SALT,
        chunk_x as u32 as u64,
        chunk_z as u32 as u64,
    ])
}

/// What a flood fill pours, and how (TFC's `FloodFillLakeConfig`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filling {
    /// What goes in: water, or lava.
    pub block: TerrainBlock,
    /// Whether it may take the place of fresh water (`replace_fluids`, which is fresh
    /// water or nothing in every config).
    pub replaces_water: bool,
    /// Whether it fills to the brim (`overfill`): once the first layer holds, layer after
    /// layer on top, until one would leak.
    pub overfill: bool,
}

impl Filling {
    /// An ordinary lake: fresh water, one block over the lowest ground.
    pub const LAKE: Filling = Filling {
        block: TerrainBlock::Water(Fluid::Fresh),
        replaces_water: false,
        overfill: false,
    };
}

/// Whether a lake can fill this block (TFC's `isFloodFillable`): it isn't solid, isn't
/// leaves, and holds no fluid but one the lake replaces. Ice, logs, leaves and lava
/// aren't; air and the small things that don't fill their cell (plants, spikes, twigs,
/// loose rocks) are.
///
/// * `block`: The block.
/// * `fluid`: The water in its cell, if any (plain water, or held by the block).
/// * `replaces_water`: Whether fresh water gives way ([`Filling::replaces_water`]).
pub fn fillable(block: TerrainBlock, fluid: Option<Fluid>, replaces_water: bool) -> bool {
    gives_way(fluid, replaces_water)
        && !matches!(
            block,
            TerrainBlock::Lava
                | TerrainBlock::Ice
                | TerrainBlock::SeaIce
                | TerrainBlock::Wood(_, WoodPart::Leaves | WoodPart::Log(_) | WoodPart::Bark)
        )
        && !features::ground(block)
}

/// Whether what water a cell has, if any, gives way to a lake (TFC's `shouldReplace`).
fn gives_way(fluid: Option<Fluid>, replaces_water: bool) -> bool {
    match fluid {
        None => true,
        Some(fluid) => replaces_water && fluid == Fluid::Fresh,
    }
}

/// What the lake sees at a block: whether it can go in.
///
/// * `ground`: The ground: the chunk's blocks, and past it, its shape.
/// * `pos`: The block, in world coordinates (TFC y).
/// * `replaces_water`: As in [`fillable`].
fn open(ground: &impl Ground, [x, y, z]: [i32; 3], replaces_water: bool) -> bool {
    if !(MIN_Y..MIN_Y + WORLD_HEIGHT as i32).contains(&y) {
        return false;
    }
    let fluid = ground.fluid(x, y, z);
    match ground.block(x, y, z) {
        // The terrain holds no water in its blocks: only plain water is wet.
        Some(block) => fillable(block, fluid, replaces_water),
        None => gives_way(fluid, replaces_water) && (fluid.is_some() || !ground.solid(x, y, z)),
    }
}

/// Maybe a lake in a chunk, as [`Step::LargeFeatures`] placements: fresh water in each
/// block ([`Condition::Lake`]), and under its lowest blocks, grass made bare
/// ([`SoilChange::Bare`]).
///
/// * `out`: Where the placements go.
/// * `ground`: The ground around the chunk.
/// * `climate`: The chunk's climate.
/// * `(chunk_x, chunk_z)`: The chunk.
/// * `rng`: The lake's random numbers ([`lake_rng`]).
///
/// Returns how many blocks of water the lake has, or 0 if there's none.
pub fn place_lake(
    out: &mut Placements,
    ground: &impl Ground,
    climate: &ChunkClimate,
    (chunk_x, chunk_z): (i32, i32),
    rng: &mut Rng,
) -> usize {
    if !rng.one_in(RARITY) {
        return 0;
    }
    let x = 16 * chunk_x + rng.below(16) as i32;
    let z = 16 * chunk_z + rng.below(16) as i32;
    // TFC's world surface height map: the first air above the column, water counting
    // as ground.
    let mut y = MIN_Y + WORLD_HEIGHT as i32;
    while y > MIN_Y && ground.block(x, y - 1, z) == Some(TerrainBlock::Air) {
        y -= 1;
    }
    let column = climate.at(x, z);
    if temperature_at(y, column.temperature) < MIN_TEMPERATURE
        || column.average_groundwater() < MIN_GROUNDWATER
    {
        return 0;
    }
    fill_hollow(out, ground, (chunk_x, chunk_z), [x, y, z], Filling::LAKE).len()
}

/// Fills the hollow under a position, if it's one that holds a lake (TFC's
/// `FloodFillLakeFeature.place`), as [`Step::LargeFeatures`] placements: the filling in
/// each block ([`Condition::Lake`]), and under its lowest blocks, grass made bare
/// ([`SoilChange::Bare`]).
///
/// * `out`: Where the placements go.
/// * `ground`: The ground around the chunk.
/// * `(chunk_x, chunk_z)`: The chunk the position is in.
/// * `start`: Where to start from: the first air above the column ([`Ground::world_surface`]).
/// * `filling`: What to fill it with.
///
/// Returns the blocks filled, in order, or none if it wouldn't hold (fewer than
/// [`MIN_BLOCKS`], or a way out of the box).
pub fn fill_hollow(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    [x, y, z]: [i32; 3],
    filling: Filling,
) -> Vec<[i32; 3]> {
    // Down to the lowest point of the column (the surface block itself: TFC walks down
    // from the height map through the air), then fill from just above it.
    let mut at = y;
    while ground.block(x, at, z) == Some(TerrainBlock::Air) && at > LOWEST_START {
        at -= 1;
    }
    let mut filled = HashSet::new();
    let mut start = [x, at + 1, z];
    let replaces_water = filling.replaces_water;
    if !flood_layer(
        ground,
        (chunk_x, chunk_z),
        start,
        replaces_water,
        &mut filled,
    ) {
        return Vec::new();
    }
    if filling.overfill {
        // Ends at a ceiling, at the brim (where it would run out of the box), or at
        // something it can't fill.
        loop {
            start[1] += 1;
            if !flood_layer(
                ground,
                (chunk_x, chunk_z),
                start,
                replaces_water,
                &mut filled,
            ) {
                break;
            }
        }
    }
    if filled.len() < MIN_BLOCKS {
        return Vec::new();
    }
    // A fixed order: the set's own order changes from run to run.
    let mut filled: Vec<[i32; 3]> = filled.into_iter().collect();
    filled.sort();
    for &pos in &filled {
        out.push(
            Step::LargeFeatures,
            Placement {
                pos,
                block: filling.block,
                condition: Condition::Lake { replaces_water },
            },
        );
        let [px, py, pz] = pos;
        let bed = [px, py - 1, pz];
        if filled.binary_search(&bed).is_err() {
            out.push(
                Step::LargeFeatures,
                Placement {
                    pos: bed,
                    block: TerrainBlock::Air,
                    condition: Condition::Soil(SoilChange::Bare),
                },
            );
        }
    }
    filled
}

/// TFC's `floodFillLayer`: every block reachable from `start` through open blocks
/// ([`open`]) not filled yet, sideways and down, no higher than `start`.
///
/// * `ground`: The ground.
/// * `(chunk_x, chunk_z)`: The chunk the lake is in: it may reach [`REACH`] past it.
/// * `start`: Where the water starts.
/// * `replaces_water`: As in [`fillable`].
/// * `filled`: What's filled so far. The new blocks are added, if the layer holds.
///
/// Returns whether it holds: not if `start` isn't open or the water would run out of the
/// box (TFC's other failure, a block of its `cancels_flood_fill_lake` tag, is bamboo, which
/// there isn't).
fn flood_layer(
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    start: [i32; 3],
    replaces_water: bool,
    filled: &mut HashSet<[i32; 3]>,
) -> bool {
    if !open(ground, start, replaces_water) {
        return false;
    }
    let (min_x, min_z) = (16 * chunk_x - REACH, 16 * chunk_z - REACH);
    let (max_x, max_z) = (16 * chunk_x + 15 + REACH, 16 * chunk_z + 15 + REACH);
    filled.insert(start);
    // What this layer added, to take back if it leaks.
    let mut added = vec![start];
    let mut stack = vec![start];
    while let Some([x, y, z]) = stack.pop() {
        // Minecraft's `Direction.values()`: down, up and the four sides. Up never gets
        // past `start`'s level, which is where everything starts.
        let next = [
            [x, y - 1, z],
            [x, y + 1, z],
            [x, y, z - 1],
            [x, y, z + 1],
            [x - 1, y, z],
            [x + 1, y, z],
        ];
        for pos in next {
            if pos[1] > start[1] || filled.contains(&pos) || !open(ground, pos, replaces_water) {
                continue;
            }
            let inside = (min_x..=max_x).contains(&pos[0]) && (min_z..=max_z).contains(&pos[2]);
            if !inside {
                for pos in added {
                    filled.remove(&pos);
                }
                return false;
            }
            filled.insert(pos);
            added.push(pos);
            stack.push(pos);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fill::TerrainChunk,
        soil::{Soil, SoilBlock},
        surface::ColumnClimate,
        trees::tree::Only,
    };

    /// A chunk of grass at y 70, over dirt, with a hollow dug into it: `depth` deep over
    /// `x0..x1`, `z0..z1`. Its neighbours (as [`Only`] carries the edge on) are flat.
    fn hollow(depth: i32, (x0, x1): (usize, usize), (z0, z1): (usize, usize)) -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                let dug = (x0..x1).contains(&x) && (z0..z1).contains(&z);
                let top = if dug { 70 - depth } else { 70 };
                for y in 50..top {
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::DIRT);
                }
                chunk.set(x, (top - MIN_Y) as usize, z, TerrainBlock::GRASS);
                chunk.set_height(x, z, top);
            }
        }
        chunk
    }

    fn mild() -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature: 10.0,
            rainfall: 300.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        })
    }

    /// The lake a chunk gets, trying seeds until one rolls a column inside the hollow.
    fn lake_in(chunk: &TerrainChunk, climate: &ChunkClimate) -> Option<Placements> {
        (0..200).find_map(|seed| {
            let mut out = Placements::new(0, 0);
            (place_lake(&mut out, &Only(chunk), climate, (0, 0), &mut Rng::new(seed)) > 0)
                .then_some(out)
        })
    }

    #[test]
    fn a_hollow_fills_to_its_rim_and_its_floor_loses_its_grass() {
        // 6 by 6, 2 deep: the floor is at y 68. TFC fills from the surface + 1 down, so
        // the water is one layer at 69, a block under the rim's top.
        let chunk = hollow(2, (4, 10), (4, 10));
        let out = lake_in(&chunk, &mild()).expect("a lake");
        let placed = out.step(Step::LargeFeatures);
        let water: Vec<_> = placed
            .iter()
            .filter(|p| matches!(p.condition, Condition::Lake { .. }))
            .collect();
        assert_eq!(
            water.len(),
            36,
            "one layer: the start's own level, the floor + 1"
        );
        assert!(water.iter().all(|p| p.pos[1] == 69));
        assert!(
            water
                .iter()
                .all(|p| p.block == TerrainBlock::Water(Fluid::Fresh))
        );
        let bare = placed
            .iter()
            .filter(|p| p.condition == Condition::Soil(SoilChange::Bare))
            .count();
        assert_eq!(bare, 36, "the floor under every column");
    }

    #[test]
    fn flat_ground_and_small_hollows_hold_no_lake() {
        assert!(
            lake_in(&hollow(0, (0, 0), (0, 0)), &mild()).is_none(),
            "flat"
        );
        // 4 by 4 is 16 blocks: under the 20 a lake needs.
        assert!(
            lake_in(&hollow(3, (6, 10), (6, 10)), &mild()).is_none(),
            "small"
        );
        // 5 by 4 is 20: just enough.
        assert!(
            lake_in(&hollow(1, (6, 11), (6, 10)), &mild()).is_some(),
            "20"
        );
    }

    #[test]
    fn a_hollow_open_to_the_side_drains() {
        // Dug right through the chunk's west edge: past it the ground is lower (Only
        // carries the edge column on), so the water runs out of the box.
        let chunk = hollow(2, (0, 10), (4, 10));
        assert!(lake_in(&chunk, &mild()).is_none());
    }

    #[test]
    fn too_cold_or_too_dry_ground_has_no_lakes() {
        let chunk = hollow(2, (4, 10), (4, 10));
        let climate = |temperature, rainfall| {
            ChunkClimate::uniform(ColumnClimate {
                temperature,
                rainfall,
                rain_variance: 0.0,
                base_groundwater: 0.0,
            })
        };
        assert!(lake_in(&chunk, &climate(-20.0, 300.0)).is_none(), "cold");
        assert!(lake_in(&chunk, &climate(10.0, 100.0)).is_none(), "dry");
    }

    #[test]
    fn water_fills_what_doesnt_fill_its_cell_and_nothing_else() {
        let fills = |block, fluid| fillable(block, fluid, false);
        assert!(fills(TerrainBlock::Air, None));
        assert!(!fills(TerrainBlock::Air, Some(Fluid::Fresh)));
        assert!(!fills(TerrainBlock::Water(Fluid::Salt), Some(Fluid::Salt)));
        assert!(!fills(TerrainBlock::Ice, None));
        assert!(!fills(TerrainBlock::Lava, None));
        assert!(!fills(TerrainBlock::DIRT, None));
        let oak = crate::wood::Wood::Oak;
        assert!(!fills(TerrainBlock::Wood(oak, WoodPart::Leaves), None));
        assert!(!fills(TerrainBlock::Wood(oak, WoodPart::Bark), None));
        assert!(fills(TerrainBlock::Wood(oak, WoodPart::Twig), None));
        assert!(!fills(
            TerrainBlock::Soil(SoilBlock::RootedDirt, Soil::Entisol),
            None
        ));
    }

    #[test]
    fn only_a_filling_that_replaces_water_takes_its_place_and_only_fresh() {
        let (fresh, salt) = (Fluid::Fresh, Fluid::Salt);
        assert!(fillable(TerrainBlock::Water(fresh), Some(fresh), true));
        assert!(!fillable(TerrainBlock::Water(fresh), Some(fresh), false));
        assert!(!fillable(TerrainBlock::Water(salt), Some(salt), true));
    }

    #[test]
    fn an_overfilled_hollow_fills_to_the_brim_and_an_ordinary_lake_only_its_first_layer() {
        let chunk = hollow(3, (4, 10), (4, 10));
        let fill = |overfill| {
            let filling = Filling {
                overfill,
                ..Filling::LAKE
            };
            let mut out = Placements::new(0, 0);
            fill_hollow(&mut out, &Only(&chunk), (0, 0), [6, 71, 6], filling)
        };
        let levels = |blocks: &[[i32; 3]]| {
            let ys: std::collections::BTreeSet<i32> = blocks.iter().map(|p| p[1]).collect();
            ys.into_iter().collect::<Vec<_>>()
        };
        assert_eq!(levels(&fill(false)), [68]);
        let full = fill(true);
        // The rim's top block is 70: lava at 71 would spread over the plain.
        assert_eq!(levels(&full), [68, 69, 70]);
        assert_eq!(full.len(), 3 * 36, "the layer that leaked left nothing");
    }

    #[test]
    fn the_karst_has_no_lakes() {
        assert!(has_lakes(Biome::Plains) && has_lakes(Biome::SaltMarsh));
        assert!(!has_lakes(Biome::ShilinHills) && !has_lakes(Biome::BurrenPlains));
    }
}
