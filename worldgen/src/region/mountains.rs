//! Task 11: mountain ranges, volcanic island arcs, and barrier islands.
//!
//! Three things happen:
//!
//! 1. **Collision ranges.** Land right at the edge of a plate that's colliding with its
//!    neighbour becomes mountain (think the Himalayas). A per-point rule.
//! 2. **Random features.** Up to 40 attempts, each picking a random point and, if that point
//!    suits one, growing one of three features from it:
//!    - a **mountain range** along a base-land-height contour (inland, or coastal if low);
//!    - a **volcanic arc** offshore of a subduction zone, along a distance-to-deep-ocean
//!      contour (think Japan, the Aleutians);
//!    - a **barrier island chain** off a rifting coast, along a distance-to-land contour
//!      (think the US east coast).
//!
//!    It stops early once 3 ranges and 6 "island points" are placed (an arc is worth 2).
//! 3. Features smaller than 46 points are thrown away: they were squeezed by the coastline or
//!    region edge and wouldn't look like ranges.
//!
//! All three features grow with the same [`contour_walk`], configured by a [`ContourWalk`].
//!
//! A conversion to know about: our `distance_to_edge` and `distance_to_ocean` are both TFC's
//! plus 1 on land, so TFC thresholds on them are shifted by one here.
//!
//! From TFC's `AddMountainsAndBarrierIslands`.

use super::continents::continent_value;
use super::{Ocean, Point, Region, RegionGenerator, Task, Terrain};
use crate::rng::Rng;
use std::collections::{HashSet, VecDeque};

/// How one kind of feature follows its contour.
#[derive(Clone, Copy)]
pub struct ContourWalk {
    /// The contour field to follow, e.g. `|p| p.base_land_height`.
    pub value: fn(&Point) -> u8,
    /// Which points the walk may enter at all.
    pub allowed: fn(&Point) -> bool,
    /// The walk stays within `origin - below ..= origin + above` on `value`.
    pub below: u8,
    pub above: u8,
    /// Neighbourhood size: 1 means 3x3, 2 means 5x5 (lets arcs hop small gaps).
    pub radius: i32,
    /// The walk stops after `base_size + rng.below(extra_size)` points (roughly).
    pub base_size: u32,
    pub extra_size: u32,
}

impl ContourWalk {
    /// Rolls this walk's size limit (one roll).
    pub fn roll_max_size(&self, rng: &mut Rng) -> usize {
        (self.base_size + rng.below(self.extra_size)) as usize
    }
}

fn is_shelf(p: &Point) -> bool {
    p.terrain == Terrain::Ocean(Ocean::Shelf)
}

/// Mountain ranges follow base land height, on land. The second condition stops coastal
/// ranges veering inland where a region edge creates a false low point (TFC: base > 2 or
/// TFC distance to ocean < 3, which is ours < 4).
pub const MOUNTAIN_RANGE: ContourWalk = ContourWalk {
    value: |p| p.base_land_height,
    allowed: |p| p.is_land() && (p.base_land_height > 2 || p.distance_to_ocean < 4),
    below: 1,
    above: 1,
    radius: 1,
    base_size: 70,
    extra_size: 40,
};

/// Volcanic arcs follow distance to deep ocean, across shelf above a subduction zone.
pub const VOLCANIC_ARC: ContourWalk = ContourWalk {
    value: |p| p.distance_to_deep_ocean,
    allowed: |p| is_shelf(p) && p.divergence < 0.0,
    below: 1,
    above: 2,
    radius: 2,
    base_size: 90,
    extra_size: 50,
};

/// Barrier islands follow distance to land, across shelf.
pub const BARRIER_ISLANDS: ContourWalk = ContourWalk {
    value: |p| p.distance_to_land,
    allowed: is_shelf,
    below: 1,
    above: 1,
    radius: 1,
    base_size: 70,
    extra_size: 40,
};

/// Features with this many points or fewer are discarded.
pub const MIN_FEATURE_SIZE: usize = 45;

