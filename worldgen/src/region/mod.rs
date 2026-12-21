//! The region simulation: one Voronoi cell ("plate") rasterised onto a coarse grid,
//! then refined by a fixed list of tasks.
//!
//! Every region is generated from its own cell alone, with no reads from neighbouring
//! regions, so regions can be built in any order, on any thread, and still agree.
//!
//! Modelled on TerraFirmaCraft's `RegionGenerator` (EUPL-1.2).

mod altitude;
mod base_land_height;
mod biomes;
mod boundary_types;
mod climate;
mod continents;
mod distance_to_edge;
mod flood_fill_small_oceans;
mod hotspots;
mod init;
mod islands;
mod mountains;
mod ocean_distance;
mod rivers;
mod rocks;
mod west_coast;

pub use altitude::{ALTITUDE_BAND_WIDTH, Altitude};
pub use boundary_types::{divergence, plate_velocity};
pub use hotspots::{
    HotspotNoise, active_hot_spots, ancient_hot_spots, dormant_hot_spots, extinct_hot_spots,
    hot_spot_intensity,
};

pub use rivers::{MAX_WIDTH, MIN_WIDTH, RIVER_LENGTH, RiverEdge};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use crate::biome::Biome;
use crate::cellular::{Cell, Cellular2D};
use crate::maths::triangle;
use crate::noise::{Noise2D, OpenSimplex2D, sub_seed};
use crate::rng::Rng;

/// Unit conversions. "Grid" is the region sim's resolution.
pub mod units {
    /// One grid point covers this many blocks along each axis.
    pub const GRID_WIDTH_IN_BLOCKS: i32 = 128;
    /// Voronoi cell size in grid points (about 12 km of blocks).
    pub const CELL_WIDTH_IN_GRID: i32 = 96;
    /// Half-width of the box a region starts with. Jitter is below one cell, so a
    /// whole cell always fits inside this box.
    pub const REGION_RADIUS_IN_GRID: i32 = CELL_WIDTH_IN_GRID + 5;

    pub fn block_to_grid(block: i32) -> i32 {
        block.div_euclid(GRID_WIDTH_IN_BLOCKS)
    }

    /// Distance between the hot and cold "poles" of the temperature bands, along z.
    /// A world setting in TFC (`temperature_scale`, default 20 km).
    pub const TEMPERATURE_SCALE_IN_BLOCKS: f64 = 20_000.0;

    /// Distance between the wet and dry "poles" of the rainfall bands, along x.
    /// A world setting in TFC (`rainfall_scale`, default 20 km).
    pub const RAINFALL_SCALE_IN_BLOCKS: f64 = 20_000.0;

    /// The block coordinate at the centre of grid point `grid` (TFC's `shift`).
    /// Use this to sample block-scale noise for a grid point.
    pub fn grid_centre_in_blocks(grid: i32) -> f64 {
        (grid as f64 + 0.5) * GRID_WIDTH_IN_BLOCKS as f64
    }
}

/// What a grid point is: land, or one of several kinds of ocean floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Terrain {
    /// Not decided yet. Nothing should be `Unset` after [`Task::AddContinents`].
    #[default]
    Unset,
    Land,
    Ocean(Ocean),
}

/// Kinds of ocean floor, from shallow to deep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ocean {
    /// Shallow water fringing a continent.
    Shelf,
    /// Raised seafloor where plates pull apart (mid-ocean ridge).
    Ridge,
    /// The flat, deep floor of open ocean.
    AbyssalPlain,
    /// Very deep trench where one plate dives under another.
    Trench,
    /// Very shallow water around barrier islands and volcanic arcs. Set by [`Task::AddMountains`].
    Reef,
}

/// Volcanic hotspot stage, youngest first. In a chain, the plate has carried older
/// volcanoes away from the plume, so ages step along the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotspotAge {
    /// Erupting now, over the plume.
    Active,
    Dormant,
    Extinct,
    /// Eroded and sunk below sea level (a seamount). Doesn't create land.
    Ancient,
}

/// The broad kind of rock under a point. The actual rocks are chosen later, at block scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RockType {
    #[default]
    Ocean,
    /// Near volcanoes, hotspots and volcanic island arcs.
    Volcanic,
    Land,
    /// Near mountains: rock pushed up from deep down.
    Uplift,
}

