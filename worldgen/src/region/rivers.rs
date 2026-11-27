//! Task 16: rivers and lakes.
//!
//! Every shore point may start a river. Rivers grow inland as trees of segments (see
//! `crate::river`), competing for space, then get widths (wider downstream), lakes at some of
//! their sources, and wide stretches stamped onto the grid as river valleys.
//!
//! **Yours:** [`best_starting_angle`], [`is_legal_step`], [`assign_widths`], [`place_lake_near`],
//! [`stamp_valley`], [`lakes_and_valleys`]. **Provided:** [`apply`], which wires it all up.
//!
//! The finished segments are kept on the region (`Region::rivers`), so block-level terrain can
//! carve proper channels along them later.
//!
//! From TFC's `AddRiversAndLakes` and `RiverEdge`. Unit conversions as usual: TFC's distance to
//! ocean (on land) and distance to edge are ours minus 1.

use std::collections::HashMap;

use super::{Region, RegionGenerator, Task};
use crate::river::{Edge, RiverBuilder, Vertex, build_all};
use crate::rng::Rng;

/// Segment length, in grid points.
pub const RIVER_LENGTH: f64 = 2.7;
/// Target steps from the mouth for trunks and branches.
pub const RIVER_DEPTH: u32 = 17;
/// Rivers must stay this far apart, in grid points.
pub const RIVER_FEATHER: f64 = 0.8;
/// Width at a source.
pub const MIN_WIDTH: u8 = 8;
/// Width can't grow past this.
pub const MAX_WIDTH: u8 = 24;
/// Edges wider than this cut a river valley into the grid.
pub const MIN_VALLEY_WIDTH: u8 = 20;

/// A finished river segment.
#[derive(Debug, Clone)]
pub struct RiverEdge {
    pub source: Vertex,
    pub drain: Vertex,
    /// Grows downstream, `MIN_WIDTH..=MAX_WIDTH`. 0 until [`assign_widths`].
    pub width: u8,
    /// Index (in the same list) of the edge this one flows into, if any. `None` at a mouth.
    pub drain_edge: Option<usize>,
    /// True if some other edge flows into this one. False means this edge is a headwater.
    pub has_source_edge: bool,
}

impl RiverEdge {
    pub fn new(edge: Edge) -> Self {
        Self {
            source: edge.source,
            drain: edge.drain,
            width: 0,
            drain_edge: None,
            has_source_edge: false,
        }
    }
}

