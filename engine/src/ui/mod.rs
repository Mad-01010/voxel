//! The HUD as a list of coloured, textured quads, in screen pixels. Pure layout: no
//! wgpu, no game state, so it can be tested without a window.

pub mod crack;
pub mod icons;
pub mod outline;

use crate::{blocks::BlockId, world::snapshot::HudSnapshot};

/// The texture layer meaning "no texture: draw the colour as it is".
pub const SOLID: u32 = u32::MAX;

/// Window height, in pixels, that one UI pixel is sized for. The UI scales up in
/// whole steps from this, so pixel art stays crisp.
const REFERENCE_HEIGHT: u32 = 270;
/// Slot size and spacing, in UI pixels (before scaling).
const SLOT_SIZE: f32 = 20.0;
const SLOT_GAP: f32 = 2.0;
/// Space between the bottom of the window and the hotbar, in UI pixels.
const BOTTOM_MARGIN: f32 = 4.0;
/// Space between a slot's edge and its icon, in UI pixels.
const ICON_INSET: f32 = 3.0;
/// Thickness of the frame around the selected slot, in UI pixels. The frame sits
/// outside the slot, so this must not exceed `SLOT_GAP` or it would overlap the
/// neighbouring slots.
const SELECTED_BORDER: f32 = 2.0;
/// Crosshair arm length and thickness, in UI pixels.
const CROSSHAIR_LENGTH: f32 = 9.0;
const CROSSHAIR_THICKNESS: f32 = 1.0;

/// Colours are straight (non-premultiplied) RGBA, in linear light.
const SLOT_BACKGROUND: [f32; 4] = [0.0, 0.0, 0.0, 0.45];
const SELECTED_COLOUR: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const CROSSHAIR_COLOUR: [f32; 4] = [1.0, 1.0, 1.0, 0.8];

const _: () = assert!(
    SELECTED_BORDER <= SLOT_GAP,
    "the selection frame would overlap the next slot"
);

/// One corner of a UI triangle. Must match `VertexInput` in `ui.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct UiVertex {
    /// Position in screen pixels from the top-left corner. y grows downwards.
    pub position: [f32; 2],
    /// Position inside the texture, 0..1 on each axis. Unused for solid quads.
    pub uv: [f32; 2],
    /// RGBA. For a textured quad it multiplies the texture's colour (white leaves it
    /// alone, green tints a grayscale grass top); for a solid one it is the colour.
    /// Linear, like everything else, because the surface is sRGB.
    pub colour: [f32; 4],
    /// The texture array layer to sample, or [`SOLID`].
    pub layer: u32,
}

/// An axis-aligned rectangle in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

/// What to draw for a block in a slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Icon {
    /// The texture array layer to show: usually the block's top face.
    pub layer: u32,
    /// Colour multiplier for the texture, linear RGB. White for most blocks.
    pub tint: [f32; 3],
}

/// How many screen pixels one UI pixel covers, as a whole number.
///
/// Whole numbers keep pixel art crisp: a UI pixel is always an exact square of
/// screen pixels. Grows with the window so the hotbar doesn't shrink on 4K.
///
/// * `window_height`: The window's height in pixels.
///
/// Returns at least 1.
pub fn ui_scale(window_height: u32) -> u32 {
    // Integer division rounds down, so 539 px is still scale 1 and 540 is scale 2.
    (window_height / REFERENCE_HEIGHT).max(1)
}

