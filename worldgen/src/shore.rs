//! Coasts: the part of TFC's `ChunkHeightFiller.sampleColumnHeightAndBiome` that comes
//! straight after the weighted height sum.
//!
//! 1. **Partition** the column's weights into land, shore and ocean, keeping each
//!    group's total and strongest biome. The column's biome is the strongest land biome,
//!    the strongest shore if shores have over half the weight, and the strongest ocean
//!    only where there's neither.
//! 2. **Reshape shores.** Each biome has a [`ShoreBlend`]: a way of turning the blended
//!    height into a beach, dunes, shelves, terraces or cliffs. Every blend in the column
//!    is sampled once and the results mixed by weight.
//! 3. **Tide clamp.** Where the ocean has at least a quarter of the weight, the height is
//!    pulled down to just under the tide line as the land fades out, so coasts meet the
//!    sea at a believable waterline.
//!
//! **The tide line** isn't sea level: it's a slow noise between 63 and 67 (plus a little
//! wobble), standing in for tides, so beaches are higher in some places than others.
//!
//! **In 3D.** Most shores also open cells *under* that height ([`ShoreCarving`]): sea stacks
//! are high ground with all but the stacks taken away, terraces end in overhanging cliffs, and
//! the waves cut notches and round pools in rock shelves. [`crate::hollow`] adds it up with
//! everything else that's open.
//!
//! From TFC's `ChunkHeightFiller`, `ShoreBlendType` and `ShoreNoise`.

use crate::{
    biome::Biome,
    biome_noise::{SEA_LEVEL, clamped_map, hills, jf, map, simplex},
    blend::{BiomeWeights, BlendGroup, blend_group},
    noise::{Noise2D, OpenSimplex2D},
    volcano::cells::Cellular,
};

/// How a shore biome reshapes the blended height (TFC's `ShoreBlendType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShoreBlend {
    /// Leaves the height alone. Every non-shore biome.
    None,
    /// The old TFC beach: the shore's own height, with a cliff where the land is high.
    Classic,
    /// A plain slope from land down to the sea.
    Sandy,
    /// Small dunes behind a sandy beach.
    Dunes,
    /// Rock shelves stepping down to sandy coves.
    Embayments,
    /// The high step of a terraced coast.
    UpperTerrace,
    /// The low step of a terraced coast.
    LowerTerrace,
    /// A low bank by the sea, cliffs further back.
    SetbackCliffs,
    /// Rock shelves stepping down into the sea, no beach.
    RockyShores,
    /// A beach under cliffs, with stacks standing in the sea.
    SeaStacks,
}

impl ShoreBlend {
    /// Every blend type, in order. A type's position here is its index in per-type arrays.
    pub const ALL: [ShoreBlend; 10] = [
        ShoreBlend::None,
        ShoreBlend::Classic,
        ShoreBlend::Sandy,
        ShoreBlend::Dunes,
        ShoreBlend::Embayments,
        ShoreBlend::UpperTerrace,
        ShoreBlend::LowerTerrace,
        ShoreBlend::SetbackCliffs,
        ShoreBlend::RockyShores,
        ShoreBlend::SeaStacks,
    ];

    /// Whether it says itself what's open under its ground ([`ShoreCarving`]), in place of the
    /// biomes' cenotes and underground lakes. The others let those through.
    pub fn carves(self) -> bool {
        !matches!(
            self,
            ShoreBlend::None | ShoreBlend::Classic | ShoreBlend::Dunes
        )
    }
}

/// How far along the shelves of embayments and rocky shores the highest begins
/// ([`ShoreNoises::shelf_progress`]).
const TOP_EDGE: f64 = 0.7;
/// Where the middle shelf begins.
const MID_EDGE: f64 = 0.35;
/// Where rocky shores' lowest shelf begins.
const LOW_EDGE: f64 = 0.10;

/// The land's weight where setback cliffs stand up from the bank.
const CLIFF_FOOT: f64 = 0.25;

/// Whether a biome counts as shore when partitioning weights (TFC's `.shore()`).
///
/// Shore wins over the biome's blend group: tidal flats blend as ocean, but count as
/// shore here.
pub fn is_shore(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        Shore
            | TidalFlats
            | SeaStacks
            | TerraceUpper
            | TerraceLower
            | SetbackCliffs
            | CoastalDunes
            | RockyShores
            | Embayments
            | ShieldVolcanoShore
            | OldShieldVolcanoShore
            | IceSheetOceanicMountainsEdge
            | MeltwaterLake
            | IceSheetShore
    )
}

/// The biome's shore blend type. Everything not listed is [`ShoreBlend::None`].
pub fn shore_blend(biome: Biome) -> ShoreBlend {
    use Biome::*;
    match biome {
        Shore | TidalFlats | OldShieldVolcanoShore => ShoreBlend::Sandy,
        SeaStacks => ShoreBlend::SeaStacks,
        TerraceUpper => ShoreBlend::UpperTerrace,
        TerraceLower => ShoreBlend::LowerTerrace,
        SetbackCliffs => ShoreBlend::SetbackCliffs,
        CoastalDunes => ShoreBlend::Dunes,
        RockyShores => ShoreBlend::RockyShores,
        Embayments | ShieldVolcanoShore => ShoreBlend::Embayments,
        IceSheetOceanicMountainsEdge | MeltwaterLake | IceSheetShore => ShoreBlend::Classic,
        _ => ShoreBlend::None,
    }
}

/// The height below which [`ShoreBlend::Classic`] doesn't build cliffs (TFC's
/// `shoreBaseHeight`). Sea level unless the biome says otherwise.
pub fn shore_base_height(biome: Biome) -> f64 {
    use Biome::*;
    SEA_LEVEL
        + match biome {
            Shore | TidalFlats => -4.0,
            SeaStacks => -6.0,
            IceSheetOceanicMountainsEdge | MeltwaterLake => -16.0,
            IceSheetShore => -12.0,
            _ => 0.0,
        }
}