/// Which way a river leaving shore point `(gx, gz)` should head, or `None` if there's no good way.
///
/// For each of the 8 directions `(dx, dz)` (`dx` outer, `dz` inner, both `-1..=1`, skip `(0, 0)`),
/// look at the point 4 steps away, `(gx + 4dx, gz + 4dz)`. If it's land, score it:
/// `score = (distance_to_ocean - 1) - |dx| - |dz|`, as `i32` (TFC's distance, minus a small
/// penalty for diagonals). Keep the best:
///
/// - a higher score than the best so far wins outright and resets a tie counter to 0, then the
///   counter goes up by 1;
/// - an *equal* score wins with chance `1 / (1 + counter)` (one roll: `rng.below(1 + counter) == 0`,
///   only made on a tie), and if it wins the counter goes up by 1;
/// - the winner's angle is `(dz as f64).atan2(dx as f64)`.
///
/// **The score must be at least 1 to count.** TFC starts its best score at `Float.MIN_VALUE`,
/// which in Java is the smallest *positive* float, not the most negative one. So scores of 0 or
/// below never win, and coasts with no real inland stay river-free. (A classic Java gotcha;
/// TFC's behaviour is kept.)
///
/// (The tie-break is TFC's take on *reservoir sampling*: pick each of k tied options with chance
/// 1/k without knowing k in advance. True reservoir sampling counts every tie; TFC only counts
/// the ones it took, which slightly favours later directions. Kept for matching.)
///
/// If something won, add a little jitter, `rng.next_f64() * 0.2 - 0.1` (one roll), so rivers don't
/// all leave at exact multiples of 45 degrees.
pub fn best_starting_angle(region: &Region, rng: &mut Rng, gx: i32, gz: i32) -> Option<f64> {
    let mut best_score = 0;
    let mut best_angle: Option<f64> = None;
    let mut tie_count: u32 = 0;

    for dx in -1..=1 {
        for dz in -1..=1 {
            if dx == 0 && dz == 0 {
                continue;
            }
            let Some(p) = region.at(gx + 4 * dx, gz + 4 * dz) else {
                continue;
            };
            if !p.is_land() {
                continue;
            }

            // TODO: compute score and compare against best_score / tie_count
            let score = (p.distance_to_ocean as i32 - 1) - dx.abs() - dz.abs();
            if score > best_score {
                best_angle = Some((dz as f64).atan2(dx as f64));
                best_score = score;
                tie_count = 1;
            } else if score == best_score && score > 0 && rng.below(1 + tie_count) == 0 {
                best_angle = Some((dz as f64).atan2(dx as f64));
                tie_count += 1;
            }
        }
    }

    best_angle.map(|a| a + (rng.next_f64() * 0.2 - 0.1))
}
/// May a river step from `prev` (downstream) to `next` (upstream)? Look up each vertex's grid
/// point by rounding its position (`x.round() as i32`). Allowed only if both points are in the
/// region and the new one:
///
/// - is land;
/// - is at least as far from the ocean as the previous point (`distance_to_ocean`), so rivers
///   only ever climb inland;
/// - and is at least `min(3, prev.distance / 2) + 1` from the ocean (TFC's `min(3, d / 2)`, plus
///   our usual 1), so rivers get properly inland as they go, instead of hugging the coast.
pub fn is_legal_step(region: &Region, prev: &Vertex, next: &Vertex) -> bool {
    let (px, pz) = (prev.x.round() as i32, prev.z.round() as i32);
    let (nx, nz) = (next.x.round() as i32, next.z.round() as i32);

    let (Some(p_prev), Some(p_next)) = (region.at(px, pz), region.at(nx, nz)) else {
        return false;
    };

    if !p_next.is_land() {
        return false;
    }

    if p_next.distance_to_ocean < p_prev.distance_to_ocean {
        return false;
    }

    let min_ocean_dist = (prev.distance / 2).min(3) as u8 + 1;
    p_next.distance_to_ocean >= min_ocean_dist
}
/// Links the edges up and gives them widths.
///
/// 1. **Link:** build a `HashMap` from each edge's *source vertex id* to that edge's index. Then for
///    each edge, look up its *drain vertex id*: if another edge starts there, that's the edge it
///    flows into. Set `drain_edge` to that index, and set `has_source_edge = true` on that edge.
/// 2. **Width:** for every headwater (`!has_source_edge`), walk downstream through `drain_edge`
///    links. Start at `MIN_WIDTH`. At each edge set `width = max(width, current)`, then
///    `current = min(current + 2, MAX_WIDTH)`. Where tributaries join, the larger width wins.
///
/// Step 2 walks a linked list stored as indices into a `Vec`. That's the usual Rust way to
/// do linked structures: indices instead of references, so there's no fight with the borrow checker.
pub fn assign_widths(edges: &mut [RiverEdge]) {
    let mut source_to_idx: HashMap<u32, usize> = HashMap::new();
    for (idx, edge) in edges.iter().enumerate() {
        source_to_idx.insert(edge.source.id, idx);
    }

    let mut links: Vec<(usize, usize)> = Vec::new();
    for (idx, edge) in edges.iter().enumerate() {
        if let Some(&next_idx) = source_to_idx.get(&edge.drain.id) {
            links.push((idx, next_idx));
        }
    }

    for (idx, next_idx) in links {
        edges[idx].drain_edge = Some(next_idx);
        edges[next_idx].has_source_edge = true;
    }

    let headwaters: Vec<usize> = edges
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.has_source_edge)
        .map(|(idx, _)| idx)
        .collect();

    for start_idx in headwaters {
        let mut current = MIN_WIDTH;
        let mut curr_opt = Some(start_idx);
        while let Some(idx) = curr_opt {
            edges[idx].width = edges[idx].width.max(current);
            current = (current + 2).min(MAX_WIDTH);
            curr_opt = edges[idx].drain_edge;
        }
    }
}

