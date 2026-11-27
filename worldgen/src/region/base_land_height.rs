//! Task 9: a rough "height" for land, and a rough "depth" for ocean.
//!
//! **On land**, base height is just how far inland a point is. Later, mountains are placed
//! along its contours, and it decides which altitude band (lowlands, uplands, highlands)
//! each point gets. Near the region's edge, distance to ocean can't be trusted, because the
//! sea might be just across the border, so there it's blended towards `distance_to_edge`.
//! That keeps heights low and similar on both sides of a border.
//!
//! **In the ocean**, `distance_to_land` is a BFS from the land, except that about 1 in 15
//! steps is free: the point gets the *same* distance as the one it was reached from. That
//! roughens the depth contours, which later shape where barrier islands and atolls form.
//!
//! From TFC's `AnnotateBaseLandHeight`. (TFC also seeds its island points here, but islands
//! aren't added until a later task, so that part does nothing yet and is left out.)

use std::collections::{HashMap, VecDeque};

use super::ocean_distance::UNREACHED;
use super::{Region, RegionGenerator, Task};

/// Chance of a free step in the ocean BFS is 1 in this.
pub const SHORTCUT_ONE_IN: u32 = 15;

/// Base height for a land point.
///
/// 1. `height` is TFC's distance to ocean, which is ours minus 1 (so coastal land is 0).
/// 2. If `height > distance_to_edge`, blend: `(0.3 * height + 0.7 * distance_to_edge)`,
///    truncated to a whole number like TFC's `(byte)` cast does. Do this in `f32`, as TFC
///    does: neither 0.3 nor 0.7 is exact in binary, and for height 12, edge 2, `f32` lands
///    just above 5.0 while `f64` lands just below it and truncates to 4.
/// 3. If `distance_to_ocean` is `UNREACHED` (no ocean anywhere in the region), TFC's
///    formula doesn't apply. Use `distance_to_edge`: the edge is the only limit we know.
///
/// Why blend rather than just take the smaller of the two? Taking the smaller would make
/// height track the plate outline exactly near borders. Blending keeps some of the coastline's
/// shape while still pulling heights down.
pub fn base_land_height(distance_to_ocean: u8, distance_to_edge: u8) -> u8 {
    if distance_to_ocean == UNREACHED {
        return distance_to_edge;
    }
    let height = distance_to_ocean.saturating_sub(1);
    let h = height as f32;
    let e = distance_to_edge as f32;
    if h > e {
        (0.3 * h + 0.7 * e) as u8
    } else {
        height
    }
}

