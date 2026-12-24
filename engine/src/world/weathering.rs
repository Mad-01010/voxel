//! What the weather does to the ground: snow lying and piling up, fresh water freezing over,
//! icicles growing under overhangs, and all of it thawing again. A port of TFC's
//! `EnvironmentHelpers.tickChunk` and the random ticks of its snow, ice and icicles.
//!
//! **This is TFC 1.20's, not 1.21's.** 1.21's `WeatherHelpers` only ever lays one layer of
//! snow; 1.20 piles it up to 7 layers, deeper the colder it is.
//!
//! Every tick, for each chunk near the player, [`tick_chunk`] picks a column and rolls:
//!
//! - cold enough and precipitating (below -2 °C): 1 in 20 to lay or deepen snow, moved to a
//!   lower neighbour if there is one, so it lies evenly;
//! - otherwise: 1 in 36 to take snow down towards what the temperature allows;
//! - below -4 °C: 1 in 16 to freeze fresh water that has a bank beside it, so lakes freeze
//!   from the edges; above 2 °C ice thaws, again from the water's side first;
//! - snowing between -10 and -2 °C: 1 in 16 to grow an icicle beside the column;
//!
//! and then three cells of each section get a random tick ([`random_tick`]), which thaws what
//! the column picks can't reach: snow under overhangs, and every icicle.
//!
//! Departures from TFC: ice that worldgen laid never thaws (glaciers would pour away, since
//! packed ice is plain ice here); nothing catches up on weather that fell while a chunk was
//! out of reach; and broken blocks don't drop.
//!
//! Must not depend on lighting, meshing or rendering: it reads and edits the world through
//! [`Cells`].

use worldgen::{
    decoration::ThinSpike,
    fluid::Fluid,
    rng::Rng,
    rock::{RockForm, SpikePart},
};

use crate::{
    blocks::{BlockId, MAX_SNOW_LAYERS},
    world::chunk::{Buried, CHUNK_X, CHUNK_Y, CHUNK_Z},
};

/// Chunks within this many of the player's are ticked (TFC ticks those within 128 blocks).
pub const RADIUS: i32 = 8;

/// One in this many ticks of a cold, wet column lays snow (TFC's `snowAccumulateChance`).
const ACCUMULATE_CHANCE: u32 = 20;
/// One in this many ticks of any other column takes snow down (`snowMeltChance`).
const MELT_CHANCE: u32 = 36;
/// One in this many ticks of a freezing column freezes its water.
const FREEZE_CHANCE: u32 = 16;
/// One in this many ticks tries for an icicle.
const ICICLE_CHANCE: u32 = 16;
/// Ice away from open water thaws one tick in this many; ice beside it, one in
/// [`ICE_EDGE_MELT_CHANCE`] as well.
const ICE_MELT_CHANCE: u32 = 600;
/// See [`ICE_MELT_CHANCE`].
const ICE_EDGE_MELT_CHANCE: u32 = 12;

/// Random ticks a section gets a tick (Minecraft's `randomTickSpeed`).
const RANDOM_TICKS: u32 = 3;
/// The random-tick chances of melting: snow, ice and icicles (TFC's `*_RANDOM_TICK_CHANCE`).
const SNOW_RANDOM_MELT: u32 = 75;
/// See [`SNOW_RANDOM_MELT`].
const ICE_RANDOM_MELT: u32 = 200;
/// See [`SNOW_RANDOM_MELT`].
const ICICLE_RANDOM_MELT: u32 = 4;
/// Blocks in a section's height.
const SECTION: usize = 16;

/// Snow falls below this, °C (`SNOW_FREEZE_TEMPERATURE`).
const SNOW_FREEZE: f32 = -2.0;
/// Snow thaws above this.
const SNOW_MELT: f32 = 2.0;
/// Fresh water freezes below this (`ICE_FREEZE_TEMPERATURE`).
const ICE_FREEZE: f32 = -4.0;
/// Ice thaws above this.
const ICE_MELT: f32 = 2.0;
/// Icicles grow between these.
const ICICLE_FREEZE: (f32, f32) = (-10.0, -2.0);
/// Icicles thaw above this.
const ICICLE_MELT: f32 = 4.0;
/// Block light above this keeps snow off and thaws it.
const MAX_LIGHT_FOR_SNOW: u8 = 11;
/// The longest an icicle grows (`ICICLE_MAX_LENGTH`).
const ICICLE_MAX_LENGTH: u32 = 7;

