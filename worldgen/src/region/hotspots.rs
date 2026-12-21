//! Task 6: volcanic hotspot chains, like Hawaii.
//!
//! A hotspot is a plume of hot mantle that stays put while a plate slides over it. The
//! volcano over the plume erupts; older ones get carried off, go quiet, erode, and sink.
//! The result is a line of islands that gets older (and smaller) in one direction.
//!
//! TFC fakes this in noise:
//! 1. **Active:** a sparse noise that is zero almost everywhere, with occasional round blobs.
//!    Each blob is an erupting volcano.
//! 2. **Dormant / extinct / ancient:** the *same* blob field, sampled at a shifted position
//!    (a domain warp). Shifting by 1x, 2x and 3x the same offset puts copies of each blob
//!    in a line behind it, which is the chain. The offset comes from a very large Voronoi
//!    cell, so every hotspot within one cell drifts the same way, like a shared plate.
//!    Each older copy is also shrunk a little, so chains taper off.
//! 3. **The region task:** where the combined field is strong enough, start an island, then
//!    grow it outwards over the weaker parts of the blob.
//!
//! The noise works in *block* coordinates (as in TFC). Sample it for a grid point with
//! `units::grid_centre_in_blocks`.
//!
//! From TFC's `AddHotspots` and `BiomeNoise` (`activeHotSpots`, `hotSpotWarp`, `mapAges`).

use std::collections::VecDeque;

use crate::cellular::Cellular2D;
use crate::noise::{Noise2D, OpenSimplex2D, sub_seed};

use super::{HotspotAge, Region, RegionGenerator, Terrain, plate_velocity, units};

/// Combined hotspot strength needed to start an island.
pub const SEED_THRESHOLD: f64 = 0.65;
/// Strength an island can grow into.
pub const EXPANSION_THRESHOLD: f64 = 0.15;
/// Don't start islands within this `edge_distance` of a hotspot-cell border. (TFC uses 0.05
/// on squared distances; ours aren't squared, and 0.05 is close enough.)
pub const MIN_EDGE_DISTANCE: f64 = 0.05;

/// Displaces `noise` by an offset that is fixed within each cell of `cells`.
///
/// For a position `(x, z)`:
/// 1. Find its cell in `cells`, and get a direction `(ux, uz)` from the cell, each component
///    in `[-1, 1]`. `plate_velocity(&cell)` already does exactly this from the cell's hash.
/// 2. Push each component *away from zero* by 1, then scale:
///    `vx = (ux + ux.signum()) * velocity_scale`, same for `vz`. Each component's size is then
///    between 1x and 2x `velocity_scale`, so the copy never lands on top of the original blob.
/// 3. Add a sideways "acceleration" perpendicular to `v`, to curve chains slightly:
///    `ax = -vz * accel_scale`, `az = vx * accel_scale`.
/// 4. Sample `noise` at `(x + vx + ax, z + vz + az)`.
/// 5. Multiply by a fade that's 0 right on a cell border and 1 once `cell.edge_distance()`
///    reaches 0.002, linear in between. Neighbouring cells shift in different directions,
///    so without this the warped noise would jump at every border and leave a cliff.
///
/// Return a closure: `move |x: f64, z: f64| { ... }`. `move` makes the closure take
/// ownership of `noise` and `cells`, which it needs because it outlives this function.
pub fn hotspot_warp(
    noise: impl Noise2D,
    cells: Cellular2D,
    velocity_scale: f64,
    accel_scale: f64,
) -> impl Noise2D {
    move |x: f64, z: f64| -> f64 {
        let cell = cells.cell(x, z);
        let (ux, uz) = plate_velocity(&cell);
        let (vx, vz) = (
            (ux + ux.signum()) * velocity_scale,
            (uz + uz.signum()) * velocity_scale,
        );
        let (ax, az) = (-vz * accel_scale, vx * accel_scale);
        let sampled = noise.get(x + vx + ax, z + vz + az);
        let edge_fade = (cell.edge_distance() / 0.002).clamp(0.0, 1.0);
        sampled * edge_fade
    }
}

