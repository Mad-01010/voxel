//! Cenotes: deep, steep sinkholes joined by tunnels, under the cenote and extreme doline
//! biomes (TFC's `BiomeNoise.cenotes`, after Yucatán's). Must not depend on chunks or blocks:
//! it only says which cells are open.
//!
//! Every other biome is a height: solid up to it, open above. These also have a 3D noise,
//! which says for any cell under the ground how open it is (TFC's `BiomeNoiseSampler.noise`):
//!
//! - **Chambers**: one in about half the cells of a cellular noise, round its centre. A chamber
//!   widens from a point near the surface to its full width a third of the way down, then stays
//!   that wide to its floor. The point is up to 10 blocks over or under the surface, so some
//!   open to the sky as a wide hole, some as a narrow one, and some are sealed.
//! - **Tunnels**: along the lines where a noise crosses zero, 10 to 35 under the surface.
//!
//! Where biomes blend, so does the noise, by weight; shores, rivers and volcanoes then have
//! their say ([`crate::hollow`]). The aquifers fill them ([`crate::aquifer`]): with the
//! column's own water, below sea level, but in the deepest.

use crate::{
    biome::Biome,
    biome_noise::{SEA_LEVEL, clamped_map, jf, simplex},
    noise::{Noise2D, OpenSimplex2D},
    volcano::cells::{Cellular, DEFAULT_JITTER},
};

/// How deep the tallest chamber is, in blocks.
const CHAMBER_HEIGHT: f64 = 45.0;

/// How far under the ground its openings reach, at most: a chamber's depth plus how far its
/// top can be under the surface, and a block for rounding.
const REACH: i32 = 56;

/// How far a tunnel's noise may be from 0.
const TUNNEL_WIDTH: f64 = 0.15;

/// Whether a biome has cenotes: the ones TFC gives `carving(BiomeNoise::cenotes)`.
///
/// * `biome`: The biome.
pub fn has_cenotes(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        CenotePlains
            | CenoteHills
            | CenoteRollingHills
            | CenoteCanyons
            | CenoteHighlands
            | CenotePlateau
            | ExtremeDolinePlateau
            | ExtremeDolineMountains
    )
}

/// A world's cenotes.
pub struct Cenotes {
    /// Which cell a column is in: one chamber a cell.
    cells: Cellular,
    /// How far over the surface a chamber's top is.
    opening: OpenSimplex2D,
    /// The noise whose zeroes are the tunnels.
    tunnels: Box<dyn Noise2D>,
    /// How far over the surface they run (always under it).
    tunnel_height: Box<dyn Noise2D>,
    /// How open their middles are: wider where it's more.
    tunnel_size: OpenSimplex2D,
    /// Roughens the chambers' walls, in 3D.
    walls: OpenSimplex2D,
}

impl Cenotes {
    /// The cenotes of a world.
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            cells: Cellular::with(seed.wrapping_add(432), DEFAULT_JITTER, 2).spread_f64(0.012),
            opening: simplex(seed, 1432)
                .octaves(2)
                .spread(0.04)
                .scaled(-10.0, 10.0),
            tunnels: simplex(seed, 1112).octaves(3).abs().spread(0.05).boxed(),
            tunnel_height: simplex(seed, 41)
                .octaves(3)
                .spread(0.05)
                .scaled(-10.0, -35.0)
                .boxed(),
            tunnel_size: simplex(seed, 331).octaves(2).spread(0.07).scaled(5.0, 12.0),
            walls: simplex(seed, 0).improved_xz().octaves(2).spread(jf(0.1)),
        }
    }

    /// What one column has of a biome's cenotes (TFC's `setColumn`).
    ///
    /// * `x`, `z`: The column, in blocks.
    /// * `surface`: The biome's own height there, before any blending.
    ///
    /// Returns the column, or `None` if nothing is open anywhere in it.
    pub fn column(&self, x: i32, z: i32, surface: f64) -> Option<CenoteColumn<'_>> {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let cell = self.cells.cell(fx, fz);
        let chamber = (cell.noise > 0.0)
            .then(|| {
                // Smaller on low ground, where the sea would fill them.
                let scale = (cell.noise * 0.4 + 0.6)
                    * clamped_map(surface, SEA_LEVEL, SEA_LEVEL + 30.0, 0.4, 1.0);
                let radius = 0.05 * scale;
                // Pushed out near the cell's edge, so no chamber is cut off by it.
                let distance = cell.f1 + clamped_map(cell.f2 - cell.f1, 0.0, 0.1, radius, 0.0);
                (distance, radius, scale)
            })
            .filter(|&(distance, radius, _)| distance < radius)
            .map(|(distance, radius, scale)| Chamber {
                distance,
                radius,
                height: scale * CHAMBER_HEIGHT,
                top: self.opening.get(fx, fz) + surface,
            });
        let off = self.tunnels.get(fx, fz);
        let tunnel = (off < TUNNEL_WIDTH).then(|| Tunnel {
            height: surface + self.tunnel_height.get(fx, fz),
            openness: clamped_map(off, 0.0, TUNNEL_WIDTH, 1.0, 0.0) * self.tunnel_size.get(fx, fz),
        });
        (chamber.is_some() || tunnel.is_some()).then_some(CenoteColumn {
            walls: &self.walls,
            x: fx,
            z: fz,
            surface,
            chamber,
            tunnel,
        })
    }
}

