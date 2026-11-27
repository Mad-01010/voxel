//! Tasks 7 and 8: how far each point is from the ocean, and from deep ocean.
//!
//! Lots of later decisions read these: how high land rises (further inland is higher),
//! where mountains and islands go, and how wet and mild the climate is.
//!
//! Both are the same multi-source BFS as `distance_to_edge`, just started from different
//! points, so there's one shared [`distance_from`] for you to write.
//!
//! Like everything in the region sim, these only see this region. Land near the region's
//! edge may have ocean just across the border that it doesn't know about.
//!
//! From TFC's `AnnotateDistanceToOcean` and `AnnotateDistanceToDeepOcean`.

use std::collections::{HashMap, VecDeque};

use super::{Point, Region, RegionGenerator};

/// Distance given to points no source can reach.
pub const UNREACHED: u8 = u8::MAX;

/// Multi-source BFS. Every point where `is_source` is true gets distance 0; every other point
/// gets the number of 8-neighbour steps to the nearest source, or [`UNREACHED`] if there's
/// no source in the region. The result is written with `set(point, distance)`.
///
/// It's the BFS from `distance_to_edge`, generalised:
/// - The sources come from a closure instead of being hard-coded.
/// - The result goes through a closure too, so the same function can fill
///   `distance_to_ocean` or `distance_to_deep_ocean` (or anything else later).
/// - Because `set` can only write, you can't read distances back out of the points to know
///   what's been visited. Keep your own: a `HashMap<(i32, i32), u8>` from position to
///   distance works as both the visited set and the result, and you write everything
///   through `set` at the end.
///
/// The steps can't overflow a `u8` in practice (regions are ~200 points wide), but use
/// `saturating_add` anyway so a bug can't wrap around to small distances.
pub fn distance_from(
    region: &mut Region,
    is_source: impl Fn(&Point) -> bool,
    set: impl Fn(&mut Point, u8),
) {
    let mut distances: HashMap<(i32, i32), u8> = HashMap::new();
    let mut queue: VecDeque<(i32, i32)> = VecDeque::new();

    for (gx, gz, point) in region.iter() {
        if is_source(point) {
            distances.insert((gx, gz), 0);
            queue.push_back((gx, gz));
        }
    }

    let dirs = [
        (-1, -1),
        (0, -1),
        (1, -1),
        (-1, 0),
        (1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
    ];

    while let Some((gx, gz)) = queue.pop_front() {
        let current_dist = distances[&(gx, gz)];
        let next_dist = current_dist.saturating_add(1);

        for (dx, dz) in dirs {
            let nx = gx + dx;
            let nz = gz + dz;
            if !region.contains(nx, nz) || distances.contains_key(&(nx, nz)) {
                continue;
            }
            distances.insert((nx, nz), next_dist);
            queue.push_back((nx, nz));
        }
    }
    let coords: Vec<(i32, i32)> = region.iter().map(|(gx, gz, _)| (gx, gz)).collect();

    for (gx, gz) in coords {
        let dist = *distances.get(&(gx, gz)).unwrap_or(&UNREACHED);
        if let Some(point) = region.at_mut(gx, gz) {
            set(point, dist);
        }
    }
}

/// Sets `distance_to_ocean` (sources: every point that isn't land) and then `shore`
/// (an ocean point with at least one land neighbour among its 8).
pub fn apply_distance_to_ocean(_generator: &RegionGenerator, region: &mut Region) {
    distance_from(
        region,
        |point| !point.is_land(),
        |point, dist| point.distance_to_ocean = dist,
    );
    let dirs = [
        (-1, -1),
        (0, -1),
        (1, -1),
        (-1, 0),
        (1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
    ];
    let coords: Vec<(i32, i32)> = region.iter().map(|(gx, gz, _)| (gx, gz)).collect();

    for (gx, gz) in coords {
        let is_ocean = region.at(gx, gz).is_some_and(|p| !p.is_land());
        if !is_ocean {
            continue;
        }

        let touches_land = dirs.iter().any(|(dx, dz)| {
            let nx = gx + dx;
            let nz = gz + dz;
            region.contains(nx, nz) && region.at(nx, nz).is_some_and(|p| p.is_land())
        });

        if touches_land && let Some(point) = region.at_mut(gx, gz) {
            point.shore = true;
        }
    }
}

/// Sets `distance_to_deep_ocean` (sources: `Point::is_deep_ocean`).
pub fn apply_distance_to_deep_ocean(_generator: &RegionGenerator, region: &mut Region) {
    distance_from(
        region,
        |point| point.is_deep_ocean(),
        |point, dist| point.distance_to_deep_ocean = dist,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cellular::Cell;
    use crate::region::{Ocean, Task, Terrain};

    fn square(size: i32) -> Region {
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
                region.insert(gx, gz).terrain = Terrain::Land;
            }
        }
        region
    }

    #[test]
    fn distance_from_a_single_source_is_chessboard_distance() {
        let mut region = square(15);
        region.at_mut(4, 9).unwrap().terrain = Terrain::Ocean(Ocean::Shelf);
        distance_from(
            &mut region,
            |p| !p.is_land(),
            |p, d| p.distance_to_ocean = d,
        );
        for (gx, gz, p) in region.iter() {
            let expected = (gx - 4).abs().max((gz - 9).abs()) as u8;
            assert_eq!(p.distance_to_ocean, expected, "at ({gx}, {gz})");
        }
    }

    #[test]
    fn distance_from_no_sources_is_unreached() {
        let mut region = square(10);
        distance_from(
            &mut region,
            |p| !p.is_land(),
            |p, d| p.distance_to_ocean = d,
        );
        assert!(
            region
                .iter()
                .all(|(_, _, p)| p.distance_to_ocean == UNREACHED)
        );
    }

    #[test]
    fn distance_from_uses_the_nearest_of_several_sources() {
        let mut region = square(20);
        region.at_mut(0, 0).unwrap().terrain = Terrain::Ocean(Ocean::Trench);
        region.at_mut(19, 19).unwrap().terrain = Terrain::Ocean(Ocean::Trench);
        distance_from(
            &mut region,
            |p| p.is_deep_ocean(),
            |p, d| p.distance_to_deep_ocean = d,
        );
        assert_eq!(region.at(5, 2).unwrap().distance_to_deep_ocean, 5);
        assert_eq!(region.at(15, 17).unwrap().distance_to_deep_ocean, 4);
    }

    /// Slow but obviously correct: grow a square ring until it hits a source.
    fn brute_force(region: &Region, gx: i32, gz: i32, is_source: impl Fn(&Point) -> bool) -> u8 {
        for r in 0i32..250 {
            for dz in -r..=r {
                for dx in -r..=r {
                    if (dx.abs() == r || dz.abs() == r)
                        && region.at(gx + dx, gz + dz).is_some_and(&is_source)
                    {
                        return r as u8;
                    }
                }
            }
        }
        UNREACHED
    }

    fn snapshots(task: Task) -> Vec<Region> {
        let generator = RegionGenerator::new(31);
        (0..4)
            .map(|i| generator.snapshot(generator.sample_cell(i * 180 - 200, i * 90), task))
            .collect()
    }

    #[test]
    fn distance_to_ocean_matches_brute_force() {
        for region in snapshots(Task::AnnotateDistanceToOcean) {
            for (gx, gz, p) in region.iter().step_by(11) {
                assert_eq!(
                    p.distance_to_ocean,
                    brute_force(&region, gx, gz, |q| !q.is_land()),
                    "at ({gx}, {gz})"
                );
            }
        }
    }

    #[test]
    fn shore_means_ocean_next_to_land() {
        for region in snapshots(Task::AnnotateDistanceToOcean) {
            for (gx, gz, p) in region.iter() {
                let land_nearby = (-1..=1).any(|dx| {
                    (-1..=1).any(|dz| region.at(gx + dx, gz + dz).is_some_and(|q| q.is_land()))
                });
                assert_eq!(p.shore, !p.is_land() && land_nearby, "at ({gx}, {gz})");
            }
        }
    }

    #[test]
    fn distance_to_deep_ocean_matches_brute_force() {
        for region in snapshots(Task::AnnotateDistanceToDeepOcean) {
            for (gx, gz, p) in region.iter().step_by(11) {
                assert_eq!(
                    p.distance_to_deep_ocean,
                    brute_force(&region, gx, gz, |q| q.is_deep_ocean()),
                    "at ({gx}, {gz})"
                );
            }
        }
    }
}
