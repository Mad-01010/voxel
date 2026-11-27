//! Doubling a layer's resolution (TFC's `ZoomLayer.NORMAL`).

use super::{BiomeArea, Layer, cell_rng};
use crate::{biome::Biome, rng::Rng};

/// Doubles the resolution of the layer below: each parent cell becomes a 2x2 block of
/// cells half the size.
///
/// A child copies its parent where the parent's neighbourhood agrees, and picks
/// between neighbouring parents where it doesn't, so borders gain random wiggles at
/// every zoom instead of staying blocky.
pub struct ZoomLayer {
    /// This layer's seed.
    pub seed: u64,
    /// The layer it zooms in on.
    pub parent: Box<dyn Layer>,
}

/// Picks a child's biome from the four parents around it (TFC's `NORMAL` zoom): the
/// biome that appears most often, with ties between pairs broken in a fixed order, and
/// a random pick when all four differ.
///
/// * `rng`: The random numbers for the 2x2 block.
/// * `first`, `second`, `third`, `fourth`: The parents at (0, 0), (0, +1), (+1, 0) and
///   (+1, +1) relative to the child's own parent. That's TFC's order: z before x.
pub fn majority(rng: &mut Rng, first: Biome, second: Biome, third: Biome, fourth: Biome) -> Biome {
    let _ = (rng, first, second, third, fourth, choose2, choose4);
    todo!("TFC's NORMAL zoom choice")
}

/// One of two, at random.
fn choose2(rng: &mut Rng, a: Biome, b: Biome) -> Biome {
    if rng.next_bool() { a } else { b }
}

/// One of four, at random.
fn choose4(rng: &mut Rng, a: Biome, b: Biome, c: Biome, d: Biome) -> Biome {
    match rng.below(4) {
        0 => a,
        1 => b,
        2 => c,
        _ => d,
    }
}

impl Layer for ZoomLayer {
    /// Fills the area from the parent cells under it.
    ///
    /// A child at `(x, z)` has parent `(x >> 1, z >> 1)` (an arithmetic shift, so it
    /// floors for negatives too), and `(x & 1, z & 1)` says where it sits in its 2x2
    /// block. Children read their own parent and the parents just past it, at +1 on x
    /// and z, so ask the parent layer for every parent under the area plus one more on
    /// the far side of each axis.
    ///
    /// Every child of a parent uses the same random numbers:
    /// `cell_rng(self.seed, parent_x, parent_z)`. Then:
    /// - `(0, 0)`: the parent itself
    /// - `(0, 1)`: a random pick between the parent and the one at z + 1
    /// - `(1, 0)`: a random pick between the parent and the one at x + 1
    /// - `(1, 1)`: [`majority`] of the four, in the order (0, 0), (0, +1), (+1, 0), (+1, +1)
    fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> BiomeArea {
        let _ = (x0, z0, width, height, &self.parent, self.seed, cell_rng);
        todo!("zoom the parent area in by two")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layer::tests::FnLayer;
    use Biome::{Hills as H, Lake as L, Mountains as M, Plains as P};

    fn rng() -> Rng {
        Rng::new(1)
    }

    /// A zoom over a checkerboard of two biomes: every 2x2 block of parents has both.
    fn zoom_over(parent: impl Fn(i32, i32) -> Biome + Send + Sync + 'static) -> ZoomLayer {
        ZoomLayer {
            seed: 9,
            parent: Box::new(FnLayer(parent)),
        }
    }

    // ---- majority ----

    #[test]
    fn four_of_a_kind_wins() {
        assert_eq!(majority(&mut rng(), P, P, P, P), P);
    }

    #[test]
    fn three_of_a_kind_wins_wherever_the_odd_one_is() {
        assert_eq!(majority(&mut rng(), H, P, P, P), P);
        assert_eq!(majority(&mut rng(), P, H, P, P), P);
        assert_eq!(majority(&mut rng(), P, P, H, P), P);
        assert_eq!(majority(&mut rng(), P, P, P, H), P);
    }

    #[test]
    fn a_pair_beats_two_singles() {
        assert_eq!(majority(&mut rng(), P, P, H, M), P);
        assert_eq!(majority(&mut rng(), H, P, P, M), P);
        assert_eq!(majority(&mut rng(), H, M, P, P), P);
        assert_eq!(majority(&mut rng(), H, P, M, P), P);
    }

    #[test]
    fn two_pairs_and_all_different_pick_one_of_them() {
        for seed in 0..20 {
            let two_pairs = majority(&mut Rng::new(seed), P, H, P, H);
            assert!(two_pairs == P || two_pairs == H);
            let all = majority(&mut Rng::new(seed), P, H, M, L);
            assert!([P, H, M, L].contains(&all));
        }
    }

    // ---- the layer ----

    #[test]
    fn a_zoomed_area_is_the_size_asked_for() {
        let area = zoom_over(|_, _| P).area(-7, 3, 11, 6);
        assert_eq!((area.x0, area.z0, area.width, area.height), (-7, 3, 11, 6));
    }

    #[test]
    fn a_uniform_parent_stays_uniform() {
        let area = zoom_over(|_, _| H).area(-10, -10, 20, 20);
        for z in -10..10 {
            for x in -10..10 {
                assert_eq!(area.get(x, z), H);
            }
        }
    }

    #[test]
    fn even_children_copy_their_parent() {
        let parent = |x: i32, z: i32| if (x + z).rem_euclid(2) == 0 { P } else { H };
        let area = zoom_over(parent).area(-8, -8, 16, 16);
        for z in (-8..8).step_by(2) {
            for x in (-8..8).step_by(2) {
                assert_eq!(area.get(x, z), parent(x >> 1, z >> 1), "({x}, {z})");
            }
        }
    }

    #[test]
    fn children_only_take_biomes_from_their_own_2x2_parents() {
        // Every parent is a different biome-ish value, so a child picking a parent it
        // shouldn't would show.
        let parent = |x: i32, z: i32| [P, H, M, L][((x & 1) + 2 * (z & 1)) as usize];
        let area = zoom_over(parent).area(-6, -6, 12, 12);
        for z in -6..6 {
            for x in -6..6 {
                let (px, pz) = (x >> 1, z >> 1);
                let allowed = [
                    parent(px, pz),
                    parent(px + 1, pz),
                    parent(px, pz + 1),
                    parent(px + 1, pz + 1),
                ];
                assert!(allowed.contains(&area.get(x, z)), "({x}, {z})");
            }
        }
    }

    #[test]
    fn a_cell_is_the_same_whichever_area_it_is_computed_in() {
        let parent = |x: i32, z: i32| [P, H, M, L][(x * 7 + z * 3).rem_euclid(4) as usize];
        let layer = zoom_over(parent);
        let big = layer.area(-20, -20, 40, 40);
        // Odd and even starting corners both.
        for (x0, z0) in [(-5, -5), (-4, 3), (7, -2)] {
            let small = layer.area(x0, z0, 5, 6);
            for z in z0..z0 + 6 {
                for x in x0..x0 + 5 {
                    assert_eq!(
                        small.get(x, z),
                        big.get(x, z),
                        "({x}, {z}) from area at ({x0}, {z0})"
                    );
                }
            }
        }
    }
}
