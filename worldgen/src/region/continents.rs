//! Task 4: decide land and ocean, and what kind of ocean floor.
//!
//! A single number, the "continent value", decides land vs. ocean. It combines:
//! - the cell shape: high near a plate's middle, lower towards its edges,
//! - smooth noise, so coastlines wander instead of tracing the plate outline,
//! - rift seas: a dip along edges where plates pull apart.
//!
//! Above 4.4 is land. Below that, the value and the plate boundary decide the ocean floor.
//!
//! Constants are TFC's (`AddContinentsAndSetOceanDepths`, `RegionGenerator`).

use crate::cellular::Cell;
use crate::noise::Noise2D;

use super::{Ocean, Point, Region, RegionGenerator, Terrain};

/// How "central" a position is within its plate: 1 at the feature point, falling
/// towards the edges.
///
/// TFC's formula is `1 - f1 / (0.37 + f2)`, but TFC's `f1` and `f2` are *squared*
/// distances and ours aren't. Square them first so TFC's 0.37 still fits.
///
/// Worth checking on paper: what does this give exactly on a border, where `f1 == f2`?
/// Why does a border between two big cells score differently from one between two small ones?
pub fn continent_shape(cell: &Cell) -> f64 {
    let _ = cell;
    1.0 - cell.f1.powi(2) / (0.37 + cell.f2.powi(2))
}

/// Lowers the continent value near edges where plates are pulling apart, so rifts
/// tend to flood into long, narrow seas (think the Red Sea).
///
/// If `divergence > 0` and `distance_to_edge <= 5`, return `(5 - distance_to_edge) * -0.12`.
/// Otherwise 0.
///
/// Careful with the types: `distance_to_edge` is a `u8`, and `5 - 6` doesn't fit in one.
pub fn rift_seas(point: &Point) -> f64 {
    let _ = point;
    if point.divergence > 0.0 && point.distance_to_edge <= 5 {
        (5.0 - point.distance_to_edge as f64) * -0.12
    } else {
        0.0
    }
}

/// The continent value at grid position `(gx, gz)`:
/// `continent_shape(cell) * continent_noise + rift_seas(point)`.
///
/// `generator.sample_cell` gives the cell; `generator.continent_noise().get(x, z)` the noise
/// (bring the [`Noise2D`] trait into scope to call `get`; it's already imported above).
pub fn continent_value(generator: &RegionGenerator, gx: i32, gz: i32, point: &Point) -> f64 {
    continent_shape(&generator.sample_cell(gx, gz))
        * generator.continent_noise().get(gx as f64, gz as f64)
        + rift_seas(point)
}

