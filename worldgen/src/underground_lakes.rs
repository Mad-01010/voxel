//! Caves with lakes in them: under the mountains' lakes and the ice sheets, flat hollows round
//! sea level, up to 28 high (TFC's `BiomeNoise.undergroundLakes`). Must not depend on chunks or
//! blocks: like [`crate::cenotes`], it only says how open a cell is ([`crate::hollow`]).
//!
//! In a column the hollow is `height` blocks up and down from its `centre`. Where a slow noise is
//! near its extremes there's none, which leaves pillars and walls between one cave and the next.
//! The aquifers fill them with water up to sea level, most often.

use crate::{
    biome::Biome,
    biome_noise::{SEA_LEVEL, clamped_map, jf, simplex},
    noise::Noise2D,
};

/// How far over or under sea level the middle of a hollow is, at most.
const CENTRE_RANGE: f64 = 4.0;

/// Whether a biome has them: the ones TFC gives `carving(BiomeNoise::undergroundLakes)`.
///
/// * `biome`: The biome.
pub fn has_underground_lakes(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        MountainLake
            | OldMountainLake
            | OceanicMountainLake
            | VolcanicMountainLake
            | VolcanicOceanicMountainLake
            | PlateauLake
            | SubglacialLake
    )
}

/// A world's underground lakes.
pub struct UndergroundLakes {
    /// Near 0 in the caves, far from it in the walls between them.
    blobs: Box<dyn Noise2D>,
    /// How far up and down they reach.
    depth: Box<dyn Noise2D>,
    /// The y of their middles.
    centre: Box<dyn Noise2D>,
}

impl UndergroundLakes {
    /// The underground lakes of a world.
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            blobs: simplex(seed, 1).spread(jf(0.04)).abs().boxed(),
            depth: simplex(seed, 2)
                .octaves(4)
                .scaled(2.0, 18.0)
                .spread(jf(0.2))
                .boxed(),
            centre: simplex(seed, 3)
                .octaves(2)
                .spread(jf(0.06))
                .scaled(SEA_LEVEL - CENTRE_RANGE, SEA_LEVEL + CENTRE_RANGE)
                .boxed(),
        }
    }

    /// What one column has of them (TFC's `setColumn`).
    ///
    /// * `x`, `z`: The column, in blocks.
    pub fn column(&self, x: i32, z: i32) -> LakeColumn {
        let (x, z) = (f64::from(x), f64::from(z));
        let inside = clamped_map(self.blobs.get(x, z), jf(0.4), jf(0.7), 1.0, 0.0);
        LakeColumn {
            centre: self.centre.get(x, z),
            height: inside * self.depth.get(x, z),
        }
    }
}

/// The hollow of an underground lake in one column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LakeColumn {
    /// The y of its middle.
    centre: f64,
    /// How far it reaches up and down from there.
    height: f64,
}

impl LakeColumn {
    /// How open the column is at a height, from 0 for solid rock to 1 (TFC's `noise`).
    ///
    /// * `y`: The height (TFC y).
    pub fn noise(&self, y: i32) -> f64 {
        let off = (self.centre - f64::from(y)).abs();
        (jf(0.2) + jf(0.05) * (self.height - off)).clamp(0.0, 1.0)
    }

    /// The lowest y its noise isn't 0 at.
    pub fn lowest(&self) -> i32 {
        (self.centre - self.height - 4.0).floor() as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TFC's own `undergroundLakes`, compiled and run for seed 42: 20 000 random cells agreed to
    /// 2e-6.
    #[test]
    fn underground_lakes_match_tfcs() {
        let lakes = UndergroundLakes::new(42);
        for (x, z, y, noise) in [
            (-8835, 4808, 77, 0.05848),
            (17810, -12381, 74, 0.27958),
            (9886, -16067, 57, 0.38105),
            (2148, -6459, 70, 0.0),
            (2119, 13978, 74, 0.34526),
            (6958, 4253, 77, 0.01117),
            (2563, -11221, 76, 0.12002),
            (13706, -1965, 61, 0.59155),
            (-13955, -14134, 71, 0.37445),
        ] {
            let ours = lakes.column(x, z).noise(y);
            assert!((ours - noise).abs() < 1e-5, "{x}, {z}, {y}: {ours}");
        }
    }

    #[test]
    fn a_hollow_is_open_round_its_middle_only() {
        let column = LakeColumn {
            centre: 60.0,
            height: 12.0,
        };
        // Open from 0.4 up: 4 short of its height.
        let open: Vec<i32> = (30..90).filter(|&y| column.noise(y) >= 0.41).collect();
        assert_eq!((open[0], open[open.len() - 1]), (53, 67));
        assert_eq!(column.noise(column.lowest() - 1), 0.0);
        assert!(column.noise(column.lowest() + 1) > 0.0);
    }
}