/// TFC's `shoreTideLevelNoise`: the height of the tide line, mostly 63 to 67.
pub fn tide_level(seed: u64) -> impl Noise2D {
    simplex(seed, 0)
        .octaves(3)
        .spread(0.005)
        .scaled(SEA_LEVEL - 6.0, SEA_LEVEL + 6.0)
        .clamped(SEA_LEVEL, SEA_LEVEL + 4.0)
        .add(simplex(seed, 0).spread(0.03))
}

/// TFC's `simpleBeach`: a beach height from the tide line and the land and ocean weights.
///
/// The shore sits 2 below the tide line, rises towards `tide + 2` (or the land, if lower)
/// as the land weight grows, and drops to `tide - 4` as the ocean weight grows.
pub fn simple_beach(tide: f64, height: f64, land_weight: f64, ocean_weight: f64) -> f64 {
    let land_height = tide + 2.0;
    let self_height = tide - 2.0;
    let ocean_height = tide - 4.0;
    if ocean_weight > 0.10 {
        clamped_map(ocean_weight, 0.1, 0.25, self_height, ocean_height)
    } else {
        let land_derived = if land_weight < 0.3 {
            map(land_weight, 0.3, 0.0, height.min(land_height), self_height)
        } else {
            clamped_map(land_weight, 0.3, 0.5, height.min(land_height), height)
        };
        clamped_map(ocean_weight, 0.0, 0.1, land_derived, self_height)
    }
}

/// TFC's `simpleBeachNoLandBlend`: a beach that ignores the land, just tide line to sea.
pub fn simple_beach_no_land_blend(tide: f64, ocean_weight: f64) -> f64 {
    clamped_map(ocean_weight, 0.0, 0.5, tide - 1.0, tide - 4.0)
}

/// Everything a shore blend needs to know about one column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShoreColumn {
    /// The block column.
    pub x: i32,
    pub z: i32,
    /// The plain weighted height, before any shore change.
    pub height: f64,
    /// Total weight of ocean biomes (not counting shores).
    pub ocean_weight: f64,
    /// `1 - ocean_weight - shore_weight`: land and lakes.
    pub land_weight: f64,
    /// Total weight of shore biomes.
    pub shore_weight: f64,
    /// The strongest shore biome's own weight.
    pub this_weight: f64,
    /// The strongest shore biome.
    pub biome: Biome,
    /// The shores' part of `height`: sum of weight x height over shore biomes.
    pub shore_height: f64,
    /// The land's part of `height`: the same over land (and lake) biomes.
    pub normal_height: f64,
}

/// One column's weights, partitioned into land, shore and ocean.
#[derive(Clone, Copy, Debug, Default)]
pub struct Partition {
    /// Plain weighted height of the whole column.
    pub height: f64,
    /// The land (and lake) biomes' part of `height`.
    pub normal_height: f64,
    /// The shore biomes' part of `height`.
    pub shore_height: f64,
    /// Total shore weight.
    pub shore_weight: f64,
    /// Total ocean weight (shores not included).
    pub ocean_weight: f64,
    /// The strongest biome in each group, with its weight.
    pub normal: Option<(Biome, f64)>,
    pub shore: Option<(Biome, f64)>,
    pub ocean: Option<(Biome, f64)>,
}

impl Partition {
    /// `1 - ocean - shore`.
    pub fn land_weight(&self) -> f64 {
        1.0 - self.ocean_weight - self.shore_weight
    }

    /// The biome the column is (TFC's `biomeAt`): strongest land, the strongest shore if
    /// shores have over half the weight, else the strongest ocean.
    pub fn biome(&self) -> Biome {
        let shore = self
            .shore
            .filter(|_| self.shore_weight > 0.5)
            .map(|(b, _)| b);
        shore
            .or(self.normal.map(|(b, _)| b))
            .or(self.ocean.map(|(b, _)| b))
            .or(self.shore.map(|(b, _)| b))
            .unwrap_or(Biome::Ocean)
    }
}

/// Splits a column's weights into land, shore and ocean, as TFC sums them.
///
/// Shores are checked first (so tidal flats count as shore, not ocean), then ocean by
/// blend group, and everything else (land and lakes) is "normal".
///
/// * `weights`: The column's biome weights.
/// * `biome_height`: Each biome's height at this column.
pub fn partition(weights: &BiomeWeights, mut biome_height: impl FnMut(Biome) -> f64) -> Partition {
    // Keeps the strongest (biome, weight) in a slot. The first of equal weights wins, as
    // TFC's strict `<` does.
    fn keep_strongest(slot: &mut Option<(Biome, f64)>, biome: Biome, weight: f64) {
        if slot.is_none_or(|(_, w)| w < weight) {
            *slot = Some((biome, weight));
        }
    }

    let mut p = Partition::default();
    for (biome, weight) in weights.iter() {
        let part = weight * biome_height(biome);
        p.height += part;
        if is_shore(biome) {
            p.shore_height += part;
            p.shore_weight += weight;
            keep_strongest(&mut p.shore, biome, weight);
        } else if blend_group(biome) == BlendGroup::Ocean {
            p.ocean_weight += weight;
            keep_strongest(&mut p.ocean, biome, weight);
        } else {
            p.normal_height += part;
            keep_strongest(&mut p.normal, biome, weight);
        }
    }
    p
}

/// The noises every shore blend uses, built once per world seed.
pub struct ShoreNoises {
    tide: Box<dyn Noise2D>,
    /// Classic: where cliffs form, 0 (none) to 1 (full).
    classic_cliffs: Box<dyn Noise2D>,
    /// Dunes: the dune heights behind the beach.
    dunes: Box<dyn Noise2D>,
    /// Setback cliffs: the height of the bank above the beach.
    bank: Box<dyn Noise2D>,
    /// Embayments and rocky shores: how far along the shelves a column is.
    shelf_intensity: Box<dyn Noise2D>,
    /// How sharp the steps between shelves are.
    steepness: Box<dyn Noise2D>,
    /// Bumps on the shelf tops.
    roughness: Box<dyn Noise2D>,
    /// Dips in the shelf tops.
    tide_pools: Box<dyn Noise2D>,
    upper_terrace: Box<dyn Noise2D>,
    lower_terrace: Box<dyn Noise2D>,
    /// Rocky shores: one round pool a cell, in some.
    pools: Cellular,
    /// How much wider than usual the pools are.
    pool_size: Box<dyn Noise2D>,
    /// Sea stacks: one a cell, in some.
    stacks: Cellular,
    /// Which have one: near 1.
    crowding: Box<dyn Noise2D>,
    /// Roughens cliffs, in 3D.
    cliffs: OpenSimplex2D,
}

