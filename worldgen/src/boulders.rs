//! Boulders: big blobs of rock, cobble or mossy cobble lying on the ground, and patches
//! of small ones (TFC's `boulders` features: `raw_boulder`, `cobble_boulder`,
//! `mossy_boulder` and their `_small_patch`es, from `BouldersFeature` and
//! `BabyBoulderFeature`), in the biomes that list them.
//!
//! A boulder is made of the rock at the surface where it lands, so it matches the
//! ground around it. Big boulders are placed in TFC's `large_features` step, before the
//! trees, and overwrite whatever is in their way, water included, as TFC's `setBlock`
//! does.
//!
//! Both kinds need to know the ground around a column, and that column can be in the
//! next chunk over, whose blocks don't exist yet: they ask a [`Ground`].
//!
//! Depends on the chunk types and placements only, not on the generator.

use crate::{
    biome::Biome,
    features::{Condition, Ground, Placement, Placements, Step},
    fill::TerrainBlock,
    rng::Rng,
    rock::{Rock, RockForm},
    veins::Metaballs3D,
};

/// Whether a biome has boulders (TFC's biomes whose `large_features` list includes
/// `#tfc:feature/boulders`).
///
/// * `biome`: The biome.
pub fn has_boulders(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        Canyons
            | Drumlins
            | GlaciatedShieldVolcano
            | Highlands
            | IceSheetEdge
            | IceSheet
            | IceSheetTuyasEdge
            | IceSheetTuyas
            | InvertedPatternedGround
            | KnobAndKettle
            | LowCanyons
            | PatternedGround
            | Plateau
            | PlateauLake
            | PlateauWide
            | RockyPlateau
            | RollingHills
            | StoneCircles
            | Tuyas
    )
}

/// What a boulder is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoulderKind {
    /// Raw rock (TFC's `raw_boulder`).
    Raw,
    /// Raw rock and cobble, half and half (`cobble_boulder`).
    Cobble,
    /// Cobble and mossy cobble, half and half (`mossy_boulder`).
    Mossy,
}

impl BoulderKind {
    /// Every kind, in TFC's feature order.
    pub const ALL: [BoulderKind; 3] = [BoulderKind::Raw, BoulderKind::Cobble, BoulderKind::Mossy];

    /// The forms a boulder of this kind is made of, each block picked at random from
    /// them (TFC's `BoulderConfig` states for every rock).
    pub fn forms(self) -> &'static [RockForm] {
        match self {
            BoulderKind::Raw => &[RockForm::Raw],
            BoulderKind::Cobble => &[RockForm::Raw, RockForm::Cobble],
            BoulderKind::Mossy => &[RockForm::Cobble, RockForm::MossyCobble],
        }
    }
}

/// One chance in this many, per chunk and kind, of a big boulder (TFC's placed features'
/// `rarity_filter`).
pub const BOULDER_RARITY: u32 = 22;
/// One chance in this many, per chunk and kind, of a patch of small boulders.
pub const SMALL_PATCH_RARITY: u32 = 36;
/// How much of the 5x5 around a big boulder must be solid for it to go there (TFC's
/// `flat_enough` `flatness`): more than this share.
const BOULDER_FLATNESS: f32 = 0.4;
/// The same for a small boulder.
const SMALL_FLATNESS: f32 = 0.2;
/// How many small boulders a patch tries (TFC's `random_patch` `tries`).
const PATCH_TRIES: u32 = 6;
/// How far a patch's small boulders can be from its centre, along x and z.
const PATCH_SPREAD: u32 = 5;

/// The 6 directions in Minecraft's `Direction.values()` order: down, up, north, south,
/// west, east.
const DIRECTIONS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
/// The 4 horizontal directions in Minecraft's `Direction.Plane.HORIZONTAL` order: north,
/// east, south, west.
const HORIZONTAL: [[i32; 3]; 4] = [[0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0]];