/// The very large cells (~16,000 blocks) that each give their hotspots one drift
/// direction (TFC's `BiomeNoise.plateRegions`, in blocks).
///
/// * `seed`: The world seed.
///
/// Returns the cells.
pub fn plate_regions(seed: u32) -> Cellular2D {
    // TFC: new Cellular2D(seed).spread(0.00590625f / CELL_WIDTH_IN_GRID), in blocks.
    Cellular2D::new(seed ^ 0x51ED_270B)
        .with_cell_size(units::CELL_WIDTH_IN_GRID as f64 / 0.00590625)
}

/// Erupting volcanoes (TFC's `activeHotSpots`): OpenSimplex noise, keeping only the top
/// of each peak (above 0.75), rescaled, then TFC's generic octaves for size variety.
/// Values are 0 almost everywhere, and up to about 1 at a volcano's heart.
///
/// * `seed`: The world seed.
///
/// Returns the noise, in block coordinates.
pub fn active_hot_spots(seed: u32) -> impl Noise2D {
    OpenSimplex2D::new(sub_seed(seed, 2))
        .map(|y| if y > 0.75 { (y - 0.75) * 7.2 } else { 0.0 })
        .octaves(3)
        .spread(0.003)
}

/// The second volcano in each chain, gone quiet (TFC's `dormantHotSpots`): the active
/// field moved 1024 to 2048 blocks along the plate's drift, a little shrunk.
///
/// * `seed`: The world seed.
///
/// Returns the noise, in block coordinates.
pub fn dormant_hot_spots(seed: u32) -> impl Noise2D {
    hotspot_warp(active_hot_spots(seed), plate_regions(seed), 1024.0, 0.0)
        .map(|y| (y - 0.1).max(0.0) * 1.111)
}

/// The third volcano in each chain (TFC's `extinctHotSpots`): moved twice as far, and
/// curving.
///
/// * `seed`: The world seed.
///
/// Returns the noise, in block coordinates.
pub fn extinct_hot_spots(seed: u32) -> impl Noise2D {
    hotspot_warp(active_hot_spots(seed), plate_regions(seed), 2048.0, 0.25)
        .map(|y| (y - 0.2).max(0.0) * 1.25)
}

/// The fourth and oldest volcano in each chain (TFC's `ancientHotSpots`): moved three
/// times as far, curving more.
///
/// * `seed`: The world seed.
///
/// Returns the noise, in block coordinates.
pub fn ancient_hot_spots(seed: u32) -> impl Noise2D {
    hotspot_warp(active_hot_spots(seed), plate_regions(seed), 3072.0, 0.5)
        .map(|y| (y - 0.3).max(0.0) * 1.4286)
}

/// Every hotspot layer at once: the largest of the four (TFC's `hotSpotIntensity`).
///
/// * `seed`: The world seed.
///
/// Returns the noise, in block coordinates.
pub fn hot_spot_intensity(seed: u32) -> impl Noise2D {
    active_hot_spots(seed)
        .max(dormant_hot_spots(seed))
        .max(extinct_hot_spots(seed))
        .max(ancient_hot_spots(seed))
}

/// All four hotspot layers for a world seed.
pub struct HotspotNoise {
    /// Very large cells (~16,000 blocks) that each give their hotspots one drift direction.
    pub cells: Cellular2D,
    active: Box<dyn Noise2D>,
    dormant: Box<dyn Noise2D>,
    extinct: Box<dyn Noise2D>,
    ancient: Box<dyn Noise2D>,
}

impl HotspotNoise {
    /// The four layers for a world seed.
    ///
    /// * `seed`: The world seed.
    ///
    /// Returns them.
    pub fn new(seed: u32) -> Self {
        Self {
            active: active_hot_spots(seed).boxed(),
            dormant: dormant_hot_spots(seed).boxed(),
            extinct: extinct_hot_spots(seed).boxed(),
            ancient: ancient_hot_spots(seed).boxed(),
            cells: plate_regions(seed),
        }
    }

    /// `[active, dormant, extinct, ancient]` at block position `(x, z)`.
    pub fn layers(&self, x: f64, z: f64) -> [f64; 4] {
        [
            self.active.get(x, z),
            self.dormant.get(x, z),
            self.extinct.get(x, z),
            self.ancient.get(x, z),
        ]
    }