impl ShoreNoises {
    /// The noises for a world seed (the same seed the biome heights use).
    pub fn new(seed: u64) -> Self {
        let warp: OpenSimplex2D = simplex(seed, 0).scaled(-10.0, 10.0).spread(0.05);
        Self {
            tide: tide_level(seed).boxed(),
            classic_cliffs: simplex(seed, 8719234132)
                .octaves(2)
                .spread(0.003)
                .scaled(-0.1, 1.1)
                .boxed(),
            dunes: simplex(seed, 0)
                .spread(0.03)
                .abs()
                .scaled(-2.0, 6.5)
                .warped(warp)
                .boxed(),
            bank: simplex(seed, 0)
                .spread(0.03)
                .abs()
                .scaled(-1.0, 8.0)
                .boxed(),
            shelf_intensity: simplex(seed, 5252)
                .octaves(3)
                .spread(0.03)
                .scaled(-0.8, 1.0)
                .boxed(),
            steepness: simplex(seed, 224)
                .octaves(2)
                .spread(0.11)
                .map(|v| clamped_map(v, -0.7, 0.7, 0.0, 0.3))
                .boxed(),
            roughness: simplex(seed, 0)
                .octaves(3)
                .spread(0.09)
                .scaled(-3.0, 3.0)
                .boxed(),
            tide_pools: simplex(seed, 492)
                .octaves(3)
                .spread(0.09)
                .map(|v| clamped_map(v, -1.0, 0.0, -5.0, 0.0))
                .boxed(),
            upper_terrace: hills(seed, 18.0, 30.0).boxed(),
            lower_terrace: hills(seed, 3.0, 11.0).boxed(),
            pools: Cellular::new(seed.wrapping_add(323)).spread_f64(0.022),
            pool_size: simplex(seed, 0)
                .octaves(3)
                .spread(0.06)
                .map(|v| clamped_map(v, -0.7, 0.7, -0.05, 0.15))
                .boxed(),
            stacks: Cellular::new(seed.wrapping_add(323)).spread_f64(0.05),
            crowding: simplex(seed, 5424)
                .octaves(2)
                .map(|v| 1.0 - v.abs())
                .spread(0.015)
                .boxed(),
            cliffs: simplex(seed, 0).improved_xz().octaves(2).spread(jf(0.1)),
        }
    }

    /// The tide line at a column.
    pub fn tide(&self, x: i32, z: i32) -> f64 {
        self.tide.get(x as f64, z as f64)
    }

    /// The height one shore blend gives a column (each `ShoreNoise` sampler's
    /// `setColumnAndSampleHeight`).
    pub fn height(&self, blend: ShoreBlend, c: &ShoreColumn) -> f64 {
        let (x, z) = (c.x as f64, c.z as f64);
        match blend {
            ShoreBlend::None => c.height,
            ShoreBlend::Classic => self.classic(c),
            ShoreBlend::Sandy => {
                simple_beach(self.tide(c.x, c.z), c.height, c.land_weight, c.ocean_weight)
            }
            ShoreBlend::Dunes => {
                let tide = self.tide(c.x, c.z);
                let sand = simple_beach(tide, c.height, c.land_weight, c.ocean_weight);
                let full_dunes = self.dunes.get(x, z) + sand;
                let dunes = if c.ocean_weight > 0.0 {
                    clamped_map(c.ocean_weight, 0.0, 0.25, full_dunes, tide - 4.0)
                } else {
                    full_dunes
                };
                clamped_map(c.this_weight, 0.5, 1.0, sand, dunes)
            }
            ShoreBlend::SetbackCliffs => {
                let tide = self.tide(c.x, c.z);
                let sand = simple_beach_no_land_blend(tide, c.ocean_weight);
                let full_bank = self.bank.get(x, z) + sand;
                if c.land_weight >= CLIFF_FOOT {
                    // The cliffs themselves: keep the land's height.
                    return c.height;
                }
                let bank = if c.ocean_weight > 0.0 {
                    clamped_map(c.ocean_weight, 0.0, 0.25, full_bank, tide - 4.0)
                } else {
                    full_bank
                };
                clamped_map(c.this_weight + c.land_weight / 2.0, 0.5, 1.0, sand, bank)
            }
            ShoreBlend::Embayments => {
                let tide = self.tide(c.x, c.z);
                let sand = simple_beach(tide, c.height, c.land_weight, c.ocean_weight);
                self.shelves(c, sand, None)
            }
            ShoreBlend::RockyShores => {
                let tide = self.tide(c.x, c.z);
                self.shelves(c, tide - 4.0, Some(SEA_LEVEL + 3.0))
            }
            ShoreBlend::UpperTerrace => self.upper_terrace.get(x, z),
            ShoreBlend::LowerTerrace => self.lower_terrace.get(x, z),
            ShoreBlend::SeaStacks => clamped_map(
                c.ocean_weight,
                0.0,
                0.5,
                c.height,
                c.shore_height / c.shore_weight,
            ),
        }
    }

