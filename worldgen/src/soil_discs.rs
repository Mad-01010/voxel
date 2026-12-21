//! TFC's soil discs (its `soil_discs` feature list), in its order:
//!
//! - **Clay** (`clay_disc` and `water_clay_disc`, TFC's `SoilDiscFeature`): blobs a few
//!   blocks across and a few deep where the dirt and grass turn to clay and clay grass of
//!   the same soil. One kind is found in wet ground anywhere, the other beside water,
//!   where it also takes in mud. Each comes "with indicator": only if the disc turned
//!   something to clay, a few clay-loving plants grow around it (see
//!   [`crate::plants::place_clay_indicators`]).
//! - **Peat** (`peat_disc`, the same feature): bigger, deeper blobs of peat in hot, very
//!   wet ground.
//! - **Powder snow** (`powder_snow`, TFC's `PowderSnowFeature`): 3D blobs where snow
//!   and ice turn to powder snow, above sea level, in the coldest places (-15 °C and
//!   below). The engine draws it with the snow texture: Minecraft's own powder snow
//!   texture isn't open source, and TFC doesn't ship one.
//! - **Rooted dirt** (`rooted_dirt`): never placed, because TFC never places it. Its
//!   climate filter is fuzzy but sets no temperature bounds, so the middle of its
//!   temperature range is `(-inf + inf) / 2`, NaN, and the fuzzy test against NaN always
//!   fails (see [`crate::coast::Climate::fits`], and the test here that shows it).
//! - **Mollisol** (`mollisol_disc`, TFC's `SoilForestAreaFeature`): not a disc but an
//!   area across the whole chunk and 3 blocks past it, where the forest is thin
//!   (density 1 or 2, blended between chunks, plus a noise), in cold wet ground: there the
//!   entisol, aridisol and oxisol become mollisol, from the surface down 7 blocks.
//!
//! Before them, by rivers and in lakes, come the **ore deposits** (TFC's `ore_deposits` list,
//! [`place_ore_deposits`]), which are the same feature: blobs of gravel with copper, tin,
//! silver or gold in it, on the bed or buried in the rock.
//!
//! The forest's soil areas are here too, though the forest places them, not the
//! `soil_discs` list ([`crate::trees::forest::place_forest`]): duff ([`DUFF_AREA`]),
//! podzol ([`PODZOL_AREA`]) and alfisol ([`ALFISOL_AREA`]), each where the forest is
//! thick.
//!
//! Each feature has its own random numbers ([`disc_rng`]), as each of TFC's placed
//! features does.
//!
//! Depends on the chunk types, placements, climate and forest types only, not on the
//! generator.

use std::sync::OnceLock;

use crate::{
    biome::Biome,
    biome_noise::{clamped_map, simplex},
    features::{Condition, Ground, Placement, Placements, SoilChange, Step},
    fill::{SEA_LEVEL_Y, TerrainBlock},
    noise::{Noise2D, OpenSimplex2D},
    ore::Deposit,
    placement::feature_rng,
    rng::Rng,
    soil::{Soil, SoilBlock},
    soil_surface::temperature_at,
    surface::ChunkClimate,
    veins::{Metaballs2D, Metaballs3D},
};

/// Whether a biome has soil discs (TFC's `in_biome/soil_discs` lists): every biome with
/// land features, so not the open sea, shores, dunes, flats or ice sheets.
///
/// * `biome`: The biome.
pub fn has_soil_discs(biome: Biome) -> bool {
    use Biome::*;
    !matches!(
        biome,
        CoastalDunes
            | DeepOcean
            | DeepOceanAtolls
            | DeepOceanTrench
            | DuneSea
            | GuanoIsland
            | IceSheet
            | IceSheetMountains
            | IceSheetOceanic
            | IceSheetOceanicMountains
            | IceSheetShieldVolcano
            | IceSheetTuyas
            | IceSheetVolcanicMountains
            | IceSheetVolcanicOceanicMountains
            | MudFlats
            | Ocean
            | OceanAtolls
            | OceanReef
            | OceanRidge
            | OldShieldVolcanoShore
            | RockyShores
            | SaltFlats
            | ShieldVolcanoShore
            | Shore
            | SubglacialLake
            | TidalFlats
    )
}

/// One kind of soil disc: its placed feature and its `SoilDiscConfig`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiscKind {
    /// One chunk in this many tries one.
    pub rarity: u32,
    /// The radius is from `min_radius` to `max_radius - 1`.
    pub min_radius: i32,
    pub max_radius: i32,
    /// How far above and below the surface it reaches.
    pub height: i32,
    /// What it turns the soil into (its config's block map).
    pub change: SoilChange,
    /// The least average groundwater (mm) at its centre, if it needs any.
    pub min_groundwater: Option<f32>,
    /// The least temperature (°C, cooled for the centre's height) there, if it needs any.
    pub min_temperature: Option<f32>,
    /// How near water must be (TFC's `near_fluid`), if it must.
    pub near_water: Option<i32>,
    /// Whether clay indicator plants follow it (TFC's `..._with_indicator`).
    pub indicators: bool,
}

/// TFC's `clay_disc_with_indicator`: in wet ground (175 mm and up).
pub const CLAY_DISC: DiscKind = DiscKind {
    rarity: 20,
    min_radius: 3,
    max_radius: 5,
    height: 3,
    change: SoilChange::Clay { mud: false },
    min_groundwater: Some(175.0),
    min_temperature: None,
    near_water: None,
    indicators: true,
};

/// TFC's `water_clay_disc_with_indicator`: within 4 blocks of water.
pub const WATER_CLAY_DISC: DiscKind = DiscKind {
    rarity: 10,
    min_radius: 2,
    max_radius: 3,
    height: 2,
    change: SoilChange::Clay { mud: true },
    min_groundwater: None,
    min_temperature: None,
    near_water: Some(4),
    indicators: true,
};

/// TFC's `peat_disc`: in hot (12 °C and up), very wet (350 mm and up) ground.
pub const PEAT_DISC: DiscKind = DiscKind {
    rarity: 40,
    min_radius: 5,
    max_radius: 9,
    height: 7,
    change: SoilChange::Peat,
    min_groundwater: Some(350.0),
    min_temperature: Some(12.0),
    near_water: None,
    indicators: false,
};

/// The discs, in TFC's order, with their feature numbers for [`disc_rng`].
pub const DISCS: [(u64, DiscKind); 3] = [(0, CLAY_DISC), (1, WATER_CLAY_DISC), (2, PEAT_DISC)];

