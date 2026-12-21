//! Rivers, cut into the terrain: the step of TFC's `ChunkHeightFiller.sampleColumnHeightAndBiome`
//! that comes after the tide clamp.
//!
//! The region task already traced every river as a tree of straight segments
//! (`Region::rivers`, in grid units, 128 blocks each). Turning those into channels takes
//! three pieces:
//!
//! 1. **Wiggle** each segment with a midpoint-displacement fractal ([`MidpointFractal`]),
//!    so rivers meander instead of running in straight lines.
//! 2. **Find the nearest river** to each column ([`ChunkRivers::info_at`]): how far it is,
//!    and how wide the river is there. Only rivers within 50 blocks count, and most
//!    columns have none.
//! 3. **Carve** ([`RiverNoises::blend`]): each biome has a [`RiverBlend`], a way of turning
//!    distance-to-river into a height (a shallow valley on plains, a canyon in highlands,
//!    and so on). The types in the column are mixed by weight, like shores.
//!
//! Every river bed sits a few blocks under sea level, so the water that already fills
//! everything below y = 63 fills the channels too: rivers need no water level of their own.
//!
//! Rivers also carve in 3D, under the height that gives: [`RiverCarving`] is the undercut walls
//! of slot canyons and the tunnels through mountains, which [`crate::hollow`] adds to everything
//! else that hollows the ground out. A tunnel's water flows like the rest of its river.
//!
//! From TFC's `MidpointFractal`, `RiverHelpers`, `RiverEdge`, `RiverBlendType`, `RiverNoise`
//! and `ChunkHeightFiller.sampleRiverEdge`.

use crate::{
    biome::Biome,
    biome_noise::{SEA_LEVEL, clamped_map, jf, map, simplex},
    blend::BiomeWeights,
    flow::Flow,
    noise::{Noise2D, OpenSimplex2D},
    region::{
        MAX_WIDTH, MIN_WIDTH, RIVER_LENGTH, RegionGenerator,
        units::{GRID_WIDTH_IN_BLOCKS, block_to_grid},
    },
    rng::Rng,
};

// ---- geometry ----

/// `x² + y²`.
fn norm2(x: f64, y: f64) -> f64 {
    x * x + y * y
}

/// The infinity norm: the larger of `|x|` and `|y|`.
fn norm_inf(x: f64, y: f64) -> f64 {
    x.abs().max(y.abs())
}

/// How far along the segment `v -> w` the point `p` projects, clamped to `0..=1`
/// (0 at `v`, 1 at `w`). A zero-length segment gives 0.
pub fn project_along_line(v: (f64, f64), w: (f64, f64), p: (f64, f64)) -> f64 {
    let l2 = norm2(v.0 - w.0, v.1 - w.1);
    if l2 == 0.0 {
        return 0.0;
    }
    (((p.0 - v.0) * (w.0 - v.0) + (p.1 - v.1) * (w.1 - v.1)) / l2).clamp(0.0, 1.0)
}

/// The squared distance from `p` to the nearest point on the segment `v -> w`.
pub fn distance_to_segment_sq(v: (f64, f64), w: (f64, f64), p: (f64, f64)) -> f64 {
    let t = project_along_line(v, w, p);
    norm2(v.0 + t * (w.0 - v.0) - p.0, v.1 + t * (w.1 - v.1) - p.1)
}

// ---- the fractal ----

/// Largest jitter, as a fraction of a segment's length.
const JITTER_MAX: f64 = 0.2;
/// Smallest jitter: every midpoint moves at least this much, so no segment stays straight.
const JITTER_MIN: f64 = 0.05;
/// How many times TFC halves each river segment.
pub const BISECTIONS: usize = 4;

/// How far the fractal can stray from the straight line after `bisections` halvings, as a
/// multiple of the line's infinity-norm length. TFC works these out once into a table.
///
/// Each halving moves the new midpoint at most `√2 · JITTER_MAX · n` (both coordinates
/// jittered by `JITTER_MAX · n`), and the pieces it makes are at most `0.5 + JITTER_MAX`
/// as long as the segment they came from. Following the worst case through gives a bound
/// that's guaranteed to contain the whole fractal.
fn encompassing_range(bisections: usize) -> f64 {
    let (mut delta, mut midpoint_delta, mut norm) = (0.0f64, 0.0f64, 1.0);
    let mut range = 0.0;
    for _ in 0..=bisections {
        range = delta.max(midpoint_delta);
        let previous_midpoint = midpoint_delta;
        midpoint_delta = 0.5 * (delta + midpoint_delta) + 2f64.sqrt() * JITTER_MAX * norm;
        delta = previous_midpoint.max(delta);
        norm *= 0.5 + JITTER_MAX;
    }
    range
}

/// A value in `-JITTER_MAX..=JITTER_MAX`, at least `JITTER_MIN` away from 0.
fn random_jitter(rng: &mut Rng) -> f64 {
    let value = 2.0 * rng.next_f64() - 1.0;
    (JITTER_MAX - JITTER_MIN) * value + if value < 0.0 { -JITTER_MIN } else { JITTER_MIN }
}

/// A straight segment made wiggly: halved `bisections` times, each new midpoint jittered
/// sideways by up to a fifth of its segment's length (TFC's `MidpointFractal`).
#[derive(Clone, Debug)]
pub struct MidpointFractal {
    /// The points along the river, source first. `2^bisections + 1` of them.
    pub points: Vec<(f64, f64)>,
    /// How far the fractal can be from the straight line between its ends.
    norm: f64,
}

impl MidpointFractal {
    /// Wiggles the segment `source -> drain`.
    pub fn new(rng: &mut Rng, bisections: usize, source: (f64, f64), drain: (f64, f64)) -> Self {
        let mut points = vec![source, drain];
        for _ in 0..bisections {
            let mut split = Vec::with_capacity(points.len() * 2 - 1);
            split.push(points[0]);
            for pair in points.windows(2) {
                let (s, d) = (pair[0], pair[1]);
                let n = norm_inf(s.0 - d.0, s.1 - d.1);
                // Jitter x first, then z, as TFC draws them.
                let jx = random_jitter(rng) * n;
                let jz = random_jitter(rng) * n;
                split.push((jx + (s.0 + d.0) * 0.5, jz + (s.1 + d.1) * 0.5));
                split.push(d);
            }
            points = split;
        }
        let norm =
            encompassing_range(bisections) * norm_inf(source.0 - drain.0, source.1 - drain.1);
        Self { points, norm }
    }