    /// Classic: re-weights shore against land with a sharp step (a cliff), but only above
    /// the biome's shore base height, and only ever lowering the terrain.
    fn classic(&self, c: &ShoreColumn) -> f64 {
        let base = shore_base_height(c.biome);
        let influence = (self.classic_cliffs.get(c.x as f64, c.z as f64)
            + map(c.height, base, base + 20.0, 0.0, 0.6))
        .clamp(0.0, 1.0);
        let influence = 1.0 - (1.0 - influence) * (1.0 - influence);

        let x2 = influence * (0.515 - 0.8) + 0.8;
        let y2 = 1.15 - 0.3 * x2;
        // A steep rise in shore weight over [0.5, x2] (the cliff), then a gentle one (the
        // flat at its foot).
        let shore_weight = if c.shore_weight < x2 {
            map(c.shore_weight, 0.5, x2, 0.5, y2)
        } else {
            map(c.shore_weight, x2, 1.0, y2, 1.0)
        };
        let normal_weight = 1.0 - shore_weight;
        let adjusted = (shore_weight / c.shore_weight) * c.shore_height
            + (normal_weight / (1.0 - c.shore_weight)) * c.normal_height;
        // An all-shore column divides 0 by 0. In Java that NaN makes `max` NaN too, and
        // the comparison then keeps the height; Rust's `max` would drop the NaN instead.
        if adjusted.is_nan() {
            return c.height;
        }
        c.height.min(adjusted.max(base))
    }

    /// Embayments and rocky shores: flat rock shelves at fixed heights above sea level,
    /// with the column's place among them set by noise and how near the sea it is.
    ///
    /// * `bottom`: Where the lowest step ends: the beach (embayments) or under the tide
    ///   line (rocky shores).
    /// * `low_shelf`: Rocky shores have a third, low shelf at this base height.
    fn shelves(&self, c: &ShoreColumn, bottom: f64, low_shelf: Option<f64>) -> f64 {
        let (x, z) = (c.x as f64, c.z as f64);

        let roughness = self.shelf_roughness(x, z);
        let top = SEA_LEVEL + roughness + 15.0;
        let mid = SEA_LEVEL + roughness + 9.0;

        let progress = self.shelf_progress(c);
        let steep = self.steepness.get(x, z);

        if progress > TOP_EDGE + steep {
            top
        } else if progress > TOP_EDGE {
            map(progress, TOP_EDGE, TOP_EDGE + steep, mid, top)
        } else if progress > MID_EDGE + steep {
            mid
        } else {
            match low_shelf {
                // Embayments: from the middle shelf straight down to the beach.
                None if progress > MID_EDGE => {
                    map(progress, MID_EDGE, MID_EDGE + steep, bottom, mid)
                }
                None => bottom,
                // Rocky shores: one more shelf, then into the sea.
                Some(low_base) => {
                    let low = low_base + roughness;
                    if progress > MID_EDGE {
                        map(progress, MID_EDGE, MID_EDGE + steep, low, mid)
                    } else if progress > LOW_EDGE - steep {
                        low
                    } else {
                        bottom
                    }
                }
            }
        }
    }

    /// How far over its usual height a rock shelf is at a column, dips included.
    fn shelf_roughness(&self, x: f64, z: f64) -> f64 {
        self.roughness.get(x, z) + self.tide_pools.get(x, z)
    }

    /// How far up the rock shelves a column is, from the sea (under [`LOW_EDGE`]) to the top
    /// one (over [`TOP_EDGE`]).
    fn shelf_progress(&self, c: &ShoreColumn) -> f64 {
        let base = self.shelf_intensity.get(f64::from(c.x), f64::from(c.z));
        if c.ocean_weight > 0.10 {
            clamped_map(c.ocean_weight, 0.1, 0.3, base, base - c.ocean_weight * 3.0)
        } else {
            let land = clamped_map(c.land_weight, 0.4, 0.0, base + c.land_weight * 2.0, base);
            clamped_map(c.ocean_weight, 0.0, 0.1, base + land, base)
        }
    }

    /// Mixes every shore blend in the column by its share of the weight (TFC's
    /// `adjustHeightForShoreContributions`). Each blend is sampled once.
    pub fn blend(&self, weights: &BiomeWeights, c: &ShoreColumn) -> f64 {
        let mut by_type = [0.0; ShoreBlend::ALL.len()];
        for (biome, weight) in weights.iter() {
            by_type[shore_blend(biome) as usize] += weight;
        }
        ShoreBlend::ALL
            .iter()
            .zip(by_type)
            .filter(|&(_, w)| w > 0.0)
            .map(|(&blend, w)| w * self.height(blend, c))
            .sum()
    }
}

/// How wide a notch or an overhang is at a height: a parabola, `foot` wide at 0 and `head` at
/// `full`, and `head` from where it gets there (TFC's `widthFunction`).
///
/// * `y`: The height over the foot.
/// * `full`: The height of the head over it.
/// * `foot`, `head`: The widths.
///
/// Returns the width.
fn curve(y: f64, full: f64, foot: f64, head: f64) -> f64 {
    let width = foot + (y * y / (full * full)) * (head - foot);
    if foot > head {
        width.max(head)
    } else {
        width.min(head)
    }
}

/// How open the sea stacks' and terraces' air is: well over what a cell needs, so it wins over
/// the other biomes in the column.
const CLEARED: f64 = 3.0;

/// How one kind of shore opens a column in 3D (each `ShoreNoise` sampler's `noise`), in place of
/// the biomes' own openings.
pub struct ShoreCarving<'a> {
    /// Roughens cliffs in 3D (TFC's `BiomeNoise.cliffNoise`).
    cliffs: &'a OpenSimplex2D,
    /// The column, in blocks.
    x: f64,
    z: f64,
    shape: ShoreShape,
}

