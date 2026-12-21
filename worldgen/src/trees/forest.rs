//! Forests: how wooded each chunk is, which species grow there, and where the trees
//! go (TFC's `ForestType`, `createOverworldForestLayer` and `ForestFeature`).
//!
//! 1. **The forest layer** ([`forest_stack`]) gives every chunk a [`ForestType`]: none,
//!    savanna, sparse, edge, secondary or old-growth ("primary") forest, or dead. It
//!    starts as noise (forest or grassland, in patches about 512 blocks across), then
//!    random swaps and zooms break that up, and forests get edges.
//! 2. **The species** ([`ForestEntry`]): each has a climate it grows in. A column's
//!    candidates are the species whose climate fits, best fit first.
//! 3. **The soil** ([`place_forest`]), first, in every chunk: each species that could
//!    grow at the chunk's corner brings its soil area (duff, podzol or alfisol, see
//!    [`crate::soil_discs`]), which changes the soil where the forest is thick.
//! 4. **The trees**, also in [`place_forest`]: the forest type decides how many trees a
//!    chunk tries, and how many species it mixes; each tree picks a spot and a species,
//!    then a normal, dead or old-growth tree of that species. A "floating" species
//!    (mangrove) stands its tree on the water's surface, or just above it, and lets its
//!    roots reach down.
//! 5. **The forest floor**, also in [`place_forest`]: bushes, then if any tree grew,
//!    twigs and fallen leaves scattered about, drifts of fallen leaves, and now and then
//!    a fallen log. Each picks its species the same way the trees do.
//!
//! Near a species' cold limit (within 5 °C of it, certainly within 2.5), a tree of the
//! five that can (aspen, Douglas fir, pine, spruce, white cedar) may come up as
//! krummholz instead: a stunted shrub of a tree, a column 1 to 4 blocks tall
//! ([`TerrainBlock::Krummholz`]).

use super::{
    table::{DEAD_FOREST_ENTRIES, FOREST_ENTRIES, MANGROVE_FOREST_ENTRIES},
    tree::{Site, Tree, grows_on},
};
use crate::{
    biome::Biome,
    features::{Condition, Ground, Placement, Placements, Step, ground, replaceable},
    fill::{SEA_LEVEL_Y, TerrainBlock, TerrainChunk},
    layer::{AdjacentLayer, Area, Layer, Neighbours, cell_rng, zoom::ZoomLayer},
    noise::{Noise2D, OpenSimplex2D},
    rng::Rng,
    soil_discs::{SoilArea, place_soil_area},
    surface::ChunkClimate,
    wood::{Axis, Layers, MAX_FALLEN_LEAVES, Wood, WoodPart},
};

// ---- forest types ----

/// The broad kind of a [`ForestType`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubType {
    None,
    Savanna,
    Primary,
    Secondary,
    Edge,
    Dead,
}

/// How wooded a chunk is (TFC's `ForestType`, in its order).
///
/// "Monoculture", "diverse" and "alternate" say how many species mix: one, two, or
/// three with the best fits skipped (so a forest of second- and third-best species).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ForestType {
    Grassland,
    Clearing,
    Shrubland,
    Sparse,
    SavannaMonoculture,
    SavannaDiverse,
    SavannaAlternate,
    SavannaShrubMonoculture,
    SavannaShrubDiverse,
    SavannaShrubAlternate,
    PrimaryMonoculture,
    PrimaryDiverse,
    PrimaryAlternate,
    SecondaryMonoculture,
    SecondaryMonocultureTall,
    SecondaryDiverse,
    SecondaryBamboo,
    SecondaryDiverseTall,
    SecondaryDense,
    SecondaryDenseTall,
    SecondaryAlternate,
    EdgeMonoculture,
    EdgeDiverse,
    EdgeAlternate,
    EdgeBamboo,
    DeadMonoculture,
    DeadDiverse,
    DeadAlternate,
    DeadBamboo,
}

/// A forest type's numbers (TFC's `ForestType` constructor arguments).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForestStats {
    pub sub_type: SubType,
    /// How dense, 0 to 4.
    pub density: u8,
    /// Trees tried per chunk, `min..=max`.
    pub trees: (u32, u32),
    pub groundcover: (u32, u32),
    pub leaf_piles: (u32, u32),
    pub bushes: (u32, u32),
    /// How many of the best-fitting species may grow.
    pub max_tree_types: usize,
    /// The chance a chunk gets anything at all.
    pub per_chunk_chance: f32,
    /// How many of the best fits an "alternate" forest skips.
    pub alternate_size: usize,
}

impl ForestType {
    /// Every forest type, in TFC's order.
    pub const ALL: [ForestType; 29] = {
        use ForestType::*;
        [
            Grassland,
            Clearing,
            Shrubland,
            Sparse,
            SavannaMonoculture,
            SavannaDiverse,
            SavannaAlternate,
            SavannaShrubMonoculture,
            SavannaShrubDiverse,
            SavannaShrubAlternate,
            PrimaryMonoculture,
            PrimaryDiverse,
            PrimaryAlternate,
            SecondaryMonoculture,
            SecondaryMonocultureTall,
            SecondaryDiverse,
            SecondaryBamboo,
            SecondaryDiverseTall,
            SecondaryDense,
            SecondaryDenseTall,
            SecondaryAlternate,
            EdgeMonoculture,
            EdgeDiverse,
            EdgeAlternate,
            EdgeBamboo,
            DeadMonoculture,
            DeadDiverse,
            DeadAlternate,
            DeadBamboo,
        ]
    };

    /// This type's numbers, straight from TFC's table.
    pub fn stats(self) -> ForestStats {
        use ForestType::*;
        use SubType as S;
        let s = |sub_type,
                 density,
                 trees,
                 groundcover,
                 leaf_piles,
                 bushes,
                 max_tree_types,
                 per_chunk_chance,
                 alternate_size| {
            ForestStats {
                sub_type,
                density,
                trees,
                groundcover,
                leaf_piles,
                bushes,
                max_tree_types,
                per_chunk_chance,
                alternate_size,
            }
        };
        match self {
            Grassland | Clearing => s(S::None, 0, (0, 0), (0, 0), (0, 0), (0, 0), 2, 0.0, 0),
            Shrubland => s(S::None, 0, (0, 0), (10, 10), (0, 1), (2, 7), 2, 1.0, 0),
            Sparse => s(S::None, 0, (2, 2), (6, 6), (0, 0), (0, 2), 2, 0.08, 0),
            SavannaMonoculture => s(S::Savanna, 1, (3, 3), (6, 6), (0, 0), (0, 2), 1, 0.55, 0),
            SavannaDiverse => s(S::Savanna, 1, (3, 3), (6, 6), (0, 0), (0, 2), 2, 0.65, 0),
            SavannaAlternate => s(S::Savanna, 1, (3, 3), (6, 6), (0, 0), (0, 2), 3, 0.40, 2),
            SavannaShrubMonoculture => s(S::Savanna, 1, (1, 1), (6, 6), (0, 0), (3, 6), 1, 0.9, 0),
            SavannaShrubDiverse => s(S::Savanna, 1, (1, 1), (6, 6), (0, 0), (3, 6), 2, 1.0, 0),
            SavannaShrubAlternate => s(S::Savanna, 1, (1, 1), (6, 6), (0, 0), (3, 6), 3, 0.8, 2),
            PrimaryMonoculture => s(S::Primary, 3, (5, 5), (25, 25), (0, 1), (0, 0), 1, 1.0, 0),
            PrimaryDiverse => s(S::Primary, 4, (7, 7), (40, 40), (0, 1), (0, 3), 2, 1.0, 0),
            PrimaryAlternate => s(S::Primary, 4, (7, 7), (40, 40), (0, 1), (0, 3), 3, 1.0, 2),
            SecondaryMonoculture | SecondaryMonocultureTall => {
                s(S::Secondary, 3, (5, 5), (25, 25), (0, 0), (1, 2), 1, 1.0, 0)
            }
            SecondaryDiverse | SecondaryDiverseTall => {
                s(S::Secondary, 3, (5, 5), (25, 25), (0, 0), (1, 2), 2, 1.0, 0)
            }
            SecondaryBamboo => s(S::Secondary, 3, (1, 1), (25, 25), (0, 1), (0, 1), 2, 0.3, 0),
            SecondaryDense | SecondaryDenseTall => {
                s(S::Secondary, 4, (7, 7), (40, 40), (0, 1), (3, 3), 2, 1.0, 0)
            }
            SecondaryAlternate => s(S::Secondary, 3, (5, 5), (25, 25), (0, 0), (1, 2), 3, 1.0, 2),
            EdgeMonoculture => s(S::Edge, 2, (2, 2), (10, 10), (0, 1), (0, 1), 1, 1.0, 0),
            EdgeDiverse => s(S::Edge, 2, (2, 2), (10, 10), (0, 1), (0, 1), 2, 1.0, 0),
            EdgeAlternate => s(S::Edge, 2, (2, 2), (10, 10), (0, 1), (0, 1), 3, 1.0, 2),
            EdgeBamboo => s(S::Edge, 2, (1, 1), (10, 10), (0, 1), (0, 1), 1, 0.7, 0),
            DeadMonoculture => s(S::Dead, 2, (5, 5), (25, 25), (0, 0), (2, 4), 1, 1.0, 0),
            DeadDiverse => s(S::Dead, 2, (5, 5), (25, 25), (0, 0), (2, 4), 2, 1.0, 0),
            DeadAlternate => s(S::Dead, 3, (4, 4), (40, 40), (0, 1), (0, 3), 3, 1.0, 2),
            DeadBamboo => s(S::Dead, 3, (4, 4), (25, 25), (0, 1), (2, 4), 2, 1.0, 0),
        }
    }

