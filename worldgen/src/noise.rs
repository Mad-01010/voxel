//! Smooth noise, mirroring TFC's `Noise2D` / `OpenSimplex2D` builder API so TFC's noise
//! definitions port over line for line:
//!
//! ```text
//! TFC:  new OpenSimplex2D(seed).spread(0.24f).scaled(2.5f, 8.7f).octaves(4)
//! here: OpenSimplex2D::new(seed).spread(0.24).scaled(2.5, 8.7).octaves(4)
//! ```

use fastnoise_lite::{DomainWarpType, FastNoiseLite, FractalType, NoiseType, RotationType3D};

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

    /// Re-scales from any input range to a new one: `old_min` maps to `min` and
    /// `old_max` to `max` (TFC's four-argument `scaled`). Values outside the old range
    /// end up outside the new one.
    fn scaled_from(self, old_min: f64, old_max: f64, min: f64, max: f64) -> impl Noise2D
    where
        Self: Sized,
    {
        let scale = (max - min) / (old_max - old_min);
        let shift = min - old_min * scale;
        move |x: f64, z: f64| self.get(x, z) * scale + shift
    }

    /// Adds a constant to the output.
    fn add_constant(self, constant: f64) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| self.get(x, z) + constant
    }

    /// The absolute value of the output. Doesn't rescale it.
    fn abs(self) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| self.get(x, z).abs()
    }

    /// Ridged noise: `1 - 2|n|`. Where the input crosses zero becomes a sharp ridge at
    /// 1; where it's at -1 or 1 becomes a valley at -1.
    fn ridged(self) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| {
            let n = self.get(x, z);
            1.0 - 2.0 * n.abs()
        }
    }

    /// Rounds the output down to one of `levels` flat steps across `-1..1`, for
    /// terraced cliffs. The input must be in `-1..=1`.
    ///
    /// TFC's version: `v = (n + 1) / 2` is cut down to a whole number of `1 / levels`
    /// steps (truncating, as Java's `(int)` cast does), then mapped back to `-1..1`.
    fn terraces(self, levels: u32) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| {
            let n = self.get(x, z);
            let v = (n + 1.0) / 2.0;
            let step = 1.0 / levels as f64;
            let stepped = ((v / step).trunc()) * step;
            stepped * 2.0 - 1.0
        }
    }

    /// Clamps the output to `min..=max`.
    fn clamped(self, min: f64, max: f64) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| self.get(x, z).clamp(min, max)
    }

    /// The smaller of two noises.
    fn min(self, other: impl Noise2D) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| self.get(x, z).min(other.get(x, z))
    }

    /// The product of two noises, skipping `other` wherever this one is exactly 0.
    /// That saves the work of an expensive `other` over the parts of the map where it
    /// can't matter.
    fn lazy_product(self, other: impl Noise2D) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| {
            // ⚡ Evaluate `self` first; skip `other` whenever this noise is zero
            let a = self.get(x, z);
            if a == 0.0 {
                return 0.0;
            }
            a * other.get(x, z)
        }
    }
    /// Fades this noise in where `easing` rises from `start` to `end`: the output is
    /// scaled by `min_scale` at or below `start`, by `max_scale` at or above `end`, and
    /// by a linear blend in between.
    fn ease_in(
        self,
        start: f64,
        end: f64,
        min_scale: f64,
        max_scale: f64,
        easing: impl Noise2D,
    ) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| {
            let e = easing.get(x, z);
            let t = ((e - start) / (end - start)).clamp(0.0, 1.0);
            let scale = min_scale + t * (max_scale - min_scale);
            self.get(x, z) * scale
        }
    }

    /// Adds cliffs: wherever this noise is above `compare`, `addend` is added on top.
    /// A step appears where it crosses `compare`, as tall as `addend` is there.
    fn cliff_map(self, compare: impl Noise2D, addend: impl Noise2D) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| {
            let base = self.get(x, z);
            if base > compare.get(x, z) {
                base + addend.get(x, z)
            } else {
                base
            }
        }
    }

    /// Stretches the noise along z by `stretch`: features become that many times longer
    /// north to south.
    fn stretch_z(self, stretch: f64) -> impl Noise2D
    where
        Self: Sized,
    {
        move |x: f64, z: f64| self.get(x, z / stretch)
    }

    /// Bends the noise's coordinates through a domain warp before sampling, so
    /// straight features twist and swirl (TFC's `warped`).
    ///
    /// * `warp`: Simplex noise setting how far points move: its `scaled` range is the
    ///   warp's strength, and its `spread` and `octaves` how quickly the bending changes.
    fn warped(self, warp: OpenSimplex2D) -> impl Noise2D
    where
        Self: Sized,
    {
        let warp = DomainWarp::from(warp);
        move |x: f64, z: f64| {
            let (wx, wz) = warp.apply(x, z);
            self.get(wx, wz)
        }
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
        // As TFC's constructor does. The library starts at 3, which plain noise ignores but a
        // domain warp doesn't.
        fnl.set_fractal_octaves(Some(1));
        Self {
            fnl,
            frequency: 1.0,
            midpoint: 0.0,
            amplitude: 1.0,
        }
    }
    /// The same noise in three dimensions (TFC's `OpenSimplex3D`), with the same
    /// `spread`, `octaves` and `scaled` settings.
    pub fn get_3d(&self, x: f64, y: f64, z: f64) -> f64 {
        self.midpoint + self.fnl.get_noise_3d(x, y, z) as f64 * self.amplitude
    }

    /// The same noise, turned in three dimensions so its xz planes look better (the
    /// `ImproveXZPlanes` that TFC's `OpenSimplex3D` always sets). Two dimensions aren't
    /// changed.
    ///
    /// Returns the noise.
    pub fn improved_xz(mut self) -> Self {
        self.fnl
            .set_rotation_type_3d(Some(RotationType3D::ImproveXZPlanes));
        self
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

/// An [`OpenSimplex2D`] turned into a domain warp: it moves points instead of giving
/// values. See [`Noise2D::warped`].
pub struct DomainWarp {
    fnl: FastNoiseLite,
}

impl From<OpenSimplex2D> for DomainWarp {
    /// TFC's settings: OpenSimplex2 warping, each octave warped independently, and a
    /// strength of twice the noise's scaled amplitude (FastNoiseLite's warp amplitude
    /// is a radius either way).
    fn from(noise: OpenSimplex2D) -> Self {
        let mut fnl = noise.fnl;
        fnl.set_domain_warp_type(Some(DomainWarpType::OpenSimplex2));
        fnl.set_fractal_type(Some(FractalType::DomainWarpIndependent));
        fnl.set_domain_warp_amp(Some((noise.amplitude * 2.0) as f32));
        Self { fnl }
    }
}

impl DomainWarp {
    /// Where the point `(x, z)` moves to.
    pub fn apply(&self, x: f64, z: f64) -> (f64, f64) {
        self.fnl.domain_warp_2d(x, z)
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

    // ---- TFC's combinators ----

    /// A noise that returns x, for checking what a combinator does to a known input.
    fn x_noise() -> impl Noise2D {
        |x: f64, _: f64| x
    }

    #[test]
    fn scaled_from_maps_one_range_onto_another() {
        let n = x_noise().scaled_from(-0.4, 0.8, 50.0, 110.0);
        assert!((n.get(-0.4, 0.0) - 50.0).abs() < 1e-9);
        assert!((n.get(0.8, 0.0) - 110.0).abs() < 1e-9);
        assert!((n.get(0.2, 0.0) - 80.0).abs() < 1e-9);
        assert!(n.get(1.0, 0.0) > 110.0, "not clamped");
    }

    #[test]
    fn add_constant_and_abs() {
        assert_eq!(x_noise().add_constant(3.0).get(2.0, 0.0), 5.0);
        assert_eq!(x_noise().abs().get(-0.5, 0.0), 0.5);
    }

    #[test]
    fn ridged_peaks_where_the_input_crosses_zero() {
        let n = x_noise().ridged();
        assert_eq!(n.get(0.0, 0.0), 1.0);
        assert_eq!(n.get(1.0, 0.0), -1.0);
        assert_eq!(n.get(-1.0, 0.0), -1.0);
        assert_eq!(n.get(0.25, 0.0), n.get(-0.25, 0.0));
    }

    #[test]
    fn terraces_round_down_to_whole_steps() {
        let n = x_noise().terraces(4); // steps at -1, -0.5, 0, 0.5 (and 1 exactly at the top)
        assert_eq!(n.get(-1.0, 0.0), -1.0);
        assert_eq!(n.get(-0.6, 0.0), -1.0);
        assert_eq!(n.get(-0.5, 0.0), -0.5);
        assert_eq!(n.get(0.1, 0.0), 0.0);
        assert_eq!(n.get(0.99, 0.0), 0.5);
        assert_eq!(n.get(1.0, 0.0), 1.0);
    }

    #[test]
    fn clamped_and_min() {
        let n = x_noise().clamped(-1.0, 2.0);
        assert_eq!(
            (n.get(-5.0, 0.0), n.get(1.5, 0.0), n.get(9.0, 0.0)),
            (-1.0, 1.5, 2.0)
        );
        let m = x_noise().min(|_: f64, z: f64| z);
        assert_eq!(m.get(3.0, 1.0), 1.0);
    }

    #[test]
    fn lazy_product_skips_the_second_noise_where_the_first_is_zero() {
        let n = x_noise().lazy_product(|_: f64, _: f64| -> f64 {
            panic!("evaluated where it didn't need to be")
        });
        assert_eq!(n.get(0.0, 0.0), 0.0);
        let m = x_noise().lazy_product(|_: f64, z: f64| z);
        assert_eq!(m.get(3.0, 2.0), 6.0);
    }

    #[test]
    fn ease_in_fades_between_two_scales() {
        let easing = |_: f64, z: f64| z;
        let n = (|_: f64, _: f64| 10.0).ease_in(0.4, 0.8, 0.1, 1.0, easing);
        assert!(
            (n.get(0.0, 0.0) - 1.0).abs() < 1e-9,
            "below start: min scale"
        );
        assert!((n.get(0.0, 0.6) - 5.5).abs() < 1e-9, "halfway");
        assert!(
            (n.get(0.0, 2.0) - 10.0).abs() < 1e-9,
            "above end: max scale"
        );
    }

    #[test]
    fn cliff_map_adds_only_above_the_compare_height() {
        let n = x_noise().cliff_map(|_: f64, _: f64| 100.0, |_: f64, _: f64| 7.0);
        assert_eq!(n.get(99.0, 0.0), 99.0);
        assert_eq!(n.get(101.0, 0.0), 108.0);
    }

    #[test]
    fn stretch_z_lengthens_features_along_z() {
        let n = (|_: f64, z: f64| z).stretch_z(2.5);
        assert_eq!(n.get(0.0, 5.0), 2.0);
    }

    #[test]
    fn warping_moves_points_but_keeps_the_noises_range() {
        let plain = OpenSimplex2D::new(5).octaves(4).spread(0.06);
        let warp = OpenSimplex2D::new(6)
            .octaves(4)
            .spread(0.03)
            .scaled(-100.0, 100.0);
        let warped = OpenSimplex2D::new(5).octaves(4).spread(0.06).warped(warp);
        let mut differ = 0;
        for i in 0..500 {
            let (x, z) = (i as f64 * 3.7, i as f64 * -2.3);
            let v = warped.get(x, z);
            assert!((-1.0..=1.0).contains(&v));
            differ += (v != plain.get(x, z)) as usize;
        }
        assert!(
            differ > 450,
            "warping barely changed anything ({differ} of 500)"
        );
    }

    #[test]
    fn a_zero_strength_warp_changes_nothing() {
        let warp = OpenSimplex2D::new(6).spread(0.03).scaled(0.0, 0.0);
        let warped = OpenSimplex2D::new(5).spread(0.06).warped(warp);
        let plain = OpenSimplex2D::new(5).spread(0.06);
        for i in 0..50 {
            let (x, z) = (i as f64 * 11.0, i as f64 * 5.0);
            assert_eq!(warped.get(x, z), plain.get(x, z));
        }
    }

    /// Where TFC's own `OpenSimplex2D` moves points, compiled and run for seed 42: with no
    /// `octaves`, a warp has one (20 000 points agreed to the last bit).
    #[test]
    fn a_warp_has_one_octave_like_tfcs() {
        let warp: DomainWarp = OpenSimplex2D::new(42)
            .scaled(-10.0, 10.0)
            .spread(0.05)
            .into();
        for (x, z, to_x, to_z) in [
            (-6266.0, -16340.0, -6272.389430999756, -16337.298435211182),
            (-5790.0, 2581.0, -5791.465829849243, 2582.570082783699),
            (12981.0, 12806.0, 12980.98315346241, 12801.497749328613),
        ] {
            let (ours_x, ours_z) = warp.apply(x, z);
            assert!((ours_x - to_x).abs() < 1e-6, "{x}, {z}: {ours_x}");
            assert!((ours_z - to_z).abs() < 1e-6, "{x}, {z}: {ours_z}");
        }
    }
}