/// What a shore opens: see each [`ShoreBlend`].
#[derive(Clone, Copy, Debug)]
enum ShoreShape {
    /// A beach at the edge of its biome: what's over the sand is worn away, the higher the more.
    Sandy { sand: f64, weight: f64 },
    /// A rough cliff standing over a low bank.
    SetbackCliffs {
        bank: f64,
        /// The land's height: the top of the cliff.
        top: f64,
        land_weight: f64,
    },
    /// Rock shelves over a beach, with notches cut in under the middle one.
    Embayments {
        tide: f64,
        sand: f64,
        /// How far up the shelves the column is: see [`ShoreNoises::shelf_progress`].
        progress: f64,
        height: f64,
        middle: f64,
    },
    /// Rock shelves over the sea, with notches under the lowest and round pools worn down
    /// through all of them.
    RockyShores {
        /// The sea's edge: solid under it.
        edge: f64,
        progress: f64,
        height: f64,
        low: f64,
        top: f64,
        /// The squared distance from a pool's middle, and how much wider than usual it is.
        pool: f64,
        pool_size: f64,
    },
    /// Everything over the beach gone but the stacks, and the cliff behind them.
    SeaStacks {
        tide: f64,
        sand: f64,
        land_weight: f64,
        /// 1 by the beach, to 0 out at sea, where the stacks end.
        standing: f64,
        /// How far from a stack's middle, squared; 3 or so where there's none.
        distance: f64,
    },
    /// The high step, its cliff standing over the low one, and the sea's cliff under that.
    UpperTerrace {
        sand: f64,
        land_weight: f64,
        ocean_weight: f64,
        lower: f64,
    },
    /// The low step, its cliff hanging over the sea.
    LowerTerrace { sand: f64, ocean_weight: f64 },
}

impl ShoreCarving<'_> {
    /// A y every shore is solid under: lower than the sand ever lies (`tide - 4`, and a bank
    /// up to 1 under it).
    pub const LOWEST: i32 = SEA_LEVEL as i32 - 8;

    /// How open a cell is: over 0.4 is open, 0 or less is rock.
    ///
    /// * `y`: Its height (TFC y).
    pub fn noise(&self, y: i32) -> f64 {
        let y = f64::from(y);
        match self.shape {
            ShoreShape::Sandy { sand, weight } => {
                if y <= sand || weight > 0.5 {
                    0.0
                } else {
                    ((y - sand) * 0.125).clamp(0.0, 1.0) * map(weight, 0.0, 0.5, 0.7, 0.0)
                }
            }
            ShoreShape::SetbackCliffs {
                bank,
                top,
                land_weight,
            } => {
                if y <= bank {
                    0.0
                } else if land_weight >= CLIFF_FOOT {
                    // The cliff leans back with the land's weight, as rough as its middle is near.
                    let up = clamped_map(y, bank, top, 0.30, 1.0);
                    let back = clamped_map(land_weight, CLIFF_FOOT, 0.45, 0.0, 1.0);
                    let middle = |v: f64| (3.0 - 6.0 * (v - 0.5).abs()).min(1.0);
                    let rough = middle(up) * middle(back) * self.cliffs.get_3d(self.x, y, self.z);
                    (up - rough - back) * 3.0
                } else {
                    0.7
                }
            }
            ShoreShape::Embayments {
                tide,
                sand,
                progress,
                height,
                middle,
            } => {
                if y <= sand {
                    -0.6
                } else if height <= middle {
                    let depth = self.cliffs.get_3d(self.x, y, self.z) * 0.06 + 0.06;
                    let edge = curve(y - tide, middle - tide, MID_EDGE + depth, MID_EDGE);
                    0.4 + 3.0 * (edge - progress)
                } else if y <= height {
                    0.0
                } else {
                    0.7
                }
            }
            ShoreShape::RockyShores {
                edge,
                progress,
                height,
                low,
                top,
                pool,
                pool_size,
            } => {
                if y <= edge {
                    return 0.0;
                }
                if y >= height {
                    return 0.7;
                }
                let notch = if height <= low {
                    let notch = curve(y - edge, low - edge, LOW_EDGE + 0.11, LOW_EDGE);
                    0.4 + 3.0 * (notch - progress)
                } else {
                    0.0
                };
                if pool < 0.25 {
                    let width = curve(y - edge, top - edge, 0.25 - pool_size, 0.12 - pool_size);
                    notch.max(3.0 * (width - pool))
                } else {
                    notch
                }
            }
            ShoreShape::SeaStacks {
                tide,
                sand,
                land_weight,
                standing,
                distance,
            } => {
                if y <= sand {
                    return 0.0;
                }
                // Stacks are narrow at the foot, where the waves are, and wider up to 14 over
                // the sea.
                let (foot, head) = (tide + 1.0, SEA_LEVEL + 14.0);
                let up = y - foot;
                let rough = 0.04 * self.cliffs.get_3d(self.x, up, self.z).abs();
                let width = curve(
                    up,
                    head - foot,
                    (0.06 + rough) * standing,
                    (0.18 + rough) * standing,
                );
                let stacks = ((distance - width) * 10.0).clamp(0.0, 1.0)
                    * clamped_map(y, foot, head, CLEARED, 0.75);
                if land_weight >= 0.22 + rough {
                    let cliff = curve(up, head - foot, 0.26 + rough, 0.22 + rough);
                    stacks.min(((cliff - land_weight) * 10.0).clamp(0.0, 1.0) * CLEARED)
                } else {
                    stacks
                }
            }
            ShoreShape::UpperTerrace {
                sand,
                land_weight,
                ocean_weight,
                lower,
            } => {
                if y < lower {
                    return self.sea_cliff(y, sand, ocean_weight);
                }
                let (foot, head) = (SEA_LEVEL + 11.0, SEA_LEVEL + 25.0);
                let up = y - foot;
                let rough = 0.04 * self.cliffs.get_3d(self.x, up, self.z).abs();
                if land_weight >= 0.32 + rough {
                    let cliff = curve(up, head - foot, 0.36 + rough, 0.32 + rough);
                    ((cliff - land_weight) * 10.0).clamp(0.0, 1.0) * CLEARED
                } else {
                    clamped_map(y, lower, lower + 6.0, 0.0, CLEARED)
                }
            }
            ShoreShape::LowerTerrace { sand, ocean_weight } => {
                self.sea_cliff(y, sand, ocean_weight)
            }
        }
    }

    /// The cliff the low terrace ends in: hanging over the sea, 4 under it to 11 over.
    ///
    /// * `y`: The cell's height.
    /// * `sand`: The beach's: solid under it.
    /// * `ocean_weight`: How much of the column is sea.
    ///
    /// Returns how open the cell is.
    fn sea_cliff(&self, y: f64, sand: f64, ocean_weight: f64) -> f64 {
        if y <= sand {
            return 0.0;
        }
        let (foot, head) = (SEA_LEVEL - 4.0, SEA_LEVEL + 11.0);
        let up = y - foot;
        let rough = 0.12 * self.cliffs.get_3d(self.x, up, self.z).abs();
        if ocean_weight >= 0.22 - rough {
            let cliff = curve(up, head - foot, 0.22 - rough, 0.26 - rough);
            ((ocean_weight - cliff) * 20.0).clamp(0.0, 1.0) * CLEARED
        } else {
            0.0
        }
    }
}

