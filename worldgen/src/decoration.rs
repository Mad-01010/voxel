//! Cave decoration: TFC's underground features, after the veins. Stalactites and
//! stalagmites of the local rock, big spikes and pillars, and thin spikes of calcite and
//! ice hanging from ceilings.
//!
//! In TFC's order:
//!
//! 1. **Cave columns** (`CaveColumnFeature`): rare thick pillars from floor to ceiling,
//!    their width wavering with height.
//! 2. **Cave spikes** (`CaveSpikesFeature`): small stalactites and stalagmites, 2 to 4
//!    blocks long, on one in five carved blocks that touch a ceiling or floor of raw
//!    rock. Made of [`RockForm::Spike`] blocks of that rock: base, middle, tip.
//! 3. **Large cave spikes** (`LargeCaveSpikesFeature`): rare cones of raw rock, up to
//!    16 tall, ringed with small spikes.
//! 4. **Calcite** and **mega calcite** (`ThinSpikeFeature`): clusters of thin white
//!    spikes hanging from ceilings, mostly deep down.
//! 5. **Icicles** (the same feature): hanging from ceilings and overhangs, only where
//!    it's at most -4 °C on average.
//!
//! Columns and spikes start from the [`CarvingMask`], so they only grow inside caves.
//! Thin spikes start anywhere and look for a ceiling to hang from, so icicles also hang
//! under overhangs outside.
//!
//! Left out: TFC's springs (no flowing water yet), loose rocks on cave floors (they come
//! with loose rocks on the surface), and guano. TFC uses its "hardened" rock for spike
//! walls and columns, which is plain raw rock here.
//!
//! **Chunk borders.** In TFC a feature can spill a few blocks into the chunks next to it,
//! because Minecraft generates features with the neighbouring chunks loaded. Here each
//! chunk is generated alone, so features stay inside their own chunk: columns and large
//! spikes don't start within 2 blocks of an edge (their widest reach), and a thin spike
//! that would land outside the chunk is skipped like any other failed try.

use crate::{
    caves::{CarvingMask, carvable},
    fill::{MIN_Y, TerrainBlock, TerrainChunk, WORLD_HEIGHT},
    rng::Rng,
    rock::{Rock, RockForm, SpikePart},
};

/// A thin spike block: a cluster of thin posts, or the pointed end of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThinSpike {
    Pillar,
    Tip,
}

// ---- random number helpers (Minecraft's) ----

fn next_f32(rng: &mut Rng) -> f32 {
    rng.next_f64() as f32
}

/// Uniform from `min` up to `max` (Minecraft's `Mth.nextFloat`).
fn between(rng: &mut Rng, min: f32, max: f32) -> f32 {
    min + next_f32(rng) * (max - min)
}

/// A height from `min` to `max`, much more likely near `min` (Minecraft's
/// `BiasedToBottomHeight`): a random number below another random number.
fn biased_to_bottom(rng: &mut Rng, min: i32, max: i32) -> i32 {
    let range = rng.below((max - min) as u32) as i32;
    min + rng.below((range + 1) as u32) as i32
}

/// One in `chance` (Minecraft's `RarityFilter`).
fn one_in(rng: &mut Rng, chance: u32) -> bool {
    next_f32(rng) < 1.0 / chance as f32
}

// ---- the chunk, as features see it ----

/// A block position inside the chunk being decorated: local x and z, world y.
type Pos = (i32, i32, i32);

/// The chunk being decorated, read and written by local x, world y and local z. Reads
/// outside the chunk give `None` and writes there do nothing, so features can't spill
/// over the edge.
struct Decorating<'a> {
    chunk: &'a mut TerrainChunk,
    mask: &'a CarvingMask,
}

