//! Volcanoes and the other features TFC centres on the cells of a cellular noise (its
//! `world/volcano` package): cinder cones, tuyas, tuff rings, atolls and stratovolcanoes.
//! Each kind has its own noise ([`cells::Cellular`]); a cell holds one of them if the
//! biome at its centre has that kind ([`centred_feature`]) and the cell's hash is within
//! the biome's frequency. The feature then raises (or, for a few, sets) the terrain's
//! height around the centre, and TFC's surface builders and placements use the same cells
//! to find the centre and how near it a column is.
//!
//! This module ports TFC's `CenteredFeatureNoise`, `CenteredFeatureNoiseSampler`,
//! `CenteredFeatureBlendType` and the biome settings from `TFCBiomes`, as heights:
//! `ChunkGenerator::column` raises each column with [`CentredFeatures::height`] after
//! rivers and shores, as TFC's `ChunkHeightFiller` does. Stratovolcanoes take their
//! shapes from [`variants`] (TFC's `VolcanoVariants`). The features' own surfaces are
//! built by [`crate::volcanic_surface`], from the same cells.
//!
//! It must not depend on chunks or blocks: biomes come in through a lookup by quart
//! position, so it can be used anywhere a height is.
//!
//! Java's floats are kept where TFC uses them (float literals widened to double, float
//! arithmetic in the easing), since a volcano's edge is where those roundings show.

pub mod cells;
pub mod variants;

use crate::{
    biome::Biome,
    biome_noise::{SEA_LEVEL, height_noise, rift_valley, simplex},
    layer::block_to_quart,
    noise::{Noise2D, OpenSimplex2D},
    rng::Xoroshiro,
};
use cells::{Cell, Cellular, DEFAULT_JITTER, hash_double};
use variants::{VolcanoColumn, VolcanoShapes};

/// TFC's `SEA_LEVEL_Y`, as the int TFC adds it as.
const SEA_LEVEL_Y: i32 = SEA_LEVEL as i32;

/// The kinds of centred feature, in TFC's `CenteredFeatureBlendType` order (the order
/// [`CentredFeatures::height`] asks them in).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CentredKind {
    /// Small cones of cinders (TFC's `CINDER_CONE`).
    CinderCones,
    /// Flat-topped mounds that formed under ice sheets (`TUYA`).
    Tuyas,
    /// Rings of tuff round a flat crater, like Diamond Head (`TUFF_RING`).
    TuffRings,
    /// Rings of reef round a lagoon (`ATOLL`).
    Atolls,
    /// Tall cones like Mount Fuji (`STRATOVOLCANO`).
    Stratovolcanoes,
}

impl CentredKind {
    /// Every kind, in TFC's order.
    pub const ALL: [CentredKind; 5] = [
        CentredKind::CinderCones,
        CentredKind::Tuyas,
        CentredKind::TuffRings,
        CentredKind::Atolls,
        CentredKind::Stratovolcanoes,
    ];
}

/// A biome's centred feature settings (TFC's `BiomeBuilder.cinderCones`, `tuffRings`,
/// `stratovolcanoes`, `tuyas` and `atolls`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CentredFeature {
    /// Which kind the biome has.
    pub kind: CentredKind,
    /// The fraction of cells that hold one (compared with the cell's hash).
    pub frequency: f32,
    /// Blocks above sea level the feature starts from.
    pub base_height: i32,
    /// How many blocks the feature rises.
    pub scale_height: i32,
    /// Whether it's the icy form (tuyas and stratovolcanoes under ice sheets).
    pub ice: bool,
}

/// The centred feature a biome has, if any, with TFC's settings for it (`TFCBiomes`).
///
/// * `biome`: The biome.
///
/// Returns its settings, or `None` for a biome without one.
pub fn centred_feature(biome: Biome) -> Option<CentredFeature> {
    use Biome::*;
    use CentredKind::{Atolls, CinderCones, Stratovolcanoes, TuffRings};
    let (kind, frequency, base_height, scale_height, ice) = match biome {
        OceanicVolcanicArc => (Stratovolcanoes, 0.7, -12, 200, false),
        OceanAtolls | DeepOceanAtolls => (Atolls, 1.0 / 8.0, 0, 0, false),
        RiftValley => (CinderCones, 1.0 / 7.0, 0, 28, false),
        Canyons => (CinderCones, 1.0 / 6.0, 5, 36, false),
        VolcanicMountains | VolcanicMountainLake => (Stratovolcanoes, 0.8, 12, 200, false),
        VolcanicOceanicMountains => (Stratovolcanoes, 1.0, 0, 200, false),
        VolcanicMountainIslands => (CinderCones, 1.0 / 2.0, 7, 35, false),
        VolcanicIsland | VolcanicOceanicMountainLake => (Stratovolcanoes, 0.8, 0, 200, false),
        DolineCanyons => (CinderCones, 1.0 / 6.0, 14, 30, false),
        ActiveShieldVolcano => (CinderCones, 1.0 / 6.0, 15, 25, false),
        DormantShieldVolcano => (TuffRings, 1.0 / 2.0, 0, 36, false),
        ExtinctShieldVolcano => (TuffRings, 1.0 / 2.0, 0, 26, false),
        AncientShieldVolcano => (TuffRings, 1.0 / 3.0, -16, 30, false),
        SunkenShieldVolcano => (TuffRings, 1.0 / 2.0, -8, 24, false),
        OldShieldVolcanoShore => (TuffRings, 1.0 / 3.0, -8, 26, false),
        IceSheetVolcanicMountains
        | GlaciatedVolcanicMountains
        | GlaciallyCarvedVolcanicMountains => (Stratovolcanoes, 0.8, 12, 200, true),
        IceSheetVolcanicOceanicMountains
        | GlaciatedVolcanicOceanicMountains
        | GlaciallyCarvedVolcanicOceanicMountains => (Stratovolcanoes, 0.8, 0, 200, true),
        IceSheetTuyas | IceSheetTuyasEdge => (CentredKind::Tuyas, 1.0 / 3.0, 0, 35, true),
        Tuyas => (CentredKind::Tuyas, 1.0 / 2.0, 0, 35, false),
        _ => return None,
    };
    Some(CentredFeature {
        kind,
        frequency,
        base_height,
        scale_height,
        ice,
    })
}

/// The shape of a stratovolcano (TFC's `VolcanoVariants`), picked per cell by
/// [`Stratovolcanoes::variant`] from how much room the cell has; [`variants`] gives its
/// heights.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VolcanoVariant {
    /// A crater lake with lots of colour inside (TFC's `kelimutu`).
    Kelimutu,
    /// A wide caldera holding a lake (`craterLake`).
    CraterLake,
    /// A tall, glaciated cone (`tahoma`).
    Tahoma,
    /// A plain steep cone (`fuji`).
    Fuji,
    /// The worn-down core of an old volcano (`batholith`).
    Batholith,
}