/// One chunk's boulders, if a biome around it has them, as [`Step::LargeFeatures`]
/// placements that always go ahead.
///
/// In TFC's order, each from its own random numbers (TFC seeds every feature
/// separately): a big boulder of each kind, then a patch of small ones of each kind.
/// Each is one chance in [`BOULDER_RARITY`] or [`SMALL_PATCH_RARITY`]; see
/// [`place_boulder`] and [`place_small_patch`].
///
/// * `out`: Where they go.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `seed`: The world seed.
/// * `nearby`: Whether any biome in the chunk or the 8 around it has boulders (TFC runs a
///   chunk's features for every biome near it).
///
/// Returns how many boulders it tried to place, big and small.
pub fn place_boulders(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    seed: u64,
    nearby: bool,
) -> usize {
    if !nearby {
        return 0;
    }
    let mut placed = 0;
    let rng = |feature: u64| {
        Rng::from_parts(&[
            seed,
            BOULDERS_SALT,
            feature,
            chunk_x as u32 as u64,
            chunk_z as u32 as u64,
        ])
    };
    for (i, kind) in BoulderKind::ALL.into_iter().enumerate() {
        let mut rng = rng(i as u64);
        placed += place_boulder(out, ground, (chunk_x, chunk_z), kind, &mut rng) as usize;
    }
    for (i, kind) in BoulderKind::ALL.into_iter().enumerate() {
        let mut rng = rng(3 + i as u64);
        placed += place_small_patch(out, ground, (chunk_x, chunk_z), kind, &mut rng);
    }
    placed
}

/// Salt for the boulders' random numbers.
const BOULDERS_SALT: u64 = 0x626f_756c_6465_7273; // "boulders"

/// Maybe one big boulder (TFC's `raw_boulder` and the like).
///
/// 1. One chance in [`BOULDER_RARITY`]; then a random column in the chunk
///    (`in_square`), and the first free block above its ground (`OCEAN_FLOOR_WG`).
/// 2. Sinks it into the ground until the 5x5 around it is flat enough ([`flat_enough`]),
///    or gives up.
/// 3. `size = 6 + below(4)`; a blob [`Metaballs3D::with`]`(fork, 6, 8, -0.12 * size,
///    0.3 * size, 0.3 * size)`, from a fork of the random numbers (two `u64`s), so
///    some of its balls carve dents into it.
/// 4. Every block within `size` of the middle that's inside the blob, x then y then z,
///    gets one of the kind's forms of the column's surface rock, picked at random.
///
/// * `out`: Where it goes.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `kind`: What it's made of.
/// * `rng`: Its random numbers.
///
/// Returns whether it placed one.
pub fn place_boulder(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    kind: BoulderKind,
    rng: &mut Rng,
) -> bool {
    if !rng.one_in(BOULDER_RARITY) {
        return false;
    }
    let x = 16 * chunk_x + rng.below(16) as i32;
    let z = 16 * chunk_z + rng.below(16) as i32;
    let Some(y) = flat_enough(ground, [x, ground.height(x, z) + 1, z], BOULDER_FLATNESS) else {
        return false;
    };
    let rock = ground.surface_rock(x, z);
    let size = 6 + rng.below(4) as i32;
    let mut fork = Rng::from_parts(&[rng.next_u64(), rng.next_u64()]);
    let s = size as f64;
    let blob = Metaballs3D::with(&mut fork, 6, 8, -0.12 * s, 0.3 * s, 0.3 * s);
    for dx in -size..=size {
        for dy in -size..=size {
            for dz in -size..=size {
                if blob.inside(dx as f64, dy as f64, dz as f64) {
                    let block = pick(kind, rock, rng);
                    set(out, [x + dx, y + dy, z + dz], block);
                }
            }
        }
    }
    true
}

