//! A small deterministic random number generator (SplitMix64), and Minecraft's
//! [`Xoroshiro`] for the few TFC noises seeded from it.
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
        (((self.next_u64() >> 32) * n as u64) >> 32) as u32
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

/// Minecraft's `XoroshiroRandomSource` (Xoroshiro128++ with its seed spread by
/// `RandomSupport.upgradeSeedTo128bit`), as far as TFC's world generation uses it: its
/// `Seed.next()` is this generator's `nextLong`, made fresh from the world seed.
#[derive(Debug, Clone)]
pub struct Xoroshiro {
    lo: u64,
    hi: u64,
}

/// Minecraft's `RandomSupport.GOLDEN_RATIO_64`.
const GOLDEN_RATIO_64: u64 = 0x9e37_79b9_7f4a_7c15;
/// Minecraft's `RandomSupport.SILVER_RATIO_64`.
const SILVER_RATIO_64: u64 = 0x6a09_e667_f3bc_c909;

impl Xoroshiro {
    /// The generator Minecraft makes from a seed (`new XoroshiroRandomSource(seed)`).
    ///
    /// * `seed`: The seed (a Java long's bits).
    ///
    /// Returns the generator.
    pub fn new(seed: u64) -> Self {
        let lo = seed ^ SILVER_RATIO_64;
        let hi = lo.wrapping_add(GOLDEN_RATIO_64);
        let (lo, hi) = (mix_stafford13(lo), mix_stafford13(hi));
        if lo | hi == 0 {
            Self {
                lo: GOLDEN_RATIO_64,
                hi: SILVER_RATIO_64,
            }
        } else {
            Self { lo, hi }
        }
    }

    /// The next 64 random bits (`nextLong`).
    ///
    /// Returns them (a Java long's bits).
    pub fn next_long(&mut self) -> u64 {
        let (l, mut m) = (self.lo, self.hi);
        let n = l.wrapping_add(m).rotate_left(17).wrapping_add(l);
        m ^= l;
        self.lo = l.rotate_left(49) ^ m ^ (m << 21);
        self.hi = m.rotate_left(28);
        n
    }

    /// A new generator seeded by this one's next two numbers (TFC's `Seed.fork()`).
    ///
    /// Returns it.
    pub fn fork(&mut self) -> Self {
        let lo = self.next_long();
        let hi = self.next_long();
        Self::from_state(lo, hi)
    }

    /// The generator with this exact state (`new XoroshiroRandomSource(lo, hi)`).
    ///
    /// * `lo`, `hi`: The state.
    ///
    /// Returns it.
    pub fn from_state(lo: u64, hi: u64) -> Self {
        if lo | hi == 0 {
            Self {
                lo: GOLDEN_RATIO_64,
                hi: SILVER_RATIO_64,
            }
        } else {
            Self { lo, hi }
        }
    }

    /// A generator for a position, the same whoever asks
    /// (`XoroshiroPositionalRandomFactory.at`).
    ///
    /// * `lo`, `hi`: The factory's seeds.
    /// * `pos`: The position.
    ///
    /// Returns it.
    pub fn at_position(lo: u64, hi: u64, [x, y, z]: [i32; 3]) -> Self {
        // Minecraft's `Mth.getSeed`: the first product wraps as an int, the rest as longs.
        let mixed = i64::from(x.wrapping_mul(3_129_871))
            ^ i64::from(z).wrapping_mul(116_129_781)
            ^ i64::from(y);
        let mixed = mixed
            .wrapping_mul(mixed)
            .wrapping_mul(42_317_861)
            .wrapping_add(mixed.wrapping_mul(11));
        Self::from_state((mixed >> 16) as u64 ^ lo, hi)
    }

    /// A whole number from 0 to just under `bound` (`nextInt(bound)`).
    ///
    /// * `bound`: How many numbers to choose from, at least 1.
    ///
    /// Returns it.
    pub fn below(&mut self, bound: u32) -> u32 {
        assert!(bound > 0);
        // The top half of a 32 by 32 bit product is in 0..bound. A few low halves would make
        // some answers likelier than others, so those are drawn again.
        let uneven = bound.wrapping_neg() % bound;
        loop {
            let product = u64::from(self.next_long() as u32) * u64::from(bound);
            if product as u32 >= uneven {
                return (product >> 32) as u32;
            }
        }
    }

    /// A number from 0 to just under 1 (`nextFloat`).
    ///
    /// Returns it.
    pub fn next_f32(&mut self) -> f32 {
        // 24 bits, as many as a float holds exactly.
        (self.next_long() >> 40) as f32 / (1u32 << 24) as f32
    }
}

/// Minecraft's `RandomSupport.mixStafford13` (Stafford's variant 13 of the MurmurHash3
/// finaliser).
fn mix_stafford13(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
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

    /// Numbers printed by Minecraft 1.21.1's own `XoroshiroRandomSource`.
    #[test]
    fn xoroshiro_matches_minecrafts() {
        for (seed, first, second) in [
            (42i64, -4695948378737616609i64, 7341713790291473579i64),
            (0, 3038984756725240190, -3694039286755638414),
            (-1, -8676505878415342125, -868585888688873692),
            (123456789012345, 2371510548394925740, -728980446836468224),
        ] {
            let mut r = Xoroshiro::new(seed as u64);
            assert_eq!(r.next_long() as i64, first, "seed {seed}");
            assert_eq!(r.next_long() as i64, second, "seed {seed}");
        }
    }

    #[test]
    fn xoroshiros_bounded_numbers_are_in_range() {
        let mut rng = Xoroshiro::new(5).fork();
        for bound in 1..40 {
            assert!((0..100).all(|_| rng.below(bound) < bound));
            assert!((0.0..1.0).contains(&rng.next_f32()));
        }
    }
}
