//! Frame timing, summarised once per interval: average and worst frame.
//!
//! The worst frame is the one that matters for hitches. With vsync the average stays
//! near 16.7 ms even when one frame in sixty takes 40.

/// Collects frame times and summarises them once per interval.
pub struct FrameStats {
    /// How long each summary covers, in seconds.
    interval: f32,
    /// Time collected so far in this interval.
    elapsed: f32,
    /// Frames collected so far in this interval.
    frames: u32,
    /// The longest frame so far in this interval, in seconds.
    worst: f32,
}

/// One interval's frame timing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameSummary {
    pub fps: f32,
    pub avg_ms: f32,
    pub worst_ms: f32,
}

impl FrameStats {
    /// * `interval`: How many seconds each summary covers.
    pub fn new(interval: f32) -> Self {
        Self {
            interval,
            elapsed: 0.0,
            frames: 0,
            worst: 0.0,
        }
    }

    /// Records one frame.
    ///
    /// * `dt`: The frame's length, in seconds.
    ///
    /// Returns a summary once an interval's worth of time has been recorded, and starts
    /// the next interval.
    pub fn record(&mut self, dt: f32) -> Option<FrameSummary> {
        self.elapsed += dt;
        self.frames += 1;
        self.worst = self.worst.max(dt);
        if self.elapsed < self.interval {
            return None;
        }
        let summary = FrameSummary {
            fps: self.frames as f32 / self.elapsed,
            avg_ms: 1000.0 * self.elapsed / self.frames as f32,
            worst_ms: 1000.0 * self.worst,
        };
        *self = Self::new(self.interval);
        Some(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_reported_until_the_interval_has_passed() {
        let mut s = FrameStats::new(1.0);
        for _ in 0..59 {
            assert_eq!(s.record(1.0 / 60.0), None);
        }
    }

    #[test]
    fn one_slow_frame_shows_in_the_worst_but_barely_in_the_average() {
        let mut s = FrameStats::new(1.0);
        let mut summary = None;
        for i in 0..61 {
            let dt = if i == 30 { 0.040 } else { 1.0 / 60.0 };
            summary = summary.or(s.record(dt));
        }
        let summary = summary.expect("a second has passed");
        assert!((summary.worst_ms - 40.0).abs() < 1e-3);
        assert!(summary.avg_ms < 17.5, "average was {}", summary.avg_ms);
    }

    #[test]
    fn each_interval_starts_fresh() {
        let mut s = FrameStats::new(0.1);
        assert!(s.record(0.5).is_some()); // one huge frame
        let next = (0..10).find_map(|_| s.record(0.02)).unwrap();
        assert!(
            (next.worst_ms - 20.0).abs() < 1e-3,
            "the old worst frame carried over"
        );
    }
}