/// Turns a continent value and the point's boundary data into a `Terrain`.
///
/// The rules are checked **in this order**, and the first match wins:
///
/// | # | Condition                                               | Result                |
/// |---|---------------------------------------------------------|-----------------------|
/// | 1 | `continent > 4.4`                                       | `Land`                |
/// | 2 | `divergence > 0` and `distance_to_edge < 2`             | `Ocean(Ridge)`        |
/// | 3 | `continent > 3.3`                                       | `Ocean(Shelf)`        |
/// | 4 | `continent > 3.0` and `divergence < 0`                  | `Ocean(Trench)`       |
/// | 5 | `distance_to_edge < 2`, unless (`divergence < 0` and `continent > 2.0`) | `Ocean(Ridge)` |
/// | 6 | anything else                                           | `Ocean(AbyssalPlain)` |
///
/// Why the order matters:
/// - Rule 2 before 3: a rift running through a continental shelf shows as a ridge.
/// - Rule 3 before 4: trenches sit just *outside* the shelf, where a colliding plate drops away.
/// - Rule 5's exception: without it, narrow seas between two colliding plates would get a
///   ridge down the middle, which is backwards (ridges form where plates pull apart).
///
/// An `if` / `else if` chain is fine. You could also try `match` with guards.
pub fn classify(continent: f64, divergence: f32, distance_to_edge: u8) -> Terrain {
    match (continent, divergence, distance_to_edge) {
        (continent, _, _) if continent > 4.4 => Terrain::Land,
        (_, divergence, dist_to_edge) if divergence > 0.0 && dist_to_edge < 2 => {
            Terrain::Ocean(Ocean::Ridge)
        }
        (continent, _, _) if continent > 3.3 => Terrain::Ocean(Ocean::Shelf),
        (continent, divergence, _) if continent > 3.0 && divergence < 0.0 => {
            Terrain::Ocean(Ocean::Trench)
        }
        (continent, divergence, dist_to_edge)
            if dist_to_edge < 2 && !(divergence < 0.0 && continent > 2.0) =>
        {
            Terrain::Ocean(Ocean::Ridge)
        }
        _ => Terrain::Ocean(Ocean::AbyssalPlain),
    }
}
/// Sets `terrain` on every point using `continent_value` and `classify`.
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    let positions: Vec<(i32, i32)> = region.iter().map(|(gx, gz, _)| (gx, gz)).collect();

    for (gx, gz) in positions {
        let (continent, divergence, distance_to_edge) = {
            let point = match region.at(gx, gz) {
                Some(p) => p,
                None => continue,
            };
            let continent = continent_value(generator, gx, gz, point);
            (continent, point.divergence, point.distance_to_edge)
        };

        let terrain = classify(continent, divergence, distance_to_edge);

        if let Some(point) = region.at_mut(gx, gz) {
            point.terrain = terrain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(f1: f64, f2: f64) -> Cell {
        Cell {
            centre: (0.0, 0.0),
            neighbour_centre: (1.0, 0.0),
            grid: (0, 0),
            f1,
            f2,
            hash: 0,
        }
    }

    fn point(divergence: f32, distance_to_edge: u8) -> Point {
        Point {
            divergence,
            distance_to_edge,
            ..Point::default()
        }
    }

    #[test]
    fn shape_is_one_at_the_feature_point() {
        assert!((continent_shape(&cell(0.0, 0.8)) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn shape_uses_squared_distances() {
        let expected = 1.0 - 0.36 / (0.37 + 0.36);
        assert!((continent_shape(&cell(0.6, 0.6)) - expected).abs() < 1e-12);
        assert!(continent_shape(&cell(0.2, 0.7)) > continent_shape(&cell(0.5, 0.7)));
    }

    #[test]
    fn rift_seas_cases() {
        assert!((rift_seas(&point(0.5, 1)) - -0.48).abs() < 1e-12);
        assert!((rift_seas(&point(0.5, 4)) - -0.12).abs() < 1e-12);
        assert_eq!(rift_seas(&point(0.5, 5)), 0.0);
        assert_eq!(rift_seas(&point(0.5, 6)), 0.0, "far from the edge");
        assert_eq!(rift_seas(&point(0.5, 40)), 0.0, "deep inside the plate");
        assert_eq!(rift_seas(&point(-0.5, 1)), 0.0, "colliding, not rifting");
        assert_eq!(rift_seas(&point(0.0, 1)), 0.0, "sliding past");
    }

    #[test]
    fn classify_follows_the_table_in_order() {
        use Ocean::*;
        let cases = [
            // (continent, divergence, distance_to_edge) -> expected, and which rule
            ((5.0, -1.0, 1), Terrain::Land), // 1 beats everything
            ((5.0, 1.0, 1), Terrain::Land),  // 1 beats the ridge rule
            ((4.0, 0.5, 1), Terrain::Ocean(Ridge)), // 2 beats 3
            ((4.0, 0.5, 3), Terrain::Ocean(Shelf)), // 3 (too far from edge for 2)
            ((3.5, -0.5, 1), Terrain::Ocean(Shelf)), // 3 beats 4
            ((3.2, -0.5, 5), Terrain::Ocean(Trench)), // 4
            ((3.2, 0.5, 5), Terrain::Ocean(AbyssalPlain)), // not 4 (diverging), not 5 (far)
            ((2.5, -0.5, 1), Terrain::Ocean(AbyssalPlain)), // 5's exception
            ((1.5, -0.5, 1), Terrain::Ocean(Ridge)), // 5 (continent too low for the exception)
            ((1.0, 0.0, 1), Terrain::Ocean(Ridge)), // 5 (sliding past isn't diverging)
            ((1.0, 0.3, 8), Terrain::Ocean(AbyssalPlain)), // 6
            ((4.4, 0.0, 9), Terrain::Ocean(Shelf)), // 4.4 itself is not land
        ];
        for ((c, d, e), expected) in cases {
            assert_eq!(classify(c, d, e), expected, "classify({c}, {d}, {e})");
        }
    }

    fn build(generator: &RegionGenerator, gx: i32, gz: i32) -> Region {
        generator.create_region(generator.sample_cell(gx, gz), &mut |_, _| {})
    }

    #[test]
    fn apply_sets_every_point_consistently() {
        // Check the region straight after this task; later tasks change `terrain` again.
        let generator = RegionGenerator::new(77);
        let region = generator.snapshot(
            generator.sample_cell(0, 0),
            crate::region::Task::AddContinents,
        );
        for (gx, gz, p) in region.iter() {
            assert_ne!(p.terrain, Terrain::Unset, "({gx}, {gz}) left unset");
            let expected = classify(
                continent_value(&generator, gx, gz, p),
                p.divergence,
                p.distance_to_edge,
            );
            assert_eq!(p.terrain, expected, "({gx}, {gz})");
        }
    }
    #[test]
    fn world_has_a_sensible_mix_of_land_and_sea() {
        let generator = RegionGenerator::new(77);
        let (mut land, mut total) = (0, 0);
        let (mut land_depth, mut sea_depth, mut sea) = (0u64, 0u64, 0);
        for i in 0..16 {
            let region = build(&generator, i * 170 - 1300, i * -110 + 800);
            for (_, _, p) in region.iter() {
                total += 1;
                if p.is_land() {
                    land += 1;
                    land_depth += p.distance_to_edge as u64;
                } else {
                    sea += 1;
                    sea_depth += p.distance_to_edge as u64;
                }
            }
        }
        let frac = land as f64 / total as f64;
        assert!((0.1..0.8).contains(&frac), "land fraction {frac:.2}");
        // Land should sit towards plate middles, oceans towards plate edges.
        assert!(land_depth as f64 / land as f64 > sea_depth as f64 / sea as f64);
    }
}
