//! What lies on TFC's tidal flats: sea stacks (`SeaStacksFeature`) and tide pools
//! (`TidePoolFeature`), from its `surface_decoration/tidal_flats` list. And the guano of its
//! guano islands and atolls (`extra_island_guano_patch`, `atoll_guano_patch`).
//!
//! **Sea stacks** ([`Flats::sea_stacks`]) are pillars of rock standing in the shallows, where
//! the rock is basalt, limestone, marble or rhyolite: a blob of rock a few blocks up that
//! thins towards its top, on a foot that widens towards the sea floor.
//!
//! **Tide pools** ([`Flats::tide_pools`]) are hollows one block deep in level ground by the
//! high tide line, a patchwork of cobble and salt water, with shells and sea urchins here
//! and there in the water and sometimes a rim of bare rock.
//!
//! Both look at what's already there, their own blocks included, so a chunk's are worked out
//! against [`Flats`]: the terrain, and what's been put on it so far.
//!
//! Departures from TFC: they see the terrain, not the plants and shells placed before them
//! (a pool leaves a block alone if something's lying on it when the chunk is finished); and
//! past the chunk's edge they see only the terrain's shape.
//!
//! Must not depend on the engine: it only produces [`Placements`].

use std::collections::{HashMap, HashSet};

use crate::{
    biome::Biome,
    direction::Direction,
    features::{Condition, Ground, Placement, Placements, Step, worldgen_replaceable},
    fill::{SEA_LEVEL_Y, TerrainBlock},
    fluid::Fluid,
    placement::{Context, FeatureClimate, Modifier, feature_rng, place, walk},
    plants::Groundcover,
    rng::Rng,
    rock::{Rock, RockForm},
    veins::Metaballs2D,
    volcanic_features::{NearCentre, Spot, Volcanoes},
    volcano::CentredKind,
};

/// Whether a biome has TFC's sea stacks and tide pools: only the tidal flats.
///
/// * `biome`: The biome.
pub fn has_tidal_flats(biome: Biome) -> bool {
    biome == Biome::TidalFlats
}

/// Whether a biome has the extra guano of TFC's guano islands.
///
/// * `biome`: The biome.
pub fn has_island_guano(biome: Biome) -> bool {
    biome == Biome::GuanoIsland
}

/// Whether a biome has atolls, and so their corals ([`crate::coral::place_atoll_reefs`]) and
/// guano ([`place_atoll_guano`]).
///
/// * `biome`: The biome.
pub fn has_atolls(biome: Biome) -> bool {
    matches!(biome, Biome::OceanAtolls | Biome::DeepOceanAtolls)
}

/// The rocks that make sea stacks (TFC's `sea_stack_rocks` tag).
pub const SEA_STACK_ROCKS: [Rock; 4] =
    [Rock::Basalt, Rock::Limestone, Rock::Marble, Rock::Rhyolite];

/// Where sea stacks are tried: one chunk in 120, six tries round a random column. Each takes
/// the height of its own column.
const SEA_STACKS: [Modifier; 3] = [
    Modifier::Rarity(120),
    Modifier::InSquare,
    Modifier::RandomPatch {
        tries: 6,
        xz_spread: 8,
        y_spread: 2,
    },
];

/// TFC's two tide pool features, by name: one chunk in this many, and how many pools then.
const TIDE_POOLS: [(&str, u32, u32); 2] = [("tide_pool", 5, 10), ("big_tide_pool", 15, 40)];

/// What lives in a tide pool (TFC's `tide_pool_blocks` tag).
const TIDE_POOL_LIFE: [Groundcover; 4] = [
    Groundcover::Clam,
    Groundcover::Mollusk,
    Groundcover::Mussel,
    Groundcover::SeaUrchin,
];

/// The heights a tide pool can be at, inclusive: those round the tide line.
const TIDE_POOL_HEIGHTS: std::ops::RangeInclusive<i32> = 62..=67;

