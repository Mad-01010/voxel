//! Smoothing single-cell bumps out of a border (TFC's `SmoothLayer`).

use super::Neighbours;
use crate::{biome::Biome, rng::Rng};

/// Removes one-cell notches and spikes along borders.
///
/// Looks at the two opposite pairs of neighbours (west and east, north and south):
/// - If exactly one pair matches, the cell takes that pair's biome, filling a notch or
///   shaving a spike.
/// - If both pairs match, it takes one of the two at random.
/// - If neither matches, it's left alone.
///
/// * `rng`: The cell's random numbers.
/// * `n`: The cell and its neighbours.
pub fn smooth(rng: &mut Rng, n: Neighbours) -> Biome {
    let _ = (rng, n);
    todo!("fill notches from a matching pair of neighbours")
}

#[cfg(test)]
mod tests {
    use super::*;
    use Biome::{Hills as H, Mountains as M, Ocean as O, Plains as P};

    fn around(north: Biome, east: Biome, south: Biome, west: Biome, center: Biome) -> Neighbours {
        Neighbours {
            north,
            east,
            south,
            west,
            center,
        }
    }

    #[test]
    fn a_cell_with_no_matching_pair_is_left_alone() {
        assert_eq!(smooth(&mut Rng::new(0), around(P, H, M, O, P)), P);
    }

    #[test]
    fn a_matching_west_east_pair_fills_the_cell() {
        // A one-cell notch of hills in a band of plains running along x.
        assert_eq!(smooth(&mut Rng::new(0), around(O, P, M, P, H)), P);
    }

    #[test]
    fn a_matching_north_south_pair_fills_the_cell() {
        assert_eq!(smooth(&mut Rng::new(0), around(P, O, P, M, H)), P);
    }

    #[test]
    fn two_matching_pairs_pick_one_of_them() {
        let mut seen = std::collections::HashSet::new();
        for seed in 0..32 {
            seen.insert(smooth(&mut Rng::new(seed), around(P, H, P, H, O)));
        }
        assert_eq!(
            seen,
            [P, H].into(),
            "both pairs should win sometimes, and nothing else"
        );
    }
}
