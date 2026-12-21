//! Which soil block goes where: TFC's climate-sensitive surface states
//! (`SoilSurfaceState`), block by block.
//!
//! The surface rules ([`crate::surface`]) lay out each column as layers: the top block,
//! the dirt under it, the gravel under that. On ordinary land those layers are TFC's
//! `TOP_GRASS_TO_GRAVEL`, `MID_DIRT_TO_GRAVEL` and `UNDER_GRAVEL` states, which don't
//! name a block: each block asks its own climate. Each state is a list of 18 *regions*,
//! from frozen to lush; a block's rainfall and temperature (with a little noise and a
//! per-block dither, so the borders are ragged) pick one, and the region gives the block:
//!
//! ```text
//! region  top                 mid (dirt)          under (gravel)
//! 0-1     snow                packed ice / ice    raw rock
//! 2       snow or gravel      ice or gravel       rock or gravel
//! 3       gravel              gravel              gravel
//! 4-5     → coarse dirt       → coarse dirt       gravel
//! 6-7     → aridisol grass    → aridisol dirt     gravel
//! 8       → by temperature    → by temperature    gravel
//! 9-17    grass by temperature: entisol below 16 °C, oxisol above 16.7 °C, patches of
//!         both between (and fluvisol by flooding rivers)
//! ```
//!
//! Marshes and wet flats have a fourth state, TFC's `MUD` (`buildSurfaceType(MUD,
//! GRAVEL)`, like the top state): the top state's regions with mud for grass, at every
//! depth it's used, so frozen marsh mud is snow even a few blocks down, as in TFC. The
//! sea floor's mud isn't climate-sensitive: it's always fluvisol.
//!
//! The rainfall index runs from 3 at 35 mm to 18 at 450 mm, the temperature index from
//! 0 at about -19 °C to 18 at -4 °C, and the smaller of the two wins: dry ground is
//! gravel and coarse dirt, frozen ground is snow and ice.
//!
//! The rainfall here is really TFC's *groundwater*: the rainfall plus the boost big
//! rivers give the land beside them ([`crate::groundwater`]). That boost is also what
//! makes fluvisol: over 25 mm of it, with rain that swings between seasons, is a
//! flooding river. Departure: packed ice is plain ice.
//!
//! Depends on the noises and the block types only.

use crate::{
    biome_noise::{clamped_map, simplex},
    fill::{SEA_LEVEL_Y, TerrainBlock},
    noise::Noise2D,
    soil::{Soil, SoilBlock},
};

use TerrainBlock as T;

/// One of TFC's climate-sensitive soil states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoilState {
    /// The top block (`TOP_GRASS_TO_GRAVEL`): grass, or snow, gravel, coarse dirt.
    Top,
    /// The dirt under it (`MID_DIRT_TO_GRAVEL`): dirt, or ice, gravel, coarse dirt.
    Mid,
    /// The gravel under that (`UNDER_GRAVEL`): gravel, or raw rock where it's frozen.
    Under,
    /// Wet mud (`MUD`): the top state's regions with mud for grass: mud, or snow, gravel,
    /// coarse dirt.
    Mud,
}

/// What a soil state needs to know about one block.
#[derive(Clone, Copy, Debug)]
pub struct SoilContext {
    /// The block, in blocks (TFC y).
    pub pos: [i32; 3],
    /// The column's average temperature, °C (at sea level).
    pub temperature: f32,
    /// The column's groundwater, mm: its rainfall plus `base_groundwater`.
    pub groundwater: f32,
    /// The groundwater a big river adds, mm (0 until rivers give it).
    pub base_groundwater: f32,
    /// How much the rain swings between seasons, -1 to 1.
    pub rain_variance: f32,
}

/// How many regions each state has.
const REGIONS: usize = 18;
/// The salt of TFC's per-block dither and transition hash.
const DITHER_SALT: i64 = 729375982;
/// Where a cold soil's patches of hot soil start, and where it's all hot soil, °C
/// (TFC's `transitioningSoil`: entisol to oxisol).
const HOT_SOIL: (f32, f32) = (16.0, 16.7);

/// Where a block falls in a soil state's list of regions (see [`SoilStates::block`]).
struct Region {
    /// Which region.
    index: usize,
    /// Which way its transitions go.
    first: bool,
    /// Which way its blobs go.
    blob: bool,
    /// The patch noise at the column.
    noise: f32,
}