/// [`disc_rng`]'s feature number for powder snow (after the discs).
pub const POWDER_SNOW_FEATURE: u64 = 3;

/// [`disc_rng`]'s feature number for the mollisol area (after powder snow, 3, and rooted
/// dirt, 4, in TFC's order).
pub const MOLLISOL_FEATURE: u64 = 5;

/// Salt for the soil discs' random numbers.
const DISCS_SALT: u64 = 0x736f_696c_6469_7363; // "soildisc"

/// The random numbers for one of a chunk's soil disc features (TFC seeds each feature
/// separately). Its clay indicators carry on from the same numbers, as in TFC.
///
/// * `seed`: The world seed.
/// * `feature`: Which feature, numbered in TFC's `soil_discs` order: 0 for
///   [`CLAY_DISC`], 1 for [`WATER_CLAY_DISC`], 2 for [`PEAT_DISC`],
///   [`POWDER_SNOW_FEATURE`], 4 rooted dirt, [`MOLLISOL_FEATURE`].
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
pub fn disc_rng(seed: u64, feature: u64, chunk_x: i32, chunk_z: i32) -> Rng {
    Rng::from_parts(&[
        seed,
        DISCS_SALT,
        feature,
        chunk_x as u32 as u64,
        chunk_z as u32 as u64,
    ])
}

/// Maybe one soil disc, as [`Step::SoilDiscs`] placements with [`Condition::Soil`].
///
/// 1. One chance in `rarity`; then a random column in the chunk, and the first block
///    above its ground or water ([`Ground::world_surface`]).
/// 2. If it needs groundwater or warmth, the column's average groundwater and its
///    temperature at that height must be at least that (TFC's `climate` placement); if
///    it needs water, there must be some within `near_water` across and up to
///    `near_water` down.
/// 3. `radius = min_radius + below(max_radius - min_radius)`; a 2D blob
///    `Metaballs2D::new(fork, 2 * radius)` from a fork of the random numbers.
/// 4. Every column within `radius` inside the blob, x then z, and every block from
///    `height` below the centre to `height` above: a placement (after a roll for TFC's
///    `integrity`, which is 1 for clay and peat, so always passes).
///
/// * `out`: Where it goes.
/// * `ground`: The ground around the chunk.
/// * `climate`: The chunk's climate.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `kind`: Which disc.
/// * `rng`: Its random numbers.
///
/// Returns the disc's centre if it turned anything (TFC then places a clay disc's
/// indicators there), else `None`. Whether it did can only be told for certain in this
/// chunk; in the next one over, it's taken to if the ground there is within its
/// height.
pub fn place_soil_disc(
    out: &mut Placements,
    ground: &impl Ground,
    climate: &ChunkClimate,
    (chunk_x, chunk_z): (i32, i32),
    kind: DiscKind,
    rng: &mut Rng,
) -> Option<[i32; 3]> {
    if !rng.one_in(kind.rarity) {
        return None;
    }
    let x = 16 * chunk_x + rng.below(16) as i32;
    let z = 16 * chunk_z + rng.below(16) as i32;
    let y = ground.world_surface(x, z);
    let column = climate.at(x, z);
    if let Some(least) = kind.min_groundwater
        && column.average_groundwater() < least
    {
        return None;
    }
    if let Some(least) = kind.min_temperature
        && temperature_at(y, column.temperature) < least
    {
        return None;
    }
    if let Some(reach) = kind.near_water
        && !near_water(ground, [x, y, z], reach)
    {
        return None;
    }
    let shape = DiscShape {
        min_radius: kind.min_radius,
        max_radius: kind.max_radius,
        height: kind.height,
        integrity: 1.0,
    };
    fill_disc(out, ground, [x, y, z], shape, kind.change, rng).then_some([x, y, z])
}

/// The shape of a disc (TFC's `SoilDiscConfig`, but its block map).
#[derive(Clone, Copy, Debug, PartialEq)]
struct DiscShape {
    /// The radius is from `min_radius` to `max_radius - 1`.
    min_radius: i32,
    max_radius: i32,
    /// How far above and below its centre it reaches.
    height: i32,
    /// The chance each block in it is turned.
    integrity: f64,
}

/// One disc (TFC's `SoilDiscFeature`): steps 3 and 4 of [`place_soil_disc`].
///
/// * `out`: Where it goes.
/// * `ground`: The ground around the chunk.
/// * `centre`: Its centre.
/// * `shape`: How big it is.
/// * `change`: What it turns blocks into.
/// * `rng`: Its random numbers.
///
/// Returns whether it turned anything, as far as can be told.
fn fill_disc(
    out: &mut Placements,
    ground: &impl Ground,
    [x, y, z]: [i32; 3],
    shape: DiscShape,
    change: SoilChange,
    rng: &mut Rng,
) -> bool {
    let radius = if shape.max_radius > shape.min_radius {
        shape.min_radius + rng.below((shape.max_radius - shape.min_radius) as u32) as i32
    } else {
        shape.min_radius
    };
    let mut fork = Rng::from_parts(&[rng.next_u64(), rng.next_u64()]);
    let blob = Metaballs2D::new(&mut fork, 2 * radius);
    // The placement's block is ignored: the change says what each block becomes.
    let block = match change {
        SoilChange::Peat => TerrainBlock::Peat,
        _ => TerrainBlock::Soil(SoilBlock::Clay, Soil::Entisol),
    };
    let mut turned = false;
    for dx in -radius..=radius {
        for dz in -radius..=radius {
            if !blob.contains(dx as f64, dz as f64) {
                continue;
            }
            let (bx, bz) = (x + dx, z + dz);
            for by in y - shape.height..=y + shape.height {
                if rng.next_f64() >= shape.integrity {
                    continue;
                }
                turned |= match ground.block(bx, by, bz) {
                    Some(there) => change.turn(there).is_some(),
                    None => ground.height(bx, bz) == by,
                };
                out.push(
                    Step::SoilDiscs,
                    Placement {
                        pos: [bx, by, bz],
                        block,
                        condition: Condition::Soil(change),
                    },
                );
            }
        }
    }
    turned
}