    /// A quick test: could `p` be within `distance` of the fractal? Never says no when the
    /// answer is yes, but may say yes when it's no. Much cheaper than [`intersect_distance`].
    ///
    /// [`intersect_distance`]: MidpointFractal::intersect_distance
    pub fn maybe_intersect(&self, p: (f64, f64), distance: f64) -> bool {
        let (first, last) = (self.points[0], self.points[self.points.len() - 1]);
        let t = distance + self.norm;
        distance_to_segment_sq(first, last, p) <= t * t
    }

    /// The squared distance from `p` to the nearest piece of the fractal.
    pub fn intersect_distance(&self, p: (f64, f64)) -> f64 {
        self.points
            .windows(2)
            .map(|pair| distance_to_segment_sq(pair[0], pair[1], p))
            .fold(f64::MAX, f64::min)
    }

    /// Which way the river flows past `p` (TFC's `calculateFlow`): the direction of the
    /// nearest piece of the fractal, source to drain (the first, if two are as near),
    /// snapped to one of sixteen.
    ///
    /// * `p`: The point, in grid units.
    pub fn flow_at(&self, p: (f64, f64)) -> Flow {
        let mut nearest = (f64::MAX, (self.points[0], self.points[1]));
        for pair in self.points.windows(2) {
            let d = distance_to_segment_sq(pair[0], pair[1], p);
            if d < nearest.0 {
                nearest = (d, (pair[0], pair[1]));
            }
        }
        let (source, drain) = nearest.1;
        // The angle of (x, -z): north (-z) is anticlockwise from east, as `Flow` counts.
        Flow::from_angle((-(drain.1 - source.1)).atan2(drain.0 - source.0))
    }
}

// ---- finding the nearest river ----

/// Only rivers this close (in blocks) affect a column.
pub const RIVER_REACH_IN_BLOCKS: f64 = 50.0;

/// How near a river's middle a flow sample must be to flow, as a normalised squared
/// distance ([`RiverInfo::norm_dist_sq`]): about half the river's width.
pub const FLOWING_NORM_DIST_SQ: f64 = 0.28;

/// The nearest river to a column (TFC's `RiverInfo`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RiverInfo {
    /// Squared distance to the river's centre line, in blocks².
    pub dist_sq: f64,
    /// The river's width there, squared, in blocks².
    pub width_sq: f64,
    /// Which way the river flows there ([`MidpointFractal::flow_at`]).
    pub flow: Flow,
}

impl RiverInfo {
    /// Distance in river widths, squared: under 1 is in the channel.
    pub fn norm_dist_sq(&self) -> f64 {
        self.dist_sq / self.width_sq
    }
}

/// One river segment near a chunk, wiggled and ready to measure against.
#[derive(Clone, Debug)]
pub struct NearbyRiver {
    pub fractal: MidpointFractal,
    pub source: (f64, f64),
    pub drain: (f64, f64),
    /// Width at the source end, in blocks.
    pub width: f64,
    /// Width at the drain end: the width of the segment it flows into, or its own at a mouth.
    pub drain_width: f64,
}

impl NearbyRiver {
    /// The river's width at a point, squared: the two end widths blended by how far along
    /// the segment the point is.
    ///
    /// (TFC passes the drain's z twice when projecting, so its blend is a little off. This
    /// uses the drain's real position.)
    pub fn width_sq_at(&self, p: (f64, f64)) -> f64 {
        let t = project_along_line(self.source, self.drain, p);
        let width = self.width + t * (self.drain_width - self.width);
        width * width
    }
}

/// The river segments near one chunk, gathered once per chunk.
#[derive(Clone, Debug, Default)]
pub struct ChunkRivers {
    pub rivers: Vec<NearbyRiver>,
}

/// A river's wiggles, the same every time: seeded from the world seed and the segment's
/// ends, not from the region task's random stream.
///
/// (TFC draws them from the rivers task's stream as each segment is made. Doing that here
/// would shift every random number after it, moving every lake, so these get their own.)
fn edge_rng(seed: u64, source: (f64, f64), drain: (f64, f64)) -> Rng {
    Rng::from_parts(&[
        seed,
        source.0.to_bits(),
        source.1.to_bits(),
        drain.0.to_bits(),
        drain.1.to_bits(),
    ])
}

impl ChunkRivers {
    /// Gathers every river segment that could come within reach of the chunk whose minimum
    /// corner is `(min_x, min_z)`.
    ///
    /// Rivers belong to regions, and a river can reach a chunk from a neighbouring region.
    /// A segment's ends round to grid points of its own region, but its middle (wiggles
    /// included) can be up to `RIVER_LENGTH * (0.5 + wiggle)` grid points from either end.
    /// So this looks at the region of every grid point within that margin (plus one) of
    /// the chunk's reach. Each segment is then tested against the chunk as a whole, and
    /// only wiggled for real if it could reach.
    pub fn gather(generator: &RegionGenerator, seed: u64, min_x: i32, min_z: i32) -> Self {
        Self::gather_within(generator, seed, min_x, min_z, RIVER_REACH_IN_BLOCKS)
    }

    /// As [`ChunkRivers::gather`], but for columns further from the chunk to be asked about.
    ///
    /// * `generator`: The regions.
    /// * `seed`: The world seed.
    /// * `min_x`, `min_z`: The chunk's minimum corner, in blocks.
    /// * `reach`: How near the chunk a river must come, in blocks.
    pub fn gather_within(
        generator: &RegionGenerator,
        seed: u64,
        min_x: i32,
        min_z: i32,
        reach: f64,
    ) -> Self {
        const WIDTH: i32 = 16;
        let within = reach;
        let reach = reach.ceil() as i32;
        let margin = (RIVER_LENGTH * (0.5 + encompassing_range(BISECTIONS))).ceil() as i32 + 1;
        let (gx0, gz0) = (
            block_to_grid(min_x - reach) - margin,
            block_to_grid(min_z - reach) - margin,
        );
        let (gx1, gz1) = (
            block_to_grid(min_x + WIDTH + reach) + margin,
            block_to_grid(min_z + WIDTH + reach) + margin,
        );

        // The regions involved, each once.
        let mut regions = Vec::new();
        for gz in gz0..=gz1 {
            for gx in gx0..=gx1 {
                let region = generator.region_at(gx, gz);
                if !regions.iter().any(|r| std::sync::Arc::ptr_eq(r, &region)) {
                    regions.push(region);
                }
            }
        }

        // The chunk's centre, and how far a river can be from it and still reach a column.
        let grid = GRID_WIDTH_IN_BLOCKS as f64;
        let centre = ((min_x as f64 + 8.0) / grid, (min_z as f64 + 8.0) / grid);
        let within = (within + 8.0 * 2f64.sqrt()) / grid;
        let straight_reach = encompassing_range(BISECTIONS);

        let mut rivers = Vec::new();
        for region in &regions {
            for edge in &region.rivers {
                let (source, drain) =
                    ((edge.source.x, edge.source.z), (edge.drain.x, edge.drain.z));
                // The same quick test as `maybe_intersect`, before building the fractal.
                let t = within + straight_reach * norm_inf(source.0 - drain.0, source.1 - drain.1);
                if distance_to_segment_sq(source, drain, centre) > t * t {
                    continue;
                }
                let fractal = MidpointFractal::new(
                    &mut edge_rng(seed, source, drain),
                    BISECTIONS,
                    source,
                    drain,
                );
                let drain_width = edge
                    .drain_edge
                    .map_or(edge.width, |i| region.rivers[i].width);
                rivers.push(NearbyRiver {
                    fractal,
                    source,
                    drain,
                    width: edge.width as f64,
                    drain_width: drain_width as f64,
                });
            }
        }
        Self { rivers }
    }