    pub fn sub_type(self) -> SubType {
        self.stats().sub_type
    }

    /// Primary or secondary: a forest proper, which gets edges.
    fn is_full_forest(self) -> bool {
        matches!(self.sub_type(), SubType::Primary | SubType::Secondary)
    }

    /// The "alternate" version of this type's kind (TFC's `getAlternate`).
    fn alternate(self) -> ForestType {
        match self.sub_type() {
            SubType::Edge => ForestType::EdgeAlternate,
            SubType::Secondary => ForestType::SecondaryAlternate,
            SubType::Primary => ForestType::PrimaryAlternate,
            SubType::Dead => ForestType::DeadAlternate,
            SubType::Savanna | SubType::None => self,
        }
    }
}

/// One of a list, at random.
fn pick(rng: &mut Rng, from: &[ForestType]) -> ForestType {
    from[rng.below(from.len() as u32) as usize]
}

fn edge_type(rng: &mut Rng) -> ForestType {
    use ForestType::*;
    pick(
        rng,
        &[EdgeMonoculture, EdgeDiverse, EdgeAlternate, EdgeBamboo],
    )
}

fn secondary_type(rng: &mut Rng) -> ForestType {
    use ForestType::*;
    pick(
        rng,
        &[
            SecondaryMonoculture,
            SecondaryDense,
            SecondaryDiverse,
            SecondaryDenseTall,
            SecondaryMonocultureTall,
            SecondaryDiverseTall,
            SecondaryBamboo,
        ],
    )
}

fn primary_type(rng: &mut Rng) -> ForestType {
    pick(
        rng,
        &[ForestType::PrimaryDiverse, ForestType::PrimaryMonoculture],
    )
}

fn dead_type(rng: &mut Rng) -> ForestType {
    use ForestType::*;
    pick(
        rng,
        &[DeadMonoculture, DeadDiverse, DeadAlternate, DeadBamboo],
    )
}

fn savanna_type(rng: &mut Rng) -> ForestType {
    use ForestType::*;
    pick(
        rng,
        &[
            SavannaMonoculture,
            SavannaAlternate,
            SavannaDiverse,
            SavannaShrubMonoculture,
            SavannaShrubAlternate,
            SavannaShrubDiverse,
        ],
    )
}

// ---- the forest layer ----

/// The first layer: forest where noise is positive, grassland where it's negative (TFC's
/// `ForestInitLayer`).
struct ForestInitLayer {
    noise: Box<dyn Noise2D>,
}

impl Layer<ForestType> for ForestInitLayer {
    fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> Area<ForestType> {
        Area::from_fn(x0, z0, width, height, |x, z| {
            if self.noise.get(x as f64, z as f64) < 0.0 {
                ForestType::Grassland
            } else {
                ForestType::SecondaryDiverse
            }
        })
    }
}

/// A layer that rewrites each cell from itself alone (TFC's `CenterTransformLayer`).
struct CentreLayer {
    seed: u64,
    parent: Box<dyn Layer<ForestType>>,
    rule: fn(&mut Rng, ForestType) -> ForestType,
}

impl Layer<ForestType> for CentreLayer {
    fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> Area<ForestType> {
        let parent = self.parent.area(x0, z0, width, height);
        Area::from_fn(x0, z0, width, height, |x, z| {
            (self.rule)(&mut cell_rng(self.seed, x, z), parent.get(x, z))
        })
    }
}

/// TFC's `ZoomLayer.FUZZY`: like [`ZoomLayer`], but where four parents meet the child
/// picks any of them at random, instead of the most common. Borders get noisier.
struct FuzzyZoomLayer {
    seed: u64,
    parent: Box<dyn Layer<ForestType>>,
}

impl Layer<ForestType> for FuzzyZoomLayer {
    fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> Area<ForestType> {
        let (px0, pz0) = (x0 >> 1, z0 >> 1);
        let pwidth = (((x0 + width as i32 - 1) >> 1) - px0 + 2) as usize;
        let pheight = (((z0 + height as i32 - 1) >> 1) - pz0 + 2) as usize;
        let parent = self.parent.area(px0, pz0, pwidth, pheight);
        Area::from_fn(x0, z0, width, height, |x, z| {
            let (px, pz) = (x >> 1, z >> 1);
            let mut rng = cell_rng(self.seed, px, pz);
            let corners = [
                parent.get(px, pz),
                parent.get(px, pz + 1),
                parent.get(px + 1, pz),
                parent.get(px + 1, pz + 1),
            ];
            match (x & 1, z & 1) {
                (0, 0) => corners[0],
                (0, _) => corners[rng.below(2) as usize],
                (_, 0) => [corners[0], corners[2]][rng.below(2) as usize],
                _ => corners[rng.below(4) as usize],
            }
        })
    }
}

/// TFC's `ForestRandomizeLayer`: scatters savanna, shrubland and new forest about.
fn randomize(rng: &mut Rng, current: ForestType) -> ForestType {
    match current.sub_type() {
        SubType::None => match rng.below(20) {
            0..=2 => ForestType::Shrubland,
            3..=5 => savanna_type(rng),
            6 => secondary_type(rng),
            _ => current,
        },
        SubType::Savanna => match rng.below(16) {
            0..=2 => secondary_type(rng),
            3..=6 => ForestType::Sparse,
            7..=8 => ForestType::Shrubland,
            _ => current,
        },
        SubType::Primary | SubType::Secondary => match rng.below(24) {
            0 => ForestType::SecondaryBamboo,
            1 if current.sub_type() != SubType::Secondary => savanna_type(rng),
            2 => ForestType::Shrubland,
            // 1 lands here too in secondary forest, as in TFC's if-else chain.
            1..=6 => primary_type(rng),
            _ => current,
        },
        _ => current,
    }
}

/// TFC's `ForestEdgeLayer`: a forest cell next to anything that isn't forest becomes an
/// edge.
fn edge(rng: &mut Rng, around: Neighbours<ForestType>) -> ForestType {
    if around.center.is_full_forest() && around.any(|n| !n.is_full_forest()) {
        edge_type(rng)
    } else {
        around.center
    }
}

