//! Minecraft's own 3D noise, which TFC's caves are built from: `ImprovedNoise` (Ken
//! Perlin's improved noise), `PerlinNoise` (octaves of it) and `NormalNoise` (two of
//! those added together, scaled so the result spreads over roughly -1 to 1).
//!
//! The rest of this crate uses OpenSimplex noise, but the cave shapes are tuned to
//! Minecraft's noise: how its octaves are weighted, how far its values spread. Using the
//! same kind of noise keeps the caves looking like TFC's. The random numbers that seed
//! it are this crate's, so the exact caves differ, but not their character.

use crate::rng::Rng;

/// The 16 gradient directions a lattice corner can point in: the 12 edges of a cube,
/// with four repeated to make 16 (so a hash can pick one with `& 15`).
const GRADIENTS: [[f64; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, -1.0],
];

/// Perlin's fade curve, `6t^5 - 15t^4 + 10t^3`: 0 at 0, 1 at 1, and flat at both ends,
/// so neighbouring lattice cells join without a crease.
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

/// One octave of Perlin noise (Minecraft's `ImprovedNoise`).
///
/// Space is split into unit cubes. Each corner of a cube gets a pseudo-random gradient
/// direction, picked by hashing its coordinates through a shuffled table. The noise at
/// a point is each corner's gradient dotted with the offset from that corner, blended
/// across the cube with [`fade`]. It's 0 at every lattice corner and smooth everywhere,
/// and ranges over about -1 to 1.
#[derive(Clone, Debug)]
pub struct ImprovedNoise {
    /// A random offset, so different octaves and noises don't all have their zeros at
    /// the same lattice corners.
    offset: [f64; 3],
    /// 0 to 255, shuffled: the hash table.
    permutation: [u8; 256],
}

impl ImprovedNoise {
    /// A noise from its own random numbers: the offsets, then a Fisher-Yates shuffle of
    /// the table, as Minecraft does.
    pub fn new(rng: &mut Rng) -> Self {
        let offset = [
            rng.next_f64() * 256.0,
            rng.next_f64() * 256.0,
            rng.next_f64() * 256.0,
        ];
        let mut permutation: [u8; 256] = std::array::from_fn(|i| i as u8);
        for i in 0..256 {
            let j = rng.below((256 - i) as u32) as usize;
            permutation.swap(i, i + j);
        }
        Self {
            offset,
            permutation,
        }
    }

    /// The table, wrapping its index to 0..256.
    fn p(&self, i: i32) -> i32 {
        self.permutation[(i & 255) as usize] as i32
    }

    /// The gradient picked by `hash`, dotted with `(x, y, z)`.
    fn grad(hash: i32, x: f64, y: f64, z: f64) -> f64 {
        let [gx, gy, gz] = GRADIENTS[(hash & 15) as usize];
        gx * x + gy * y + gz * z
    }

    /// The noise at a point.
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let (x, y, z) = (x + self.offset[0], y + self.offset[1], z + self.offset[2]);
        let (cx, cy, cz) = (x.floor(), y.floor(), z.floor());
        let (fx, fy, fz) = (x - cx, y - cy, z - cz);
        let (cx, cy, cz) = (cx as i32, cy as i32, cz as i32);

        // Hash each corner: x through the table, plus y, through the table, plus z...
        let a = self.p(cx);
        let b = self.p(cx + 1);
        let aa = self.p(a + cy);
        let ab = self.p(a + cy + 1);
        let ba = self.p(b + cy);
        let bb = self.p(b + cy + 1);

        let c000 = Self::grad(self.p(aa + cz), fx, fy, fz);
        let c100 = Self::grad(self.p(ba + cz), fx - 1.0, fy, fz);
        let c010 = Self::grad(self.p(ab + cz), fx, fy - 1.0, fz);
        let c110 = Self::grad(self.p(bb + cz), fx - 1.0, fy - 1.0, fz);
        let c001 = Self::grad(self.p(aa + cz + 1), fx, fy, fz - 1.0);
        let c101 = Self::grad(self.p(ba + cz + 1), fx - 1.0, fy, fz - 1.0);
        let c011 = Self::grad(self.p(ab + cz + 1), fx, fy - 1.0, fz - 1.0);
        let c111 = Self::grad(self.p(bb + cz + 1), fx - 1.0, fy - 1.0, fz - 1.0);

        let (u, v, w) = (fade(fx), fade(fy), fade(fz));
        let near = lerp(v, lerp(u, c000, c100), lerp(u, c010, c110));
        let far = lerp(v, lerp(u, c001, c101), lerp(u, c011, c111));
        lerp(w, near, far)
    }
}

