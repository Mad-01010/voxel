//! Hot springs: shallow pools of spring water in a bowl of hardened rock, with fissures running
//! down from them, and gems in the rock round those; dry ones, where the water's gone; and the
//! same of lava, in the deep ocean's trenches (TFC's `HotSpringFeature`, in its `large_features`
//! after the volcanoes' features).
//!
//! The pool is one block deep, over every column in a blob 28 blocks across whose neighbours are
//! all solid or filled already, so it follows the ground down a slope in steps and never leaks:
//! the columns that would are its rim, of hardened rock. One in twelve of those is left open.
//! Under it all is a bowl of hardened rock, 8 to 10 deep in the middle.
//!
//! In a trench everything is under water. Lava that touches water turns to magma or rock, so
//! there the pool is a patch of those, of one igneous rock at random (TFC looks the rock up by
//! the wrong name, finds nothing and takes any. Kept).
//!
//! Departures from TFC: the terrain is all that's seen when the spring is worked out, so trees
//! don't shape it, but nothing goes in under a tree's trunk ([`Condition::Pool`]); and caves past
//! the chunk's edge aren't known, where the bowl doesn't stop at them but skips them
//! ([`Condition::Filled`]).
//!
//! No spring shows on the bed of a lake: once everything is in, a pool cell with fresh water
//! over it becomes fresh water (`features::drown_pools`), where TFC leaves the two overlapping.
//!
//! Must not depend on the engine.

use crate::{
    biome::Biome,
    direction::Direction,
    features::{Condition, Ground, Placement, Placements, Step},
    fill::{SEA_LEVEL_Y, TerrainBlock},
    fluid::Fluid,
    ore::Mineral,
    placement::{Context, Modifier, feature_rng, place},
    rng::Rng,
    rock::{Rock, RockForm},
    veins::Metaballs2D,
    volcanic_features::{Changed, Fissure, Gems, place_fissure},
};
use std::collections::HashSet;

/// What a hot spring is full of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pool {
    /// Spring water.
    Water,
    /// Nothing: it has dried up.
    Dry,
    /// Lava, under the sea.
    Lava,
}

/// One kind of hot spring (a configured feature of TFC's).
#[derive(Clone, Copy, Debug, PartialEq)]
struct HotSpring {
    pool: Pool,
    /// The gem round its fissures, if any.
    gem: Option<Mineral>,
}

const fn spring(pool: Pool, gem: Option<Mineral>) -> HotSpring {
    HotSpring { pool, gem }
}

const SAPPHIRE: Option<Mineral> = Some(Mineral::Sapphire);
const EMERALD: Option<Mineral> = Some(Mineral::Emerald);

/// TFC's `random_active_hot_spring`: one of these at random.
const ACTIVE: [HotSpring; 16] = [
    spring(Pool::Dry, SAPPHIRE),
    spring(Pool::Dry, EMERALD),
    spring(Pool::Dry, None),
    spring(Pool::Dry, None),
    spring(Pool::Water, SAPPHIRE),
    spring(Pool::Water, SAPPHIRE),
    spring(Pool::Water, SAPPHIRE),
    spring(Pool::Water, EMERALD),
    spring(Pool::Water, EMERALD),
    spring(Pool::Water, EMERALD),
    spring(Pool::Water, None),
    spring(Pool::Water, None),
    spring(Pool::Water, None),
    spring(Pool::Water, None),
    spring(Pool::Water, None),
    spring(Pool::Water, None),
];

/// TFC's `random_empty_hot_spring`.
const EMPTY: [HotSpring; 4] = [
    spring(Pool::Dry, SAPPHIRE),
    spring(Pool::Dry, EMERALD),
    spring(Pool::Dry, None),
    spring(Pool::Dry, None),
];

/// TFC's `lava_hot_spring`.
const LAVA: [HotSpring; 1] = [spring(Pool::Lava, None)];

/// Whether a biome has hot springs that are mostly full.
///
/// * `biome`: The biome.
pub fn has_active_hot_springs(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        Canyons | DormantShieldVolcano | OldMountains | VolcanicMountains
    )
}

/// Whether a biome has only dry hot springs.
///
/// * `biome`: The biome.
pub fn has_empty_hot_springs(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        ExtinctShieldVolcano | Highlands | LowCanyons | Plateau | PlateauWide | RockyPlateau
    )
}

/// Whether a biome has springs of lava.
///
/// * `biome`: The biome.
pub fn has_lava_hot_springs(biome: Biome) -> bool {
    biome == Biome::DeepOceanTrench
}