/// TFC's `ForestRandomizeSmallLayer`: clearings, dead patches and alternates.
fn randomize_small(rng: &mut Rng, current: ForestType) -> ForestType {
    let sub = current.sub_type();
    if current.is_full_forest() {
        match rng.below(if sub == SubType::Secondary { 40 } else { 25 }) {
            0 => return ForestType::Clearing,
            1 => return ForestType::Sparse,
            3 => return dead_type(rng),
            _ => {}
        }
    } else if matches!(sub, SubType::Savanna | SubType::None) && rng.below(30) == 0 {
        return if sub == SubType::Savanna {
            secondary_type(rng)
        } else {
            edge_type(rng)
        };
    }
    if rng.below(10) == 0 {
        current.alternate()
    } else {
        current
    }
}

/// The forest layer: one [`ForestType`] per chunk, in chunk coordinates.
///
/// TFC's stack, from cells 32 chunks across down to single chunks:
///
/// ```text
/// init (noise)      32 chunks
/// randomize
/// fuzzy zoom        16
/// randomize
/// fuzzy zoom        8
/// zoom              4
/// edge
/// randomize small
/// zoom, zoom        1
/// ```
///
/// * `seed`: The world seed. Every stage gets its own seed drawn from it.
pub fn forest_stack(seed: u64) -> Box<dyn Layer<ForestType>> {
    let mut seeds = Rng::from_parts(&[seed, 0x666f_7265_7374]); // "forest"
    let mut next = move || seeds.next_u64();
    let noise = OpenSimplex2D::new(next() as i32).spread(0.25);
    let mut layer: Box<dyn Layer<ForestType>> = Box::new(ForestInitLayer {
        noise: Box::new(noise),
    });
    layer = Box::new(CentreLayer {
        seed: next(),
        parent: layer,
        rule: randomize,
    });
    layer = Box::new(FuzzyZoomLayer {
        seed: next(),
        parent: layer,
    });
    layer = Box::new(CentreLayer {
        seed: next(),
        parent: layer,
        rule: randomize,
    });
    layer = Box::new(FuzzyZoomLayer {
        seed: next(),
        parent: layer,
    });
    layer = Box::new(ZoomLayer {
        seed: next(),
        parent: layer,
    });
    layer = Box::new(AdjacentLayer {
        seed: next(),
        parent: layer,
        rule: edge,
    });
    layer = Box::new(CentreLayer {
        seed: next(),
        parent: layer,
        rule: randomize_small,
    });
    layer = Box::new(ZoomLayer {
        seed: next(),
        parent: layer,
    });
    Box::new(ZoomLayer {
        seed: next(),
        parent: layer,
    })
}

// ---- species ----

/// The climate a species grows in (TFC's `ClimatePlacement`, the parts forests use).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Climate {
    /// °C, after cooling with height (see [`temperature_at`]).
    pub min_temperature: f32,
    pub max_temperature: f32,
    /// mm. TFC's groundwater is rainfall plus a boost near rivers; here it's rainfall.
    pub min_groundwater: f32,
    pub max_groundwater: f32,
    /// -1 to 1: negative is wetter winters, positive wetter summers.
    pub min_rain_variance: f32,
    pub max_rain_variance: f32,
    /// Compare the size of the variance, ignoring which season is wetter.
    pub rain_variance_absolute: bool,
    pub min_elevation: i32,
    pub max_elevation: i32,
}

/// One species of the forest (TFC's `ForestConfig.Entry`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForestEntry {
    pub wood: Wood,
    pub climate: Climate,
    pub normal: &'static Tree,
    pub dead: &'static Tree,
    /// The big version; the normal tree for species that don't have one.
    pub old_growth: &'static Tree,
    /// Whether it turns into krummholz near its cold limit.
    pub krummholz: bool,
    /// One in this many trees in old-growth forest is big.
    pub old_growth_chance: u32,
    /// One in this many trees anywhere else is big anyway.
    pub spoiler_old_growth_chance: u32,
    /// One in this many trees is dead (all of them in dead forest).
    pub dead_chance: u32,
    /// Grows on top of water (mangroves). None of the forest's species do.
    pub floating: bool,
    /// Whether it drops leaves on the ground, as well as twigs (all but palms).
    pub fallen_leaves: bool,
    /// Whether it grows as bushes too (a bark block in a ball of leaves).
    pub bush: bool,
    /// One in this many chunks with trees of this species gets a fallen log; 0 for
    /// never.
    pub fallen_tree_chance: u32,
    /// The soil it brings where the forest is thick (TFC's `soil_disc`: duff, podzol or
    /// alfisol), if any.
    pub soil: Option<SoilArea>,
}

/// The climate at one spot, as the species see it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpotClimate {
    /// °C, cooled for height.
    pub temperature: f32,
    pub groundwater: f32,
    pub rain_variance: f32,
    pub elevation: i32,
}

/// The average temperature at height `y`, from the average at sea level: 1.6 °C cooler
/// per 10 blocks above the sea, at most about 18 °C cooler (TFC's
/// `adjustAvgTempForElev`). Below sea level it doesn't change.
pub fn temperature_at(y: i32, sea_level_temperature: f32) -> f32 {
    if y > SEA_LEVEL_Y {
        sea_level_temperature - ((y - SEA_LEVEL_Y) as f32 * 0.16225).clamp(0.0, 17.822)
    } else {
        sea_level_temperature
    }
}

impl ForestEntry {
    fn rain_variance(&self, spot: SpotClimate) -> f32 {
        if self.climate.rain_variance_absolute {
            spot.rain_variance.abs()
        } else {
            spot.rain_variance
        }
    }

    /// Whether the spot is inside this species' climate (TFC's `Entry.isValid`).
    pub fn grows_at(&self, spot: SpotClimate) -> bool {
        let c = &self.climate;
        let rain = self.rain_variance(spot);
        (c.min_groundwater..=c.max_groundwater).contains(&spot.groundwater)
            && (c.min_rain_variance..=c.max_rain_variance).contains(&rain)
            && (c.min_temperature..=c.max_temperature).contains(&spot.temperature)
            && (c.min_elevation..=c.max_elevation).contains(&spot.elevation)
    }

    /// How far the spot is from the middle of this species' climate, lower being a better
    /// fit (TFC's `Entry.distanceFromMean`, copied exactly).
    pub fn distance_from_mean(&self, spot: SpotClimate) -> f32 {
        let c = &self.climate;
        let temperature = (spot.temperature - (c.max_temperature - c.min_temperature) / 2.0) * 10.0;
        let water = spot.groundwater - (c.max_groundwater - c.min_groundwater) / 2.0;
        let rain =
            (self.rain_variance(spot) - (c.max_rain_variance - c.min_rain_variance) / 2.0) * 250.0;
        let elevation =
            (spot.elevation as f32 - (c.max_elevation - c.min_elevation) as f32 / 2.0) * 5.0;
        temperature + water + rain + elevation
    }
}

/// The forest's species that grow at a spot, best fit first (TFC's `getTrees`), cut down
/// to what the forest type allows: at most `max_tree_types` of them, and an "alternate"
/// forest drops its best fits while more than one is left. (TFC's `forest` feature:
/// [`Forest::candidates`] does the same for any of the three.)
pub fn candidates(spot: SpotClimate, forest: ForestType) -> Vec<&'static ForestEntry> {
    candidates_among(&FOREST_ENTRIES, spot, forest)
}

/// [`candidates`] from any list of species.
fn candidates_among(
    species: &'static [ForestEntry],
    spot: SpotClimate,
    forest: ForestType,
) -> Vec<&'static ForestEntry> {
    let mut entries: Vec<&ForestEntry> = species.iter().filter(|e| e.grows_at(spot)).collect();
    entries.sort_by(|a, b| {
        a.distance_from_mean(spot)
            .total_cmp(&b.distance_from_mean(spot))
    });
    let stats = forest.stats();
    entries.truncate(stats.max_tree_types);
    let skip = stats.alternate_size.min(entries.len().saturating_sub(1));
    entries.drain(..skip);
    entries
}