impl Decorating<'_> {
    /// The chunk-local indices of a position, if it's inside the chunk.
    fn local((x, y, z): Pos) -> Option<(usize, usize, usize)> {
        let ly = y - MIN_Y;
        ((0..16).contains(&x) && (0..16).contains(&z) && (0..WORLD_HEIGHT as i32).contains(&ly))
            .then(|| (x as usize, ly as usize, z as usize))
    }

    fn get(&self, pos: Pos) -> Option<TerrainBlock> {
        Self::local(pos).map(|(x, y, z)| self.chunk.get(x, y, z))
    }

    fn set(&mut self, pos: Pos, block: TerrainBlock) {
        if let Some((x, y, z)) = Self::local(pos) {
            self.chunk.set(x, y, z, block);
        }
    }

    /// Whether a position is cave air: carved, and still air (Minecraft's `CAVE_AIR`).
    fn is_cave_air(&self, pos: Pos) -> bool {
        Self::local(pos).is_some_and(|(x, y, z)| {
            self.mask.get(x, y, z) && self.chunk.get(x, y, z) == TerrainBlock::Air
        })
    }

    /// The rock of a raw rock block at `pos`, if that's what's there.
    fn raw_rock(&self, pos: Pos) -> Option<Rock> {
        match self.get(pos) {
            Some(TerrainBlock::Rock(rock, RockForm::Raw)) => Some(rock),
            _ => None,
        }
    }

    /// Puts `block` at `pos` if it's cave air (TFC's `replaceBlock`, which would also
    /// fill a spike with water, and `replaceBlockWithoutFluid`; there's no water in the
    /// caves yet, so they're the same here).
    fn replace_cave_air(&mut self, pos: Pos, block: TerrainBlock) {
        if self.is_cave_air(pos) {
            self.set(pos, block);
        }
    }
}

/// `pos` moved `n` blocks up (`n` negative for down).
fn up((x, y, z): Pos, n: i32) -> Pos {
    (x, y + n, z)
}

// ---- spikes ----

/// Which way a spike points from its wall: up from a floor (a stalagmite), or down from
/// a ceiling (a stalactite). As +1 or -1 blocks of y.
type Direction = i32;

/// Finds a wall for a spike at `pos` (the start of TFC's `CaveSpikesFeature.place`):
/// pick up or down at random; the spike's wall is the block the other way, which must be
/// raw rock. If it isn't, try the other direction. Returns the direction and the
/// wall's rock.
fn spike_wall(world: &Decorating, rng: &mut Rng, pos: Pos) -> Option<(Direction, Rock)> {
    let first = if rng.next_bool() { 1 } else { -1 };
    [first, -first].into_iter().find_map(|direction| {
        world
            .raw_rock(up(pos, -direction))
            .map(|rock| (direction, rock))
    })
}

/// A small spike of `rock` at `pos`, pointing `direction` (TFC's `placeSmallSpike`).
/// `size` (0 to 1) picks its length: under 0.2 a middle and a tip; under 0.7 base,
/// middle and tip; otherwise a block of raw rock, then base, middle and tip. Each block
/// only goes into cave air.
fn small_spike(world: &mut Decorating, pos: Pos, rock: Rock, direction: Direction, size: f32) {
    let spike = |part| TerrainBlock::Rock(rock, RockForm::Spike(part));
    let parts: &[TerrainBlock] = if size < 0.2 {
        &[spike(SpikePart::Middle), spike(SpikePart::Tip)]
    } else if size < 0.7 {
        &[
            spike(SpikePart::Base),
            spike(SpikePart::Middle),
            spike(SpikePart::Tip),
        ]
    } else {
        &[
            TerrainBlock::Rock(rock, RockForm::Raw),
            spike(SpikePart::Base),
            spike(SpikePart::Middle),
            spike(SpikePart::Tip),
        ]
    };
    for (i, &block) in parts.iter().enumerate() {
        world.replace_cave_air(up(pos, direction * i as i32), block);
    }
}

