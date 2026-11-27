//! Task 3: plate velocities, and whether neighbouring plates are pulling apart or colliding.
//!
//! Every plate gets a random but stable velocity from its cell hash. At each grid point,
//! the "other plate" is the second-nearest cell (`Cell::neighbour_centre`). Comparing the
//! two velocities along the line between the plate centres says what the boundary is:
//!
//! - positive divergence: plates moving apart (rifts, mid-ocean ridges)
//! - negative divergence: plates moving together (trenches, collision mountains)
//! - near zero: plates sliding past each other (transform boundaries)
//!
//! Later tasks only read `divergence` near cell edges, but it's set on every point.

use crate::cellular::Cell;

use super::{Region, RegionGenerator};

/// A plate's velocity `(vx, vz)`, each component in `[-1, 1]`, derived from `cell.hash`.
///
/// Must be deterministic (same cell, same velocity) and `vx` and `vz` must be
/// independent of each other, or every plate would drift along the same diagonal.
///
/// Hint: `cell.hash` is already well mixed, so you don't need to hash again. Its 32 bits
/// split into two independent 16-bit halves, and each half maps to `[-1, 1]` the same way
/// `Cell::value` maps the full 32 bits.
///
/// (TFC uses `[0, 1)` per axis. Only differences between velocities matter, so that's
/// the same thing at half the scale.)
pub fn plate_velocity(cell: &Cell) -> (f64, f64) {
    let hash = cell.hash;
    let high: u16 = (hash >> 16) as u16;
    let low = hash as u16;
    let vx = (high as f64 / u16::MAX as f64) * 2.0 - 1.0;
    let vz = (low as f64 / u16::MAX as f64) * 2.0 - 1.0;
    (vx, vz)
}

/// How fast plate B is moving away from plate A, along the line from A's centre to B's.
///
/// Take B's velocity relative to A, `v_b - v_a`, and project it onto the unit vector
/// pointing from `centre_a` to `centre_b` (a dot product). If B is moving away from A
/// along that line the result is positive, if towards A it's negative, and if the
/// relative motion is perpendicular to that line (sliding past), it's ~0.
///
/// Check for yourself: is `divergence(a, b) == divergence(b, a)`? It needs to be.
/// Two regions on either side of a border each compute it from their own side, and
/// they must agree or the boundary would be a ridge on one side and a trench on the other.
///
/// (TFC does a cruder version: it compares the axes separately and adds them, using only
/// which plate is further along each axis. The dot product version handles diagonal
/// boundaries properly.)
pub fn divergence(
    centre_a: (f64, f64),
    velocity_a: (f64, f64),
    centre_b: (f64, f64),
    velocity_b: (f64, f64),
) -> f64 {
    let dx = centre_b.0 - centre_a.0;
    let dz = centre_b.1 - centre_a.1;
    let len = dx.hypot(dz);
    if len == 0.0 {
        return 0.0;
    }
    let ux = dx / len;
    let uz = dz / len;
    let dvx = velocity_b.0 - velocity_a.0;
    let dvz = velocity_b.1 - velocity_a.1;

    dvx * ux + dvz * uz
}

