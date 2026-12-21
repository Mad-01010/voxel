//! Wild crops (TFC's `crops` feature list, first of the crops and plants in its
//! `land_plants`): 29 crops, each a feature of its own, tried once per chunk in TFC's
//! order ([`Crop::ALL`]). Like the flower patches ([`crate::plants`]): a one in `rarity`
//! chance, a random column, and if the climate and forest there suit the crop, a patch
//! of `tries` crops scattered around it.
//!
//! TFC's quirk kept: a crop patch's placement has no heightmap step before its climate
//! check, so the climate is read at the bottom of the world (y -64), where the
//! temperature isn't cooled for height. Wild crops grow as high up as the climate at
//! sea level allows.
//!
//! Each try lands on its column's surface (TFC's `WORLD_SURFACE_WG`), in air or a
//! replaceable plant ([`crate::features::worldgen_replaceable`]), on dirt (TFC's `wild_crop_grows_on`, the
//! `dirt` tag). How it's placed depends on its kind ([`CropKind`]):
//!
//! * one block (`simple_block`), or two, a bottom and a top (`tall_wild_crop`: the top
//!   goes in over whatever is above, unchecked, as TFC's `placeTwoHalves` does);
//! * rice (`block_with_fluid`): on the bed (`OCEAN_FLOOR_WG`), dry or holding fresh water
//!   one block deep, with no water above it (`FloodedWildCropBlock.canSurvive`). Its
//!   `shallow_water` placement starts at the bed, so the block it looks at first is the
//!   ground, never water: it only ever draws a number, which is kept;
//! * pumpkin and melon (`spreading_crop`): deliberately left out, for good (the user's
//!   choice). TFC only puts the crop in with its fruit beside it, and the fruit (TFC's
//!   pumpkin and melon blocks) is drawn with Minecraft's models and textures, which
//!   aren't open source. Their random numbers up to the fruit's direction are still
//!   drawn, so the other crops land where they would with them.
//!
//! TFC places them unripe (`mature` false) and its random ticks ripen them in season;
//! the engine draws them ripe from June to October (TFC's `wildCropMaturityStartMonth`
//! and `wildCropMaturityEndMonth`), so no state is kept for it.
//!
//! Departure: TFC's crops come before the forest's litter and the grasses in one list,
//! each feature with its own random numbers; here they come first too, with their own
//! stream ([`crop_rng`]), so they don't move the plants that follow.
//!
//! Must not depend on the engine: it only produces [`Placements`].

use crate::{
    features::{Condition, Placement, Placements, Step},
    fill::{MIN_Y, TerrainBlock},
    plants::{Half, PlantClimate},
    rng::Rng,
    surface::ChunkClimate,
    trees::forest::{ForestType, temperature_at},
};

pub use crate::plants::table::Crop;

/// How a crop's feature places it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropKind {
    /// One block (TFC's `simple_block`).
    Single,
    /// Two blocks, a bottom and a top (`tall_wild_crop`).
    Tall,
    /// One block on the bed, dry or holding fresh water (`block_with_fluid`): rice.
    Flooded,
    /// One block with its fruit beside it (`spreading_crop`): pumpkin and melon, which
    /// are never placed (see the module docs).
    Spreading,
}

/// Where and how often a crop grows: TFC's `<crop>_patch` placed feature (rarity,
/// climate) and configured feature (a random patch of tries).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropPatch {
    /// One chunk in this many tries the crop at all.
    pub rarity: u32,
    /// How many crops a patch tries to place.
    pub tries: u32,
    /// How far from the patch's centre they land, on x and z, at most.
    pub spread: u32,
    /// The climate at the patch's centre (at the bottom of the world).
    pub climate: PlantClimate,
    /// The forest density at the chunk, 0 (none) to 4 (thickest): inclusive bounds.
    pub forest: (u8, u8),
}

impl Crop {
    /// The block each try places: the crop, or a tall crop's bottom (its top goes in with
    /// it).
    pub fn block(self) -> TerrainBlock {
        TerrainBlock::Crop(self, Half::Lower)
    }

    /// The condition each try is placed under.
    pub fn condition(self) -> Condition {
        match self.kind() {
            CropKind::Flooded => Condition::FloodedCrop,
            _ => Condition::WildCrop,
        }
    }
}

/// Salt for the crops' random numbers.
const CROP_SALT: u64 = 0x6372_6f70_7321_2121; // "crops!!!"

/// A chunk's random numbers for its wild crops.
///
/// * `seed`: The world seed.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
pub fn crop_rng(seed: u64, chunk_x: i32, chunk_z: i32) -> Rng {
    Rng::from_parts(&[
        seed,
        CROP_SALT,
        chunk_x as u32 as u64,
        chunk_z as u32 as u64,
    ])
}