/// The blocks the weather reads and edits. Heights are the engine's.
pub trait Cells {
    /// The block at a position, or `None` if it isn't loaded or is outside the world.
    fn block(&self, pos: [i32; 3]) -> Option<BlockId>;
    /// The water in a cell, held or not.
    fn fluid(&self, pos: [i32; 3]) -> Option<Fluid>;
    /// What's under a cell's snow or ice.
    fn buried(&self, pos: [i32; 3]) -> Option<Buried>;
    /// The block light in a cell, 0 to 15.
    fn block_light(&self, pos: [i32; 3]) -> u8;
    /// The first y above the highest block of a column that stops rain ([`stops_rain`]):
    /// Minecraft's `MOTION_BLOCKING` heightmap. `None` if the column isn't loaded.
    fn surface(&self, x: i32, z: i32) -> Option<i32>;
    /// Puts a block in a cell, replacing it and its water.
    fn set(&mut self, pos: [i32; 3], block: BlockId);
    /// Keeps something under the snow or ice already in a cell.
    fn bury(&mut self, pos: [i32; 3], buried: Buried);
    /// Waterlogs the block in a cell.
    fn set_fluid(&mut self, pos: [i32; 3], fluid: Option<Fluid>);
    /// The temperature at a position now, °C.
    fn temperature(&self, pos: [i32; 3]) -> f32;
    /// Whether rain or snow is falling there.
    fn precipitating(&self, pos: [i32; 3]) -> bool;
}

/// Whether a block stops rain and snow, and so counts in the surface: full blocks, leaves,
/// tree roots and anything with water or lava in it. Plants and snow layers don't.
///
/// * `block`: The block.
/// * `wet`: Whether it holds water.
pub fn stops_rain(block: BlockId, wet: bool) -> bool {
    wet || block.is_opaque()
        || block.is_leaves()
        || block.liquid().is_some()
        || block == BlockId::TreeRoots
}

/// The snow depth the temperature calls for, in layers (TFC's `getExpectedSnowLayerHeight`):
/// none at 2 °C, seven at -26 °C.
///
/// * `temperature`: In °C.
pub fn expected_layers(temperature: f32) -> u8 {
    let t = ((temperature - SNOW_MELT) / (-26.0 - SNOW_MELT)).clamp(0.0, 1.0);
    (t * f32::from(MAX_SNOW_LAYERS)) as u8
}

const HORIZONTAL: [[i32; 2]; 4] = [[0, -1], [0, 1], [-1, 0], [1, 0]];

/// The cell `dy` above one.
fn up([x, y, z]: [i32; 3], dy: i32) -> [i32; 3] {
    [x, y + dy, z]
}

/// The cell beside one.
fn beside([x, y, z]: [i32; 3], [dx, dz]: [i32; 2]) -> [i32; 3] {
    [x + dx, y, z + dz]
}

/// Whether `n` in `chance` comes up.
fn one_in(rng: &mut Rng, chance: u32) -> bool {
    rng.below(chance) == 0
}