impl ShoreNoises {
    /// What each kind of shore in a column opens under its ground.
    ///
    /// * `weights`: The column's biome weights.
    /// * `c`: The column.
    ///
    /// Returns them with their weights: only those that open anything.
    pub fn carvings(
        &self,
        weights: &BiomeWeights,
        c: &ShoreColumn,
    ) -> Vec<(f64, ShoreCarving<'_>)> {
        let mut by_type = [0.0; ShoreBlend::ALL.len()];
        for (biome, weight) in weights.iter() {
            by_type[shore_blend(biome) as usize] += weight;
        }
        ShoreBlend::ALL
            .iter()
            .zip(by_type)
            .filter(|&(_, w)| w > 0.0)
            .filter_map(|(&blend, w)| Some((w, self.carving(blend, c)?)))
            .collect()
    }

    /// What one kind of shore opens under a column (each `ShoreNoise` sampler's
    /// `setColumnAndSampleHeight`, for what its `noise` then needs).
    ///
    /// * `blend`: The kind.
    /// * `c`: The column.
    ///
    /// Returns it, or `None` if it opens nothing.
    pub fn carving(&self, blend: ShoreBlend, c: &ShoreColumn) -> Option<ShoreCarving<'_>> {
        let (x, z) = (f64::from(c.x), f64::from(c.z));
        let tide = self.tide(c.x, c.z);
        let sand = || simple_beach(tide, c.height, c.land_weight, c.ocean_weight);
        let shape = match blend {
            ShoreBlend::None | ShoreBlend::Classic | ShoreBlend::Dunes => return None,
            // Away from its edge, all solid.
            ShoreBlend::Sandy if c.this_weight > 0.5 => return None,
            ShoreBlend::Sandy => ShoreShape::Sandy {
                sand: sand(),
                weight: c.this_weight,
            },
            ShoreBlend::SetbackCliffs => ShoreShape::SetbackCliffs {
                bank: if c.land_weight >= CLIFF_FOOT {
                    // Under the cliff, the bank goes on as if there were no cliff.
                    self.bank.get(x, z) + simple_beach_no_land_blend(tide, c.ocean_weight)
                } else {
                    self.height(blend, c)
                },
                top: c.height,
                land_weight: c.land_weight,
            },
            ShoreBlend::Embayments => ShoreShape::Embayments {
                tide,
                sand: sand(),
                progress: self.shelf_progress(c),
                height: self.height(blend, c),
                middle: SEA_LEVEL + self.shelf_roughness(x, z) + 9.0,
            },
            ShoreBlend::RockyShores => {
                let rough = self.shelf_roughness(x, z);
                let cell = self.pools.cell(x, z);
                ShoreShape::RockyShores {
                    edge: tide - 4.0,
                    progress: self.shelf_progress(c),
                    height: self.height(blend, c),
                    low: SEA_LEVEL + rough + 3.0,
                    top: SEA_LEVEL + rough + 15.0,
                    // Most cells far from any other have none.
                    pool: if cell.noise > 0.25 && cell.f2 >= 0.5 {
                        1.0
                    } else {
                        cell.f1
                    },
                    pool_size: self.pool_size.get(x, z),
                }
            }
            ShoreBlend::SeaStacks => ShoreShape::SeaStacks {
                tide,
                // Where there's only this shore, high tide covers the beach.
                sand: clamped_map(c.this_weight, 0.5, 0.8, sand(), sand().min(tide - 1.0)),
                land_weight: c.land_weight,
                standing: clamped_map(c.ocean_weight, 0.1, 0.25, 1.0, 0.0),
                distance: self.stack_distance(x, z),
            },
            ShoreBlend::UpperTerrace => ShoreShape::UpperTerrace {
                sand: sand(),
                land_weight: c.land_weight,
                ocean_weight: c.ocean_weight,
                lower: self.lower_terrace.get(x, z),
            },
            ShoreBlend::LowerTerrace => ShoreShape::LowerTerrace {
                sand: sand(),
                ocean_weight: c.ocean_weight,
            },
        };
        Some(ShoreCarving {
            cliffs: &self.cliffs,
            x,
            z,
            shape,
        })
    }

    /// How far a column is from the middle of a sea stack, squared, in cells of the noise that
    /// places them: one a cell, where the slow noise at its centre is near 0.
    ///
    /// * `x`, `z`: The column, in blocks.
    ///
    /// Returns the distance: 3 to 9 in a cell with no stack. Near a cell's edge it's more,
    /// which leaves gaps between stacks, but less so where they're crowded: there they join up
    /// into arches and walls.
    fn stack_distance(&self, x: f64, z: f64) -> f64 {
        let cell = self.stacks.cell(x, z);
        let from_edge = if cell.f1 > 0.0 {
            cell.f2 - cell.f1
        } else {
            1.0
        };
        let at_edge = clamped_map(self.crowding.get(x, z), 0.2, 0.6, 3.0, 1.0);
        let distance = if self.crowding.get(cell.x, cell.z) < 0.85 {
            CLEARED
        } else {
            cell.f1
        };
        distance * clamped_map(from_edge.abs(), 0.0, 0.25, at_edge, 1.0)
    }
}