/// Picks a species from the candidates (TFC's `getTree`): the first, moving on to the
/// next with chance 0.6 each time, so better fits are more common.
fn choose<'a>(rng: &mut Rng, entries: &[&'a ForestEntry]) -> Option<&'a ForestEntry> {
    match entries {
        [] => None,
        [only] => Some(only),
        _ => {
            let mut index = 0;
            while index < entries.len() - 1 && (rng.next_f64() as f32) < 0.6 {
                index += 1;
            }
            Some(entries[index])
        }
    }
}

// ---- placing ----

/// Whether a biome has TFC's mangrove forest (`tfc:mangrove_forest` in its
/// `large_features`): only salt marshes.
///
/// * `biome`: The biome.
pub fn has_mangrove_forest(biome: Biome) -> bool {
    biome == Biome::SaltMarsh
}

/// One of TFC's forest features in one chunk: its list of species and the chunk's
/// forest type. TFC has three (`ForestConfig`, each a tag of entries): the forest, the
/// dead forest in lowlands, and the mangrove forest in salt marshes.
#[derive(Clone, Copy, Debug)]
pub struct Forest {
    /// The chunk's forest type (from [`forest_stack`]), the same for all three.
    pub forest_type: ForestType,
    /// The species it draws from.
    pub species: &'static [ForestEntry],
}

impl Forest {
    /// TFC's `forest` (the `#tfc:forest_trees` entries) in a chunk.
    ///
    /// * `forest_type`: The chunk's forest type.
    pub fn normal(forest_type: ForestType) -> Forest {
        Forest {
            forest_type,
            species: &FOREST_ENTRIES,
        }
    }

    /// TFC's `dead_forest` (`#tfc:dead_forest_trees`: the same species, every tree
    /// dead) in a chunk.
    ///
    /// * `forest_type`: The chunk's forest type.
    pub fn dead(forest_type: ForestType) -> Forest {
        Forest {
            forest_type,
            species: &DEAD_FOREST_ENTRIES,
        }
    }

    /// TFC's `mangrove_forest` (`#tfc:mangrove_forest_trees`: mangroves only) in a
    /// chunk.
    ///
    /// * `forest_type`: The chunk's forest type.
    pub fn mangrove(forest_type: ForestType) -> Forest {
        Forest {
            forest_type,
            species: &MANGROVE_FOREST_ENTRIES,
        }
    }

    /// The species that grow at a spot, as [`candidates`] picks them.
    ///
    /// * `spot`: The spot's climate.
    fn candidates(self, spot: SpotClimate) -> Vec<&'static ForestEntry> {
        candidates_among(self.species, spot, self.forest_type)
    }
}

/// Whether a biome has TFC's forest (its `large_features` list has `tfc:forest`): all
/// but the open sea, shores, dunes, flats, ice sheets and salt marshes.
///
/// * `biome`: The biome.
pub fn has_forest(biome: Biome) -> bool {
    use Biome::*;
    !matches!(
        biome,
        CoastalDunes
            | DeepOcean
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
            | OceanReef
            | OceanRidge
            | OldShieldVolcanoShore
            | RockyShores
            | SaltFlats
            | SaltMarsh
            | ShieldVolcanoShore
            | Shore
            | SubglacialLake
            | TidalFlats
    )
}

/// Whether a biome has TFC's dead forest (`tfc:dead_forest` in its `large_features`):
/// only lowlands.
///
/// * `biome`: The biome.
pub fn has_dead_forest(biome: Biome) -> bool {
    biome == Biome::Lowlands
}

/// Which of the forests' own random number streams: the dead forest's. (TFC gives each
/// placed feature its own; the forest itself shares the chunk's feature stream, as it
/// always has here.)
pub const DEAD_FOREST_FEATURE: u64 = 1;

/// The mangrove forest's random number stream (see [`DEAD_FOREST_FEATURE`]).
pub const MANGROVE_FOREST_FEATURE: u64 = 2;

/// Salt for [`forest_rng`].
const FOREST_SALT: u64 = 0x666f_7265_7374_7321; // "forests!"

/// The random numbers for one of the extra forest features in one chunk.
///
/// * `seed`: The world seed.
/// * `feature`: Which: [`DEAD_FOREST_FEATURE`] or [`MANGROVE_FOREST_FEATURE`].
/// * `chunk_x`, `chunk_z`: The chunk.
pub fn forest_rng(seed: u64, feature: u64, chunk_x: i32, chunk_z: i32) -> Rng {
    Rng::from_parts(&[
        seed,
        FOREST_SALT,
        feature,
        chunk_x as u32 as u64,
        chunk_z as u32 as u64,
    ])
}

/// A chunk's forest (TFC's `ForestFeature.place`): its soil ([`place_forest_soils`]),
/// then, if the forest type's chance comes up, decides how many trees and bushes to try
/// and tries each, then if any tree grew, covers the ground.
///
/// * `out`: Where the trees' blocks go.
/// * `proto`: The chunk, from `generate_proto`.
/// * `ground`: The ground around the chunk, for the soil areas reaching past it.
/// * `chunk_x`, `chunk_z`: Its position, in chunks.
/// * `forest`: Which forest feature, with the chunk's forest type (from
///   [`forest_stack`]).
/// * `densities`: The forest density of the 3x3 chunks around it, `[dx + 1][dz + 1]`.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers, for features.
///
/// Returns how many trees grew. Bushes, soil and the forest floor aren't counted.
#[allow(clippy::too_many_arguments)]
pub fn place_forest(
    out: &mut Placements,
    proto: &TerrainChunk,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    forest: Forest,
    densities: [[u8; 3]; 3],
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let site = Site {
        chunk: proto,
        ground,
        chunk_x,
        chunk_z,
    };
    // Before the chance, as TFC does: a sparse forest's soil is there in every chunk.
    place_forest_soils(out, &site, ground, forest, densities, climate);
    let stats = forest.forest_type.stats();
    if rng.next_f64() as f32 > stats.per_chunk_chance {
        return 0;
    }
    let tree_tries = between(rng, stats.trees);
    let bush_tries = between(rng, stats.bushes);
    let grown = (0..tree_tries)
        .filter(|_| place_tree(out, &site, forest, climate, rng))
        .count();
    for _ in 0..bush_tries {
        place_bush(out, &site, forest, climate, rng);
    }
    if grown > 0 {
        let groundcover = between(rng, stats.groundcover);
        place_groundcover(out, &site, forest, climate, rng, groundcover);
        let piles = between(rng, stats.leaf_piles);
        place_leaf_piles(out, &site, forest, climate, rng, piles);
        place_fallen_log(out, &site, forest, climate, rng);
    }
    grown
}

/// The forest's soil (TFC's `ForestFeature.placeSoilDisc`): the species that could grow
/// at the chunk's north-west corner (just above its ground, cut down by the forest type
/// as for trees: [`candidates`]) each place their soil area, in that order, so where
/// they overlap the last wins. Every area is placed whole: TFC calls the soil features
/// directly, so the climate filter on their placed versions (podzol and alfisol only
/// below 20 °C) never applies. No random numbers are drawn.
///
/// * `out`: Where it goes.
/// * `site`: The chunk.
/// * `ground`: The ground around it.
/// * `forest`: Which forest feature, with the chunk's forest type.
/// * `densities`: The forest density of the 3x3 chunks around it.
/// * `climate`: Its climate.
fn place_forest_soils(
    out: &mut Placements,
    site: &Site,
    ground: &impl Ground,
    forest: Forest,
    densities: [[u8; 3]; 3],
    climate: &ChunkClimate,
) {
    let (x, z) = (16 * site.chunk_x, 16 * site.chunk_z);
    let y = site.chunk.height(0, 0) + 1;
    for entry in forest.candidates(spot_at(climate, x, y, z)) {
        if let Some(area) = entry.soil {
            place_soil_area(
                out,
                ground,
                (site.chunk_x, site.chunk_z),
                densities,
                area,
                Step::LargeFeatures,
            );
        }
    }
}