/// What every centred feature's noise can do (TFC's `CenteredFeatureNoiseSampler`).
///
/// Biomes come from `biome_at`, which gives the biome at a quart position (TFC's
/// `BiomeSourceExtension.getBiomeExtension(quartX, quartZ)`).
pub trait CentredSampler: Send + Sync {
    /// Which kind of feature this is.
    fn kind(&self) -> CentredKind;

    /// The noise whose cells hold the features (`getCellularNoise`).
    fn cells(&self) -> &Cellular;

    /// The height of the terrain at a column with this kind's feature on it
    /// (`setColumnAndSampleHeight`).
    ///
    /// * `height_in`: The height before the feature.
    /// * `x`, `z`: The column, in blocks.
    /// * `biome_at`: The biome at a quart position.
    ///
    /// Returns the new height, or `None` where the column's cell holds none (TFC's
    /// `NOT_PRESENT_RETURN`).
    fn height(
        &self,
        height_in: f64,
        x: i32,
        z: i32,
        biome_at: &dyn Fn(i32, i32) -> Biome,
    ) -> Option<f64>;

    /// How near a column is to the centre of its cell's feature, from 1 at the centre to
    /// 0 far away, or 0 if the cell holds none (`calculateEasing`).
    ///
    /// * `x`, `z`: The column, in blocks.
    /// * `frequency`: The fraction of cells holding one (see [`CentredSampler::frequency`]).
    ///
    /// Returns the easing.
    fn easing(&self, x: i32, z: i32, frequency: f32) -> f32;

    /// The centre of the feature nearest a position, at the position's height, if its
    /// cell holds one (`calculateCenter`).
    ///
    /// * `x`, `y`, `z`: The position.
    /// * `frequency`: The fraction of cells holding one.
    ///
    /// Returns the centre.
    fn centre(&self, x: i32, y: i32, z: i32, frequency: f32) -> Option<[i32; 3]> {
        let cell = self.cells().cell(f64::from(x), f64::from(z));
        rare_enough(&cell, frequency).then_some([cell.x as i32, y, cell.z as i32])
    }

    /// The stratovolcano shape a cell holds (`getVolcanoVariant`): `None` for the other
    /// kinds.
    ///
    /// * `cell`: The cell.
    ///
    /// Returns the variant.
    fn variant(&self, _cell: &Cell) -> Option<VolcanoVariant> {
        None
    }

    /// The biome at the centre of a column's cell (`getCenterBiome`).
    ///
    /// * `x`, `z`: The column, in blocks.
    /// * `biome_at`: The biome at a quart position.
    ///
    /// Returns the biome.
    fn centre_biome(&self, x: i32, z: i32, biome_at: &dyn Fn(i32, i32) -> Biome) -> Biome {
        let cell = self.cells().cell(f64::from(x), f64::from(z));
        biome_at_centre(&cell, biome_at)
    }

    /// Whether a biome has this kind of feature at all (`isValidBiome`).
    ///
    /// * `biome`: The biome.
    ///
    /// Returns whether it does.
    fn is_valid(&self, biome: Biome) -> bool {
        centred_feature(biome).is_some_and(|f| f.kind == self.kind())
    }

    /// The fraction of cells holding this kind's feature in a biome
    /// (`getFrequency`, the biome's `centeredFeatureFrequency`; 0 for a biome without
    /// any).
    ///
    /// * `biome`: The biome.
    ///
    /// Returns the frequency.
    fn frequency(&self, biome: Biome) -> f32 {
        centred_feature(biome).map_or(0.0, |f| f.frequency)
    }
}

/// TFC's `checkCellRarity`: whether a cell holds a feature, from its hash.
///
/// * `cell`: The cell.
/// * `frequency`: The fraction of cells holding one (0: none do).
///
/// Returns whether it does.
pub fn rare_enough(cell: &Cell, frequency: f32) -> bool {
    frequency != 0.0 && cell.noise.abs() <= f64::from(frequency)
}

/// The biome at a cell's centre, as TFC looks it up: the centre cast to whole blocks
/// (towards zero, Java's `(int)`), then to quarts.
fn biome_at_centre(cell: &Cell, biome_at: &dyn Fn(i32, i32) -> Biome) -> Biome {
    biome_at(block_to_quart(cell.x as i32), block_to_quart(cell.z as i32))
}

/// The centred feature a cell holds, if the biome at its centre has `kind` and the
/// cell's hash is within the biome's frequency.
fn feature_in(
    cell: &Cell,
    kind: CentredKind,
    biome_at: &dyn Fn(i32, i32) -> Biome,
) -> Option<CentredFeature> {
    centred_feature(biome_at_centre(cell, biome_at))
        .filter(|f| f.kind == kind && rare_enough(cell, f.frequency))
}

/// A Java float literal as the double it widens to.
fn jf(v: f32) -> f64 {
    f64::from(v)
}

/// Minecraft's `Mth.lerp` for doubles.
fn lerp(delta: f64, start: f64, end: f64) -> f64 {
    start + delta * (end - start)
}

/// Minecraft's `Mth.inverseLerp` for doubles.
fn inverse_lerp(value: f64, start: f64, end: f64) -> f64 {
    (value - start) / (end - start)
}

/// Minecraft's `Mth.map` for doubles: `value` from one range to another, unclamped.
fn map(value: f64, from_min: f64, from_max: f64, to_min: f64, to_max: f64) -> f64 {
    lerp(inverse_lerp(value, from_min, from_max), to_min, to_max)
}

/// Minecraft's `Mth.map` for floats.
fn map_f32(value: f32, from_min: f32, from_max: f32, to_min: f32, to_max: f32) -> f32 {
    to_min + (value - from_min) / (from_max - from_min) * (to_max - to_min)
}

/// Minecraft's `Mth.clampedMap` for doubles: [`map`], clamped to the output range.
fn clamped_map(value: f64, from_min: f64, from_max: f64, to_min: f64, to_max: f64) -> f64 {
    let delta = inverse_lerp(value, from_min, from_max);
    if delta < 0.0 {
        to_min
    } else if delta > 1.0 {
        to_max
    } else {
        lerp(delta, to_min, to_max)
    }
}

/// Minecraft's `Mth.clamp` for doubles.
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    if value < min { min } else { value.min(max) }
}

/// Minecraft's `Mth.clamp` for floats.
fn clamp_f32(value: f32, min: f32, max: f32) -> f32 {
    if value < min { min } else { value.min(max) }
}

