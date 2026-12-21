//! Loose ground that would fall into the caves under it, held up or taken away: TFC's
//! `erosion` feature (`ErosionFeature`), the first of every biome's, run once the caves are
//! carved and before anything else goes in.
//!
//! In TFC, soil, gravel, sand and cobble slide down when nothing holds them
//! ([`can_landslide`]), so a world made with them hanging over caves would fall in as soon as
//! it's touched. Going down each column, where such a run of blocks ends over something open:
//!
//! - if it's two or more thick, its lowest block becomes hardened rock
//!   ([`RockForm::Hardened`]), which doesn't fall;
//! - if it's one thick with air over it, it's taken away;
//! - otherwise that one block becomes hardened rock.
//!
//! And every raw rock block over something open becomes hardened, so it doesn't cave in. The
//! ceilings of caves are therefore hardened rock, and as veins only go in raw rock (but for
//! dikes), ore shows in the walls and floors of caves, not in their ceilings.
//!
//! What's left where a block is taken away is the aquifers' to say ([`Filling`]).
//!
//! Must not depend on the engine: it only changes a [`TerrainChunk`].

use crate::{
    caves::Filling,
    fill::{MIN_Y, TerrainBlock, TerrainChunk, WORLD_HEIGHT},
    rock::{Rock, RockForm},
    soil::SoilBlock,
};

/// Whether a block slides down when nothing holds it up (TFC's landslide recipes and its
/// `can_landslide` tag): every soil but muddy roots, kaolin, sand, gravel, cobble and
/// deposits. Not rock, sandstone, snow, ice, peat or dried mud.
///
/// * `block`: The block.
pub fn can_landslide(block: TerrainBlock) -> bool {
    use TerrainBlock::*;
    match block {
        Soil(kind, _) => kind != SoilBlock::MuddyRoots,
        Rock(_, form) => matches!(
            form,
            RockForm::Gravel | RockForm::Cobble | RockForm::MossyCobble | RockForm::Deposit(_)
        ),
        Sand | Gravel | Kaolin(_) | YellowSand | RedSand | BrownSand | WhiteSand | PinkSand
        | BlackSand | GreenSand => true,
        _ => false,
    }
}

/// Whether something can fall through a block (TFC's `canFallThrough`: its top isn't a whole
/// face): air, water and lava, as nothing else open is in the ground yet.
fn open(block: TerrainBlock) -> bool {
    matches!(
        block,
        TerrainBlock::Air | TerrainBlock::Water(_) | TerrainBlock::Lava
    )
}

/// Erodes a chunk (see the module docs).
///
/// * `chunk`: The chunk, its surfaces laid and its caves carved.
/// * `rock_at`: The rock layers' rock at a local position (x, TFC y, z).
/// * `filling`: What an opened block becomes.
pub fn erode(chunk: &mut TerrainChunk, rock_at: &dyn Fn(i32, i32, i32) -> Rock, filling: Filling) {
    for z in 0..16 {
        for x in 0..16 {
            erode_column(chunk, (x, z), rock_at, filling);
        }
    }
}