/// The part of a chamber over one column.
#[derive(Clone, Copy, Debug)]
struct Chamber {
    /// How far the column is from the middle, squared, in cells.
    distance: f64,
    /// How wide it is at its widest, as `distance`.
    radius: f64,
    /// How tall it is, in blocks.
    height: f64,
    /// The y of its top.
    top: f64,
}

/// The part of a tunnel under one column.
#[derive(Clone, Copy, Debug)]
struct Tunnel {
    /// The y of its middle.
    height: f64,
    /// How open its middle is.
    openness: f64,
}

/// One biome's cenotes in one column.
pub struct CenoteColumn<'a> {
    walls: &'a OpenSimplex2D,
    x: f64,
    z: f64,
    surface: f64,
    chamber: Option<Chamber>,
    tunnel: Option<Tunnel>,
}

impl CenoteColumn<'_> {
    /// How open the column is at a height: 0 for solid rock (TFC's `noise`).
    ///
    /// * `y`: The height (TFC y).
    pub fn noise(&self, y: i32) -> f64 {
        let fy = f64::from(y);
        let chamber = self.chamber.map_or(0.0, |c| {
            let depth = (c.top - fy).max(0.0);
            let radius = if depth < c.height / 3.0 {
                c.radius * 3.0 * depth / c.height
            } else {
                clamped_map(depth, 0.9 * c.height, c.height, c.radius, 0.0)
            };
            100.0 * (radius - c.distance) + 2.0 * self.walls.get_3d(self.x, fy, self.z)
        });
        let tunnel = self.tunnel.map_or(0.0, |t| {
            clamped_map((fy - t.height).abs(), 0.0, 5.0, 1.0, 0.0) * t.openness
        });
        chamber + tunnel
    }

    /// A y it's all solid under.
    pub fn lowest(&self) -> i32 {
        self.surface.floor() as i32 - REACH
    }
}

#[cfg(test)]
impl Cenotes {
    /// A column in the middle of a chamber, over ground 90 high, for tests.
    pub(crate) fn a_chamber(&self) -> CenoteColumn<'_> {
        (0..400)
            .flat_map(|x| (0..400).map(move |z| (x, z)))
            .filter_map(|(x, z)| self.column(x, z, 90.0))
            .find(|c| {
                c.chamber
                    .is_some_and(|c| c.distance < 0.002 && c.top > 95.0)
            })
            .expect("a chamber near the origin")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Columns of TFC's own `cenotes`, compiled and run for seed 42: of the 553 860 cells of
    /// some 9 000 random columns, one differed (the noise agreed to 5e-3). The noise 5, 15 and
    /// 25 under the surface, and how many cells are open.
    #[test]
    fn cenotes_match_tfcs() {
        let cenotes = Cenotes::new(42);
        for (x, z, surface, noises, open) in [
            (1152, 16881, 72.52821, [1.18386, 3.81368, -1.63886], 18),
            (-5284, -4770, 67.54309, [1.49786, 0.33275, 0.62744], 26),
            (-262, 9273, 90.06866, [-0.40715, 2.61822, 2.69640], 29),
            (-15354, 7641, 92.83263, [1.08700, 4.35546, 3.94907], 47),
        ] {
            let column = cenotes.column(x, z, surface).unwrap();
            let top = surface.floor() as i32;
            for (depth, noise) in [5, 15, 25].into_iter().zip(noises) {
                let ours = column.noise(top - depth);
                assert!(
                    (ours - noise).abs() < 6e-3,
                    "{x}, {z}, {depth} down: {ours}"
                );
            }
            let ours = (0..60).filter(|d| column.noise(top - d) >= 0.4).count();
            assert_eq!(ours, open, "{x}, {z}");
        }
    }
}