const SALT_WATER: TerrainBlock = TerrainBlock::Water(Fluid::Salt);

/// A random whole number from `min` to `max`, both included (Minecraft's `Mth.nextInt`).
fn between(rng: &mut Rng, min: i32, max: i32) -> i32 {
    min + rng.below((max - min + 1) as u32) as i32
}

/// The flats round a chunk, with what's been put on them so far.
pub struct Flats<'a, G: Ground> {
    ctx: &'a Context<'a, G>,
    seed: u64,
    /// The blocks put in, as they stand now.
    placed: HashMap<[i32; 3], TerrainBlock>,
}

impl<'a, G: Ground> Flats<'a, G> {
    /// The flats as the terrain leaves them.
    ///
    /// * `ctx`: The chunk and what's around it.
    /// * `seed`: The world seed.
    pub fn new(ctx: &'a Context<'a, G>, seed: u64) -> Self {
        Flats {
            ctx,
            seed,
            placed: HashMap::new(),
        }
    }

    /// The block at a position now.
    fn block(&self, pos: [i32; 3]) -> TerrainBlock {
        match self.placed.get(&pos) {
            Some(&block) => block,
            None => self.ctx.block(pos),
        }
    }

    /// Puts a block in, and lists it.
    fn set(
        &mut self,
        out: &mut Placements,
        pos: [i32; 3],
        block: TerrainBlock,
        condition: Condition,
    ) {
        self.placed.insert(pos, block);
        let placement = Placement {
            pos,
            block,
            condition,
        };
        out.push(Step::SurfaceDecoration, placement);
    }

    // ---- sea stacks ----

    /// The chunk's sea stacks (TFC's `sea_stacks_patch`), as [`Condition::Open`] placements.
    ///
    /// * `out`: Where they go.
    pub fn sea_stacks(&mut self, out: &mut Placements) {
        let (chunk_x, chunk_z) = self.ctx.chunk;
        let rng = &mut feature_rng(self.seed, "sea_stacks_patch", chunk_x, chunk_z);
        let ctx = self.ctx;
        place(&SEA_STACKS, ctx, rng, &mut |[x, _, z], rng| {
            self.sea_stack(out, [x, ctx.ground.height(x, z) + 1, z], rng);
        });
    }

    /// One sea stack (TFC's `SeaStacksFeature.place`): a pillar 5 to 15 tall and 3 to 6
    /// across its foot, starting 2 to 6 above the sea floor, and under it a foot half as wide
    /// that spreads as it goes down.
    ///
    /// * `out`: Where it goes.
    /// * `pos`: The first block above the sea floor, which must be water.
    /// * `rng`: Random numbers.
    fn sea_stack(&mut self, out: &mut Placements, [x, y, z]: [i32; 3], rng: &mut Rng) {
        if self.ctx.ground.fluid(x, y, z).is_none() || y > SEA_LEVEL_Y {
            return;
        }
        let rock = self.ctx.ground.surface_rock(x, z);
        if !SEA_STACK_ROCKS.contains(&rock) {
            return;
        }
        let up = between(rng, 2, 6);
        let radius = between(rng, 3, 6);
        let height = between(rng, 5, 15);
        let layers = (0..height).rev();
        self.stack(out, [x, y + up, z], rock, radius, height, layers, rng);
        self.stack(out, [x, y + up - 1, z], rock, radius / 2, up, -up..=0, rng);
    }