/// The easing most kinds share: 1 at the centre, 0 at a squared distance of 0.23 grid
/// units, as a float (TFC's private `calculateEasing(float f1)`).
fn easing_from(f1: f64) -> f32 {
    map_f32(f1 as f32, 0.0, 0.23, 1.0, 0.0)
}

/// [`easing_from`], clamped to `[0, 1]` (`calculateClampedEasing`).
fn clamped_easing_from(f1: f64) -> f32 {
    clamp_f32(easing_from(f1), 0.0, 1.0)
}

/// Cinder cones: small steep cones on a few volcanic biomes (TFC's
/// `CenteredFeatureNoise.cinder`).
pub struct CinderCones {
    /// The cells, about 111 blocks apart.
    cells: Cellular,
    /// Roughens the cone's outline.
    jitter: OpenSimplex2D,
    /// The active shield volcano's height, which cones on it start 11 below.
    active_shield: Box<dyn Noise2D>,
    /// The rift valley's height (with TFC's 30, not the biome's 25), which cones there
    /// start 11 below.
    rift_valley: Box<dyn Noise2D>,
}

impl CinderCones {
    /// The cinder cones' noise.
    ///
    /// * `seed`: The world seed.
    ///
    /// Returns it.
    pub fn new(seed: u64) -> Self {
        Self {
            cells: Cellular::new(seed).spread(0.009),
            jitter: simplex(seed, 8_179_234_123)
                .octaves(2)
                .scaled(jf(-0.0016), jf(0.0016))
                .spread(jf(0.128)),
            active_shield: height_noise(Biome::ActiveShieldVolcano, seed),
            rift_valley: rift_valley(seed, 2.0, 30.0, false).boxed(),
        }
    }

    /// TFC's `modifyHeight`: the cone rises from `base_height` by its shape times
    /// `scale_height`, blending into `height_in` towards the cell's edge.
    fn modify_height(
        &self,
        cell: &Cell,
        x: i32,
        z: i32,
        base_height: i32,
        scale_height: i32,
        height_in: f64,
    ) -> f64 {
        let f1 = cell.f1;
        let easing = clamp(
            f64::from(easing_from(f1)) + self.jitter.get(f64::from(x), f64::from(z)),
            0.0,
            1.0,
        );
        let rim = 0.025;
        let shape = cinder_shape(1.0 - easing, rim);
        let volcano_height = f64::from(base_height) + shape * f64::from(scale_height);
        // Java: `10f * Mth.clamp((float) cell.f2() - f1, 0f, 0.1f)`.
        let weight = 10.0 * clamp(f64::from(cell.f2 as f32) - f1, 0.0, jf(0.1));
        let adjusted = easing * weight;
        if adjusted > 1.0 - rim {
            volcano_height
        } else {
            map(adjusted, 0.0, 1.0 - rim, height_in, volcano_height)
        }
    }

    /// The largest squared distance at which a cone's centre is safe, as TFC works it
    /// out, its bug kept: it means to look at the cells beside the centre, but samples
    /// the noise at the signs of the offsets, so always next to the world's origin.
    fn max_safe_diameter(&self, cell: &Cell, x: i32, z: i32) -> f64 {
        let dx = x - cell.x as i32;
        let dz = z - cell.z as i32;
        self.cells
            .cell(f64::from(dx.signum()), f64::from(dz.signum()))
            .f2
    }
}

/// The cinder cone's height profile, 0 to 1, from the unscaled distance `t` to the
/// centre (TFC's `calculateShape`): a hyperbolic flank and a bowl inside the rim.
fn cinder_shape(t: f64, rim: f64) -> f64 {
    if t > rim {
        (5.0 / (9.0 * t + 1.0) - 0.5) * 0.279_173_646_008
    } else {
        let a = t * 9.0 + 0.05;
        (8.0 * a * a + 2.976_632_653_06) * 0.279_173_646_008
    }
}

impl CentredSampler for CinderCones {
    fn kind(&self) -> CentredKind {
        CentredKind::CinderCones
    }

    fn cells(&self) -> &Cellular {
        &self.cells
    }

    fn height(
        &self,
        height_in: f64,
        x: i32,
        z: i32,
        biome_at: &dyn Fn(i32, i32) -> Biome,
    ) -> Option<f64> {
        let cell = self.cells.cell(f64::from(x), f64::from(z));
        let (xc, zc) = (cell.x as i32, cell.z as i32);
        let biome = biome_at_centre(&cell, biome_at);
        let feature = centred_feature(biome)
            .filter(|f| f.kind == CentredKind::CinderCones && rare_enough(&cell, f.frequency))?;
        let base_height = match biome {
            Biome::ActiveShieldVolcano => {
                self.active_shield.get(f64::from(xc), f64::from(zc)) as i32 - 11
            }
            Biome::RiftValley => self.rift_valley.get(f64::from(xc), f64::from(zc)) as i32 - 11,
            _ => SEA_LEVEL_Y + feature.base_height,
        };
        Some(self.modify_height(&cell, x, z, base_height, feature.scale_height, height_in))
    }

    fn easing(&self, x: i32, z: i32, frequency: f32) -> f32 {
        let cell = self.cells.cell(f64::from(x), f64::from(z));
        if rare_enough(&cell, frequency) {
            clamped_easing_from(cell.f1)
        } else {
            0.0
        }
    }

    fn centre(&self, x: i32, y: i32, z: i32, frequency: f32) -> Option<[i32; 3]> {
        let cell = self.cells.cell(f64::from(x), f64::from(z));
        (rare_enough(&cell, frequency) && self.max_safe_diameter(&cell, x, z) > 0.46).then_some([
            cell.x as i32,
            y,
            cell.z as i32,
        ])
    }
}

/// Tuff rings: a flat crater inside a steep ring, often with a gap, on shield volcanoes
/// and their shores (TFC's `CenteredFeatureNoise.tuffRing`).
pub struct TuffRings {
    /// The cells, about 333 blocks apart.
    cells: Cellular,
    /// Roughens the ring's outline.
    jitter: OpenSimplex2D,
    /// Extra height on the ring's crest.
    added_cliff: OpenSimplex2D,
    /// Height added everywhere in the cell.
    everywhere: OpenSimplex2D,
}

