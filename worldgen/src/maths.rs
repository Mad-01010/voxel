//! Small maths helpers, matching TFC's (Minecraft's `Mth`) so formulas port across directly.

/// Linear interpolation: `start` when `delta` is 0, `end` when it's 1, and beyond outside that.
/// Note the argument order matches TFC's `Mth.lerp(delta, start, end)`, *not* `f32::lerp`-style
/// `(start, end, t)` APIs you might see elsewhere.
pub fn lerp(delta: f32, start: f32, end: f32) -> f32 {
    start + delta * (end - start)
}

/// Maps `value` from the range `from_min..from_max` to `to_min..to_max`, clamping so the
/// result never leaves the target range (TFC's `Mth.clampedMap`).
///
/// Steps: `t = (value - from_min) / (from_max - from_min)`, clamp `t` to `0..=1`, then
/// `lerp(t, to_min, to_max)`. Ranges may run backwards (`to_min > to_max`), which simply
/// inverts the mapping: `clamped_map(d, 0, 12, 1, 0)` is 1 at d = 0 and fades to 0 by d = 12.
pub fn clamped_map(value: f32, from_min: f32, from_max: f32, to_min: f32, to_max: f32) -> f32 {
    let t = ((value - from_min) / (from_max - from_min)).clamp(0.0, 1.0);
    lerp(t, to_min, to_max)
}

/// A triangle wave in `[-1, 1]` with period `1 / frequency`: 0 at `value = 0`, rising to 1 a
/// quarter period later, back to 0 at half, down to -1 at three quarters (TFC's `triangle`).
///
/// TFC: `|4 * f * v + 1 - 4 * floor(f * v + 0.75)| - 1`.
///
/// This is how TFC makes climate bands: temperature is a triangle wave along z, so cold and
/// hot "poles" alternate forever; rainfall is one along x.
pub fn triangle(frequency: f64, value: f64) -> f64 {
    let inner = 4.0 * frequency * value + 1.0 - 4.0 * (frequency * value + 0.75).floor();
    inner.abs() - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn lerp_cases() {
        assert!(close(lerp(0.0, 3.0, 7.0), 3.0));
        assert!(close(lerp(1.0, 3.0, 7.0), 7.0));
        assert!(close(lerp(0.25, 3.0, 7.0), 4.0));
        assert!(
            close(lerp(-0.5, 3.0, 7.0), 1.0),
            "extrapolates outside 0..1"
        );
    }

    #[test]
    fn clamped_map_cases() {
        assert!(close(clamped_map(4.0, 2.0, 6.0, 0.0, 1.0), 0.5));
        assert!(
            close(clamped_map(-10.0, 2.0, 6.0, 0.0, 1.0), 0.0),
            "clamped below"
        );
        assert!(
            close(clamped_map(99.0, 2.0, 6.0, 0.0, 1.0), 1.0),
            "clamped above"
        );
        assert!(
            close(clamped_map(3.0, 0.0, 12.0, 1.0, 0.0), 0.75),
            "backwards target range"
        );
        assert!(
            close(clamped_map(0.05, -0.8, 0.9, -0.07, 0.23), 0.08),
            "TFC's oceanic influence range"
        );
    }

    #[test]
    fn triangle_shape() {
        let f = 0.01; // period 100
        let at = |v: f64| triangle(f, v);
        assert!(at(0.0).abs() < 1e-9);
        assert!((at(25.0) - 1.0).abs() < 1e-9);
        assert!(at(50.0).abs() < 1e-9);
        assert!((at(75.0) + 1.0).abs() < 1e-9);
        assert!((at(12.5) - 0.5).abs() < 1e-9, "linear in between");
        assert!((at(-25.0) + 1.0).abs() < 1e-9, "works for negatives");
        assert!((at(325.0) - 1.0).abs() < 1e-9, "repeats every period");
        // Continuous: no jumps anywhere.
        for i in -1000..1000 {
            let v = i as f64 * 0.37;
            assert!((at(v) - at(v + 0.01)).abs() < 0.001, "jump at {v}");
            assert!((-1.0..=1.0).contains(&at(v)));
        }
    }
}