/// Everything the region sim knows about one grid point. Later tasks add fields here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Point {
    /// Chessboard (8-neighbour) steps to the nearest grid position outside this cell.
    /// A point touching the outside is 1. Set by [`Task::AnnotateDistanceToEdge`].
    pub distance_to_edge: u8,
    /// How fast the nearest other plate is moving away from this one: positive means
    /// the plates are pulling apart, negative means colliding, ~0 means sliding past.
    /// Set by [`Task::AnnotateBoundaryTypes`].
    pub divergence: f32,
    /// Land or ocean. Set by [`Task::AddContinents`].
    pub terrain: Terrain,
    /// Which part of a hotspot chain this point belongs to, if any.
    /// Set by [`Task::AddHotspots`].
    pub hotspot: Option<HotspotAge>,
    /// Chessboard steps to the nearest ocean point in this region: 0 for ocean, 1 for land
    /// on the coast, and so on. `u8::MAX` if no ocean is reachable within the region.
    /// (TFC's `distanceToOcean` is this minus 1 on land.) Set by [`Task::AnnotateDistanceToOcean`].
    pub distance_to_ocean: u8,
    /// True for ocean points with land next to them (8-neighbour).
    /// Set by [`Task::AnnotateDistanceToOcean`].
    pub shore: bool,
    /// Chessboard steps to the nearest deep ocean (ridge, abyssal plain or trench): 0 for
    /// deep ocean itself, `u8::MAX` if none is reachable. Set by [`Task::AnnotateDistanceToDeepOcean`].
    pub distance_to_deep_ocean: u8,
    /// How far inland a land point is, roughly: TFC's distance to ocean, pulled down towards
    /// `distance_to_edge` near region borders. 0 on ocean. Uses TFC's numbering, so TFC's
    /// thresholds on it (4, 8, 11, ...) apply as-is. Set by [`Task::AnnotateBaseLandHeight`].
    pub base_land_height: u8,
    /// Roughly how far an ocean point is from land, with random shortcuts so depth contours
    /// are irregular. 0 on land. Set by [`Task::AnnotateBaseLandHeight`].
    pub distance_to_land: u8,
    /// Roughly how much land the prevailing westerly wind has crossed to reach this point:
    /// low on western coasts, rising eastwards over land, decaying over ocean. Climate uses it
    /// for seasonal rainfall swings. Set by [`Task::AnnotateDistanceToWestCoast`].
    pub distance_to_west_coast: u8,
    /// Part of a mountain range. Set by [`Task::AddMountains`].
    pub mountain: bool,
    /// Part of a mountain range that runs along a coast (a lower, wetter range).
    pub coastal_mountain: bool,
    /// Volcanic: a range or island arc above a subduction zone.
    pub volcanic: bool,
    /// A low sandy island on a reef (it stays `Ocean(Reef)`; biomes turn it into island later).
    pub barrier_island: bool,
    /// A small volcanic island out in the ocean (also `Terrain::Land`). Set by [`Task::AddIslands`].
    pub island: bool,
    /// Fine-grained altitude, 0 to 12: mountains are 12, dropping about 1 per grid point away
    /// from them. Group it into bands with [`Point::altitude`].
    /// Set by [`Task::AnnotateBiomeAltitude`].
    pub biome_altitude: u8,
    /// Average temperature, roughly degrees C (about -25 to 35). Set by [`Task::AnnotateClimate`].
    pub temperature: f32,
    /// Yearly rainfall, roughly mm, `0..=500`. Set by [`Task::AnnotateClimate`].
    pub rainfall: f32,
    /// How much rainfall swings between seasons, `-1..=1`: negative means wetter winters,
    /// positive wetter summers, 0 even all year. Set by [`Task::AnnotateClimate`].
    pub rainfall_variance: f32,
    /// The broad kind of rock. Set by [`Task::ChooseRocks`].
    pub rock_type: RockType,
    /// A per-blob random number for picking concrete rocks later. Set by [`Task::ChooseRocks`].
    pub rock_seed: u32,
    /// A wide stretch of river runs through here (a river valley). Set by [`Task::AddRiversAndLakes`].
    pub river: bool,
    /// A lake at the source of a river. Set by [`Task::AddRiversAndLakes`].
    pub lake: bool,
    /// The biome. `None` until [`Task::ChooseBiomes`].
    pub biome: Option<Biome>,
}