impl TuffRings {
    /// The tuff rings' noise.
    ///
    /// * `seed`: The world seed.
    ///
    /// Returns it.
    pub fn new(seed: u64) -> Self {
        Self {
            cells: Cellular::with(seed, 0.2, 1).spread(0.003),
            jitter: simplex(seed, 1_234_123)
                .octaves(2)
                .scaled(jf(-0.032), jf(0.032))
                .spread(jf(0.064)),
            added_cliff: simplex(seed, 0).octaves(2).spread(0.1).scaled(-2.0, 10.0),
            // TFC seeds this one with `seed.next()`: the first number of a fresh
            // generator from the world seed (`Seed.forkStable`), since no noise made
            // before it in `CenteredFeatureBlendType` order draws one.
            everywhere: simplex(Xoroshiro::new(seed).next_long(), 0)
                .octaves(3)
                .spread(0.03)
                .scaled(-10.0, 10.0),
        }
    }

    /// TFC's `modifyHeight`: the ring's shape, lowered in its gap, over sea level plus
    /// the biome's base height, fading back to `height_in` at the cell's edge (never
    /// lowering the ground).
    fn modify_height(
        &self,
        cell: &Cell,
        x: i32,
        z: i32,
        feature: &CentredFeature,
        height_in: f64,
    ) -> f64 {
        let (xf, zf) = (f64::from(x), f64::from(z));
        let f1 = cell.f1;
        let easing = clamp(
            f64::from(easing_from(f1)) + self.jitter.get(xf, zf),
            0.0,
            1.0,
        );
        let shape = tuff_ring_shape(1.0 - easing);
        let ring = shape * f64::from(feature.scale_height)
            + if shape > 0.5 {
                self.added_cliff.get(xf, zf)
            } else {
                0.0
            };
        let gapped = (ring * gap_easing(cell)).min(ring);
        let ring_height =
            f64::from(SEA_LEVEL_Y + feature.base_height) + gapped + self.everywhere.get(xf, zf);
        let delta = 25.0 * clamp(cell.f2 - f1, 0.0, 0.04);
        lerp(delta, height_in, ring_height.max(height_in))
    }
}

/// The tuff ring's height profile, 0 to 1, from the unscaled distance `t` to the centre
/// (TFC's `calculateShape`, its float bounds kept).
fn tuff_ring_shape(t: f64) -> f64 {
    if t < jf(0.03) {
        0.0 // flat crater floor
    } else if t < jf(0.10) {
        t * jf(7.0) - jf(0.21) // slope up to 0.5
    } else if t < jf(0.15) {
        t * jf(6.6667) // cliff up to 1
    } else if t < jf(0.20) {
        1.0 - (t - jf(0.15)) * jf(6.6667) // ridge down to 0.67
    } else {
        jf(1.5) - 5.0 * t // outer slope
    }
}

/// TFC's `getGapVerticalEasing`: a single gap in a ring at an angle and size drawn from
/// the cell's hash; 1 away from the gap, down to 0 in the middle of a large one.
///
/// * `cell`: The cell, for its hash and the column's angle to its centre.
///
/// Returns the easing.
fn gap_easing(cell: &Cell) -> f64 {
    let gap_size = 2.0 * hash_double(cell.noise, 112);
    if gap_size <= 0.0 {
        return 1.0;
    }
    let gap_angle = 4.0 * hash_double(cell.noise, 113);
    let mut to_gap = (cell.angle - gap_angle).abs();
    to_gap = to_gap.min(4.0 - to_gap);
    if to_gap < gap_size {
        let to_edge = (to_gap + gap_size).min(to_gap - gap_size).abs();
        clamped_map(to_edge, 0.0, 0.25f64.max(0.5 * gap_size), 1.0, 0.0)
    } else {
        1.0
    }
}

impl CentredSampler for TuffRings {
    fn kind(&self) -> CentredKind {
        CentredKind::TuffRings
    }

    fn cells(&self) -> &Cellular {
        &self.cells
    }

    fn height(
        &self,
        height_in: f64,
        x: i32,
        z: i32,
        biome_at: &dyn Fn(i32, i32) -> Biome,
    ) -> Option<f64> {
        let cell = self.cells.cell(f64::from(x), f64::from(z));
        let feature = feature_in(&cell, self.kind(), biome_at)?;
        Some(self.modify_height(&cell, x, z, &feature, height_in))
    }

    fn easing(&self, x: i32, z: i32, frequency: f32) -> f32 {
        let cell = self.cells.cell(f64::from(x), f64::from(z));
        if rare_enough(&cell, frequency) {
            clamped_easing_from(cell.f1)
        } else {
            0.0
        }
    }
}

/// The thinnest an atoll's reef gets (TFC's `minThickness`).
const ATOLL_MIN_THICKNESS: f64 = -0.3;
/// The thickest an atoll's reef gets (`maxThickness`).
const ATOLL_MAX_THICKNESS: f64 = 0.4;
/// `maxThickness - minThickness`.
const ATOLL_THICKNESS_AMPLITUDE: f64 = ATOLL_MAX_THICKNESS - ATOLL_MIN_THICKNESS;

/// Atolls: rings of reef round a lagoon in two ocean biomes (TFC's
/// `CenteredFeatureNoise.atolls`).
pub struct Atolls {
    /// The cells, about 435 blocks apart.
    cells: Cellular,
    /// The height of the reef's crest, 3 below to 7 above sea level.
    height: OpenSimplex2D,
    /// Moves the ring's rim in and out.
    rim_warp: OpenSimplex2D,
    /// How thick the reef is, unscaled.
    thickness: OpenSimplex2D,
}

impl Atolls {
    /// The atolls' noise.
    ///
    /// * `seed`: The world seed.
    ///
    /// Returns it.
    pub fn new(seed: u64) -> Self {
        Self {
            cells: Cellular::with(seed, 0.5, 2).spread(0.0023),
            height: simplex(seed, 0)
                .octaves(4)
                .spread(jf(0.03))
                .scaled(f64::from(SEA_LEVEL_Y - 3), f64::from(SEA_LEVEL_Y + 7)),
            rim_warp: simplex(seed, 1431)
                .octaves(3)
                .scaled(0.0, jf(0.3))
                .spread(jf(0.029)),
            thickness: simplex(seed, 131).octaves(3).spread(jf(0.02)),
        }
    }

    /// TFC's `modifyHeight`: the reef's shape between 60 below sea level and its crest,
    /// broken where the atoll isn't whole, never lowering the ground.
    fn modify_height(&self, cell: &Cell, x: i32, z: i32, height_in: f64) -> f64 {
        let (xf, zf) = (f64::from(x), f64::from(z));
        let integrity = atoll_integrity(cell);
        let thickness_noise = self.thickness.get(xf, zf);
        let thickness = map(
            thickness_noise,
            -1.0,
            1.0,
            ATOLL_MIN_THICKNESS,
            ATOLL_MAX_THICKNESS,
        );
        let easing = f64::from(self.cell_easing(cell, x, z));
        let lagoon_height = 0.8 + 0.12 * hash_double(cell.noise, 15413);
        let reef_height = reef_shape(easing, lagoon_height, thickness, integrity);
        let mut max_height = self.height.get(xf, zf);
        if integrity < 1.0 {
            max_height = clamped_map(
                thickness_noise + integrity,
                -1.0,
                1.0,
                lagoon_height * max_height,
                max_height,
            );
        }
        let atoll_height = map(
            reef_height,
            0.0,
            1.0,
            f64::from(SEA_LEVEL_Y - 60),
            max_height,
        );
        height_in.max(atoll_height)
    }

