//! Task 12: small island chains out in the ocean.
//!
//! Each chain is a short random walk: start somewhere in open ocean, turn that spot into
//! island land, hop a few grid points in a random direction, repeat. The hops are small
//! and random, so chains come out as loose, wandering clusters, a bit like the Azores.
//!
//! From TFC's `AddIslands`. (TFC also scales the chance by `continentFactor`, which is only
//! below 1 with the "finite continents" world setting, so it's left out.)

use super::{Ocean, Point, Region, RegionGenerator, Task, Terrain};
use crate::rng::Rng;

/// Attempts at starting a chain.
pub const ATTEMPTS: u32 = 130;
/// Stop after this many chains.
pub const MAX_CHAINS: u32 = 15;
/// Islands per chain, at most.
pub const CHAIN_LENGTH: u32 = 12;

/// One random hop: `(dx, dz)`, each `below(4) - below(4)`, so in `-3..=3` with 0 the most likely.
///
/// Make exactly four rolls in this order: x's first, x's second, z's first, z's second.
/// (Rust evaluates `a() - b()` left to right, so `rng.below(4) as i32 - rng.below(4) as i32`
/// rolls the `+` one first.)
pub fn random_hop(rng: &mut Rng) -> (i32, i32) {
    (
        rng.below(4) as i32 - rng.below(4) as i32,
        rng.below(4) as i32 - rng.below(4) as i32,
    )
}