/// Step 1: marks collision-range mountains.
///
/// A point becomes `mountain` if it's land, its plate is colliding (`divergence < 0`), and
/// it's close enough to the plate edge. "Close enough" depends on the continent value
/// (`continent_value(generator, gx, gz, point)`, from the continents task), so ranges are
/// wider where the continent is more solid:
///
/// TFC: `distanceToEdge < 1.5 * continent - 5.2`. TFC's distance to edge is ours minus 1, so
/// here it's `(distance_to_edge - 1) < 1.5 * continent - 5.2`. (Compare in `f64`.)
pub fn collision_ranges(generator: &RegionGenerator, region: &mut Region) {
    let positions: Vec<(i32, i32)> = region.iter().map(|(gx, gz, _)| (gx, gz)).collect();

    for (gx, gz) in positions {
        let should_be_mountain = match region.at(gx, gz) {
            Some(point) if point.is_land() && point.divergence < 0.0 => {
                let continent = continent_value(generator, gx, gz, point);
                let edge_dist = point.distance_to_edge as f64 - 1.0;
                edge_dist < 1.5 * continent - 5.2
            }
            _ => continue,
        };
        if should_be_mountain && let Some(point) = region.at_mut(gx, gz) {
            point.mountain = true;
        }
    }
}

/// Grows a feature from `origin` along a contour, and returns the positions it covers,
/// starting with `origin`.
///
/// It's a BFS with two twists:
///
/// - **Band.** Let `start = max(1, value(origin))` (so a walk starting on the 0 contour can
///   still use the 0..=2 band). A neighbour may join only if it's `allowed`, unexplored, and
///   its value is within `start - below ..= start + above`. Do this arithmetic in `i32`;
///   `start + above` can overflow a `u8` when the field is `UNREACHED`.
/// - **Along, not across.** If the neighbour's value equals the *current* point's value,
///   `push_front` it; otherwise `push_back`. Same-contour points get explored first, so the
///   walk runs along the contour and only steps across it when it has to.
///
/// Neighbours are every `(dx, dz)` in `-radius..=radius` (x outer loop, z inner), skipping
/// `(0, 0)`. Every point that joins goes straight into the result.
///
/// **Size limit:** when you pop a point, if the result already has more than `max_size`
/// points, stop. (So it can overshoot by up to one point's worth of neighbours, as in TFC.)
///
/// The order you visit neighbours in decides which points join first, so keep the loop
/// order above if you want to match the expected map exactly.
pub fn contour_walk(
    region: &Region,
    origin: (i32, i32),
    walk: &ContourWalk,
    max_size: usize,
) -> Vec<(i32, i32)> {
    let mut result: Vec<(i32, i32)> = Vec::new();
    let mut visited: HashSet<(i32, i32)> = HashSet::new();
    let mut queue: VecDeque<(i32, i32)> = VecDeque::new();

    let Some(origin_point) = region.at(origin.0, origin.1) else {
        return result;
    };

    let start = (walk.value)(origin_point).max(1) as i32;
    let min_val = start - walk.below as i32;
    let max_val = start + walk.above as i32;

    visited.insert(origin);
    result.push(origin);
    queue.push_back(origin);

    while let Some((cx, cz)) = queue.pop_front() {
        if result.len() > max_size {
            break;
        }

        let cur_val = match region.at(cx, cz) {
            Some(p) => (walk.value)(p),
            None => continue,
        };

        for dx in -walk.radius..=walk.radius {
            for dz in -walk.radius..=walk.radius {
                if dx == 0 && dz == 0 {
                    continue;
                }

                let nx = cx + dx;
                let nz = cz + dz;

                if visited.contains(&(nx, nz)) {
                    continue;
                }

                let Some(np) = region.at(nx, nz) else {
                    continue;
                };

                if !(walk.allowed)(np) {
                    continue;
                }

                let n_val = (walk.value)(np);
                let n_val_i32 = n_val as i32;
                if n_val_i32 < min_val || n_val_i32 > max_val {
                    continue;
                }

                visited.insert((nx, nz));
                result.push((nx, nz));

                if n_val == cur_val {
                    queue.push_front((nx, nz));
                } else {
                    queue.push_back((nx, nz));
                }
            }
        }
    }

    result
}