/// A column's height and biome: after shores and the tide clamp here, then rivers and
/// the centred features (volcanoes) in `ChunkGenerator::column`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    /// The terrain's height.
    pub height: f64,
    /// The column's biome.
    pub biome: Biome,
    /// The height before the centred features raised (or set) it: the same as `height`
    /// until they're applied, and wherever there are none (TFC's `preVolcanicHeight`).
    pub pre_volcanic_height: f64,
    /// The height before the rivers cut it.
    pub pre_river_height: f64,
    /// What the shores went by, if any shore is in the column's blend.
    pub shore: Option<ShoreColumn>,
}

impl Column {
    /// How deep under the surface nothing may carve the terrain (TFC's
    /// `surfaceIntegrityDepth`): three times the whole blocks a centred feature raised
    /// the column by, so a volcano's flanks stay solid; 0 where nothing raised it.
    /// The biomes' and shores' openings go by it ([`crate::hollow`]); caves and rivers ignore
    /// it.
    ///
    /// Returns the depth, in blocks.
    pub fn surface_integrity_depth(&self) -> i32 {
        let raised = self.height - self.pre_volcanic_height;
        // Java's `(int) delta * 3`: the cast binds first, truncating.
        if raised > 0.0 { raised as i32 * 3 } else { 0 }
    }
}