/// A large spike of `rock` at `pos`, pointing `direction` (TFC's
/// `LargeCaveSpikesFeature.place`).
///
/// A cone `6 + below(11)` tall and 2 wide at its base (TFC's `2 + nextInt(1)`, which is
/// always 2). Going along it from 3 blocks into the wall to its tip, the radius shrinks
/// as `2 * (1 - 1.5 * |y| / height)`. Each block of the cross-section, by its distance
/// from the axis in units of that radius (squared):
///
/// - under 0.7: raw rock;
/// - under 0.85, half the time: raw rock, if the block before it along the spike is;
/// - under 1, a third of the time and past the wall: a small spike, pointing the same
///   way.
///
/// Finally a full-size small spike on its tip.
fn large_spike(world: &mut Decorating, rng: &mut Rng, pos: Pos, rock: Rock, direction: Direction) {
    let raw = TerrainBlock::Rock(rock, RockForm::Raw);
    let height = 6 + rng.below(11) as i32;
    let radius = 2;
    let mut tip = 0;
    for y in -3..=height {
        let scaled = radius as f32 * (1.0 - 1.5 * y.abs() as f32 / height as f32);
        if scaled < 0.0 {
            continue;
        }
        let radius_squared = scaled * scaled;
        for x in -radius..=radius {
            for z in -radius..=radius {
                let at = (pos.0 + x, pos.1 + y * direction, pos.2 + z);
                let distance = (x * x + z * z) as f32 / radius_squared;
                if distance < 0.7 {
                    world.replace_cave_air(at, raw);
                    if x == 0 && z == 0 {
                        tip = y;
                    }
                } else if distance < 0.85 && rng.next_bool() {
                    if world.get(up(at, -direction)) == Some(raw) {
                        world.replace_cave_air(at, raw);
                    }
                } else if distance < 1.0 && rng.below(3) == 0 && y > 0 {
                    let size = next_f32(rng);
                    small_spike(world, at, rock, direction, size);
                }
            }
        }
    }
    small_spike(world, up(pos, direction * (tip - 1)), rock, direction, 1.0);
}

// ---- columns ----

/// A column rising from the floor at `pos` until it meets the ceiling (TFC's
/// `CaveColumnFeature`).
///
/// Needs raw rock under it. Its radius at each height is
/// `(amp * sin(period * y + offset) + 2) as i32`, so 1 or 2, wavering as it rises,
/// with `amp` 0.25 to 0.6, `offset` 1 to 5 and `period` 0.4 to 0.6 drawn once. Each
/// layer fills the disc `x² + z² < r²` with the raw rock at that height, whatever was
/// there. It stops once the block above its centre isn't cave air.
///
/// * `rock_at`: The rock layers' rock at a local position (x, world y, z).
fn column(
    world: &mut Decorating,
    rng: &mut Rng,
    pos: Pos,
    rock_at: &dyn Fn(i32, i32, i32) -> Rock,
) {
    let amp = between(rng, 0.25, 0.6);
    let offset = (1 + rng.below(5)) as f32;
    let period = between(rng, 0.4, 0.6);
    if world.raw_rock(up(pos, -1)).is_none() {
        return;
    }
    let (cx, mut y, cz) = pos;
    loop {
        let rock = TerrainBlock::Rock(rock_at(cx, y, cz), RockForm::Raw);
        let radius = (amp * (period * y as f32 + offset).sin() + 2.0) as i32;
        for x in -radius..=radius {
            for z in -radius..=radius {
                if x * x + z * z < radius * radius {
                    world.set((cx + x, y, cz + z), rock);
                }
            }
        }
        y += 1;
        if !world.is_cave_air((cx, y, cz)) {
            return;
        }
    }
}

// ---- thin spikes ----

/// The settings of a thin spike feature (TFC's `ThinSpikeConfig`, and its placement).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThinSpikes {
    /// What it's made of: `Calcite` or `Icicle`.
    pub block: fn(ThinSpike) -> TerrainBlock,
    /// How far from the start each try can land, along each axis.
    pub radius: u32,
    pub tries: u32,
    /// How long each spike is: `min + below(max - min)` blocks below its first.
    pub height: (u32, u32),
    /// Whether it can grow in water.
    pub underwater: bool,
}