    /// One half of a sea stack (TFC's `placeStack`), layer by layer. Each layer is a blob
    /// whose size goes by its height, joined with the columns of every layer before it, so
    /// nothing is left hanging.
    ///
    /// * `origin`: Its middle, at layer 0.
    /// * `radius`, `height`: Its size: layer `y` is `radius * |height - y| / height` across.
    /// * `layers`: Its layers, in the order they're laid.
    #[allow(clippy::too_many_arguments)]
    fn stack(
        &mut self,
        out: &mut Placements,
        [x0, y0, z0]: [i32; 3],
        rock: Rock,
        radius: i32,
        height: i32,
        layers: impl Iterator<Item = i32>,
        rng: &mut Rng,
    ) {
        let block = TerrainBlock::Rock(rock, RockForm::Hardened);
        let mut columns: HashSet<[i32; 2]> = HashSet::new();
        'layers: for y in layers {
            let size = (radius as f32 * (height - y).abs() as f32 / height as f32) as i32;
            let blob = Metaballs2D::new(&mut Rng::new(rng.next_u64()), size);
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    let known = columns.contains(&[dx, dz]);
                    if !known && !blob.contains(dx as f64, dz as f64) {
                        continue;
                    }
                    let pos = [x0 + dx, y0 + y, z0 + dz];
                    let there = self.block(pos);
                    if !(there.is_water() || worldgen_replaceable(there)) {
                        continue;
                    }
                    self.set(out, pos, block, Condition::Open);
                    columns.insert([dx, dz]);
                    // The thin ones are ragged: TFC gives up on the rest of the layer.
                    if size == 1 && rng.next_f64() < 0.4 {
                        continue 'layers;
                    }
                }
            }
        }
    }

    // ---- tide pools ----

    /// The chunk's tide pools (TFC's `tide_pool` and `big_tide_pool`), as
    /// [`Condition::TidePool`] placements.
    ///
    /// * `out`: Where they go.
    pub fn tide_pools(&mut self, out: &mut Placements) {
        let (chunk_x, chunk_z) = self.ctx.chunk;
        let ctx = self.ctx;
        for (name, rarity, count) in TIDE_POOLS {
            let rng = &mut feature_rng(self.seed, name, chunk_x, chunk_z);
            let modifiers = [
                Modifier::Rarity(rarity),
                Modifier::Count(count),
                Modifier::InSquare,
            ];
            place(&modifiers, ctx, rng, &mut |[x, _, z], rng| {
                self.tide_pool(out, [x, ctx.ground.height(x, z) + 1, z], rng);
            });
        }
    }

    /// One tide pool (TFC's `TidePoolFeature.place`): the blocks of one layer, nearest first,
    /// up to 3 to 7 away, each turned to cobble or salt water if it can be ([`Self::clear`]).
    ///
    /// Nine in ten pools are shifted by up to 2 blocks each way; if that's on both axes, the
    /// blocks they'd have been in are bare rock instead, which leaves a rim on one side.
    ///
    /// The layer is the one just above the ground where it starts, so it's dug into ground a
    /// block higher than that.
    ///
    /// * `out`: Where it goes.
    /// * `origin`: The first block above the ground.
    /// * `rng`: Random numbers.
    fn tide_pool(&mut self, out: &mut Placements, origin: [i32; 3], rng: &mut Rng) {
        if !TIDE_POOL_HEIGHTS.contains(&origin[1]) {
            return;
        }
        let shifted = rng.next_f64() < 0.9;
        let mut shift = || if shifted { between(rng, 0, 2) } else { 0 };
        let (shift_x, shift_z) = (shift(), shift());
        let rim = shift_x != 0 && shift_z != 0;
        let (size_x, size_z) = (between(rng, 3, 7), between(rng, 3, 7));
        let rock = self.ctx.ground.surface_rock(origin[0], origin[2]);
        let cobble = TerrainBlock::Rock(rock, RockForm::Cobble);
        let raw = TerrainBlock::Rock(rock, RockForm::Raw);

        for [dx, dz] in nearest_first(size_x, size_z) {
            if dx.abs() + dz.abs() > size_x.max(size_z) {
                break;
            }
            let pos = [origin[0] + dx, origin[1], origin[2] + dz];
            if !self.clear(pos, cobble) {
                continue;
            }
            if rim {
                self.set(out, pos, raw, Condition::TidePool);
                let above = Direction::Up.step(pos);
                if rng.next_f64() < 0.01 && self.block(above) == TerrainBlock::Air {
                    let guano = TerrainBlock::Groundcover(Groundcover::Guano);
                    self.set(out, above, guano, Condition::ForestGroundcover);
                }
            }
            let pos = [pos[0] + shift_x, pos[1], pos[2] + shift_z];
            if self.clear(pos, cobble) {
                let block = if !rng.next_bool() {
                    cobble
                } else if rng.next_f64() < 0.15 {
                    let life = TIDE_POOL_LIFE[rng.below(TIDE_POOL_LIFE.len() as u32) as usize];
                    TerrainBlock::Groundcover(life)
                } else {
                    SALT_WATER
                };
                self.set(out, pos, block, Condition::TidePool);
            }
        }
    }

    /// Whether a pool can take a block (TFC's `isClear`): it isn't water or the pool's cobble
    /// already, there's air over it, and none under or beside it, so the pool doesn't leak.
    ///
    /// * `pos`: The block.
    /// * `cobble`: The pool's cobble.
    fn clear(&self, pos: [i32; 3], cobble: TerrainBlock) -> bool {
        let there = self.block(pos);
        // A shell or an urchin in the pool holds salt water, which counts.
        if there == cobble || there.is_water() || matches!(there, TerrainBlock::Groundcover(_)) {
            return false;
        }
        Direction::ALL.into_iter().all(|side| {
            let air = self.block(side.step(pos)) == TerrainBlock::Air;
            air == (side == Direction::Up)
        })
    }
}

