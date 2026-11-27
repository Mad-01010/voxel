//! Jittered-grid Voronoi ("cellular" / Worley) noise.
//!
//! Space is cut into a square grid of `cell_size` units. Every grid square
//! `(xi, zi)` owns exactly one *feature point*: its integer corner, pushed in
//! a random direction by `jitter` grid units. The direction comes from hashing
//! `(seed, xi, zi)`, so the same square always produces the same point and
//! nothing ever has to be stored.
//!
//! To find which cell a position belongs to, look at the feature points of
//! the grid squares around it, keep the closest (F1) and second closest (F2).
//!
//! Modelled on TerraFirmaCraft's `Cellular2D` (EUPL-1.2).

/// The result of one cellular lookup.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    /// Feature point of the nearest cell, in world units. This is the cell's identity.
    pub centre: (f64, f64),
    /// Feature point of the second-nearest cell, in world units (the "neighbour plate").
    pub neighbour_centre: (f64, f64),
    /// Grid square that owns the nearest feature point (before jitter).
    pub grid: (i32, i32),
    /// Distance to the nearest feature point, in *grid* units (not world units).
    pub f1: f64,
    /// Distance to the second-nearest feature point, in grid units.
    pub f2: f64,
    /// Hash of the winning grid square. A stable random number per cell.
    pub hash: u32,
}

impl Cell {
    /// A per-cell random value in `[-1, 1]`, e.g. for plate velocity or region seeds.
    pub fn value(&self) -> f64 {
        self.hash as f64 / u32::MAX as f64 * 2.0 - 1.0
    }

    /// ~0 on a cell border, grows towards the middle of the cell.
    pub fn edge_distance(&self) -> f64 {
        self.f2 - self.f1
    }
}

#[derive(Debug, Clone)]
pub struct Cellular2D {
    seed: u32,
    /// How far (in grid units) each feature point is pushed from its grid corner.
    /// TFC uses 0.437. At 0 you get a plain square grid.
    jitter: f64,
    /// Size of one grid square in world units (TFC calls the inverse "frequency" / spread).
    cell_size: f64,
    /// How many squares to search in each direction: 1 => 3x3, 2 => 5x5.
    search_radius: i32,
}

impl Cellular2D {
    pub fn new(seed: u32) -> Self {
        Self {
            seed,
            jitter: 0.437,
            cell_size: 1.0,
            search_radius: 2,
        }
    }

    pub fn with_jitter(mut self, jitter: f64) -> Self {
        self.jitter = jitter;
        self
    }

    pub fn with_cell_size(mut self, cell_size: f64) -> Self {
        self.cell_size = cell_size;
        self
    }

    pub fn with_search_radius(mut self, radius: i32) -> Self {
        self.search_radius = radius;
        self
    }

    pub fn jitter(&self) -> f64 {
        self.jitter
    }

    pub fn cell_size(&self) -> f64 {
        self.cell_size
    }

    /// Hashes a grid square into a well-mixed `u32`.
    ///
    /// Deterministic in `(seed, xi, zi)`: neighbouring squares and different seeds
    /// give unrelated outputs, and swapping `xi` and `zi` gives a different hash.
    ///
    /// Each coordinate is multiplied by its own large odd constant (the primes TFC
    /// uses) and XORed with a scrambled seed. Then a finaliser (alternating
    /// xor-shifts and multiplies, as in the "lowbias32" mixer) spreads every input
    /// bit across every output bit. All arithmetic wraps on purpose.
    pub fn hash(&self, xi: i32, zi: i32) -> u32 {
        let mut h = (xi as u32).wrapping_mul(501125321)
            ^ (zi as u32).wrapping_mul(1136930381)
            ^ self.seed.wrapping_mul(0x9E3779B9);
        h ^= h >> 16;
        h = h.wrapping_mul(0x7feb352d);
        h ^= h >> 15;
        h = h.wrapping_mul(0x846ca68b);
        h ^= h >> 16;
        h
    }