/// Sets `base_land_height` on land, and `distance_to_land` on ocean.
///
/// **Land:** `base_land_height(...)`, and `distance_to_land = 0`.
///
/// **Ocean:** BFS from every land point (distance 0). When you reach an unvisited ocean
/// neighbour, roll `rng.one_in(SHORTCUT_ONE_IN)`:
/// - normally: distance + 1, `push_back`;
/// - on a shortcut: the *same* distance as the current point, and `push_front`.
///
/// Why `push_front`? A BFS works because the queue holds points in order of distance.
/// A shortcut point has the current distance, so it belongs with the points being
/// processed now, not at the back with the next distance. Putting it at the front keeps
/// the queue in order.
///
/// Ocean that no land can reach gets `UNREACHED`.
///
/// Get the random stream with `generator.rng(region, Task::AnnotateBaseLandHeight)`, and
/// keep the visiting order deterministic: the same rolls must land on the same points every
/// run. Iterating `region.iter()` and a `VecDeque` is deterministic. Iterating a `HashMap`
/// or `HashSet` is *not* (Rust randomises its order between runs).
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    let mut rng = generator.rng(region, Task::AnnotateBaseLandHeight);
    let mut distances: HashMap<(i32, i32), u8> = HashMap::new();
    let mut queue: VecDeque<(i32, i32)> = VecDeque::new();
    let coords: Vec<(i32, i32)> = region.iter().map(|(gx, gz, _)| (gx, gz)).collect();

    for (gx, gz) in &coords {
        let is_land = region.at(*gx, *gz).is_some_and(|p| p.is_land());
        if is_land {
            let d_ocean = region
                .at(*gx, *gz)
                .map(|p| p.distance_to_ocean)
                .unwrap_or(UNREACHED);
            let d_edge = region.at(*gx, *gz).map(|p| p.distance_to_edge).unwrap_or(0);
            let h = base_land_height(d_ocean, d_edge);

            if let Some(point) = region.at_mut(*gx, *gz) {
                point.base_land_height = h;
                point.distance_to_land = 0;
            }

            distances.insert((*gx, *gz), 0);
            queue.push_back((*gx, *gz));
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
        for (dx, dz) in dirs {
            let nx = gx + dx;
            let nz = gz + dz;

            if !region.contains(nx, nz) || distances.contains_key(&(nx, nz)) {
                continue;
            }
            let is_ocean = region.at(nx, nz).is_some_and(|p| !p.is_land());
            if !is_ocean {
                continue;
            }
            let shortcut = rng.one_in(SHORTCUT_ONE_IN);
            let next_dist = if shortcut {
                current_dist
            } else {
                current_dist.saturating_add(1)
            };
            distances.insert((nx, nz), next_dist);
            if shortcut {
                queue.push_front((nx, nz));
            } else {
                queue.push_back((nx, nz));
            }
        }
    }
    for (gx, gz) in coords {
        let is_ocean = region.at(gx, gz).is_some_and(|p| !p.is_land());
        if is_ocean {
            let dist = *distances.get(&(gx, gz)).unwrap_or(&UNREACHED);
            if let Some(point) = region.at_mut(gx, gz) {
                point.distance_to_land = dist;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_is_tfc_distance_to_ocean_away_from_edges() {
        assert_eq!(base_land_height(1, 30), 0, "coastal land is 0");
        assert_eq!(base_land_height(5, 30), 4);
        assert_eq!(
            base_land_height(11, 10),
            10,
            "equal to edge distance: no blend"
        );
    }

    #[test]
    fn height_blends_towards_edge_distance() {
        // TFC: height 20, edge 5 -> 0.3 * 20 + 0.7 * 5 = 9.5 -> 9
        assert_eq!(base_land_height(21, 5), 9);
        // height 12, edge 2 -> 3.6 + 1.4 = 5.0 -> 5 in f32 (f64 gives 4.999... -> 4)
        assert_eq!(base_land_height(13, 2), 5);
        assert_eq!(base_land_height(40, 1), 12);
    }

    #[test]
    fn height_with_no_ocean_uses_edge_distance() {
        assert_eq!(base_land_height(UNREACHED, 17), 17);
    }

    fn snapshots() -> (RegionGenerator, Vec<Region>) {
        let generator = RegionGenerator::new(48);
        let regions = (0..4)
            .map(|i| {
                generator.snapshot(
                    generator.sample_cell(i * 170 - 300, i * 120),
                    Task::AnnotateBaseLandHeight,
                )
            })
            .collect();
        (generator, regions)
    }

    #[test]
    fn land_gets_base_height_and_ocean_gets_zero() {
        let (_, regions) = snapshots();
        for region in regions {
            for (gx, gz, p) in region.iter() {
                if p.is_land() {
                    assert_eq!(
                        p.base_land_height,
                        base_land_height(p.distance_to_ocean, p.distance_to_edge),
                        "({gx}, {gz})"
                    );
                    assert_eq!(p.distance_to_land, 0);
                } else {
                    assert_eq!(p.base_land_height, 0);
                }
            }
        }
    }

    /// True chessboard distance to the nearest land point in the region.
    fn brute_force(region: &Region, gx: i32, gz: i32) -> u8 {
        for r in 0i32..250 {
            for dz in -r..=r {
                for dx in -r..=r {
                    if (dx.abs() == r || dz.abs() == r)
                        && region.at(gx + dx, gz + dz).is_some_and(|q| q.is_land())
                    {
                        return r as u8;
                    }
                }
            }
        }
        UNREACHED
    }

    #[test]
    fn shortcuts_only_ever_make_distances_shorter() {
        let (_, regions) = snapshots();
        let (mut ours, mut exact) = (0u64, 0u64);
        for region in regions {
            for (gx, gz, p) in region.iter().filter(|(_, _, p)| !p.is_land()).step_by(5) {
                let true_distance = brute_force(&region, gx, gz);
                if true_distance == UNREACHED {
                    assert_eq!(p.distance_to_land, UNREACHED);
                    continue;
                }
                assert!(
                    p.distance_to_land <= true_distance,
                    "({gx}, {gz}): {} > {true_distance}",
                    p.distance_to_land
                );
                ours += p.distance_to_land as u64;
                exact += true_distance as u64;
            }
        }
        assert!(ours < exact, "no shortcuts were taken");
        assert!(
            ours as f64 > exact as f64 * 0.5,
            "far too many shortcuts ({ours} vs {exact})"
        );
    }

    #[test]
    fn ocean_neighbours_differ_by_at_most_one() {
        // Still true with shortcuts, as long as the queue stays in distance order.
        let (_, regions) = snapshots();
        for region in regions {
            for (gx, gz, p) in region.iter() {
                for (dx, dz) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
                    if let Some(q) = region.at(gx + dx, gz + dz)
                        && p.distance_to_land != UNREACHED
                        && q.distance_to_land != UNREACHED
                    {
                        assert!(
                            p.distance_to_land.abs_diff(q.distance_to_land) <= 1,
                            "({gx}, {gz})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn same_region_same_result() {
        let generator = RegionGenerator::new(48);
        let cell = generator.sample_cell(500, -200);
        let a = generator.snapshot(cell, Task::AnnotateBaseLandHeight);
        let b = generator.snapshot(cell, Task::AnnotateBaseLandHeight);
        let pairs = a.iter().zip(b.iter());
        for ((x, z, p), (_, _, q)) in pairs {
            assert_eq!(
                p.distance_to_land, q.distance_to_land,
                "({x}, {z}) differs between runs"
            );
        }
    }
}