    /// Whether there are no rivers near the chunk at all.
    pub fn is_empty(&self) -> bool {
        self.rivers.is_empty()
    }

    /// Whether any river's middle is within some distance of a column (TFC's
    /// `MidpointFractal.intersect`), however wide it is.
    ///
    /// * `x`, `z`: The column, in blocks.
    /// * `reach`: The distance, in blocks.
    pub fn any_within(&self, x: i32, z: i32, reach: f64) -> bool {
        let grid = GRID_WIDTH_IN_BLOCKS as f64;
        let p = (x as f64 / grid, z as f64 / grid);
        let reach = reach / grid;
        self.rivers.iter().any(|river| {
            river.fractal.maybe_intersect(p, reach)
                && river.fractal.intersect_distance(p) <= reach * reach
        })
    }

    /// The nearest river to block column `(x, z)`, if any is within reach
    /// (TFC's `sampleRiverEdge`).
    ///
    /// "Nearest" is by distance divided by width, so a wide river a little further away
    /// beats a narrow one close by: what matters is how deep into each river's valley the
    /// column is.
    ///
    /// Each river is first given the quick [`MidpointFractal::maybe_intersect`] test
    /// against the nearest distance found so far, and only measured exactly if it passes.
    /// The quick test allows for the river's wiggles, which are big next to the 50-block
    /// reach, so in practice every river that's nearly as close gets measured. (TFC passes
    /// the squared distance here by mistake; this passes the distance.)
    pub fn info_at(&self, x: i32, z: i32) -> Option<RiverInfo> {
        let grid = GRID_WIDTH_IN_BLOCKS as f64;
        let p = (x as f64 / grid, z as f64 / grid);
        let limit_sq = (RIVER_REACH_IN_BLOCKS / grid).powi(2);

        let mut best: Option<(&NearbyRiver, f64)> = None;
        let mut best_adjusted = f64::MAX;
        let mut min_dist_sq = limit_sq;
        for river in &self.rivers {
            if !river.fractal.maybe_intersect(p, min_dist_sq.sqrt()) {
                continue;
            }
            let dist_sq = river.fractal.intersect_distance(p);
            if dist_sq < limit_sq {
                let adjusted = dist_sq / (river.width * river.width);
                if adjusted < best_adjusted {
                    best_adjusted = adjusted;
                    min_dist_sq = dist_sq;
                    best = Some((river, dist_sq));
                }
            }
        }
        best.map(|(river, dist_sq)| RiverInfo {
            dist_sq: dist_sq * grid * grid,
            width_sq: river.width_sq_at(p),
            flow: river.fractal.flow_at(p),
        })
    }

    /// Which way the river flows at block column `(x, z)`, as TFC fills river water
    /// (`ChunkNoiseFiller.sampleRiverData` and `calculateFlowAt`): the flow is sampled
    /// every four blocks (at columns whose x and z are multiples of 4), where the
    /// nearest river's middle is close ([`FLOWING_NORM_DIST_SQ`]), none elsewhere, and
    /// blended between the four samples around the column ([`Flow::lerp4`]).
    ///
    /// It goes by the block grid alone, so it's the same whichever chunk asks; but the
    /// four samples must be in reach of this chunk's rivers, so the column should be in
    /// the chunk or next to it.
    ///
    /// * `x`, `z`: The column, in blocks.
    pub fn flow_at(&self, x: i32, z: i32) -> Flow {
        let sample = |qx: i32, qz: i32| {
            self.info_at(4 * qx, 4 * qz)
                .filter(|info| info.norm_dist_sq() < FLOWING_NORM_DIST_SQ)
                .map_or(Flow::None, |info| info.flow)
        };
        let (qx, qz) = (x.div_euclid(4), z.div_euclid(4));
        let (dx, dz) = (x.rem_euclid(4) as f32 / 4.0, z.rem_euclid(4) as f32 / 4.0);
        Flow::lerp4(
            sample(qx, qz),
            sample(qx + 1, qz),
            sample(qx, qz + 1),
            sample(qx + 1, qz + 1),
            dx,
            dz,
        )
    }
}

// ---- carving ----

/// How a biome carves the river valleys through it (TFC's `RiverBlendType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiverBlend {
    /// No carving: open water, and lakes.
    None,
    /// Low raised banks a block or two above the water. Lowlands and marshes.
    Banked,
    /// Like `Banked`, but taller. Mud and salt flats.
    TallBanked,
    /// Wide flat banks at water level, steeper further out. Plains and hills.
    Floodplain,
    /// Wide, smooth V-shaped valleys.
    Wide,
    /// `Wide`, a few blocks deeper (to blend with shores).
    WideDeep,
    /// Tall, smooth V-shaped valleys.
    Canyon,
    /// Slot canyons, with undercut walls ([`RiverCarving::SlotCanyon`]).
    TallCanyon,
    /// One line of cliffs with steep slopes above and below.
    Talus,
    /// Stair-stepped canyon walls, like the Grand Canyon.
    Terraces,
    /// Underground rivers in mountains: the height is left alone, and the river runs on in a
    /// tunnel ([`RiverCarving::Tunnel`]).
    Cave,
}