/// Keeps a coordinate within about +-16.7 million, where `f64` still has plenty of
/// precision for the fractional part (Minecraft's `PerlinNoise.wrap`). Noise far out
/// would otherwise go blocky.
fn wrap(value: f64) -> f64 {
    const PERIOD: f64 = 33_554_432.0;
    value - (value / PERIOD + 0.5).floor() * PERIOD
}

/// Several octaves of [`ImprovedNoise`] added together (Minecraft's `PerlinNoise`).
///
/// Octave `i` samples at frequency `2^(first_octave + i)` (so a `first_octave` of -8 is
/// features about 256 blocks across, then 128, 64...), times its amplitude. Each octave
/// counts half as much as the one before, scaled so they add up to about 1.
#[derive(Clone, Debug)]
pub struct PerlinNoise {
    /// Each octave's noise and amplitude, lowest frequency first. Octaves with
    /// amplitude 0 have no noise, and are skipped.
    octaves: Vec<(Option<ImprovedNoise>, f64)>,
    /// The lowest octave's frequency: `2^first_octave`.
    lowest_frequency: f64,
    /// The lowest octave's weight: `2^(n - 1) / (2^n - 1)` for `n` octaves.
    lowest_weight: f64,
}

impl PerlinNoise {
    /// * `seed`: Seeds every octave (each gets its own random numbers from it).
    /// * `first_octave`: The lowest octave's frequency, as a power of 2.
    /// * `amplitudes`: One per octave, lowest first.
    pub fn new(seed: u64, first_octave: i32, amplitudes: &[f64]) -> Self {
        let n = amplitudes.len() as i32;
        let octaves = amplitudes
            .iter()
            .enumerate()
            .map(|(i, &amplitude)| {
                let noise = (amplitude != 0.0)
                    .then(|| ImprovedNoise::new(&mut Rng::from_parts(&[seed, i as u64])));
                (noise, amplitude)
            })
            .collect();
        Self {
            octaves,
            lowest_frequency: 2f64.powi(first_octave),
            lowest_weight: 2f64.powi(n - 1) / (2f64.powi(n) - 1.0),
        }
    }

    /// The noise at a point: every octave's sample, at its frequency, times its
    /// amplitude and weight.
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let (mut frequency, mut weight, mut total) =
            (self.lowest_frequency, self.lowest_weight, 0.0);
        for (noise, amplitude) in &self.octaves {
            if let Some(noise) = noise {
                total += amplitude
                    * weight
                    * noise.sample(
                        wrap(x * frequency),
                        wrap(y * frequency),
                        wrap(z * frequency),
                    );
            }
            frequency *= 2.0;
            weight /= 2.0;
        }
        total
    }
}

/// Two [`PerlinNoise`]s added together and scaled (Minecraft's `NormalNoise`), which is
/// what every one of Minecraft's named noises is.
///
/// The second is sampled at slightly stretched coordinates, so the two lattices never
/// line up. The sum is scaled by `(1/6) / (0.1 * (1 + 1 / octaves))`, which spreads
/// the result over about -1 to 1 whatever the octaves.
#[derive(Clone, Debug)]
pub struct NormalNoise {
    first: PerlinNoise,
    second: PerlinNoise,
    scale: f64,
}

impl NormalNoise {
    /// How much the second noise's coordinates are stretched by.
    const STRETCH: f64 = 1.0181268882175227;