/// The offsets of a flat rectangle round the middle, nearest (by steps along the axes)
/// first: Minecraft's `BlockPos.withinManhattan` with no height.
///
/// * `size_x`, `size_z`: How far it reaches each way.
fn nearest_first(size_x: i32, size_z: i32) -> impl Iterator<Item = [i32; 2]> {
    (0..=size_x + size_z).flat_map(move |steps| {
        let reach = size_x.min(steps);
        (-reach..=reach).flat_map(move |dx| {
            let dz = steps - dx.abs();
            let fits = dz <= size_z;
            let first = fits.then_some([dx, dz]);
            // Then the same on the other side, if it isn't the same block.
            first
                .into_iter()
                .chain((fits && dz != 0).then_some([dx, -dz]))
        })
    })
}

// ---- guano ----

/// Where TFC's `extra_island_guano_patch` is tried: ten patches a chunk, in any rain and up
/// to 15 °C, each of 15 tries on the surface.
const ISLAND_GUANO: [Modifier; 6] = [
    Modifier::Count(10),
    Modifier::InSquare,
    Modifier::Climate(FeatureClimate {
        temperature: (-30.0, 15.0),
        groundwater: (0.0, 500.0),
        rain_variance: (f32::NEG_INFINITY, f32::INFINITY),
        rain_variance_absolute: false,
        forest: (0, 4),
        forest_types: &[],
        elevation: (i32::MIN, i32::MAX),
        fuzzy: false,
        ignore_rivers: false,
    }),
    Modifier::RandomPatch {
        tries: 15,
        xz_spread: 3,
        y_spread: 1,
    },
    Modifier::Heightmap,
    Modifier::Replaceable,
];

/// How far above the high tide line island guano lies, in whole blocks.
const ISLAND_GUANO_ABOVE_TIDE: std::ops::RangeInclusive<i32> = 1..=32;

/// A chunk's extra guano on a guano island (TFC's `guano_islands` list), on bare rock, as
/// [`Condition::OnStone`] placements. (The shore's ordinary guano is in [`crate::coast`].)
///
/// * `out`: Where it goes.
/// * `ctx`: The chunk and what's around it.
/// * `seed`: The world seed.
pub fn place_island_guano<G: Ground>(out: &mut Placements, ctx: &Context<G>, seed: u64) {
    let (chunk_x, chunk_z) = ctx.chunk;
    let rng = &mut feature_rng(seed, "extra_island_guano_patch", chunk_x, chunk_z);
    place(&ISLAND_GUANO, ctx, rng, &mut |pos, _| {
        let above_tide = (pos[1] as f64 - ctx.ground.tide(pos[0], pos[2])) as i32;
        if ISLAND_GUANO_ABOVE_TIDE.contains(&above_tide) {
            out.push(Step::LargeFeatures, guano(pos, Condition::OnStone));
        }
    });
}

