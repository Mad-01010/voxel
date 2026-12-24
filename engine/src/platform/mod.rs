//! The boundary with the operating system: the window, and turning `winit` events
//! into the game's own input and window state. Nothing past this file needs to know
//! about `winit`.

pub mod app;
pub mod frame_stats;
pub mod input;
pub mod timing;

use std::sync::Arc;

use winit::{
    event::{DeviceEvent, ElementState, MouseScrollDelta, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window},
};

use crate::platform::input::{InputState, Key};

/// Converts a scroll event to the game's units: one wheel notch is 1.0.
///
/// Touchpads report pixels instead of notches; 20 pixels counts as one notch.
///
/// * `delta`: The scroll from `winit`.
fn scroll_amount(delta: &MouseScrollDelta) -> f32 {
    match delta {
        MouseScrollDelta::LineDelta(_, y) => *y,
        MouseScrollDelta::PixelDelta(p) => p.y as f32 / 20.0,
    }
}

/// Maps a mouse button to the game's own [`crate::platform::input::MouseButton`].
///
/// * `button`: The button from `winit`.
///
/// Returns `None` for buttons the game doesn't use (back, forward, and extras).
fn map_button(button: winit::event::MouseButton) -> Option<crate::platform::input::MouseButton> {
    use crate::platform::input::MouseButton as Game;
    use winit::event::MouseButton as Winit;
    match button {
        Winit::Left => Some(Game::Left),
        Winit::Right => Some(Game::Right),
        Winit::Middle => Some(Game::Middle),
        _ => None,
    }
}

/// The window's current size and state, as the rest of the app needs to see them.
#[derive(Clone, Copy, Debug)]
pub struct WindowInfo {
    /// The drawable size in physical pixels, as (width, height).
    pub size: (u32, u32),
    /// How many physical pixels there are per logical one (2.0 on a high-DPI screen).
    pub scale_factor: f64,
    /// Whether the window has keyboard focus.
    pub focused: bool,
}

impl WindowInfo {
    /// Whether there's anything to draw onto.
    ///
    /// False when either dimension is zero, which is what a minimised window reports
    /// on some platforms and which can't be rendered to.
    pub fn is_renderable(&self) -> bool {
        self.size.0 > 0 && self.size.1 > 0
    }
}

/// Something that happened to the window that the app needs to act on.
///
/// Key presses, clicks and mouse motion aren't events like this: they go into
/// [`InputState`] instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformEvent {
    /// The user asked to close the window.
    CloseRequested,
    /// The window changed size. The new size is in [`WindowInfo`].
    Resized,
    /// The window lost focus. Input has already been released and the cursor freed.
    FocusLost,
    /// The window gained focus.
    FocusGained,
}

/// The window, and everything learned from it: input, window state, and a queue of
/// events for the app.
pub struct Platform {
    /// The window itself, shared with the renderer's surface.
    window: Arc<Window>,
    /// The keyboard and mouse state, kept up to date from window and device events.
    pub input: InputState,
    /// The window's size, scale factor and focus.
    pub window_info: WindowInfo,
    /// Events not yet taken by the app.
    events: Vec<PlatformEvent>,
    /// Whether the cursor is currently grabbed and hidden. Mouse motion is only
    /// recorded while this is true.
    captured: bool,
}

impl Platform {
    /// Wraps a window, reading its starting size and scale factor.
    ///
    /// Starts with focus assumed and the cursor free: the app asks for capture
    /// through [`Platform::set_captured`].
    ///
    /// * `window`: The window to manage.
    pub fn new(window: Arc<Window>) -> Self {
        let size = window.inner_size();
        let window_info = WindowInfo {
            size: (size.width, size.height),
            scale_factor: window.scale_factor(),
            focused: true,
        };
        Self {
            window,
            input: InputState::default(),
            window_info,
            events: Vec::new(),
            captured: false,
        }
    }

    /// The window. The renderer needs a handle to it to create its surface.
    pub fn window(&self) -> &Arc<Window> {
        &self.window
    }

    /// Asks the window system for another redraw, so frames keep coming.
    pub fn request_redraw(&self) {
        self.window.request_redraw();
    }