    /// TFC's private `calculateEasing(cell, x, z)`: the gap between the distances to the
    /// two nearest centres plus the rim's warp, eased to 0 near the cell's edge, as a
    /// float.
    fn cell_easing(&self, cell: &Cell, x: i32, z: i32) -> f32 {
        let f2f1 = cell.f2 - cell.f1;
        let easing = (cell.f2.sqrt() - cell.f1.sqrt()
            + self.rim_warp.get(f64::from(x), f64::from(z))) as f32;
        if f2f1 > 0.18 {
            easing
        } else {
            easing * map(f2f1, 0.0, 0.18, 0.0, 1.0) as f32
        }
    }
}

/// How whole an atoll is, from its cell's hash: 1 is an unbroken ring (TFC's
/// `getAtollIntegrity`).
///
/// * `cell`: The atoll's cell.
///
/// Returns the integrity, 0.4 to 1.
pub fn atoll_integrity(cell: &Cell) -> f64 {
    (0.4 + hash_double(cell.noise, 523)).min(1.0)
}

/// The reef's height profile, 0 to 1 (TFC's `reefShape`): up from the sea floor to the
/// lagoon's depth at the outer edge, a beach up to the crest, then down into the lagoon;
/// thin parts of a broken atoll stay at the lagoon's depth.
fn reef_shape(easing: f64, lagoon_depth: f64, thickness: f64, integrity: f64) -> f64 {
    let edge = 0.47;
    let beach = edge + 0.11;
    let lagoon = beach + 0.19 + thickness.clamp(0.0, 0.3);
    let base = if easing < edge {
        return map(easing, 0.0, edge, 0.0, lagoon_depth);
    } else if easing < beach {
        map(easing, edge, beach, lagoon_depth, 1.0)
    } else {
        clamped_map(easing, beach, lagoon, 1.0, lagoon_depth)
    };
    if integrity >= 1.0 {
        base
    } else {
        clamped_map(
            thickness,
            ATOLL_MIN_THICKNESS - ATOLL_THICKNESS_AMPLITUDE * integrity,
            ATOLL_MAX_THICKNESS - ATOLL_THICKNESS_AMPLITUDE * integrity,
            lagoon_depth,
            base,
        )
    }
}

impl CentredSampler for Atolls {
    fn kind(&self) -> CentredKind {
        CentredKind::Atolls
    }

    fn cells(&self) -> &Cellular {
        &self.cells
    }

    fn height(
        &self,
        height_in: f64,
        x: i32,
        z: i32,
        biome_at: &dyn Fn(i32, i32) -> Biome,
    ) -> Option<f64> {
        let cell = self.cells.cell(f64::from(x), f64::from(z));
        feature_in(&cell, self.kind(), biome_at)?;
        Some(self.modify_height(&cell, x, z, height_in))
    }

    fn easing(&self, x: i32, z: i32, frequency: f32) -> f32 {
        let cell = self.cells.cell(f64::from(x), f64::from(z));
        if rare_enough(&cell, frequency) {
            self.cell_easing(&cell, x, z)
        } else {
            0.0
        }
    }
}

/// Tuyas: flat-topped volcanic mounds that formed under ice (TFC's
/// `CenteredFeatureNoise.tuya`).
pub struct Tuyas {
    /// The cells, about 303 blocks apart.
    cells: Cellular,
    /// Roughens the outline.
    jitter: OpenSimplex2D,
    /// Height added over the whole mound.
    added: OpenSimplex2D,
}

impl Tuyas {
    /// The tuyas' noise.
    ///
    /// * `seed`: The world seed.
    ///
    /// Returns it.
    pub fn new(seed: u64) -> Self {
        Self {
            cells: Cellular::with(seed, 0.21, 1).spread(0.0033),
            jitter: simplex(seed, 1_234_123)
                .octaves(2)
                .scaled(jf(-0.016), jf(0.016))
                .spread(jf(0.128)),
            added: simplex(seed, 0).octaves(2).spread(0.1).scaled(-2.0, 3.0),
        }
    }

    /// TFC's `modifyHeight`: the mound's shape over sea level plus the biome's base
    /// height, lerped from `height_in` by the easing.
    fn modify_height(
        &self,
        cell: &Cell,
        x: i32,
        z: i32,
        feature: &CentredFeature,
        height_in: f64,
    ) -> f64 {
        let (xf, zf) = (f64::from(x), f64::from(z));
        let easing = clamp(
            f64::from(easing_from(cell.f1)) + self.jitter.get(xf, zf),
            0.0,
            1.0,
        );
        let shape = if feature.ice {
            icy_tuya_shape(1.0 - easing)
        } else {
            tuya_shape(1.0 - easing)
        };
        // Java casts this sum to a float.
        let added =
            f64::from((shape * f64::from(feature.scale_height) + self.added.get(xf, zf)) as f32);
        let tuya_height = f64::from(SEA_LEVEL_Y + feature.base_height) + added;
        lerp(
            easing,
            height_in,
            jf(0.5) * (tuya_height + tuya_height.max(height_in + jf(0.4) * added)),
        )
    }
}

/// The tuya's height profile from the unscaled distance `t` to the centre (TFC's
/// `calculateShape`): a shallow caldera, a gentle top, then a cliff. Its quirk kept: the
/// top's slope starts at 0.025, so between 0.015 and 0.025 it rises a little past 1.
fn tuya_shape(t: f64) -> f64 {
    if t < jf(0.015) {
        map(t, 0.0, jf(0.015), jf(0.8), 1.0)
    } else if t < jf(0.125) {
        map(t, jf(0.025), jf(0.125), 1.0, jf(0.75))
    } else {
        clamped_map(t, jf(0.125), jf(0.16), jf(0.75), 0.0)
    }
}