impl RiverBlend {
    /// Every type, in order. A type's position here is its index in per-type arrays.
    pub const ALL: [RiverBlend; 11] = [
        RiverBlend::None,
        RiverBlend::Banked,
        RiverBlend::TallBanked,
        RiverBlend::Floodplain,
        RiverBlend::Wide,
        RiverBlend::WideDeep,
        RiverBlend::Canyon,
        RiverBlend::TallCanyon,
        RiverBlend::Talus,
        RiverBlend::Terraces,
        RiverBlend::Cave,
    ];
}

/// The river blend type TFC gives a biome.
pub fn river_blend(biome: Biome) -> RiverBlend {
    use Biome::*;
    match biome {
        Lowlands | SaltMarsh => RiverBlend::Banked,
        MudFlats | SaltFlats => RiverBlend::TallBanked,
        Plains | Hills | RiverValley | CenotePlains | DolinePlains => RiverBlend::Floodplain,
        CoastalDunes => RiverBlend::WideDeep,
        Shore
        | TidalFlats
        | Lake
        | MeltwaterLake
        | LowCanyons
        | DuneSea
        | GrassyDunes
        | Drumlins
        | KnobAndKettle
        | PatternedGround
        | InvertedPatternedGround
        | StoneCircles
        | BurrenPlains
        | BurrenRocheMoutonee
        | CenoteHills
        | DolineHills
        | ShilinCanyons
        | ShilinHighlands
        | ShilinHills
        | ShilinPlains
        | ShilinPlateau => RiverBlend::Wide,
        Badlands | BurrenBadlands | Canyons | CenoteCanyons | CenoteRollingHills
        | DolineCanyons | DolineHighlands | DolineRollingHills | Embayments | Highlands
        | RockyShores | RollingHills | SetbackCliffs | Tuyas | VolcanicIsland => RiverBlend::Canyon,
        BurrenBadlandsTall
        | BurrenPlateau
        | CenoteHighlands
        | CenotePlateau
        | DolinePlateau
        | ExtremeDolinePlateau
        | IceSheetEdge
        | IceSheetShore
        | IceSheetTuyasEdge
        | OldShieldVolcanoShore
        | Plateau
        | SeaStacks
        | ShieldVolcanoShore
        | TerraceLower
        | TerraceUpper
        | TowerKarstBay
        | TowerKarstHills
        | TowerKarstLake
        | TowerKarstPlains
        | WhorledCanyons => RiverBlend::TallCanyon,
        PlateauWide | RockyPlateau => RiverBlend::Talus,
        Buttes | Hoodoos | Mesas | StairStepCanyons => RiverBlend::Terraces,
        ActiveShieldVolcano
        | AncientShieldVolcano
        | CollisionalMountains
        | DormantShieldVolcano
        | ExtinctShieldVolcano
        | ExtremeDolineMountains
        | GlaciallyCarvedMountains
        | GlaciallyCarvedOceanicMountains
        | GlaciallyCarvedVolcanicMountains
        | GlaciallyCarvedVolcanicOceanicMountains
        | GlaciatedMountains
        | GlaciatedOceanicMountains
        | GlaciatedShieldVolcano
        | GlaciatedVolcanicMountains
        | GlaciatedVolcanicOceanicMountains
        | GuanoIsland
        | IceSheet
        | IceSheetMountains
        | IceSheetMountainsEdge
        | IceSheetOceanic
        | IceSheetOceanicMountains
        | IceSheetOceanicMountainsEdge
        | IceSheetShieldVolcano
        | IceSheetTuyas
        | IceSheetVolcanicMountains
        | IceSheetVolcanicOceanicMountains
        | Mountains
        | OceanicMountains
        | OldMountains
        | RiftLake
        | RiftValley
        | SunkenShieldVolcano
        | TowerKarstCanyons
        | TowerKarstHighlands
        | VolcanicMountainIslands
        | VolcanicMountains
        | VolcanicOceanicMountains => RiverBlend::Cave,
        _ => RiverBlend::None,
    }
}

/// `a + t (b - a)` (TFC's `Mth.lerp(t, a, b)`).
fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

/// The noises every river blend uses, built once per world seed.
pub struct RiverNoises {
    /// Shifts the distance a little, so banks aren't perfectly parallel. One per type that
    /// uses it, with TFC's ranges.
    banked_dist: Box<dyn Noise2D>,
    bank_cut: Box<dyn Noise2D>,
    tall_banked_dist: Box<dyn Noise2D>,
    tall_banked_surface: Box<dyn Noise2D>,
    floodplain_dist: Box<dyn Noise2D>,
    /// Bumps on the valley floor and the shift in distance, for the V-shaped valleys.
    wide_base: Box<dyn Noise2D>,
    wide_dist: Box<dyn Noise2D>,
    canyon_base: Box<dyn Noise2D>,
    canyon_dist: Box<dyn Noise2D>,
    /// Very slow noise: where canyons get their cliff-like profile.
    canyon_cliffs: Box<dyn Noise2D>,
    cliff_height: Box<dyn Noise2D>,
    terrace_cliff_height: Box<dyn Noise2D>,
    terrace_cliff_base: Box<dyn Noise2D>,
    cave_centre: Box<dyn Noise2D>,
    cave_height: Box<dyn Noise2D>,
    /// Hollows out slot canyons' walls, in 3D.
    canyon_walls: OpenSimplex2D,
}

impl RiverNoises {
    /// The noises for a world seed (the same seed the biome heights use).
    ///
    /// TFC builds each type's noises from its own seed. Types that share a noise shape
    /// share one noise here, built once; the terrain differs from TFC's in detail, not in
    /// kind.
    pub fn new(seed: u64) -> Self {
        let s = |n: u64| simplex(seed, 0x51_0000 + n);
        Self {
            banked_dist: s(1).octaves(3).spread(0.05).scaled(-0.2, 0.2).boxed(),
            bank_cut: s(2)
                .octaves(3)
                .spread(0.025)
                .abs()
                .scaled_from(0.0, 1.0, SEA_LEVEL - 4.0, SEA_LEVEL + 30.0)
                .boxed(),
            tall_banked_dist: s(3).octaves(3).spread(0.05).scaled(-0.2, 0.2).boxed(),
            tall_banked_surface: s(4).octaves(4).spread(0.07).scaled(-2.0, 2.0).boxed(),
            floodplain_dist: s(5).octaves(4).spread(0.05).scaled(-0.2, 0.2).boxed(),
            wide_base: s(6).octaves(4).spread(0.05).scaled(-2.5, 1.5).boxed(),
            wide_dist: s(7).octaves(4).spread(0.05).scaled(-0.15, 0.15).boxed(),
            canyon_base: s(8).octaves(4).spread(0.05).scaled(-7.0, 3.0).boxed(),
            canyon_dist: s(9).octaves(4).spread(0.05).scaled(-0.3, 0.2).boxed(),
            canyon_cliffs: s(10).spread(0.0007).clamped(0.0, 1.0).boxed(),
            cliff_height: s(11).octaves(2).spread(0.1).scaled(3.0, 8.0).boxed(),
            terrace_cliff_height: s(12).octaves(2).spread(0.1).scaled(4.0, 8.0).boxed(),
            terrace_cliff_base: s(13)
                .octaves(2)
                .spread(0.06)
                .scaled(SEA_LEVEL - 2.0, SEA_LEVEL + 4.0)
                .boxed(),
            cave_centre: s(14)
                .octaves(2)
                .spread(0.02)
                .scaled(SEA_LEVEL - 3.0, SEA_LEVEL + 3.0)
                .boxed(),
            cave_height: s(15).octaves(4).spread(0.15).scaled(8.0, 14.0).boxed(),
            canyon_walls: s(16)
                .improved_xz()
                .octaves(2)
                .spread(jf(0.1))
                .scaled(0.0, 3.0),
        }
    }