/// Maybe a patch of small boulders (TFC's `raw_boulder_small_patch` and the like: a
/// `random_patch` of `raw_boulder_small`).
///
/// 1. One chance in [`SMALL_PATCH_RARITY`]; then a random column in the chunk.
/// 2. [`PATCH_TRIES`] tries, each at an offset `below(6) - below(6)` along x, then
///    `below(2) - below(2)` along y (unused: the ground decides), then the same as x
///    along z. So up to 5 blocks away, maybe in the next chunk.
/// 3. For each: the first free block above that column's ground, sunk until the 5x5
///    around it is a little flat ([`flat_enough`]); then a small boulder there
///    ([`small_boulder`]) of that column's surface rock.
///
/// * `out`: Where they go.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `kind`: What they're made of.
/// * `rng`: Their random numbers.
///
/// Returns how many it placed.
pub fn place_small_patch(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    kind: BoulderKind,
    rng: &mut Rng,
) -> usize {
    if !rng.one_in(SMALL_PATCH_RARITY) {
        return 0;
    }
    let x = 16 * chunk_x + rng.below(16) as i32;
    let z = 16 * chunk_z + rng.below(16) as i32;
    let mut placed = 0;
    for _ in 0..PATCH_TRIES {
        let mut spread = |reach: u32| rng.below(reach + 1) as i32 - rng.below(reach + 1) as i32;
        let dx = spread(PATCH_SPREAD);
        let _dy = spread(1); // the height map decides y
        let dz = spread(PATCH_SPREAD);
        let (tx, tz) = (x + dx, z + dz);
        let surface = [tx, ground.height(tx, tz) + 1, tz];
        if let Some(y) = flat_enough(ground, surface, SMALL_FLATNESS) {
            let rock = ground.surface_rock(tx, tz);
            small_boulder(out, [tx, y, tz], kind, rock, rng);
            placed += 1;
        }
    }
    placed
}

/// One small boulder at `pos` (TFC's `BabyBoulderFeature`), one of three shapes:
///
/// - Half the time (`next_f64() < 0.5`), a lump: the block at `pos`, then each of its 6
///   neighbours (in [`DIRECTIONS`] order) with an 80% chance.
/// - Otherwise, half the time again, a short pillar: `4 + below(3)` blocks up from 2
///   below `pos`, then a pillar 2 shorter beside it, on a random side
///   ([`HORIZONTAL`]`[below(4)]`).
/// - Otherwise, the block at `pos` and the one below it.
///
/// Each block's form is picked as it's placed ([`pick`]), so the random numbers
/// interleave as TFC's do.
///
/// * `out`: Where it goes.
/// * `pos`: Where, in blocks (TFC y).
/// * `kind`: What it's made of.
/// * `rock`: Its rock.
/// * `rng`: Random numbers.
pub fn small_boulder(
    out: &mut Placements,
    [x, y, z]: [i32; 3],
    kind: BoulderKind,
    rock: Rock,
    rng: &mut Rng,
) {
    if rng.next_f64() < 0.5 {
        let block = pick(kind, rock, rng);
        set(out, [x, y, z], block);
        for [dx, dy, dz] in DIRECTIONS {
            if rng.next_f64() < 0.8 {
                let block = pick(kind, rock, rng);
                set(out, [x + dx, y + dy, z + dz], block);
            }
        }
    } else if rng.next_f64() < 0.5 {
        let base = y - 2;
        let height = 4 + rng.below(3) as i32;
        for i in 0..height {
            let block = pick(kind, rock, rng);
            set(out, [x, base + i, z], block);
        }
        let [dx, _, dz] = HORIZONTAL[rng.below(4) as usize];
        for i in 0..height - 2 {
            let block = pick(kind, rock, rng);
            set(out, [x + dx, base + i, z + dz], block);
        }
    } else {
        let block = pick(kind, rock, rng);
        set(out, [x, y, z], block);
        let block = pick(kind, rock, rng);
        set(out, [x, y - 1, z], block);
    }
}

