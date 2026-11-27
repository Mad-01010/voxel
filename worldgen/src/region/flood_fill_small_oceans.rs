//! Task 5: fill in small enclosed bits of ocean.
//!
//! The continent noise leaves specks of ocean inside continents. At 128 blocks per grid
//! point they'd be odd little salt lakes, so small fully enclosed ones become land.
//!
//! Two passes, both "find connected groups, and fill the small enclosed ones":
//! 1. **Small oceans:** groups of ocean points (anything not land) surrounded by land.
//! 2. **Shelf depressions:** groups of non-shelf points surrounded by continental shelf.
//!    A deep hole in the middle of a shallow shelf would be a strange pit in the seabed,
//!    so it's raised too (TFC raises it to land).
//!
//! A group that reaches the edge of the region is never filled. Its real size depends on
//! the neighbouring region, which we can't look at, so leaving it alone is the only answer
//! both regions are guaranteed to agree on.
//!
//! From TFC's `FloodFillSmallOceans`.

use std::collections::{HashSet, VecDeque};

use super::{Ocean, Point, Region, RegionGenerator, Terrain};

/// Groups smaller than this (in grid points) can be filled. 180 points is about 3 km².
pub const SMALL_OCEAN_FILL_THRESHOLD: usize = 180;

/// One connected group of points found by [`flood_fill`].
#[derive(Debug, Default)]
pub struct Component {
    /// Every grid position in the group, including the start.
    pub points: Vec<(i32, i32)>,
    /// True if any point in the group has a neighbour outside this region's cell.
    pub touches_edge: bool,
}

/// Finds every point connected to `start` (8-neighbour) for which `passable` returns true.
///
/// - `start` is assumed passable and not yet explored.
/// - Every point added to the group is also added to `explored`, so the caller's outer loop
///   can skip points that already belong to a group it has handled.
/// - `touches_edge` is set if any neighbour of any point in the group is `None` in `region.at`
///   (outside the cell, or outside the box).
///
/// This is your BFS again, but instead of distances you collect positions, and "can I step
/// here?" is decided by the caller. `passable` is a closure: `impl Fn(&Point) -> bool` means
/// "any function or closure that takes a `&Point` and returns `bool`", so the call sites can
/// look like `flood_fill(region, start, &mut explored, |p| !p.is_land())`.
pub fn flood_fill(
    region: &Region,
    start: (i32, i32),
    explored: &mut HashSet<(i32, i32)>,
    passable: impl Fn(&Point) -> bool,
) -> Component {
    let mut component = Component::default();
    let mut queue = VecDeque::<(i32, i32)>::new();

    explored.insert(start);
    component.points.push(start);
    queue.push_back(start);

    while let Some((x, z)) = queue.pop_front() {
        for dx in -1..=1 {
            for dz in -1..=1 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                let (nx, nz) = (x + dx, z + dz);
                match region.at(nx, nz) {
                    None => component.touches_edge = true,
                    Some(pt) => {
                        if !explored.contains(&(nx, nz)) && passable(pt) {
                            explored.insert((nx, nz));
                            component.points.push((nx, nz));
                            queue.push_back((nx, nz));
                        }
                    }
                }
            }
        }
    }
    Component {
        points: component.points,
        touches_edge: component.touches_edge,
    }
}

