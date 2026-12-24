//! Where the tooltip for the block looked at goes, and its panel and little pictures: a box
//! at the top of the screen with the block's icon on the left, its name, and under that
//! a tick or cross for whether breaking the block with what's in hand gives anything, then
//! a smaller icon of the tool in hand, if the block needs one. The icons are 3D
//! (drawn by the item renderer) and the name is text; this only says where they go. Pure
//! layout: no wgpu, no game state.

use super::{Rect, SLOT_BACKGROUND, SOLID, UiVertex, push_quad, ui_scale};

/// Sizes, in UI pixels.
const TOP_MARGIN: f32 = 4.0;
const PADDING: f32 = 4.0;
/// The block's icon, and the gap after it.
pub const BLOCK_ICON: f32 = 18.0;
const ICON_GAP: f32 = 4.0;
/// The name's text size.
const TEXT_SIZE: f32 = 8.0;
/// How wide one letter is, as a fraction of the text size: the font is monospaced.
const ADVANCE: f32 = 0.6;
const LINE: f32 = 10.0;
/// The tick or cross, and the smaller icon of what's in hand beside it.
const MARK: f32 = 8.0;
const TOOL_ICON: f32 = 7.0;

/// A tick: it'll give something.
const TICK: [u8; 8] = [
    0b0000000, 0b0000001, 0b0000011, 0b0000110, 0b1001100, 0b1111000, 0b0110000, 0b0000000,
];
/// A cross: it won't.
const CROSS: [u8; 8] = [
    0b0000000, 0b1100011, 0b0110110, 0b0011100, 0b0011100, 0b0110110, 0b1100011, 0b0000000,
];
/// How many pixels wide the pictures are.
const PICTURE_WIDTH: u32 = 7;

const TICK_COLOUR: [f32; 4] = [0.08, 0.75, 0.1, 1.0];
const CROSS_COLOUR: [f32; 4] = [0.8, 0.06, 0.05, 1.0];

/// Where the tooltip's parts go, in screen pixels from the top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TooltipLayout {
    /// The box behind it all.
    pub panel: Rect,
    /// The square the block's icon goes in.
    pub icon: Rect,
    /// The top left of the name.
    pub name: [f32; 2],
    /// The name's text size.
    pub text_size: f32,
    /// The square for the tick or cross.
    pub mark: Rect,
    /// The square for the tool, to the right of the mark.
    pub tool: Rect,
}

/// Lays the tooltip out, centred at the top of the screen.
///
/// * `screen`: The window size in pixels, as (width, height).
/// * `letters`: How long the name is.
pub fn layout(screen: (u32, u32), letters: usize) -> TooltipLayout {
    let s = ui_scale(screen.1) as f32;
    let name_width = letters as f32 * TEXT_SIZE * ADVANCE;
    let second_line = MARK + 2.0 + TOOL_ICON;
    let width = 2.0 * PADDING + BLOCK_ICON + ICON_GAP + name_width.max(second_line);
    let height = 2.0 * PADDING + BLOCK_ICON;
    let left = ((screen.0 as f32 - width * s) / 2.0).floor();
    let top = TOP_MARGIN * s;
    // A rectangle so many UI pixels in from the panel's corner.
    let at = |x: f32, y: f32, w: f32, h: f32| Rect {
        x: left + x * s,
        y: top + y * s,
        w: w * s,
        h: h * s,
    };
    let text_left = PADDING + BLOCK_ICON + ICON_GAP;
    let name = at(text_left, PADDING - 1.0, 0.0, 0.0);
    TooltipLayout {
        panel: at(0.0, 0.0, width, height),
        icon: at(PADDING, PADDING, BLOCK_ICON, BLOCK_ICON),
        name: [name.x, name.y],
        text_size: TEXT_SIZE * s,
        mark: at(text_left, PADDING + LINE, MARK, MARK),
        tool: at(
            text_left + MARK + 2.0,
            PADDING + LINE + 0.5,
            TOOL_ICON,
            TOOL_ICON,
        ),
    }
}

/// The tooltip's panel and flat pictures.
///
/// * `out`: Where to add them.
/// * `layout`: Where they go.
/// * `gives`: Whether breaking the block gives anything.
pub fn push(out: &mut Vec<UiVertex>, layout: &TooltipLayout, gives: bool) {
    push_quad(out, layout.panel, SLOT_BACKGROUND, SOLID);
    let (picture, colour) = if gives {
        (&TICK, TICK_COLOUR)
    } else {
        (&CROSS, CROSS_COLOUR)
    };
    push_picture(out, layout.mark, picture, colour);
}

/// A one-colour pixel picture, filling a square's height.
fn push_picture(out: &mut Vec<UiVertex>, at: Rect, rows: &[u8; 8], colour: [f32; 4]) {
    let pixel = at.h / rows.len() as f32;
    for (y, row) in rows.iter().enumerate() {
        for x in 0..PICTURE_WIDTH {
            if row >> (PICTURE_WIDTH - 1 - x) & 1 != 0 {
                let lit = Rect {
                    x: at.x + x as f32 * pixel,
                    y: at.y + y as f32 * pixel,
                    w: pixel,
                    h: pixel,
                };
                push_quad(out, lit, colour, SOLID);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_centred_at_the_top_and_grows_with_the_name() {
        let short = layout((1920, 1080), 5);
        let long = layout((1920, 1080), 30);
        for l in [short, long] {
            assert!((l.panel.x + l.panel.w / 2.0 - 960.0).abs() <= 1.0);
            assert!(l.panel.y < 100.0);
            // The name fits inside the panel.
            assert!(l.name[0] > l.icon.x + l.icon.w);
        }
        assert!(long.panel.w > short.panel.w);
        assert!(long.name[0] + 30.0 * long.text_size * 0.6 <= long.panel.x + long.panel.w);
    }

    #[test]
    fn the_tool_goes_smaller_to_the_right_of_the_mark() {
        let l = layout((1280, 720), 8);
        assert!(l.tool.x >= l.mark.x + l.mark.w);
        assert!(l.tool.h < l.mark.h);
    }
}