impl ThinSpikes {
    /// Whether a spike block can go in this block (TFC's `isEmptyBlock`).
    fn empty(&self, block: TerrainBlock) -> bool {
        block == TerrainBlock::Air || (self.underwater && block == TerrainBlock::Water)
    }

    /// Whether a spike at `pos` would hang from something (TFC's
    /// `ThinSpikeBlock.canSurvive`): the block above is the same spike, or something
    /// solid.
    fn can_hang(&self, world: &Decorating, pos: Pos) -> bool {
        match world.get(up(pos, 1)) {
            Some(above) => {
                above == (self.block)(ThinSpike::Pillar) || (carvable(above) && !is_spike(above))
            }
            None => false,
        }
    }

    /// Puts a pillar block at `pos` if it's empty and can hang. Returns whether it did.
    fn place_block(&self, world: &mut Decorating, pos: Pos) -> bool {
        if world.get(pos).is_some_and(|b| self.empty(b)) && self.can_hang(world, pos) {
            world.set(pos, (self.block)(ThinSpike::Pillar));
            true
        } else {
            false
        }
    }

    /// The feature at `origin` (TFC's `ThinSpikeFeature.place`). For each try:
    ///
    /// 1. A position near `origin`: each axis moved by `below(radius) - below(radius)`.
    /// 2. Look up to 7 blocks for a ceiling: stop at the last empty block below the
    ///    first non-empty one.
    /// 3. Skip it if the block above is already this spike, or ice when the spike can't
    ///    be in water (TFC won't hang icicles straight off ice).
    /// 4. Place a pillar block there, then up to `height` more going down, stopping
    ///    early at the first that can't be placed. The lowest becomes the tip.
    fn place(&self, world: &mut Decorating, rng: &mut Rng, origin: Pos) {
        let r = self.radius;
        for _ in 0..self.tries {
            let mut nudge = || rng.below(r) as i32 - rng.below(r) as i32;
            let (dx, dy, dz) = (nudge(), nudge(), nudge());
            let mut pos = (origin.0 + dx, origin.1 + dy, origin.2 + dz);
            for _ in 0..7 {
                pos = up(pos, 1);
                if !world.get(pos).is_some_and(|b| self.empty(b)) {
                    pos = up(pos, -1);
                    break;
                }
            }
            if Decorating::local(pos).is_none() {
                continue;
            }
            let above = world.get(up(pos, 1));
            if above == Some((self.block)(ThinSpike::Pillar))
                || (!self.underwater && above == Some(TerrainBlock::Ice))
            {
                continue;
            }
            if !self.place_block(world, pos) {
                continue;
            }
            let (min, max) = self.height;
            let height = if min == max {
                min
            } else {
                min + rng.below(max - min)
            };
            for _ in 0..height {
                if !self.place_block(world, up(pos, -1)) {
                    break;
                }
                pos = up(pos, -1);
            }
            world.set(pos, (self.block)(ThinSpike::Tip));
        }
    }
}

/// Whether a block is any kind of spike, which nothing hangs from.
fn is_spike(block: TerrainBlock) -> bool {
    matches!(
        block,
        TerrainBlock::Calcite(_)
            | TerrainBlock::Icicle(_)
            | TerrainBlock::Rock(_, RockForm::Spike(_))
    )
}