/// A chunk's hot springs, as [`Step::LargeFeatures`] placements.
///
/// * `out`: Where the placements go.
/// * `ctx`: The chunk and what's around it.
/// * `nearby`: Whether any biome in or next to the chunk passes a test.
/// * `rock_at`: The rock layers' rock at a block (TFC y).
/// * `seed`: The world seed.
pub fn place_hot_springs<G: Ground>(
    out: &mut Placements,
    ctx: &Context<G>,
    nearby: &dyn Fn(fn(Biome) -> bool) -> bool,
    rock_at: &dyn Fn([i32; 3]) -> Rock,
    seed: u64,
) {
    let (chunk_x, chunk_z) = ctx.chunk;
    let mut run = |name, modifiers: &[Modifier], kinds: &[HotSpring]| {
        let rng = &mut feature_rng(seed, name, chunk_x, chunk_z);
        place(modifiers, ctx, rng, &mut |[x, _, z], rng| {
            let kind = kinds[rng.below(kinds.len() as u32) as usize];
            // The trenches' are only on ground under 40 (`max_elevation`).
            if kind.pool != Pool::Lava || ctx.ground.height(x, z) < 40 {
                place_hot_spring(out, ctx, kind, [x, z], rock_at([x, 0, z]), rng);
            }
        });
    };
    if nearby(has_active_hot_springs) {
        let modifiers = [Modifier::Rarity(50), Modifier::InSquare];
        run("random_active_hot_spring", &modifiers, &ACTIVE);
    }
    if nearby(has_empty_hot_springs) {
        let modifiers = [Modifier::Rarity(70), Modifier::InSquare];
        run("random_empty_hot_spring", &modifiers, &EMPTY);
    }
    if nearby(has_lava_hot_springs) {
        let modifiers = [Modifier::Rarity(20), Modifier::InSquare];
        run("lava_hot_spring", &modifiers, &LAVA);
    }
}