/// The screen rectangle of each hotbar slot, left to right.
///
/// The row is centred horizontally and sits `BOTTOM_MARGIN` above the bottom edge.
///
/// * `screen`: The window size in pixels, as (width, height).
/// * `scale`: Screen pixels per UI pixel, from [`ui_scale`].
pub fn slot_rects(screen: (u32, u32), scale: u32) -> [Rect; 9] {
    let s = scale as f32;
    let size = SLOT_SIZE * s;
    let gap = SLOT_GAP * s;

    // Nine slots with eight gaps between them.
    let row_width = 9.0 * size + 8.0 * gap;
    // Centre it: half of the spare width on each side. `floor` snaps to a whole
    // pixel, so an odd window width doesn't leave the edges on a half pixel (which
    // would blur them). The two sides can differ by one pixel, which nobody sees.
    let left = ((screen.0 as f32 - row_width) / 2.0).floor();
    let top = screen.1 as f32 - BOTTOM_MARGIN * s - size;

    std::array::from_fn(|i| Rect {
        x: left + i as f32 * (size + gap),
        y: top,
        w: size,
        h: size,
    })
}

/// Shrinks a rectangle by `by` on every side. A negative `by` grows it instead.
///
/// * `rect`: The rectangle to change.
/// * `by`: How far to move each edge inwards, in screen pixels.
fn inset(rect: Rect, by: f32) -> Rect {
    Rect {
        x: rect.x + by,
        y: rect.y + by,
        w: rect.w - 2.0 * by,
        h: rect.h - 2.0 * by,
    }
}

/// Appends two triangles covering `rect`.
///
/// The texture's corners map to the rectangle's corners, so a textured quad shows the
/// whole image stretched over it.
///
/// * `out`: The vertex list to add to.
/// * `rect`: The area to fill, in screen pixels.
/// * `colour`: RGBA, as in [`UiVertex::colour`].
/// * `layer`: The texture layer, or [`SOLID`].
fn push_quad(out: &mut Vec<UiVertex>, rect: Rect, colour: [f32; 4], layer: u32) {
    let (x0, y0) = (rect.x, rect.y);
    let (x1, y1) = (rect.x + rect.w, rect.y + rect.h);
    let vertex = |x: f32, y: f32, u: f32, v: f32| UiVertex {
        position: [x, y],
        uv: [u, v],
        colour,
        layer,
    };

    let top_left = vertex(x0, y0, 0.0, 0.0);
    let top_right = vertex(x1, y0, 1.0, 0.0);
    let bottom_right = vertex(x1, y1, 1.0, 1.0);
    let bottom_left = vertex(x0, y1, 0.0, 1.0);

    // Two triangles sharing the top-left to bottom-right diagonal.
    out.extend([
        top_left,
        top_right,
        bottom_right,
        top_left,
        bottom_right,
        bottom_left,
    ]);
}

/// Appends a hollow rectangle: four solid bars along the edges of `rect`.
///
/// The bars sit inside `rect`, so the outer edge of the frame is `rect`'s edge.
///
/// * `out`: The vertex list to add to.
/// * `rect`: The outer edge of the frame, in screen pixels.
/// * `thickness`: The width of the bars, in screen pixels.
/// * `colour`: RGBA, as in [`UiVertex::colour`].
fn push_frame(out: &mut Vec<UiVertex>, rect: Rect, thickness: f32, colour: [f32; 4]) {
    let Rect { x, y, w, h } = rect;
    let t = thickness;
    // The top and bottom bars run the full width. The side bars fit between them, so
    // the corners are covered once, not twice (which would show if the colour is see-through).
    push_quad(out, Rect { x, y, w, h: t }, colour, SOLID);
    push_quad(
        out,
        Rect {
            x,
            y: y + h - t,
            w,
            h: t,
        },
        colour,
        SOLID,
    );
    push_quad(
        out,
        Rect {
            x,
            y: y + t,
            w: t,
            h: h - 2.0 * t,
        },
        colour,
        SOLID,
    );
    push_quad(
        out,
        Rect {
            x: x + w - t,
            y: y + t,
            w: t,
            h: h - 2.0 * t,
        },
        colour,
        SOLID,
    );
}

