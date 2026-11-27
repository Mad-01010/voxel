//! Time of day: a looping clock and the sky values derived from it.
//!
//! Pure maths, no wgpu and no game state. The game owns a [`TimeOfDay`], asks it for
//! the daylight and sky colour each frame, and hands the numbers to the renderer.

/// Fixed ticks in one full day. At 60 ticks a second this is a 20-minute day.
pub const TICKS_PER_DAY: u32 = 72_000;

/// Sky colour at full day.
const DAY_SKY: [f32; 3] = [0.187821, 0.386429, 1.0];
/// Sky colour at full night: pitch black.
const NIGHT_SKY: [f32; 3] = [0.0, 0.0, 0.0];

/// Sun elevation at which the sky starts to brighten, just below the horizon.
const FADE_START: f32 = -0.1;
/// Sun elevation at which the sky is fully bright, a little above the horizon.
const FADE_END: f32 = 0.25;
/// How much of the way the sky colour is pushed towards white at the horizon, in full daylight.
const HAZE: f32 = 0.35;

/// Smooth 0-to-1 ramp: 0.0 at or below `edge0`, 1.0 at or above `edge1`, eased between.
///
/// * `edge0`, `edge1`: Where the ramp starts and ends. `edge0` must be less than `edge1`.
/// * `x`: The value to map.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A point in the day, stored as whole ticks since midnight so it never drifts.
///
/// 0 is midnight, a quarter of the day is sunrise, half is noon, three quarters is
/// sunset. The tick count is always below [`TICKS_PER_DAY`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeOfDay {
    /// Ticks since midnight, always in `0..TICKS_PER_DAY`.
    ticks: u32,
}

impl TimeOfDay {
    /// Noon: the sun is at its highest and the sky is fully lit.
    pub const NOON: Self = Self {
        ticks: TICKS_PER_DAY / 2,
    };

    /// Moves the clock forward, wrapping past midnight.
    ///
    /// * `ticks`: How many ticks to advance. May be larger than a whole day.
    pub fn advance(&mut self, ticks: u32) {
        self.ticks = (self.ticks + ticks % TICKS_PER_DAY) % TICKS_PER_DAY;
    }

    /// How far through the day this is, from 0.0 (midnight) up to but not including 1.0.
    pub fn fraction(self) -> f32 {
        self.ticks as f32 / TICKS_PER_DAY as f32
    }
    /// The colour of the sky at the horizon, as linear RGB: paler than straight up
    /// by day, and the same as it at night.
    ///
    /// The sky shader uses it for its horizon and distant terrain fades to it, so the
    /// two meet without a seam.
    pub fn horizon_colour(self) -> [f32; 3] {
        let zenith = self.sky_colour();
        let haze = HAZE * self.daylight();
        std::array::from_fn(|i| zenith[i] + (1.0 - zenith[i]) * haze)
    }

    /// The sun's height: 1.0 at noon, -1.0 at midnight, 0.0 at sunrise and sunset.
    ///
    /// A cosine of the day fraction, flipped so noon is the peak.
    pub fn sun_elevation(self) -> f32 {
        -(self.fraction() * std::f32::consts::TAU).cos()
    }

    /// How much sky light reaches the ground, from 0.0 (night) to 1.0 (day).
    ///
    /// Follows the sun's elevation but eases in and out around the horizon, so dusk
    /// and dawn are a gradual fade instead of a switch. Block light is unaffected.
    pub fn daylight(self) -> f32 {
        smoothstep(FADE_START, FADE_END, self.sun_elevation())
    }