/// The noise and rules behind the soil states. The same in every world: TFC's noise has
/// a fixed seed.
pub struct SoilStates {
    /// TFC's `PATCH_NOISE`: patches about 25 blocks across.
    patch: Box<dyn Noise2D>,
}

impl Default for SoilStates {
    fn default() -> Self {
        Self::new()
    }
}

impl SoilStates {
    /// The soil states, with TFC's noise.
    pub fn new() -> Self {
        Self {
            patch: simplex(18273952837592, 0).octaves(2).spread(0.04).boxed(),
        }
    }

    /// The block a soil state gives at one place (TFC's `SoilSurfaceState.getState`).
    ///
    /// 1. `noise` is the patch noise at the column; `hash` is
    ///    `hash(729375982, x, y, z) & 127`, and `dither = hash / 64 - 1`.
    /// 2. The rainfall index: `groundwater + 15 * noise + 10 * dither` mapped from 35..450
    ///    to 3..17.99, clamped, rounded down.
    /// 3. The temperature index: the temperature at this height ([`temperature_at`])
    ///    mapped from `-19 + 0.5 * noise + 0.5 * dither`..-4 to 0..17.99, likewise.
    /// 4. The region is the smaller; the state gives that region's block (see the module
    ///    docs). Where a region is a *transition* between two blocks, `hash > 63` picks
    ///    the first; where it's a *blob*, `noise > 0` does.
    ///
    /// The `Gravel` and `Stone` it gives are the usual stand-ins for the local rock's.
    ///
    /// * `state`: Which state.
    /// * `c`: The block and its climate.
    pub fn block(&self, state: SoilState, c: &SoilContext) -> TerrainBlock {
        self.block_or(state, T::Gravel, c)
    }

    /// The same, with something else where it's too dry or cold for soil: TFC's
    /// `TOP_GRASS_TO_SAND` and `MID_DIRT_TO_SAND` are the top and mid states with sand.
    ///
    /// * `state`: Which state.
    /// * `dry`: What's there instead of gravel. The under state is gravel throughout, so it
    ///   ignores this.
    /// * `c`: The block and its climate.
    pub fn block_or(&self, state: SoilState, dry: TerrainBlock, c: &SoilContext) -> TerrainBlock {
        let Region {
            index: region,
            first,
            blob,
            noise,
        } = self.region(c);
        let soil = |block| self.transitioning(block, noise, c);
        let coarse = T::Soil(SoilBlock::CoarseDirt, Soil::Aridisol);
        match state {
            SoilState::Top | SoilState::Mud => {
                let block = if state == SoilState::Top {
                    SoilBlock::Grass
                } else {
                    SoilBlock::Mud
                };
                let arid = T::Soil(block, Soil::Aridisol);
                match region {
                    0 | 1 => T::Snow,
                    2 => pick(first, T::Snow, dry),
                    3 => dry,
                    4 => pick(first, dry, coarse),
                    5 => coarse,
                    6 => pick(first, coarse, arid),
                    7 => arid,
                    8 => pick(blob, arid, soil(block)),
                    _ => soil(block),
                }
            }
            SoilState::Mid => {
                let arid = T::Soil(SoilBlock::Dirt, Soil::Aridisol);
                match region {
                    0 => T::Ice,
                    1 => pick(blob, T::Ice, dry),
                    2 | 3 => dry,
                    4 => pick(first, dry, coarse),
                    5 => coarse,
                    6 => pick(first, coarse, arid),
                    7 => arid,
                    8 => pick(blob, arid, soil(SoilBlock::Dirt)),
                    _ => soil(SoilBlock::Dirt),
                }
            }
            SoilState::Under => match region {
                0 | 1 => T::Stone,
                2 => pick(blob, T::Stone, T::Gravel),
                _ => T::Gravel,
            },
        }
    }

    /// The region of a block: steps 1 to 3 of [`SoilStates::block`].
    ///
    /// * `c`: The block and its climate.
    fn region(&self, c: &SoilContext) -> Region {
        let [x, y, z] = c.pos;
        let noise = self.patch.get(x as f64, z as f64) as f32;
        let hash = hash(DITHER_SALT, x, y, z) & 127;
        let dither = hash as f32 / 64.0 - 1.0;
        let last = REGIONS as f64 - 0.01;
        let rain = c.groundwater + 15.0 * noise + 10.0 * dither;
        let rain_index = clamped_map(rain as f64, 35.0, 450.0, 3.0, last) as usize;
        let cold = -19.0 + 0.5 * noise as f64 + 0.5 * dither as f64;
        let temperature = temperature_at(y, c.temperature);
        let temp_index = clamped_map(temperature as f64, cold, -4.0, 0.0, last) as usize;
        Region {
            index: rain_index.min(temp_index),
            first: hash > 63,
            blob: noise > 0.0,
            noise,
        }
    }