/// One tick of one chunk: the weather on one column of it, then its random ticks.
///
/// * `cells`: The world. The chunk and those round it should be loaded.
/// * `chunk_x`, `chunk_z`: The chunk.
/// * `rng`: Random numbers.
pub fn tick_chunk(cells: &mut impl Cells, chunk_x: i32, chunk_z: i32, rng: &mut Rng) {
    let (min_x, min_z) = (chunk_x * CHUNK_X as i32, chunk_z * CHUNK_Z as i32);
    let x = min_x + rng.below(CHUNK_X as u32) as i32;
    let z = min_z + rng.below(CHUNK_Z as u32) as i32;
    // The rolls first: finding the surface is the dear part, and most ticks need none.
    let accumulate = one_in(rng, ACCUMULATE_CHANCE);
    let melt = one_in(rng, MELT_CHANCE);
    let ice = one_in(rng, FREEZE_CHANCE);
    let ice_melt = one_in(rng, ICE_MELT_CHANCE);
    let edge_melt = one_in(rng, ICE_EDGE_MELT_CHANCE);
    let icicle = one_in(rng, ICICLE_CHANCE);
    let any = accumulate || melt || ice || ice_melt || edge_melt || icicle;
    if any && let Some(y) = cells.surface(x, z) {
        let surface = [x, y, z];
        let temperature = cells.temperature(surface);
        if temperature < SNOW_FREEZE
            && cells.precipitating(surface)
            && cells.block_light(surface) <= MAX_LIGHT_FOR_SNOW
        {
            if accumulate {
                fall(cells, surface, expected_layers(temperature), rng);
            }
        } else if melt {
            let expected = expected_layers(temperature);
            thaw_snow(cells, surface, temperature, expected);
            // And now and then a neighbour, so under overhangs goes too.
            if rng.below(5) == 0 {
                let side = HORIZONTAL[rng.below(4) as usize];
                thaw_snow(cells, beside(surface, side), temperature, expected);
            }
        }

        let ground = up(surface, -1);
        if temperature < ICE_FREEZE {
            if ice {
                freeze(cells, ground);
            }
        } else if temperature > ICE_MELT
            && cells.block(ground) == Some(BlockId::FrozenWater)
            && (ice_melt || edge_melt && beside_water(cells, ground, true))
        {
            thaw_ice(cells, ground);
        }

        let (min, max) = ICICLE_FREEZE;
        if icicle
            && temperature > min
            && temperature < max
            && cells.precipitating(surface)
            && cells.block_light(surface) <= MAX_LIGHT_FOR_SNOW
        {
            grow_icicle(cells, surface, rng);
        }
    }

    for section in 0..CHUNK_Y / SECTION {
        for _ in 0..RANDOM_TICKS {
            let pos = [
                min_x + rng.below(CHUNK_X as u32) as i32,
                (section * SECTION) as i32 + rng.below(SECTION as u32) as i32,
                min_z + rng.below(CHUNK_Z as u32) as i32,
            ];
            random_tick(cells, pos, rng);
        }
    }
}

/// Minecraft's random tick of one cell, for what the weather laid: thawing.
///
/// * `cells`: The world.
/// * `pos`: The cell.
/// * `rng`: Random numbers.
pub fn random_tick(cells: &mut impl Cells, pos: [i32; 3], rng: &mut Rng) {
    match cells.block(pos) {
        Some(BlockId::SnowLayers(_)) => {
            let warm = one_in(rng, SNOW_RANDOM_MELT) && cells.temperature(pos) > SNOW_MELT;
            if warm || lit(cells, pos) {
                take_layer(cells, pos);
            }
        }
        Some(BlockId::FrozenWater) => {
            let warm = one_in(rng, ICE_RANDOM_MELT) && cells.temperature(pos) > SNOW_MELT;
            // Ice is solid here, so its light is what falls on it.
            if warm || lit(cells, up(pos, 1)) {
                thaw_ice(cells, pos);
            }
        }
        Some(BlockId::Icicle(ThinSpike::Tip)) => melt_icicle(cells, pos, rng),
        _ => {}
    }
}

/// An icicle's tip dripping away when it's warm (`IcicleBlock.randomTick`), leaving the
/// one above it the tip.
fn melt_icicle(cells: &mut impl Cells, pos: [i32; 3], rng: &mut Rng) {
    if cells.temperature(pos) <= ICICLE_MELT {
        return;
    }
    if !one_in(rng, ICICLE_RANDOM_MELT) && !lit(cells, pos) {
        return;
    }
    cells.set(pos, BlockId::Air);
    let above = up(pos, 1);
    if matches!(cells.block(above), Some(BlockId::Icicle(_))) {
        cells.set(above, BlockId::Icicle(ThinSpike::Tip));
    }
}

/// Whether there's light enough on a cell to thaw what's in it, whatever the weather.
fn lit(cells: &impl Cells, pos: [i32; 3]) -> bool {
    cells.block_light(pos) > MAX_LIGHT_FOR_SNOW
}