/// Where a feature can go, near `pos` (TFC's `flat_enough` with its default radius 2 and
/// depth 4): `pos` itself if more than `flatness` of the 25 blocks in the 5x5 square
/// around it are solid ([`Ground::solid`]), else 1, 2 or 3 blocks lower if that square
/// is, else nowhere.
///
/// * `ground`: The ground.
/// * `pos`: Where it would go: the first free block above a column's ground.
/// * `flatness`: The share of the square that must be solid.
///
/// Returns the y it goes at, or `None`.
pub fn flat_enough(ground: &impl Ground, [x, y, z]: [i32; 3], flatness: f32) -> Option<i32> {
    (0..4).map(|depth| y - depth).find(|&y| {
        let solid = (-2..=2)
            .flat_map(|dx| (-2..=2).map(move |dz| (dx, dz)))
            .filter(|&(dx, dz)| ground.solid(x + dx, y, z + dz))
            .count();
        solid as f32 / 25.0 > flatness
    })
}

/// One of a kind's forms of a rock: the only one, or one of its two at random
/// (`below(2)`, as TFC's `nextInt(states.size())`).
fn pick(kind: BoulderKind, rock: Rock, rng: &mut Rng) -> TerrainBlock {
    let forms = kind.forms();
    let form = if forms.len() == 1 {
        forms[0]
    } else {
        forms[rng.below(forms.len() as u32) as usize]
    };
    TerrainBlock::Rock(rock, form)
}