/// Sets `divergence` on every point in the region.
///
/// For each point:
/// 1. `generator.sample_cell(gx, gz)` gives this cell and, in `neighbour_centre`,
///    where the second-nearest plate's feature point is.
/// 2. You need the *neighbour's* `Cell` too, for its hash. `generator.sample_cell_at`
///    at its `neighbour_centre` returns it.
/// 3. Combine `plate_velocity` and `divergence`, then store the result as `f32`.
///
/// Why sample per point instead of computing one value per region? A plate can border
/// several others, and each point needs the plate it's actually nearest to.
/// You'll hit the same borrow problem as in the BFS (reading `region` while writing
/// to it), with the same fix: collect positions first.
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    let positions: Vec<(i32, i32)> = region.iter().map(|(gx, gz, _)| (gx, gz)).collect();

    for (gx, gz) in positions {
        let cell = generator.sample_cell(gx, gz);
        let neighbour_cell =
            generator.sample_cell_at(cell.neighbour_centre.0, cell.neighbour_centre.1);
        let div = divergence(
            cell.centre,
            plate_velocity(&cell),
            neighbour_cell.centre,
            plate_velocity(&neighbour_cell),
        );

        if let Some(point) = region.at_mut(gx, gz) {
            point.divergence = div as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-9;

    #[test]
    fn velocity_is_deterministic_and_in_range() {
        let generator = RegionGenerator::new(4);
        for i in 0..200 {
            let cell = generator.sample_cell(i * 50, i * -70);
            let (vx, vz) = plate_velocity(&cell);
            assert_eq!(plate_velocity(&cell), (vx, vz));
            assert!((-1.0..=1.0).contains(&vx) && (-1.0..=1.0).contains(&vz));
        }
    }

    #[test]
    fn velocity_components_are_independent_and_spread_out() {
        let generator = RegionGenerator::new(4);
        let velocities: Vec<_> = (0..400)
            .map(|i| plate_velocity(&generator.sample_cell(i * 97, i * 31)))
            .collect();
        let n = velocities.len() as f64;
        let mean_x = velocities.iter().map(|v| v.0).sum::<f64>() / n;
        let mean_z = velocities.iter().map(|v| v.1).sum::<f64>() / n;
        assert!(
            mean_x.abs() < 0.15 && mean_z.abs() < 0.15,
            "velocities are biased: ({mean_x}, {mean_z})"
        );
        let same_sign = velocities
            .iter()
            .filter(|v| v.0.signum() == v.1.signum())
            .count() as f64
            / n;
        assert!(
            (0.35..0.65).contains(&same_sign),
            "vx and vz look correlated ({same_sign})"
        );
    }

    #[test]
    fn divergence_basic_cases() {
        let (a, b) = ((0.0, 0.0), (10.0, 0.0));
        // Moving apart along the line between them.
        assert!((divergence(a, (-1.0, 0.0), b, (1.0, 0.0)) - 2.0).abs() < EPS);
        // Moving towards each other.
        assert!((divergence(a, (1.0, 0.0), b, (-1.0, 0.0)) + 2.0).abs() < EPS);
        // Sliding past each other.
        assert!(divergence(a, (0.0, 1.0), b, (0.0, -1.0)).abs() < EPS);
        // Same velocity: no relative motion at all.
        assert!(divergence(a, (0.3, 0.7), b, (0.3, 0.7)).abs() < EPS);
    }

    #[test]
    fn divergence_handles_diagonals_and_ignores_distance() {
        let a = (0.0, 0.0);
        let s = std::f64::consts::FRAC_1_SQRT_2;
        // B is up and to the right, moving straight away from A at speed 1.
        assert!((divergence(a, (0.0, 0.0), (5.0, 5.0), (s, s)) - 1.0).abs() < EPS);
        // Further away, same motion: same answer.
        assert!((divergence(a, (0.0, 0.0), (50.0, 50.0), (s, s)) - 1.0).abs() < EPS);
    }

    #[test]
    fn divergence_is_symmetric() {
        let cases = [
            ((0.0, 0.0), (0.2, -0.5), (7.0, 3.0), (-0.9, 0.1)),
            ((-4.0, 2.0), (1.0, 1.0), (3.0, -8.0), (0.0, -0.3)),
        ];
        for (ca, va, cb, vb) in cases {
            assert!((divergence(ca, va, cb, vb) - divergence(cb, vb, ca, va)).abs() < EPS);
        }
    }

    fn build(generator: &RegionGenerator, gx: i32, gz: i32) -> Region {
        generator.create_region(generator.sample_cell(gx, gz), &mut |_, _| {})
    }

    #[test]
    fn apply_matches_direct_calculation() {
        let generator = RegionGenerator::new(21);
        let region = build(&generator, 0, 0);
        for (gx, gz, p) in region.iter().step_by(5) {
            let cell = generator.sample_cell(gx, gz);
            let other = generator.sample_cell_at(cell.neighbour_centre.0, cell.neighbour_centre.1);
            let expected = divergence(
                cell.centre,
                plate_velocity(&cell),
                other.centre,
                plate_velocity(&other),
            );
            assert!(
                (p.divergence as f64 - expected).abs() < 1e-5,
                "wrong divergence at ({gx}, {gz})"
            );
        }
    }

    #[test]
    fn both_sides_of_a_border_agree() {
        let generator = RegionGenerator::new(21);
        let region = build(&generator, 0, 0);
        let mut checked = 0;
        for (gx, gz, p) in region.iter().filter(|(_, _, p)| p.distance_to_edge == 1) {
            let here = generator.sample_cell(gx, gz);
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (ox, oz) = (gx + dx, gz + dz);
                let there = generator.sample_cell(ox, oz);
                // Only compare when each side sees the other as its neighbour.
                if there.grid == here.grid
                    || there.neighbour_centre != here.centre
                    || here.neighbour_centre != there.centre
                {
                    continue;
                }
                let other_region = build(&generator, ox, oz);
                let q = other_region.at(ox, oz).unwrap();
                assert!(
                    (p.divergence - q.divergence).abs() < 1e-5,
                    "border disagrees at ({gx}, {gz}) / ({ox}, {oz})"
                );
                checked += 1;
                if checked >= 20 {
                    return;
                }
            }
        }
        assert!(checked > 0, "found no border pairs to check");
    }

    #[test]
    fn both_boundary_kinds_occur() {
        let generator = RegionGenerator::new(21);
        let (mut apart, mut together) = (false, false);
        for i in 0..12 {
            let region = build(&generator, i * 150, i * -90);
            for (_, _, p) in region.iter() {
                apart |= p.divergence > 0.2;
                together |= p.divergence < -0.2;
            }
        }
        assert!(
            apart && together,
            "expected both diverging and converging boundaries"
        );
    }
}