/// [`tuya_shape`] for an icy tuya, which also rises again at the edge where the ice sheet
/// begins (TFC's `calculateIcyShape`).
fn icy_tuya_shape(t: f64) -> f64 {
    if t < jf(0.015) {
        map(t, 0.0, jf(0.015), jf(0.8), 1.0)
    } else if t < jf(0.125) {
        map(t, jf(0.025), jf(0.125), 1.0, jf(0.75))
    } else if t < 0.16 {
        map(t, jf(0.125), jf(0.16), jf(0.75), 0.0)
    } else {
        clamped_map(t, jf(0.16), jf(0.19), 0.0, jf(0.5))
    }
}

impl CentredSampler for Tuyas {
    fn kind(&self) -> CentredKind {
        CentredKind::Tuyas
    }

    fn cells(&self) -> &Cellular {
        &self.cells
    }

    fn height(
        &self,
        height_in: f64,
        x: i32,
        z: i32,
        biome_at: &dyn Fn(i32, i32) -> Biome,
    ) -> Option<f64> {
        let cell = self.cells.cell(f64::from(x), f64::from(z));
        let feature = feature_in(&cell, self.kind(), biome_at)?;
        Some(self.modify_height(&cell, x, z, &feature, height_in))
    }

    fn easing(&self, x: i32, z: i32, frequency: f32) -> f32 {
        let cell = self.cells.cell(f64::from(x), f64::from(z));
        if rare_enough(&cell, frequency) {
            clamped_easing_from(cell.f1)
        } else {
            0.0
        }
    }
}

/// TFC's `STRATOVOLCANO_SPREAD_FACTOR`: the stratovolcanoes' cells are about 476 blocks
/// apart.
pub const STRATOVOLCANO_SPREAD: f32 = 0.0021;

/// Stratovolcanoes: tall cones in volcanic mountains and arcs, each cell's shape a
/// [`VolcanoVariant`] (TFC's `CenteredFeatureNoise.stratovolcano`).
pub struct Stratovolcanoes {
    /// The cells.
    cells: Cellular,
    /// The variants' shapes.
    shapes: VolcanoShapes,
}

impl Stratovolcanoes {
    /// The stratovolcanoes' noise.
    ///
    /// * `seed`: The world seed.
    ///
    /// Returns it.
    pub fn new(seed: u64) -> Self {
        Self {
            cells: Cellular::with(seed, DEFAULT_JITTER, 2).spread(STRATOVOLCANO_SPREAD),
            shapes: VolcanoShapes::new(seed),
        }
    }

    /// The variants' shapes, for the surface builders.
    pub fn shapes(&self) -> &VolcanoShapes {
        &self.shapes
    }

    /// How wide a cell's volcano may be, 0 to 1: the square root of
    /// [`max_safe_diameter_squared`], capped at 1.
    ///
    /// * `cell`: The cell.
    ///
    /// Returns the diameter.
    pub fn max_diameter(&self, cell: &Cell) -> f64 {
        max_safe_diameter_squared(cell, &self.cells).min(1.0).sqrt()
    }
}

/// TFC's `maxSafeDiameterSquared`: the smallest second distance at the four blocks
/// beside a cell's centre (the centre isn't on a block, so a block beside it may be
/// nearer another cell), which bounds how far the feature can reach.
///
/// * `cell`: The cell.
/// * `cells`: Its noise.
///
/// Returns the squared distance, in grid units.
pub fn max_safe_diameter_squared(cell: &Cell, cells: &Cellular) -> f64 {
    [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)]
        .into_iter()
        .map(|(dx, dz)| cells.cell(cell.x + dx, cell.z + dz).f2)
        .fold(f64::MAX, |a, b| if b < a { b } else { a })
}

impl CentredSampler for Stratovolcanoes {
    fn kind(&self) -> CentredKind {
        CentredKind::Stratovolcanoes
    }

    fn cells(&self) -> &Cellular {
        &self.cells
    }

    /// The height the cell's variant gives the column (TFC's `modifyHeight`), with the
    /// biome at the cell's centre's base and scale heights.
    fn height(
        &self,
        height_in: f64,
        x: i32,
        z: i32,
        biome_at: &dyn Fn(i32, i32) -> Biome,
    ) -> Option<f64> {
        let cell = self.cells.cell(f64::from(x), f64::from(z));
        let feature = feature_in(&cell, self.kind(), biome_at)?;
        let variant = self.variant(&cell)?;
        let column = VolcanoColumn {
            height_in,
            x,
            z,
            max_diameter: self.max_diameter(&cell),
            scale_height: f64::from(feature.scale_height),
            base_height: f64::from(feature.base_height),
            cell: &cell,
        };
        Some(self.shapes.height(variant, &column))
    }

    fn easing(&self, x: i32, z: i32, frequency: f32) -> f32 {
        let cell = self.cells.cell(f64::from(x), f64::from(z));
        if rare_enough(&cell, frequency) {
            clamped_easing_from(cell.f1)
        } else {
            0.0
        }
    }

    /// TFC's choice: wide cells get crater lakes (Kelimutu more often), middling ones a
    /// mix with Tahoma and Fuji, narrow ones batholiths, by the cell's hash.
    fn variant(&self, cell: &Cell) -> Option<VolcanoVariant> {
        use VolcanoVariant::*;
        let diameter = self.max_diameter(cell);
        let noise = hash_double(cell.noise, 317);
        Some(if diameter >= 1.0 {
            if noise > 0.4 { Kelimutu } else { CraterLake }
        } else if diameter >= 0.7 {
            if noise > 0.7 {
                Kelimutu
            } else if noise > 0.45 {
                CraterLake
            } else if noise > 0.2 {
                Tahoma
            } else {
                Fuji
            }
        } else if diameter < 0.4 {
            Batholith
        } else if diameter < 0.55 {
            if noise > 0.5 { Batholith } else { Fuji }
        } else {
            Fuji
        })
    }
}

/// The centred features around a chunk, as TFC's surface builders see them: for each
/// kind, the settings of the biome at the centre of *the chunk's middle column's* cell, if
/// it has that kind. Columns at the chunk's edge may be in another cell, whose biome isn't
/// asked (TFC's `SurfaceBuilderContext.cinderConeBiome` and the like).
#[derive(Clone, Copy, Debug, Default)]
pub struct ChunkFeatures([Option<CentredFeature>; 5]);

impl ChunkFeatures {
    /// One kind's settings here, if there are any.
    ///
    /// * `kind`: The kind.
    pub fn get(&self, kind: CentredKind) -> Option<CentredFeature> {
        self.0[kind as usize]
    }
}

/// All five kinds' noises for a world (what TFC's `createVolcanoSamplersForChunk` makes),
/// and the height they give a column together.
pub struct CentredFeatures {
    /// The cinder cones.
    pub cinder_cones: CinderCones,
    /// The tuyas.
    pub tuyas: Tuyas,
    /// The tuff rings.
    pub tuff_rings: TuffRings,
    /// The atolls.
    pub atolls: Atolls,
    /// The stratovolcanoes.
    pub stratovolcanoes: Stratovolcanoes,
}