/// Adds a boulder block, placed whatever is there (TFC's `setBlock`).
fn set(out: &mut Placements, pos: [i32; 3], block: TerrainBlock) {
    out.push(
        Step::LargeFeatures,
        Placement {
            pos,
            block,
            condition: Condition::Always,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::apply;
    use crate::fill::{MIN_Y, TerrainChunk};
    use crate::fluid::Fluid;

    /// Flat ground: solid up to `height` everywhere, granite at the surface.
    struct Flat {
        height: i32,
    }

    impl Ground for Flat {
        fn height(&self, _: i32, _: i32) -> i32 {
            self.height
        }
        fn solid(&self, _: i32, y: i32, _: i32) -> bool {
            y <= self.height
        }
        fn fluid(&self, _: i32, _: i32, _: i32) -> Option<crate::fluid::Fluid> {
            None
        }
        fn block(&self, _: i32, _: i32, _: i32) -> Option<TerrainBlock> {
            None
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Granite
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            crate::fill::SEA_LEVEL_Y as f64
        }
    }

    /// Flat ground with a 1-wide wall along z = 0, `wall` blocks tall: the ground
    /// beside it isn't flat at the wall's top.
    struct Walled {
        height: i32,
        wall: i32,
    }

    impl Ground for Walled {
        fn height(&self, _: i32, z: i32) -> i32 {
            if z == 0 {
                self.height + self.wall
            } else {
                self.height
            }
        }
        fn solid(&self, x: i32, y: i32, z: i32) -> bool {
            y <= self.height(x, z)
        }
        fn fluid(&self, _: i32, _: i32, _: i32) -> Option<crate::fluid::Fluid> {
            None
        }
        fn block(&self, _: i32, _: i32, _: i32) -> Option<TerrainBlock> {
            None
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Basalt
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            crate::fill::SEA_LEVEL_Y as f64
        }
    }

    fn blocks(placements: &Placements) -> Vec<Placement> {
        placements.step(Step::LargeFeatures).to_vec()
    }

    #[test]
    fn boulder_biomes_are_the_ones_tfc_lists() {
        assert!(has_boulders(Biome::RollingHills));
        assert!(has_boulders(Biome::IceSheet));
        assert!(!has_boulders(Biome::Plains));
        assert!(!has_boulders(Biome::Ocean));
    }

    #[test]
    fn no_boulders_without_a_boulder_biome_nearby() {
        let mut out = Placements::new(0, 0);
        for seed in 0..200 {
            assert_eq!(
                place_boulders(&mut out, &Flat { height: 63 }, (0, 0), seed, false),
                0
            );
        }
        assert!(out.is_empty());
    }

    #[test]
    fn about_one_chunk_in_22_gets_a_big_boulder_of_each_kind() {
        let mut hits = 0;
        for seed in 0..4400 {
            let mut out = Placements::new(0, 0);
            let mut rng = Rng::new(seed);
            hits += place_boulder(
                &mut out,
                &Flat { height: 63 },
                (0, 0),
                BoulderKind::Raw,
                &mut rng,
            ) as u32;
        }
        assert!((150..250).contains(&hits), "{hits} in 4400");
    }

    #[test]
    fn a_big_boulder_is_a_blob_of_the_surface_rock_sitting_on_the_ground() {
        // TFC's blobs vary a lot: the median is about 95 blocks, but weak balls make the
        // odd speck (or nothing), and now and then one floats clear of the ground.
        let (mut seen, mut blobs, mut grounded) = (0, 0, 0);
        for seed in 0..2000 {
            let mut out = Placements::new(2, 3);
            let mut rng = Rng::new(seed);
            if !place_boulder(
                &mut out,
                &Flat { height: 63 },
                (2, 3),
                BoulderKind::Raw,
                &mut rng,
            ) {
                continue;
            }
            seen += 1;
            let placed = blocks(&out);
            blobs += (placed.len() > 20) as usize;
            let (min_y, max_y) = placed.iter().fold((i32::MAX, i32::MIN), |(lo, hi), p| {
                (lo.min(p.pos[1]), hi.max(p.pos[1]))
            });
            grounded += (min_y <= 63 && max_y >= 64) as usize;
            for p in &placed {
                assert_eq!(p.block, TerrainBlock::Rock(Rock::Granite, RockForm::Raw));
                assert_eq!(p.condition, Condition::Always);
                // Within size (at most 9) of a column in chunk (2, 3).
                assert!((32 - 9..48 + 9).contains(&p.pos[0]), "{:?}", p.pos);
                assert!((48 - 9..64 + 9).contains(&p.pos[2]), "{:?}", p.pos);
            }
        }
        assert!(seen > 50);
        assert!(
            blobs * 10 >= seen * 8,
            "{blobs} of {seen} are more than 20 blocks"
        );
        assert!(
            grounded * 10 >= seen * 9,
            "{grounded} of {seen} straddle the surface"
        );
    }

    #[test]
    fn cobble_and_mossy_boulders_mix_their_two_forms() {
        for (kind, forms) in [
            (BoulderKind::Cobble, [RockForm::Raw, RockForm::Cobble]),
            (
                BoulderKind::Mossy,
                [RockForm::Cobble, RockForm::MossyCobble],
            ),
        ] {
            let mut counts = [0; 2];
            for seed in 0..500 {
                let mut out = Placements::new(0, 0);
                place_boulder(
                    &mut out,
                    &Flat { height: 63 },
                    (0, 0),
                    kind,
                    &mut Rng::new(seed),
                );
                for p in blocks(&out) {
                    let TerrainBlock::Rock(Rock::Granite, form) = p.block else {
                        panic!("{:?}", p.block);
                    };
                    let i = forms
                        .iter()
                        .position(|&f| f == form)
                        .expect("one of its forms");
                    counts[i] += 1;
                }
            }
            let share = counts[0] as f32 / (counts[0] + counts[1]) as f32;
            assert!((0.45..0.55).contains(&share), "{kind:?}: {counts:?}");
        }
    }

    #[test]
    fn on_flat_ground_a_feature_sinks_one_block_into_it() {
        // TFC counts the solid blocks level with the feature: at the first free block
        // above flat ground that's none, so it sinks 1, where they all are.
        assert_eq!(flat_enough(&Flat { height: 63 }, [5, 64, 5], 0.4), Some(63));
    }

    #[test]
    fn a_feature_sinks_until_the_ground_around_it_is_flat_enough() {
        // Beside a wall 5 tall, the 5x5 at y 64 is only the wall's row: 5 of 25 (0.2).
        // Not more than 0.2, so it sinks to 63, where the whole square is solid.
        let ground = Walled {
            height: 63,
            wall: 5,
        };
        assert_eq!(flat_enough(&ground, [0, 64, 1], 0.2), Some(63));
        // Hanging in the air 10 above the ground, it never gets there.
        assert_eq!(flat_enough(&Flat { height: 53 }, [0, 64, 0], 0.2), None);
    }

    #[test]
    fn a_wall_top_is_too_narrow_for_a_big_boulder() {
        // On top of the wall (z = 0), the square holds just the wall: 5 of 25 at every
        // depth until the ground, which is 5 below: out of reach.
        let ground = Walled {
            height: 63,
            wall: 5,
        };
        assert_eq!(flat_enough(&ground, [0, 69, 0], 0.4), None);
    }

    #[test]
    fn small_boulders_are_lumps_pillars_or_pairs() {
        let mut sizes = std::collections::HashSet::new();
        for seed in 0..300 {
            let mut out = Placements::new(0, 0);
            small_boulder(
                &mut out,
                [8, 64, 8],
                BoulderKind::Raw,
                Rock::Granite,
                &mut Rng::new(seed),
            );
            let placed = blocks(&out);
            sizes.insert(placed.len());
            for p in &placed {
                let [x, y, z] = p.pos;
                assert!((x - 8).abs() <= 1 && (z - 8).abs() <= 1, "{:?}", p.pos);
                assert!((62..=69).contains(&y), "{:?}", p.pos);
            }
        }
        // A pair is 2; a lump 1 to 7; pillars 4+2, 5+3 or 6+4.
        assert!(
            sizes.contains(&2) && sizes.contains(&6) && sizes.contains(&10),
            "{sizes:?}"
        );
        assert!(sizes.iter().all(|&n| (1..=10).contains(&n)), "{sizes:?}");
    }

    #[test]
    fn a_small_patch_spreads_up_to_6_blocks_from_a_column_in_its_chunk() {
        let mut patches = 0;
        for seed in 0..2000 {
            let mut out = Placements::new(0, 0);
            let placed = place_small_patch(
                &mut out,
                &Flat { height: 63 },
                (0, 0),
                BoulderKind::Raw,
                &mut Rng::new(seed),
            );
            if placed == 0 {
                continue;
            }
            patches += 1;
            assert_eq!(placed, PATCH_TRIES as usize, "flat ground takes every one");
            for p in blocks(&out) {
                // Centre in 0..16, then up to 5 away, then a block's own neighbours.
                assert!(
                    (-6..22).contains(&p.pos[0]) && (-6..22).contains(&p.pos[2]),
                    "{:?}",
                    p.pos
                );
            }
        }
        assert!((30..90).contains(&patches), "{patches} in 2000");
    }

    #[test]
    fn boulders_overwrite_whatever_is_in_the_way() {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(
                    x,
                    (64 - MIN_Y) as usize,
                    z,
                    TerrainBlock::Water(Fluid::Fresh),
                );
            }
        }
        let mut out = Placements::new(0, 0);
        small_boulder(
            &mut out,
            [8, 64, 8],
            BoulderKind::Mossy,
            Rock::Basalt,
            &mut Rng::new(1),
        );
        apply(&mut chunk, 0, 0, &[&out]);
        assert!(matches!(
            chunk.get(8, (64 - MIN_Y) as usize, 8),
            TerrainBlock::Rock(Rock::Basalt, RockForm::Cobble | RockForm::MossyCobble)
        ));
    }

    #[test]
    fn boulders_come_out_the_same_for_the_same_seed_and_chunk() {
        let make = |chunk| {
            let mut out = Placements::new(0, 0);
            for seed in 0..50 {
                place_boulders(&mut out, &Flat { height: 63 }, chunk, seed, true);
            }
            out
        };
        assert_eq!(make((4, -7)), make((4, -7)));
        assert_ne!(make((4, -7)), make((5, -7)));
    }
}
