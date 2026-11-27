//! Casting a ray through a grid of unit cells, to find the first solid one it hits.
//! Pure: it knows nothing about the world, only a closure that says which cells are
//! solid.

/// Where a ray first hit something.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    /// The solid cell that was hit, in world coordinates.
    pub block: [i32; 3],
    /// The face of that cell the ray entered through, as the unit step that points
    /// back out of it toward the ray (so `block + normal` is the empty cell in front
    /// of the face, where a new block would go).
    pub normal: [i32; 3],
    /// How far the ray travelled to reach the face, in blocks.
    pub distance: f32,
}

/// Finds the first solid cell along a ray.
///
/// Walks the ray one cell at a time (the Amanatides and Woo algorithm): each step
/// crosses whichever cell boundary the ray reaches next, so no cell it passes through
/// is skipped, even when it grazes a corner.
///
/// * `origin`: Where the ray starts, in world coordinates.
/// * `dir`: The direction it points. It needn't be a unit vector: it's normalised
///   here, so `distance` and `max_dist` are always in blocks.
/// * `max_dist`: How far to look, in blocks. A hit exactly at this distance still
///   counts.
/// * `is_solid`: Says whether a cell is solid. Called for each cell the ray enters,
///   nearest first, starting with the cell the ray begins in, and not again after the
///   first solid one.
///
/// Returns the first hit, or `None` if nothing solid is within `max_dist`. Also
/// `None` if the direction has no length (or isn't finite), and `None` if the ray
/// starts inside a solid cell, since there's then no face it entered through.
pub fn raycast(
    origin: [f32; 3],
    dir: [f32; 3],
    max_dist: f32,
    mut is_solid: impl FnMut([i32; 3]) -> bool,
) -> Option<RayHit> {
    let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if len == 0.0 || !len.is_finite() {
        return None;
    }
    let dir = dir.map(|d| d / len);

    // The cell the ray is in. `floor`, not a plain cast, which would round
    // negative coordinates toward zero and land in the wrong cell.
    let mut cell: [i32; 3] = origin.map(|o| o.floor() as i32);

    // Starting inside a solid cell: no face was entered, so there's no hit to report.
    if is_solid(cell) {
        return None;
    }

    // Per axis: which way the ray steps, how far along the ray one whole cell takes
    // to cross (infinite if the ray doesn't move on that axis), and how far along
    // the ray the first boundary is.
    let step: [i32; 3] = dir.map(|d| if d >= 0.0 { 1 } else { -1 });
    let t_delta: [f32; 3] = std::array::from_fn(|i| 1.0 / dir[i].abs());
    let mut t_max: [f32; 3] = std::array::from_fn(|i| {
        if dir[i] == 0.0 {
            return f32::INFINITY;
        }
        let boundary = if step[i] > 0 { cell[i] + 1 } else { cell[i] };
        (boundary as f32 - origin[i]) / dir[i]
    });
    loop {
        // The boundary the ray reaches next. On an exact tie the lowest axis wins.
        let axis = (0..3)
            .min_by(|&a, &b| t_max[a].total_cmp(&t_max[b]))
            .unwrap();
        let distance = t_max[axis];
        if distance > max_dist {
            return None;
        }
        cell[axis] += step[axis];
        t_max[axis] += t_delta[axis];

        if is_solid(cell) {
            let mut normal = [0; 3];
            normal[axis] = -step[axis];
            return Some(RayHit {
                block: cell,
                normal,
                distance,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A flat floor: every cell at y <= 0 is solid.
    fn floor(p: [i32; 3]) -> bool {
        p[1] <= 0
    }

    // ---- hits ----

    #[test]
    fn straight_down_hits_the_top_of_the_floor() {
        let hit = raycast([0.5, 5.5, 0.5], [0.0, -1.0, 0.0], 10.0, floor).unwrap();
        assert_eq!(hit.block, [0, 0, 0]);
        assert_eq!(hit.normal, [0, 1, 0]);
        assert_eq!(hit.distance, 4.5); // from y = 5.5 down to the surface at y = 1.0
    }

    #[test]
    fn negative_coordinates_hit_the_right_cell() {
        let hit = raycast([-0.5, 5.5, -0.5], [0.0, -1.0, 0.0], 10.0, floor).unwrap();
        assert_eq!(hit.block, [-1, 0, -1]); // floor() not truncation
    }

    #[test]
    fn sideways_into_a_wall_reports_the_face_it_entered() {
        let hit = raycast([0.5, 0.5, 0.5], [1.0, 0.0, 0.0], 10.0, |p| p[0] >= 3).unwrap();
        assert_eq!(hit.block, [3, 0, 0]);
        assert_eq!(hit.normal, [-1, 0, 0]); // points back toward the ray
        assert_eq!(hit.distance, 2.5);
    }

    #[test]
    fn rays_going_the_negative_way_work_too() {
        let hit = raycast([0.5, 0.5, 0.5], [0.0, 0.0, -1.0], 10.0, |p| p[2] <= -3).unwrap();
        assert_eq!(hit.block, [0, 0, -3]);
        assert_eq!(hit.normal, [0, 0, 1]);
        assert_eq!(hit.distance, 2.5); // from z = 0.5 back to the face at z = -2
    }

    #[test]
    fn block_plus_normal_is_the_empty_cell_in_front_of_the_face() {
        // What placing a block relies on, from several directions.
        let solid = |p: [i32; 3]| p == [3, 3, 3];
        for dir in [
            [1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, -0.2, 0.3],
        ] {
            let origin = [3.5 - 2.0 * dir[0], 3.5 - 2.0 * dir[1], 3.5 - 2.0 * dir[2]];
            let hit = raycast(origin, dir, 10.0, solid).expect("should hit");
            let front: [i32; 3] = std::array::from_fn(|i| hit.block[i] + hit.normal[i]);
            assert!(!solid(front), "{dir:?}");
            assert_eq!(
                hit.normal.iter().map(|n| n.abs()).sum::<i32>(),
                1,
                "{dir:?}"
            );
        }
    }

    #[test]
    fn non_unit_directions_return_same_as_unit() {
        let unit = raycast([-0.5, 5.5, -0.5], [0.0, -1.0, 0.0], 10.0, floor).unwrap();
        let long = raycast([-0.5, 5.5, -0.5], [0.0, -7.0, 0.0], 10.0, floor).unwrap();
        assert_eq!(unit, long, "distance is in blocks either way");
    }

    #[test]
    fn a_diagonal_ray_reaches_a_block_by_the_right_face() {
        let hit = raycast([0.5, 0.5, 0.5], [2.0, 1.0, 0.0], 20.0, |p| p == [4, 2, 0]).unwrap();
        assert_eq!(hit.block, [4, 2, 0]);
        assert_eq!(hit.normal, [-1, 0, 0]); // it crosses x = 4 at y = 2.25, inside cell y = 2
        // The ray reaches x = 4 after 1.75 units of its (un-normalised) direction.
        assert!((hit.distance - 1.75 * 5f32.sqrt()).abs() < 1e-4);
    }

    #[test]
    fn a_ray_through_the_corner_of_two_solid_cells_does_not_leak() {
        // An exact tie at the corner: the lowest axis (x) wins, so it enters [1, 0, 0].
        let solid = |p: [i32; 3]| p == [1, 0, 0] || p == [0, 1, 0];
        let hit = raycast([0.5, 0.5, 0.5], [1.0, 1.0, 0.0], 10.0, solid).unwrap();
        assert_eq!(hit.block, [1, 0, 0]);
        assert_eq!(hit.normal, [-1, 0, 0]);
    }

    // ---- misses ----

    #[test]
    fn a_hit_beyond_max_distance_is_a_miss() {
        assert!(raycast([0.5, 5.5, 0.5], [0.0, -1.0, 0.0], 4.0, floor).is_none());
    }

    #[test]
    fn a_hit_exactly_at_max_distance_still_counts() {
        assert!(raycast([0.5, 5.5, 0.5], [0.0, -1.0, 0.0], 4.5, floor).is_some());
    }

    #[test]
    fn nothing_in_reach_is_a_miss() {
        assert!(raycast([0.5, 5.5, 0.5], [0.0, 1.0, 0.0], 50.0, floor).is_none());
    }

    #[test]
    fn starting_inside_a_solid_cell_is_a_miss() {
        assert!(raycast([0.5, -0.5, 0.5], [0.0, 1.0, 0.0], 10.0, floor).is_none());
    }

    #[test]
    fn zero_direction_returns_none() {
        assert!(raycast([-0.5, 5.5, -0.5], [0.0, 0.0, 0.0], 10.0, floor).is_none());
    }

    #[test]
    fn non_finite_directions_return_none() {
        for dir in [[f32::NAN, -1.0, 0.0], [f32::INFINITY, 0.0, 0.0]] {
            assert!(
                raycast([0.5, 5.5, 0.5], dir, 10.0, floor).is_none(),
                "{dir:?}"
            );
        }
    }

    // ---- what is_solid is asked ----

    #[test]
    fn is_solid_is_asked_about_each_cell_in_order_and_stops_at_the_hit() {
        let mut asked = Vec::new();
        raycast([0.5, 0.5, 0.5], [1.0, 0.0, 0.0], 10.0, |p| {
            asked.push(p);
            p[0] >= 3
        });
        assert_eq!(asked, vec![[0, 0, 0], [1, 0, 0], [2, 0, 0], [3, 0, 0]]);
    }

    #[test]
    fn no_cell_on_a_shallow_diagonal_is_skipped() {
        // Every step moves exactly one cell along exactly one axis.
        let mut asked = Vec::new();
        raycast([0.2, 0.7, 0.4], [3.0, 1.0, -2.0], 12.0, |p| {
            asked.push(p);
            false
        });
        assert!(asked.len() > 10);
        for pair in asked.windows(2) {
            let moved: i32 = (0..3).map(|i| (pair[1][i] - pair[0][i]).abs()).sum();
            assert_eq!(moved, 1, "{:?} -> {:?}", pair[0], pair[1]);
        }
    }
}