/// Where on an atoll its guano lies: the inner side of the ring.
const ATOLL_GUANO_RING: NearCentre = NearCentre {
    kind: CentredKind::Atolls,
    variant: None,
    hash: (0.0, 1.0),
    spot: Spot::Ring(0.5, 0.8),
};

/// A chunk's guano on an atoll (TFC's `atoll_guano_patch`): one chunk in three, a patch of 30
/// tries on whatever ground stands out of the water.
///
/// * `out`: Where it goes.
/// * `ctx`: The chunk and what's around it.
/// * `volcanoes`: The atolls' noise, and the biomes.
/// * `seed`: The world seed.
pub fn place_atoll_guano<G: Ground>(
    out: &mut Placements,
    ctx: &Context<G>,
    volcanoes: &Volcanoes,
    seed: u64,
) {
    let (chunk_x, chunk_z) = ctx.chunk;
    let rng = &mut feature_rng(seed, "atoll_guano_patch", chunk_x, chunk_z);
    let start = [Modifier::Rarity(3), Modifier::InSquare];
    let patch = [
        Modifier::RandomPatch {
            tries: 30,
            xz_spread: 6,
            y_spread: 1,
        },
        Modifier::Heightmap,
        Modifier::Replaceable,
    ];
    place(&start, ctx, rng, &mut |pos, rng| {
        if ATOLL_GUANO_RING.find(volcanoes, pos[0], pos[2]).is_some() {
            walk(&patch, ctx, pos, rng, &mut |pos, _| {
                let guano = guano(pos, Condition::ForestGroundcover);
                out.push(Step::LargeFeatures, guano);
            });
        }
    });
}