/// The column's height and biome (TFC's `sampleColumnHeightAndBiome`, up to rivers).
///
/// 1. [`partition`] the weights.
/// 2. If there's any shore: reshape the height with [`ShoreNoises::blend`], and if
///    shores have over half the weight, the column is the strongest shore.
/// 3. Tide clamp: where ocean weight is at least 0.25, as land weight falls from 0.36
///    to 0.32, the height is pulled down to at most `tide - 4`.
///
/// * `weights`: The column's biome weights.
/// * `biome_height`: Each biome's own height here.
/// * `shores`: The shore noises.
/// * `x`, `z`: The column.
pub fn sample_column(
    weights: &BiomeWeights,
    biome_height: impl FnMut(Biome) -> f64,
    shores: &ShoreNoises,
    x: i32,
    z: i32,
) -> Column {
    let p = partition(weights, biome_height);
    let land_weight = p.land_weight();
    let mut height = p.height;

    let shore = p.shore.filter(|_| p.shore_weight > 0.0);
    let shore = shore.map(|(shore_biome, this_weight)| ShoreColumn {
        x,
        z,
        height,
        ocean_weight: p.ocean_weight,
        land_weight,
        shore_weight: p.shore_weight,
        this_weight,
        biome: shore_biome,
        shore_height: p.shore_height,
        normal_height: p.normal_height,
    });
    if let Some(column) = &shore {
        height = shores.blend(weights, column);
    }

    if p.ocean_weight >= 0.25 {
        let sea_edge = shores.tide(x, z) - 4.0;
        height = clamped_map(land_weight, 0.32, 0.36, height.min(sea_edge), height);
    }

    Column {
        height,
        biome: p.biome(),
        pre_volcanic_height: height,
        pre_river_height: height,
        shore,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Biome::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn weights(entries: &[(Biome, f64)]) -> BiomeWeights {
        let mut w = BiomeWeights::default();
        for &(b, x) in entries {
            w.add(b, x);
        }
        w
    }

    // ---- classification ----

    #[test]
    fn every_shore_biome_has_a_blend_and_nothing_else_does() {
        // All the shores the biome layers place, plus the ones TFC flags directly.
        for land in [
            Plains,
            Hills,
            RollingHills,
            Highlands,
            Plateau,
            PlateauWide,
            OldMountains,
            IceSheet,
        ] {
            let shore = land.shore();
            assert!(
                is_shore(shore),
                "{land:?}'s shore {shore:?} should count as shore"
            );
            assert_ne!(shore_blend(shore), ShoreBlend::None, "{shore:?}");
        }
        for biome in [Plains, Ocean, DeepOcean, Mountains, Lake, Hills] {
            assert!(!is_shore(biome), "{biome:?}");
            assert_eq!(shore_blend(biome), ShoreBlend::None, "{biome:?}");
        }
    }

    #[test]
    fn blend_types_index_their_own_slot() {
        for (i, blend) in ShoreBlend::ALL.iter().enumerate() {
            assert_eq!(*blend as usize, i, "{blend:?}");
        }
    }

    #[test]
    fn shore_base_heights_are_relative_to_sea_level() {
        assert_eq!(shore_base_height(Shore), SEA_LEVEL - 4.0);
        assert_eq!(shore_base_height(IceSheetShore), SEA_LEVEL - 12.0);
        assert_eq!(shore_base_height(Embayments), SEA_LEVEL);
    }

    // ---- tide and beaches ----

    #[test]
    fn the_tide_line_stays_near_sea_level() {
        let tide = tide_level(42);
        for i in 0..2000 {
            let t = tide.get(i as f64 * 37.0, i as f64 * -53.0);
            // 63..67 from the clamp, plus or minus 1 from the wobble.
            assert!((SEA_LEVEL - 1.0..=SEA_LEVEL + 5.0).contains(&t), "{t}");
        }
    }

    #[test]
    fn simple_beach_matches_tfc_at_its_landmarks() {
        let tide = 65.0;
        // Mostly sea: tide - 4.
        assert!(close(simple_beach(tide, 90.0, 0.0, 0.25), tide - 4.0));
        // The shore itself, no land or sea: tide - 2.
        assert!(close(simple_beach(tide, 90.0, 0.0, 0.0), tide - 2.0));
        // Land at 30%: capped at tide + 2, whatever the land's height.
        assert!(close(simple_beach(tide, 90.0, 0.3, 0.0), tide + 2.0));
        // Land at half or more: the land's own height.
        assert!(close(simple_beach(tide, 90.0, 0.5, 0.0), 90.0));
        // Low land is never raised to the beach.
        assert!(close(simple_beach(tide, 60.0, 0.3, 0.0), 60.0));
    }

    #[test]
    fn simple_beach_is_continuous_across_its_branches() {
        let tide = 64.0;
        for (a, b) in [
            ((0.0, 0.1 - 1e-9), (0.0, 0.1 + 1e-9)),
            ((0.3 - 1e-9, 0.0), (0.3 + 1e-9, 0.0)),
        ] {
            let ha = simple_beach(tide, 80.0, a.0, a.1);
            let hb = simple_beach(tide, 80.0, b.0, b.1);
            assert!((ha - hb).abs() < 1e-6, "{ha} vs {hb}");
        }
    }

    // ---- partition ----

    #[test]
    fn partition_splits_weights_and_heights_by_group() {
        let w = weights(&[(Plains, 0.5), (Shore, 0.3), (Ocean, 0.2)]);
        let heights = |b: Biome| match b {
            Plains => 70.0,
            Shore => 64.0,
            _ => 40.0,
        };
        let p = partition(&w, heights);
        assert!(close(p.height, 0.5 * 70.0 + 0.3 * 64.0 + 0.2 * 40.0));
        assert!(close(p.normal_height, 35.0));
        assert!(close(p.shore_height, 0.3 * 64.0));
        assert!(close(p.shore_weight, 0.3));
        assert!(close(p.ocean_weight, 0.2));
        assert!(close(p.land_weight(), 0.5));
        assert_eq!(p.normal.map(|(b, _)| b), Some(Plains));
    }

    #[test]
    fn tidal_flats_count_as_shore_not_ocean() {
        let p = partition(&weights(&[(TidalFlats, 1.0)]), |_| 60.0);
        assert!(close(p.shore_weight, 1.0));
        assert!(close(p.ocean_weight, 0.0));
    }

    #[test]
    fn lakes_count_as_land() {
        let p = partition(&weights(&[(Lake, 0.6), (Ocean, 0.4)]), |_| 60.0);
        assert!(close(p.land_weight(), 0.6));
        assert_eq!(p.biome(), Lake);
    }

    #[test]
    fn column_biome_prefers_land_then_a_majority_shore_then_ocean() {
        // Land beats a bigger ocean...
        let p = partition(&weights(&[(Plains, 0.2), (Ocean, 0.8)]), |_| 60.0);
        assert_eq!(p.biome(), Plains);
        // ...a shore only wins with over half the weight...
        let p = partition(
            &weights(&[(Plains, 0.2), (Shore, 0.45), (Ocean, 0.35)]),
            |_| 60.0,
        );
        assert_eq!(p.biome(), Plains);
        let p = partition(
            &weights(&[(Plains, 0.2), (Shore, 0.55), (Ocean, 0.25)]),
            |_| 60.0,
        );
        assert_eq!(p.biome(), Shore);
        // ...and ocean only where there's no land.
        let p = partition(&weights(&[(DeepOcean, 0.3), (Ocean, 0.7)]), |_| 40.0);
        assert_eq!(p.biome(), Ocean);
    }

    // ---- sample_column ----

    #[test]
    fn inland_columns_are_untouched() {
        let shores = ShoreNoises::new(42);
        let w = weights(&[(Plains, 0.7), (Hills, 0.3)]);
        let c = sample_column(
            &w,
            |b| if b == Plains { 70.0 } else { 90.0 },
            &shores,
            100,
            -40,
        );
        assert!(close(c.height, 0.7 * 70.0 + 0.3 * 90.0));
        assert_eq!(c.biome, Plains);
    }

    #[test]
    fn open_sea_is_untouched_by_the_tide_clamp() {
        // With no land, land weight is 0 and the clamp keeps min(height, tide - 4):
        // deep sea floor is already lower, so it's unchanged.
        let shores = ShoreNoises::new(42);
        let c = sample_column(&weights(&[(Ocean, 1.0)]), |_| 40.0, &shores, 5, 5);
        assert!(close(c.height, 40.0));
    }

    #[test]
    fn the_tide_clamp_pulls_coastal_land_down_to_the_waterline() {
        // Mostly sea with a little high land: pulled down to tide - 4.
        let shores = ShoreNoises::new(42);
        let w = weights(&[(Hills, 0.3), (Ocean, 0.7)]);
        let c = sample_column(&w, |b| if b == Hills { 120.0 } else { 40.0 }, &shores, 0, 0);
        let edge = shores.tide(0, 0) - 4.0;
        assert!(close(c.height, edge.min(0.3 * 120.0 + 0.7 * 40.0)));

        // Enough land (land weight at least 0.36): no clamp.
        let w = weights(&[(Hills, 0.4), (Ocean, 0.6)]);
        let c = sample_column(&w, |b| if b == Hills { 120.0 } else { 40.0 }, &shores, 0, 0);
        assert!(close(c.height, 0.4 * 120.0 + 0.6 * 40.0));
    }

    #[test]
    fn a_sandy_shore_with_no_land_sits_just_under_the_tide_line() {
        let shores = ShoreNoises::new(42);
        let c = sample_column(&weights(&[(Shore, 1.0)]), |_| 66.0, &shores, 12, 34);
        assert!(close(c.height, shores.tide(12, 34) - 2.0));
        assert_eq!(c.biome, Shore);
    }

    #[test]
    fn every_blend_gives_a_finite_height_near_the_sea() {
        let shores = ShoreNoises::new(42);
        let mixes = [(0.0, 0.0), (0.2, 0.0), (0.0, 0.2), (0.4, 0.3), (0.1, 0.6)];
        for blend in ShoreBlend::ALL {
            for i in 0..200 {
                for &(land, ocean) in &mixes {
                    let shore = 1.0 - land - ocean;
                    let c = ShoreColumn {
                        x: i * 13,
                        z: i * -7,
                        height: 70.0,
                        ocean_weight: ocean,
                        land_weight: land,
                        shore_weight: shore,
                        this_weight: shore,
                        biome: Shore,
                        shore_height: shore * 64.0,
                        normal_height: land * 80.0,
                    };
                    let h = shores.height(blend, &c);
                    assert!(h.is_finite() && (0.0..200.0).contains(&h), "{blend:?}: {h}");
                }
            }
        }
    }
}
