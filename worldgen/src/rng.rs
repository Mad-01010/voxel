//! A small deterministic random number generator (SplitMix64).
//!
//! World generation must give the same result every time for the same seed, on any
//! machine, in any order. So no `thread_rng`, no time-based seeds: every random stream is
//! seeded from things that are fixed for that piece of the world.

#[derive(Debug, Clone)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Seeds from several values at once (e.g. world seed, cell hash, task), mixing each in.
    pub fn from_parts(parts: &[u64]) -> Self {
        let mut rng = Self::new(0x243F_6A88_85A3_08D3);
        for &part in parts {
            rng.state ^= part;
            rng.state = rng.next_u64();
        }
        rng
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n` (TFC's `random.nextInt(n)`). Panics if `n == 0`.
    pub fn below(&mut self, n: u32) -> u32 {
        assert!(n > 0);
        // Multiply-shift: maps 32 random bits onto 0..n without a slow modulo.
        ((self.next_u64() >> 32) * n as u64 >> 32) as u32
    }

    /// True with probability `1 / n`.
    pub fn one_in(&mut self, n: u32) -> bool {
        self.below(n) == 0
    }

    /// Uniform in `[0, 1)`.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A fair coin flip (one roll).
    pub fn next_bool(&mut self) -> bool {
        self.next_u64() >> 63 == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_stream() {
        let (mut a, mut b) = (Rng::from_parts(&[1, 2, 3]), Rng::from_parts(&[1, 2, 3]));
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        assert_ne!(
            Rng::from_parts(&[1, 2, 3]).next_u64(),
            Rng::from_parts(&[1, 2, 4]).next_u64()
        );
    }

    #[test]
    fn below_is_in_range_and_roughly_uniform() {
        let mut rng = Rng::new(7);
        let mut counts = [0u32; 15];
        for _ in 0..150_000 {
            counts[rng.below(15) as usize] += 1;
        }
        assert!(
            counts.iter().all(|&c| (9_000..11_000).contains(&c)),
            "{counts:?}"
        );
    }
}