/// Whether snow of this depth can lie in a cell (vanilla's `SnowLayerBlock.canSurvive`, with
/// TFC's addition of one layer on leaves).
fn snow_stays(cells: &impl Cells, pos: [i32; 3], layers: u8) -> bool {
    let Some(below) = cells.block(up(pos, -1)) else {
        return false;
    };
    if below.is_leaves() {
        return layers == 1;
    }
    // Not on ice (`snow_layer_cannot_survive_on`), though the frozen sea holds it.
    below.is_opaque() && !matches!(below, BlockId::Ice | BlockId::FrozenWater)
}

/// Whether a cell has weather's snow or nothing at all, and could take a first layer: empty
/// air, or something snow buries, on ground that holds it.
fn takes_snow(cells: &impl Cells, pos: [i32; 3]) -> bool {
    cells.block(pos).is_some_and(|block| {
        (block == BlockId::Air || block.can_be_snow_piled() && cells.fluid(pos).is_none())
            && snow_stays(cells, pos, 1)
    })
}

/// Where snow falling on a cell really goes (`findOptimalSnowLocation`): if there's snow there
/// already, to a neighbour with less, or with none but room for some.
fn settle(cells: &impl Cells, pos: [i32; 3], rng: &mut Rng) -> [i32; 3] {
    let Some(BlockId::SnowLayers(layers)) = cells.block(pos) else {
        return pos;
    };
    let mut found = 0;
    let mut target = pos;
    for side in HORIZONTAL {
        let next = beside(pos, side);
        let lower = matches!(cells.block(next), Some(BlockId::SnowLayers(n)) if n < layers);
        if lower || takes_snow(cells, next) {
            found += 1;
            // Each of those found has the same chance of being kept.
            if one_in(rng, found) {
                target = next;
            }
        }
    }
    target
}

/// Snow falling on a column: it tries the surface, then the two cells below, so that it can
/// get at what's under a two-block plant.
///
/// * `expected`: How deep the temperature lets it lie.
fn fall(cells: &mut impl Cells, surface: [i32; 3], expected: u8, rng: &mut Rng) {
    if expected < 1 {
        return;
    }
    for dy in 0..3 {
        if fall_at(cells, up(surface, -dy), expected, rng) {
            break;
        }
    }
}

/// `placeSnowOrSnowPile`. Returns whether that was the end of it.
fn fall_at(cells: &mut impl Cells, initial: [i32; 3], expected: u8, rng: &mut Rng) -> bool {
    let pos = settle(cells, initial, rng);
    // It must see the sky, unless it was moved sideways, which may be under an overhang.
    let covered = cells.surface(pos[0], pos[2]).is_none_or(|top| pos[1] < top);
    if pos == initial && covered {
        return false;
    }
    match cells.block(pos) {
        Some(BlockId::SnowLayers(layers)) if layers < MAX_SNOW_LAYERS => {
            // The deeper it is, the less often it gets deeper.
            if snow_stays(cells, pos, layers + 1)
                && one_in(rng, 1 + 3 * u32::from(layers))
                && expected > layers
            {
                cells.set(pos, BlockId::SnowLayers(layers + 1));
            }
            true
        }
        Some(BlockId::Krummholz(..)) => {
            freeze_krummholz(cells, pos, true);
            false
        }
        Some(block) if takes_snow(cells, pos) => {
            if block == BlockId::Air {
                cells.set(pos, BlockId::SnowLayers(1));
            } else {
                pile(cells, pos, block);
            }
            true
        }
        _ => false,
    }
}

/// Buries a block, and whatever of the same sort is on top of it, under a layer of snow.
fn pile(cells: &mut impl Cells, pos: [i32; 3], block: BlockId) {
    let above_pos = up(pos, 1);
    let above = cells
        .block(above_pos)
        .filter(|b| b.can_be_snow_piled() && cells.fluid(above_pos).is_none());
    if above.is_some() {
        cells.set(above_pos, BlockId::Air);
    }
    cells.set(pos, BlockId::SnowLayers(1));
    cells.bury(
        pos,
        Buried {
            block,
            fluid: None,
            above,
        },
    );
}

