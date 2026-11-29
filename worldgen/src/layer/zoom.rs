//! Doubling a layer's resolution (TFC's `ZoomLayer.NORMAL`).

use super::{Area, Layer, cell_rng};
use crate::{biome::Biome, rng::Rng};

/// Doubles the resolution of the layer below: each parent cell becomes a 2x2 block of
/// cells half the size.
///
/// A child copies its parent where the parent's neighbourhood agrees, and picks
/// between neighbouring parents where it doesn't, so borders gain random wiggles at
/// every zoom instead of staying blocky.
pub struct ZoomLayer<T = Biome> {
    /// This layer's seed.
    pub seed: u64,
    /// The layer it zooms in on.
    pub parent: Box<dyn Layer<T>>,
}

/// Picks a child's value from the four parents around it (TFC's `NORMAL` zoom): the
/// value that appears most often, with ties between pairs broken in a fixed order, and
/// a random pick when all four differ.
///
/// * `rng`: The random numbers for the 2x2 block.
/// * `first`, `second`, `third`, `fourth`: The parents at (0, 0), (0, +1), (+1, 0) and
///   (+1, +1) relative to the child's own parent. That's TFC's order: z before x.
pub fn majority<T: Copy + PartialEq>(rng: &mut Rng, first: T, second: T, third: T, fourth: T) -> T {
    if first == second {
        if first == third || third != fourth {
            first
        } else {
            choose2(rng, first, third)
        }
    } else if first == third {
        if second != fourth {
            first
        } else {
            choose2(rng, first, second)
        }
    } else if first == fourth {
        if second != third {
            first
        } else {
            choose2(rng, first, second)
        }
    } else if second == third || second == fourth {
        second
    } else if third == fourth {
        third
    } else {
        choose4(rng, first, second, third, fourth)
    }
}

/// One of two, at random.
fn choose2<T>(rng: &mut Rng, a: T, b: T) -> T {
    if rng.next_bool() { a } else { b }
}

/// One of four, at random.
fn choose4<T>(rng: &mut Rng, a: T, b: T, c: T, d: T) -> T {
    match rng.below(4) {
        0 => a,
        1 => b,
        2 => c,
        _ => d,
    }
}

impl<T: Copy + PartialEq + Send + Sync> Layer<T> for ZoomLayer<T> {
    fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> Area<T> {
        // The parents covering the area, plus one more on the far side of each axis,
        // since a child at an odd position also reads the next parent along.
        let (px0, pz0) = (x0 >> 1, z0 >> 1);
        let pwidth = (((x0 + width as i32 - 1) >> 1) - px0 + 2) as usize;
        let pheight = (((z0 + height as i32 - 1) >> 1) - pz0 + 2) as usize;
        let parent = self.parent.area(px0, pz0, pwidth, pheight);

        Area::from_fn(x0, z0, width, height, |x, z| {
            let (px, pz) = (x >> 1, z >> 1);
            let north_west = parent.get(px, pz);
            // Seeded by the PARENT's position: the 2x2 children share one sequence, as in TFC.
            let mut rng = cell_rng(self.seed, px, pz);
            match (x & 1, z & 1) {
                (0, 0) => north_west,
                (0, _) => choose2(&mut rng, north_west, parent.get(px, pz + 1)),
                (_, 0) => choose2(&mut rng, north_west, parent.get(px + 1, pz)),
                _ => majority(
                    &mut rng,
                    north_west,
                    parent.get(px, pz + 1),
                    parent.get(px + 1, pz),
                    parent.get(px + 1, pz + 1),
                ),
            }
        })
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
