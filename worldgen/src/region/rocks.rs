//! Task 15: what kind of rock each point is made of.
//!
//! The region sim doesn't pick actual rocks (granite, limestone...). It picks a *kind*, and a
//! random seed that a later, block-level step will use to choose concrete rock layers from
//! that kind's list:
//!
//! - `Volcanic`: near islands, hotspots, volcanic ranges and arcs (basalt, andesite...).
//! - `Uplift`: near mountains (metamorphic: gneiss, schist, marble...).
//! - `Land` / `Ocean`: everything else, by terrain (sedimentary on land...).
//!
//! The seed comes from small Voronoi blobs, so rock changes in patches a few grid points
//! across rather than every point.
//!
//! From TFC's `ChooseRocks`. (TFC packs the kind and seed into one `int`; here they're two
//! fields.)

use super::{Region, RegionGenerator, RockType};

/// The rock kind for the point at `(gx, gz)`.
///
/// Start with `Land` if the point is land, else `Ocean`, and a "best distance" of `i32::MAX`.
/// Then look at every point in the 5x5 square around it (`dx` outer, `dz` inner, both
/// `-2..=2`, including the point itself). For each one that's in the cell, with Manhattan
/// distance `d = |dx| + |dz|`, **only if `d` is less than the best distance so far**:
///
/// - if (it's an `island` and `d < 4`) or it has a `hotspot` or it's `volcanic`:
///   kind = `Volcanic`, best distance = `d`;
/// - otherwise, if it's a `mountain` or `coastal_mountain` and `d < 3`:
///   kind = `Uplift`, best distance = `d`.
///
/// So the nearest qualifying point wins, and on a tie the one found first wins. Note that
/// "volcanic" reaches further than "uplift" (the whole square vs. distance 2).
pub fn closest_rock_type(region: &Region, gx: i32, gz: i32) -> RockType {
    let here = region.at(gx, gz).unwrap();
    let mut kind = if here.is_land() {
        RockType::Land
    } else {
        RockType::Ocean
    };
    let mut best = i32::MAX;
    for dx in -2..=2 {
        for dz in -2..=2 {
            let Some(p) = region.at(gx + dx, gz + dz) else {
                continue;
            };
            let d = dx.abs() + dz.abs();
            if d >= best {
                continue;
            }
            if (p.island && d < 4) || p.hotspot.is_some() || p.volcanic {
                kind = RockType::Volcanic;
                best = d;
            } else if (p.mountain || p.coastal_mountain) && d < 3 {
                kind = RockType::Uplift;
                best = d;
            }
        }
    }
    kind
}