/// Puts back what a cell's snow or ice buried.
///
/// * `buried`: What it was.
fn uncover(cells: &mut impl Cells, pos: [i32; 3], buried: Buried) {
    cells.set(pos, buried.block);
    if buried.fluid.is_some() {
        cells.set_fluid(pos, buried.fluid);
    }
    if let Some(above) = buried.above
        && cells.block(up(pos, 1)) == Some(BlockId::Air)
    {
        cells.set(up(pos, 1), above);
    }
}

/// Takes one layer off the snow in a cell, bringing back what's under the last.
fn take_layer(cells: &mut impl Cells, pos: [i32; 3]) {
    match cells.block(pos) {
        Some(BlockId::SnowLayers(layers)) if layers > 1 => {
            cells.set(pos, BlockId::SnowLayers(layers - 1));
        }
        Some(BlockId::SnowLayers(_)) => match cells.buried(pos) {
            Some(buried) => uncover(cells, pos, buried),
            None => cells.set(pos, BlockId::Air),
        },
        _ => {}
    }
}

/// The thaw on a column (`removeSnowAt`): snow comes down to the depth the temperature allows,
/// all at once, and krummholz shakes its snow off. Below freezing, only snow well over that.
fn thaw_snow(cells: &mut impl Cells, pos: [i32; 3], temperature: f32, expected: u8) {
    match cells.block(pos) {
        Some(BlockId::SnowLayers(layers)) => {
            let expected = if temperature > 0.0 {
                expected
            } else {
                expected + 2
            };
            if expected >= layers {
                return;
            }
            if expected == 0 {
                match cells.buried(pos) {
                    Some(buried) => uncover(cells, pos, buried),
                    None => cells.set(pos, BlockId::Air),
                }
            } else {
                cells.set(pos, BlockId::SnowLayers(expected));
            }
        }
        Some(BlockId::SnowyKrummholz(..)) => freeze_krummholz(cells, pos, false),
        _ => {}
    }
}

/// Puts snow on a krummholz's column, from a cell down, or takes it off
/// (`updateFreezingInColumn`).
fn freeze_krummholz(cells: &mut impl Cells, mut pos: [i32; 3], frozen: bool) {
    loop {
        let block = match cells.block(pos) {
            Some(BlockId::Krummholz(wood, tip)) if frozen => BlockId::SnowyKrummholz(wood, tip),
            Some(BlockId::SnowyKrummholz(wood, tip)) if !frozen => BlockId::Krummholz(wood, tip),
            Some(BlockId::Krummholz(..) | BlockId::SnowyKrummholz(..)) => {
                pos = up(pos, -1);
                continue;
            }
            _ => break,
        };
        cells.set(pos, block);
        pos = up(pos, -1);
    }
}

/// Whether any of the four cells beside one has water in it (`water`), or any lacks it.
fn beside_water(cells: &impl Cells, pos: [i32; 3], water: bool) -> bool {
    HORIZONTAL
        .into_iter()
        .any(|side| cells.fluid(beside(pos, side)).is_some() == water)
}

/// Freezes the water of a column, if it may (`doIce` and `placeIcePileOrIce`): still fresh
/// water, plain or round a water plant, with something other than water beside it.
///
/// * `ground`: The cell under the surface. If it isn't water, the one below is tried, for a
///   plant standing out of the water.
fn freeze(cells: &mut impl Cells, ground: [i32; 3]) {
    if cells.block(ground).is_none_or(BlockId::is_ice) {
        return;
    }
    let pos = if cells.fluid(ground) == Some(Fluid::Fresh) {
        ground
    } else {
        up(ground, -1)
    };
    let Some(block) = cells.block(pos) else {
        return;
    };
    let plain = block == BlockId::Water(Fluid::Fresh);
    if cells.fluid(pos) != Some(Fluid::Fresh)
        || !(plain || block.can_be_ice_piled())
        || !beside_water(cells, pos, false)
    {
        return;
    }
    let above_pos = up(pos, 1);
    let above = cells.block(above_pos).filter(|b| b.can_be_ice_piled());
    if above.is_some() {
        cells.set(above_pos, BlockId::Air);
    }
    cells.set(pos, BlockId::FrozenWater);
    if !plain || above.is_some() {
        cells.bury(
            pos,
            Buried {
                block,
                fluid: (!plain).then_some(Fluid::Fresh),
                above,
            },
        );
    }
}

