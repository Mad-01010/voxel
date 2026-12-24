//! Where the status message goes: centred, a little above the hotbar. Pure layout: no wgpu,
//! no game state.

use super::{slot_rects, ui_scale};

/// The text's size, in UI pixels.
const TEXT_SIZE: f32 = 8.0;
/// How wide one letter is, as a fraction of the text size: the font is monospaced.
const ADVANCE: f32 = 0.6;
/// The gap between the message and the hotbar, in UI pixels.
const ABOVE_HOTBAR: f32 = 8.0;

/// Lays the message out.
///
/// * `screen`: The window size in pixels, as (width, height).
/// * `letters`: How long the message is.
///
/// Returns its top left and its text size, in screen pixels.
pub fn layout(screen: (u32, u32), letters: usize) -> ([f32; 2], f32) {
    let scale = ui_scale(screen.1);
    let s = scale as f32;
    let width = letters as f32 * TEXT_SIZE * ADVANCE * s;
    let left = ((screen.0 as f32 - width) / 2.0).floor();
    let top = slot_rects(screen, scale)[0].y - (ABOVE_HOTBAR + TEXT_SIZE) * s;
    ([left, top], TEXT_SIZE * s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_is_centred_and_clear_of_the_hotbar() {
        let screen = (800, 600);
        let ([x, y], size) = layout(screen, 10);
        assert!((x + 10.0 * size * ADVANCE / 2.0 - 400.0).abs() <= 1.0);
        assert!(y + size < slot_rects(screen, ui_scale(600))[0].y);
    }
}