/// Can a chain start here? Ocean but not `Ocean(Reef)`, not `shore`, and far from the region
/// edge: TFC's distance to edge `> 2`, which is ours `> 3`.
///
/// (TFC lets chains start on a reef. Excluding it here matches `can_continue`, so barrier
/// islands never get buried under a volcanic one.)
///
/// The edge rule is the usual seamlessness one: an island right at the border could end up
/// next to land in the neighbouring region we can't see.
pub fn can_start(point: &Point) -> bool {
    !point.is_land()
        && point.terrain != Terrain::Ocean(Ocean::Reef)
        && !point.shore
        && point.distance_to_edge > 3
} // Can a chain keep going onto this point (`None` if the hop left the cell)?
///
/// No if: it's outside the cell; it's land that *isn't* an island (the chain has reached the
/// mainland); it's within the edge margin (ours `<= 3`); or it's `Ocean(Reef)` (don't bury
/// barrier islands). Landing on one of the chain's own islands is fine: it just carries on.
pub fn can_continue(point: Option<&Point>) -> bool {
    match point {
        // The hop left the cell.
        None => false,
        // Reached the mainland (land that isn't one of our islands).
        Some(p) if p.is_land() && !p.island => false,
        // Anything else: ocean, or one of the chain's own islands.
        Some(p) => p.distance_to_edge > 3 && p.terrain != Terrain::Ocean(Ocean::Reef),
    }
}
/// Places the chains.
///
/// ```text
/// rng = generator.rng(region, Task::AddIslands)
/// chains = 0
/// up to ATTEMPTS times, stopping once chains == MAX_CHAINS:
///     pos = region.random_position(rng); skip if not in the cell, or not can_start
///     up to CHAIN_LENGTH times:
///         make pos an island: terrain = Land, island = true,
///                             distance_to_ocean = 2   (TFC sets 1; ours is +1 on land)
///         pos = pos + random_hop(rng)
///         stop this chain if !can_continue(region.at(pos))
///     chains += 1   (even if the chain stopped early)
/// ```
///
/// Setting `distance_to_ocean` by hand is a patch: the distance tasks ran before this one,
/// so new islands would otherwise read as far inland. 2 means "small island" to later tasks.
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    let mut rng = generator.rng(region, Task::AddIslands);
    let mut chains = 0;
    for _ in 0..ATTEMPTS {
        if chains >= MAX_CHAINS {
            break;
        }

        let mut pos = region.random_position(&mut rng);
        match region.at(pos.0, pos.1) {
            Some(p) if can_start(p) => {}
            _ => continue,
        }

        for _ in 0..CHAIN_LENGTH {
            if let Some(p) = region.at_mut(pos.0, pos.1) {
                p.terrain = Terrain::Land;
                p.island = true;
                p.distance_to_ocean = 2;
            }

            let (dx, dz) = random_hop(&mut rng);
            pos = (pos.0 + dx, pos.1 + dz);

            if !can_continue(region.at(pos.0, pos.1)) {
                break;
            }
        }

        chains += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hops_are_small_and_centred() {
        let mut rng = Rng::new(5);
        let mut counts = [[0u32; 7]; 2];
        for _ in 0..16_000 {
            let (dx, dz) = random_hop(&mut rng);
            assert!((-3..=3).contains(&dx) && (-3..=3).contains(&dz));
            counts[0][(dx + 3) as usize] += 1;
            counts[1][(dz + 3) as usize] += 1;
        }
        // below(4) - below(4) is 0 a quarter of the time, and +/-3 a sixteenth each.
        for axis in counts {
            assert!(
                (3_600..4_400).contains(&axis[3]),
                "0 came up {} times",
                axis[3]
            );
            assert!((700..1_300).contains(&axis[0]) && (700..1_300).contains(&axis[6]));
        }
    }

    #[test]
    fn hops_use_four_rolls() {
        let (mut a, mut b) = (Rng::new(9), Rng::new(9));
        random_hop(&mut a);
        for _ in 0..4 {
            b.below(4);
        }
        assert_eq!(
            a.next_u64(),
            b.next_u64(),
            "random_hop should make exactly four rolls"
        );
    }

    fn point(f: impl FnOnce(&mut Point)) -> Point {
        let mut p = Point {
            distance_to_edge: 10,
            terrain: Terrain::Ocean(Ocean::AbyssalPlain),
            ..Point::default()
        };
        f(&mut p);
        p
    }

    #[test]
    fn where_chains_can_start() {
        assert!(can_start(&point(|_| {})));
        assert!(can_start(&point(
            |p| p.terrain = Terrain::Ocean(Ocean::Shelf)
        )));
        assert!(!can_start(&point(|p| p.terrain = Terrain::Land)));
        assert!(!can_start(&point(|p| p.shore = true)));
        assert!(!can_start(&point(|p| p.distance_to_edge = 3)));
        assert!(can_start(&point(|p| p.distance_to_edge = 4)));
        assert!(!can_start(&point(
            |p| p.terrain = Terrain::Ocean(Ocean::Reef)
        )));
    }

    #[test]
    fn where_chains_can_continue() {
        assert!(can_continue(Some(&point(|_| {}))));
        assert!(!can_continue(None), "left the cell");
        assert!(
            !can_continue(Some(&point(|p| p.terrain = Terrain::Land))),
            "hit the mainland"
        );
        assert!(
            can_continue(Some(&point(|p| {
                p.terrain = Terrain::Land;
                p.island = true;
            }))),
            "own island"
        );
        assert!(!can_continue(Some(&point(|p| p.distance_to_edge = 3))));
        assert!(!can_continue(Some(&point(
            |p| p.terrain = Terrain::Ocean(Ocean::Reef)
        ))));
        assert!(
            can_continue(Some(&point(|p| p.shore = true))),
            "shore is fine mid-chain"
        );
    }

    #[test]
    fn islands_appear_only_in_open_ocean() {
        let generator = RegionGenerator::new(1337);
        let mut total = 0;
        for i in 0..10 {
            let cell = generator.sample_cell(i * 150 - 700, i * -90 + 300);
            let before = generator.snapshot(cell, Task::AddMountains);
            let after = generator.snapshot(cell, Task::AddIslands);
            for (gx, gz, p) in after.iter() {
                let was = before.at(gx, gz).unwrap();
                if p.island {
                    total += 1;
                    assert!(p.is_land() && p.distance_to_ocean == 2, "({gx}, {gz})");
                    assert!(!was.is_land(), "island on existing land at ({gx}, {gz})");
                    assert_ne!(was.terrain, Terrain::Ocean(Ocean::Reef));
                    assert!(p.distance_to_edge > 3);
                } else {
                    assert_eq!(p.terrain, was.terrain, "non-island changed at ({gx}, {gz})");
                }
            }
        }
        assert!(total > 0, "no islands in 10 regions");
    }

    #[test]
    fn same_region_same_islands() {
        let generator = RegionGenerator::new(1337);
        let cell = generator.sample_cell(-200, 650);
        let (a, b) = (
            generator.snapshot(cell, Task::AddIslands),
            generator.snapshot(cell, Task::AddIslands),
        );
        for ((x, z, p), (_, _, q)) in a.iter().zip(b.iter()) {
            assert_eq!(p.island, q.island, "({x}, {z})");
        }
    }
}
