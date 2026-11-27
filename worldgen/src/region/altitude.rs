//! Task 13: altitude bands for choosing biomes.
//!
//! Biomes are picked from tables indexed by altitude band (lowland plains, mid-level hills,
//! highland plateaus, mountains). This task decides the band for every land point:
//!
//! 1. **Step down from mountains**: a BFS from every mountain point at fine level 12, losing
//!    1 level per step, with occasional free steps to roughen the bands.
//! 2. **Raise the lowlands**: inland plateaus that no mountain reached still get lifted,
//!    based on `base_land_height`.
//!
//! Ocean keeps `biome_altitude` 0; it isn't used there.
//!
//! From TFC's `AnnotateBiomeAltitude`.

use std::collections::{HashSet, VecDeque};

use super::{Region, RegionGenerator, Task};

/// Fine levels per band. Mountains sit at `3 * ALTITUDE_BAND_WIDTH` = 12.
pub const ALTITUDE_BAND_WIDTH: u8 = 4;
/// The fine level of mountain points, where the step-down starts.
pub const MOUNTAIN_LEVEL: u8 = 3 * ALTITUDE_BAND_WIDTH;
/// Chance of a free step is 1 in this.
pub const SHORTCUT_ONE_IN: u32 = 13;

/// Altitude bands, lowest first. TFC uses `biome_altitude / 4` as an array index for these;
/// an enum makes the four cases explicit and lets `match` check you've handled them all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Altitude {
    Low,
    Mid,
    High,
    Mountain,
}

impl Altitude {
    /// The band a fine level falls in: 0..=3 Low, 4..=7 Mid, 8..=11 High, 12 and up Mountain.
    ///
    /// `match` on ranges is the neat way: `0..=3 => Altitude::Low`, and so on. The compiler
    /// checks that the ranges cover every `u8`, so a gap is an error, not a bug.
    pub fn from_fine(level: u8) -> Altitude {
        match level {
            0..=3 => Altitude::Low,
            4..=7 => Altitude::Mid,
            8..=11 => Altitude::High,
            12.. => Altitude::Mountain,
        }
    }

    /// The lowest fine level in this band (`Mid` is 4). Used when raising a point *into* a band.
    pub fn base_level(self) -> u8 {
        self as u8 * ALTITUDE_BAND_WIDTH
    }
}

/// Pass 1: sets `biome_altitude` on land by stepping down from mountains.
///
/// - Every land point with `mountain` set gets `MOUNTAIN_LEVEL` and is a BFS source.
/// - Pop a point with level `v`. If `v == 0`, it doesn't spread; skip it.
/// - For each 8-neighbour that's land, still at level 0, and not yet visited:
///   1. **roll first**: `rng.one_in(SHORTCUT_ONE_IN)`,
///   2. if the roll hit *and* `v != MOUNTAIN_LEVEL`: give it `v` and `push_front` (a free step);
///   3. otherwise: give it `v - 1` and `push_back`.
///
/// The roll happens for every such neighbour, even next to a mountain where a hit is ignored.
/// That's how TFC does it (the roll is evaluated before the `&&`). Rolling only when it can
/// matter would also make a fine world, just a different one from the expected map.
///
/// Why no free steps straight off a mountain? Otherwise random points next to ranges would
/// count as mountain themselves, and ranges would grow lumps.
pub fn step_down_from_mountains(generator: &RegionGenerator, region: &mut Region) {
    let mut rng = generator.rng(region, Task::AnnotateBiomeAltitude);
    let mut seen = HashSet::new();
    let mut q = VecDeque::new();
    let pos: Vec<(i32, i32)> = region
        .iter()
        .filter(|(_, _, p)| p.is_land() && p.mountain)
        .map(|(x, z, _)| (x, z))
        .collect();
    for (x, z) in pos {
        region.at_mut(x, z).unwrap().biome_altitude = MOUNTAIN_LEVEL;
        seen.insert((x, z));
        q.push_back((x, z));
    }
    while let Some((x, z)) = q.pop_front() {
        let v = region.at(x, z).unwrap().biome_altitude;
        if v == 0 {
            continue;
        }
        for dx in -1..=1 {
            for dz in -1..=1 {
                let n = (x + dx, z + dz);
                let Some(p) = region.at_mut(n.0, n.1) else {
                    continue;
                };
                if !p.is_land() || p.biome_altitude != 0 || seen.contains(&n) {
                    continue;
                }
                seen.insert(n);
                if rng.one_in(SHORTCUT_ONE_IN) && v != MOUNTAIN_LEVEL {
                    p.biome_altitude = v;
                    q.push_front(n);
                } else {
                    p.biome_altitude = v - 1;
                    q.push_back(n);
                }
            }
        }
    }
}