/// Whether a biome has ore deposits (the `in_biome/soil_discs` lists with TFC's
/// `ore_deposits` in them): the lakes that have rivers. The river biome has them too, but
/// isn't on the biome map ([`crate::fill::ChunkGenerator::river_nearby`]).
///
/// * `biome`: The biome.
pub fn has_ore_deposits(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        Lake | MeltwaterLake
            | OceanicMountainLake
            | RiftLake
            | River
            | TowerKarstLake
            | VolcanicOceanicMountainLake
    )
}

/// The ore deposits of a chunk by a river or lake (TFC's `ore_deposits` list), as
/// [`Step::SoilDiscs`] placements: copper, tin, silver and gold in turn, each
///
/// - in the gravel of the bed (`<ore>_deposit`): one chance in 12, at the ground of a
///   random column, 1 or 2 blocks in radius and reaching 2 up and down;
/// - in the rock under it (`<ore>_deep_deposit`): one chance in 24, at a height from 40 to
///   63, 3 to 9 in radius and reaching 3.
///
/// A tenth of their blocks are left as they were. Each has its own random numbers.
///
/// Departure: TFC places these before most of the other features; here the veins' ore is
/// in the rock already. A deposit leaves ore alone, so one can have a little in it.
///
/// * `out`: Where they go.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `seed`: The world seed.
/// * `by_water`: Whether a river or a lake with deposits is near the chunk. Only asked if
///   a deposit comes up, since it takes some working out.
pub fn place_ore_deposits(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    seed: u64,
    by_water: &dyn Fn() -> bool,
) {
    let mut near = None;
    for (deposit, names) in DEPOSITS {
        for (name, deep) in names.into_iter().zip([false, true]) {
            let rng = &mut feature_rng(seed, name, chunk_x, chunk_z);
            if !rng.one_in(if deep { 24 } else { 12 }) || !*near.get_or_insert_with(by_water) {
                continue;
            }
            let x = 16 * chunk_x + rng.below(16) as i32;
            let z = 16 * chunk_z + rng.below(16) as i32;
            let (y, shape) = if deep {
                let shape = DiscShape {
                    min_radius: 3,
                    max_radius: 10,
                    height: 3,
                    integrity: 0.9,
                };
                (40 + rng.below(24) as i32, shape)
            } else {
                let shape = DiscShape {
                    min_radius: 1,
                    max_radius: 3,
                    height: 2,
                    integrity: 0.9,
                };
                (ground.height(x, z) + 1, shape)
            };
            let change = SoilChange::Deposit { deposit, deep };
            fill_disc(out, ground, [x, y, z], shape, change, rng);
        }
    }
}

/// Each deposit's two features, in TFC's order: the bed's and the deep one.
const DEPOSITS: [(Deposit, [&str; 2]); 4] = [
    (
        Deposit::NativeCopper,
        ["native_copper_deposit", "native_copper_deep_deposit"],
    ),
    (
        Deposit::Cassiterite,
        ["cassiterite_deposit", "cassiterite_deep_deposit"],
    ),
    (
        Deposit::NativeSilver,
        ["native_silver_deposit", "native_silver_deep_deposit"],
    ),
    (
        Deposit::NativeGold,
        ["native_gold_deposit", "native_gold_deep_deposit"],
    ),
];

/// Maybe a drift of powder snow (TFC's placed `powder_snow` and its `PowderSnowFeature`),
/// as [`Step::SoilDiscs`] placements with [`Condition::Soil`].
///
/// 1. One chance in 2; then a random column in the chunk, and the first block above its
///    ground or water ([`Ground::world_surface`]).
/// 2. TFC's `climate` placement there: -15 °C or colder, cooled for that height.
/// 3. `size = 6 + below(4)`; a 3D blob [`Metaballs3D::with`]`(fork, 6, 8, -0.15 * size,
///    0.4 * size, 0.3 * size)` from a fork of the random numbers: 6 or 7 balls, a few of
///    them negative, carving hollows into it.
/// 4. Every block within `size` of the centre on each axis (x, then y, then z) that's
///    inside the blob and above sea level (where water can't flood back in): a
///    placement, which turns snow or ice there to powder snow ([`SoilChange::PowderSnow`]).
///
/// * `out`: Where it goes.
/// * `ground`: The ground around the chunk.
/// * `climate`: The chunk's climate.
/// * `chunk`: The chunk, in chunks.
/// * `rng`: Its random numbers ([`disc_rng`] with [`POWDER_SNOW_FEATURE`]).
///
/// Returns whether it placed a drift (whatever was under it).
pub fn place_powder_snow(
    out: &mut Placements,
    ground: &impl Ground,
    climate: &ChunkClimate,
    (chunk_x, chunk_z): (i32, i32),
    rng: &mut Rng,
) -> bool {
    if !rng.one_in(2) {
        return false;
    }
    let x = 16 * chunk_x + rng.below(16) as i32;
    let z = 16 * chunk_z + rng.below(16) as i32;
    let y = ground.world_surface(x, z);
    if temperature_at(y, climate.at(x, z).temperature) > -15.0 {
        return false;
    }
    let size = 6 + rng.below(4) as i32;
    let mut fork = Rng::from_parts(&[rng.next_u64(), rng.next_u64()]);
    let s = size as f64;
    let blob = Metaballs3D::with(&mut fork, 6, 8, -0.15 * s, 0.4 * s, 0.3 * s);
    for dx in -size..=size {
        for dy in -size..=size {
            for dz in -size..=size {
                if blob.inside(dx as f64, dy as f64, dz as f64) && y + dy > SEA_LEVEL_Y {
                    out.push(
                        Step::SoilDiscs,
                        Placement {
                            pos: [x + dx, y + dy, z + dz],
                            block: TerrainBlock::PowderSnow,
                            condition: Condition::Soil(SoilChange::PowderSnow),
                        },
                    );
                }
            }
        }
    }
    true
}

/// One of TFC's soil areas (its `SoilForestAreaConfig`): where the forest's density,
/// blended across the chunk and roughened with a noise, falls in a range, the soil
/// changes from the surface down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoilArea {
    /// The forest densities it covers: from `min_forest - 0.25` (none) to
    /// `max_forest + 0.25` (all), with half at the middle.
    pub min_forest: i32,
    pub max_forest: i32,
    /// How far below the surface it reaches (TFC's `height`).
    pub depth: u8,
    /// The noise's frequency: blocks are multiplied by this (in single precision, as
    /// TFC does) before sampling it.
    pub spread: f32,
    /// How strongly the noise roughens the forest density.
    pub noise_scale: f32,
    /// Whether it goes where the forest is *thinner* than the range instead.
    pub inverted: bool,
    /// What it turns the soil into.
    pub change: SoilChange,
}

