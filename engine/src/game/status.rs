//! A short message shown for a moment over the hotbar, such as which game mode has just been
//! switched to. Only the words and the timing: it must not depend on rendering.

use crate::world::snapshot::StatusMessage;

/// How long a message is shown, in seconds.
const SHOWN_FOR: f32 = 2.0;
/// How much of that, at the end, it spends fading out.
const FADE: f32 = 0.5;

/// The message showing, if there is one.
#[derive(Clone, Copy, Debug, Default)]
pub struct Status {
    text: &'static str,
    /// Seconds it has left.
    left: f32,
}

impl Status {
    /// Shows a message, in place of any there already.
    ///
    /// * `text`: What it says.
    pub fn show(&mut self, text: &'static str) {
        *self = Status {
            text,
            left: SHOWN_FOR,
        };
    }

    /// Lets time pass.
    ///
    /// * `dt`: The length of the step, in seconds.
    pub fn tick(&mut self, dt: f32) {
        self.left = (self.left - dt).max(0.0);
    }

    /// The message to draw, or `None` once its time is up.
    pub fn current(&self) -> Option<StatusMessage> {
        (self.left > 0.0).then(|| StatusMessage {
            text: self.text,
            opacity: (self.left / FADE).min(1.0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_shows_then_fades_then_goes() {
        let mut status = Status::default();
        assert_eq!(status.current(), None);
        status.show("hello");
        assert_eq!(status.current().map(|m| m.opacity), Some(1.0));
        status.tick(SHOWN_FOR - FADE / 2.0);
        assert!((status.current().unwrap().opacity - 0.5).abs() < 1e-5);
        status.tick(FADE);
        assert_eq!(status.current(), None);
    }
}