/// TFC's `calcite`: 4 starts a chunk, from y = -56 to 60, mostly low.
pub const CALCITE: ThinSpikes = ThinSpikes {
    block: TerrainBlock::Calcite,
    radius: 5,
    tries: 20,
    height: (2, 5),
    underwater: true,
};
/// TFC's `mega_calcite`: one chunk in 20, from y = -56 to 30, mostly low.
pub const MEGA_CALCITE: ThinSpikes = ThinSpikes {
    block: TerrainBlock::Calcite,
    radius: 12,
    tries: 70,
    height: (3, 9),
    underwater: true,
};
/// TFC's `icicle`: 3 starts a chunk, from y = -32 to 100, mostly low, where the average
/// temperature is -4 °C or less.
pub const ICICLES: ThinSpikes = ThinSpikes {
    block: TerrainBlock::Icicle,
    radius: 10,
    tries: 50,
    height: (2, 5),
    underwater: false,
};

// ---- running them all ----

/// Every cave decoration, ready to decorate chunks.
pub struct Decorations {
    seed: u64,
}

impl Decorations {
    pub fn new(seed: u64) -> Self {
        Self { seed }
    }

    /// Each feature's random numbers for a chunk, seeded from the world seed, the
    /// feature and the chunk.
    fn rng(&self, feature: u64, chunk_x: i32, chunk_z: i32) -> Rng {
        Rng::from_parts(&[
            self.seed,
            0xdec0_0000 + feature,
            chunk_x as u32 as u64,
            chunk_z as u32 as u64,
        ])
    }