/// Erodes one column, from the top down.
///
/// * `x`, `z`: The column, local.
fn erode_column(
    chunk: &mut TerrainChunk,
    (x, z): (usize, usize),
    rock_at: &dyn Fn(i32, i32, i32) -> Rock,
    filling: Filling,
) {
    let hardened = |y: usize| {
        let rock = rock_at(x as i32, y as i32 + MIN_Y, z as i32);
        TerrainBlock::Rock(rock, RockForm::Hardened)
    };
    // The first block over the ground and its water: TFC's `WORLD_SURFACE_WG` height.
    let mut top = ((chunk.height(x, z) + 1 - MIN_Y).max(0) as usize).min(WORLD_HEIGHT - 1);
    while top + 1 < WORLD_HEIGHT && chunk.get(x, top, z) != TerrainBlock::Air {
        top += 1;
    }
    // Whether the block above slides, the lowest block above that doesn't, and the rock of
    // the block above if that's raw.
    let mut sliding = false;
    let mut last_safe = top;
    let mut raw_above: Option<Rock> = None;
    for y in (0..=top).rev() {
        let block = chunk.get(x, y, z);
        if can_landslide(block) {
            sliding = true;
        } else {
            if sliding && open(block) {
                // Everything from y + 1 up to `last_safe` would fall through here.
                let thin = last_safe <= y + 2;
                let bare = y + 2 >= WORLD_HEIGHT || chunk.get(x, y + 2, z) == TerrainBlock::Air;
                let left = (thin && bare).then(|| filling([x, y + 1, z], -1.0));
                let support = left.flatten().unwrap_or_else(|| hardened(y + 1));
                chunk.set(x, y + 1, z, support);
            }
            sliding = false;
            last_safe = y;
        }
        if open(block) {
            if let Some(rock) = raw_above {
                let there = TerrainBlock::Rock(rock, RockForm::Hardened);
                chunk.set(x, y + 1, z, there);
            }
            raw_above = None;
        } else {
            raw_above = match block {
                TerrainBlock::Rock(rock, RockForm::Raw) => Some(rock),
                _ => None,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluid::Fluid;

    const RAW: TerrainBlock = TerrainBlock::Rock(Rock::Granite, RockForm::Raw);
    const HARD: TerrainBlock = TerrainBlock::Rock(Rock::Granite, RockForm::Hardened);
    /// What the rock layers give: not granite, so it shows where a support was put in.
    const SUPPORT: TerrainBlock = TerrainBlock::Rock(Rock::Basalt, RockForm::Hardened);
    const AIR: TerrainBlock = TerrainBlock::Air;
    const DIRT: TerrainBlock = TerrainBlock::DIRT;

    /// A column of these blocks from the bottom of the world up, air over them, eroded.
    fn eroded<const N: usize>(column: [TerrainBlock; N]) -> [TerrainBlock; N] {
        let mut chunk = TerrainChunk::new();
        for (y, &block) in column.iter().enumerate() {
            chunk.set(5, y, 9, block);
        }
        chunk.set_height(5, 9, N as i32 - 1 + MIN_Y);
        erode(&mut chunk, &|_, _, _| Rock::Basalt, &|_, _| {
            Some(TerrainBlock::Air)
        });
        std::array::from_fn(|y| chunk.get(5, y, 9))
    }

    #[test]
    fn ground_on_rock_is_left_alone() {
        let column = [RAW, RAW, DIRT, DIRT, TerrainBlock::GRASS];
        assert_eq!(eroded(column), column);
    }

    #[test]
    fn thick_ground_over_a_cave_gets_a_hardened_floor() {
        assert_eq!(
            eroded([RAW, AIR, DIRT, DIRT, TerrainBlock::GRASS]),
            [RAW, AIR, SUPPORT, DIRT, TerrainBlock::GRASS]
        );
    }

    #[test]
    fn a_single_loose_block_over_a_cave_goes_if_its_bare_and_is_held_if_not() {
        assert_eq!(eroded([RAW, AIR, DIRT]), [RAW, AIR, AIR]);
        assert_eq!(
            eroded([RAW, AIR, DIRT, TerrainBlock::Snow]),
            [RAW, AIR, SUPPORT, TerrainBlock::Snow]
        );
        // Under water it isn't bare.
        let water = TerrainBlock::Water(Fluid::Salt);
        assert_eq!(eroded([RAW, AIR, DIRT, water]), [RAW, AIR, SUPPORT, water]);
    }

    #[test]
    fn raw_rock_over_a_cave_is_hardened_and_its_floor_isnt() {
        assert_eq!(
            eroded([RAW, AIR, RAW, RAW, AIR, AIR, RAW, DIRT]),
            [RAW, AIR, HARD, RAW, AIR, AIR, HARD, DIRT]
        );
    }

    #[test]
    fn only_loose_ground_slides() {
        use crate::soil::Soil;
        let soil = |kind| TerrainBlock::Soil(kind, Soil::Entisol);
        let rock = |form| TerrainBlock::Rock(Rock::Chalk, form);
        for block in [
            TerrainBlock::GRASS,
            TerrainBlock::MUD,
            soil(SoilBlock::RootedDirt),
            soil(SoilBlock::ClayGrass),
            rock(RockForm::Gravel),
            rock(RockForm::MossyCobble),
            TerrainBlock::PinkSand,
        ] {
            assert!(can_landslide(block), "{block:?}");
        }
        for block in [
            AIR,
            RAW,
            HARD,
            soil(SoilBlock::MuddyRoots),
            TerrainBlock::PinkSandstone,
            TerrainBlock::Peat,
            TerrainBlock::Snow,
            TerrainBlock::Ice,
        ] {
            assert!(!can_landslide(block), "{block:?}");
        }
    }
}