/// Everything the HUD draws this frame, as a flat list of triangles (6 vertices per
/// quad): crosshair, then the hotbar backgrounds, then the selected slot's frame, then
/// the icons.
///
/// Later quads draw over earlier ones, so the order here is the stacking order.
///
/// * `hud`: What the HUD should show.
/// * `screen`: The window size in pixels, as (width, height).
/// * `icon`: Looks up how to draw a block's icon. A parameter, so this module
///   doesn't need to know about textures.
///
/// # Panics
/// If `hud.selected` is 9 or more.
pub fn hud_vertices(
    hud: &HudSnapshot,
    screen: (u32, u32),
    icon: impl Fn(BlockId) -> Icon,
) -> Vec<UiVertex> {
    let scale = ui_scale(screen.1);
    let s = scale as f32;
    let mut out = Vec::new();

    // Crosshair: two thin bars crossing at the middle of the screen. `floor` keeps
    // them on whole pixels, as for the slots.
    let (cx, cy) = (screen.0 as f32 / 2.0, screen.1 as f32 / 2.0);
    let length = CROSSHAIR_LENGTH * s;
    let thickness = CROSSHAIR_THICKNESS * s;
    let horizontal = Rect {
        x: (cx - length / 2.0).floor(),
        y: (cy - thickness / 2.0).floor(),
        w: length,
        h: thickness,
    };
    let vertical = Rect {
        x: (cx - thickness / 2.0).floor(),
        y: (cy - length / 2.0).floor(),
        w: thickness,
        h: length,
    };
    push_quad(&mut out, horizontal, CROSSHAIR_COLOUR, SOLID);
    push_quad(&mut out, vertical, CROSSHAIR_COLOUR, SOLID);

    // Hotbar: a see-through dark square behind each slot.
    let slots = slot_rects(screen, scale);
    for rect in slots {
        push_quad(&mut out, rect, SLOT_BACKGROUND, SOLID);
    }

    // The selected slot's frame goes just outside the slot. It's a hollow frame, not a
    // solid square behind the slot, because the background is see-through and would
    // show the solid square through it.
    let border = SELECTED_BORDER * s;
    push_frame(
        &mut out,
        inset(slots[hud.selected], -border),
        border,
        SELECTED_COLOUR,
    );

    // Icons last, so they sit on top of the backgrounds. Empty slots draw nothing.
    for (rect, block) in slots.iter().zip(hud.hotbar) {
        if let Some(block) = block {
            let icon = icon(block);
            let [r, g, b] = icon.tint;
            push_quad(
                &mut out,
                inset(*rect, ICON_INSET * s),
                [r, g, b, 1.0],
                icon.layer,
            );
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A HUD with the first `full` slots holding stone.
    fn hud(selected: usize, full: usize) -> HudSnapshot {
        HudSnapshot {
            hotbar: std::array::from_fn(|i| (i < full).then_some(BlockId::Stone)),
            selected,
        }
    }

    /// An icon that doesn't depend on any real textures.
    fn plain_icon(_: BlockId) -> Icon {
        Icon {
            layer: 3,
            tint: [1.0; 3],
        }
    }

    /// Whether two floats are equal to within `tol`.
    fn approx(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol
    }

    /// The window sizes the tests try.
    const SCREENS: [(u32, u32); 4] = [(800, 600), (1280, 720), (1920, 1080), (3840, 2160)];

    /// The scale is never below 1, and never shrinks as the window grows.
    #[test]
    fn scale_is_at_least_one_and_grows() {
        assert_eq!(ui_scale(0), 1, "a zero-height window must not give scale 0");
        assert_eq!(ui_scale(269), 1);
        assert_eq!(ui_scale(270), 1);
        assert_eq!(ui_scale(540), 2);

        let mut previous = ui_scale(0);
        for height in 0..4000 {
            let now = ui_scale(height);
            assert!(now >= previous, "scale fell at height {height}");
            previous = now;
        }
    }

    /// The nine slots are in a row, in order, the same size, and centred on the screen.
    #[test]
    fn slots_are_centred_in_a_row() {
        for (width, height) in SCREENS.into_iter().chain([(1921, 1081)]) {
            let scale = ui_scale(height);
            let slots = slot_rects((width, height), scale);

            for pair in slots.windows(2) {
                assert!(pair[1].x > pair[0].x, "slots out of order");
                assert_eq!(pair[0].y, pair[1].y, "slots not in a row");
                assert_eq!(pair[0].w, pair[1].w);
            }

            let left_space = slots[0].x;
            let right_space = width as f32 - (slots[8].x + slots[8].w);
            assert!(
                approx(left_space, right_space, 1.0),
                "{width}x{height}: {left_space} left vs {right_space} right"
            );

            let bottom_space = height as f32 - (slots[0].y + slots[0].h);
            assert_eq!(bottom_space, BOTTOM_MARGIN * scale as f32);
        }
    }

    /// Every vertex is inside the window, even for the selected slot's frame.
    #[test]
    fn everything_is_on_screen() {
        for (width, height) in SCREENS {
            for selected in 0..9 {
                for v in hud_vertices(&hud(selected, 9), (width, height), plain_icon) {
                    assert!(
                        (0.0..=width as f32).contains(&v.position[0])
                            && (0.0..=height as f32).contains(&v.position[1]),
                        "{:?} is off a {width}x{height} screen (slot {selected})",
                        v.position
                    );
                }
            }
        }
    }

    /// The vertex count is always a multiple of 6: whole quads only.
    #[test]
    fn output_is_whole_quads() {
        for full in [0, 1, 9] {
            let count = hud_vertices(&hud(0, full), (1920, 1080), plain_icon).len();
            assert_eq!(count % 6, 0, "{count} vertices with {full} slots full");
        }
    }

    /// An empty slot gets no icon, so it has fewer quads than a full one.
    #[test]
    fn empty_slots_have_no_icon() {
        let none = hud_vertices(&hud(0, 0), (1920, 1080), plain_icon).len();
        let one = hud_vertices(&hud(0, 1), (1920, 1080), plain_icon).len();
        let all = hud_vertices(&hud(0, 9), (1920, 1080), plain_icon).len();
        assert_eq!(one, none + 6, "one icon is one quad");
        assert_eq!(all, none + 6 * 9);
    }

    /// The selected slot's frame surrounds that slot, and moves when the selection does.
    #[test]
    fn selection_moves_the_highlight() {
        let screen = (1920, 1080);
        let scale = ui_scale(screen.1);
        let slots = slot_rects(screen, scale);
        let border = SELECTED_BORDER * scale as f32;

        for selected in [0, 4, 8] {
            let frame: Vec<UiVertex> = hud_vertices(&hud(selected, 9), screen, plain_icon)
                .into_iter()
                .filter(|v| v.layer == SOLID && v.colour == SELECTED_COLOUR)
                .collect();
            assert!(!frame.is_empty(), "no frame for slot {selected}");

            let min_x = frame.iter().map(|v| v.position[0]).fold(f32::MAX, f32::min);
            let max_x = frame.iter().map(|v| v.position[0]).fold(f32::MIN, f32::max);
            let min_y = frame.iter().map(|v| v.position[1]).fold(f32::MAX, f32::min);
            let max_y = frame.iter().map(|v| v.position[1]).fold(f32::MIN, f32::max);

            let slot = slots[selected];
            assert_eq!(min_x, slot.x - border);
            assert_eq!(max_x, slot.x + slot.w + border);
            assert_eq!(min_y, slot.y - border);
            assert_eq!(max_y, slot.y + slot.h + border);
        }
    }

    /// The crosshair is at the middle of the screen.
    #[test]
    fn crosshair_is_centred() {
        for (width, height) in SCREENS.into_iter().chain([(1921, 1081)]) {
            let cross: Vec<UiVertex> = hud_vertices(&hud(0, 0), (width, height), plain_icon)
                .into_iter()
                .filter(|v| v.colour == CROSSHAIR_COLOUR)
                .collect();
            let xs = cross.iter().map(|v| v.position[0]);
            let ys = cross.iter().map(|v| v.position[1]);
            let centre_x =
                (xs.clone().fold(f32::MAX, f32::min) + xs.fold(f32::MIN, f32::max)) / 2.0;
            let centre_y =
                (ys.clone().fold(f32::MAX, f32::min) + ys.fold(f32::MIN, f32::max)) / 2.0;
            assert!(approx(centre_x, width as f32 / 2.0, 1.0));
            assert!(approx(centre_y, height as f32 / 2.0, 1.0));
        }
    }
    /// Each icon uses the layer and tint it was given, and sits inside its own slot.
    #[test]
    fn icons_show_their_block_inside_their_own_slot() {
        let screen = (1920, 1080);
        let scale = ui_scale(screen.1);
        let slots = slot_rects(screen, scale);
        let icon = |block: BlockId| match block {
            BlockId::DIRT => Icon {
                layer: 1,
                tint: [0.2, 0.9, 0.3],
            },
            _ => Icon {
                layer: 7,
                tint: [1.0; 3],
            },
        };
        let mut hotbar = [None; 9];
        hotbar[5] = Some(BlockId::DIRT);
        let hud = HudSnapshot {
            hotbar,
            selected: 0,
        };

        let icons: Vec<UiVertex> = hud_vertices(&hud, screen, icon)
            .into_iter()
            .filter(|v| v.layer != SOLID)
            .collect();
        assert_eq!(icons.len(), 6, "one icon quad");
        let inner = inset(slots[5], ICON_INSET * scale as f32);
        for v in &icons {
            assert_eq!(v.layer, 1);
            assert_eq!(v.colour, [0.2, 0.9, 0.3, 1.0], "tint, fully opaque");
            let [x, y] = v.position;
            assert!(
                x >= inner.x && x <= inner.x + inner.w && y >= inner.y && y <= inner.y + inner.h
            );
        }
    }

    /// Icons are drawn last, so nothing covers them.
    #[test]
    fn icons_are_drawn_on_top() {
        let vertices = hud_vertices(&hud(0, 9), (1920, 1080), plain_icon);
        let first_icon = vertices.iter().position(|v| v.layer != SOLID).unwrap();
        assert!(vertices[first_icon..].iter().all(|v| v.layer != SOLID));
    }

    /// A quad's texture covers it exactly once, the right way up.
    #[test]
    fn a_quad_maps_the_whole_texture_with_v_running_down() {
        let mut out = Vec::new();
        let rect = Rect {
            x: 10.0,
            y: 20.0,
            w: 30.0,
            h: 40.0,
        };
        push_quad(&mut out, rect, [1.0; 4], 0);
        assert_eq!(out.len(), 6);
        for v in &out {
            let expected_uv = [
                (v.position[0] - rect.x) / rect.w,
                (v.position[1] - rect.y) / rect.h,
            ];
            assert_eq!(v.uv, expected_uv, "at {:?}", v.position);
        }
    }

    /// The frame's four bars cover the ring between its outer and inner edge exactly
    /// once: no gaps, and no doubled corners (which would show, as the colour may be
    /// see-through).
    #[test]
    fn a_frame_covers_its_ring_exactly_once() {
        let mut out = Vec::new();
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 24.0,
            h: 24.0,
        };
        let t = 2.0;
        push_frame(&mut out, rect, t, [1.0; 4]);
        assert_eq!(out.len(), 4 * 6);

        let area: f32 = out
            .chunks(6)
            .map(|q| {
                let xs = q.iter().map(|v| v.position[0]);
                let ys = q.iter().map(|v| v.position[1]);
                let w = xs.clone().fold(f32::MIN, f32::max) - xs.fold(f32::MAX, f32::min);
                let h = ys.clone().fold(f32::MIN, f32::max) - ys.fold(f32::MAX, f32::min);
                w * h
            })
            .sum();
        let inner = inset(rect, t);
        assert_eq!(area, rect.w * rect.h - inner.w * inner.h);
    }

    #[test]
    #[should_panic]
    fn selecting_a_slot_past_the_end_panics() {
        hud_vertices(&hud(9, 0), (1920, 1080), plain_icon);
    }
}
