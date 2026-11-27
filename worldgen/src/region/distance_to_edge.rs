//! Task 2: how far each point is from the edge of its cell.

use std::collections::VecDeque;

use super::{Region, RegionGenerator};

/// Sets `distance_to_edge` on every point: the number of 8-neighbour ("chessboard")
/// steps to the nearest grid position that is *not* in this cell. A point with any
/// neighbour outside the cell gets 1, its inward neighbours 2, and so on.
///
/// Positions outside the region's box count as outside the cell.
///
/// This is a multi-source breadth-first search:
/// 1. Seed a `std::collections::VecDeque` with every point that touches the outside
///    (any of its 8 neighbours is `None` in `region.at`). Give those distance 1.
/// 2. Pop a point, look at its 8 neighbours. Any cell point that hasn't been reached
///    yet gets `distance + 1` and goes on the back of the queue.
/// 3. Stop when the queue is empty.
///
/// Things to decide:
/// - How do you mark "not reached yet"? `Point::default()` has `distance_to_edge == 0`,
///   and no real point ends up at 0. That's one option, or keep a separate visited set.
/// - The borrow checker won't let you hold `&mut` to one point while reading its
///   neighbours. Queue grid positions `(i32, i32)`, not references.
/// - Big cells reach distances around 50, so `u8` is plenty. Don't overflow anyway.
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    let _ = generator;
    let mut queue = VecDeque::new();

    for gx in region.min_x..region.min_x + region.size_x {
        for gz in region.min_z..region.min_z + region.size_z {
            if region.at(gx, gz).is_some() {
                let mut touches_outside = false;

                for dx in -1..=1 {
                    for dz in -1..=1 {
                        if dx == 0 && dz == 0 {
                            continue;
                        }
                        if region.at(gx + dx, gz + dz).is_none() {
                            touches_outside = true;
                        }
                    }
                }

                if touches_outside {
                    if let Some(point) = region.at_mut(gx, gz) {
                        point.distance_to_edge = 1;
                    }
                    queue.push_back((gx, gz));
                }
            }
        }
    }

    while let Some((gx, gz)) = queue.pop_front() {
        let current_dist = match region.at(gx, gz) {
            Some(point) => point.distance_to_edge,
            None => continue,
        };
        for dx in -1..=1 {
            for dz in -1..=1 {
                if dx == 0 && dz == 0 {
                    continue;
                }

                let nx = gx + dx;
                let nz = gz + dz;

                let unvisited = match region.at(nx, nz) {
                    Some(neighbour) => neighbour.distance_to_edge == 0,
                    None => false,
                };
                if unvisited {
                    if let Some(neighbour_mut) = region.at_mut(nx, nz) {
                        neighbour_mut.distance_to_edge = current_dist.saturating_add(1)
                    }
                    queue.push_back((nx, nz));
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use crate::region::{Region, RegionGenerator, Task};

    fn build(seed: u32, gx: i32, gz: i32) -> Region {
        let generator = RegionGenerator::new(seed);
        let mut region = Region::new(generator.sample_cell(gx, gz));
        Task::Init.apply(&generator, &mut region);
        super::apply(&generator, &mut region);
        region
    }

    /// Slow but obviously correct: grow a square ring until it hits a non-cell position.
    fn brute_force(region: &Region, gx: i32, gz: i32) -> u8 {
        for r in 1i32.. {
            for dz in -r..=r {
                for dx in -r..=r {
                    if (dx.abs() == r || dz.abs() == r) && region.at(gx + dx, gz + dz).is_none() {
                        return r as u8;
                    }
                }
            }
        }
        unreachable!()
    }

    #[test]
    fn every_point_is_reached() {
        let region = build(5, 0, 0);
        for (gx, gz, p) in region.iter() {
            assert!(p.distance_to_edge >= 1, "({gx}, {gz}) was never reached");
        }
    }

    #[test]
    fn matches_brute_force() {
        let region = build(5, 0, 0);
        for (gx, gz, p) in region.iter().step_by(7) {
            assert_eq!(
                p.distance_to_edge,
                brute_force(&region, gx, gz),
                "wrong distance at ({gx}, {gz})"
            );
        }
    }

    #[test]
    fn neighbours_differ_by_at_most_one() {
        let region = build(11, 400, -250);
        for (gx, gz, p) in region.iter() {
            for (dx, dz) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
                if let Some(q) = region.at(gx + dx, gz + dz) {
                    assert!(p.distance_to_edge.abs_diff(q.distance_to_edge) <= 1);
                }
            }
        }
    }

    #[test]
    fn middle_of_a_cell_is_far_from_the_edge() {
        let region = build(5, 0, 0);
        let max = region
            .iter()
            .map(|(_, _, p)| p.distance_to_edge)
            .max()
            .unwrap();
        assert!(max >= 15, "deepest point is only {max} from the edge");
    }
}
