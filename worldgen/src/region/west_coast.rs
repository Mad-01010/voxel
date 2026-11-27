//! Task 10: how far the prevailing wind has travelled over land ("continentality").
//!
//! Westerly winds pick up moisture over the ocean and lose it crossing land, so western
//! coasts are mild and evenly wet and continental interiors swing between wet and dry
//! seasons. TFC models that with a single number per point, built in two steps:
//!
//! 1. **Sweep west to east**, one column at a time, each column reading the one to its west.
//!    Over land the value climbs by about 1 per step; over ocean it falls by 2 per step.
//!    A plate's western edge starts land at 25 plus how far inland it is.
//! 2. **Fill the ocean** that the sweep left at 0, outwards from land, nudging values towards 40.
//!
//! Unlike the BFS tasks, step 1 has a fixed order. Each column depends on the one before it,
//! so you have to go column by column, west (low x) to east (high x).
//!
//! From TFC's `AnnotateDistanceToWestCoast`.

use std::collections::{HashSet, VecDeque};

use super::ocean_distance::UNREACHED;
use super::{Region, RegionGenerator, units};

/// Which rows of the previous column to average, as `(start, end)` offsets in z (inclusive),
/// for a point at grid row `gz`. Shifting the window north or south makes contours lean,
/// like wind blowing slightly off due east, and the lean changes with latitude.
///
/// TFC, ported exactly (do it in `f32`, as TFC does):
/// ```text
/// frequency = GRID_WIDTH_IN_BLOCKS / (2 * TEMPERATURE_SCALE_IN_BLOCKS)
/// f = |4 * frequency * gz - 4 * floor(frequency * gz + 0.75)| - 1
/// start = -2 + (1 if f > 0.1 else 0)
/// end   =  2 - (1 if f < -0.1 else 0)
/// ```
/// So the window is `-1..=2` (leans south), `-2..=1` (leans north), or `-2..=2` (straight),
/// depending on which latitude band `gz` falls in.
pub fn wind_window(gz: i32) -> (i32, i32) {
    let frequency =
        units::GRID_WIDTH_IN_BLOCKS as f32 / (2.0 * units::TEMPERATURE_SCALE_IN_BLOCKS as f32);
    let gz_f = gz as f32;
    let f = (4.0 * frequency * gz_f - 4.0 * (frequency * gz_f + 0.75).floor()).abs() - 1.0;
    let start = -2 + (if f > 0.1 { 1 } else { 0 });
    let end = 2 - (if f < -0.1 { 1 } else { 0 });
    (start, end)
}