/// The climate at a spot: column `(x, z)`, `y` blocks up.
fn spot_at(climate: &ChunkClimate, x: i32, y: i32, z: i32) -> SpotClimate {
    let column = climate.at(x, z);
    SpotClimate {
        temperature: temperature_at(y, column.temperature),
        groundwater: column.average_groundwater(),
        rain_variance: column.rain_variance,
        elevation: y,
    }
}

/// A random column of the chunk: world (x, z) and the air just above its ground (TFC's
/// ocean floor height map).
fn random_column(site: &Site, rng: &mut Rng) -> (i32, i32, i32) {
    let (lx, lz) = (rng.below(16) as i32, rng.below(16) as i32);
    let y = site.chunk.height(lx as usize, lz as usize) + 1;
    (16 * site.chunk_x + lx, y, 16 * site.chunk_z + lz)
}

/// One of the four horizontal directions, at random, as (dx, dz): north (-z), east,
/// south, west, as Minecraft orders them.
fn random_horizontal(rng: &mut Rng) -> (i32, i32) {
    [(0, -1), (1, 0), (0, 1), (-1, 0)][rng.below(4) as usize]
}

fn push(out: &mut Placements, pos: [i32; 3], block: TerrainBlock, condition: Condition) {
    out.push(
        Step::LargeFeatures,
        Placement {
            pos,
            block,
            condition,
        },
    );
}

/// Tries one bush (TFC's `ForestFeature.placeBush`): a bark block on the ground, leaves
/// on every side but below, then a few more balls of leaves wandering off sideways and
/// sometimes up. Only species with bushes grow them.
fn place_bush(
    out: &mut Placements,
    site: &Site,
    forest: Forest,
    climate: &ChunkClimate,
    rng: &mut Rng,
) {
    let (x, mut y, z) = random_column(site, rng);
    // TFC's world-surface height: on top of any water. (Then no bush: it needs dry land.)
    while site.block([x, y, z]).is_some_and(TerrainBlock::is_water) {
        y += 1;
    }
    let spot = spot_at(climate, x, y, z);
    let Some(entry) = choose(rng, &forest.candidates(spot)) else {
        return;
    };
    let dry_and_open = site.block([x, y, z]) == Some(TerrainBlock::Air);
    let on_soil = site.block([x, y - 1, z]).is_some_and(grows_on);
    if !(dry_and_open && on_soil && entry.bush) {
        return;
    }
    let bark = TerrainBlock::Wood(entry.wood, WoodPart::Bark);
    let leaves = TerrainBlock::Wood(entry.wood, WoodPart::Leaves);
    let mut at = [x, y, z];
    bush_part(out, rng, at, bark, leaves, 1.0);
    for _ in 0..5 {
        if rng.below(4) == 0 {
            let (dx, dz) = random_horizontal(rng);
            at = [at[0] + dx, at[1], at[2] + dz];
            bush_part(out, rng, at, leaves, leaves, 0.7);
            if rng.below(6) == 0 {
                at[1] += 1;
                bush_part(out, rng, at, leaves, leaves, 0.6);
                break;
            }
        }
    }
}

/// One ball of a bush (TFC's `placeBushPart`): `centre` where there's room, and
/// `leaves` on the five sides but below, each with chance `keep`.
fn bush_part(
    out: &mut Placements,
    rng: &mut Rng,
    at: [i32; 3],
    centre: TerrainBlock,
    leaves: TerrainBlock,
    keep: f32,
) {
    push(out, at, centre, Condition::Replaceable);
    // Up, then the four sides, in Minecraft's direction order (down skipped).
    for [dx, dy, dz] in [[0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]] {
        if (rng.next_f64() as f32) < keep {
            push(
                out,
                [at[0] + dx, at[1] + dy, at[2] + dz],
                leaves,
                Condition::Replaceable,
            );
        }
    }
}

/// Scatters twigs and fallen leaves about the chunk (TFC's `placeGroundcover`): one
/// species, picked at a random spot, then `tries` random columns, each getting one of
/// its twigs or fallen leaves at random, on the ground.
fn place_groundcover(
    out: &mut Placements,
    site: &Site,
    forest: Forest,
    climate: &ChunkClimate,
    rng: &mut Rng,
    tries: u32,
) {
    if tries == 0 {
        return;
    }
    let (x, y, z) = random_column(site, rng);
    let Some(entry) = choose(rng, &forest.candidates(spot_at(climate, x, y, z))) else {
        return;
    };
    let twig = TerrainBlock::Wood(entry.wood, WoodPart::Twig);
    let fallen = TerrainBlock::FallenLeaves(entry.wood, Layers::One);
    let choices: &[TerrainBlock] = if entry.fallen_leaves {
        &[twig, fallen]
    } else {
        &[twig]
    };
    for _ in 0..tries {
        let block = choices[rng.below(choices.len() as u32) as usize];
        let (x, _, z) = random_column(site, rng);
        push(out, [x, 0, z], block, Condition::OnSurface);
    }
}

/// Drifts of fallen leaves (TFC's `placeLeafPile`): for each of `tries` random columns,
/// eight drifts close around it (up to 2 blocks off, so some land in the chunks next
/// door), each 1 to 5 layers deep.
fn place_leaf_piles(
    out: &mut Placements,
    site: &Site,
    forest: Forest,
    climate: &ChunkClimate,
    rng: &mut Rng,
    tries: u32,
) {
    let (x, y, z) = random_column(site, rng);
    let Some(entry) = choose(rng, &forest.candidates(spot_at(climate, x, y, z))) else {
        return;
    };
    if !entry.fallen_leaves {
        return;
    }
    for _ in 0..tries {
        let (cx, _, cz) = random_column(site, rng);
        for _ in 0..8 {
            let dx = rng.below(5) as i32 - 2;
            let dz = rng.below(5) as i32 - 2;
            // 1 to 5: TFC's `MAX_LAYERS - 3`.
            let layers = Layers::from_count(1 + rng.below(MAX_FALLEN_LEAVES as u32 - 2) as u8);
            push(
                out,
                [cx + dx, 0, cz + dz],
                TerrainBlock::FallenLeaves(entry.wood, layers),
                Condition::OnSurface,
            );
        }
    }
}

/// Now and then, a fallen log (TFC's `placeFallenTree`): 4 to 13 blocks along the
/// ground in a random direction, stopping at anything in the way, and only if it's long
/// enough (3 blocks) and balanced: something under it on both sides of its middle.
///
/// It has to stay inside this chunk: whether there's room is checked here, against
/// this chunk alone.
fn place_fallen_log(
    out: &mut Placements,
    site: &Site,
    forest: Forest,
    climate: &ChunkClimate,
    rng: &mut Rng,
) {
    let (x, y, z) = random_column(site, rng);
    if !site.block([x, y - 1, z]).is_some_and(grows_on) {
        return;
    }
    let Some(entry) = choose(rng, &forest.candidates(spot_at(climate, x, y, z))) else {
        return;
    };
    if entry.fallen_tree_chance == 0 || rng.below(entry.fallen_tree_chance) != 0 {
        return;
    }
    let (dx, dz) = random_horizontal(rng);
    let length = 4 + rng.below(10) as usize;
    // How far it can go, and whether there's ground under each block of it.
    let mut supported = vec![false; length];
    let mut valid = 0;
    while valid < length {
        let at = [x + dx * valid as i32, y, z + dz * valid as i32];
        match site.block(at) {
            Some(b) if replaceable(b) => {
                supported[valid] = site.block([at[0], y - 1, at[2]]).is_some_and(ground);
                valid += 1;
            }
            _ => break,
        }
    }
    let left = supported.iter().position(|&s| s).unwrap_or(length);
    let right = supported[..valid].iter().rposition(|&s| s);
    let balanced = left <= valid / 2 && right.is_some_and(|r| r >= valid / 2);
    if valid >= 3 && balanced {
        let axis = if dx != 0 { Axis::X } else { Axis::Z };
        for i in 0..valid as i32 {
            push(
                out,
                [x + dx * i, y, z + dz * i],
                TerrainBlock::Wood(entry.wood, WoodPart::Log(axis)),
                Condition::Replaceable,
            );
        }
    }
}