    /// Combined strength: the largest of the four layers.
    pub fn intensity(&self, x: f64, z: f64) -> f64 {
        self.layers(x, z).into_iter().fold(0.0, f64::max)
    }

    /// Which layer is strongest at `(x, z)`: `Some(age)` if exactly one layer is strictly
    /// larger than the other three and it's above 0, otherwise `None` (no hotspot, or a tie).
    pub fn age(&self, x: f64, z: f64) -> Option<HotspotAge> {
        age_from_layers(self.layers(x, z))
    }
}

/// The age-picking rule on its own, so it can be tested without noise.
/// See [`HotspotNoise::age`].
///
/// One approach: find the index of the largest value, then check that no *other* index has
/// the same value. Iterators help: `.iter().enumerate()`, `.max_by(...)`, `.filter(...).count()`.
/// (`f64` isn't `Ord`, because of NaN, so `.max()` doesn't work on it. `f64::total_cmp` does.)
pub fn age_from_layers(layers: [f64; 4]) -> Option<HotspotAge> {
    let (best_index, &best_val) = layers
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))?;
    if best_val <= 0.0 {
        return None;
    }
    let tie_count = layers.iter().filter(|&&f| f == best_val).count();
    if tie_count > 1 {
        return None;
    }
    match best_index {
        0 => Some(HotspotAge::Active),
        1 => Some(HotspotAge::Dormant),
        2 => Some(HotspotAge::Extinct),
        3 => Some(HotspotAge::Ancient),
        _ => None,
    }
}