/// Whether a wild crop can be put in a cell (TFC's `replaceable` and `would_survive`
/// filters): the cell is replaceable and holds no water, and the block under it is dirt
/// (TFC's `wild_crop_grows_on`). A tall crop also needs a cell above it in the world.
///
/// * `cell`, `fluid`: The block in the cell, and any water there.
/// * `below`: The block under it.
pub fn wild_crop_fits(
    cell: TerrainBlock,
    fluid: Option<crate::fluid::Fluid>,
    below: TerrainBlock,
) -> bool {
    crate::features::worldgen_replaceable(cell) && fluid.is_none() && crate::features::dirt(below)
}

/// Whether rice can be put in a cell (TFC's `BlockWithFluidFeature` with
/// `FloodedWildCropBlock.canSurvive`): air, a replaceable plant or plain fresh water
/// (which it then holds), on dirt, with no water in the cell above.
///
/// * `cell`, `fluid`: The block in the cell, and any water there.
/// * `below`: The block under it.
/// * `above_fluid`: Any water in the cell above.
pub fn flooded_crop_fits(
    cell: TerrainBlock,
    fluid: Option<crate::fluid::Fluid>,
    below: TerrainBlock,
    above_fluid: Option<crate::fluid::Fluid>,
) -> bool {
    use crate::fluid::Fluid;
    let room = match cell {
        TerrainBlock::Water(Fluid::Fresh) => true,
        other => crate::features::worldgen_replaceable(other) && fluid.is_none(),
    };
    room && crate::features::dirt(below) && above_fluid.is_none()
}

