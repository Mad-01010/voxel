//! A column's terrain height: each biome's own height, weighted by how much of the
//! column it has. The first half of TFC's `ChunkHeightFiller.sampleColumnHeightAndBiome`
//! (shores, rivers and volcanoes come later).

use std::sync::OnceLock;

use crate::{biome::Biome, biome_noise::height_noise, blend::BiomeWeights, noise::Noise2D};

/// How many biomes there are: one past the last variant's number.
///
/// Fieldless enums number their variants from 0 in order, so `biome as usize` is an
/// index into a list with one slot per biome. If a biome is ever added after
/// `StoneCircles`, this must change to name the new last one.
const BIOME_COUNT: usize = Biome::StoneCircles as usize + 1;

/// Every biome's height function for one world seed, each built the first time it's
/// needed and kept after that.
///
/// Shared by reference between threads: [`OnceLock`] makes the first-use building safe,
/// and every noise is `Send + Sync`.
pub struct BiomeHeights {
    /// The world seed every height function is built from.
    seed: u64,
    /// One slot per biome, indexed by `biome as usize`.
    noises: Vec<OnceLock<Box<dyn Noise2D>>>,
}

impl BiomeHeights {
    /// Creates the set for a world seed. Nothing is built until it's used.
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            noises: (0..BIOME_COUNT).map(|_| OnceLock::new()).collect(),
        }
    }

    /// The height function for a biome, building it if this is the first time.
    pub fn noise(&self, biome: Biome) -> &dyn Noise2D {
        self.noises[biome as usize]
            .get_or_init(|| height_noise(biome, self.seed))
            .as_ref()
    }

    /// The height of the terrain at block column `(x, z)`: each biome's height there,
    /// weighted by its share of the column.
    ///
    /// * `weights`: The column's blended biome weights, adding up to 1.
    /// * `x`, `z`: The column, in blocks.
    pub fn column_height(&self, weights: &BiomeWeights, x: i32, z: i32) -> f64 {
        let (fx, fz) = (x as f64, z as f64);
        weights
            .iter()
            .filter(|&(_, weight)| weight != 0.0)
            .map(|(biome, weight)| self.noise(biome).get(fx, fz) * weight)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::biome_noise::SEA_LEVEL;

    fn weights(entries: &[(Biome, f64)]) -> BiomeWeights {
        let mut w = BiomeWeights::default();
        for &(b, x) in entries {
            w.add(b, x);
        }
        w
    }

    #[test]
    fn biome_count_covers_every_biome() {
        assert_eq!(Biome::Ocean as usize, 0, "the first biome is slot 0");
        assert!(Biome::StoneCircles as usize == BIOME_COUNT - 1);
    }

    #[test]
    fn one_biome_gives_exactly_its_own_height() {
        let heights = BiomeHeights::new(42);
        let w = weights(&[(Biome::Hills, 1.0)]);
        let expected = height_noise(Biome::Hills, 42).get(10.0, -20.0);
        assert_eq!(heights.column_height(&w, 10, -20), expected);
    }

    #[test]
    fn mixed_biomes_give_the_weighted_average() {
        let heights = BiomeHeights::new(42);
        let w = weights(&[(Biome::RockyShores, 0.25), (Biome::CoastalDunes, 0.75)]);
        // Both are constants: -15 and 0 relative to sea level.
        let expected = SEA_LEVEL + 0.25 * -15.0;
        assert!((heights.column_height(&w, 0, 0) - expected).abs() < 1e-9);
    }

    #[test]
    fn a_noise_is_built_once_and_reused() {
        let heights = BiomeHeights::new(42);
        let first = heights.noise(Biome::Mountains) as *const dyn Noise2D;
        let second = heights.noise(Biome::Mountains) as *const dyn Noise2D;
        assert!(
            std::ptr::addr_eq(first, second),
            "the second call built a new one"
        );
    }

    #[test]
    fn heights_can_be_shared_between_threads() {
        fn assert_sync<T: Send + Sync>() {}
        assert_sync::<BiomeHeights>();

        let heights = BiomeHeights::new(42);
        let w = weights(&[(Biome::Mountains, 1.0)]);
        let expected = heights.column_height(&w, 5, 5);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| assert_eq!(heights.column_height(&w, 5, 5), expected));
            }
        });
    }
}