/// Tries to put a lake next to `edge`'s source, nudged by `(offset_x, offset_z)` (each +1 or -1):
/// the grid point `((source.x + 0.3 * offset_x) as i32, (source.z + 0.3 * offset_z) as i32)`.
/// (`as i32` truncates towards zero, like TFC's `(int)` cast; that's not quite `floor` for negative
/// numbers, but it matches.)
///
/// If that point is land, and (in TFC terms) at least 2 from the ocean and 2 from the region edge
/// (ours: both `>= 3`): set `lake = true`, and raise its rainfall a little:
/// `rainfall += 0.09 * (500 - rainfall)`.
pub fn place_lake_near(region: &mut Region, edge: &RiverEdge, offset_x: i32, offset_z: i32) {
    let gx = (edge.source.x + 0.3 * offset_x as f64) as i32;
    let gz = (edge.source.z + 0.3 * offset_z as f64) as i32;

    if let Some(p) = region.at_mut(gx, gz) {
        if p.is_land() && p.distance_to_ocean >= 3 && p.distance_to_edge >= 3 {
            p.lake = true;
            p.rainfall += 0.09 * (500.0 - p.rainfall);
        }
    }
}

/// Marks the grid points along `edge` as `river`, with a 2x2 brush.
///
/// Truncate both ends to grid points (`as i32`). Let `(dx, dz)` be the integer difference,
/// `mag = sqrt(dx^2 + dz^2)`, and `(ux, uz) = (dx, dz) / mag`. For `i = 0, 1, 2, ...` while
/// `i <= mag`: the point `p = (source_x + ux * i, source_z + uz * i)` truncated to `i32`; mark
/// `p`, `p + (1, 0)`, `p + (0, 1)` and `p + (1, 1)`.
///
/// "Mark" means: if the point is in the region and is land, set `river = true` and raise its
/// rainfall the same way as a lake does. (A point marked twice gets raised twice, as in TFC.)
///
/// If `mag` is 0 (both ends in the same grid point), just mark around that point, rather than
/// dividing by zero.
pub fn stamp_valley(region: &mut Region, edge: &RiverEdge) {
    let sx = edge.source.x as i32;
    let sz = edge.source.z as i32;
    let dx = (edge.drain.x as i32 - sx) as f64;
    let dz = (edge.drain.z as i32 - sz) as f64;
    let mag = dx.hypot(dz);

    let mark_2x2 = |region: &mut Region, px: i32, pz: i32| {
        for ox in 0..=1 {
            for oz in 0..=1 {
                if let Some(p) = region.at_mut(px + ox, pz + oz) {
                    if p.is_land() {
                        p.river = true;
                        p.rainfall += 0.09 * (500.0 - p.rainfall);
                    }
                }
            }
        }
    };

    if mag == 0.0 {
        mark_2x2(region, sx, sz);
        return;
    }

    let ux = dx / mag;
    let uz = dz / mag;
    let mut i = 0.0;
    while i <= mag {
        let px = (sx as f64 + ux * i) as i32;
        let pz = (sz as f64 + uz * i) as i32;
        mark_2x2(region, px, pz);
        i += 1.0;
    }
}

/// For each edge, in order:
/// - if it's a headwater (`!has_source_edge`) and `rng.below(3) == 0` (only roll for headwaters):
///   try a lake at all four diagonal nudges: `(1, 1)`, `(-1, 1)`, `(1, -1)`, `(-1, -1)`;
/// - otherwise, if `width > MIN_VALLEY_WIDTH`: `stamp_valley`.
pub fn lakes_and_valleys(region: &mut Region, rng: &mut Rng, edges: &[RiverEdge]) {
    for edge in edges {
        if !edge.has_source_edge {
            if rng.below(3) == 0 {
                for (ox, oz) in [(1, 1), (-1, 1), (1, -1), (-1, -1)] {
                    place_lake_near(region, edge, ox, oz);
                }
            }
        } else if edge.width > MIN_VALLEY_WIDTH {
            stamp_valley(region, edge);
        }
    }
}