    /// The colour of the sky (and the frame's clear colour), linear RGB.
    ///
    /// Blends between [`NIGHT_SKY`] and [`DAY_SKY`] by [`TimeOfDay::daylight`].
    pub fn sky_colour(self) -> [f32; 3] {
        let t = self.daylight();
        std::array::from_fn(|i| NIGHT_SKY[i] + (DAY_SKY[i] - NIGHT_SKY[i]) * t)
    }
    /// The unit vector from the player towards the sun.
    ///
    /// The sun travels in the x-y plane: up out of +x (east) at sunrise, overhead at
    /// noon, down into -x (west) at sunset. Its `y` is [`TimeOfDay::sun_elevation`]. The
    /// moon is always the opposite direction, so it needs no separate maths.
    pub fn sun_direction(self) -> [f32; 3] {
        let angle = (self.fraction() - 0.25) * std::f32::consts::TAU;
        [angle.cos(), angle.sin(), 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clock set to an exact tick, for tests.
    fn at(ticks: u32) -> TimeOfDay {
        TimeOfDay { ticks }
    }

    /// Whether two floats are equal to within `tol`.
    fn approx(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol
    }

    /// Advancing past the end of the day wraps to the start, however far it goes.
    #[test]
    fn advance_wraps_past_midnight() {
        let mut t = at(0);
        t.advance(1);
        assert_eq!(t.ticks, 1);

        let mut t = at(5);
        t.advance(TICKS_PER_DAY);
        assert_eq!(t.ticks, 5, "a whole day later is the same time");

        let mut t = at(TICKS_PER_DAY - 1);
        t.advance(1);
        assert_eq!(
            t.ticks, 0,
            "one tick before midnight, plus one, is midnight"
        );

        // Huge steps must not overflow, and must match the reduced step.
        let mut huge = at(100);
        huge.advance(u32::MAX);
        let mut reduced = at(100);
        reduced.advance(u32::MAX % TICKS_PER_DAY);
        assert_eq!(huge, reduced);
        assert!(huge.ticks < TICKS_PER_DAY);
    }

    /// Noon is the brightest moment and midnight the darkest.
    #[test]
    fn noon_is_bright_and_midnight_is_dark() {
        let noon = TimeOfDay::NOON;
        let midnight = at(0);

        assert!(approx(noon.sun_elevation(), 1.0, 1e-4));
        assert!(approx(midnight.sun_elevation(), -1.0, 1e-4));

        assert!(approx(noon.daylight(), 1.0, 1e-4));
        assert!(approx(midnight.daylight(), 0.0, 1e-4));
    }

    /// Sunrise and sunset sit on the horizon, partway through the fade: not dark, not fully lit.
    #[test]
    fn sunrise_and_sunset_are_mid_fade() {
        for t in [at(TICKS_PER_DAY / 4), at(TICKS_PER_DAY * 3 / 4)] {
            assert!(approx(t.sun_elevation(), 0.0, 1e-3));
            let d = t.daylight();
            assert!(d > 0.05 && d < 0.95, "daylight at the horizon was {d}");
        }
    }

    /// Daylight never leaves 0.0..=1.0 at any tick of the day.
    #[test]
    fn daylight_stays_in_range() {
        for ticks in 0..TICKS_PER_DAY {
            let d = at(ticks).daylight();
            assert!((0.0..=1.0).contains(&d), "daylight {d} at tick {ticks}");
        }
    }

    /// The sky colour stays between the night and day colours on every channel.
    #[test]
    fn sky_colour_stays_between_night_and_day() {
        for ticks in (0..TICKS_PER_DAY).step_by(100) {
            let c = at(ticks).sky_colour();
            for i in 0..3 {
                let (lo, hi) = (NIGHT_SKY[i].min(DAY_SKY[i]), NIGHT_SKY[i].max(DAY_SKY[i]));
                assert!(
                    c[i] >= lo - 1e-6 && c[i] <= hi + 1e-6,
                    "channel {i} was {}",
                    c[i]
                );
            }
        }
    }
    /// At night the horizon is the same colour as the sky overhead.
    #[test]
    fn horizon_matches_the_sky_at_night() {
        let night = at(0);
        for (h, z) in night.horizon_colour().into_iter().zip(night.sky_colour()) {
            assert!(approx(h, z, 1e-4));
        }
    }

    /// By day the horizon is paler than overhead, and never leaves 0..=1.
    #[test]
    fn horizon_is_paler_by_day() {
        let noon = TimeOfDay::NOON;
        for (h, z) in noon.horizon_colour().into_iter().zip(noon.sky_colour()) {
            assert!(h >= z && h <= 1.0);
        }
        assert!(noon.horizon_colour()[0] > noon.sky_colour()[0]);
    }

    /// Daylight rises through the morning and falls through the afternoon, with no
    /// jumps between neighbouring ticks.
    #[test]
    fn daylight_is_smooth() {
        // Steepest case: the smoothstep's slope (1.5 / band width) times the sun's
        // slope per tick (TAU / TICKS_PER_DAY) is about 4e-4, so 1e-3 leaves margin.
        const MAX_STEP: f32 = 1e-3;

        for ticks in 0..TICKS_PER_DAY - 1 {
            let (a, b) = (at(ticks).daylight(), at(ticks + 1).daylight());
            assert!(
                (b - a).abs() < MAX_STEP,
                "jump of {} at tick {ticks}",
                b - a
            );

            // Float noise is far below the real changes, but allow a hair of slack.
            if ticks < TICKS_PER_DAY / 2 {
                assert!(
                    b >= a - 1e-6,
                    "daylight fell in the morning at tick {ticks}"
                );
            } else {
                assert!(
                    b <= a + 1e-6,
                    "daylight rose in the afternoon at tick {ticks}"
                );
            }
        }
    }

    /// The morning is the afternoon in reverse: the same time before and after noon is
    /// equally bright.
    #[test]
    fn morning_mirrors_afternoon() {
        for ticks in 0..TICKS_PER_DAY {
            let mirror = (TICKS_PER_DAY - ticks) % TICKS_PER_DAY;
            assert!(approx(at(ticks).daylight(), at(mirror).daylight(), 1e-4));
        }
    }
    /// Whether two vectors match component by component, to within `tol`.
    fn approx3(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
        (0..3).all(|i| approx(a[i], b[i], tol))
    }

    /// The direction is always a unit vector.
    #[test]
    fn sun_direction_is_unit_length() {
        for ticks in 0..TICKS_PER_DAY {
            let [x, y, z] = at(ticks).sun_direction();
            let length = (x * x + y * y + z * z).sqrt();
            assert!(approx(length, 1.0, 1e-4), "length {length} at tick {ticks}");
        }
    }

    /// Its `y` is the sun's elevation at every tick.
    #[test]
    fn sun_direction_y_is_elevation() {
        for ticks in 0..TICKS_PER_DAY {
            let t = at(ticks);
            assert!(
                approx(t.sun_direction()[1], t.sun_elevation(), 1e-4),
                "mismatch at tick {ticks}"
            );
        }
    }

    /// Noon is straight up, midnight straight down, sunrise east, sunset west.
    #[test]
    fn sun_direction_hits_the_compass_points() {
        let tol = 1e-4;
        let cases = [
            ("midnight", at(0), [0.0, -1.0, 0.0]),
            ("sunrise", at(TICKS_PER_DAY / 4), [1.0, 0.0, 0.0]),
            ("noon", TimeOfDay::NOON, [0.0, 1.0, 0.0]),
            ("sunset", at(TICKS_PER_DAY * 3 / 4), [-1.0, 0.0, 0.0]),
        ];
        for (name, time, expected) in cases {
            let got = time.sun_direction();
            assert!(
                approx3(got, expected, tol),
                "{name}: expected {expected:?}, got {got:?}"
            );
        }
    }

    /// The sun never leaves the x-y plane, so there's no north-south drift.
    #[test]
    fn sun_direction_stays_in_the_east_west_plane() {
        for ticks in (0..TICKS_PER_DAY).step_by(50) {
            assert_eq!(at(ticks).sun_direction()[2], 0.0);
        }
    }
}