    /// Decorates the caves of chunk `(chunk_x, chunk_z)`, in TFC's order.
    ///
    /// * `chunk`: The chunk, carved and with its veins.
    /// * `mask`: Which blocks were carved.
    /// * `rock_at`: The rock layers' rock at a local position (x, world y, z).
    /// * `temperature`: The average temperature of a local column, in °C.
    pub fn place(
        &self,
        chunk: &mut TerrainChunk,
        mask: &CarvingMask,
        chunk_x: i32,
        chunk_z: i32,
        rock_at: &dyn Fn(i32, i32, i32) -> Rock,
        temperature: &dyn Fn(i32, i32) -> f32,
    ) {
        let mut world = Decorating { chunk, mask };
        // TFC's "25 above the bottom of the world".
        let low_cut = MIN_Y + 25;
        let away_from_edges = |(x, _, z): Pos| (2..14).contains(&x) && (2..14).contains(&z);
        let carved: Vec<Pos> = mask
            .iter()
            .map(|(x, y, z)| (x as i32, y as i32 + MIN_Y, z as i32))
            .collect();

        // Columns: one carved block in 667, high enough, away from the edges.
        let mut rng = self.rng(0, chunk_x, chunk_z);
        for &pos in &carved {
            if pos.1 >= low_cut && one_in(&mut rng, 667) && away_from_edges(pos) {
                column(&mut world, &mut rng, pos, rock_at);
            }
        }

        // Small spikes: one carved block in 5.
        let mut rng = self.rng(1, chunk_x, chunk_z);
        for &pos in &carved {
            if one_in(&mut rng, 5)
                && let Some((direction, rock)) = spike_wall(&world, &mut rng, pos)
            {
                let size = next_f32(&mut rng);
                small_spike(&mut world, pos, rock, direction, size);
            }
        }

        // Large spikes: one carved block in 167, high enough, away from the edges.
        let mut rng = self.rng(2, chunk_x, chunk_z);
        for &pos in &carved {
            if pos.1 >= low_cut
                && one_in(&mut rng, 167)
                && away_from_edges(pos)
                && let Some((direction, rock)) = spike_wall(&world, &mut rng, pos)
            {
                large_spike(&mut world, &mut rng, pos, rock, direction);
            }
        }

        // Calcite: 4 starts anywhere in the chunk, from y = -56 to 60.
        let mut rng = self.rng(3, chunk_x, chunk_z);
        for _ in 0..4 {
            let origin = (
                rng.below(16) as i32,
                biased_to_bottom(&mut rng, -56, 60),
                rng.below(16) as i32,
            );
            CALCITE.place(&mut world, &mut rng, origin);
        }

        // Mega calcite: one chunk in 20, from y = -56 to 30.
        let mut rng = self.rng(4, chunk_x, chunk_z);
        if one_in(&mut rng, 20) {
            let origin = (
                rng.below(16) as i32,
                biased_to_bottom(&mut rng, -56, 30),
                rng.below(16) as i32,
            );
            MEGA_CALCITE.place(&mut world, &mut rng, origin);
        }

        // Icicles: 3 starts, from y = -32 to 100, where it's cold enough.
        let mut rng = self.rng(5, chunk_x, chunk_z);
        for _ in 0..3 {
            let origin = (
                rng.below(16) as i32,
                biased_to_bottom(&mut rng, -32, 100),
                rng.below(16) as i32,
            );
            if temperature(origin.0, origin.2) <= -4.0 {
                ICICLES.place(&mut world, &mut rng, origin);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRANITE: TerrainBlock = TerrainBlock::Rock(Rock::Granite, RockForm::Raw);

    /// A chunk of granite with a carved room from y = 0 to 9 (inclusive) across it.
    fn cave_chunk() -> (TerrainChunk, CarvingMask) {
        let mut chunk = TerrainChunk::new();
        let mut mask = CarvingMask::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set_height(x, z, 100);
                for y in MIN_Y..=100 {
                    let ly = (y - MIN_Y) as usize;
                    if (0..10).contains(&y) {
                        mask.set(x, ly, z);
                    } else {
                        chunk.set(x, ly, z, GRANITE);
                    }
                }
            }
        }
        (chunk, mask)
    }

    fn at(chunk: &TerrainChunk, (x, y, z): Pos) -> TerrainBlock {
        chunk.get(x as usize, (y - MIN_Y) as usize, z as usize)
    }

    #[test]
    fn biased_heights_stay_in_range_and_lean_low() {
        let mut rng = Rng::new(1);
        let heights: Vec<i32> = (0..10_000)
            .map(|_| biased_to_bottom(&mut rng, -56, 60))
            .collect();
        assert!(heights.iter().all(|h| (-56..60).contains(h)));
        let low = heights.iter().filter(|&&h| h < 2).count();
        assert!(low > 6_500, "{low} of 10000 in the bottom half");
    }

    #[test]
    fn a_spike_needs_raw_rock_behind_it() {
        let (mut chunk, mask) = cave_chunk();
        let world = Decorating {
            chunk: &mut chunk,
            mask: &mask,
        };
        // On the floor, the wall is below: it can only point up.
        for seed in 0..20 {
            assert_eq!(
                spike_wall(&world, &mut Rng::new(seed), (5, 0, 5)),
                Some((1, Rock::Granite))
            );
            assert_eq!(
                spike_wall(&world, &mut Rng::new(seed), (5, 9, 5)),
                Some((-1, Rock::Granite))
            );
            assert_eq!(
                spike_wall(&world, &mut Rng::new(seed), (5, 4, 5)),
                None,
                "mid-air"
            );
        }
    }

    #[test]
    fn small_spikes_taper_away_from_their_wall() {
        let (mut chunk, mask) = cave_chunk();
        let mut world = Decorating {
            chunk: &mut chunk,
            mask: &mask,
        };
        small_spike(&mut world, (3, 9, 3), Rock::Granite, -1, 0.5);
        small_spike(&mut world, (8, 0, 8), Rock::Granite, 1, 0.9);
        small_spike(&mut world, (12, 0, 12), Rock::Granite, 1, 0.1);
        let spike = |part| TerrainBlock::Rock(Rock::Granite, RockForm::Spike(part));
        assert_eq!(at(&chunk, (3, 9, 3)), spike(SpikePart::Base));
        assert_eq!(at(&chunk, (3, 8, 3)), spike(SpikePart::Middle));
        assert_eq!(at(&chunk, (3, 7, 3)), spike(SpikePart::Tip));
        assert_eq!(at(&chunk, (3, 6, 3)), TerrainBlock::Air);
        assert_eq!(
            at(&chunk, (8, 0, 8)),
            GRANITE,
            "big ones start with a raw block"
        );
        assert_eq!(at(&chunk, (8, 3, 8)), spike(SpikePart::Tip));
        assert_eq!(
            at(&chunk, (12, 0, 12)),
            spike(SpikePart::Middle),
            "small ones skip the base"
        );
        assert_eq!(at(&chunk, (12, 1, 12)), spike(SpikePart::Tip));
    }

    #[test]
    fn spikes_only_grow_into_cave_air() {
        let (mut chunk, mut mask) = cave_chunk();
        // An uncarved pocket of air (open sky, say) isn't cave.
        chunk.set(5, (50 - MIN_Y) as usize, 5, TerrainBlock::Air);
        let mut world = Decorating {
            chunk: &mut chunk,
            mask: &mask,
        };
        small_spike(&mut world, (5, 50, 5), Rock::Granite, -1, 0.5);
        assert_eq!(at(&chunk, (5, 50, 5)), TerrainBlock::Air);
        mask.set(5, (50 - MIN_Y) as usize, 5);
        let mut world = Decorating {
            chunk: &mut chunk,
            mask: &mask,
        };
        small_spike(&mut world, (5, 50, 5), Rock::Granite, -1, 0.5);
        assert_eq!(
            at(&chunk, (5, 50, 5)),
            TerrainBlock::Rock(Rock::Granite, RockForm::Spike(SpikePart::Base))
        );
        assert_eq!(at(&chunk, (5, 49, 5)), GRANITE, "rock isn't replaced");
    }

    #[test]
    fn features_never_write_outside_the_chunk() {
        let (mut chunk, mask) = cave_chunk();
        let mut world = Decorating {
            chunk: &mut chunk,
            mask: &mask,
        };
        world.set((16, 5, 0), GRANITE);
        world.set((-1, 5, 0), GRANITE);
        assert_eq!(world.get((16, 5, 0)), None);
        assert!(!world.is_cave_air((0, 5, -1)));
    }

    #[test]
    fn a_large_spike_is_a_cone_with_a_tip() {
        let (mut chunk, mask) = cave_chunk();
        // A tall cave, so the cone fits.
        let mut mask = mask;
        for z in 0..16 {
            for x in 0..16 {
                for y in 10..30 {
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::Air);
                    mask.set(x, (y - MIN_Y) as usize, z);
                }
            }
        }
        let mut world = Decorating {
            chunk: &mut chunk,
            mask: &mask,
        };
        large_spike(&mut world, &mut Rng::new(4), (8, 0, 8), Rock::Granite, 1);
        let solid = |y| {
            (0..16)
                .flat_map(|x| (0..16).map(move |z| (x, z)))
                .filter(|&(x, z)| at(&chunk, (x, y, z)) != TerrainBlock::Air)
                .count()
        };
        assert!(solid(0) >= 5, "a wide base: {}", solid(0));
        assert!(
            solid(0) > solid(4),
            "narrowing: {} then {}",
            solid(0),
            solid(4)
        );
        assert_eq!(at(&chunk, (8, 0, 8)), GRANITE);
        let top = (0..30)
            .rev()
            .find(|&y| at(&chunk, (8, y, 8)) != TerrainBlock::Air)
            .unwrap();
        assert!(
            matches!(
                at(&chunk, (8, top, 8)),
                TerrainBlock::Rock(_, RockForm::Spike(SpikePart::Tip))
            ),
            "ends in a tip"
        );
    }

