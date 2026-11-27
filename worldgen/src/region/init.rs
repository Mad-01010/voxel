//! Task 1: rasterise the region's Voronoi cell onto the grid.

use super::{Region, RegionGenerator};

/// Fills `region` with a default `Point` at every grid position whose cell is
/// `region.cell()`, then shrinks the box to fit those points.
///
/// `region` arrives from [`Region::new`]: a box of radius `REGION_RADIUS_IN_GRID`
/// around the cell centre, with every entry `None`.
///
/// Steps:
/// 1. Loop over every grid position in the box (`region.min()..=region.max()`).
/// 2. Ask `generator.sample_cell(gx, gz)` which cell it belongs to. If that's this
///    region's cell, `region.insert(gx, gz)` it.
///    How do you tell two `Cell`s are "the same cell"? Comparing the whole struct
///    won't work (f1/f2 differ at every position). Pick a field that identifies the cell.
/// 3. Track the min and max x and z of the points you inserted.
/// 4. `region.resize(min, max)` to drop the empty margin.
///
/// Worth thinking about: this is ~41,000 cell lookups per region. Fine for now, but
/// where could you skip work if it ever shows up in a profile?
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    let ((start_x, start_z), (end_x, end_z)) = (region.min(), region.max());
    let target_grid = region.cell().grid;

    let mut min_x = i32::MAX;
    let mut max_x = i32::MIN;
    let mut min_z = i32::MAX;
    let mut max_z = i32::MIN;
    let mut inserted_any = false;

    for gx in start_x..=end_x {
        for gz in start_z..=end_z {
            if generator.sample_cell(gx, gz).grid == target_grid {
                region.insert(gx, gz);
                min_x = min_x.min(gx);
                max_x = max_x.max(gx);
                min_z = min_z.min(gz);
                max_z = max_z.max(gz);
                inserted_any = true;
            }
        }
    }
    if inserted_any {
        region.resize((min_x, min_z), (max_x, max_z));
    }
}

#[cfg(test)]
mod tests {
    use crate::region::{Region, RegionGenerator, units};

    fn build(seed: u32, gx: i32, gz: i32) -> (RegionGenerator, Region) {
        let generator = RegionGenerator::new(seed);
        let mut region = Region::new(generator.sample_cell(gx, gz));
        super::apply(&generator, &mut region);
        (generator, region)
    }

    #[test]
    fn every_point_belongs_to_the_cell() {
        let (generator, region) = build(3, 10, 10);
        assert!(!region.is_empty());
        for (gx, gz, _) in region.iter() {
            assert_eq!(generator.sample_cell(gx, gz).grid, region.cell().grid);
        }
    }

    #[test]
    fn no_point_of_the_cell_is_missing() {
        // Check a box twice the starting radius, so we'd notice a cell that overflowed it.
        let (generator, region) = build(3, 10, 10);
        let (cx, cz) = (region.cell().centre.0 as i32, region.cell().centre.1 as i32);
        let r = 2 * units::REGION_RADIUS_IN_GRID;
        for gz in (cz - r..=cz + r).step_by(3) {
            for gx in (cx - r..=cx + r).step_by(3) {
                if generator.sample_cell(gx, gz).grid == region.cell().grid {
                    assert!(
                        region.at(gx, gz).is_some(),
                        "({gx}, {gz}) is in the cell but not the region"
                    );
                }
            }
        }
    }

    #[test]
    fn box_is_shrunk_to_fit() {
        let (_, region) = build(8, -500, 300);
        let ((min_x, min_z), (max_x, max_z)) = (region.min(), region.max());
        assert!(
            region.iter().any(|(x, _, _)| x == min_x),
            "no point on the min-x edge"
        );
        assert!(
            region.iter().any(|(x, _, _)| x == max_x),
            "no point on the max-x edge"
        );
        assert!(
            region.iter().any(|(_, z, _)| z == min_z),
            "no point on the min-z edge"
        );
        assert!(
            region.iter().any(|(_, z, _)| z == max_z),
            "no point on the max-z edge"
        );
    }

    #[test]
    fn cell_never_reaches_the_starting_box_edge() {
        // If this fails, REGION_RADIUS_IN_GRID is too small for the jitter in use.
        for seed in 0..10 {
            let (_, region) = build(seed, seed as i32 * 211, seed as i32 * -97);
            let (cx, cz) = (
                region.cell().centre.0.round() as i32,
                region.cell().centre.1.round() as i32,
            );
            let r = units::REGION_RADIUS_IN_GRID;
            let ((min_x, min_z), (max_x, max_z)) = (region.min(), region.max());
            assert!(min_x > cx - r && min_z > cz - r && max_x < cx + r && max_z < cz + r);
        }
    }
}