fn between(rng: &mut Rng, (min, max): (u32, u32)) -> u32 {
    min + rng.below(max - min + 1)
}

/// A krummholz instead of a tree (TFC's `KrummholzFeature`, with its `uniform` 1 to 4
/// height): a column of krummholz blocks on dirt (TFC's `tree_grows_on`, [`grows_on`]),
/// as tall as the height drawn or up to the first thing in the way, the top one a tip.
/// Nothing in water: TFC wants no fluid where it starts, and water isn't replaceable.
///
/// * `out`: Where its blocks go.
/// * `site`: The chunk.
/// * `wood`: Its species.
/// * `pos`: Its bottom block, just above the ground.
/// * `rng`: The forest's random numbers: the height is drawn first, whatever happens.
///
/// Returns whether it grew.
fn place_krummholz(
    out: &mut Placements,
    site: &Site,
    wood: Wood,
    [x, y, z]: [i32; 3],
    rng: &mut Rng,
) -> bool {
    let height = between(rng, (1, 4)) as i32;
    if !site.block([x, y - 1, z]).is_some_and(grows_on) {
        return false;
    }
    let tall = (0..height)
        .take_while(|&i| site.block([x, y + i, z]).is_some_and(replaceable))
        .count() as i32;
    for i in 0..tall {
        push(
            out,
            [x, y + i, z],
            TerrainBlock::Krummholz(wood, i == tall - 1),
            Condition::Replaceable,
        );
    }
    tall > 0
}