/// Thaws a cell of the weather's ice (`removeIcePileOrIce`): back to water and what was in it,
/// or to nothing if there's nothing under to hold water.
fn thaw_ice(cells: &mut impl Cells, pos: [i32; 3]) {
    let below = up(pos, -1);
    let held = cells
        .block(below)
        .is_some_and(|b| stops_rain(b, cells.fluid(below).is_some()));
    match cells.buried(pos) {
        _ if !held => cells.set(pos, BlockId::Air),
        Some(buried) => uncover(cells, pos, buried),
        None => cells.set(pos, BlockId::Water(Fluid::Fresh)),
    }
}

/// A player breaking snow or ice the weather laid: one layer of snow comes off, ice goes
/// back to water.
///
/// * `cells`: The world.
/// * `pos`: The cell, holding [`BlockId::SnowLayers`] or [`BlockId::FrozenWater`].
pub fn dig(cells: &mut impl Cells, pos: [i32; 3]) {
    match cells.block(pos) {
        Some(BlockId::SnowLayers(_)) => take_layer(cells, pos),
        Some(BlockId::FrozenWater) => thaw_ice(cells, pos),
        _ => {}
    }
}

/// Tries to grow an icicle in a column beside this one (`doIcicles` and `findIcicleLocation`):
/// in a random empty cell, at or above the surface's height, that hangs from a full block or
/// another icicle.
fn grow_icicle(cells: &mut impl Cells, surface: [i32; 3], rng: &mut Rng) {
    let start = beside(surface, HORIZONTAL[rng.below(4) as usize]);
    let Some(top) = cells.surface(start[0], start[2]) else {
        return;
    };
    let hangs_from = |block: BlockId| block.is_opaque() || matches!(block, BlockId::Icicle(_));
    let mut found = 0;
    let mut place = None;
    for y in start[1]..top {
        let pos = [start[0], y, start[2]];
        if cells.block(pos) == Some(BlockId::Air) && cells.block(up(pos, 1)).is_some_and(hangs_from)
        {
            found += 1;
            if one_in(rng, found) {
                place = Some(pos);
            }
        }
    }
    let Some(pos) = place else {
        return;
    };
    // How long one may get is fixed by the column it was tried from.
    let [x, _, z] = surface;
    let column = (x as u32 as u64) << 32 | z as u32 as u64;
    let length = Rng::new(column).below(ICICLE_MAX_LENGTH) as i32 + 1;
    if matches!(cells.block(up(pos, length)), Some(BlockId::Icicle(_)))
        || cells.block(up(pos, -1)) != Some(BlockId::Air)
    {
        return;
    }
    let above = up(pos, 1);
    match cells.block(above) {
        Some(block) if block.is_ice() => return,
        // Cave spikes of rock grow no icicles.
        Some(BlockId::Rock(_, RockForm::Spike(SpikePart::Tip))) => return,
        Some(BlockId::Icicle(_)) => cells.set(above, BlockId::Icicle(ThinSpike::Pillar)),
        _ => {}
    }
    cells.set(pos, BlockId::Icicle(ThinSpike::Tip));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use worldgen::{plants::Plant, wood::Wood};

    /// A flat floor of stone at y 9, and whatever's put on it.
    #[derive(Default)]
    struct Flat {
        blocks: HashMap<[i32; 3], BlockId>,
        buried: HashMap<[i32; 3], Buried>,
        held: HashMap<[i32; 3], Fluid>,
        temperature: f32,
        precipitating: bool,
    }

    impl Flat {
        fn get(&self, pos: [i32; 3]) -> BlockId {
            let floor = if pos[1] <= 9 {
                BlockId::Stone
            } else {
                BlockId::Air
            };
            self.blocks.get(&pos).copied().unwrap_or(floor)
        }
    }

    impl Cells for Flat {
        fn block(&self, pos: [i32; 3]) -> Option<BlockId> {
            Some(self.get(pos))
        }
        fn fluid(&self, pos: [i32; 3]) -> Option<Fluid> {
            match self.get(pos) {
                BlockId::Water(fluid) => Some(fluid),
                _ => self.held.get(&pos).copied(),
            }
        }
        fn buried(&self, pos: [i32; 3]) -> Option<Buried> {
            self.buried.get(&pos).copied()
        }
        fn block_light(&self, _: [i32; 3]) -> u8 {
            0
        }
        fn surface(&self, x: i32, z: i32) -> Option<i32> {
            (0..64)
                .rev()
                .find(|&y| {
                    let pos = [x, y, z];
                    stops_rain(self.get(pos), self.fluid(pos).is_some())
                })
                .map(|y| y + 1)
        }
        fn set(&mut self, pos: [i32; 3], block: BlockId) {
            if !matches!(
                (self.get(pos), block),
                (BlockId::SnowLayers(_), BlockId::SnowLayers(_))
            ) {
                self.buried.remove(&pos);
            }
            self.held.remove(&pos);
            self.blocks.insert(pos, block);
        }
        fn bury(&mut self, pos: [i32; 3], buried: Buried) {
            self.buried.insert(pos, buried);
        }
        fn set_fluid(&mut self, pos: [i32; 3], fluid: Option<Fluid>) {
            match fluid {
                Some(fluid) => self.held.insert(pos, fluid),
                None => self.held.remove(&pos),
            };
        }
        fn temperature(&self, _: [i32; 3]) -> f32 {
            self.temperature
        }
        fn precipitating(&self, _: [i32; 3]) -> bool {
            self.precipitating
        }
    }

    /// Some weather, the same everywhere: a temperature, and whether it's precipitating.
    struct Always(f32, bool);

    const FRESH: BlockId = BlockId::Water(Fluid::Fresh);

    fn run(cells: &mut Flat, sky: Always, ticks: usize) {
        let mut rng = Rng::new(7);
        (cells.temperature, cells.precipitating) = (sky.0, sky.1);
        for _ in 0..ticks {
            tick_chunk(cells, 0, 0, &mut rng);
        }
    }

    fn layers(cells: &Flat) -> Vec<u8> {
        let layer = |x, z| match cells.get([x, 10, z]) {
            BlockId::SnowLayers(n) => n,
            _ => 0,
        };
        (0..16)
            .flat_map(|x| (0..16).map(move |z| (x, z)))
            .map(|(x, z)| layer(x, z))
            .collect()
    }

    #[test]
    fn colder_weather_piles_snow_deeper() {
        assert_eq!(expected_layers(2.0), 0);
        assert_eq!(expected_layers(-2.0), 1);
        assert_eq!(expected_layers(-26.0), 7);
        assert_eq!(expected_layers(-60.0), 7);
    }

    #[test]
    fn falling_snow_covers_the_ground_and_stops_at_the_temperatures_depth() {
        let mut cells = Flat::default();
        run(&mut cells, Always(-10.0, true), 200_000);
        let depth = layers(&cells);
        assert!(
            depth.iter().all(|&n| n == expected_layers(-10.0)),
            "{depth:?}"
        );
    }

    #[test]
    fn nothing_falls_without_precipitation_or_above_freezing() {
        for sky in [Always(-10.0, false), Always(0.0, true)] {
            let mut cells = Flat::default();
            run(&mut cells, sky, 2000);
            assert!(layers(&cells).iter().all(|&n| n == 0));
        }
    }

    #[test]
    fn a_thaw_brings_back_what_the_snow_buried() {
        let mut cells = Flat::default();
        let pos = [3, 10, 3];
        let plant = BlockId::Plant(Plant::Allium);
        cells.set(pos, plant);
        run(&mut cells, Always(-20.0, true), 100_000);
        assert!(matches!(cells.get(pos), BlockId::SnowLayers(_)));
        assert_eq!(cells.buried(pos).map(|b| b.block), Some(plant));
        run(&mut cells, Always(10.0, false), 100_000);
        assert_eq!(cells.get(pos), plant);
        assert!(layers(&cells).iter().all(|&n| n == 0));
    }

    #[test]
    fn digging_snow_takes_a_layer_at_a_time() {
        let mut cells = Flat::default();
        let pos = [0, 10, 0];
        cells.set(pos, BlockId::SnowLayers(2));
        dig(&mut cells, pos);
        assert_eq!(cells.get(pos), BlockId::SnowLayers(1));
        dig(&mut cells, pos);
        assert_eq!(cells.get(pos), BlockId::Air);
    }

    /// A 3 by 3 pond of fresh water in the floor's top layer.
    fn pond() -> Flat {
        let mut cells = Flat::default();
        for x in 4..7 {
            for z in 4..7 {
                cells.set([x, 9, z], FRESH);
            }
        }
        cells
    }

    #[test]
    fn a_pond_freezes_over_and_thaws_but_the_sea_does_not_freeze() {
        let mut cells = pond();
        cells.set([10, 9, 10], BlockId::Water(Fluid::Salt));
        run(&mut cells, Always(-10.0, false), 100_000);
        for x in 4..7 {
            for z in 4..7 {
                assert_eq!(cells.get([x, 9, z]), BlockId::FrozenWater);
            }
        }
        assert_eq!(cells.get([10, 9, 10]), BlockId::Water(Fluid::Salt));
        run(&mut cells, Always(10.0, false), 200_000);
        assert_eq!(cells.get([5, 9, 5]), FRESH);
    }

    #[test]
    fn water_surrounded_by_water_waits_for_its_edges() {
        let mut cells = pond();
        freeze(&mut cells, [5, 9, 5]);
        assert_eq!(cells.get([5, 9, 5]), FRESH);
        freeze(&mut cells, [4, 9, 5]);
        assert_eq!(cells.get([4, 9, 5]), BlockId::FrozenWater);
    }

    #[test]
    fn ice_keeps_a_lily_and_gives_it_back() {
        let mut cells = pond();
        let lily = BlockId::Plant(Plant::WhiteWaterLily);
        cells.set([4, 10, 4], lily);
        freeze(&mut cells, [4, 9, 4]);
        assert_eq!(cells.get([4, 10, 4]), BlockId::Air);
        dig(&mut cells, [4, 9, 4]);
        assert_eq!(cells.get([4, 9, 4]), FRESH);
        assert_eq!(cells.get([4, 10, 4]), lily);
    }

    #[test]
    fn icicles_hang_under_an_overhang_and_melt_from_the_tip() {
        let mut cells = Flat::default();
        for x in 0..16 {
            for z in 0..16 {
                if x % 2 == 0 {
                    cells.set([x, 14, z], BlockId::Stone);
                }
            }
        }
        let icicles = |cells: &Flat| {
            cells
                .blocks
                .values()
                .filter(|b| matches!(b, BlockId::Icicle(_)))
                .count()
        };
        // Columns in the open (odd x) try the covered ones beside them, from their own
        // surface at y 10 up.
        run(&mut cells, Always(-5.0, true), 20_000);
        assert!(icicles(&cells) > 0);
        let mut rng = Rng::new(3);
        cells.temperature = 10.0;
        for _ in 0..200 {
            let hung: Vec<_> = cells
                .blocks
                .iter()
                .filter(|(_, b)| matches!(b, BlockId::Icicle(_)))
                .map(|(&p, _)| p)
                .collect();
            for pos in hung {
                random_tick(&mut cells, pos, &mut rng);
            }
        }
        assert_eq!(icicles(&cells), 0);
    }

    #[test]
    fn krummholz_is_snowed_and_shaken_off_down_its_column() {
        let mut cells = Flat::default();
        let wood = Wood::Spruce;
        cells.set([1, 10, 1], BlockId::Krummholz(wood, false));
        cells.set([1, 11, 1], BlockId::Krummholz(wood, true));
        freeze_krummholz(&mut cells, [1, 11, 1], true);
        assert_eq!(cells.get([1, 10, 1]), BlockId::SnowyKrummholz(wood, false));
        assert_eq!(cells.get([1, 11, 1]), BlockId::SnowyKrummholz(wood, true));
        thaw_snow(&mut cells, [1, 11, 1], 5.0, 0);
        assert_eq!(cells.get([1, 10, 1]), BlockId::Krummholz(wood, false));
    }
}