    /// The block one of TFC's single-soil states gives: the same regions as
    /// [`SoilStates::block`], but one soil throughout, its coarse dirt included. With
    /// andisol they're the volcanic states (`buildVolcanicSurfaceType`,
    /// `buildVolcanicMidType`), with fluvisol the atolls' (`buildSiltySurfaceType`).
    ///
    /// * `top`: Whether it's the top state (grass, snow) or the one under it (dirt, ice).
    /// * `soil`: The soil.
    /// * `dry`: What's there where it's too dry or cold for soil: gravel or sand.
    /// * `c`: The block and its climate.
    ///
    /// Returns the block.
    pub fn single_soil(
        &self,
        top: bool,
        soil: Soil,
        dry: TerrainBlock,
        c: &SoilContext,
    ) -> TerrainBlock {
        let r = self.region(c);
        let coarse = T::Soil(SoilBlock::CoarseDirt, soil);
        let ground = T::Soil(
            if top {
                SoilBlock::Grass
            } else {
                SoilBlock::Dirt
            },
            soil,
        );
        match (r.index, top) {
            (0 | 1, true) => T::Snow,
            (2, true) => pick(r.first, T::Snow, dry),
            (0, false) => T::Ice,
            (1, false) => pick(r.blob, T::Ice, dry),
            (2 | 3, _) => dry,
            (4, _) => pick(r.first, dry, coarse),
            (5, _) => coarse,
            (6, _) => pick(r.first, coarse, ground),
            _ => ground,
        }
    }

    /// A block, or snow where it's cold enough (TFC's `buildSnowableSurface`).
    ///
    /// * `block`: The block where it isn't.
    /// * `c`: The block's place and climate.
    ///
    /// Returns which.
    pub fn snowy(&self, block: TerrainBlock, c: &SoilContext) -> TerrainBlock {
        let r = self.region(c);
        match r.index {
            0 | 1 => T::Snow,
            2 => pick(r.first, T::Snow, block),
            _ => block,
        }
    }

    /// TFC's `transitioningSoil`: fluvisol by a flooding river (base groundwater over 25
    /// and the rain swinging more than 0.5 between seasons); else entisol below 16 °C,
    /// oxisol above 16.7 °C, and between them oxisol where the patch noise is positive.
    /// The temperature is the column's, not cooled for height.
    ///
    /// * `block`: Grass, dirt or mud.
    /// * `noise`: The patch noise at the column.
    /// * `c`: The block and its climate.
    fn transitioning(&self, block: SoilBlock, noise: f32, c: &SoilContext) -> TerrainBlock {
        let soil = if c.base_groundwater > 25.0 && c.rain_variance.abs() > 0.5 {
            Soil::Fluvisol
        } else if c.temperature < HOT_SOIL.0 {
            Soil::Entisol
        } else if c.temperature > HOT_SOIL.1 || noise > 0.0 {
            Soil::Oxisol
        } else {
            Soil::Entisol
        };
        T::Soil(block, soil)
    }
}

/// `a` if `first`, else `b`.
fn pick(first: bool, a: TerrainBlock, b: TerrainBlock) -> TerrainBlock {
    if first { a } else { b }
}

/// TFC's `Helpers.hash(salt, x, y, z)`: Java's long arithmetic, cut to an `int`.
///
/// * `salt`: Which hash.
/// * `x`, `y`, `z`: The block.
pub fn hash(salt: i64, x: i32, y: i32, z: i32) -> i32 {
    const PRIME_X: i64 = 501125321;
    const PRIME_Y: i64 = 1136930381;
    let h = salt ^ (x as i64).wrapping_mul(PRIME_X) ^ (y as i64).wrapping_mul(PRIME_Y) ^ z as i64;
    h.wrapping_mul(0x27d4eb2d) as i32
}