impl Point {
    pub fn is_land(&self) -> bool {
        self.terrain == Terrain::Land
    }

    /// The altitude band this point's `biome_altitude` falls in.
    pub fn altitude(&self) -> Altitude {
        Altitude::from_fine(self.biome_altitude)
    }

    /// Ridge, abyssal plain or trench: anything deeper than the continental shelf.
    pub fn is_deep_ocean(&self) -> bool {
        matches!(
            self.terrain,
            Terrain::Ocean(Ocean::Ridge | Ocean::AbyssalPlain | Ocean::Trench)
        )
    }
}

/// The grid points belonging to one cell, stored in a rectangular box.
/// Positions in the box that belong to other cells are `None`.
#[derive(Debug, Clone)]
pub struct Region {
    cell: Cell,
    min_x: i32,
    min_z: i32,
    size_x: i32,
    size_z: i32,
    points: Vec<Option<Point>>,
    /// Every river segment in this region. Set by [`Task::AddRiversAndLakes`].
    pub rivers: Vec<RiverEdge>,
}

impl Region {
    /// An empty region: the full starting box around the cell's centre, every entry `None`.
    pub fn new(cell: Cell) -> Self {
        let r = units::REGION_RADIUS_IN_GRID;
        let (cx, cz) = (cell.centre.0.round() as i32, cell.centre.1.round() as i32);
        let size = 2 * r + 1;
        Self {
            cell,
            min_x: cx - r,
            min_z: cz - r,
            size_x: size,
            size_z: size,
            points: vec![None; (size * size) as usize],
            rivers: Vec::new(),
        }
    }

    pub fn cell(&self) -> &Cell {
        &self.cell
    }

    /// Inclusive minimum grid corner of the box.
    pub fn min(&self) -> (i32, i32) {
        (self.min_x, self.min_z)
    }

    /// Inclusive maximum grid corner of the box.
    pub fn max(&self) -> (i32, i32) {
        (self.min_x + self.size_x - 1, self.min_z + self.size_z - 1)
    }

    fn index(&self, gx: i32, gz: i32) -> Option<usize> {
        let (dx, dz) = (gx - self.min_x, gz - self.min_z);
        (dx >= 0 && dz >= 0 && dx < self.size_x && dz < self.size_z)
            .then(|| (dx + self.size_x * dz) as usize)
    }

    /// The point at grid position `(gx, gz)`, or `None` if it's outside this cell.
    pub fn at(&self, gx: i32, gz: i32) -> Option<&Point> {
        self.index(gx, gz).and_then(|i| self.points[i].as_ref())
    }

    pub fn at_mut(&mut self, gx: i32, gz: i32) -> Option<&mut Point> {
        self.index(gx, gz).and_then(|i| self.points[i].as_mut())
    }

    /// Marks `(gx, gz)` as part of this cell (with a default `Point`). Panics outside the box.
    pub fn insert(&mut self, gx: i32, gz: i32) -> &mut Point {
        let i = self.index(gx, gz).expect("insert outside region box");
        self.points[i].insert(Point::default())
    }

    /// Whether `(gx, gz)` is inside the box (regardless of whether it's in the cell).
    pub fn contains(&self, gx: i32, gz: i32) -> bool {
        self.index(gx, gz).is_some()
    }

    /// Changes the box to `min..=max`, keeping any points that are in both boxes.
    pub fn resize(&mut self, min: (i32, i32), max: (i32, i32)) {
        let (size_x, size_z) = (max.0 - min.0 + 1, max.1 - min.1 + 1);
        let mut points = vec![None; (size_x * size_z) as usize];
        for gz in min.1..=max.1 {
            for gx in min.0..=max.0 {
                if let Some(i) = self.index(gx, gz) {
                    points[((gx - min.0) + size_x * (gz - min.1)) as usize] = self.points[i].take();
                }
            }
        }
        (
            self.min_x,
            self.min_z,
            self.size_x,
            self.size_z,
            self.points,
        ) = (min.0, min.1, size_x, size_z, points);
    }

    /// Every point in the cell, with its grid position.
    pub fn iter(&self) -> impl Iterator<Item = (i32, i32, &Point)> {
        self.points.iter().enumerate().filter_map(|(i, p)| {
            let i = i as i32;
            p.as_ref().map(|p| {
                (
                    self.min_x + i % self.size_x,
                    self.min_z + i / self.size_x,
                    p,
                )
            })
        })
    }