    /// Hands over every event since the last call, oldest first, and clears the queue.
    pub fn take_events(&mut self) -> Vec<PlatformEvent> {
        std::mem::take(&mut self.events)
    }

    /// Takes in an event for the window.
    ///
    /// Updates [`WindowInfo`] and [`InputState`] as needed, and queues a
    /// [`PlatformEvent`] for the things the app must react to. Losing focus also lets
    /// go of every held key and button and frees the cursor, since the matching
    /// release events would otherwise never arrive. Events the game doesn't use are
    /// ignored: unmapped keys, extra mouse buttons, and the rest.
    ///
    /// * `event`: The window event from `winit`.
    pub fn handle_window_event(&mut self, event: &WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.events.push(PlatformEvent::CloseRequested),
            WindowEvent::Resized(size) => {
                self.window_info.size = (size.width, size.height);
                self.events.push(PlatformEvent::Resized);
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.window_info.scale_factor = *scale_factor;
            }
            WindowEvent::Focused(focused) => {
                self.window_info.focused = *focused;
                if *focused {
                    self.events.push(PlatformEvent::FocusGained);
                } else {
                    self.input.release_all();
                    self.set_captured(false);
                    self.events.push(PlatformEvent::FocusLost);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key
                    && let Some(key) = map_key(code)
                {
                    self.input.on_key(key, event.state == ElementState::Pressed);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => self.input.on_scroll(scroll_amount(delta)),
            WindowEvent::MouseInput { state, button, .. } => {
                if let Some(b) = map_button(*button) {
                    self.input
                        .on_mouse_button(b, *state == ElementState::Pressed);
                }
            }
            _ => {}
        }
    }

    /// Takes in an event that isn't tied to the window.
    ///
    /// Raw mouse motion is recorded only while the cursor is captured. This is what
    /// stops the camera turning when the cursor is free and being used on the desktop.
    ///
    /// * `event`: The device event from `winit`.
    pub fn handle_device_event(&mut self, event: &DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && self.captured
        {
            self.input.on_mouse_motion(*dx as f32, *dy as f32);
        }
    }

    /// Grabs or frees the cursor.
    ///
    /// Capturing tries to lock the cursor in place first, and falls back to confining
    /// it to the window if the platform doesn't support locking (different systems
    /// support different modes). The cursor is hidden while captured. If neither grab
    /// works, nothing changes and the cursor stays free, so the caller can try again
    /// on a later frame. Does nothing if the cursor is already in the requested state.
    ///
    /// * `captured`: `true` to grab and hide the cursor, `false` to free and show it.
    pub fn set_captured(&mut self, captured: bool) {
        if self.captured == captured {
            return;
        }
        if captured {
            let grabbed = self
                .window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
                .is_ok();
            if !grabbed {
                return;
            }
            self.window.set_cursor_visible(false);
        } else {
            let _ = self.window.set_cursor_grab(CursorGrabMode::None);
            self.window.set_cursor_visible(true);
        }
        self.captured = captured; // <- this line
    }
}

/// Maps a physical key to the game's own [`Key`].
///
/// Physical key codes are positions on the keyboard (the key where W is on a QWERTY
/// layout), so the controls stay in the same place on other layouts such as AZERTY.
///
/// * `code`: The key code from `winit`.
///
/// Returns `None` for keys the game doesn't use.
fn map_key(code: KeyCode) -> Option<Key> {
    Some(match code {
        KeyCode::KeyW => Key::W,
        KeyCode::KeyA => Key::A,
        KeyCode::KeyS => Key::S,
        KeyCode::KeyD => Key::D,
        KeyCode::Space => Key::Space,
        KeyCode::ShiftLeft => Key::LShift,
        KeyCode::ControlLeft => Key::LControl,
        KeyCode::KeyQ => Key::Q,
        KeyCode::KeyG => Key::G,
        KeyCode::Escape => Key::Escape,
        KeyCode::KeyT => Key::T,
        KeyCode::KeyY => Key::Y,
        KeyCode::F3 => Key::F3,
        KeyCode::F4 => Key::F4,
        KeyCode::Digit1 => Key::Num1,
        KeyCode::Digit2 => Key::Num2,
        KeyCode::Digit3 => Key::Num3,
        KeyCode::Digit4 => Key::Num4,
        KeyCode::Digit5 => Key::Num5,
        KeyCode::Digit6 => Key::Num6,
        KeyCode::Digit7 => Key::Num7,
        KeyCode::Digit8 => Key::Num8,
        KeyCode::Digit9 => Key::Num9,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;

    fn info(width: u32, height: u32) -> WindowInfo {
        WindowInfo {
            size: (width, height),
            scale_factor: 1.0,
            focused: true,
        }
    }

    #[test]
    fn a_window_with_area_is_renderable() {
        assert!(info(1280, 720).is_renderable());
        assert!(info(1, 1).is_renderable());
    }

    #[test]
    fn a_minimised_window_is_not_renderable() {
        assert!(!info(0, 0).is_renderable());
        assert!(!info(0, 720).is_renderable());
        assert!(!info(1280, 0).is_renderable());
    }

    #[test]
    fn the_movement_and_control_keys_are_mapped() {
        let expected = [
            (KeyCode::KeyW, Key::W),
            (KeyCode::KeyA, Key::A),
            (KeyCode::KeyS, Key::S),
            (KeyCode::KeyD, Key::D),
            (KeyCode::Space, Key::Space),
            (KeyCode::ShiftLeft, Key::LShift),
            (KeyCode::ControlLeft, Key::LControl),
            (KeyCode::KeyQ, Key::Q),
            (KeyCode::KeyG, Key::G),
            (KeyCode::Escape, Key::Escape),
            (KeyCode::KeyT, Key::T),
            (KeyCode::KeyY, Key::Y),
            (KeyCode::F3, Key::F3),
            (KeyCode::F4, Key::F4),
        ];
        for (code, key) in expected {
            assert_eq!(map_key(code), Some(key), "{code:?}");
        }
    }

    #[test]
    fn digit_keys_map_to_hotbar_slots_in_order() {
        // The hotbar picks slot i with Key::NUMBERS[i], so Digit1 must be slot 0.
        let digits = [
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::Digit4,
            KeyCode::Digit5,
            KeyCode::Digit6,
            KeyCode::Digit7,
            KeyCode::Digit8,
            KeyCode::Digit9,
        ];
        for (slot, code) in digits.into_iter().enumerate() {
            assert_eq!(map_key(code), Some(Key::NUMBERS[slot]), "{code:?}");
        }
    }

    #[test]
    fn unused_keys_are_ignored() {
        for code in [
            KeyCode::KeyZ,
            KeyCode::Digit0,
            KeyCode::ShiftRight,
            KeyCode::F1,
        ] {
            assert_eq!(map_key(code), None, "{code:?}");
        }
    }

    #[test]
    fn a_wheel_notch_is_one_step_and_touchpad_pixels_are_scaled() {
        assert_eq!(scroll_amount(&MouseScrollDelta::LineDelta(0.0, 1.0)), 1.0);
        assert_eq!(scroll_amount(&MouseScrollDelta::LineDelta(0.0, -2.0)), -2.0);
        assert_eq!(
            scroll_amount(&MouseScrollDelta::PixelDelta(PhysicalPosition::new(
                0.0, 40.0
            ))),
            2.0
        );
    }

    #[test]
    fn horizontal_scroll_is_ignored() {
        assert_eq!(scroll_amount(&MouseScrollDelta::LineDelta(3.0, 0.0)), 0.0);
        assert_eq!(
            scroll_amount(&MouseScrollDelta::PixelDelta(PhysicalPosition::new(
                60.0, 0.0
            ))),
            0.0
        );
    }

    #[test]
    fn the_three_main_mouse_buttons_are_mapped_and_extras_ignored() {
        use crate::platform::input::MouseButton as Game;
        use winit::event::MouseButton as Winit;
        assert_eq!(map_button(Winit::Left), Some(Game::Left));
        assert_eq!(map_button(Winit::Right), Some(Game::Right));
        assert_eq!(map_button(Winit::Middle), Some(Game::Middle));
        for extra in [Winit::Back, Winit::Forward, Winit::Other(7)] {
            assert_eq!(map_button(extra), None, "{extra:?}");
        }
    }
}