/// TFC's `mollisol_disc`: grassland soil where the forest is thin (density 2 or less,
/// fading out between 1 and 2).
pub const MOLLISOL_AREA: SoilArea = SoilArea {
    min_forest: 1,
    max_forest: 2,
    depth: 7,
    spread: 0.05,
    noise_scale: 1.0,
    inverted: true,
    change: SoilChange::Mollisol,
};

/// TFC's `duff_disc`: the forest floor's litter, where the forest is thick (the
/// blended density plus the noise reaching 3, the middle of 1.75 to 4.25). Only placed
/// by forests (see [`crate::trees::forest::place_forest`]).
pub const DUFF_AREA: SoilArea = SoilArea {
    min_forest: 2,
    max_forest: 4,
    depth: 7,
    spread: 0.05,
    noise_scale: 1.0,
    inverted: false,
    change: SoilChange::Duff,
};

/// TFC's `podzol_disc`: conifer forest soil, where the forest is thick (density plus
/// noise reaching 2.5). Only placed by forests.
pub const PODZOL_AREA: SoilArea = SoilArea {
    min_forest: 2,
    max_forest: 3,
    depth: 7,
    spread: 0.05,
    noise_scale: 1.0,
    inverted: false,
    change: SoilChange::Podzol,
};

/// TFC's `alfisol_disc`: broadleaf forest soil, where the forest is thick (density plus
/// noise reaching 2.5). Only placed by forests.
pub const ALFISOL_AREA: SoilArea = SoilArea {
    min_forest: 2,
    max_forest: 3,
    depth: 7,
    spread: 0.05,
    noise_scale: 1.0,
    inverted: false,
    change: SoilChange::Alfisol,
};

/// TFC's `SoilForestAreaFeature.noise`, a fixed-seed noise shared by every world.
fn area_noise() -> &'static OpenSimplex2D {
    static NOISE: OnceLock<OpenSimplex2D> = OnceLock::new();
    NOISE.get_or_init(|| simplex(913703, 0))
}

/// TFC's `polynomialHelper`: the smoothstep `3x² - 2x³`, which eases from 0 to 1 with
/// a flat start and end.
fn smoothstep(x: f64) -> f64 {
    3.0 * x * x - 2.0 * x * x * x
}

/// Maybe the mollisol area (TFC's placed `mollisol_disc`), as [`Step::SoilDiscs`]
/// placements with [`Condition::SoilColumn`].
///
/// 1. A random column in the chunk, and the first block above its ground or water.
///    (TFC's `count: 2` comes after its `in_square`, so both copies share this one
///    column and this one climate check; the second would change nothing.)
/// 2. TFC's `climate` placement there: -9 to 3 °C (cooled for the height), at least
///    250 mm of rain (`ignore_rivers`: the rainfall, not the groundwater), and the
///    chunk's forest density at most 3.
/// 3. The area: see [`place_soil_area`].
///
/// * `out`: Where it goes.
/// * `ground`: The ground around the chunk.
/// * `climate`: The chunk's climate.
/// * `chunk`: The chunk, in chunks.
/// * `forest`: The forest density of the 3x3 chunks around it, `[dx + 1][dz + 1]`.
/// * `rng`: Its random numbers ([`disc_rng`] with [`MOLLISOL_FEATURE`]).
///
/// Returns whether it placed the area.
pub fn place_mollisol(
    out: &mut Placements,
    ground: &impl Ground,
    climate: &ChunkClimate,
    (chunk_x, chunk_z): (i32, i32),
    forest: [[u8; 3]; 3],
    rng: &mut Rng,
) -> bool {
    let x = 16 * chunk_x + rng.below(16) as i32;
    let z = 16 * chunk_z + rng.below(16) as i32;
    let y = ground.world_surface(x, z);
    let column = climate.at(x, z);
    let temperature = temperature_at(y, column.temperature);
    let fits = (-9.0..=3.0).contains(&temperature) && column.rainfall >= 250.0 && forest[1][1] <= 3;
    if fits {
        place_soil_area(
            out,
            ground,
            (chunk_x, chunk_z),
            forest,
            MOLLISOL_AREA,
            Step::SoilDiscs,
        );
    }
    fits
}

/// A soil area over a chunk and 3 blocks past each side (TFC's
/// `SoilForestAreaFeature.place`):
///
/// 1. Each corner of the chunk gets the average forest density of the 4 chunks that
///    meet there; across the chunk the density is blended between them with
///    [`smoothstep`] on each axis (columns past the edge take the edge's value).
/// 2. Each column adds the noise (`noise(x * spread, z * spread) * noise_scale`), and
///    maps that from `min_forest - 0.25`..`max_forest + 0.25` to 0..1, clamped; flipped
///    if the area is `inverted`.
/// 3. Past the chunk's edge, that fades over 4 blocks into `0.5 - |noise(x, z)|` (the
///    noise at the bare block coordinates, so a fine speckle), across x then z.
/// 4. Where it's at least 0.5, a [`Condition::SoilColumn`] placement on the column's
///    surface ([`Ground::height`], TFC's `OCEAN_FLOOR_WG` less one).
///
/// * `out`: Where it goes.
/// * `ground`: The ground around the chunk.
/// * `chunk`: The chunk, in chunks.
/// * `forest`: The forest density of the 3x3 chunks around it, `[dx + 1][dz + 1]`.
/// * `area`: Which area.
/// * `step`: When its placements apply: the step of the TFC feature placing it.
pub fn place_soil_area(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    forest: [[u8; 3]; 3],
    area: SoilArea,
    step: Step,
) {
    let noise = area_noise();
    let d = |dx: usize, dz: usize| forest[dx][dz] as i32;
    let (centre, west, east, north, south) = (d(1, 1), d(0, 1), d(2, 1), d(1, 0), d(1, 2));
    let d00 = 0.25 * (centre + west + north + d(0, 0)) as f64;
    let d10 = 0.25 * (centre + east + north + d(2, 0)) as f64;
    let d01 = 0.25 * (centre + west + south + d(0, 2)) as f64;
    let d11 = 0.25 * (centre + east + south + d(2, 2)) as f64;
    let delta_x = d10 - d00;
    let delta_z = d01 - d00;
    let delta_xz = d00 - d10 - d01 + d11;
    let (x0, z0) = (16 * chunk_x, 16 * chunk_z);
    let low = area.min_forest as f64 - 0.25;
    let high = area.max_forest as f64 + 0.25;
    for dx in -3..=18 {
        let dxc = dx.clamp(0, 15);
        let var_x = smoothstep(dxc as f64 * (1.0 / 15.0));
        let term_x = delta_x * var_x;
        for dz in -3..=18 {
            let dzc = dz.clamp(0, 15);
            let var_z = smoothstep(dzc as f64 * (1.0 / 15.0));
            let density = d00 + term_x + delta_z * var_z + delta_xz * var_x * var_z;
            let (x, z) = (x0 + dx, z0 + dz);
            // TFC multiplies an int by a float here, so in single precision.
            let blob = noise.get(
                (x as f32 * area.spread) as f64,
                (z as f32 * area.spread) as f64,
            ) * area.noise_scale as f64;
            let mut soil = clamped_map(density + blob, low, high, 0.0, 1.0);
            if area.inverted {
                soil = 1.0 - soil;
            }
            if dxc != dx || dzc != dz {
                let edge = 0.5 - noise.get(x as f64, z as f64).abs();
                if dxc != dx {
                    soil = clamped_map((dxc - dx).abs() as f64, 0.0, 4.0, soil, edge);
                }
                if dzc != dz {
                    soil = clamped_map((dzc - dz).abs() as f64, 0.0, 4.0, soil, edge);
                }
            }
            if soil >= 0.5 {
                out.push(
                    step,
                    Placement {
                        pos: [x, ground.height(x, z), z],
                        // Ignored: the change says what each block becomes.
                        block: TerrainBlock::Soil(SoilBlock::Dirt, Soil::Mollisol),
                        condition: Condition::SoilColumn {
                            change: area.change,
                            depth: area.depth,
                        },
                    },
                );
            }
        }
    }
}