/// Step 1: the west-to-east sweep. Sets `distance_to_west_coast` on every point.
///
/// Go through the region's box column by column, `gx` from `min().0` to `max().0`, and
/// within each column every `gz`. For each point in the cell:
///
/// - **First column of the box** (`gx == min().0`): 0.
/// - **West neighbour `(gx - 1, gz)` isn't in the cell**: this point is on the plate's western
///   edge. Land gets `25 + TFC's distance to ocean` (ours minus 1; use 25 if it's `UNREACHED`).
///   Ocean gets 0.
/// - **Otherwise**, with `west` = the west neighbour's value:
///   - ocean: `west - 2`, but never below 0;
///   - land: average the values at `(gx - 1, gz + dz)` for `dz` in `wind_window(gz)`, using
///     `west` for any of those that isn't in the cell. Round the average **up**, then add 1.
///
/// Rounding up an integer average without floats: `(sum + count - 1) / count`.
/// Use saturating arithmetic: on a big continent the value can climb past 255.
/// (TFC stores it in a signed `byte`, so there it wraps around to negative past 127!)
pub fn sweep(region: &mut Region) {
    let (min_gx, min_gz) = region.min();
    let (max_gx, max_gz) = region.max();

    for gx in min_gx..=max_gx {
        for gz in min_gz..=max_gz {
            if !region.contains(gx, gz) {
                continue;
            }

            let val = if gx == min_gx {
                0
            } else if region.at(gx - 1, gz).is_none() {
                let is_land = region.at(gx, gz).is_some_and(|p| p.is_land());
                if is_land {
                    let d_ocean = region
                        .at(gx, gz)
                        .map(|p| p.distance_to_ocean)
                        .unwrap_or(UNREACHED);
                    let tfc_dist = if d_ocean == UNREACHED {
                        0
                    } else {
                        d_ocean.saturating_sub(1)
                    };
                    25u8.saturating_add(tfc_dist)
                } else {
                    0
                }
            } else {
                let west = region
                    .at(gx - 1, gz)
                    .map(|p| p.distance_to_west_coast)
                    .unwrap_or(0);
                let is_land = region.at(gx, gz).is_some_and(|p| p.is_land());

                if !is_land {
                    west.saturating_sub(2)
                } else {
                    let (start, end) = wind_window(gz);
                    let mut sum: u32 = 0;
                    let mut count: u32 = 0;
                    for dz in start..=end {
                        let sample = if region.contains(gx - 1, gz + dz) {
                            region
                                .at(gx - 1, gz + dz)
                                .map(|p| p.distance_to_west_coast as u32)
                                .unwrap_or(west as u32)
                        } else {
                            west as u32
                        };
                        sum += sample;
                        count += 1;
                    }
                    let avg_up = sum.div_ceil(count);
                    (avg_up as u8).saturating_add(1)
                }
            };

            if let Some(point) = region.at_mut(gx, gz) {
                point.distance_to_west_coast = val;
            }
        }
    }
}
/// Step 2: give ocean points still at 0 a value, spreading out from land.
///
/// BFS. Every land point is a source, keeping its value. When you step from a point with
/// value `v` into an *ocean point whose value is 0* (and that you haven't visited), give it
/// `v - 1` if `v > 40`, otherwise `v + 1`, and queue it. Don't step into anything else:
/// ocean that already has a value from the sweep stays as it is and blocks the fill.
///
/// The effect: open ocean drifts towards 40, a middling value, the further it is from land.
pub fn fill_ocean(region: &mut Region) {
    let mut visited: HashSet<(i32, i32)> = HashSet::new();
    let mut queue: VecDeque<(i32, i32)> = VecDeque::new();

    let coords: Vec<(i32, i32)> = region.iter().map(|(gx, gz, _)| (gx, gz)).collect();

    for (gx, gz) in &coords {
        if region.at(*gx, *gz).is_some_and(|p| p.is_land()) {
            visited.insert((*gx, *gz));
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
        let v = region
            .at(gx, gz)
            .map(|p| p.distance_to_west_coast)
            .unwrap_or(0);

        for (dx, dz) in dirs {
            let nx = gx + dx;
            let nz = gz + dz;

            if !region.contains(nx, nz) || visited.contains(&(nx, nz)) {
                continue;
            }

            let is_zero_ocean = region
                .at(nx, nz)
                .is_some_and(|p| !p.is_land() && p.distance_to_west_coast == 0);

            if !is_zero_ocean {
                continue;
            }

            let next_val = if v > 40 {
                v.saturating_sub(1)
            } else {
                v.saturating_add(1)
            };

            if let Some(point) = region.at_mut(nx, nz) {
                point.distance_to_west_coast = next_val;
            }

            visited.insert((nx, nz));
            queue.push_back((nx, nz));
        }
    }
}
/// The task: [`sweep`], then [`fill_ocean`].
pub fn apply(_generator: &RegionGenerator, region: &mut Region) {
    sweep(region);
    fill_ocean(region);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cellular::Cell;
    use crate::region::{Ocean, Task, Terrain};

    #[test]
    fn wind_window_bands() {
        assert_eq!(wind_window(0), (-2, 1), "leans north");
        assert_eq!(wind_window(-50), (-2, 1), "leans north");
        assert_eq!(wind_window(156), (-1, 2), "leans south");
        assert_eq!(wind_window(-200), (-1, 2), "leans south");
        assert_eq!(wind_window(234), (-2, 2), "straight, between bands");
        // The pattern repeats every 2 * TEMPERATURE_SCALE blocks = 312.5 grid points.
        assert_eq!(wind_window(156 + 625), (-1, 2));
    }

    /// A region right after the previous task, then our sweep on top.
    fn swept(seed: u32, gx: i32, gz: i32) -> Region {
        let generator = RegionGenerator::new(seed);
        let mut region =
            generator.snapshot(generator.sample_cell(gx, gz), Task::AnnotateBaseLandHeight);
        sweep(&mut region);
        region
    }

    /// Recomputes one point's sweep value from its (already final) west column.
    fn expected_sweep(region: &Region, gx: i32, gz: i32) -> u8 {
        let p = region.at(gx, gz).unwrap();
        if gx == region.min().0 {
            return 0;
        }
        let Some(west) = region.at(gx - 1, gz) else {
            return if !p.is_land() {
                0
            } else if p.distance_to_ocean == UNREACHED {
                25
            } else {
                (25 + p.distance_to_ocean as u32 - 1).min(255) as u8
            };
        };
        let w = west.distance_to_west_coast;
        if !p.is_land() {
            return w.saturating_sub(2);
        }
        let (start, end) = wind_window(gz);
        let sum: u32 = (start..=end)
            .map(|dz| {
                region
                    .at(gx - 1, gz + dz)
                    .map_or(w, |q| q.distance_to_west_coast) as u32
            })
            .sum();
        let count = (end - start + 1) as u32;
        (sum.div_ceil(count) + 1).min(255) as u8
    }

    #[test]
    fn sweep_follows_the_recurrence() {
        for (seed, gx, gz) in [(3, 0, 0), (3, 400, -100), (19, -300, 250)] {
            let region = swept(seed, gx, gz);
            for (x, z, p) in region.iter() {
                assert_eq!(
                    p.distance_to_west_coast,
                    expected_sweep(&region, x, z),
                    "({x}, {z})"
                );
            }
        }
    }

    #[test]
    fn land_values_climb_eastwards() {
        let region = swept(3, 0, 0);
        let (mut west_half, mut east_half, mut nw, mut ne) = (0u64, 0u64, 0u64, 0u64);
        let mid = (region.min().0 + region.max().0) / 2;
        for (x, _, p) in region.iter().filter(|(_, _, p)| p.is_land()) {
            if x < mid {
                west_half += p.distance_to_west_coast as u64;
                nw += 1;
            } else {
                east_half += p.distance_to_west_coast as u64;
                ne += 1;
            }
        }
        if nw > 0 && ne > 0 {
            assert!(
                east_half / ne > west_half / nw,
                "land should be more continental to the east"
            );
        }
    }

    fn strip(width: i32, height: i32) -> Region {
        let cell = Cell {
            centre: (0.0, 0.0),
            neighbour_centre: (1.0, 0.0),
            grid: (0, 0),
            f1: 0.0,
            f2: 1.0,
            hash: 0,
        };
        let mut region = Region::new(cell);
        for gz in 0..height {
            for gx in 0..width {
                let p = region.insert(gx, gz);
                p.terrain = if gx < 3 {
                    Terrain::Land
                } else {
                    Terrain::Ocean(Ocean::AbyssalPlain)
                };
            }
        }
        region
    }

    #[test]
    fn fill_climbs_towards_forty_from_low_land() {
        let mut region = strip(10, 10);
        for gz in 0..10 {
            for gx in 0..3 {
                region.at_mut(gx, gz).unwrap().distance_to_west_coast = 10;
            }
        }
        fill_ocean(&mut region);
        assert_eq!(region.at(3, 5).unwrap().distance_to_west_coast, 11);
        assert_eq!(region.at(6, 5).unwrap().distance_to_west_coast, 14);
        assert_eq!(
            region.at(1, 5).unwrap().distance_to_west_coast,
            10,
            "land keeps its value"
        );
    }

    #[test]
    fn fill_falls_towards_forty_from_high_land() {
        let mut region = strip(10, 10);
        for gz in 0..10 {
            for gx in 0..3 {
                region.at_mut(gx, gz).unwrap().distance_to_west_coast = 45;
            }
        }
        fill_ocean(&mut region);
        assert_eq!(region.at(3, 0).unwrap().distance_to_west_coast, 44);
        // x = 3..=9 goes 44, 43, 42, 41, 40, 41, 40: it settles around 40.
        assert_eq!(region.at(7, 9).unwrap().distance_to_west_coast, 40);
        assert_eq!(region.at(8, 9).unwrap().distance_to_west_coast, 41);
        assert_eq!(region.at(9, 9).unwrap().distance_to_west_coast, 40);
    }

    #[test]
    fn fill_leaves_swept_ocean_alone_and_is_blocked_by_it() {
        let mut region = strip(10, 10);
        for gz in 0..10 {
            region.at_mut(5, gz).unwrap().distance_to_west_coast = 7; // a full-height wall
        }
        for gz in 0..10 {
            for gx in 0..3 {
                region.at_mut(gx, gz).unwrap().distance_to_west_coast = 20;
            }
        }
        fill_ocean(&mut region);
        assert_eq!(region.at(4, 3).unwrap().distance_to_west_coast, 22);
        assert_eq!(
            region.at(5, 3).unwrap().distance_to_west_coast,
            7,
            "swept ocean is kept"
        );
        assert_eq!(
            region.at(8, 3).unwrap().distance_to_west_coast,
            0,
            "nothing reaches past the wall"
        );
    }
}