    /// The height one river blend gives a column (each `RiverNoise` sampler's
    /// `setColumnAndSampleHeight`). Every type except the banked ones only ever lowers the
    /// terrain (`min` with the height it was given).
    ///
    /// * `info`: The nearest river.
    /// * `height`: The column's height so far (after shores and the tide clamp).
    /// * `this_weight`: The column's total weight of biomes with this blend type.
    pub fn height(
        &self,
        blend: RiverBlend,
        info: &RiverInfo,
        x: i32,
        z: i32,
        height: f64,
        this_weight: f64,
    ) -> f64 {
        let (fx, fz) = (x as f64, z as f64);
        let nd = info.norm_dist_sq();
        // The profile all the canyon types fall back to at their biome's edge.
        let canyon_profile = 55.0 + nd * 1.3 * 16.0;
        match blend {
            RiverBlend::None => height,
            RiverBlend::Banked | RiverBlend::TallBanked => {
                let tall = blend == RiverBlend::TallBanked;
                let dist_noise = if tall {
                    &self.tall_banked_dist
                } else {
                    &self.banked_dist
                };
                let dist = nd * 0.8 + dist_noise.get(fx, fz);
                let rise = if tall { 9.0 } else { 6.0 };
                let mut river = 57.0 + if dist < 1.0 { dist * rise } else { rise };
                if tall {
                    river += self.tall_banked_surface.get(fx, fz);
                }
                // Blend from the river's own profile (near) to the terrain (2+ widths out).
                let terrain_weight = (dist - 1.0).clamp(0.0, 2.0);
                let blended = (height * terrain_weight + river * (2.0 - terrain_weight)) / 2.0;
                if tall {
                    blended
                } else {
                    blended.min(self.bank_cut.get(fx, fz))
                }
            }
            RiverBlend::Floodplain => {
                let dist = nd * 0.8 + self.floodplain_dist.get(fx, fz);
                let river = if dist < 1.0 {
                    let (min_w, max_w) = (MIN_WIDTH as f64, MAX_WIDTH as f64);
                    let depth = clamped_map(info.width_sq, min_w * min_w, max_w * max_w, 3.0, 6.0);
                    SEA_LEVEL - 2.0 - depth + dist * depth
                } else if dist < 2.0 {
                    SEA_LEVEL - 2.0
                } else {
                    let terrain_weight = (2.0 * dist - 4.0).clamp(0.0, 1.0);
                    (SEA_LEVEL - 1.5) * (1.0 - terrain_weight) + height * terrain_weight
                };
                river.min(height)
            }
            RiverBlend::Wide | RiverBlend::WideDeep => {
                let dist = nd * 0.8 + self.wide_dist.get(fx, fz);
                let floor = if blend == RiverBlend::WideDeep {
                    55.0
                } else {
                    58.0
                };
                (floor + dist * 7.0 + self.wide_base.get(fx, fz)).min(height)
            }
            RiverBlend::Canyon => {
                let dist = nd * 1.3 + self.canyon_dist.get(fx, fz);
                // Past 0.6 widths the walls flatten off: a cliff-topped canyon. How much of
                // that profile to use varies very slowly across the world.
                let flattened = if dist > 0.6 { dist * 0.4 + 0.8 } else { dist };
                let profile = lerp(self.canyon_cliffs.get(fx, fz), dist, flattened);
                (55.0 + profile * 16.0 + self.canyon_base.get(fx, fz)).min(height)
            }
            RiverBlend::TallCanyon => {
                let dist = nd * 1.3 + self.canyon_dist.get(fx, fz);
                // Steep walls up to 0.32 widths, then almost flat: a slot canyon.
                let flattened = if dist > 0.32 { dist * 0.2 + 1.6 } else { dist };
                (55.0 + flattened * 16.0 + self.canyon_base.get(fx, fz)).min(height)
            }
            RiverBlend::Talus => {
                let dist = nd.sqrt() + self.wide_dist.get(fx, fz);
                let cliff = if dist > 1.5 {
                    self.cliff_height.get(fx, fz)
                } else {
                    0.0
                };
                let talus = 55.0 + dist * 12.0 + self.wide_base.get(fx, fz) + cliff;
                // At the biome's edge, fade to the tall canyon profile so the two meet cleanly.
                clamped_map(this_weight, 0.9, 1.0, canyon_profile, talus).min(height)
            }
            RiverBlend::Terraces => {
                let dist = nd.sqrt() * 0.85 + self.wide_dist.get(fx, fz);
                let sloped = 54.0 + dist * 12.0 + self.wide_base.get(fx, fz);
                let base = self.terrace_cliff_base.get(fx, fz);
                let cliff = self.terrace_cliff_height.get(fx, fz);
                // A small step near the water, and a bigger one higher up.
                let lower = if sloped > base {
                    clamped_map(sloped, base, base + 1.1, 0.0, cliff)
                } else {
                    0.0
                };
                let upper = if sloped > base + cliff {
                    clamped_map(sloped, base + cliff, base + cliff + 1.4, 0.0, cliff + 4.0)
                } else {
                    0.0
                };
                clamped_map(
                    this_weight,
                    0.9,
                    1.0,
                    canyon_profile,
                    sloped + lower + upper,
                )
                .min(height)
            }
            RiverBlend::Cave => {
                if this_weight > 0.75 {
                    // Fully underground: the surface is left alone.
                    return height;
                }
                let canyon = canyon_profile.min(height);
                if this_weight > 0.5 {
                    // A cave mouth: from the tunnel's roof (inside) to the canyon (outside).
                    let roof = self.cave_centre.get(fx, fz) + self.cave_height.get(fx, fz);
                    let dist = (nd * 1.3 - 0.1).clamp(0.0, 1.0);
                    let interior = map(this_weight, 0.5, 0.75, roof.min(height), height);
                    let exterior = map(this_weight, 0.5, 0.75, canyon, height);
                    lerp(dist, interior, exterior)
                } else {
                    canyon
                }
            }
        }
    }