/// Guano at a position.
fn guano(pos: [i32; 3], condition: Condition) -> Placement {
    Placement {
        pos,
        block: TerrainBlock::Groundcover(Groundcover::Guano),
        condition,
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

    /// Flat ground at `floor`, with pits one deep wherever x and z are both multiples of 8,
    /// salt water up to the sea, the tide line at sea level.
    struct Flat {
        floor: i32,
        rock: Rock,
    }

    impl Ground for Flat {
        fn height(&self, x: i32, z: i32) -> i32 {
            self.floor - i32::from(x % 8 == 0 && z % 8 == 0)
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
            self.rock
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            SEA_LEVEL_Y as f64
        }
    }

    /// What `run` places on some flat ground, at a temperature, with a world seed.
    fn placed(
        ground: &Flat,
        temperature: f32,
        seed: u64,
        run: impl Fn(&mut Placements, &Context<Flat>, u64),
    ) -> Placements {
        let climate = ChunkClimate::uniform(ColumnClimate {
            temperature,
            ..ColumnClimate::MILD
        });
        let ctx = Context {
            ground,
            proto: &TerrainChunk::new(),
            chunk: (0, 0),
            climate: &climate,
            forest: ForestType::Grassland,
        };
        let mut out = Placements::new(0, 0);
        run(&mut out, &ctx, seed);
        out
    }

    /// The sea stacks of 2000 seeds on a floor of this rock.
    fn stacks(floor: i32, rock: Rock) -> Vec<Vec<Placement>> {
        (0..2000)
            .map(|seed| {
                placed(&Flat { floor, rock }, 10.0, seed, |out, ctx, seed| {
                    Flats::new(ctx, seed).sea_stacks(out)
                })
                .step(Step::SurfaceDecoration)
                .to_vec()
            })
            .filter(|p| !p.is_empty())
            .collect()
    }

    #[test]
    fn sea_stacks_stand_in_the_sea_and_reach_out_of_it() {
        let stacks = stacks(59, Rock::Limestone);
        assert!((5..40).contains(&stacks.len()), "{}", stacks.len());
        let hardened = TerrainBlock::Rock(Rock::Limestone, RockForm::Hardened);
        for stack in &stacks {
            assert!(stack.iter().all(|p| p.block == hardened && p.pos[1] >= 59));
            assert!(stack.iter().any(|p| p.pos[1] > SEA_LEVEL_Y));
        }
        let on_the_floor = |s: &&Vec<Placement>| s.iter().any(|p| p.pos[1] <= 60);
        assert!(stacks.iter().filter(on_the_floor).count() * 10 > stacks.len() * 8);
    }

    #[test]
    fn sea_stacks_need_water_and_the_right_rock() {
        assert!(stacks(70, Rock::Limestone).is_empty());
        assert!(stacks(59, Rock::Granite).is_empty());
    }

    /// The tide pools of 200 seeds on ground at `floor`.
    fn pools(floor: i32) -> Vec<Placements> {
        let rock = Rock::Basalt;
        (0..200)
            .map(|seed| {
                placed(&Flat { floor, rock }, 10.0, seed, |out, ctx, seed| {
                    Flats::new(ctx, seed).tide_pools(out)
                })
            })
            .collect()
    }

    #[test]
    fn tide_pools_are_dug_into_level_ground_and_never_leak() {
        let mut blocks: HashMap<TerrainBlock, usize> = HashMap::new();
        for pool in pools(64) {
            let now: HashMap<_, _> = pool
                .step(Step::SurfaceDecoration)
                .iter()
                .map(|p| (p.pos, p.block))
                .collect();
            for (&pos, &block) in &now {
                *blocks.entry(block).or_default() += 1;
                let guano = block == TerrainBlock::Groundcover(Groundcover::Guano);
                assert_eq!(pos[1], if guano { 65 } else { 64 });
                if block == SALT_WATER {
                    for side in Direction::HORIZONTAL {
                        let [x, y, z] = side.step(pos);
                        let pit = x % 8 == 0 && z % 8 == 0;
                        assert!(!pit || now.contains_key(&[x, y, z]), "leaks at {pos:?}");
                    }
                }
            }
        }
        let count = |b| blocks.get(&b).copied().unwrap_or(0);
        let rock = |form| count(TerrainBlock::Rock(Rock::Basalt, form));
        assert!(count(SALT_WATER) > 100, "{blocks:?}");
        assert!(rock(RockForm::Cobble) > 100 && rock(RockForm::Raw) > 100);
        for life in TIDE_POOL_LIFE {
            assert!(count(TerrainBlock::Groundcover(life)) > 0, "{life:?}");
        }
    }

    #[test]
    fn tide_pools_are_only_by_the_tide_line() {
        for floor in [55, 80] {
            let pools = pools(floor);
            assert!(pools.iter().all(Placements::is_empty), "at {floor}");
        }
    }

    #[test]
    fn nearest_first_covers_the_rectangle_once_in_order() {
        let offsets: Vec<_> = nearest_first(3, 5).collect();
        let once: HashSet<_> = offsets.iter().copied().collect();
        assert_eq!((offsets.len(), once.len()), (7 * 11, 7 * 11));
        assert_eq!(offsets[..3], [[0, 0], [-1, 0], [0, 1]]);
        assert!(offsets.is_sorted_by_key(|[dx, dz]| dx.abs() + dz.abs()));
    }

    #[test]
    fn island_guano_lies_above_the_tide_where_its_not_hot() {
        let rock = Rock::Basalt;
        let guano = |floor, temperature| {
            let ground = Flat { floor, rock };
            let placed = placed(&ground, temperature, 1, place_island_guano);
            placed.step(Step::LargeFeatures).len()
        };
        assert!(guano(70, 5.0) > 100);
        assert_eq!(guano(70, 20.0), 0, "too hot");
        assert_eq!(guano(50, 5.0), 0, "under the sea");
        assert_eq!(guano(110, 5.0), 0, "too high");
    }
}