    #[test]
    fn a_column_reaches_the_ceiling() {
        let (mut chunk, mask) = cave_chunk();
        let mut world = Decorating {
            chunk: &mut chunk,
            mask: &mask,
        };
        column(&mut world, &mut Rng::new(2), (8, 0, 8), &|_, _, _| {
            Rock::Basalt
        });
        for y in 0..10 {
            assert_eq!(
                at(&chunk, (8, y, 8)),
                TerrainBlock::Rock(Rock::Basalt, RockForm::Raw),
                "y {y}"
            );
        }
        assert_eq!(at(&chunk, (8, 10, 8)), GRANITE, "stops at the ceiling");
        assert_eq!(
            at(&chunk, (8, 5, 11)),
            TerrainBlock::Air,
            "only 1 or 2 wide"
        );
    }

    #[test]
    fn a_column_needs_rock_under_it() {
        let (mut chunk, mask) = cave_chunk();
        let mut world = Decorating {
            chunk: &mut chunk,
            mask: &mask,
        };
        column(&mut world, &mut Rng::new(2), (8, 4, 8), &|_, _, _| {
            Rock::Basalt
        });
        assert_eq!(at(&chunk, (8, 4, 8)), TerrainBlock::Air, "mid-air: nothing");
    }

    #[test]
    fn thin_spikes_hang_from_ceilings_and_end_in_tips() {
        let (mut chunk, mask) = cave_chunk();
        let mut world = Decorating {
            chunk: &mut chunk,
            mask: &mask,
        };
        CALCITE.place(&mut world, &mut Rng::new(3), (8, 5, 8));
        let mut spikes = 0;
        for x in 0..16 {
            for z in 0..16 {
                if at(&chunk, (x, 9, z)) == TerrainBlock::Calcite(ThinSpike::Pillar)
                    || at(&chunk, (x, 9, z)) == TerrainBlock::Calcite(ThinSpike::Tip)
                {
                    spikes += 1;
                    // Down from the ceiling: pillars, then one tip, then air.
                    let mut y = 9;
                    while at(&chunk, (x, y, z)) == TerrainBlock::Calcite(ThinSpike::Pillar) {
                        y -= 1;
                    }
                    assert_eq!(
                        at(&chunk, (x, y, z)),
                        TerrainBlock::Calcite(ThinSpike::Tip),
                        "({x}, {z})"
                    );
                    assert_eq!(at(&chunk, (x, y - 1, z)), TerrainBlock::Air);
                }
                // Nothing on the floor.
                assert!(
                    !is_spike(at(&chunk, (x, 0, z))) || at(&chunk, (x, 1, z)) != TerrainBlock::Air
                );
            }
        }
        assert!(spikes > 3, "{spikes} calcite spikes from 20 tries");
    }