    /// Mixes every river blend in the column by its share of the weight (TFC's
    /// `adjustHeightForRiverContributions`). Each blend is sampled once.
    pub fn blend(
        &self,
        weights: &BiomeWeights,
        info: &RiverInfo,
        x: i32,
        z: i32,
        height: f64,
    ) -> f64 {
        let mut by_type = [0.0; RiverBlend::ALL.len()];
        for (biome, weight) in weights.iter() {
            by_type[river_blend(biome) as usize] += weight;
        }
        RiverBlend::ALL
            .iter()
            .zip(by_type)
            .filter(|&(_, w)| w > 0.0)
            .map(|(&blend, w)| w * self.height(blend, info, x, z, height, w))
            .sum()
    }
}

/// How high over the water a river's way through is kept clear, at least: room for a boat.
const HEADROOM: f64 = 2.0;

/// How one kind of river valley opens a column in 3D (each `RiverNoise` sampler's `noise`):
/// what its height alone can't say.
pub enum RiverCarving<'a> {
    /// Nothing of its own: biomes with no river valleys, which let everything else through.
    None,
    /// The smooth valleys: solid over the bed, so a cenote can't undermine the bank from the side.
    Valley {
        /// The y of the bed, or of the valley's side.
        bed: f64,
        /// The bed must be under this for the river's way to be kept clear.
        clear_under: f64,
    },
    /// Slot canyons: walls hollowed out by a 3D noise, up to 35 over the water.
    SlotCanyon {
        /// The y of the bed, or of the canyon's side.
        bed: f64,
        /// How far from the river's middle: the noise is all at 0 and gone at 1.
        distance: f64,
        /// The noise, 0 to 3.
        walls: &'a OpenSimplex2D,
        /// The column, in blocks.
        x: f64,
        z: f64,
    },
    /// Tunnels through mountains, and their mouths.
    Tunnel {
        /// The y of the canyon's bed outside.
        bed: f64,
        /// How far from the river's middle: 0 there, 1 past the tunnel's walls.
        distance: f64,
        /// How much of the column is mountain: the tunnel starts at 0.25, and is whole from 0.5.
        weight: f64,
        /// The y of the tunnel's middle: the same as the water's, or near.
        centre: f64,
        /// How far it reaches up and down from there.
        reach: f64,
    },
}

impl RiverCarving<'_> {
    /// How open a cell is: over 0.4 is open, 0 is rock.
    ///
    /// * `y`: Its height (TFC y).
    /// * `others`: How open the biomes, shores and volcanoes have it.
    pub fn noise(&self, y: i32, others: f64) -> f64 {
        let fy = f64::from(y);
        // A roof over the water as high as the bed is deep. It matters where the ground ends up
        // higher than this valley's bed: at the edge of another biome, or under a volcano.
        let way_through = |bed: f64, clear_under: f64| {
            bed < clear_under && fy > bed && fy < SEA_LEVEL + HEADROOM + (SEA_LEVEL - bed)
        };
        match *self {
            RiverCarving::None => others,
            RiverCarving::Valley { bed, clear_under } => {
                if way_through(bed, clear_under) {
                    1.0
                } else if fy > bed {
                    0.0
                } else {
                    others
                }
            }
            RiverCarving::SlotCanyon {
                bed,
                distance,
                walls,
                x,
                z,
            } => {
                if way_through(bed, SEA_LEVEL) {
                    return 1.0;
                }
                if distance >= 1.0 {
                    return others;
                }
                // Fading in from 8 under the water and out from 20 to 35 over it.
                let over = fy - SEA_LEVEL;
                let fade = if over > 35.0 || over <= -8.0 {
                    0.0
                } else if over > 20.0 {
                    1.0 - (over - 20.0) / 15.0
                } else if over > 0.0 {
                    1.0
                } else {
                    (over + 8.0) / 8.0
                };
                let hollowed = if fade > 0.0 {
                    fade * walls.get_3d(x, fy, z)
                } else {
                    0.0
                };
                lerp(distance, hollowed, others)
            }
            RiverCarving::Tunnel {
                bed,
                distance,
                weight,
                centre,
                reach,
            } => {
                if way_through(bed, SEA_LEVEL) {
                    return 1.0;
                }
                let mut off = (fy - centre) / reach;
                if off > 0.0 {
                    // The roof rises towards the mouth.
                    off *= weight * weight;
                }
                let tunnel = (1.0 - off * off).max(0.0);
                lerp(distance, tunnel, others) * clamped_map(weight, 0.5, 0.25, 1.0, 0.0)
            }
        }
    }

    /// A y under which it opens nothing of its own, or `None` if it opens nothing anywhere.
    pub fn lowest(&self) -> Option<i32> {
        let way_through = |bed: f64, clear_under: f64| (bed < clear_under).then_some(bed);
        let lowest = match *self {
            RiverCarving::None => None,
            RiverCarving::Valley { bed, clear_under } => way_through(bed, clear_under),
            RiverCarving::SlotCanyon { bed, distance, .. } => {
                let walls = (distance < 1.0).then_some(SEA_LEVEL - 8.0);
                [way_through(bed, SEA_LEVEL), walls]
                    .into_iter()
                    .flatten()
                    .reduce(f64::min)
            }
            RiverCarving::Tunnel {
                bed,
                distance,
                weight,
                centre,
                reach,
            } => {
                let tunnel = (distance < 1.0 && weight > 0.25).then_some(centre - reach);
                [way_through(bed, SEA_LEVEL), tunnel]
                    .into_iter()
                    .flatten()
                    .reduce(f64::min)
            }
        };
        lowest.map(|y| y.floor() as i32)
    }
}