/// Runs both passes.
///
/// For each pass:
/// 1. Collect the grid positions of the points the pass starts from. Pass 1 starts from any
///    ocean point; pass 2 from any ocean point that isn't `Shelf`.
/// 2. For each start that isn't in `explored` yet, `flood_fill` from it.
/// 3. If the group is small (`< SMALL_OCEAN_FILL_THRESHOLD`) and doesn't touch the edge,
///    set every point in it to `Terrain::Land`.
///
/// Use a fresh `explored` set for each pass.
///
/// Pass 2's `passable` is "not a shelf", **not** "ocean and not a shelf": land counts as
/// passable too. Think about why. (Hint: a deep pocket that's next to land isn't really
/// "surrounded by shelf", and letting the fill run into the land, which is almost always
/// big, makes the group too large to fill.)
pub fn apply(_generator: &RegionGenerator, region: &mut Region) {
    let positions: Vec<(i32, i32)> = region
        .iter()
        .filter(|f| !f.2.is_land())
        .map(|(gx, gz, _)| (gx, gz))
        .collect();
    let mut explored = HashSet::new();
    for pos in positions {
        if explored.contains(&pos) {
            continue;
        }
        let component = flood_fill(region, pos, &mut explored, |p| !p.is_land());
        if !component.touches_edge && component.points.len() < SMALL_OCEAN_FILL_THRESHOLD {
            component.points.iter().for_each(|&(gx, gz)| {
                if let Some(p) = region.at_mut(gx, gz) {
                    p.terrain = Terrain::Land;
                }
            });
        }
    }
    let shelf_positions: Vec<(i32, i32)> = region
        .iter()
        .filter(|(_, _, point)| !point.is_land() && point.terrain != Terrain::Ocean(Ocean::Shelf))
        .map(|(gx, gz, _)| (gx, gz))
        .collect();
    let mut explored_pass_2 = HashSet::new();

    for pos in shelf_positions {
        if explored_pass_2.contains(&pos) {
            continue;
        }
        let component = flood_fill(region, pos, &mut explored_pass_2, |p| {
            p.terrain != Terrain::Ocean(Ocean::Shelf)
        });
        if !component.touches_edge && component.points.len() < SMALL_OCEAN_FILL_THRESHOLD {
            component.points.iter().for_each(|&(gx, gz)| {
                if let Some(p) = region.at_mut(gx, gz) {
                    p.terrain = Terrain::Land;
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cellular::Cell;

    /// A hand-made region: a `size` x `size` square of points starting at (0, 0), every point
    /// ocean of the given kind. Positions outside the square are outside the cell.
    fn square(size: i32, kind: Ocean) -> Region {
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
                region.insert(gx, gz).terrain = Terrain::Ocean(kind);
            }
        }
        region
    }

    fn set(region: &mut Region, x0: i32, z0: i32, x1: i32, z1: i32, terrain: Terrain) {
        for gz in z0..=z1 {
            for gx in x0..=x1 {
                region.at_mut(gx, gz).unwrap().terrain = terrain;
            }
        }
    }

    fn terrain(region: &Region, gx: i32, gz: i32) -> Terrain {
        region.at(gx, gz).unwrap().terrain
    }

    const ABYSS: Terrain = Terrain::Ocean(Ocean::AbyssalPlain);
    const SHELF: Terrain = Terrain::Ocean(Ocean::Shelf);

    #[test]
    fn flood_fill_finds_an_enclosed_lake() {
        let mut region = square(30, Ocean::AbyssalPlain);
        set(&mut region, 5, 5, 20, 20, Terrain::Land);
        set(&mut region, 10, 10, 12, 12, ABYSS); // 3x3 lake inside the land
        let mut explored = HashSet::new();
        let lake = flood_fill(&region, (11, 11), &mut explored, |p| !p.is_land());
        assert_eq!(lake.points.len(), 9);
        assert!(!lake.touches_edge);
        assert!(explored.contains(&(10, 12)) && explored.len() == 9);
    }

    #[test]
    fn flood_fill_notices_the_edge() {
        let mut region = square(30, Ocean::AbyssalPlain);
        set(&mut region, 5, 5, 20, 20, Terrain::Land);
        let mut explored = HashSet::new();
        let sea = flood_fill(&region, (0, 0), &mut explored, |p| !p.is_land());
        assert!(sea.touches_edge);
        assert_eq!(sea.points.len(), 30 * 30 - 16 * 16);
    }

    #[test]
    fn flood_fill_connects_diagonally() {
        let mut region = square(10, Ocean::AbyssalPlain);
        set(&mut region, 0, 0, 9, 9, Terrain::Land);
        set(&mut region, 3, 3, 3, 3, ABYSS);
        set(&mut region, 4, 4, 4, 4, ABYSS); // only touches (3, 3) at a corner
        let mut explored = HashSet::new();
        assert_eq!(
            flood_fill(&region, (3, 3), &mut explored, |p| !p.is_land())
                .points
                .len(),
            2
        );
    }

    #[test]
    fn small_enclosed_ocean_becomes_land() {
        let mut region = square(40, Ocean::AbyssalPlain);
        set(&mut region, 5, 5, 30, 30, Terrain::Land);
        set(&mut region, 10, 10, 12, 12, ABYSS);
        apply(&RegionGenerator::new(0), &mut region);
        assert_eq!(terrain(&region, 11, 11), Terrain::Land);
        assert_eq!(
            terrain(&region, 0, 0),
            ABYSS,
            "the open sea around it must stay"
        );
    }

    #[test]
    fn big_enclosed_ocean_stays() {
        let mut region = square(40, Ocean::AbyssalPlain);
        set(&mut region, 5, 5, 34, 34, Terrain::Land);
        set(&mut region, 10, 10, 23, 23, ABYSS); // 14x14 = 196 points, over the threshold
        apply(&RegionGenerator::new(0), &mut region);
        assert_eq!(terrain(&region, 15, 15), ABYSS);
    }

    #[test]
    fn small_ocean_touching_the_edge_stays() {
        let mut region = square(20, Ocean::AbyssalPlain);
        set(&mut region, 0, 0, 19, 19, Terrain::Land);
        set(&mut region, 0, 8, 2, 10, ABYSS); // 3x3, but on the region's edge
        apply(&RegionGenerator::new(0), &mut region);
        assert_eq!(terrain(&region, 1, 9), ABYSS);
    }

    #[test]
    fn deep_pocket_inside_a_shelf_is_raised() {
        // A shelf that reaches the edge (so pass 1 leaves it), with a 2x2 deep pocket in it.
        let mut region = square(30, Ocean::Shelf);
        set(&mut region, 14, 14, 15, 15, ABYSS);
        apply(&RegionGenerator::new(0), &mut region);
        assert_eq!(terrain(&region, 14, 15), Terrain::Land);
        assert_eq!(terrain(&region, 5, 5), SHELF);
    }

    #[test]
    fn deep_pocket_next_to_land_is_left_alone() {
        // Same pocket, but a big landmass touches it, so it isn't "inside" the shelf.
        let mut region = square(40, Ocean::Shelf);
        set(&mut region, 20, 5, 34, 34, Terrain::Land); // 15x30 = 450 land points
        set(&mut region, 18, 10, 19, 11, ABYSS); // pocket touching the land at x = 20
        apply(&RegionGenerator::new(0), &mut region);
        assert_eq!(terrain(&region, 18, 10), ABYSS);
    }
}
#[test]
fn real_regions_have_no_small_enclosed_oceans_left() {
    // Checks the snapshot right after this task; later tasks (hotspots) add land again.
    let generator = RegionGenerator::new(77);
    for i in 0..6 {
        let mut land_before = 0;
        let mut after = None;
        generator.create_region(
            generator.sample_cell(i * 200, i * -130),
            &mut |task, region| {
                if task == crate::region::Task::AddContinents {
                    land_before = region.iter().filter(|(_, _, p)| p.is_land()).count();
                }
                if task == crate::region::Task::FloodFillSmallOceans {
                    after = Some(region.clone());
                }
            },
        );
        let region = after.expect("flood fill task never ran");
        let land_after = region.iter().filter(|(_, _, p)| p.is_land()).count();
        assert!(
            land_after >= land_before,
            "filling should only ever add land"
        );

        let mut explored = HashSet::new();
        let oceans: Vec<_> = region
            .iter()
            .filter(|(_, _, p)| !p.is_land())
            .map(|(x, z, _)| (x, z))
            .collect();
        for start in oceans {
            if explored.contains(&start) {
                continue;
            }
            let group = flood_fill(&region, start, &mut explored, |p| !p.is_land());
            assert!(
                group.touches_edge || group.points.len() >= SMALL_OCEAN_FILL_THRESHOLD,
                "a small enclosed ocean of {} points survived",
                group.points.len()
            );
        }
    }
}