impl CentredFeatures {
    /// Every kind's noise.
    ///
    /// * `seed`: The world seed.
    ///
    /// Returns them.
    pub fn new(seed: u64) -> Self {
        Self {
            cinder_cones: CinderCones::new(seed),
            tuyas: Tuyas::new(seed),
            tuff_rings: TuffRings::new(seed),
            atolls: Atolls::new(seed),
            stratovolcanoes: Stratovolcanoes::new(seed),
        }
    }

    /// One kind's noise.
    ///
    /// * `kind`: The kind.
    ///
    /// Returns it.
    pub fn sampler(&self, kind: CentredKind) -> &dyn CentredSampler {
        match kind {
            CentredKind::CinderCones => &self.cinder_cones,
            CentredKind::Tuyas => &self.tuyas,
            CentredKind::TuffRings => &self.tuff_rings,
            CentredKind::Atolls => &self.atolls,
            CentredKind::Stratovolcanoes => &self.stratovolcanoes,
        }
    }

    /// The centred features a chunk's surface builders look for.
    ///
    /// * `min_x`, `min_z`: The chunk's minimum corner, in blocks.
    /// * `biome_at`: The biome at a quart position.
    ///
    /// Returns them.
    pub fn around(
        &self,
        min_x: i32,
        min_z: i32,
        biome_at: &dyn Fn(i32, i32) -> Biome,
    ) -> ChunkFeatures {
        ChunkFeatures(CentredKind::ALL.map(|kind| {
            let biome = self
                .sampler(kind)
                .centre_biome(min_x + 8, min_z + 8, biome_at);
            centred_feature(biome).filter(|f| f.kind == kind)
        }))
    }