/// Tries one tree at a random column (TFC's `ForestFeature.placeTree`).
fn place_tree(
    out: &mut Placements,
    site: &Site,
    forest: Forest,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> bool {
    // Just above the top solid block: TFC's ocean floor height map.
    let (x, y, z) = random_column(site, rng);
    let spot = spot_at(climate, x, y, z);
    let Some(entry) = choose(rng, &forest.candidates(spot)) else {
        return false;
    };
    // A floating tree (TFC's `floating` entries: mangroves) goes on the surface of the
    // water, or one above it (TFC's world surface height map), if the bed isn't deep.
    let (y, spot) = if entry.floating {
        if y < SEA_LEVEL_Y - 4 {
            return false;
        }
        let y = site.ground.world_surface(x, z) + rng.below(2) as i32;
        (y, spot_at(climate, x, y, z))
    } else {
        (y, spot)
    };

    let min = entry.climate.min_temperature;
    let krummholz_chance = if spot.temperature > min + 5.0 {
        0.0
    } else {
        // 1 at min + 2.5 °C and colder, down to 0 at min + 5 (TFC's `clampedMap`).
        ((min + 5.0 - spot.temperature) / 2.5).clamp(0.0, 1.0)
    };
    let tree = if entry.krummholz && (rng.next_f64() as f32) < krummholz_chance {
        return place_krummholz(out, site, entry.wood, [x, y, z], rng);
    } else if forest.forest_type.sub_type() == SubType::Primary
        && entry.old_growth_chance > 0
        && rng.below(entry.old_growth_chance) == 0
    {
        entry.old_growth
    } else if entry.dead_chance > 0
        && (rng.below(entry.dead_chance) == 0 || forest.forest_type.sub_type() == SubType::Dead)
    {
        entry.dead
    } else if entry.spoiler_old_growth_chance > 0 && rng.below(entry.spoiler_old_growth_chance) == 0
    {
        entry.old_growth
    } else {
        entry.normal
    };
    tree.place(rng, site, [x, y, z], out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trees::tree::Only;
    use crate::{
        features::Step,
        fill::{MIN_Y, TerrainBlock},
        surface::ColumnClimate,
    };
    use std::collections::HashMap;

    fn spot(temperature: f32, groundwater: f32, rain_variance: f32) -> SpotClimate {
        SpotClimate {
            temperature,
            groundwater,
            rain_variance,
            elevation: 64,
        }
    }

    /// A chunk of grass at y 63, with a uniform climate.
    fn meadow(temperature: f32, rainfall: f32) -> (TerrainChunk, ChunkClimate) {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::GRASS);
                chunk.set_height(x, z, 63);
            }
        }
        let climate = ChunkClimate::uniform(ColumnClimate {
            temperature,
            rainfall,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        });
        (chunk, climate)
    }

    /// The soil changes a forest places, and how many trees grew.
    fn forest_soils(
        forest: ForestType,
        densities: [[u8; 3]; 3],
        temperature: f32,
    ) -> (Vec<crate::features::SoilChange>, usize) {
        let (chunk, climate) = meadow(temperature, 300.0);
        let mut out = Placements::new(0, 0);
        let grown = place_forest(
            &mut out,
            &chunk,
            &Only(&chunk),
            (0, 0),
            Forest::normal(forest),
            densities,
            &climate,
            &mut Rng::new(3),
        );
        let changes = out
            .step(Step::LargeFeatures)
            .iter()
            .filter_map(|p| match p.condition {
                Condition::SoilColumn { change, depth } => {
                    assert_eq!(depth, 7);
                    Some(change)
                }
                _ => None,
            })
            .collect();
        (changes, grown)
    }

    #[test]
    fn every_species_brings_the_soil_tfc_gives_it() {
        use crate::soil_discs::{ALFISOL_AREA, DUFF_AREA, PODZOL_AREA};
        let soil = |wood| FOREST_ENTRIES.iter().find(|e| e.wood == wood).unwrap().soil;
        assert_eq!(soil(Wood::Spruce), Some(PODZOL_AREA));
        assert_eq!(soil(Wood::Oak), Some(ALFISOL_AREA));
        assert_eq!(soil(Wood::Kapok), Some(DUFF_AREA));
        assert!(FOREST_ENTRIES.iter().all(|e| e.soil.is_some()));
    }

    #[test]
    fn a_thick_forest_brings_its_soil_even_where_no_tree_grows() {
        // Clearings never grow trees (their chance is 0), but the soil comes first. At
        // -10 °C and 300 mm, spruce and its kind: podzol.
        let (changes, grown) = forest_soils(ForestType::Clearing, [[4; 3]; 3], -10.0);
        assert_eq!(grown, 0);
        assert!(changes.len() >= 256, "{}", changes.len());
        assert!(changes.contains(&crate::features::SoilChange::Podzol));
        // Too thin around it: nothing.
        let (changes, _) = forest_soils(ForestType::Clearing, [[0; 3]; 3], -10.0);
        assert!(changes.is_empty());
        // Too cold for any species: nothing either.
        let (changes, _) = forest_soils(ForestType::Clearing, [[4; 3]; 3], -40.0);
        assert!(changes.is_empty());
    }

    /// The krummholz columns among some placements: each one's blocks, bottom up.
    fn krummholz_columns(out: &Placements) -> HashMap<(i32, i32), Vec<(i32, TerrainBlock)>> {
        let mut columns: HashMap<(i32, i32), Vec<(i32, TerrainBlock)>> = HashMap::new();
        for p in out.step(Step::LargeFeatures) {
            if let TerrainBlock::Krummholz(..) = p.block {
                assert_eq!(p.condition, Condition::Replaceable);
                columns
                    .entry((p.pos[0], p.pos[2]))
                    .or_default()
                    .push((p.pos[1], p.block));
            }
        }
        columns
    }

    #[test]
    fn a_krummholz_is_a_column_topped_by_a_tip() {
        let (mut chunk, _) = meadow(-14.0, 300.0);
        // A log two blocks over (3, 3) stops the krummholz there under it.
        chunk.set(
            3,
            (66 - MIN_Y) as usize,
            3,
            TerrainBlock::Wood(Wood::Oak, WoodPart::Log(Axis::Y)),
        );
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
            chunk_x: 0,
            chunk_z: 0,
        };
        let mut heights = Vec::new();
        for seed in 0..40 {
            let mut out = Placements::new(0, 0);
            assert!(place_krummholz(
                &mut out,
                &site,
                Wood::Pine,
                [5, 64, 5],
                &mut Rng::new(seed)
            ));
            let column = &krummholz_columns(&out)[&(5, 5)];
            let tall = column.len();
            heights.push(tall);
            for (i, &(y, block)) in column.iter().enumerate() {
                assert_eq!(y, 64 + i as i32);
                assert_eq!(block, TerrainBlock::Krummholz(Wood::Pine, i == tall - 1));
            }
            let mut out = Placements::new(0, 0);
            place_krummholz(&mut out, &site, Wood::Pine, [3, 64, 3], &mut Rng::new(seed));
            assert!(
                krummholz_columns(&out)[&(3, 3)].len() <= 2,
                "stops under the log"
            );
        }
        heights.sort();
        heights.dedup();
        assert_eq!(heights, [1, 2, 3, 4]);
    }

    #[test]
    fn a_krummholz_needs_dirt_under_it() {
        let (mut chunk, _) = meadow(-14.0, 300.0);
        chunk.set(5, (63 - MIN_Y) as usize, 5, TerrainBlock::Sand);
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
            chunk_x: 0,
            chunk_z: 0,
        };
        let mut out = Placements::new(0, 0);
        assert!(!place_krummholz(
            &mut out,
            &site,
            Wood::Pine,
            [5, 64, 5],
            &mut Rng::new(1)
        ));
        assert!(out.is_empty());
    }

    #[test]
    fn trees_at_their_cold_edge_grow_as_krummholz() {
        // At -14 °C every conifer that grows here is within 2.5 °C of its cold limit, so
        // every tree that comes up is krummholz.
        let (chunk, climate) = meadow(-14.0, 300.0);
        let mut columns = 0;
        for seed in 0..10 {
            let mut out = Placements::new(0, 0);
            let grown = place_forest(
                &mut out,
                &chunk,
                &Only(&chunk),
                (0, 0),
                Forest::normal(ForestType::SecondaryDense),
                [[0; 3]; 3],
                &climate,
                &mut Rng::new(seed),
            );
            let found = krummholz_columns(&out);
            assert!(
                found.len() <= grown,
                "{} columns, {grown} grown",
                found.len()
            );
            assert!(
                !out.step(Step::LargeFeatures)
                    .iter()
                    .any(|p| matches!(p.block, TerrainBlock::Wood(_, WoodPart::Log(_)))),
                "no full trees"
            );
            columns += found.len();
        }
        assert!(columns > 10, "{columns}");
        // A little warmer, well away from every limit: trees, never krummholz.
        let (chunk, climate) = meadow(-6.0, 300.0);
        let mut out = Placements::new(0, 0);
        place_forest(
            &mut out,
            &chunk,
            &Only(&chunk),
            (0, 0),
            Forest::normal(ForestType::SecondaryDense),
            [[0; 3]; 3],
            &climate,
            &mut Rng::new(1),
        );
        assert!(krummholz_columns(&out).is_empty());
    }

    #[test]
    fn salt_marshes_and_the_sea_have_no_forest_and_only_lowlands_a_dead_one() {
        assert!(has_forest(Biome::Lowlands) && has_forest(Biome::Plains));
        assert!(has_forest(Biome::OceanAtolls), "TFC lists it there");
        for biome in [
            Biome::SaltMarsh,
            Biome::Ocean,
            Biome::Shore,
            Biome::IceSheet,
        ] {
            assert!(!has_forest(biome), "{biome:?}");
        }
        assert!(has_dead_forest(Biome::Lowlands));
        assert!(!has_dead_forest(Biome::Plains));
    }

    #[test]
    fn the_dead_forest_is_the_same_species_all_dead() {
        assert_eq!(DEAD_FOREST_ENTRIES.len(), FOREST_ENTRIES.len());
        for (dead, alive) in DEAD_FOREST_ENTRIES.iter().zip(&FOREST_ENTRIES) {
            assert_eq!(dead.wood, alive.wood);
            assert_eq!(dead.climate, alive.climate);
            assert!(std::ptr::eq(dead.dead, alive.dead), "the same dead tree");
            assert_eq!(dead.dead_chance, 1, "{:?}", dead.wood);
            assert_eq!(dead.fallen_tree_chance, 8, "{:?}", dead.wood);
        }
    }

    #[test]
    fn a_dead_forest_grows_dead_trees() {
        // Dead trees have no leaves (only bushes bring some), so the same forest grows
        // far fewer leaves dead.
        let (chunk, climate) = meadow(10.0, 300.0);
        let leaves = |forest: Forest| {
            let mut total = 0;
            for seed in 0..6 {
                let mut out = Placements::new(0, 0);
                place_forest(
                    &mut out,
                    &chunk,
                    &Only(&chunk),
                    (0, 0),
                    forest,
                    [[0; 3]; 3],
                    &climate,
                    &mut Rng::new(seed),
                );
                total += out
                    .step(Step::LargeFeatures)
                    .iter()
                    .filter(|p| matches!(p.block, TerrainBlock::Wood(_, WoodPart::Leaves)))
                    .count();
            }
            total
        };
        let alive = leaves(Forest::normal(ForestType::SecondaryDense));
        let dead = leaves(Forest::dead(ForestType::SecondaryDense));
        assert!(dead * 5 < alive, "{dead} dead, {alive} alive");
    }

    #[test]
    fn mangroves_stand_over_the_marsh_on_their_roots() {
        use crate::soil::{Soil, SoilBlock};
        // Mud at y 61 under a block of salt water, air from sea level up: a salt marsh.
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                for y in 55..=61 {
                    let mud = TerrainBlock::Soil(SoilBlock::Mud, Soil::Fluvisol);
                    chunk.set(x, (y - MIN_Y) as usize, z, mud);
                }
                let water = TerrainBlock::Water(crate::fluid::Fluid::Salt);
                chunk.set(x, (62 - MIN_Y) as usize, z, water);
                chunk.set_height(x, z, 61);
            }
        }
        let climate = ChunkClimate::uniform(ColumnClimate {
            temperature: 25.0,
            rainfall: 350.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        });
        let (mut grown, mut roots, mut lowest_log) = (0, 0, i32::MAX);
        for seed in 0..8 {
            let mut out = Placements::new(0, 0);
            grown += place_forest(
                &mut out,
                &chunk,
                &Only(&chunk),
                (0, 0),
                Forest::mangrove(ForestType::SecondaryDense),
                [[0; 3]; 3],
                &climate,
                &mut Rng::new(seed),
            );
            for p in out.step(Step::LargeFeatures) {
                match p.block {
                    _ if p.condition == Condition::Root => roots += 1,
                    TerrainBlock::Wood(wood, WoodPart::Log(_) | WoodPart::Bark) => {
                        assert_eq!(wood, Wood::Mangrove);
                        if p.condition == Condition::Replaceable {
                            lowest_log = lowest_log.min(p.pos[1]);
                        }
                    }
                    _ => {}
                }
            }
        }
        assert!(grown > 10, "{grown} mangroves");
        assert!(roots > grown * 5, "{roots} roots for {grown} trees");
        // On the water's surface (y 63) or above: never in it.
        assert!(lowest_log >= SEA_LEVEL_Y, "{lowest_log}");
    }

    #[test]
    fn only_salt_marshes_grow_mangroves() {
        assert!(has_mangrove_forest(Biome::SaltMarsh));
        assert!(!has_mangrove_forest(Biome::Lowlands) && !has_forest(Biome::SaltMarsh));
    }

    #[test]
    fn the_tables_have_every_wood_once() {
        // The forest has all but mangrove, which has its own.
        let woods: Vec<Wood> = FOREST_ENTRIES
            .iter()
            .chain(&MANGROVE_FOREST_ENTRIES)
            .map(|e| e.wood)
            .collect();
        let mut all = Wood::ALL.to_vec();
        all.retain(|&w| w != Wood::Mangrove);
        all.push(Wood::Mangrove);
        assert_eq!(woods, all);
    }

    #[test]
    fn stats_match_tfc_for_a_few() {
        let p = ForestType::PrimaryDiverse.stats();
        assert_eq!(
            (p.density, p.trees, p.max_tree_types, p.per_chunk_chance),
            (4, (7, 7), 2, 1.0)
        );
        assert_eq!(ForestType::Sparse.stats().per_chunk_chance, 0.08);
        assert_eq!(ForestType::SavannaAlternate.stats().alternate_size, 2);
        assert_eq!(ForestType::ALL.len(), 29);
    }

    #[test]
    fn the_air_cools_with_height() {
        assert_eq!(temperature_at(40, 10.0), 10.0);
        assert!((temperature_at(SEA_LEVEL_Y + 100, 10.0) - (10.0 - 16.225)).abs() < 1e-4);
        assert!((temperature_at(1000, 10.0) - (10.0 - 17.822)).abs() < 1e-4);
    }

    #[test]
    fn oak_grows_in_a_mild_wet_place_and_not_in_a_desert() {
        let oak = FOREST_ENTRIES.iter().find(|e| e.wood == Wood::Oak).unwrap();
        assert!(oak.grows_at(spot(10.0, 300.0, 0.0)));
        assert!(!oak.grows_at(spot(10.0, 50.0, 0.0)), "too dry");
        assert!(!oak.grows_at(spot(25.0, 300.0, 0.0)), "too hot");
    }

    #[test]
    fn candidates_are_cut_down_by_the_forest_type() {
        let here = spot(5.0, 300.0, 0.0);
        let all = candidates(here, ForestType::PrimaryAlternate); // up to 3, minus 2
        assert!(all.len() <= 1);
        assert!(candidates(here, ForestType::PrimaryMonoculture).len() <= 1);
        let diverse = candidates(here, ForestType::PrimaryDiverse);
        assert!(diverse.len() <= 2);
        // Monoculture keeps the best fit, which diverse also starts with.
        assert_eq!(
            candidates(here, ForestType::PrimaryMonoculture).first(),
            diverse.first()
        );
    }

    #[test]
    fn choosing_prefers_the_first() {
        let here = spot(5.0, 300.0, 0.0);
        let two = candidates(here, ForestType::PrimaryDiverse);
        assert_eq!(two.len(), 2, "pick a spot with two species");
        let mut rng = Rng::new(1);
        let firsts = (0..1000)
            .filter(|_| choose(&mut rng, &two).unwrap().wood == two[0].wood)
            .count();
        assert!((300..500).contains(&firsts), "about 40% first: {firsts}");
    }

    #[test]
    fn the_forest_layer_has_forests_and_grassland() {
        let stack = forest_stack(42);
        let area = stack.area(-64, -64, 128, 128);
        let mut counts: HashMap<SubType, usize> = HashMap::new();
        for z in -64..64 {
            for x in -64..64 {
                *counts.entry(area.get(x, z).sub_type()).or_default() += 1;
            }
        }
        for sub in [
            SubType::None,
            SubType::Secondary,
            SubType::Edge,
            SubType::Primary,
        ] {
            assert!(
                counts.get(&sub).copied().unwrap_or(0) > 50,
                "{sub:?}: {counts:?}"
            );
        }
    }

    #[test]
    fn the_forest_layer_is_the_same_however_it_is_asked() {
        let stack = forest_stack(7);
        let big = stack.area(-20, -20, 40, 40);
        for (x, z) in [(-20, -20), (0, 0), (13, -7), (19, 19)] {
            assert_eq!(
                stack.area(x, z, 1, 1).get(x, z),
                big.get(x, z),
                "({x}, {z})"
            );
        }
    }

    #[test]
    fn edges_only_border_non_forest() {
        let stack = forest_stack(3);
        let area = stack.area(-60, -60, 120, 120);
        // Every full forest cell before the last zooms was surrounded by forest, so a
        // full forest cell's neighbours here are rarely open grassland. Loose check:
        // edges exist, and sit next to something other than full forest more often
        // than full forest does.
        let mut edge_open = 0;
        let mut edges = 0;
        for z in -59..59 {
            for x in -59..59 {
                let t = area.get(x, z);
                if t.sub_type() == SubType::Edge {
                    edges += 1;
                    let n = [
                        area.get(x + 1, z),
                        area.get(x - 1, z),
                        area.get(x, z + 1),
                        area.get(x, z - 1),
                    ];
                    edge_open += n.iter().any(|n| !n.is_full_forest()) as usize;
                }
            }
        }
        assert!(edges > 0 && edge_open * 2 > edges, "{edge_open} of {edges}");
    }

    #[test]
    fn a_dense_forest_on_a_mild_meadow_grows_trees() {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::GRASS);
                chunk.set_height(x, z, 63);
            }
        }
        let climate = ChunkClimate::uniform(ColumnClimate {
            temperature: 10.0,
            rainfall: 300.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        });
        let mut out = Placements::new(0, 0);
        let grown = place_forest(
            &mut out,
            &chunk,
            &Only(&chunk),
            (0, 0),
            Forest::normal(ForestType::PrimaryDiverse),
            [[0; 3]; 3],
            &climate,
            &mut Rng::new(9),
        );
        assert!(grown >= 3, "{grown} of 7");
        assert!(out.step(Step::LargeFeatures).len() > 100);
    }

    #[test]
    fn a_forest_covers_its_floor() {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::GRASS);
                chunk.set_height(x, z, 63);
            }
        }
        let climate = ChunkClimate::uniform(ColumnClimate {
            temperature: 10.0,
            rainfall: 300.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        });
        // Over many chunks: twigs and fallen leaves on the surface, and logs lying along
        // x or z.
        let (mut twigs, mut drifts, mut logs) = (0, 0, 0);
        for seed in 0..40 {
            let mut out = Placements::new(0, 0);
            place_forest(
                &mut out,
                &chunk,
                &Only(&chunk),
                (0, 0),
                Forest::normal(ForestType::PrimaryDiverse),
                [[0; 3]; 3],
                &climate,
                &mut Rng::new(seed),
            );
            for p in out.step(Step::LargeFeatures) {
                match (p.block, p.condition) {
                    (TerrainBlock::Wood(_, WoodPart::Twig), Condition::OnSurface) => twigs += 1,
                    (TerrainBlock::FallenLeaves(_, n), Condition::OnSurface) => {
                        assert!(n <= Layers::Five, "piles are at most 5 deep");
                        drifts += 1;
                    }
                    (TerrainBlock::Wood(_, WoodPart::Log(Axis::X | Axis::Z)), _) => logs += 1,
                    _ => {}
                }
            }
        }
        assert!(
            twigs > 100 && drifts > 100,
            "twigs {twigs}, drifts {drifts}"
        );
        assert!(logs >= 3, "fallen logs {logs}");

        // Bushes: a bark block on the ground, wrapped in leaves.
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
            chunk_x: 0,
            chunk_z: 0,
        };
        let mut out = Placements::new(0, 0);
        let mut rng = Rng::new(1);
        for _ in 0..20 {
            place_bush(
                &mut out,
                &site,
                Forest::normal(ForestType::PrimaryDiverse),
                &climate,
                &mut rng,
            );
        }
        let placed = out.step(Step::LargeFeatures);
        let centres: Vec<_> = placed
            .iter()
            .filter(|p| matches!(p.block, TerrainBlock::Wood(_, WoodPart::Bark)))
            .collect();
        assert!(!centres.is_empty(), "no bushes in 20 tries");
        assert!(centres.iter().all(|p| p.pos[1] == 64), "on the grass");
        assert!(placed.len() > centres.len(), "with leaves");
    }

    #[test]
    fn grassland_grows_nothing() {
        let chunk = TerrainChunk::new();
        let climate = ChunkClimate::uniform(ColumnClimate {
            temperature: 10.0,
            rainfall: 300.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        });
        let mut out = Placements::new(0, 0);
        assert_eq!(
            place_forest(
                &mut out,
                &chunk,
                &Only(&chunk),
                (0, 0),
                Forest::normal(ForestType::Grassland),
                [[0; 3]; 3],
                &climate,
                &mut Rng::new(1)
            ),
            0
        );
        assert!(out.is_empty());
    }
}