/// A chunk's wild crops: each of TFC's `crops` features in its order.
///
/// For each crop: a one in `rarity` chance; a random column; and if the climate there
/// (at the bottom of the world: see the module docs) and the chunk's forest density suit
/// it, a patch of `tries` crops, each up to `spread` blocks away on x and z (as
/// Minecraft's `random_patch` scatters them).
///
/// * `out`: Where the crops go.
/// * `chunk`: Its position, in chunks.
/// * `forest`: Its forest type.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers for crops ([`crop_rng`]).
///
/// Returns how many crops it tried to place.
pub fn place_crops(
    out: &mut Placements,
    (chunk_x, chunk_z): (i32, i32),
    forest: ForestType,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let (x0, z0) = (16 * chunk_x, 16 * chunk_z);
    let density = forest.stats().density;
    let mut tried = 0;
    for crop in Crop::ALL {
        let patch = crop.patch();
        if rng.below(patch.rarity) != 0 {
            continue;
        }
        let (x, z) = (x0 + rng.below(16) as i32, z0 + rng.below(16) as i32);
        let column = climate.at(x, z);
        if !(patch.forest.0..=patch.forest.1).contains(&density)
            || !patch.climate.fits(
                temperature_at(MIN_Y, column.temperature),
                column.average_groundwater(),
                column.rain_variance,
            )
        {
            continue;
        }
        for _ in 0..patch.tries {
            let mut spread = |reach: u32| rng.below(reach + 1) as i32 - rng.below(reach + 1) as i32;
            let (dx, _dy, dz) = (spread(patch.spread), spread(1), spread(patch.spread));
            match crop.kind() {
                // `shallow_water` (see the module docs): always passes, a number drawn.
                CropKind::Flooded => {
                    rng.next_f64();
                }
                // Left out (see the module docs).
                CropKind::Spreading => continue,
                CropKind::Single | CropKind::Tall => {}
            }
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos: [x + dx, 0, z + dz],
                    block: crop.block(),
                    condition: crop.condition(),
                },
            );
        }
        tried += patch.tries as usize;
    }
    tried
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        features::apply,
        fill::{MIN_Y, TerrainChunk},
        fluid::Fluid,
        surface::ColumnClimate,
        wood::{Wood, WoodPart},
    };

    /// Flat grass at y 63 (TFC), everywhere.
    fn meadow() -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::GRASS);
                chunk.set_height(x, z, 63);
            }
        }
        chunk
    }

    fn cell(y: i32) -> usize {
        (y - MIN_Y) as usize
    }

    /// Puts one crop at each column, by its own condition, and applies them.
    fn plant(chunk: &mut TerrainChunk, crop: Crop, columns: &[(i32, i32)]) {
        let mut out = Placements::new(0, 0);
        for &(x, z) in columns {
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos: [x, 0, z],
                    block: crop.block(),
                    condition: crop.condition(),
                },
            );
        }
        apply(chunk, 0, 0, &[&out]);
    }

    #[test]
    fn rice_is_flooded_maize_tall_and_wheat_single() {
        assert_eq!(Crop::Rice.kind(), CropKind::Flooded);
        assert_eq!(Crop::Maize.kind(), CropKind::Tall);
        assert_eq!(Crop::Wheat.kind(), CropKind::Single);
        assert_eq!(Crop::Pumpkin.kind(), CropKind::Spreading);
        assert_eq!(Crop::ALL.len(), 29);
    }

    #[test]
    fn a_wild_crop_grows_on_dirt_in_air_or_over_short_grass_but_not_in_water() {
        let mut chunk = meadow();
        let grass = TerrainBlock::ShortGrass(
            crate::plants::GrassSpecies::Bluegrass,
            crate::plants::GrassHeight::Full,
        );
        chunk.set(2, cell(64), 2, grass);
        chunk.set(3, cell(63), 3, TerrainBlock::Sand);
        chunk.set(4, cell(64), 4, TerrainBlock::Water(Fluid::Fresh));
        plant(&mut chunk, Crop::Wheat, &[(1, 1), (2, 2), (3, 3), (4, 4)]);

        let wheat = TerrainBlock::Crop(Crop::Wheat, Half::Lower);
        assert_eq!(chunk.get(1, cell(64), 1), wheat, "on grass");
        assert_eq!(chunk.get(2, cell(64), 2), wheat, "over short grass");
        assert_eq!(chunk.get(3, cell(64), 3), TerrainBlock::Air, "not on sand");
        assert_eq!(chunk.get(4, cell(64), 4), TerrainBlock::Water(Fluid::Fresh));
        assert_eq!(
            chunk.get(1, cell(65), 1),
            TerrainBlock::Air,
            "one block tall"
        );
    }

    #[test]
    fn a_tall_crop_puts_its_top_over_whatever_is_above() {
        let mut chunk = meadow();
        let leaves = TerrainBlock::Wood(Wood::Oak, WoodPart::Leaves);
        chunk.set(1, cell(65), 1, leaves);
        plant(&mut chunk, Crop::Maize, &[(1, 1)]);
        assert_eq!(
            chunk.get(1, cell(64), 1),
            TerrainBlock::Crop(Crop::Maize, Half::Lower)
        );
        assert_eq!(
            chunk.get(1, cell(65), 1),
            TerrainBlock::Crop(Crop::Maize, Half::Upper)
        );
    }

    #[test]
    fn rice_grows_dry_or_in_fresh_water_one_deep() {
        let mut chunk = meadow();
        chunk.set(2, cell(64), 2, TerrainBlock::Water(Fluid::Fresh));
        chunk.set(3, cell(64), 3, TerrainBlock::Water(Fluid::Fresh));
        chunk.set(3, cell(65), 3, TerrainBlock::Water(Fluid::Fresh));
        chunk.set(4, cell(64), 4, TerrainBlock::Water(Fluid::Salt));
        plant(&mut chunk, Crop::Rice, &[(1, 1), (2, 2), (3, 3), (4, 4)]);

        let rice = TerrainBlock::Crop(Crop::Rice, Half::Lower);
        assert_eq!(chunk.get(1, cell(64), 1), rice, "dry");
        assert_eq!(chunk.fluid(1, cell(64), 1), None);
        assert_eq!(chunk.get(2, cell(64), 2), rice, "in water one deep");
        assert_eq!(chunk.fluid(2, cell(64), 2), Some(Fluid::Fresh));
        assert_ne!(chunk.get(3, cell(64), 3), rice, "water above it");
        assert_ne!(chunk.get(4, cell(64), 4), rice, "salt water");
    }

    /// Which crops a chunk tries, over many chunks, in one climate.
    fn crops_tried(temperature: f32, rainfall: f32) -> std::collections::HashSet<TerrainBlock> {
        let climate = ChunkClimate::uniform(ColumnClimate {
            temperature,
            rainfall,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        });
        let mut seen = std::collections::HashSet::new();
        for cx in 0..60 {
            for cz in 0..60 {
                let mut out = Placements::new(cx, cz);
                place_crops(
                    &mut out,
                    (cx, cz),
                    ForestType::Grassland,
                    &climate,
                    &mut crop_rng(7, cx, cz),
                );
                seen.extend(out.step(Step::SurfaceDecoration).iter().map(|p| p.block));
            }
        }
        seen
    }

    #[test]
    fn only_crops_whose_climate_fits_are_tried_and_never_pumpkins_or_melons() {
        let cool = crops_tried(10.0, 250.0);
        assert!(cool.contains(&Crop::Wheat.block()), "-9.4 to 15.8 °C");
        assert!(!cool.contains(&Crop::Sugarcane.block()), "17.6 °C and up");
        let hot = crops_tried(30.0, 250.0);
        assert!(!hot.contains(&Crop::Wheat.block()));
        assert!(hot.contains(&Crop::Sugarcane.block()));
        for seen in [cool, hot] {
            assert!(!seen.contains(&Crop::Pumpkin.block()));
            assert!(!seen.contains(&Crop::Melon.block()));
        }
    }

    #[test]
    fn the_climate_is_read_at_the_bottom_of_the_world_so_height_never_cools_it() {
        assert_eq!(temperature_at(MIN_Y, 12.5), 12.5);
    }
}