/// Whether there's water within `reach` of `pos` across, and from its level to `reach`
/// below (TFC's `NearFluidPlacement`).
fn near_water(ground: &impl Ground, [x, y, z]: [i32; 3], reach: i32) -> bool {
    (-reach..=reach).any(|dx| {
        (-reach..=reach).any(|dz| (0..=reach).any(|down| ground.water(x + dx, y - down, z + dz)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluid::Fluid;
    use crate::{coast::Climate, features::clay_of};
    use crate::{
        features::apply,
        fill::{MIN_Y, SEA_LEVEL_Y, TerrainChunk},
        rock::Rock,
        surface::ColumnClimate,
    };

    /// A chunk of entisol: grass at `height`, dirt under it to 10 below, with its
    /// columns at `x >= wet_from` sunk just under sea level (mud under one block of
    /// water).
    fn land(height: i32, wet_from: usize) -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                let top = if x >= wet_from {
                    SEA_LEVEL_Y - 2
                } else {
                    height
                };
                for y in top - 10..top {
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::DIRT);
                }
                let surface = if x >= wet_from {
                    TerrainBlock::Soil(SoilBlock::Mud, Soil::Oxisol)
                } else {
                    TerrainBlock::GRASS
                };
                chunk.set(x, (top - MIN_Y) as usize, z, surface);
                for y in top + 1..SEA_LEVEL_Y {
                    chunk.set(
                        x,
                        (y - MIN_Y) as usize,
                        z,
                        TerrainBlock::Water(Fluid::Fresh),
                    );
                }
                chunk.set_height(x, z, top);
            }
        }
        chunk
    }

    /// The ground of one chunk, with nothing known past it.
    struct Only<'a>(&'a TerrainChunk);

    impl Ground for Only<'_> {
        fn height(&self, x: i32, z: i32) -> i32 {
            self.0
                .height(x.clamp(0, 15) as usize, z.clamp(0, 15) as usize)
        }
        fn solid(&self, x: i32, y: i32, z: i32) -> bool {
            y <= self.height(x, z)
        }
        fn fluid(&self, x: i32, y: i32, z: i32) -> Option<crate::fluid::Fluid> {
            match self.block(x, y, z) {
                Some(TerrainBlock::Water(fluid)) => Some(fluid),
                _ => None,
            }
        }
        fn block(&self, x: i32, y: i32, z: i32) -> Option<TerrainBlock> {
            ((0..16).contains(&x) && (0..16).contains(&z))
                .then(|| self.0.get(x as usize, (y - MIN_Y) as usize, z as usize))
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Granite
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            SEA_LEVEL_Y as f64
        }
    }

    #[test]
    fn a_deposit_turns_its_own_kind_of_rock_and_nothing_else() {
        use crate::rock::RockForm;
        let deposit = Deposit::NativeGold;
        let of = |form| TerrainBlock::Rock(Rock::Shale, form);
        let gold = Some(of(RockForm::Deposit(deposit)));
        for (deep, takes, leaves) in [
            (false, RockForm::Gravel, RockForm::Raw),
            (true, RockForm::Raw, RockForm::Gravel),
        ] {
            let change = SoilChange::Deposit { deposit, deep };
            assert_eq!(change.turn(of(takes)), gold);
            assert_eq!(change.turn(of(leaves)), None);
            assert_eq!(change.turn(TerrainBlock::DIRT), None);
        }
    }

    #[test]
    fn ore_deposits_lie_on_the_bed_and_in_the_rock_by_water_only() {
        use crate::rock::RockForm;
        let rock = |form| TerrainBlock::Rock(Rock::Shale, form);
        let mut chunk = TerrainChunk::new();
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
            chunk.set_height(x, z, 60);
            for y in 0..=(60 - MIN_Y) as usize {
                let gravel = y > (56 - MIN_Y) as usize;
                let form = if gravel {
                    RockForm::Gravel
                } else {
                    RockForm::Raw
                };
                chunk.set(x, y, z, rock(form));
            }
        }
        let (mut bed, mut deep, mut asked) = (0, 0, 0);
        for seed in 0..200 {
            let mut dry = Placements::new(0, 0);
            place_ore_deposits(&mut dry, &Only(&chunk), (0, 0), seed, &|| false);
            assert!(dry.step(Step::SoilDiscs).is_empty(), "no water near");
            let mut out = Placements::new(0, 0);
            let count = std::cell::Cell::new(0);
            place_ore_deposits(&mut out, &Only(&chunk), (0, 0), seed, &|| {
                count.set(count.get() + 1);
                true
            });
            assert!(count.get() <= 1, "asked once at most");
            asked += count.get();
            let mut after = chunk.clone();
            apply(&mut after, 0, 0, &[&out]);
            for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
                for y in 30..=60 {
                    let at = (y - MIN_Y) as usize;
                    if let TerrainBlock::Rock(_, RockForm::Deposit(_)) = after.get(x, at, z) {
                        // Gravel from 57 up, raw rock below.
                        *(if y > 56 { &mut bed } else { &mut deep }) += 1;
                        assert!((37..=56).contains(&y) || y >= 59, "at {y}");
                    }
                }
            }
        }
        assert!(bed > 0 && deep > bed, "bed {bed}, deep {deep}");
        assert!(
            (40..170).contains(&asked),
            "only when one comes up: {asked}"
        );
    }

    fn wet() -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature: 10.0,
            rainfall: 300.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        })
    }

    fn dry() -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature: 10.0,
            rainfall: 100.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        })
    }

    /// Tries seeds until a disc goes in, and returns the chunk after it and its centre.
    fn first_disc(
        chunk: &TerrainChunk,
        climate: &ChunkClimate,
        kind: DiscKind,
    ) -> (TerrainChunk, [i32; 3]) {
        for seed in 0..1000 {
            let mut out = Placements::new(0, 0);
            if let Some(centre) = place_soil_disc(
                &mut out,
                &Only(chunk),
                climate,
                (0, 0),
                kind,
                &mut Rng::new(seed),
            ) {
                let mut after = chunk.clone();
                apply(&mut after, 0, 0, &[&out]);
                return (after, centre);
            }
        }
        panic!("no disc in 1000 seeds");
    }

    fn count(chunk: &TerrainChunk, test: impl Fn(TerrainBlock) -> bool) -> usize {
        let mut n = 0;
        for z in 0..16 {
            for x in 0..16 {
                for y in 0..crate::fill::WORLD_HEIGHT {
                    n += test(chunk.get(x, y, z)) as usize;
                }
            }
        }
        n
    }

    #[test]
    fn a_clay_disc_turns_grass_and_dirt_to_clay_of_the_same_soil() {
        let (after, [_, y, _]) = first_disc(&land(70, 16), &wet(), CLAY_DISC);
        assert_eq!(y, 71, "centred on the first block above the grass");
        let clay_grass = count(&after, |b| {
            b == TerrainBlock::Soil(SoilBlock::ClayGrass, Soil::Entisol)
        });
        let clay = count(&after, |b| {
            b == TerrainBlock::Soil(SoilBlock::Clay, Soil::Entisol)
        });
        assert!(clay_grass > 5, "{clay_grass}");
        // From 3 below the centre: the grass at 70, then dirt at 69 and 68.
        assert_eq!(
            clay,
            2 * clay_grass,
            "two layers of clay under each clay grass"
        );
    }

    #[test]
    fn dry_ground_gets_no_clay_discs() {
        for seed in 0..500 {
            let mut out = Placements::new(0, 0);
            let disc = place_soil_disc(
                &mut out,
                &Only(&land(70, 16)),
                &dry(),
                (0, 0),
                CLAY_DISC,
                &mut Rng::new(seed),
            );
            assert!(disc.is_none() && out.is_empty());
        }
    }

    #[test]
    fn water_clay_discs_need_water_nearby_and_take_the_mud() {
        // All dry land: never.
        for seed in 0..500 {
            let mut out = Placements::new(0, 0);
            let disc = place_soil_disc(
                &mut out,
                &Only(&land(70, 16)),
                &wet(),
                (0, 0),
                WATER_CLAY_DISC,
                &mut Rng::new(seed),
            );
            assert!(disc.is_none());
        }
        // All under shallow water: the (oxisol) mud floor turns to clay of the same soil.
        // (A disc only reaches 2 below the water's surface, so deeper floors keep their
        // mud.)
        let (after, _) = first_disc(&land(70, 0), &wet(), WATER_CLAY_DISC);
        assert!(
            count(&after, |b| b
                == TerrainBlock::Soil(SoilBlock::Clay, Soil::Oxisol))
                > 0
        );
    }

    #[test]
    fn clay_discs_leave_everything_else_alone() {
        assert_eq!(clay_of(TerrainBlock::Stone, true), None);
        assert_eq!(clay_of(TerrainBlock::MUD, false), None);
        assert_eq!(
            clay_of(TerrainBlock::Soil(SoilBlock::Mud, Soil::Andisol), true),
            Some(TerrainBlock::Soil(SoilBlock::Clay, Soil::Andisol))
        );
        assert_eq!(
            clay_of(TerrainBlock::Soil(SoilBlock::Grass, Soil::Oxisol), false),
            Some(TerrainBlock::Soil(SoilBlock::ClayGrass, Soil::Oxisol))
        );
        assert_eq!(
            clay_of(
                TerrainBlock::Soil(SoilBlock::CoarseDirt, Soil::Aridisol),
                false
            ),
            None
        );
    }

    #[test]
    fn soil_disc_biomes_are_the_ones_tfc_lists() {
        assert!(has_soil_discs(Biome::Plains));
        assert!(has_soil_discs(Biome::OceanicVolcanicArc), "TFC lists it");
        assert!(!has_soil_discs(Biome::Ocean));
        assert!(!has_soil_discs(Biome::Shore));
    }

    fn climate(temperature: f32, rainfall: f32) -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature,
            rainfall,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        })
    }

    /// A chunk of snow from y `top - 30` up to `top`, with ice for its lowest 10 blocks
    /// and stone under that.
    fn snowfield(top: i32) -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                for y in top - 40..=top {
                    let block = match top - y {
                        31.. => TerrainBlock::Stone,
                        21.. => TerrainBlock::Ice,
                        _ => TerrainBlock::Snow,
                    };
                    chunk.set(x, (y - MIN_Y) as usize, z, block);
                }
                chunk.set_height(x, z, top);
            }
        }
        chunk
    }

    /// The first drift on a snowfield, over seeds from 0: its placements.
    fn first_drift(field: &TerrainChunk) -> Placements {
        for seed in 0..100 {
            let mut out = Placements::new(0, 0);
            if place_powder_snow(
                &mut out,
                &Only(field),
                &climate(-25.0, 100.0),
                (0, 0),
                &mut Rng::new(seed),
            ) {
                return out;
            }
        }
        panic!("no drift in 100 seeds");
    }

    #[test]
    fn powder_snow_drifts_only_where_it_is_bitterly_cold() {
        for seed in 0..200 {
            let mut out = Placements::new(0, 0);
            let placed = place_powder_snow(
                &mut out,
                &Only(&snowfield(80)),
                &climate(-5.0, 100.0),
                (0, 0),
                &mut Rng::new(seed),
            );
            assert!(!placed && out.is_empty());
        }
        // About half the chunks get a drift where it's cold enough.
        let drifts = (0..200)
            .filter(|&seed| {
                place_powder_snow(
                    &mut Placements::new(0, 0),
                    &Only(&snowfield(80)),
                    &climate(-25.0, 100.0),
                    (0, 0),
                    &mut Rng::new(seed),
                )
            })
            .count();
        assert!((70..130).contains(&drifts), "{drifts}");
    }

    #[test]
    fn powder_snow_takes_only_snow_and_ice() {
        // The drift is centred on the first air above the snow, so its lower half sinks
        // into the snow and its upper half is in the air, which stays air.
        let field = snowfield(80);
        let drift = first_drift(&field);
        let mut after = field.clone();
        apply(&mut after, 0, 0, &[&drift]);
        let mut turned = 0;
        for p in drift.step(Step::SoilDiscs) {
            let [x, y, z] = p.pos;
            let (x, y, z) = (x as usize, (y - MIN_Y) as usize, z as usize);
            if !(x < 16 && z < 16) {
                continue;
            }
            match field.get(x, y, z) {
                TerrainBlock::Snow | TerrainBlock::Ice => {
                    assert_eq!(after.get(x, y, z), TerrainBlock::PowderSnow);
                    turned += 1;
                }
                other => assert_eq!(after.get(x, y, z), other),
            }
        }
        assert!(turned > 0);
        let turn = SoilChange::PowderSnow;
        assert_eq!(turn.turn(TerrainBlock::Stone), None);
        assert_eq!(turn.turn(TerrainBlock::GRASS), None);
    }

    #[test]
    fn powder_snow_stays_above_sea_level() {
        // Snow up to just under sea level: the drift centres on sea level, and its lower
        // half, where water could flood back in, is left out.
        let drift = first_drift(&snowfield(SEA_LEVEL_Y - 1));
        assert!(!drift.is_empty());
        assert!(
            drift
                .step(Step::SoilDiscs)
                .iter()
                .all(|p| p.pos[1] > SEA_LEVEL_Y)
        );
        // On high ground it reaches down into the snow.
        let drift = first_drift(&snowfield(80));
        assert!(drift.step(Step::SoilDiscs).iter().any(|p| p.pos[1] <= 80));
    }

    #[test]
    fn peat_discs_need_hot_very_wet_ground() {
        // Wet but too cool (10 °C), and hot but not wet enough (300 mm): never.
        for climate in [wet(), climate(20.0, 300.0)] {
            for seed in 0..500 {
                let mut out = Placements::new(0, 0);
                let disc = place_soil_disc(
                    &mut out,
                    &Only(&land(70, 16)),
                    &climate,
                    (0, 0),
                    PEAT_DISC,
                    &mut Rng::new(seed),
                );
                assert!(disc.is_none() && out.is_empty());
            }
        }
        // 20 °C and 400 mm: peat grass over peat, and no clay.
        let (after, _) = first_disc(&land(70, 16), &climate(20.0, 400.0), PEAT_DISC);
        assert!(count(&after, |b| b == TerrainBlock::PeatGrass) > 5);
        assert!(count(&after, |b| b == TerrainBlock::Peat) > 5);
        assert_eq!(
            count(&after, |b| matches!(
                b,
                TerrainBlock::Soil(SoilBlock::Clay, _)
            )),
            0
        );
    }

    #[test]
    fn peat_takes_dirt_mud_and_grass_of_any_soil_but_nothing_else() {
        let turn = |block, soil| SoilChange::Peat.turn(TerrainBlock::Soil(block, soil));
        for soil in Soil::ALL {
            assert_eq!(turn(SoilBlock::Dirt, soil), Some(TerrainBlock::Peat));
            assert_eq!(turn(SoilBlock::Mud, soil), Some(TerrainBlock::Peat));
            assert_eq!(turn(SoilBlock::Grass, soil), Some(TerrainBlock::PeatGrass));
            assert_eq!(turn(SoilBlock::Clay, soil), None);
            assert_eq!(turn(SoilBlock::CoarseDirt, soil), None);
        }
        assert_eq!(SoilChange::Peat.turn(TerrainBlock::Sand), None);
    }

    #[test]
    fn mollisol_takes_only_entisol_aridisol_and_oxisol() {
        for block in SoilBlock::ALL {
            for soil in Soil::ALL {
                let turned = SoilChange::Mollisol.turn(TerrainBlock::Soil(block, soil));
                // TFC's map leaves muddy roots out.
                if block != SoilBlock::MuddyRoots
                    && matches!(soil, Soil::Entisol | Soil::Aridisol | Soil::Oxisol)
                {
                    assert_eq!(turned, Some(TerrainBlock::Soil(block, Soil::Mollisol)));
                } else {
                    assert_eq!(turned, None, "{block:?} {soil:?}");
                }
            }
        }
    }

    #[test]
    fn duff_covers_the_grass_of_four_soils_only() {
        use SoilBlock::*;
        for soil in Soil::ALL {
            let litters = matches!(
                soil,
                Soil::Entisol | Soil::Aridisol | Soil::Oxisol | Soil::Alfisol
            );
            for (from, to) in [(Grass, Duff), (ClayGrass, ClayDuff)] {
                let turned = SoilChange::Duff.turn(TerrainBlock::Soil(from, soil));
                let want = litters.then_some(TerrainBlock::Soil(to, soil));
                assert_eq!(turned, want, "{from:?} {soil:?}");
            }
            for bare in [
                Dirt, CoarseDirt, Clay, Mud, Duff, ClayDuff, RootedDirt, MuddyRoots,
            ] {
                assert_eq!(SoilChange::Duff.turn(TerrainBlock::Soil(bare, soil)), None);
            }
        }
    }

    #[test]
    fn podzol_and_alfisol_take_the_soil_and_put_duff_on_its_grass() {
        use SoilBlock::*;
        let covered = |block| match block {
            Grass => Duff,
            ClayGrass => ClayDuff,
            other => other,
        };
        for (change, to, from) in [
            (
                SoilChange::Podzol,
                Soil::Podzol,
                &[Soil::Entisol, Soil::Aridisol, Soil::Oxisol, Soil::Alfisol][..],
            ),
            (
                SoilChange::Alfisol,
                Soil::Alfisol,
                &[Soil::Entisol, Soil::Aridisol, Soil::Oxisol][..],
            ),
        ] {
            for block in SoilBlock::ALL {
                for soil in Soil::ALL {
                    let turned = change.turn(TerrainBlock::Soil(block, soil));
                    let want = (from.contains(&soil) && block != MuddyRoots)
                        .then_some(TerrainBlock::Soil(covered(block), to));
                    assert_eq!(turned, want, "{change:?} {block:?} {soil:?}");
                }
            }
        }
        assert_eq!(SoilChange::Podzol.turn(TerrainBlock::Peat), None);
    }

    #[test]
    fn forest_soils_need_thicker_forest_than_mollisol_shuns() {
        let columns = |area: SoilArea, density: u8| {
            let mut out = Placements::new(0, 0);
            place_soil_area(
                &mut out,
                &Only(&land(70, 16)),
                (0, 0),
                [[density; 3]; 3],
                area,
                Step::LargeFeatures,
            );
            assert!(
                out.step(Step::SoilDiscs).is_empty(),
                "in the step asked for"
            );
            out.step(Step::LargeFeatures)
                .iter()
                .filter(|p| (0..16).contains(&p.pos[0]) && (0..16).contains(&p.pos[2]))
                .count()
        };
        // The noise moves the density by less than 1.5, so 1 is never enough for
        // podzol or alfisol (2.5) and 4 always is; duff needs 3.
        for area in [PODZOL_AREA, ALFISOL_AREA] {
            assert_eq!(columns(area, 1), 0);
            assert_eq!(columns(area, 4), 256);
        }
        assert_eq!(columns(DUFF_AREA, 1), 0);
        let some = columns(DUFF_AREA, 3);
        assert!(some > 0 && some < 256, "{some}");
    }

    #[test]
    fn rooted_dirt_never_passes_tfcs_climate_check() {
        // TFC's placed `rooted_dirt`: 100 to 350 mm, fuzzy, no temperature bounds.
        let rooted_dirt = Climate {
            temperature: (f32::NEG_INFINITY, f32::INFINITY),
            groundwater: (100.0, 350.0),
            fuzzy: true,
        };
        // The same with bounds on the temperature passes, at least in the middle.
        let bounded = Climate {
            temperature: (-20.0, 40.0),
            ..rooted_dirt
        };
        let mut rng = Rng::new(7);
        let mut passed = 0;
        for i in 0..1000 {
            let temperature = -10.0 + (i % 40) as f32;
            assert!(!rooted_dirt.fits(temperature, 225.0, 0.0, &mut rng));
            passed += bounded.fits(temperature, 225.0, 0.0, &mut rng) as usize;
        }
        assert!(passed > 100, "{passed}");
    }

    /// The columns of a chunk's soil area that land inside the chunk.
    fn area_columns(forest: [[u8; 3]; 3]) -> usize {
        let mut out = Placements::new(0, 0);
        place_soil_area(
            &mut out,
            &Only(&land(70, 16)),
            (0, 0),
            forest,
            MOLLISOL_AREA,
            Step::SoilDiscs,
        );
        out.step(Step::SoilDiscs)
            .iter()
            .filter(|p| (0..16).contains(&p.pos[0]) && (0..16).contains(&p.pos[2]))
            .count()
    }

    #[test]
    fn mollisol_covers_open_ground_and_shuns_thick_forest() {
        // No forest anywhere: every column (the noise moves the density at most 1, not
        // enough to reach the range). Old growth everywhere (density 4): none.
        assert_eq!(area_columns([[0; 3]; 3]), 256);
        assert_eq!(area_columns([[4; 3]; 3]), 0);
        // Forest to the east only: the western columns get it, the eastern don't.
        let mut out = Placements::new(0, 0);
        let east_wooded = [[0; 3], [0; 3], [4; 3]];
        place_soil_area(
            &mut out,
            &Only(&land(70, 16)),
            (0, 0),
            east_wooded,
            MOLLISOL_AREA,
            Step::SoilDiscs,
        );
        let at = |x: i32| {
            out.step(Step::SoilDiscs)
                .iter()
                .filter(|p| p.pos[0] == x && (0..16).contains(&p.pos[2]))
                .count()
        };
        assert_eq!(at(0), 16);
        assert_eq!(at(15), 0);
    }

    #[test]
    fn mollisol_needs_cold_rain_and_thin_forest() {
        let place = |climate: &ChunkClimate, centre: u8| {
            let mut forest = [[0; 3]; 3];
            forest[1][1] = centre;
            let mut out = Placements::new(0, 0);
            let placed = place_mollisol(
                &mut out,
                &Only(&land(70, 16)),
                climate,
                (0, 0),
                forest,
                &mut Rng::new(1),
            );
            assert_eq!(placed, !out.is_empty());
            placed
        };
        // At 70 the air is about 1 °C cooler than at sea level.
        assert!(place(&climate(0.0, 300.0), 0));
        assert!(!place(&climate(10.0, 300.0), 0), "too warm");
        assert!(!place(&climate(-15.0, 300.0), 0), "too cold");
        assert!(!place(&climate(0.0, 200.0), 0), "too dry");
        assert!(!place(&climate(0.0, 300.0), 4), "too wooded");
    }

    #[test]
    fn a_soil_column_turns_the_surface_and_seven_blocks_under_it() {
        let mut chunk = land(70, 16);
        let mut out = Placements::new(0, 0);
        out.push(
            Step::SoilDiscs,
            Placement {
                pos: [3, 70, 4],
                block: TerrainBlock::Air,
                condition: Condition::SoilColumn {
                    change: SoilChange::Mollisol,
                    depth: 7,
                },
            },
        );
        apply(&mut chunk, 0, 0, &[&out]);
        let at = |y: i32| chunk.get(3, (y - MIN_Y) as usize, 4);
        assert_eq!(at(70), TerrainBlock::Soil(SoilBlock::Grass, Soil::Mollisol));
        for y in 63..70 {
            assert_eq!(
                at(y),
                TerrainBlock::Soil(SoilBlock::Dirt, Soil::Mollisol),
                "{y}"
            );
        }
        assert_eq!(at(62), TerrainBlock::DIRT, "only 7 deep");
        assert_eq!(chunk.get(4, (70 - MIN_Y) as usize, 4), TerrainBlock::GRASS);
    }
}