/// Sets `rock_type` (from [`closest_rock_type`]) and `rock_seed` (the hash of the cell
/// `generator.rock_blobs()` puts this grid point in) on every point.
///
/// Careful: `closest_rock_type` reads the neighbours, and writing `rock_type` doesn't change
/// anything it reads, so it's fine to compute and write in one pass here. (If it read
/// `rock_type`, you'd need to compute everything first.)
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    let pos: Vec<(i32, i32)> = region.iter().map(|(x, z, _)| (x, z)).collect();
    for (gx, gz) in pos {
        let kind = closest_rock_type(region, gx, gz);
        let seed = generator.rock_blobs().cell(gx as f64, gz as f64).hash;
        let p = region.at_mut(gx, gz).unwrap();
        p.rock_type = kind;
        p.rock_seed = seed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cellular::Cell;
    use crate::region::{HotspotAge, Ocean, Point, Task, Terrain};

    /// Sets up one point of a test region.
    type PointSetup = fn(&mut Point);

    fn region_with(points: &[((i32, i32), PointSetup)]) -> Region {
        let cell = Cell {
            centre: (0.0, 0.0),
            neighbour_centre: (1.0, 0.0),
            grid: (0, 0),
            f1: 0.0,
            f2: 1.0,
            hash: 0,
        };
        let mut region = Region::new(cell);
        for gz in -6..=6 {
            for gx in -6..=6 {
                region.insert(gx, gz).terrain = Terrain::Land;
            }
        }
        for &((x, z), f) in points {
            f(region.at_mut(x, z).unwrap());
        }
        region
    }

    #[test]
    fn plain_land_and_ocean() {
        let region = region_with(&[((3, 3), |p| p.terrain = Terrain::Ocean(Ocean::Shelf))]);
        assert_eq!(closest_rock_type(&region, 0, 0), RockType::Land);
        assert_eq!(closest_rock_type(&region, 3, 3), RockType::Ocean);
    }

    #[test]
    fn volcanic_reaches_the_whole_square() {
        let region = region_with(&[((2, 2), |p| p.volcanic = true)]);
        assert_eq!(
            closest_rock_type(&region, 0, 0),
            RockType::Volcanic,
            "corner, distance 4"
        );
        assert_eq!(
            closest_rock_type(&region, -1, 0),
            RockType::Land,
            "out of range"
        );
        let region = region_with(&[((2, -2), |p| p.hotspot = Some(HotspotAge::Ancient))]);
        assert_eq!(
            closest_rock_type(&region, 0, 0),
            RockType::Volcanic,
            "hotspots count"
        );
    }

    #[test]
    fn islands_only_count_within_three() {
        let region = region_with(&[((2, 2), |p| p.island = true)]);
        assert_eq!(
            closest_rock_type(&region, 0, 0),
            RockType::Land,
            "distance 4 is too far"
        );
        assert_eq!(closest_rock_type(&region, 1, 1), RockType::Volcanic);
    }

    #[test]
    fn uplift_only_counts_within_two() {
        let region = region_with(&[((2, 1), |p| p.mountain = true)]);
        assert_eq!(
            closest_rock_type(&region, 0, 0),
            RockType::Land,
            "distance 3"
        );
        assert_eq!(closest_rock_type(&region, 1, 1), RockType::Uplift);
        let region = region_with(&[((0, 2), |p| p.coastal_mountain = true)]);
        assert_eq!(
            closest_rock_type(&region, 0, 0),
            RockType::Uplift,
            "coastal ranges count"
        );
    }

    #[test]
    fn nearest_influence_wins() {
        // Mountain at distance 1, volcano at distance 2: mountain is nearer.
        let region = region_with(&[
            ((1, 0), |p| p.mountain = true),
            ((0, 2), |p| p.volcanic = true),
        ]);
        assert_eq!(closest_rock_type(&region, 0, 0), RockType::Uplift);
        // Volcano at distance 1 beats mountain at distance 2.
        let region = region_with(&[
            ((2, 0), |p| p.mountain = true),
            ((0, 1), |p| p.volcanic = true),
        ]);
        assert_eq!(closest_rock_type(&region, 0, 0), RockType::Volcanic);
        // On the point itself (distance 0).
        let region = region_with(&[
            ((0, 0), |p| p.mountain = true),
            ((0, 1), |p| p.volcanic = true),
        ]);
        assert_eq!(closest_rock_type(&region, 0, 0), RockType::Uplift);
    }

    #[test]
    fn apply_sets_kind_and_blob_seed() {
        let generator = RegionGenerator::new(1337);
        let region = generator.snapshot(generator.sample_cell(0, 0), Task::ChooseRocks);
        let mut kinds = std::collections::HashSet::new();
        for (gx, gz, p) in region.iter() {
            assert_eq!(
                p.rock_type,
                closest_rock_type(&region, gx, gz),
                "({gx}, {gz})"
            );
            assert_eq!(
                p.rock_seed,
                generator.rock_blobs().cell(gx as f64, gz as f64).hash
            );
            kinds.insert(p.rock_type);
        }
        assert!(
            kinds.len() >= 3,
            "expected a mix of rock kinds, got {kinds:?}"
        );
    }
}