impl RiverNoises {
    /// What each kind of river valley in a column opens under its ground.
    ///
    /// * `weights`: The column's biome weights.
    /// * `info`: The nearest river.
    /// * `x`, `z`: The column, in blocks.
    /// * `height`: Its height before rivers.
    ///
    /// Returns them with their weights: they add up to 1.
    pub fn carvings(
        &self,
        weights: &BiomeWeights,
        info: &RiverInfo,
        x: i32,
        z: i32,
        height: f64,
    ) -> Vec<(f64, RiverCarving<'_>)> {
        let mut by_type = [0.0; RiverBlend::ALL.len()];
        for (biome, weight) in weights.iter() {
            by_type[river_blend(biome) as usize] += weight;
        }
        RiverBlend::ALL
            .iter()
            .zip(by_type)
            .filter(|&(_, w)| w > 0.0)
            .map(|(&blend, w)| (w, self.carving(blend, info, x, z, height, w)))
            .collect()
    }

    /// What one kind of river valley opens under a column.
    ///
    /// * `blend`: The kind.
    /// * `info`: The nearest river.
    /// * `x`, `z`: The column, in blocks.
    /// * `height`: Its height before rivers.
    /// * `this_weight`: The column's total weight of biomes with this kind.
    pub fn carving(
        &self,
        blend: RiverBlend,
        info: &RiverInfo,
        x: i32,
        z: i32,
        height: f64,
        this_weight: f64,
    ) -> RiverCarving<'_> {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let nd = info.norm_dist_sq();
        let bed = || self.height(blend, info, x, z, height, this_weight);
        match blend {
            RiverBlend::None => RiverCarving::None,
            RiverBlend::TallCanyon => {
                let distance = nd * 1.3 + self.canyon_dist.get(fx, fz);
                // Wide rivers hollow less of their walls, so less is left hanging.
                let narrowed = distance * clamped_map(info.width_sq, 144.0, 324.0, 0.7, 1.1);
                RiverCarving::SlotCanyon {
                    bed: bed(),
                    distance: narrowed.max(0.0),
                    walls: &self.canyon_walls,
                    x: fx,
                    z: fz,
                }
            }
            RiverBlend::Cave => RiverCarving::Tunnel {
                bed: 55.0 + nd * 1.3 * 16.0,
                distance: (nd * 1.3 - 0.1).clamp(0.0, 1.0),
                weight: this_weight,
                centre: self.cave_centre.get(fx, fz),
                reach: self.cave_height.get(fx, fz),
            },
            // Floodplains' shallows are left alone, or they'd be wide, flat caves.
            RiverBlend::Floodplain => RiverCarving::Valley {
                bed: bed(),
                clear_under: SEA_LEVEL - 2.5,
            },
            _ => RiverCarving::Valley {
                bed: bed(),
                clear_under: SEA_LEVEL,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Biome::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    // ---- geometry ----

    #[test]
    fn projection_is_clamped_to_the_segment() {
        let (v, w) = ((0.0, 0.0), (10.0, 0.0));
        assert!(close(project_along_line(v, w, (5.0, 3.0)), 0.5));
        assert!(close(project_along_line(v, w, (-4.0, 1.0)), 0.0));
        assert!(close(project_along_line(v, w, (20.0, 1.0)), 1.0));
        assert!(
            close(project_along_line(v, v, (3.0, 3.0)), 0.0),
            "zero-length segment"
        );
    }

    #[test]
    fn distance_to_segment_uses_the_nearest_end_past_the_ends() {
        let (v, w) = ((0.0, 0.0), (10.0, 0.0));
        assert!(close(distance_to_segment_sq(v, w, (5.0, 3.0)), 9.0));
        assert!(close(distance_to_segment_sq(v, w, (13.0, 4.0)), 25.0));
    }

    // ---- fractal ----

    #[test]
    fn a_fractal_keeps_its_ends_and_has_the_right_number_of_points() {
        let mut rng = Rng::new(1);
        let f = MidpointFractal::new(&mut rng, 4, (1.0, 2.0), (4.0, 6.0));
        assert_eq!(f.points.len(), 17);
        assert_eq!(f.points[0], (1.0, 2.0));
        assert_eq!(f.points[16], (4.0, 6.0));
    }

    #[test]
    fn every_midpoint_moves_off_the_straight_line() {
        let mut rng = Rng::new(9);
        let f = MidpointFractal::new(&mut rng, 1, (0.0, 0.0), (10.0, 0.0));
        let (mx, mz) = f.points[1];
        // Each axis is jittered by 0.05..=0.2 of the length (10).
        assert!((0.5..=2.0).contains(&(mx - 5.0).abs()), "{mx}");
        assert!((0.5..=2.0).contains(&mz.abs()), "{mz}");
    }

    #[test]
    fn the_fractal_stays_inside_its_encompassing_range() {
        for seed in 0..200 {
            let mut rng = Rng::new(seed);
            let (s, d) = ((0.0, 0.0), (2.7, 1.3));
            let f = MidpointFractal::new(&mut rng, BISECTIONS, s, d);
            let bound = encompassing_range(BISECTIONS) * norm_inf(2.7, 1.3);
            for &p in &f.points {
                assert!(
                    distance_to_segment_sq(s, d, p).sqrt() <= bound + 1e-9,
                    "seed {seed}"
                );
            }
        }
    }

    #[test]
    fn maybe_intersect_never_misses_a_real_intersection() {
        let mut rng = Rng::new(3);
        let f = MidpointFractal::new(&mut rng, BISECTIONS, (0.0, 0.0), (3.0, 1.0));
        for i in 0..400 {
            let p = (i as f64 % 20.0 * 0.3 - 1.5, (i / 20) as f64 * 0.3 - 2.5);
            let dist = f.intersect_distance(p).sqrt();
            assert!(f.maybe_intersect(p, dist + 1e-9), "{p:?}");
        }
    }

    #[test]
    fn encompassing_range_grows_then_settles() {
        assert_eq!(encompassing_range(0), 0.0);
        let ranges: Vec<f64> = (0..8).map(encompassing_range).collect();
        assert!(ranges.windows(2).all(|w| w[1] >= w[0]));
        assert!(
            ranges[7] < 1.0,
            "the fractal stays within one length of its line"
        );
    }

    // ---- nearest river ----

    fn river(source: (f64, f64), drain: (f64, f64), width: f64, drain_width: f64) -> NearbyRiver {
        // Zero bisections: a straight line, so distances are easy to check.
        let fractal = MidpointFractal::new(&mut Rng::new(0), 0, source, drain);
        NearbyRiver {
            fractal,
            source,
            drain,
            width,
            drain_width,
        }
    }

    #[test]
    fn info_measures_distance_in_blocks_and_width_along_the_segment() {
        // A river along grid z = 0.5 (block z = 64), from grid x 0 to 2, width 8 to 16.
        let rivers = ChunkRivers {
            rivers: vec![river((0.0, 0.5), (2.0, 0.5), 8.0, 16.0)],
        };
        let info = rivers.info_at(128, 64 + 10).unwrap(); // halfway along, 10 blocks off
        assert!((info.dist_sq - 100.0).abs() < 1e-6, "{}", info.dist_sq);
        assert!(
            (info.width_sq - 144.0).abs() < 1e-6,
            "width 12 halfway: {}",
            info.width_sq
        );
    }

    #[test]
    fn nothing_beyond_reach() {
        let rivers = ChunkRivers {
            rivers: vec![river((0.0, 0.5), (2.0, 0.5), 8.0, 8.0)],
        };
        assert!(rivers.info_at(128, 64 + 49).is_some());
        assert!(rivers.info_at(128, 64 + 51).is_none());
    }

    #[test]
    fn a_wide_river_beats_a_narrow_one_slightly_closer() {
        // Wide river 15 blocks away (0.625 widths), narrow one 10 away (1.25 widths).
        // (Straight test rivers, so the quick test is exact: each river is only measured
        // if it could be nearer than the best so far, hence the wide one comes first.)
        let rivers = ChunkRivers {
            rivers: vec![
                river(
                    (0.0, 0.5 + 25.0 / 128.0),
                    (2.0, 0.5 + 25.0 / 128.0),
                    24.0,
                    24.0,
                ),
                river((0.0, 0.5), (2.0, 0.5), 8.0, 8.0),
            ],
        };
        let info = rivers.info_at(128, 64 + 10).unwrap();
        assert!(
            (info.width_sq - 576.0).abs() < 1e-6,
            "chose the wide one: {}",
            info.width_sq
        );
    }

    // ---- blend types ----

    #[test]
    fn blend_types_index_their_own_slot() {
        for (i, b) in RiverBlend::ALL.iter().enumerate() {
            assert_eq!(*b as usize, i, "{b:?}");
        }
    }

    #[test]
    fn biomes_get_tfcs_river_types() {
        assert_eq!(river_blend(Plains), RiverBlend::Floodplain);
        assert_eq!(river_blend(Lowlands), RiverBlend::Banked);
        assert_eq!(river_blend(Highlands), RiverBlend::Canyon);
        assert_eq!(river_blend(Plateau), RiverBlend::TallCanyon);
        assert_eq!(river_blend(Mountains), RiverBlend::Cave);
        assert_eq!(river_blend(Ocean), RiverBlend::None);
    }

    fn info(norm_dist_sq: f64, width: f64) -> RiverInfo {
        RiverInfo {
            dist_sq: norm_dist_sq * width * width,
            width_sq: width * width,
            flow: Flow::E,
        }
    }

    #[test]
    fn every_carving_river_bed_is_under_water() {
        // At the river's centre line, deep inside its biome, every carving type puts the
        // bed below sea level, so the sea-level water fills it.
        let noises = RiverNoises::new(42);
        for blend in RiverBlend::ALL {
            if matches!(blend, RiverBlend::None | RiverBlend::Cave) {
                continue;
            }
            for i in 0..100 {
                let h = noises.height(blend, &info(0.0, 12.0), i * 31, i * -17, 120.0, 1.0);
                assert!(h < SEA_LEVEL, "{blend:?} bed at {h}");
            }
        }
    }

    #[test]
    fn far_from_the_river_the_terrain_is_left_alone() {
        let noises = RiverNoises::new(42);
        for blend in [
            RiverBlend::Floodplain,
            RiverBlend::Wide,
            RiverBlend::Canyon,
            RiverBlend::TallCanyon,
        ] {
            // About 2.3 widths out (norm 5) the valley profile is above low terrain.
            let h = noises.height(blend, &info(5.0, 8.0), 100, 100, 66.0, 1.0);
            assert!(close(h, 66.0), "{blend:?}: {h}");
        }
    }

    #[test]
    fn valleys_rise_away_from_the_river() {
        let noises = RiverNoises::new(42);
        for blend in [
            RiverBlend::Wide,
            RiverBlend::Canyon,
            RiverBlend::TallCanyon,
            RiverBlend::Talus,
        ] {
            let near = noises.height(blend, &info(0.0, 12.0), 50, 50, 200.0, 1.0);
            let far = noises.height(blend, &info(2.0, 12.0), 50, 50, 200.0, 1.0);
            assert!(far > near, "{blend:?}: {near} then {far}");
        }
    }

    #[test]
    fn a_fully_underground_river_leaves_the_surface_alone() {
        let noises = RiverNoises::new(42);
        assert!(close(
            noises.height(RiverBlend::Cave, &info(0.0, 12.0), 0, 0, 150.0, 0.8),
            150.0
        ));
        // At a mountain's edge (low weight) it becomes a canyon.
        assert!(noises.height(RiverBlend::Cave, &info(0.0, 12.0), 0, 0, 150.0, 0.3) < SEA_LEVEL);
    }

    #[test]
    fn blending_two_types_gives_their_weighted_mix() {
        let noises = RiverNoises::new(42);
        let mut w = BiomeWeights::default();
        w.add(Plains, 0.6);
        w.add(Highlands, 0.4);
        let i = info(0.3, 10.0);
        let mixed = noises.blend(&w, &i, 7, 9, 90.0);
        let expected = 0.6 * noises.height(RiverBlend::Floodplain, &i, 7, 9, 90.0, 0.6)
            + 0.4 * noises.height(RiverBlend::Canyon, &i, 7, 9, 90.0, 0.4);
        assert!(close(mixed, expected));
    }

    // ---- gathering from real regions ----

    #[test]
    fn gathering_finds_rivers_in_real_terrain() {
        let generator = RegionGenerator::new(42);
        let mut chunks_with_rivers = 0;
        for i in 0..64 {
            let rivers = ChunkRivers::gather(&generator, 42, i * 160 - 5000, i * 96 - 3000);
            chunks_with_rivers += (!rivers.rivers.is_empty()) as usize;
        }
        assert!(
            chunks_with_rivers > 5,
            "only {chunks_with_rivers} of 64 chunks have a river nearby"
        );
    }

    #[test]
    fn gathering_is_deterministic() {
        let generator = RegionGenerator::new(42);
        let a = ChunkRivers::gather(&generator, 42, 320, -640);
        let b = ChunkRivers::gather(&RegionGenerator::new(42), 42, 320, -640);
        assert_eq!(a.rivers.len(), b.rivers.len());
        for (ra, rb) in a.rivers.iter().zip(&b.rivers) {
            assert_eq!(ra.fractal.points, rb.fractal.points);
        }
    }
}
