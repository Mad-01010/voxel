//! Smooth noise, mirroring TFC's `Noise2D` / `OpenSimplex2D` builder API so TFC's noise
//! definitions port over line for line:
//!
//! ```text
//! TFC:  new OpenSimplex2D(seed).spread(0.24f).scaled(2.5f, 8.7f).octaves(4)
//! here: OpenSimplex2D::new(seed).spread(0.24).scaled(2.5, 8.7).octaves(4)
//! ```

use fastnoise_lite::{FastNoiseLite, FractalType, NoiseType};

/// Anything that maps a 2D position to a value.
///
/// Any closure `|x: f64, z: f64| -> f64` is a `Noise2D` too (see the blanket impl below), so
/// combinators just return closures. They work like iterator adapters: each one wraps the
/// noise before it, and nothing is computed until you call `get`.
pub trait Noise2D: Send + Sync {
    fn get(&self, x: f64, z: f64) -> f64;

    /// Applies `f` to every output value (TFC `map`).
    fn map(self, f: impl Fn(f64) -> f64 + Send + Sync) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| f(self.get(x, z))
    }

    /// Multiplies the input coordinates: below 1 stretches features out (TFC `spread`).
    fn spread(self, factor: f64) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| self.get(x * factor, z * factor)
    }

    /// TFC's generic `octaves`: sums `octaves` copies at 1, 1/2, 1/4, ... of the frequency.
    /// Unlike FBm, the *largest* copy gets the most weight (1/2, then 1/4, ...), so this adds
    /// broad variation underneath the original detail rather than detail on top.
    fn octaves(self, octaves: u32) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| {
            (0..octaves)
                .map(|i| {
                    let frequency = (1u32 << i) as f64;
                    let amplitude = 0.5f64.powi((octaves - i) as i32);
                    self.get(x / frequency, z / frequency) * amplitude
                })
                .sum()
        }
    }

    /// The sum of two noises (TFC `add`).
    fn add(self, other: impl Noise2D) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| self.get(x, z) + other.get(x, z)
    }

    /// Remaps output from `[-1, 1]` to `[min, max]` (TFC `scaled`). `OpenSimplex2D` has its own
    /// built-in `scaled` that takes priority; this one is for everything else.
    fn scaled(self, min: f64, max: f64) -> impl Noise2D
    where
        Self: Sized,
    {
        let (mid, amp) = ((max + min) / 2.0, (max - min) / 2.0);
        move |x: f64, z: f64| mid + self.get(x, z) * amp
    }

    /// The larger of the two noises at each position (TFC `max`).
    fn max(self, other: impl Noise2D) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| self.get(x, z).max(other.get(x, z))
    }

    /// Puts this noise behind a pointer, so differently-built noises can share one type
    /// (e.g. to store them in a struct field).
    fn boxed(self) -> Box<dyn Noise2D>
    where
        Self: Sized + 'static,
    {
        Box::new(self)
    }
}

impl<F> Noise2D for F
where
    F: Fn(f64, f64) -> f64 + Send + Sync,
{
    fn get(&self, x: f64, z: f64) -> f64 {
        self(x, z)
    }
}

impl Noise2D for Box<dyn Noise2D> {
    fn get(&self, x: f64, z: f64) -> f64 {
        (**self).get(x, z)
    }
}

/// OpenSimplex2S gradient noise (via FastNoiseLite), with optional fractal octaves.
///
/// Raw output is roughly `[-1, 1]`; `scaled` remaps that range.
pub struct OpenSimplex2D {
    fnl: FastNoiseLite,
    frequency: f64,
    midpoint: f64,
    amplitude: f64,
}

impl OpenSimplex2D {
    pub fn new(seed: i32) -> Self {
        let mut fnl = FastNoiseLite::with_seed(seed);
        fnl.set_noise_type(Some(NoiseType::OpenSimplex2S));
        fnl.set_frequency(Some(1.0));
        Self {
            fnl,
            frequency: 1.0,
            midpoint: 0.0,
            amplitude: 1.0,
        }
    }

    /// Multiplies the frequency: values below 1 stretch the noise out (bigger features).
    pub fn spread(mut self, factor: f64) -> Self {
        self.frequency *= factor;
        self.fnl.set_frequency(Some(self.frequency as f32));
        self
    }

    /// Remaps the output from `[-1, 1]` to `[min, max]`.
    pub fn scaled(mut self, min: f64, max: f64) -> Self {
        self.midpoint = (max + min) / 2.0;
        self.amplitude = (max - min) / 2.0;
        self
    }

    /// Adds fractal (FBm) octaves: each extra octave is twice the frequency and half the
    /// amplitude, adding finer detail. Like TFC, this also divides the frequency by
    /// `2^(octaves - 1)` so the largest features stay roughly the same size as before.
    pub fn octaves(mut self, octaves: i32) -> Self {
        self.fnl.set_fractal_type(Some(FractalType::FBm));
        self.fnl.set_fractal_octaves(Some(octaves));
        self.spread(1.0 / (1 << (octaves - 1)) as f64)
    }
}

impl Noise2D for OpenSimplex2D {
    fn get(&self, x: f64, z: f64) -> f64 {
        self.midpoint + self.fnl.get_noise_2d(x, z) as f64 * self.amplitude
    }
}

/// Derives an independent seed for the `index`-th noise layer from a world seed.
pub fn sub_seed(seed: u32, index: u32) -> i32 {
    let mut h = seed ^ index.wrapping_mul(0x9E3779B9);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_output_stays_in_range() {
        let n = OpenSimplex2D::new(3)
            .spread(0.1)
            .scaled(2.5, 8.7)
            .octaves(4);
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for i in 0..5000 {
            let v = n.get(i as f64 * 1.37, i as f64 * -0.91);
            lo = lo.min(v);
            hi = hi.max(v);
        }
        assert!(lo >= 2.5 - 1e-6 && hi <= 8.7 + 1e-6, "range was {lo}..{hi}");
        assert!(hi - lo > 2.0, "noise barely varies: {lo}..{hi}");
    }

    #[test]
    fn combinators_compose() {
        let n = (|x: f64, _z: f64| x).map(|v| v * 2.0).spread(3.0);
        assert_eq!(n.get(1.0, 0.0), 6.0);
        let m = (|x: f64, _z: f64| x).max(|_x: f64, z: f64| z).boxed();
        assert_eq!(m.get(1.0, 5.0), 5.0);
        // Generic octaves of a constant: 1/2 + 1/4 + 1/8.
        assert!(((|_x: f64, _z: f64| 1.0).octaves(3).get(0.0, 0.0) - 0.875).abs() < 1e-12);
        let s = (|x: f64, _z: f64| x)
            .scaled(0.0, 500.0)
            .add(|_x: f64, _z: f64| 1.0);
        assert_eq!(s.get(-1.0, 0.0), 1.0);
        assert_eq!(s.get(1.0, 0.0), 501.0);
    }

    #[test]
    fn sub_seeds_differ() {
        assert_ne!(sub_seed(1, 0), sub_seed(1, 1));
        assert_ne!(sub_seed(1, 0), sub_seed(2, 0));
    }
}