    /// A uniformly random position in the box (TFC's `region.random`). It may be outside
    /// the cell, so check with `at`. Makes exactly two rolls: x, then z.
    pub fn random_position(&self, rng: &mut Rng) -> (i32, i32) {
        let x = self.min_x + rng.below(self.size_x as u32) as i32;
        let z = self.min_z + rng.below(self.size_z as u32) as i32;
        (x, z)
    }

    /// Number of grid points in the cell.
    pub fn len(&self) -> usize {
        self.points.iter().filter(|p| p.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The region tasks, in the order they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Task {
    Init,
    AnnotateDistanceToEdge,
    AnnotateBoundaryTypes,
    AddContinents,
    FloodFillSmallOceans,
    AddHotspots,
    AnnotateDistanceToOcean,
    AnnotateDistanceToDeepOcean,
    AnnotateBaseLandHeight,
    AnnotateDistanceToWestCoast,
    AddMountains,
    AddIslands,
    AnnotateBiomeAltitude,
    AnnotateClimate,
    ChooseRocks,
    AddRiversAndLakes,
    ChooseBiomes,
}

impl Task {
    pub const ALL: [Task; 17] = [
        Task::Init,
        Task::AnnotateDistanceToEdge,
        Task::AnnotateBoundaryTypes,
        Task::AddContinents,
        Task::FloodFillSmallOceans,
        Task::AddHotspots,
        Task::AnnotateDistanceToOcean,
        Task::AnnotateDistanceToDeepOcean,
        Task::AnnotateBaseLandHeight,
        Task::AnnotateDistanceToWestCoast,
        Task::AddMountains,
        Task::AddIslands,
        Task::AnnotateBiomeAltitude,
        Task::AnnotateClimate,
        Task::ChooseRocks,
        Task::AddRiversAndLakes,
        Task::ChooseBiomes,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Task::Init => "init",
            Task::AnnotateDistanceToEdge => "distance_to_edge",
            Task::AnnotateBoundaryTypes => "boundary_types",
            Task::AddContinents => "continents",
            Task::FloodFillSmallOceans => "flood_fill_small_oceans",
            Task::AddHotspots => "hotspots",
            Task::AnnotateDistanceToOcean => "distance_to_ocean",
            Task::AnnotateDistanceToDeepOcean => "distance_to_deep_ocean",
            Task::AnnotateBaseLandHeight => "base_land_height",
            Task::AnnotateDistanceToWestCoast => "distance_to_west_coast",
            Task::AddMountains => "mountains",
            Task::AddIslands => "islands",
            Task::AnnotateBiomeAltitude => "biome_altitude",
            Task::AnnotateClimate => "climate",
            Task::ChooseRocks => "rocks",
            Task::AddRiversAndLakes => "rivers",
            Task::ChooseBiomes => "biomes",
        }
    }

    fn apply(self, generator: &RegionGenerator, region: &mut Region) {
        match self {
            Task::Init => init::apply(generator, region),
            Task::AnnotateDistanceToEdge => distance_to_edge::apply(generator, region),
            Task::AnnotateBoundaryTypes => boundary_types::apply(generator, region),
            Task::AddContinents => continents::apply(generator, region),
            Task::FloodFillSmallOceans => flood_fill_small_oceans::apply(generator, region),
            Task::AddHotspots => hotspots::apply(generator, region),
            Task::AnnotateDistanceToOcean => {
                ocean_distance::apply_distance_to_ocean(generator, region)
            }
            Task::AnnotateDistanceToDeepOcean => {
                ocean_distance::apply_distance_to_deep_ocean(generator, region)
            }
            Task::AnnotateBaseLandHeight => base_land_height::apply(generator, region),
            Task::AnnotateDistanceToWestCoast => west_coast::apply(generator, region),
            Task::AddMountains => mountains::apply(generator, region),
            Task::AddIslands => islands::apply(generator, region),
            Task::AnnotateBiomeAltitude => altitude::apply(generator, region),
            Task::AnnotateClimate => climate::apply(generator, region),
            Task::ChooseRocks => rocks::apply(generator, region),
            Task::AddRiversAndLakes => rivers::apply(generator, region),
            Task::ChooseBiomes => biomes::apply(generator, region),
        }
    }
}

/// The four noises climate is built from, all sampled in grid coordinates.
/// From TFC's `RegionGenerator` constructor.
pub struct ClimateNoise {
    /// Base temperature: a triangle wave along z in `[-20, 30]`, plus `[-3, 3]` of noise.
    pub temperature: Box<dyn Noise2D>,
    /// Base rainfall: a triangle wave along x in `[0, 500]`, plus `[-80, 40]` of noise (biased
    /// dry, since coasts get wetter later; this makes inland deserts more likely).
    pub rainfall: Box<dyn Noise2D>,
    /// Added to `distance_to_west_coast` before it becomes variance: `[0, 20]`.
    pub rainfall_variance: Box<dyn Noise2D>,
    /// How strongly the ocean moderates coastal climate: roughly `[-1, 1]`, very smooth.
    pub oceanic_influence: Box<dyn Noise2D>,
}

impl ClimateNoise {
    pub fn new(seed: u32) -> Self {
        let band_frequency = |scale: f64| units::GRID_WIDTH_IN_BLOCKS as f64 / (2.0 * scale);
        let t_freq = band_frequency(units::TEMPERATURE_SCALE_IN_BLOCKS);
        let r_freq = band_frequency(units::RAINFALL_SCALE_IN_BLOCKS);
        Self {
            temperature: (move |_x: f64, z: f64| triangle(t_freq, z))
                .scaled(-20.0, 30.0)
                .add(
                    OpenSimplex2D::new(sub_seed(seed, 3))
                        .octaves(2)
                        .spread(0.15)
                        .scaled(-3.0, 3.0),
                )
                .boxed(),
            oceanic_influence: OpenSimplex2D::new(sub_seed(seed, 4)).spread(0.02).boxed(),
            rainfall: (move |x: f64, _z: f64| triangle(r_freq, x))
                .scaled(0.0, 500.0)
                .add(
                    OpenSimplex2D::new(sub_seed(seed, 5))
                        .octaves(2)
                        .spread(0.15)
                        .scaled(-80.0, 40.0),
                )
                .boxed(),
            rainfall_variance: OpenSimplex2D::new(sub_seed(seed, 6))
                .octaves(2)
                .spread(0.1)
                .scaled(0.0, 20.0)
                .boxed(),
        }
    }
}

/// Generated regions by `Cell::grid`. Each slot is a `OnceLock`, so the first thread to
/// ask for a region generates it while any others asking for the same one wait for it
/// instead of generating it again.
type RegionCache = RwLock<HashMap<(i32, i32), Arc<OnceLock<Arc<Region>>>>>;

pub struct RegionGenerator {
    seed: u32,
    cells: Cellular2D,
    continent_noise: OpenSimplex2D,
    hotspots: HotspotNoise,
    climate: ClimateNoise,
    biome_blobs: Cellular2D,
    rock_blobs: Cellular2D,
    /// Finished (or in-progress) regions, keyed by `Cell::grid`. See [`RegionGenerator::region_at`].
    cache: RegionCache,
    /// How many regions have been generated through the cache (for tests and debugging).
    generated: AtomicUsize,
}

impl RegionGenerator {
    pub fn new(seed: u32) -> Self {
        Self {
            seed,
            cells: Cellular2D::new(seed).with_cell_size(units::CELL_WIDTH_IN_GRID as f64),
            // TFC: new OpenSimplex2D(seed.next()).spread(0.24f).scaled(min, 8.7f).octaves(4),
            // with min = 2.5 at the default "continentalness" setting.
            continent_noise: OpenSimplex2D::new(sub_seed(seed, 1))
                .spread(0.24)
                .scaled(2.5, 8.7)
                .octaves(4),
            hotspots: HotspotNoise::new(seed),
            climate: ClimateNoise::new(seed),
            // Small blobs standing in for TFC's zoomed "uniform" layers (2 zooms for biomes,
            // 3 for rocks: about 4 and 8 grid points across).
            biome_blobs: Cellular2D::new(sub_seed(seed, 7) as u32).with_cell_size(4.0),
            rock_blobs: Cellular2D::new(sub_seed(seed, 8) as u32).with_cell_size(8.0),
            cache: RwLock::new(HashMap::new()),
            generated: AtomicUsize::new(0),
        }
    }

    /// The Voronoi cell owning grid point `(gx, gz)`.
    pub fn sample_cell(&self, gx: i32, gz: i32) -> Cell {
        self.cells.cell(gx as f64, gz as f64)
    }

    /// Smooth noise in `[2.5, 8.7]` that varies over a few dozen grid points.
    /// Sample it at grid coordinates.
    pub fn continent_noise(&self) -> &OpenSimplex2D {
        &self.continent_noise
    }

    /// Blobs a few grid points across; within one, a biome rule picks the same option.
    pub fn biome_blobs(&self) -> &Cellular2D {
        &self.biome_blobs
    }

    /// Larger blobs; each gets one rock seed.
    pub fn rock_blobs(&self) -> &Cellular2D {
        &self.rock_blobs
    }

    /// Climate noise, sampled in grid coordinates.
    pub fn climate(&self) -> &ClimateNoise {
        &self.climate
    }

    /// Hotspot noise, sampled in *block* coordinates.
    pub fn hotspots(&self) -> &HotspotNoise {
        &self.hotspots
    }

    /// A random stream for one task in one region. Seeded from the world seed, the region's
    /// cell, and the task, so it's the same every run, and one task's randomness never
    /// shifts another's.
    pub fn rng(&self, region: &Region, task: Task) -> Rng {
        Rng::from_parts(&[self.seed as u64, region.cell().hash as u64, task as u64])
    }

    /// The Voronoi cell at a fractional grid position, e.g. a neighbour's `centre`
    /// (sampling exactly at a feature point always returns that point's cell).
    pub fn sample_cell_at(&self, x: f64, z: f64) -> Cell {
        self.cells.cell(x, z)
    }

    /// Runs every task on a fresh region for `cell`, calling `viewer` after each one.
    pub fn create_region(&self, cell: Cell, viewer: &mut dyn FnMut(Task, &Region)) -> Region {
        let mut region = Region::new(cell);
        for task in Task::ALL {
            task.apply(self, &mut region);
            viewer(task, &region);
        }
        region
    }

    /// The region for `cell` exactly as it was straight after `task` ran (later tasks don't run).
    /// Use this to test one task without later tasks changing what it did.
    pub fn snapshot(&self, cell: Cell, task: Task) -> Region {
        let mut region = Region::new(cell);
        for t in Task::ALL {
            t.apply(self, &mut region);
            if t == task {
                break;
            }
        }
        region
    }

    /// The region containing grid point `(gx, gz)`, generated on first use and cached.
    ///
    /// **Safe to call from many threads at once** (`&self`, not `&mut self`), and each region is
    /// generated **exactly once**, even if several threads ask for it at the same moment. Those
    /// threads wait for the one doing the work, then all get the same `Arc`.
    ///
    /// The cache maps each cell to a *slot*: `Arc<OnceLock<Arc<Region>>>`. Reading that inside out:
    /// - `Arc<Region>`: a finished region, shared by every thread (and chunk) that uses it, never
    ///   copied.
    /// - `OnceLock<...>`: a box that's filled exactly once. `slot.get_or_init(|| make())` runs
    ///   `make` in the first caller; any other caller arriving meanwhile *waits*, and everyone
    ///   gets the same value.
    /// - `Arc<OnceLock<...>>`: so a thread can hold on to the slot after letting go of the map's
    ///   lock.
    ///
    /// Steps:
    /// 1. `let cell = self.sample_cell(gx, gz);` The key is `cell.grid`.
    /// 2. Get the slot. Try a **read** lock first (`self.cache.read().unwrap()`): many threads
    ///    can read at once. If the key is there, clone its `Arc`. If not, take the **write** lock
    ///    and use `.entry(key).or_default()` to fetch-or-insert an empty slot, and clone that.
    ///    Let each lock guard drop at the end of its block, so **no lock is held while
    ///    generating**. Otherwise one slow region would block every other thread's lookups.
    /// 3. `slot.get_or_init(|| { ... })`: inside, bump `self.generated` with
    ///    `fetch_add(1, Ordering::Relaxed)`, then `Arc::new(self.create_region(cell, &mut |_, _| {}))`.
    /// 4. Return a clone of the `Arc<Region>` it gives you.
    ///
    /// The cache grows forever for now; a real game will need to drop regions far from any
    /// player (an LRU cache). That's a later problem.
    pub fn region_at(&self, gx: i32, gz: i32) -> Arc<Region> {
        let cell = self.sample_cell(gx, gz);
        let slot = {
            let read_guard = self.cache.read().unwrap();
            if let Some(existing) = read_guard.get(&cell.grid) {
                existing.clone()
            } else {
                drop(read_guard);
                let mut write_guard = self.cache.write().unwrap();
                write_guard.entry(cell.grid).or_default().clone()
            }
        };
        slot.get_or_init(|| {
            self.generated.fetch_add(1, Ordering::Relaxed);
            Arc::new(self.create_region(cell, &mut |_, _| {}))
        })
        .clone()
    }

    /// How many regions this generator has built through [`RegionGenerator::region_at`].
    pub fn regions_generated(&self) -> usize {
        self.generated.load(Ordering::Relaxed)
    }

    /// Everything the region sim knows about the grid point containing block `(block_x, block_z)`.
    /// This is the call the engine makes. (A copy of the point: they're small, and a copy can't
    /// keep the lock or the region busy.)
    pub fn sample_block(&self, block_x: i32, block_z: i32) -> Point {
        let (gx, gz) = (units::block_to_grid(block_x), units::block_to_grid(block_z));
        self.region_at(gx, gz)
            .at(gx, gz)
            .expect("a region always contains its own grid points")
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generator_can_be_shared_between_threads() {
        // Compile-time check: if anything inside the generator isn't thread-safe, this won't build.
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<RegionGenerator>();
        assert_send_sync::<Arc<Region>>();
    }

    #[test]
    fn cache_returns_the_same_region() {
        let generator = RegionGenerator::new(42);
        let a = generator.region_at(10, 10);
        let b = generator.region_at(10, 11);
        assert!(
            Arc::ptr_eq(&a, &b),
            "same cell should give the same Arc, not a rebuilt copy"
        );
        assert_eq!(generator.regions_generated(), 1);
        let far = generator.region_at(5000, 5000);
        assert!(!Arc::ptr_eq(&a, &far));
        assert_eq!(generator.regions_generated(), 2);
    }

    #[test]
    fn many_threads_generate_each_region_once() {
        let generator = RegionGenerator::new(42);
        // 8 threads all ask for the same 3 regions at the same time.
        std::thread::scope(|scope| {
            for t in 0..8 {
                let generator = &generator;
                scope.spawn(move || {
                    for i in 0..3 {
                        let (gx, gz) = ((i + t) % 3 * 400, 0);
                        let region = generator.region_at(gx, gz);
                        assert!(region.at(gx, gz).is_some());
                    }
                });
            }
        });
        assert_eq!(
            generator.regions_generated(),
            3,
            "a region was generated more than once"
        );
    }

    #[test]
    fn sample_block_finds_the_right_point() {
        let generator = RegionGenerator::new(42);
        // Blocks 0..128 are grid 0; block -1 is grid -1.
        let a = generator.sample_block(5, 127);
        let b = generator.sample_block(0, 0);
        assert_eq!(a.distance_to_edge, b.distance_to_edge);
        assert_eq!(a.biome, b.biome);
        let region = generator.region_at(-1, -1);
        assert_eq!(
            generator.sample_block(-1, -128).biome,
            region.at(-1, -1).unwrap().biome
        );
    }

    #[test]
    fn every_grid_point_is_in_its_own_region() {
        let generator = RegionGenerator::new(42);
        for i in 0..60 {
            let (gx, gz) = (i * 37 - 900, i * 53 - 1400);
            let region = generator.region_at(gx, gz);
            assert!(
                region.at(gx, gz).is_some(),
                "({gx}, {gz}) missing from its region"
            );
        }
    }

    #[test]
    fn resize_keeps_overlapping_points() {
        let cell = RegionGenerator::new(1).sample_cell(0, 0);
        let mut region = Region::new(cell);
        let (min, _) = (region.min(), region.max());
        region.insert(min.0 + 10, min.1 + 20).distance_to_edge = 7;
        region.resize((min.0 + 5, min.1 + 5), (min.0 + 30, min.1 + 30));
        assert_eq!(
            region
                .at(min.0 + 10, min.1 + 20)
                .map(|p| p.distance_to_edge),
            Some(7)
        );
        assert_eq!(region.len(), 1);
    }
}