/// One hot spring (TFC's `HotSpringFeature.place`).
///
/// * `centre`: The column it's round.
/// * `rock`: What its bowl is made of.
fn place_hot_spring<G: Ground>(
    out: &mut Placements,
    ctx: &Context<G>,
    kind: HotSpring,
    [cx, cz]: [i32; 2],
    rock: Rock,
    rng: &mut Rng,
) {
    let under_water = kind.pool == Pool::Lava;
    let radius: i32 = if under_water { 10 } else { 14 };
    let blob = Metaballs2D::new(&mut Rng::new(rng.next_u64()), radius);
    let hardened = TerrainBlock::Rock(rock, RockForm::Hardened);
    let gravel = TerrainBlock::Rock(rock, RockForm::Gravel);
    let magma = Rock::IGNEOUS[rng.below(Rock::IGNEOUS.len() as u32) as usize];
    let fluid = match kind.pool {
        Pool::Water => TerrainBlock::Water(Fluid::Spring),
        Pool::Dry => TerrainBlock::Air,
        Pool::Lava => TerrainBlock::Lava,
    };
    let mut put = |pos, block, condition| {
        let placement = Placement {
            pos,
            block,
            condition,
        };
        out.push(Step::LargeFeatures, placement);
    };

    // The cells filled, and those left open in the rim.
    let mut filled = HashSet::new();
    let mut opened = HashSet::new();
    let mut starts = Vec::new();
    let mut touched_water = false;
    for (x, z) in (-radius..=radius).flat_map(|x| (-radius..=radius).map(move |z| (x, z))) {
        let (bx, bz) = (cx + x, cz + z);
        let y = ctx.ground.height(bx, bz);
        if !under_water && y <= SEA_LEVEL_Y || !blob.contains(x.into(), z.into()) {
            continue;
        }
        let at = [bx, y, bz];
        let wet = |[x, y, z]: [i32; 3]| ctx.ground.water(x, y, z);
        let empty = |pos: [i32; 3], filled: &HashSet<_>, opened: &HashSet<_>| {
            if filled.contains(&pos) {
                return false;
            }
            opened.contains(&pos)
                || match ctx.block(pos) {
                    TerrainBlock::Air => true,
                    TerrainBlock::Water(_) => under_water,
                    _ => false,
                }
        };
        touched_water |= wet(Direction::Up.step(at));
        let mut edge = false;
        for side in Direction::HORIZONTAL {
            let beside = side.step(at);
            touched_water |= wet(beside);
            if empty(beside, &filled, &opened) {
                edge = true;
                break;
            }
        }
        // Deepest in the middle.
        let off = 2.0 * (x * x + z * z) as f32 / (radius * radius) as f32;
        let factor = 1.0 - 0.7 * off.clamp(0.0, 1.0);
        let depth = ((8 + rng.below(3)) as f32 * factor) as i32;
        let first = if edge {
            if rng.below(12) == 0 {
                // A hole in the rim, and nothing under it: the bowl stops at once.
                put(at, TerrainBlock::Air, Condition::Pool);
                opened.insert(at);
                continue;
            }
            0
        } else {
            starts.push(at);
            let block = if touched_water && under_water {
                let form = if rng.below(3) == 0 {
                    RockForm::Magma
                } else {
                    RockForm::Hardened
                };
                TerrainBlock::Rock(magma, form)
            } else {
                fluid
            };
            put(at, block, Condition::Pool);
            filled.insert(at);
            put([bx, y - 1, bz], gravel, Condition::Filled);
            2
        };
        for down in first..=depth {
            let pos = [bx, y - down, bz];
            if empty(pos, &filled, &opened) {
                break;
            }
            let condition = if down == 0 {
                Condition::Pool
            } else {
                Condition::Filled
            };
            put(pos, hardened, condition);
        }
    }
    if starts.is_empty() {
        return;
    }

    let most = rng.below(starts.len().min(7) as u32);
    let count = 1 + rng.below(1 + most) as usize;
    let fissure = Fissure {
        pieces: (10, 22),
        bottom: 16,
        wander: 12,
        inside: fluid,
        wall: hardened,
        gems: kind.gem.map(|mineral| Gems {
            mineral,
            tries: if kind.pool == Pool::Dry { 2 } else { 5 },
            radius: 5,
        }),
    };
    // Some of the pool's columns, each once (TFC's `uniqueRandomSample`).
    let last = starts.len() - count;
    for i in (last..starts.len()).rev() {
        starts.swap(i, rng.below(i as u32 + 1) as usize);
    }
    // A dry pool's cells are open, and stop a fissure like a cave; so does another dry fissure.
    let dry = kind.pool == Pool::Dry;
    let mut changed: Changed = filled.into_iter().map(|pos| (pos, dry)).collect();
    changed.extend(opened.into_iter().map(|pos| (pos, true)));
    for &start in &starts[last..] {
        place_fissure(
            out,
            ctx.ground,
            &mut changed,
            start,
            [cx, cz],
            &fissure,
            rng,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fill::TerrainChunk,
        surface::{ChunkClimate, ColumnClimate},
        trees::forest::ForestType,
    };
    use std::collections::HashMap;

    /// Ground with a step in it, down to the east, under the sea or over it.
    struct Step8 {
        top: i32,
    }

    impl Ground for Step8 {
        fn height(&self, x: i32, _: i32) -> i32 {
            self.top - i32::from(x > 8)
        }
        fn solid(&self, x: i32, y: i32, z: i32) -> bool {
            y <= self.height(x, z)
        }
        fn fluid(&self, x: i32, y: i32, z: i32) -> Option<Fluid> {
            (y > self.height(x, z) && y < SEA_LEVEL_Y).then_some(Fluid::Salt)
        }
        fn block(&self, _: i32, _: i32, _: i32) -> Option<TerrainBlock> {
            None
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Chalk
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            SEA_LEVEL_Y as f64
        }
    }

    /// What a spring leaves on that ground: the last block put in each cell.
    fn spring_on(top: i32, kind: HotSpring, seed: u64) -> HashMap<[i32; 3], TerrainBlock> {
        let climate = ChunkClimate::uniform(ColumnClimate::MILD);
        let ctx = Context {
            ground: &Step8 { top },
            proto: &TerrainChunk::new(),
            chunk: (0, 0),
            climate: &climate,
            forest: ForestType::Grassland,
        };
        let mut out = Placements::new(0, 0);
        let rng = &mut Rng::new(seed);
        place_hot_spring(&mut out, &ctx, kind, [8, 8], Rock::Gneiss, rng);
        let placed = out.step(Step::LargeFeatures);
        placed.iter().map(|p| (p.pos, p.block)).collect()
    }

    const WATER: TerrainBlock = TerrainBlock::Water(Fluid::Spring);
    const ROCK: TerrainBlock = TerrainBlock::Rock(Rock::Gneiss, RockForm::Hardened);

    #[test]
    fn a_pool_follows_the_ground_and_has_a_rim_round_it() {
        let mut open = 0;
        for seed in 0..40 {
            let blocks = spring_on(90, spring(Pool::Water, None), seed);
            let pool = |pos: &[i32; 3]| pos[1] == 90 - i32::from(pos[0] > 8);
            let water = blocks.iter().filter(|&(p, &b)| pool(p) && b == WATER);
            for (&pos, _) in water.clone() {
                for side in Direction::HORIZONTAL {
                    let beside = side.step(pos);
                    let solid = beside[1] <= 90 - i32::from(beside[0] > 8);
                    assert!(solid, "over the step at {beside:?}");
                    open += usize::from(blocks.get(&beside) == Some(&TerrainBlock::Air));
                }
            }
            assert!(water.count() > 8, "seed {seed}");
            assert!(blocks.iter().any(|(p, &b)| pool(p) && b == ROCK), "a rim");
            let low = blocks.keys().map(|p| p[1]).min().unwrap();
            assert!((10..60).contains(&low), "fissures down to {low}");
        }
        assert!(open > 0, "some let the water out");
    }

    #[test]
    fn springs_on_land_stay_off_low_ground() {
        assert!(spring_on(60, spring(Pool::Water, None), 1).is_empty());
    }

    #[test]
    fn lava_under_the_sea_is_all_magma_and_rock() {
        let blocks = spring_on(20, spring(Pool::Lava, None), 3);
        let pool: Vec<_> = blocks.iter().filter(|(p, _)| p[1] == 20).collect();
        // Only its fissures, further down, have lava.
        let of = |form| {
            let is = |b: &TerrainBlock| matches!(b, TerrainBlock::Rock(_, f) if *f == form);
            pool.iter().filter(|(_, b)| is(b)).count()
        };
        assert!(of(RockForm::Magma) > 3);
        assert!(of(RockForm::Hardened) > of(RockForm::Magma));
        assert!(pool.iter().all(|&(_, &b)| b != TerrainBlock::Lava));
    }
}