/// Pass 2: lifts land still in the `Low` band, based on how far inland it is:
/// `base_land_height >= 11` -> start of `High`; otherwise `>= 4` -> start of `Mid`.
/// Land already above `Low` is left alone.
pub fn raise_lowlands(region: &mut Region) {
    let pos: Vec<(i32, i32)> = region.iter().map(|(x, z, _)| (x, z)).collect();
    for (x, z) in pos {
        let p = region.at_mut(x, z).unwrap();
        if !p.is_land() || p.altitude() != Altitude::Low {
            continue;
        }
        if p.base_land_height >= 11 {
            p.biome_altitude = Altitude::High.base_level();
        } else if p.base_land_height >= 4 {
            p.biome_altitude = Altitude::Mid.base_level();
        }
    }
}

/// The task: both passes, in order.
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    step_down_from_mountains(generator, region);
    raise_lowlands(region);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cellular::Cell;
    use crate::region::{Ocean, Terrain};

    #[test]
    fn bands_from_fine_levels() {
        use Altitude::*;
        let expected = [
            Low, Low, Low, Low, Mid, Mid, Mid, Mid, High, High, High, High, Mountain,
        ];
        for (level, band) in expected.into_iter().enumerate() {
            assert_eq!(Altitude::from_fine(level as u8), band, "level {level}");
        }
        assert_eq!(Altitude::from_fine(200), Mountain);
        assert_eq!(Altitude::Mid.base_level(), 4);
        assert!(
            Altitude::High > Altitude::Mid,
            "bands should compare low to high"
        );
    }

    /// Region straight after islands, then only pass 1.
    fn stepped(seed: u32, gx: i32, gz: i32) -> Region {
        let generator = RegionGenerator::new(seed);
        let mut region = generator.snapshot(generator.sample_cell(gx, gz), Task::AddIslands);
        step_down_from_mountains(&generator, &mut region);
        region
    }

    /// Plain land-only BFS distance (no free steps) from every point to the nearest mountain.
    fn land_distance_to_mountain(region: &Region) -> std::collections::HashMap<(i32, i32), i32> {
        let mut dist = std::collections::HashMap::new();
        let mut queue = VecDeque::new();
        for (x, z, _p) in region.iter().filter(|(_, _, p)| p.is_land() && p.mountain) {
            dist.insert((x, z), 0);
            queue.push_back((x, z));
        }
        while let Some((x, z)) = queue.pop_front() {
            let d = dist[&(x, z)];
            for dx in -1..=1 {
                for dz in -1..=1 {
                    let n = (x + dx, z + dz);
                    if region.at(n.0, n.1).is_some_and(|q| q.is_land()) && !dist.contains_key(&n) {
                        dist.insert(n, d + 1);
                        queue.push_back(n);
                    }
                }
            }
        }
        dist
    }

    #[test]
    fn step_down_starts_at_mountains_and_only_shortcuts_upwards() {
        let (mut ours, mut exact, mut mountains) = (0u64, 0u64, 0);
        for (seed, gx, gz) in [
            (1337, 0, 0),
            (1337, 300, -200),
            (7, -400, 100),
            (7, 200, 500),
        ] {
            let region = stepped(seed, gx, gz);
            let distances = land_distance_to_mountain(&region);
            for (x, z, p) in region.iter() {
                if !p.is_land() {
                    assert_eq!(p.biome_altitude, 0);
                    continue;
                }
                if p.mountain {
                    assert_eq!(p.biome_altitude, MOUNTAIN_LEVEL);
                    mountains += 1;
                    continue;
                }
                assert!(
                    p.biome_altitude < MOUNTAIN_LEVEL,
                    "({x}, {z}) is mountain level but not a mountain"
                );
                // Free steps only ever keep levels *higher* than plain distance (over land) would.
                if let Some(&d) = distances.get(&(x, z)) {
                    let plain = (MOUNTAIN_LEVEL as i32 - d).max(0) as u8;
                    assert!(
                        p.biome_altitude >= plain,
                        "({x}, {z}): {} < {plain}",
                        p.biome_altitude
                    );
                    ours += p.biome_altitude as u64;
                    exact += plain as u64;
                }
            }
        }
        assert!(mountains > 0, "test regions have no mountains");
        assert!(ours > exact, "no free steps were taken");
    }

    #[test]
    fn step_down_neighbours_differ_by_at_most_one() {
        let region = stepped(1337, 0, 0);
        for (x, z, p) in region.iter().filter(|(_, _, p)| p.is_land() && !p.mountain) {
            for (dx, dz) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
                if let Some(q) = region
                    .at(x + dx, z + dz)
                    .filter(|q| q.is_land() && !q.mountain)
                {
                    // Both reached (non-zero) means they were set by the BFS in order.
                    if p.biome_altitude > 0 && q.biome_altitude > 0 {
                        assert!(
                            p.biome_altitude.abs_diff(q.biome_altitude) <= 1,
                            "({x}, {z})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn raise_lifts_only_lowlands() {
        let cell = Cell {
            centre: (0.0, 0.0),
            neighbour_centre: (1.0, 0.0),
            grid: (0, 0),
            f1: 0.0,
            f2: 1.0,
            hash: 0,
        };
        let mut region = Region::new(cell);
        // (base_land_height, starting level, land?) -> expected level
        let cases = [
            ((3, 0, true), 0),   // not inland enough
            ((4, 0, true), 4),   // Low -> Mid
            ((10, 2, true), 4),  // Low -> Mid
            ((11, 0, true), 8),  // Low -> High
            ((30, 3, true), 8),  // Low -> High
            ((11, 5, true), 5),  // already Mid: untouched
            ((15, 9, true), 9),  // already High: untouched
            ((20, 0, false), 0), // ocean: untouched
        ];
        for (i, ((base, level, land), _)) in cases.iter().enumerate() {
            let p = region.insert(i as i32, 0);
            p.base_land_height = *base;
            p.biome_altitude = *level;
            p.terrain = if *land {
                Terrain::Land
            } else {
                Terrain::Ocean(Ocean::Shelf)
            };
        }
        raise_lowlands(&mut region);
        for (i, (input, expected)) in cases.iter().enumerate() {
            assert_eq!(
                region.at(i as i32, 0).unwrap().biome_altitude,
                *expected,
                "case {input:?}"
            );
        }
    }

    #[test]
    fn same_region_same_altitudes() {
        let generator = RegionGenerator::new(1337);
        let cell = generator.sample_cell(100, 100);
        let (a, b) = (
            generator.snapshot(cell, Task::AnnotateBiomeAltitude),
            generator.snapshot(cell, Task::AnnotateBiomeAltitude),
        );
        for ((x, z, p), (_, _, q)) in a.iter().zip(b.iter()) {
            assert_eq!(p.biome_altitude, q.biome_altitude, "({x}, {z})");
        }
    }
}