/// The average temperature at height `y` (TFC's `adjustAverageTemperatureByElevation`):
/// 1.6 °C cooler per 10 blocks above the sea, at most about 18 °C cooler; from y 0 down,
/// warming towards 15 °C at y -64, the lava's heat.
///
/// * `y`: The height (TFC y).
/// * `average`: The average temperature at sea level, °C.
pub fn temperature_at(y: i32, average: f32) -> f32 {
    const DEPTH_LEVEL: f32 = -64.0;
    const LAVA_LEVEL_TEMPERATURE: f32 = 15.0;
    if y > 0 {
        average - ((y - SEA_LEVEL_Y) as f32 * 0.16225).clamp(0.0, 17.822)
    } else {
        let t = (y as f32 - DEPTH_LEVEL) / (0.0 - DEPTH_LEVEL);
        LAVA_LEVEL_TEMPERATURE + t * (average - LAVA_LEVEL_TEMPERATURE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pos: [i32; 3], temperature: f32, rainfall: f32) -> SoilContext {
        SoilContext {
            pos,
            temperature,
            groundwater: rainfall,
            base_groundwater: 0.0,
            rain_variance: 0.0,
        }
    }

    /// What a state gives over a 32x32 patch at sea level, counted by block.
    fn census(state: SoilState, temperature: f32, rainfall: f32) -> Vec<(TerrainBlock, usize)> {
        let states = SoilStates::new();
        let mut counts: Vec<(TerrainBlock, usize)> = Vec::new();
        for x in 0..32 {
            for z in 0..32 {
                let block = states.block(state, &at([x, SEA_LEVEL_Y, z], temperature, rainfall));
                match counts.iter_mut().find(|(b, _)| *b == block) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((block, 1)),
                }
            }
        }
        counts.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
        counts
    }

    fn only(counts: &[(TerrainBlock, usize)]) -> TerrainBlock {
        assert_eq!(counts.len(), 1, "{counts:?}");
        counts[0].0
    }

    #[test]
    fn the_hash_matches_javas_long_arithmetic() {
        // Worked by hand: salt ^ x * PRIME_X ^ y * PRIME_Y ^ z, times 0x27d4eb2d, cut to
        // 32 bits.
        assert_eq!(
            hash(DITHER_SALT, 0, 0, 0),
            (729375982_i64 * 0x27d4eb2d) as i32
        );
        let expected = ((729375982_i64 ^ 501125321 ^ 1136930381 ^ 1) * 0x27d4eb2d) as i32;
        assert_eq!(hash(DITHER_SALT, 1, 1, 1), expected);
        // Negative coordinates sign-extend, as Java's int-to-long does.
        let expected = ((729375982_i64 ^ -501125321 ^ -1) * 0x27d4eb2d) as i32;
        assert_eq!(hash(DITHER_SALT, -1, 0, -1), expected);
    }

    #[test]
    fn temperate_wet_ground_is_entisol_grass_on_entisol_dirt_on_gravel() {
        let grass = T::Soil(SoilBlock::Grass, Soil::Entisol);
        assert_eq!(only(&census(SoilState::Top, 10.0, 300.0)), grass);
        assert_eq!(
            only(&census(SoilState::Mid, 10.0, 300.0)),
            T::Soil(SoilBlock::Dirt, Soil::Entisol)
        );
        assert_eq!(only(&census(SoilState::Under, 10.0, 300.0)), T::Gravel);
    }

    #[test]
    fn hot_wet_ground_is_oxisol_with_patches_of_entisol_at_the_border() {
        assert_eq!(
            only(&census(SoilState::Top, 25.0, 300.0)),
            T::Soil(SoilBlock::Grass, Soil::Oxisol)
        );
        let border = census(SoilState::Top, 16.3, 300.0);
        assert_eq!(border.len(), 2, "{border:?}");
        assert!(
            border.iter().all(|&(b, _)| matches!(
                b,
                T::Soil(SoilBlock::Grass, Soil::Oxisol | Soil::Entisol)
            ))
        );
    }

    #[test]
    fn dry_ground_runs_from_gravel_through_coarse_dirt_to_aridisol() {
        // About 60 mm: regions 3 and 4, gravel and coarse dirt.
        let driest = census(SoilState::Top, 15.0, 60.0);
        assert_eq!(driest[0].0, T::Gravel, "{driest:?}");
        // About 120 mm: regions 6 and 7, coarse dirt and aridisol grass.
        let dry = census(SoilState::Top, 15.0, 120.0);
        assert!(
            dry.iter()
                .any(|&(b, _)| b == T::Soil(SoilBlock::Grass, Soil::Aridisol)),
            "{dry:?}"
        );
        assert!(
            dry.iter().all(|&(b, _)| matches!(
                b,
                T::Soil(
                    SoilBlock::Grass | SoilBlock::CoarseDirt,
                    Soil::Aridisol | Soil::Entisol
                )
            )),
            "{dry:?}"
        );
    }

    #[test]
    fn marsh_mud_takes_the_soil_grass_would() {
        let mud = |soil| T::Soil(SoilBlock::Mud, soil);
        assert_eq!(
            only(&census(SoilState::Mud, 10.0, 300.0)),
            mud(Soil::Entisol)
        );
        assert_eq!(
            only(&census(SoilState::Mud, 25.0, 300.0)),
            mud(Soil::Oxisol)
        );
        // Wherever the top state gives grass, the mud state gives mud of the same soil,
        // and otherwise the same block: snow, gravel, coarse dirt.
        let states = SoilStates::new();
        for (temperature, rainfall) in [(-30.0, 300.0), (15.0, 60.0), (15.0, 120.0), (16.3, 300.0)]
        {
            for x in 0..16 {
                let c = at([x, SEA_LEVEL_Y, 3 * x], temperature, rainfall);
                let expected = match states.block(SoilState::Top, &c) {
                    T::Soil(SoilBlock::Grass, soil) => mud(soil),
                    other => other,
                };
                assert_eq!(states.block(SoilState::Mud, &c), expected, "{c:?}");
            }
        }
    }

    #[test]
    fn flooding_rivers_make_fluvisol_mud() {
        let states = SoilStates::new();
        let c = SoilContext {
            base_groundwater: 30.0,
            rain_variance: 0.8,
            ..at([0, SEA_LEVEL_Y, 0], 10.0, 300.0)
        };
        assert_eq!(
            states.block(SoilState::Mud, &c),
            T::Soil(SoilBlock::Mud, Soil::Fluvisol)
        );
    }

    #[test]
    fn frozen_ground_is_snow_over_ice_over_raw_rock() {
        assert_eq!(only(&census(SoilState::Top, -30.0, 300.0)), T::Snow);
        assert_eq!(only(&census(SoilState::Mid, -30.0, 300.0)), T::Ice);
        assert_eq!(only(&census(SoilState::Under, -30.0, 300.0)), T::Stone);
    }

    #[test]
    fn high_ground_is_colder() {
        assert_eq!(temperature_at(SEA_LEVEL_Y, 10.0), 10.0);
        assert!((temperature_at(SEA_LEVEL_Y + 100, 10.0) - (10.0 - 16.225)).abs() < 1e-4);
        assert!(
            (temperature_at(400, 10.0) - (10.0 - 17.822)).abs() < 1e-4,
            "at most 17.8 cooler"
        );
        // Below y 0, warming towards the lava's 15 °C.
        assert_eq!(temperature_at(-64, -20.0), 15.0);
        assert_eq!(temperature_at(0, -20.0), -20.0);
    }

    #[test]
    fn a_flooding_river_makes_fluvisol() {
        let states = SoilStates::new();
        let mut c = at([0, SEA_LEVEL_Y, 0], 10.0, 300.0);
        c.base_groundwater = 30.0;
        c.rain_variance = -0.6;
        assert_eq!(
            states.block(SoilState::Top, &c),
            T::Soil(SoilBlock::Grass, Soil::Fluvisol)
        );
    }

    #[test]
    fn single_soil_states_keep_to_their_soil() {
        let states = SoilStates::new();
        let at = |x, temperature, groundwater| SoilContext {
            pos: [x, 70, 0],
            temperature,
            groundwater,
            base_groundwater: 0.0,
            rain_variance: 0.0,
        };
        let soils = |block| T::Soil(block, Soil::Andisol);
        for x in 0..200 {
            let (wet, dry, cold) = (at(x, 15.0, 480.0), at(x, 15.0, 10.0), at(x, -25.0, 300.0));
            let state = |top, c| states.single_soil(top, Soil::Andisol, T::BlackSand, c);
            assert_eq!(state(true, &wet), soils(SoilBlock::Grass));
            assert_eq!(state(false, &wet), soils(SoilBlock::Dirt));
            assert_eq!(state(true, &dry), T::BlackSand);
            assert_eq!(state(true, &cold), T::Snow);
            assert_eq!(states.snowy(T::Gravel, &wet), T::Gravel);
            assert_eq!(states.snowy(T::Gravel, &cold), T::Snow);
        }
    }
}