/// Which feature a random origin point can start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    MountainRange,
    VolcanicArc,
    BarrierIslands,
}

/// Decides what `origin` can start, given how many ranges and island points are placed.
/// Checked in this order; the first match wins:
///
/// | Feature          | Needs                                                                     |
/// |------------------|---------------------------------------------------------------------------|
/// | `MountainRange`  | `ranges < 3`, and either (land and `base_land_height <= 1`) or `4 <= base_land_height <= 11` |
/// | `VolcanicArc`    | `islands < 6`, shelf, `divergence < 0`, `distance_to_deep_ocean <= 3`, `distance_to_land > 2` |
/// | `BarrierIslands` | `islands < 6`, shelf, `divergence > 0`, `2 < distance_to_land < 6`        |
///
/// Otherwise `None`. Mountain ranges come in two kinds: right on the coast (base height 0 or 1)
/// or in the uplands (4 to 11). Nothing starts in between, so ranges don't sit just inland
/// of every coast.
pub fn choose_feature(origin: &Point, ranges: u32, islands: u32) -> Option<Feature> {
    let is_shelf = is_shelf(origin);

    match (
        ranges < 3
            && ((origin.is_land() && origin.base_land_height <= 1)
                || (4..=11).contains(&origin.base_land_height)),
        islands < 6
            && is_shelf
            && origin.divergence < 0.0
            && origin.distance_to_deep_ocean <= 3
            && origin.distance_to_land > 2,
        islands < 6
            && is_shelf
            && origin.divergence > 0.0
            && (2 < origin.distance_to_land && origin.distance_to_land < 6),
    ) {
        (true, _, _) => Some(Feature::MountainRange),
        (_, true, _) => Some(Feature::VolcanicArc),
        (_, _, true) => Some(Feature::BarrierIslands),
        _ => None,
    }
}
/// Runs the whole task.
///
/// 1. `collision_ranges`.
/// 2. `let mut rng = generator.rng(region, Task::AddMountains);` and counters `ranges` and
///    `islands`, both 0.
/// 3. Up to 40 attempts, stopping early once `ranges >= 3 && islands >= 6`. Each attempt:
///    - `region.random_position(&mut rng)`; skip the attempt if it's not in the cell.
///    - `choose_feature`; skip if `None`. Otherwise pick the matching `ContourWalk`,
///      roll its `max_size`, and `contour_walk`.
///    - If the result has `<= MIN_FEATURE_SIZE` points, discard it (the attempt is used up).
///    - Otherwise mark every point in it, using the **origin's** values (read them before
///      you change anything):
///      - **Mountain range:** `mountain = true`; also `volcanic` if the origin had
///        `divergence < 0` and `base_land_height < 8`; also `coastal_mountain` if the
///        origin had `base_land_height <= 2`. Then `ranges += 1`.
///      - **Volcanic arc:** every point becomes `Ocean(Reef)` and `volcanic`. Points whose
///        `distance_to_deep_ocean` is the origin's or one more also get `barrier_island`
///        (use the origin's raw value here, not the `max(1, ..)` from the walk). Then
///        `islands += 2`.
///      - **Barrier islands:** every point becomes `Ocean(Reef)`. Points whose
///        `distance_to_land` equals `max(1, origin's distance_to_land)` also get
///        `barrier_island`. Then `islands += 1`.
///
/// The rolls must happen in this order (position, then size only if a feature was chosen)
/// to match the expected map exactly. Any order gives a valid world.
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    collision_ranges(generator, region);

    let mut rng = generator.rng(region, Task::AddMountains);
    let mut ranges: u32 = 0;
    let mut islands: u32 = 0;

    for _ in 0..40 {
        if ranges >= 3 && islands >= 6 {
            break;
        }
        let pos = region.random_position(&mut rng);
        let Some(origin_point) = region.at(pos.0, pos.1) else {
            continue;
        };
        let Some(feature) = choose_feature(origin_point, ranges, islands) else {
            continue;
        };

        let origin_divergence = origin_point.divergence;
        let origin_base_land_height = origin_point.base_land_height;
        let origin_deep_ocean = origin_point.distance_to_deep_ocean;
        let origin_land_dist = origin_point.distance_to_land;

        let walk = match feature {
            Feature::MountainRange => MOUNTAIN_RANGE,
            Feature::VolcanicArc => VOLCANIC_ARC,
            Feature::BarrierIslands => BARRIER_ISLANDS,
        };

        let max_size = walk.roll_max_size(&mut rng);
        let points = contour_walk(region, pos, &walk, max_size);
        if points.len() <= MIN_FEATURE_SIZE {
            continue;
        }

        for (gx, gz) in points {
            if let Some(p) = region.at_mut(gx, gz) {
                if feature == Feature::MountainRange {
                    p.mountain = true;
                    if origin_divergence < 0.0 && origin_base_land_height < 8 {
                        p.volcanic = true;
                    }
                    if origin_base_land_height <= 2 {
                        p.coastal_mountain = true;
                    }
                } else if feature == Feature::VolcanicArc {
                    p.terrain = Terrain::Ocean(Ocean::Reef);
                    p.volcanic = true;
                    if p.distance_to_deep_ocean == origin_deep_ocean
                        || p.distance_to_deep_ocean == origin_deep_ocean.saturating_add(1)
                    {
                        p.barrier_island = true;
                    }
                } else if feature == Feature::BarrierIslands {
                    p.terrain = Terrain::Ocean(Ocean::Reef);
                    if p.distance_to_land == origin_land_dist.max(1) {
                        p.barrier_island = true;
                    }
                }
            }
        }
        match feature {
            Feature::MountainRange => ranges += 1,
            Feature::VolcanicArc => islands += 2,
            Feature::BarrierIslands => islands += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cellular::Cell;

    fn point(f: impl FnOnce(&mut Point)) -> Point {
        let mut p = Point::default();
        f(&mut p);
        p
    }

    #[test]
    fn choose_feature_table() {
        use Feature::*;
        let land = |h: u8| {
            point(|p| {
                p.terrain = Terrain::Land;
                p.base_land_height = h;
            })
        };
        assert_eq!(
            choose_feature(&land(0), 0, 0),
            Some(MountainRange),
            "coastal"
        );
        assert_eq!(choose_feature(&land(1), 2, 6), Some(MountainRange));
        assert_eq!(
            choose_feature(&land(2), 0, 0),
            None,
            "just inland: no ranges start here"
        );
        assert_eq!(choose_feature(&land(3), 0, 0), None);
        assert_eq!(
            choose_feature(&land(4), 0, 0),
            Some(MountainRange),
            "uplands"
        );
        assert_eq!(choose_feature(&land(11), 0, 0), Some(MountainRange));
        assert_eq!(choose_feature(&land(12), 0, 0), None, "too high");
        assert_eq!(choose_feature(&land(5), 3, 0), None, "already 3 ranges");

        let shelf = |div: f32, deep: u8, to_land: u8| {
            point(|p| {
                p.terrain = Terrain::Ocean(Ocean::Shelf);
                p.divergence = div;
                p.distance_to_deep_ocean = deep;
                p.distance_to_land = to_land;
            })
        };
        assert_eq!(choose_feature(&shelf(-0.5, 3, 3), 0, 0), Some(VolcanicArc));
        assert_eq!(
            choose_feature(&shelf(-0.5, 4, 3), 0, 0),
            None,
            "too far from deep water"
        );
        assert_eq!(
            choose_feature(&shelf(-0.5, 2, 2), 0, 0),
            None,
            "too close to land"
        );
        assert_eq!(
            choose_feature(&shelf(-0.5, 2, 4), 0, 6),
            None,
            "islands full"
        );
        assert_eq!(
            choose_feature(&shelf(0.5, 9, 3), 0, 0),
            Some(BarrierIslands)
        );
        assert_eq!(
            choose_feature(&shelf(0.5, 9, 5), 0, 5),
            Some(BarrierIslands)
        );
        assert_eq!(
            choose_feature(&shelf(0.5, 9, 6), 0, 0),
            None,
            "too far from land"
        );
        assert_eq!(
            choose_feature(&shelf(0.0, 9, 4), 0, 0),
            None,
            "needs rifting"
        );
        let deep = point(|p| {
            p.terrain = Terrain::Ocean(Ocean::AbyssalPlain);
            p.divergence = -1.0;
            p.distance_to_land = 4;
        });
        assert_eq!(choose_feature(&deep, 0, 0), None, "not shelf");
    }

    /// A hand-made land region whose base height is a function of position.
    fn landscape(size: i32, height: impl Fn(i32, i32) -> u8) -> Region {
        let cell = Cell {
            centre: (0.0, 0.0),
            neighbour_centre: (1.0, 0.0),
            grid: (0, 0),
            f1: 0.0,
            f2: 1.0,
            hash: 0,
        };
        let mut region = Region::new(cell);
        for gz in 0..size {
            for gx in 0..size {
                let p = region.insert(gx, gz);
                p.terrain = Terrain::Land;
                p.base_land_height = height(gx, gz);
                p.distance_to_ocean = 10;
            }
        }
        region
    }

    #[test]
    fn walk_stays_in_its_band_and_starts_at_the_origin() {
        // Base height rises by 1 every 3 columns.
        let region = landscape(60, |x, _| (x / 3) as u8);
        let path = contour_walk(&region, (30, 30), &MOUNTAIN_RANGE, 1000);
        assert_eq!(path[0], (30, 30));
        assert!(
            path.iter()
                .all(|&(x, z)| (9..=11).contains(&region.at(x, z).unwrap().base_land_height))
        );
        // With no size limit it covers the whole band: columns 27..=35, all 60 rows.
        assert_eq!(path.len(), 9 * 60);
        let unique: HashSet<_> = path.iter().collect();
        assert_eq!(unique.len(), path.len(), "a point joined twice");
    }

    #[test]
    fn walk_runs_along_the_contour_first() {
        // With a small limit, the walk should stretch along the contour (z), not across it (x).
        let region = landscape(80, |x, _| (x / 3) as u8);
        let path = contour_walk(&region, (40, 40), &MOUNTAIN_RANGE, 30);
        let xs = path.iter().map(|p| p.0);
        let zs = path.iter().map(|p| p.1);
        let x_span = xs.clone().max().unwrap() - xs.min().unwrap();
        let z_span = zs.clone().max().unwrap() - zs.min().unwrap();
        assert!(
            z_span > 2 * x_span,
            "walk spread across the contour: x span {x_span}, z span {z_span}"
        );
    }

    #[test]
    fn walk_respects_its_size_limit() {
        let region = landscape(60, |_, _| 6);
        let path = contour_walk(&region, (30, 30), &MOUNTAIN_RANGE, 50);
        assert!(
            path.len() > 50 && path.len() <= 50 + 8,
            "len {}",
            path.len()
        );
    }

    #[test]
    fn walk_from_the_zero_contour_uses_the_zero_to_two_band() {
        let mut region = landscape(30, |x, _| {
            if x < 10 {
                0
            } else if x < 20 {
                2
            } else {
                3
            }
        });
        // Low land may only join a range when it's near the coast (see MOUNTAIN_RANGE).
        for gz in 0..30 {
            for gx in 0..30 {
                region.at_mut(gx, gz).unwrap().distance_to_ocean = 2;
            }
        }
        let path = contour_walk(&region, (5, 5), &MOUNTAIN_RANGE, 10_000);
        assert!(
            path.iter()
                .any(|&(x, z)| region.at(x, z).unwrap().base_land_height == 2)
        );
        assert!(
            path.iter()
                .all(|&(x, z)| region.at(x, z).unwrap().base_land_height != 3)
        );
    }

    #[test]
    fn radius_two_hops_gaps() {
        // A column of forbidden land splits the region; the arc-style 5x5 neighbourhood hops it.
        let mut region = landscape(20, |_, _| 5);
        for gz in 0..20 {
            region.at_mut(10, gz).unwrap().distance_to_ocean = 10;
            region.at_mut(10, gz).unwrap().base_land_height = 2; // fails MOUNTAIN_RANGE's `allowed`
        }
        let narrow = contour_walk(&region, (3, 3), &MOUNTAIN_RANGE, 10_000);
        assert!(narrow.iter().all(|p| p.0 < 10));
        let wide = ContourWalk {
            radius: 2,
            ..MOUNTAIN_RANGE
        };
        assert!(
            contour_walk(&region, (3, 3), &wide, 10_000)
                .iter()
                .any(|p| p.0 > 10)
        );
    }

    fn snapshots(task: Task) -> Vec<Region> {
        let generator = RegionGenerator::new(1337);
        (0..12)
            .map(|i| generator.snapshot(generator.sample_cell(i * 140 - 800, i * 75 - 400), task))
            .collect()
    }

    #[test]
    fn collision_ranges_follow_the_rule() {
        let generator = RegionGenerator::new(1337);
        for i in 0..4 {
            let mut region = generator.snapshot(
                generator.sample_cell(i * 140 - 800, i * 75 - 400),
                Task::AnnotateDistanceToWestCoast,
            );
            collision_ranges(&generator, &mut region);
            for (gx, gz, p) in region.iter() {
                let expected = p.is_land()
                    && p.divergence < 0.0
                    && ((p.distance_to_edge as f64 - 1.0)
                        < 1.5 * continent_value(&generator, gx, gz, p) - 5.2);
                assert_eq!(p.mountain, expected, "({gx}, {gz})");
            }
        }
    }

    #[test]
    fn features_appear_and_are_consistent() {
        let (mut mountains, mut islands) = (0, 0);
        for region in snapshots(Task::AddMountains) {
            for (gx, gz, p) in region.iter() {
                if p.mountain {
                    assert!(p.is_land(), "mountain in the sea at ({gx}, {gz})");
                    mountains += 1;
                }
                if p.coastal_mountain {
                    assert!(p.mountain);
                }
                if p.barrier_island {
                    assert_eq!(
                        p.terrain,
                        Terrain::Ocean(Ocean::Reef),
                        "barrier island not on a reef at ({gx}, {gz})"
                    );
                    islands += 1;
                }
                if p.terrain == Terrain::Ocean(Ocean::Reef) && p.volcanic {
                    assert!(
                        p.divergence < 0.0,
                        "volcanic arc away from a subduction zone"
                    );
                }
            }
        }
        assert!(mountains > 0, "no mountains in 12 regions");
        assert!(islands > 0, "no barrier islands in 12 regions");
    }

    #[test]
    fn reefs_only_replace_shelf() {
        let generator = RegionGenerator::new(1337);
        for i in 0..12 {
            let cell = generator.sample_cell(i * 140 - 800, i * 75 - 400);
            let before = generator.snapshot(cell, Task::AnnotateDistanceToWestCoast);
            let after = generator.snapshot(cell, Task::AddMountains);
            for (gx, gz, p) in after.iter() {
                let was = before.at(gx, gz).unwrap();
                if p.terrain != was.terrain {
                    assert_eq!(was.terrain, Terrain::Ocean(Ocean::Shelf), "({gx}, {gz})");
                    assert_eq!(p.terrain, Terrain::Ocean(Ocean::Reef));
                }
            }
        }
    }

    #[test]
    fn same_region_same_features() {
        let generator = RegionGenerator::new(1337);
        let cell = generator.sample_cell(300, 300);
        let (a, b) = (
            generator.snapshot(cell, Task::AddMountains),
            generator.snapshot(cell, Task::AddMountains),
        );
        for ((x, z, p), (_, _, q)) in a.iter().zip(b.iter()) {
            assert_eq!(
                (p.mountain, p.barrier_island, p.terrain),
                (q.mountain, q.barrier_island, q.terrain),
                "({x}, {z})"
            );
        }
    }
}