/// The task. Provided: it just runs the pieces in order.
///
/// 1. For every shore point (in `region.iter()` order), find its best starting angle. If it has
///    one, make a builder at the point's centre with its own random stream.
/// 2. Grow all the rivers together (`crate::river::build_all`), using `is_legal_step` as the
///    terrain rule.
/// 3. Widths, then lakes and valleys, then keep the edges on the region.
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    let mut rng = generator.rng(region, Task::AddRiversAndLakes);

    let shores: Vec<(i32, i32)> = region
        .iter()
        .filter(|(_, _, p)| p.shore)
        .map(|(x, z, _)| (x, z))
        .collect();
    let mut builders = Vec::new();
    for (gx, gz) in shores {
        if let Some(angle) = best_starting_angle(region, &mut rng, gx, gz) {
            let river_rng = Rng::new(rng.next_u64());
            let index = builders.len() as u32;
            builders.push(RiverBuilder::new(
                index,
                river_rng,
                gx as f64 + 0.5,
                gz as f64 + 0.5,
                angle,
                RIVER_LENGTH,
                RIVER_DEPTH,
                RIVER_FEATHER,
            ));
        }
    }

    let legal = |prev: &Vertex, next: &Vertex| is_legal_step(region, prev, next);
    let rivers = build_all(builders, &legal);

    let mut edges: Vec<RiverEdge> = rivers
        .iter()
        .flat_map(|r| r.edges.iter().map(|&e| RiverEdge::new(e)))
        .collect();
    if !edges.is_empty() {
        assign_widths(&mut edges);
        lakes_and_valleys(region, &mut rng, &edges);
    }
    region.rivers = edges;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cellular::Cell;
    use crate::region::{Ocean, Terrain};

    /// A hand-made region: ocean for x < 0, land for x >= 0 with distance to ocean = x + 1,
    /// and plenty of distance to the edge.
    fn coast(width: i32, height: i32) -> Region {
        let cell = Cell {
            centre: (0.0, 0.0),
            neighbour_centre: (1.0, 0.0),
            grid: (0, 0),
            f1: 0.0,
            f2: 1.0,
            hash: 0,
        };
        let mut region = Region::new(cell);
        for gz in -height..=height {
            for gx in -10..width {
                let p = region.insert(gx, gz);
                p.distance_to_edge = 20;
                if gx < 0 {
                    p.terrain = Terrain::Ocean(Ocean::Shelf);
                    p.shore = gx == -1;
                } else {
                    p.terrain = Terrain::Land;
                    p.distance_to_ocean = (gx + 1) as u8;
                    p.rainfall = 100.0;
                }
            }
        }
        region
    }

    #[test]
    fn rivers_head_inland() {
        let region = coast(30, 20);
        let mut rng = Rng::new(4);
        for _ in 0..50 {
            let angle =
                best_starting_angle(&region, &mut rng, -1, 0).expect("there is land to the east");
            assert!(
                angle.abs() <= 0.1 + 1e-9,
                "should head east (+x), got {angle}"
            );
        }
    }

    #[test]
    fn no_start_without_real_inland() {
        // Land 4 steps east has distance 4 (TFC 3): straight east scores 3 - 1 = 2, fine.
        // But if the land is all a thin strip at TFC distance 1, nothing scores above 0.
        let mut region = coast(30, 20);
        let positions: Vec<(i32, i32)> = region.iter().map(|(x, z, _)| (x, z)).collect();
        for (x, z) in positions {
            let p = region.at_mut(x, z).unwrap();
            if p.is_land() {
                p.distance_to_ocean = 2;
            }
        }
        let mut rng = Rng::new(1);
        assert_eq!(
            best_starting_angle(&region, &mut rng, -1, 0),
            None,
            "score 1 - 1 = 0 must not count"
        );
        assert_eq!(
            best_starting_angle(&region, &mut rng, -8, 0),
            None,
            "no land 4 steps away"
        );
    }

    #[test]
    fn ties_pick_every_option_sometimes() {
        // Land everywhere around (0, 0) at the same distance: the four straight directions tie.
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
                let p = region.insert(gx, gz);
                p.terrain = Terrain::Land;
                p.distance_to_ocean = 10;
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut rng = Rng::new(2);
        for _ in 0..400 {
            let angle = best_starting_angle(&region, &mut rng, 0, 0).unwrap();
            seen.insert((angle / std::f64::consts::FRAC_PI_2).round() as i32);
        }
        assert_eq!(
            seen.len(),
            4,
            "every straight direction should win sometimes: {seen:?}"
        );
    }

    fn v(x: f64, z: f64, distance: u32) -> Vertex {
        Vertex {
            id: 0,
            x,
            z,
            angle: 0.0,
            length: RIVER_LENGTH,
            distance,
        }
    }

    #[test]
    fn legal_steps_climb_inland() {
        let region = coast(30, 20);
        assert!(
            is_legal_step(&region, &v(-0.5, 0.0, 0), &v(2.0, 0.0, 1)),
            "off the shore, inland"
        );
        assert!(
            !is_legal_step(&region, &v(-0.5, 0.0, 0), &v(-3.0, 0.0, 1)),
            "into the sea"
        );
        assert!(
            !is_legal_step(&region, &v(6.0, 0.0, 3), &v(4.0, 1.0, 4)),
            "back towards the sea"
        );
        assert!(
            is_legal_step(&region, &v(6.0, 0.0, 3), &v(6.2, 2.5, 4)),
            "along a contour is fine"
        );
        // At distance 8 from the mouth it must be at least min(3, 4) + 1 = 4 from the ocean.
        assert!(
            !is_legal_step(&region, &v(1.0, 0.0, 8), &v(2.0, 2.0, 9)),
            "still hugging the coast"
        );
        assert!(is_legal_step(&region, &v(3.0, 0.0, 8), &v(4.0, 2.0, 9)));
        assert!(
            !is_legal_step(&region, &v(3.0, 0.0, 1), &v(3.0, 99.0, 2)),
            "outside the region"
        );
    }

    /// A Y: two headwaters (0 and 1) join into a trunk of three edges (2, 3, 4) to the mouth.
    fn y_river() -> Vec<RiverEdge> {
        let vx = |id: u32| Vertex {
            id,
            x: 0.0,
            z: 0.0,
            angle: 0.0,
            length: 1.0,
            distance: 0,
        };
        let e = |source: u32, drain: u32| {
            RiverEdge::new(Edge {
                source: vx(source),
                drain: vx(drain),
            })
        };
        vec![e(10, 3), e(11, 3), e(3, 2), e(2, 1), e(1, 0)]
    }

    #[test]
    fn widths_grow_downstream() {
        let mut edges = y_river();
        assign_widths(&mut edges);
        let widths: Vec<u8> = edges.iter().map(|e| e.width).collect();
        assert_eq!(widths, vec![8, 8, 10, 12, 14]);
        assert_eq!(edges[0].drain_edge, Some(2));
        assert_eq!(
            edges[4].drain_edge, None,
            "the mouth edge drains into the sea"
        );
        assert!(!edges[0].has_source_edge && !edges[1].has_source_edge);
        assert!(edges[2].has_source_edge && edges[4].has_source_edge);
    }

    #[test]
    fn widths_are_capped() {
        let vx = |id: u32| Vertex {
            id,
            x: 0.0,
            z: 0.0,
            angle: 0.0,
            length: 1.0,
            distance: 0,
        };
        let mut edges: Vec<RiverEdge> = (0..15)
            .map(|i| {
                RiverEdge::new(Edge {
                    source: vx(i + 1),
                    drain: vx(i),
                })
            })
            .collect();
        assign_widths(&mut edges);
        assert_eq!(edges[14].width, MIN_WIDTH, "the top edge is the headwater");
        assert_eq!(edges[0].width, MAX_WIDTH);
        assert!(
            edges.windows(2).all(|w| w[0].width >= w[1].width),
            "never narrower downstream"
        );
    }

    fn edge_at(sx: f64, sz: f64, dx: f64, dz: f64) -> RiverEdge {
        RiverEdge::new(Edge {
            source: v(sx, sz, 5),
            drain: v(dx, dz, 4),
        })
    }

    #[test]
    fn lakes_only_well_inland() {
        let mut region = coast(30, 20);
        place_lake_near(&mut region, &edge_at(10.5, 3.5, 8.0, 3.0), 1, -1);
        let p = region.at(10, 3).unwrap();
        assert!(p.lake, "10.8 -> 10, 3.2 -> 3");
        assert!((p.rainfall - (100.0 + 0.09 * 400.0)).abs() < 1e-3);
        place_lake_near(&mut region, &edge_at(1.2, 3.0, 0.0, 3.0), 1, 1);
        assert!(
            !region.at(1, 3).unwrap().lake,
            "too close to the sea (ours 2)"
        );
        place_lake_near(&mut region, &edge_at(-3.0, 3.0, 0.0, 3.0), 1, 1);
        assert!(!region.at(-2, 3).unwrap().lake, "not land");
    }

    #[test]
    fn valleys_follow_the_segment() {
        let mut region = coast(30, 20);
        stamp_valley(&mut region, &edge_at(4.0, 0.0, 10.0, 0.0));
        let marked: Vec<(i32, i32)> = region
            .iter()
            .filter(|(_, _, p)| p.river)
            .map(|(x, z, _)| (x, z))
            .collect();
        let expected: Vec<(i32, i32)> = (0..=1)
            .flat_map(|z| (4..=11).map(move |x| (x, z)))
            .collect();
        let mut marked_sorted = marked.clone();
        marked_sorted.sort();
        let mut expected_sorted = expected;
        expected_sorted.sort();
        assert_eq!(marked_sorted, expected_sorted);
        // Interior points were marked twice by the 2x2 brush, so they got wetter twice.
        assert!(region.at(6, 0).unwrap().rainfall > region.at(4, 0).unwrap().rainfall);
    }

    #[test]
    fn valleys_never_go_to_sea_and_survive_zero_length() {
        let mut region = coast(30, 20);
        stamp_valley(&mut region, &edge_at(-3.0, 5.0, 2.0, 5.0));
        assert!(
            region
                .iter()
                .filter(|(_, _, p)| p.river)
                .all(|(_, _, p)| p.is_land())
        );
        stamp_valley(&mut region, &edge_at(7.2, 7.4, 7.8, 7.9));
        assert!(
            region.at(7, 7).unwrap().river,
            "zero-length after truncation still marks"
        );
    }

    #[test]
    fn real_regions_get_sensible_rivers() {
        let generator = RegionGenerator::new(1337);
        let mut total = 0;
        for i in 0..6 {
            let region = generator.snapshot(
                generator.sample_cell(i * 150 - 300, i * 70 - 200),
                Task::AddRiversAndLakes,
            );
            total += region.rivers.len();
            for e in &region.rivers {
                assert!(
                    (MIN_WIDTH..=MAX_WIDTH).contains(&e.width),
                    "width {}",
                    e.width
                );
                let at = |v: &Vertex| region.at(v.x.round() as i32, v.z.round() as i32).unwrap();
                assert!(at(&e.source).is_land(), "source in the sea");
                assert!(
                    at(&e.source).distance_to_ocean >= at(&e.drain).distance_to_ocean,
                    "flows uphill"
                );
            }
            for (_, _, p) in region.iter() {
                if p.river || p.lake {
                    assert!(p.is_land());
                }
            }
        }
        assert!(total > 100, "only {total} river edges in 6 regions");
    }

    #[test]
    fn same_region_same_rivers() {
        let generator = RegionGenerator::new(1337);
        let cell = generator.sample_cell(0, 0);
        let (a, b) = (
            generator.snapshot(cell, Task::AddRiversAndLakes),
            generator.snapshot(cell, Task::AddRiversAndLakes),
        );
        assert_eq!(a.rivers.len(), b.rivers.len());
        for (x, y) in a.rivers.iter().zip(&b.rivers) {
            assert_eq!((x.source, x.drain, x.width), (y.source, y.drain, y.width));
        }
    }
}