    /// The height of a column with every centred feature on it: the highest any kind
    /// gives, or `height_in` if none is there (TFC's
    /// `ChunkHeightFiller.adjustHeightForVolcanic`, run after rivers and shores).
    ///
    /// * `height_in`: The height before the features.
    /// * `x`, `z`: The column, in blocks.
    /// * `biome_at`: The biome at a quart position.
    ///
    /// Returns the height.
    pub fn height(
        &self,
        height_in: f64,
        x: i32,
        z: i32,
        biome_at: &dyn Fn(i32, i32) -> Biome,
    ) -> f64 {
        CentredKind::ALL
            .into_iter()
            .filter_map(|kind| self.sampler(kind).height(height_in, x, z, biome_at))
            .reduce(f64::max)
            .unwrap_or(height_in)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_volcanic_biome_has_the_feature_tfc_gives_it() {
        use Biome::*;
        let kind = |b| centred_feature(b).map(|f| f.kind);
        assert_eq!(kind(ActiveShieldVolcano), Some(CentredKind::CinderCones));
        assert_eq!(kind(SunkenShieldVolcano), Some(CentredKind::TuffRings));
        assert_eq!(kind(VolcanicMountains), Some(CentredKind::Stratovolcanoes));
        assert_eq!(kind(IceSheetTuyasEdge), Some(CentredKind::Tuyas));
        assert_eq!(kind(DeepOceanAtolls), Some(CentredKind::Atolls));
        assert_eq!(kind(Plains), None);
        assert!(centred_feature(GlaciatedVolcanicMountains).unwrap().ice);
        assert!(!centred_feature(Tuyas).unwrap().ice);
        assert_eq!(
            centred_feature(IceSheetTuyas).unwrap().frequency,
            1.0f32 / 3.0
        );
    }

    #[test]
    fn a_cell_holds_a_feature_only_within_its_frequency() {
        let cell = |noise| Cell {
            x: 0.0,
            z: 0.0,
            grid_x: 0,
            grid_z: 0,
            neighbour_x: 0.0,
            neighbour_z: 0.0,
            f1: 0.0,
            f2: 1.0,
            noise,
            angle: 0.0,
        };
        assert!(rare_enough(&cell(-0.1), 0.125));
        assert!(!rare_enough(&cell(0.2), 0.125));
        assert!(!rare_enough(&cell(0.0), 0.0));
    }

    #[test]
    fn the_shapes_run_from_centre_to_edge() {
        // A cinder cone is lowest in its crater, highest at the rim, then falls away.
        assert!(cinder_shape(0.0, 0.025) < cinder_shape(0.025, 0.025) + 1e-9);
        assert!(cinder_shape(0.03, 0.025) > cinder_shape(0.5, 0.025));
        // A tuff ring: flat floor, crest at 0.15, falling outside.
        assert_eq!(tuff_ring_shape(0.0), 0.0);
        assert!((tuff_ring_shape(0.149) - 1.0).abs() < 0.01);
        assert!(tuff_ring_shape(0.25) < 0.5);
        // A tuya: its quirk overshoots 1 just past the caldera; the icy one rises at the
        // ice's edge.
        assert!(tuya_shape(0.02) > 1.0);
        assert_eq!(tuya_shape(0.5), 0.0);
        assert_eq!(icy_tuya_shape(0.5), jf(0.5));
    }

    /// A world of one biome.
    fn only(biome: Biome) -> impl Fn(i32, i32) -> Biome {
        move |_, _| biome
    }

    #[test]
    fn features_only_rise_in_their_own_biomes() {
        let features = CentredFeatures::new(42);
        for (x, z) in [(0, 0), (1000, -3000), (-12345, 678)] {
            assert_eq!(features.height(70.0, x, z, &only(Biome::Plains)), 70.0);
            for kind in CentredKind::ALL {
                let sampler = features.sampler(kind);
                assert!(sampler.height(70.0, x, z, &only(Biome::Plains)).is_none());
            }
        }
    }

    #[test]
    fn a_cinder_cone_rises_to_its_rim_round_its_centre() {
        let cones = CinderCones::new(42);
        let biome = only(Biome::DolineCanyons);
        let feature = centred_feature(Biome::DolineCanyons).unwrap();
        // Find a cell holding a cone near the origin.
        let centre = (0..200)
            .flat_map(|i| (0..200).map(move |j| (i * 20 - 2000, j * 20 - 2000)))
            .find_map(|(x, z)| {
                let cell = cones.cells().cell(f64::from(x), f64::from(z));
                (rare_enough(&cell, feature.frequency) && cell.f2 - cell.f1 > 0.3)
                    .then_some((cell.x as i32, cell.z as i32))
            })
            .expect("a cone within 2000 blocks");
        let at = |dx: i32| cones.height(60.0, centre.0 + dx, centre.1, &biome).unwrap();
        // Up from the ground outside to the rim (63 + 14 + 25 or so), the crater lower.
        let rim = (1..40).map(at).fold(f64::MIN, f64::max);
        assert!(rim > 90.0 && rim < 120.0, "rim {rim}");
        assert!(at(0) < rim);
        // Past the easing's reach (a squared distance of 0.23 grid units, about 53
        // blocks) but still in the cone's cell, the ground is left as it was.
        let mut outside = 0;
        for dx in 1..120 {
            let cell = cones
                .cells()
                .cell(f64::from(centre.0 + dx), f64::from(centre.1));
            if (cell.x as i32, cell.z as i32) == centre && cell.f1 > 0.25 {
                assert_eq!(at(dx), 60.0, "at {dx}");
                outside += 1;
            }
        }
        assert!(outside > 0);
        assert!(cones.easing(centre.0, centre.1, feature.frequency) > 0.9);
    }

    #[test]
    fn stratovolcanoes_rise_in_the_shape_of_their_cells_variant() {
        let volcanoes = Stratovolcanoes::new(42);
        let shapes = VolcanoShapes::new(42);
        let biome = only(Biome::VolcanicMountains);
        let mut seen = std::collections::HashSet::new();
        let mut highest = f64::MIN;
        for i in 0..400 {
            let (x, z) = (i * 397 - 80_000, i * -211 + 40_000);
            let cell = volcanoes.cells().cell(f64::from(x), f64::from(z));
            let variant = volcanoes.variant(&cell).unwrap();
            seen.insert(variant);
            if let Some(h) = volcanoes.height(80.0, x, z, &biome) {
                let column = VolcanoColumn {
                    height_in: 80.0,
                    x,
                    z,
                    max_diameter: volcanoes.max_diameter(&cell),
                    scale_height: 200.0,
                    base_height: 12.0,
                    cell: &cell,
                };
                assert_eq!(h, shapes.height(variant, &column), "at ({x}, {z})");
                highest = highest.max(h);
            }
        }
        assert!(seen.len() >= 3, "{seen:?}");
        assert!(highest > 150.0, "no tall volcano: the highest is {highest}");
    }

    /// Heights, easings and centres printed by TFC's own `CenteredFeatureNoise` (compiled
    /// from its source against Minecraft 1.21.1's `Mth`) for seed 42, a world of one
    /// biome, and ground at 70 (20 for the atolls). Heights agree to a millionth of a
    /// block: the simplex noise differs from Java's FastNoiseLite in a float's last bit.
    #[test]
    fn heights_match_tfcs() {
        use Biome::*;
        use VolcanoVariant::*;
        let features = CentredFeatures::new(42);
        let cases = [
            // (kind, biome, ground, x, z, height, easing, variant, centre)
            (
                CentredKind::CinderCones,
                DolineCanyons,
                70.0,
                -830,
                465,
                83.65466992897758,
                0.78291243,
                None,
                [-810, 480],
            ),
            (
                CentredKind::CinderCones,
                DolineCanyons,
                70.0,
                206,
                -941,
                86.18202199046644,
                0.82547116,
                None,
                [225, -951],
            ),
            (
                CentredKind::CinderCones,
                DolineCanyons,
                70.0,
                946,
                761,
                71.00406338664047,
                0.12951231,
                None,
                [985, 731],
            ),
            (
                CentredKind::Tuyas,
                Tuyas,
                70.0,
                -24,
                -1213,
                67.49115464817572,
                0.76042104,
                None,
                [6, -1148],
            ),
            (
                CentredKind::Tuyas,
                Tuyas,
                70.0,
                -803,
                1452,
                68.04475578587622,
                0.8293017,
                None,
                [-856, 1479],
            ),
            (
                CentredKind::Tuyas,
                IceSheetTuyas,
                70.0,
                564,
                5,
                77.13042113711376,
                0.5743885,
                None,
                [636, -55],
            ),
            (
                CentredKind::Tuyas,
                IceSheetTuyas,
                70.0,
                306,
                822,
                71.87572667789095,
                0.15670937,
                None,
                [248, 942],
            ),
            (
                CentredKind::TuffRings,
                DormantShieldVolcano,
                70.0,
                294,
                -96,
                71.6012021594847,
                0.9341651,
                None,
                [295, -55],
            ),
            (
                CentredKind::TuffRings,
                DormantShieldVolcano,
                70.0,
                -954,
                255,
                101.63475063537429,
                0.85727555,
                None,
                [-936, 312],
            ),
            (
                CentredKind::Atolls,
                OceanAtolls,
                20.0,
                -2940,
                -4000,
                55.842825057910794,
                0.5062546,
                None,
                [-2907, -4082],
            ),
            (
                CentredKind::Atolls,
                OceanAtolls,
                20.0,
                -2198,
                -1138,
                29.938280199178422,
                0.24343318,
                None,
                [-1959, -906],
            ),
            (
                CentredKind::Atolls,
                OceanAtolls,
                20.0,
                -2410,
                -290,
                41.71685269927071,
                0.3745575,
                None,
                [-2520, -198],
            ),
            (
                CentredKind::Stratovolcanoes,
                VolcanicMountains,
                70.0,
                -568,
                -1732,
                70.0,
                0.0,
                Some(Kelimutu),
                [-435, -2108],
            ),
            (
                CentredKind::Stratovolcanoes,
                VolcanicMountains,
                70.0,
                -3478,
                3603,
                70.0,
                0.0,
                Some(CraterLake),
                [-3538, 3297],
            ),
            (
                CentredKind::Stratovolcanoes,
                VolcanicMountains,
                70.0,
                5543,
                -5612,
                70.0,
                0.34199637,
                Some(Fuji),
                [5367, -5551],
            ),
        ];
        for (kind, biome, ground, x, z, height, easing, variant, centre) in cases {
            let sampler = features.sampler(kind);
            let at = only(biome);
            let frequency = sampler.frequency(biome);
            let h = sampler.height(ground, x, z, &at).unwrap();
            assert!(
                (h - height).abs() < 1e-5,
                "{kind:?} at ({x}, {z}): {h} not {height}"
            );
            let e = sampler.easing(x, z, frequency);
            assert!(
                (e - easing).abs() < 1e-6,
                "{kind:?} at ({x}, {z}): easing {e}"
            );
            let cell = sampler.cells().cell(f64::from(x), f64::from(z));
            assert_eq!(sampler.variant(&cell), variant, "{kind:?} at ({x}, {z})");
            let c = sampler.centre(x, 64, z, frequency).unwrap();
            assert_eq!([c[0], c[2]], centre, "{kind:?} at ({x}, {z})");
        }
    }
}