    /// Returns the feature point owned by grid square `(xi, zi)`, in grid units,
    /// together with the square's hash.
    ///
    /// The point sits exactly `jitter` units from the integer corner `(xi, zi)`,
    /// in a direction chosen by the hash.
    pub fn feature_point(&self, xi: i32, zi: i32) -> (f64, f64, u32) {
        let h = self.hash(xi, zi);
        let frac = h as f64 / u32::MAX as f64;
        let angle = frac * std::f64::consts::TAU;

        let px = xi as f64 + angle.cos() * self.jitter;
        let pz = zi as f64 + angle.sin() * self.jitter;

        (px, pz, h)
    }

    /// Looks up the cell containing world position `(x, z)`.
    ///
    /// Searches the feature points of every grid square within `search_radius` of
    /// the square containing `(x, z)`, and keeps the nearest (F1) and second nearest
    /// (F2). Distances are compared squared and only square-rooted at the end.
    ///
    /// `centre` and `neighbour_centre` are in world units. `f1` and `f2` stay in grid
    /// units, so thresholds on them don't depend on `cell_size`.
    ///
    /// With large jitter, the true nearest point can lie outside a 3×3 search window,
    /// which is why the default `search_radius` is 2 (5×5).
    pub fn cell(&self, x: f64, z: f64) -> Cell {
        let (grid_x, grid_z) = (x / self.cell_size, z / self.cell_size);
        let (base_x, base_z) = (grid_x.floor() as i32, grid_z.floor() as i32);

        let mut f1_sq = f64::MAX;
        let mut f2_sq = f64::MAX;
        let mut best_point = (0.0, 0.0);
        let mut second_point = (0.0, 0.0);
        let mut best_grid = (0, 0);
        let mut best_hash = 0;

        for cell_x in base_x - self.search_radius..=base_x + self.search_radius {
            for cell_z in base_z - self.search_radius..=base_z + self.search_radius {
                let (px, pz, h) = self.feature_point(cell_x, cell_z);
                let dx = px - grid_x;
                let dz = pz - grid_z;
                let dist_sq = dx * dx + dz * dz;

                if dist_sq < f1_sq {
                    f2_sq = f1_sq;
                    second_point = best_point;

                    f1_sq = dist_sq;
                    best_point = (px, pz);
                    best_grid = (cell_x, cell_z);
                    best_hash = h;
                } else if dist_sq < f2_sq {
                    f2_sq = dist_sq;
                    second_point = (px, pz);
                }
            }
        }

        let (f1, f2) = (f1_sq.sqrt(), f2_sq.sqrt());
        let centre = (best_point.0 * self.cell_size, best_point.1 * self.cell_size);
        let neighbour_centre = (
            second_point.0 * self.cell_size,
            second_point.1 * self.cell_size,
        );

        Cell {
            centre,
            neighbour_centre,
            grid: best_grid,
            f1,
            f2,
            hash: best_hash,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise() -> Cellular2D {
        Cellular2D::new(1234).with_cell_size(64.0)
    }

    /// Slow but obviously correct: check every feature point in a big window.
    fn brute_force(n: &Cellular2D, x: f64, z: f64) -> (u32, f64) {
        let (gx, gz) = (x / n.cell_size, z / n.cell_size);
        let (xr, zr) = (gx.floor() as i32, gz.floor() as i32);
        let mut best = (0, f64::MAX);
        for xi in xr - 4..=xr + 4 {
            for zi in zr - 4..=zr + 4 {
                let (px, pz, h) = n.feature_point(xi, zi);
                let d = ((px - gx).powi(2) + (pz - gz).powi(2)).sqrt();
                if d < best.1 {
                    best = (h, d);
                }
            }
        }
        best
    }

    fn sample_positions() -> impl Iterator<Item = (f64, f64)> {
        (0..40)
            .flat_map(|i| (0..40).map(move |j| (i as f64 * 13.7 - 250.0, j as f64 * 11.3 - 200.0)))
    }

    #[test]
    fn hash_is_deterministic_and_seed_dependent() {
        let a = Cellular2D::new(1);
        let b = Cellular2D::new(2);
        assert_eq!(a.hash(5, -3), a.hash(5, -3));
        assert_ne!(
            a.hash(5, -3),
            b.hash(5, -3),
            "different seeds should differ"
        );
        assert_ne!(a.hash(0, 0), a.hash(1, 0), "neighbours should differ");
        assert_ne!(
            a.hash(1, 0),
            a.hash(0, 1),
            "hash must not be symmetric in x/z"
        );
    }

    #[test]
    fn hash_bits_look_random() {
        // Over many squares, each output bit should be set roughly half the time.
        let n = Cellular2D::new(99);
        let mut counts = [0u32; 32];
        let mut total = 0;
        for xi in -50..50 {
            for zi in -50..50 {
                let h = n.hash(xi, zi);
                for (bit, c) in counts.iter_mut().enumerate() {
                    *c += (h >> bit) & 1;
                }
                total += 1;
            }
        }
        for (bit, c) in counts.iter().enumerate() {
            let frac = *c as f64 / total as f64;
            assert!(
                (0.45..0.55).contains(&frac),
                "bit {bit} set {:.0}% of the time",
                frac * 100.0
            );
        }
    }

    #[test]
    fn zero_jitter_puts_points_on_grid_corners() {
        let n = Cellular2D::new(7).with_jitter(0.0);
        for (xi, zi) in [(0, 0), (3, -2), (-10, 10)] {
            let (px, pz, _) = n.feature_point(xi, zi);
            assert!((px - xi as f64).abs() < 1e-9 && (pz - zi as f64).abs() < 1e-9);
        }
    }

    #[test]
    fn feature_points_are_jitter_away_from_corner() {
        let n = Cellular2D::new(7).with_jitter(0.437);
        for xi in -5..5 {
            for zi in -5..5 {
                let (px, pz, _) = n.feature_point(xi, zi);
                let d = ((px - xi as f64).powi(2) + (pz - zi as f64).powi(2)).sqrt();
                assert!(
                    (d - 0.437).abs() < 1e-9,
                    "point ({xi},{zi}) is {d} from its corner"
                );
            }
        }
    }

    #[test]
    fn f1_never_exceeds_f2() {
        let n = noise();
        for (x, z) in sample_positions() {
            let c = n.cell(x, z);
            assert!(c.f1 <= c.f2, "f1 {} > f2 {} at ({x}, {z})", c.f1, c.f2);
        }
    }

    #[test]
    fn nearest_matches_brute_force() {
        let n = noise();
        for (x, z) in sample_positions() {
            let c = n.cell(x, z);
            let (hash, d) = brute_force(&n, x, z);
            assert_eq!(c.hash, hash, "wrong cell at ({x}, {z})");
            assert!((c.f1 - d).abs() < 1e-9);
        }
    }

    #[test]
    fn feature_point_belongs_to_its_own_cell() {
        let n = noise();
        for (x, z) in sample_positions() {
            let c = n.cell(x, z);
            let again = n.cell(c.centre.0, c.centre.1);
            assert_eq!(again.centre, c.centre);
            assert!(again.f1 < 1e-9);
        }
    }

    #[test]
    fn neighbour_is_a_different_cell_at_distance_f2() {
        let n = noise();
        for (x, z) in sample_positions() {
            let c = n.cell(x, z);
            assert_ne!(c.centre, c.neighbour_centre);
            let (dx, dz) = (c.neighbour_centre.0 - x, c.neighbour_centre.1 - z);
            let d = (dx * dx + dz * dz).sqrt() / n.cell_size;
            assert!(
                (d - c.f2).abs() < 1e-9,
                "neighbour centre isn't at distance f2"
            );
        }
    }

    /// Demonstrates why the default search is 5×5: with jitter 0.9, a 3×3 window
    /// misses the true nearest point for some samples. Run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn small_search_window_breaks_with_large_jitter() {
        let n = noise().with_jitter(0.9).with_search_radius(1);
        let wrong = sample_positions()
            .filter(|&(x, z)| n.cell(x, z).hash != brute_force(&n, x, z).0)
            .count();
        println!("{wrong} / 1600 samples picked the wrong cell with a 3x3 search");
        assert!(wrong > 0);
    }
}