    #[test]
    fn icicles_need_cold() {
        let decorations = Decorations::new(42);
        let icicles = |temperature: f32| -> usize {
            (0..30)
                .map(|cx| {
                    let (mut chunk, mask) = cave_chunk();
                    decorations.place(
                        &mut chunk,
                        &mask,
                        cx,
                        0,
                        &|_, _, _| Rock::Granite,
                        &move |_, _| temperature,
                    );
                    (0..16)
                        .flat_map(|x| (0..16).map(move |z| (x, z)))
                        .filter(|&(x, z)| {
                            (0..10)
                                .any(|y| matches!(at(&chunk, (x, y, z)), TerrainBlock::Icicle(_)))
                        })
                        .count()
                })
                .sum()
        };
        assert_eq!(icicles(10.0), 0);
        assert!(
            icicles(-10.0) > 0,
            "30 cold chunks with a cave and no icicles"
        );
    }

    #[test]
    fn decorating_a_real_cave_adds_spikes() {
        let decorations = Decorations::new(42);
        let (mut chunk, mask) = cave_chunk();
        decorations.place(
            &mut chunk,
            &mask,
            3,
            4,
            &|_, _, _| Rock::Granite,
            &|_, _| 10.0,
        );
        let spikes = (0..16)
            .flat_map(|x| (0..16).map(move |z| (x, z)))
            .flat_map(|(x, z)| (0..10).map(move |y| (x, y, z)))
            .filter(|&p| is_spike(at(&chunk, p)))
            .count();
        // About one in five of the 512 floor and ceiling blocks starts a spike.
        assert!((60..400).contains(&spikes), "{spikes} spike blocks");
    }
}