/// Places hotspot islands in the region.
///
/// **Seeding.** For every point, sample at `units::grid_centre_in_blocks(gx / gz)`. If
/// `intensity > SEED_THRESHOLD`, and that position is more than `MIN_EDGE_DISTANCE` from a
/// hotspot-cell border (`hotspots.cells.cell(x, z).edge_distance()`), and `age` is `Some`:
/// set the point's `hotspot`, make it land unless the age is `Ancient`, and queue it.
///
/// **Growing.** BFS from the seeds. For each neighbour (8 directions) that is in the region
/// and has no `hotspot` yet:
/// - if its intensity is `> EXPANSION_THRESHOLD`: give it the *same age as the point it was
///   reached from*, make it land unless `Ancient`, and queue it;
/// - otherwise, if it isn't already land: same age and land rule, but **don't** queue it.
///   This adds one ring of shore around each island so it doesn't end in a sheer drop.
///
/// Inheriting the age (instead of re-sampling `age` at each point) keeps each island one
/// age all the way through, rather than a patchwork where two layers overlap.
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    let noise = generator.hotspots();
    // Grid point -> block position at its centre, for sampling block-scale noise.
    let at = |gx: i32, gz: i32| {
        (
            units::grid_centre_in_blocks(gx),
            units::grid_centre_in_blocks(gz),
        )
    };
    // Tag a point with an age, and raise it to land unless it's a sunken (ancient) volcano.
    let mark = |p: &mut super::Point, age: HotspotAge| {
        p.hotspot = Some(age);
        if age != HotspotAge::Ancient {
            p.terrain = Terrain::Land;
        }
    };

    // 1. Seeding: strong spots, away from hotspot-cell borders, with a clear age.
    let mut queue = VecDeque::new();
    let positions: Vec<(i32, i32)> = region.iter().map(|(x, z, _)| (x, z)).collect();
    for (gx, gz) in positions {
        let (x, z) = at(gx, gz);
        if noise.intensity(x, z) > SEED_THRESHOLD
            && noise.cells.cell(x, z).edge_distance() > MIN_EDGE_DISTANCE
            && let Some(age) = noise.age(x, z)
        {
            mark(region.at_mut(gx, gz).unwrap(), age);
            queue.push_back((gx, gz));
        }
    }

    // 2. Growing: BFS outwards, each new point taking the age of the one it came from.
    while let Some((gx, gz)) = queue.pop_front() {
        let age = region.at(gx, gz).unwrap().hotspot.unwrap();
        for dx in -1..=1 {
            for dz in -1..=1 {
                let (nx, nz) = (gx + dx, gz + dz);
                let Some(next) = region.at(nx, nz) else {
                    continue;
                };
                if next.hotspot.is_some() {
                    continue;
                }
                let (x, z) = at(nx, nz);
                if noise.intensity(x, z) > EXPANSION_THRESHOLD {
                    // Still inside the blob: claim it and keep growing from it.
                    mark(region.at_mut(nx, nz).unwrap(), age);
                    queue.push_back((nx, nz));
                } else if !next.is_land() {
                    // Just outside the blob: one ring of shore, but don't grow from it.
                    mark(region.at_mut(nx, nz).unwrap(), age);
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::region::Task;
    use HotspotAge::*;

    fn cells() -> Cellular2D {
        Cellular2D::new(9).with_cell_size(5000.0)
    }

    /// Samples where the cell border fade is fully off.
    fn interior_samples(cells: &Cellular2D) -> Vec<(f64, f64)> {
        (0..400)
            .map(|i| (i as f64 * 731.3 - 90_000.0, i as f64 * -517.9 + 40_000.0))
            .filter(|&(x, z)| cells.cell(x, z).edge_distance() > 0.01)
            .collect()
    }

    /// The offset the warp applied at `(x, z)`, recovered by warping the identity functions.
    fn offset(velocity: f64, accel: f64, x: f64, z: f64) -> (f64, f64) {
        let wx = hotspot_warp(|x: f64, _z: f64| x, cells(), velocity, accel);
        let wz = hotspot_warp(|_x: f64, z: f64| z, cells(), velocity, accel);
        (wx.get(x, z) - x, wz.get(x, z) - z)
    }

    #[test]
    fn warp_offset_is_between_one_and_two_times_the_scale() {
        for (x, z) in interior_samples(&cells()) {
            let (dx, dz) = offset(1000.0, 0.0, x, z);
            assert!((1000.0..=2000.0).contains(&dx.abs()), "dx = {dx}");
            assert!((1000.0..=2000.0).contains(&dz.abs()), "dz = {dz}");
        }
    }

    #[test]
    fn warp_offset_is_the_same_throughout_a_cell() {
        let cells = cells();
        let samples = interior_samples(&cells);
        for &(x, z) in &samples {
            let c = cells.cell(x, z);
            // A point a little way towards the cell's own centre is in the same cell.
            let (x2, z2) = (x + (c.centre.0 - x) * 0.3, z + (c.centre.1 - z) * 0.3);
            let (a, b) = (offset(1000.0, 0.0, x, z), offset(1000.0, 0.0, x2, z2));
            assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
        }
    }

    #[test]
    fn acceleration_is_perpendicular() {
        for (x, z) in interior_samples(&cells()).into_iter().take(20) {
            let v = offset(1000.0, 0.0, x, z);
            let a = offset(1000.0, 0.5, x, z);
            let (ax, az) = (a.0 - v.0, a.1 - v.1);
            assert!((ax * v.0 + az * v.1).abs() < 1e-6, "not perpendicular");
            let ratio = (ax * ax + az * az).sqrt() / (v.0 * v.0 + v.1 * v.1).sqrt();
            assert!((ratio - 0.5).abs() < 1e-9);
        }
    }

    #[test]
    fn warp_fades_out_at_cell_borders() {
        let cells = cells();
        let warped = hotspot_warp(|_x: f64, _z: f64| 1.0, cells.clone(), 1000.0, 0.0);
        let mut saw_fade = false;
        for i in 0..200_000 {
            let (x, z) = (i as f64 * 3.1 - 300_000.0, i as f64 * 1.7);
            let v = warped.get(x, z);
            let e = cells.cell(x, z).edge_distance();
            assert!((0.0..=1.0).contains(&v));
            if e >= 0.002 {
                assert!((v - 1.0).abs() < 1e-12);
            } else {
                assert!((v - e / 0.002).abs() < 1e-9, "fade should be linear");
                saw_fade = true;
            }
        }
        assert!(saw_fade, "never sampled near a border");
    }

    #[test]
    fn age_picks_the_strictly_largest_layer() {
        assert_eq!(age_from_layers([0.9, 0.2, 0.0, 0.0]), Some(Active));
        assert_eq!(age_from_layers([0.1, 0.8, 0.3, 0.0]), Some(Dormant));
        assert_eq!(age_from_layers([0.0, 0.0, 0.4, 0.1]), Some(Extinct));
        assert_eq!(age_from_layers([0.0, 0.0, 0.0, 0.7]), Some(Ancient));
        assert_eq!(age_from_layers([0.0, 0.0, 0.0, 0.0]), None, "nothing here");
        assert_eq!(age_from_layers([0.5, 0.5, 0.1, 0.0]), None, "tie");
        assert_eq!(
            age_from_layers([0.2, 0.5, 0.1, 0.5]),
            None,
            "tie, not in first place"
        );
    }

    /// Regions with at least one hotspot, found by scanning a line of regions.
    fn regions_with_hotspots(generator: &RegionGenerator, wanted: usize) -> Vec<Region> {
        let mut found = Vec::new();
        for i in 0..400 {
            let cell = generator.sample_cell(i * 97 - 15_000, i * 61 - 9_000);
            let region = generator.create_region(cell, &mut |_, _| {});
            if region.iter().any(|(_, _, p)| p.hotspot.is_some()) {
                found.push(region);
                if found.len() == wanted {
                    break;
                }
            }
        }
        assert!(!found.is_empty(), "no hotspots in 400 regions");
        found
    }

    #[test]
    fn hotspot_points_are_land_unless_ancient() {
        let generator = RegionGenerator::new(5);
        for region in regions_with_hotspots(&generator, 4) {
            for (gx, gz, p) in region.iter() {
                match p.hotspot {
                    Some(Ancient) | None => {}
                    Some(_) => assert!(p.is_land(), "hotspot at ({gx}, {gz}) isn't land"),
                }
            }
        }
    }

    #[test]
    fn every_strong_spot_away_from_borders_is_a_hotspot() {
        let generator = RegionGenerator::new(5);
        let noise = generator.hotspots();
        for region in regions_with_hotspots(&generator, 4) {
            for (gx, gz, p) in region.iter() {
                let (x, z) = (
                    units::grid_centre_in_blocks(gx),
                    units::grid_centre_in_blocks(gz),
                );
                if noise.intensity(x, z) > SEED_THRESHOLD
                    && noise.cells.cell(x, z).edge_distance() > MIN_EDGE_DISTANCE
                    && noise.age(x, z).is_some()
                {
                    assert!(p.hotspot.is_some(), "seed at ({gx}, {gz}) missing");
                }
            }
        }
    }

    #[test]
    fn hotspots_only_reach_one_step_past_the_expansion_threshold() {
        let generator = RegionGenerator::new(5);
        let noise = generator.hotspots();
        let strong = |gx: i32, gz: i32| {
            noise.intensity(
                units::grid_centre_in_blocks(gx),
                units::grid_centre_in_blocks(gz),
            ) > EXPANSION_THRESHOLD
        };
        for region in regions_with_hotspots(&generator, 4) {
            for (gx, gz, _p) in region.iter().filter(|(_, _, p)| p.hotspot.is_some()) {
                let near_strong = (-1..=1).any(|dx| (-1..=1).any(|dz| strong(gx + dx, gz + dz)));
                assert!(
                    near_strong,
                    "hotspot at ({gx}, {gz}) is nowhere near a strong area"
                );
            }
        }
    }

    #[test]
    fn hotspots_only_add_land() {
        let generator = RegionGenerator::new(5);
        for region in regions_with_hotspots(&generator, 3) {
            let mut before = Vec::new();
            generator.create_region(*region.cell(), &mut |task, r| {
                if task == Task::FloodFillSmallOceans {
                    before = r.iter().map(|(x, z, p)| (x, z, p.is_land())).collect();
                }
            });
            for (x, z, was_land) in before {
                if was_land {
                    assert!(
                        region.at(x, z).unwrap().is_land(),
                        "({x}, {z}) lost its land"
                    );
                }
            }
        }
    }
}