    /// A named noise. The name and world seed together seed it, so every noise in every
    /// world is different, and adding a noise doesn't change the others.
    ///
    /// * `world_seed`: The world seed.
    /// * `name`: The noise's name, as in Minecraft's data: `cave_cheese` and so on.
    /// * `first_octave`, `amplitudes`: As in Minecraft's data (see [`PerlinNoise::new`]).
    pub fn new(world_seed: u64, name: &str, first_octave: i32, amplitudes: &[f64]) -> Self {
        let name_hash = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
        });
        let first = PerlinNoise::new(
            Rng::from_parts(&[world_seed, name_hash, 1]).next_u64(),
            first_octave,
            amplitudes,
        );
        let second = PerlinNoise::new(
            Rng::from_parts(&[world_seed, name_hash, 2]).next_u64(),
            first_octave,
            amplitudes,
        );
        // The octaves between the first and last that count (have amplitude).
        let lowest = amplitudes.iter().position(|&a| a != 0.0).unwrap_or(0);
        let highest = amplitudes.iter().rposition(|&a| a != 0.0).unwrap_or(0);
        let expected_deviation = 0.1 * (1.0 + 1.0 / (highest - lowest + 1) as f64);
        Self {
            first,
            second,
            scale: (1.0 / 6.0) / expected_deviation,
        }
    }

    /// The noise at a point.
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let s = Self::STRETCH;
        (self.first.sample(x, y, z) + self.second.sample(x * s, y * s, z * s)) * self.scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn improved_noise_is_zero_on_the_lattice() {
        // Without the random offset, every whole-number point is a lattice corner, where
        // the offset to the corner (and so every dot product) is zero.
        let mut noise = ImprovedNoise::new(&mut Rng::new(1));
        noise.offset = [0.0; 3];
        for (x, y, z) in [(0.0, 0.0, 0.0), (3.0, -7.0, 12.0), (100.0, 5.0, -40.0)] {
            assert_eq!(noise.sample(x, y, z), 0.0);
        }
        assert_ne!(noise.sample(0.5, 0.25, 0.75), 0.0);
    }

    #[test]
    fn improved_noise_is_smooth_and_stays_in_range() {
        let noise = ImprovedNoise::new(&mut Rng::new(2));
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        let mut previous = noise.sample(0.0, 0.3, 0.7);
        for i in 1..20_000 {
            let x = i as f64 * 0.01;
            let v = noise.sample(x, 0.3, 0.7);
            assert!(
                (v - previous).abs() < 0.05,
                "jumped from {previous} to {v} at {x}"
            );
            previous = v;
            low = low.min(v);
            high = high.max(v);
        }
        assert!(low >= -1.1 && high <= 1.1, "{low}..{high}");
        assert!(high - low > 1.0, "hardly varies: {low}..{high}");
    }

    #[test]
    fn the_permutation_is_a_shuffle_of_0_to_255() {
        let noise = ImprovedNoise::new(&mut Rng::new(3));
        let mut sorted = noise.permutation;
        sorted.sort();
        assert_eq!(sorted, std::array::from_fn(|i| i as u8));
        assert_ne!(noise.permutation, sorted, "it was shuffled");
    }

    #[test]
    fn octave_weights_add_up_to_one() {
        // n octaves weighted w, w/2, w/4... with w = 2^(n-1) / (2^n - 1).
        for n in 1..10 {
            let noise = PerlinNoise::new(1, 0, &vec![1.0; n]);
            let total: f64 = (0..n)
                .map(|i| noise.lowest_weight / 2f64.powi(i as i32))
                .sum();
            assert!((total - 1.0).abs() < 1e-12, "{n} octaves: {total}");
        }
    }

    #[test]
    fn first_octave_sets_the_feature_size() {
        // A noise with its first octave at -8 changes over hundreds of blocks; at -3,
        // over a few.
        let wide = PerlinNoise::new(5, -8, &[1.0]);
        let fine = PerlinNoise::new(5, -3, &[1.0]);
        let change = |n: &PerlinNoise| {
            (0..200)
                .map(|i| (n.sample(i as f64, 0.5, 0.5) - n.sample(i as f64 + 1.0, 0.5, 0.5)).abs())
                .sum::<f64>()
        };
        assert!(change(&fine) > change(&wide) * 10.0);
    }

    #[test]
    fn zero_amplitude_octaves_have_no_noise() {
        let noise = PerlinNoise::new(1, -8, &[0.5, 0.0, 2.0, 0.0]);
        let present: Vec<bool> = noise.octaves.iter().map(|(n, _)| n.is_some()).collect();
        assert_eq!(present, [true, false, true, false]);
    }

    #[test]
    fn normal_noise_spreads_over_about_minus_one_to_one() {
        let cheese = NormalNoise::new(
            42,
            "cave_cheese",
            -8,
            &[0.5, 1.0, 2.0, 1.0, 2.0, 1.0, 0.0, 2.0, 0.0],
        );
        let samples: Vec<f64> = (0..5000)
            .map(|i| cheese.sample(i as f64 * 7.3, (i % 97) as f64 * 3.1, i as f64 * -5.9))
            .collect();
        let mean = samples.iter().sum::<f64>() / samples.len() as f64;
        let deviation =
            (samples.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / samples.len() as f64).sqrt();
        assert!(mean.abs() < 0.15, "mean {mean}");
        assert!((0.15..0.6).contains(&deviation), "deviation {deviation}");
        assert!(samples.iter().all(|s| s.abs() < 2.0));
    }

    #[test]
    fn different_names_are_different_noises() {
        let a = NormalNoise::new(42, "noodle", -8, &[1.0]);
        let b = NormalNoise::new(42, "noodle_thickness", -8, &[1.0]);
        let c = NormalNoise::new(43, "noodle", -8, &[1.0]);
        let at = |n: &NormalNoise| n.sample(123.4, 56.7, 89.0);
        assert_ne!(at(&a), at(&b));
        assert_ne!(at(&a), at(&c));
        assert_eq!(at(&a), at(&NormalNoise::new(42, "noodle", -8, &[1.0])));
    }

    #[test]
    fn wrap_keeps_coordinates_near_zero() {
        assert_eq!(wrap(10.5), 10.5);
        assert_eq!(wrap(-10.5), -10.5);
        assert!((wrap(33_554_432.0 + 3.25) - 3.25).abs() < 1e-6);
    }
}
