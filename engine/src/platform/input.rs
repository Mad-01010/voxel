use std::collections::HashSet;

/// A keyboard key the game cares about.
///
/// Only the keys the game uses are listed. The platform layer maps `winit`'s key
/// codes onto these and ignores the rest, so a new control needs a new variant here
/// and a mapping there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(dead_code)]
pub enum Key {
    W,
    A,
    S,
    D,
    Space,
    LShift,
    LControl,
    Escape,
    /// Drops the selected item (with [`Key::LControl`], the whole stack).
    Q,
    /// Switches between survival and creative.
    G,
    T,
    /// Skips the calendar a month on.
    Y,
    /// Toggles the debug screen.
    F3,
    /// Unlocks the frame rate, or locks it to the screen's again.
    F4,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
}

impl Key {
    /// The number keys 1 to 9, in order, so slot `i` is `Key::NUMBERS[i]`.
    pub const NUMBERS: [Key; 9] = [
        Key::Num1,
        Key::Num2,
        Key::Num3,
        Key::Num4,
        Key::Num5,
        Key::Num6,
        Key::Num7,
        Key::Num8,
        Key::Num9,
    ];
}

/// A mouse button the game cares about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(dead_code)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// What the player's input devices are doing, as the game wants to read it.
///
/// Two kinds of information are kept apart:
/// - **Held state** (`key_down`, `mouse_down`): true for as long as the key or button
///   is down.
/// - **Edge state** (`key_pressed`, `key_released`, `mouse_pressed`, and the mouse
///   motion and scroll totals): what happened since the last tick. It's cleared by
///   [`InputState::end_tick`], so each press is seen by exactly one tick, however
///   many ticks run in a frame.
///
/// The `on_*` methods are for the platform layer to feed events in; the game only
/// reads.
#[derive(Default)]
pub struct InputState {
    /// Keys currently down.
    held: HashSet<Key>,
    /// Mouse buttons currently down.
    mouse_held: HashSet<MouseButton>,

    /// Keys that went down since the last tick.
    pressed: HashSet<Key>,
    /// Keys that came up since the last tick.
    released: HashSet<Key>,
    /// Mouse buttons that went down since the last tick.
    mouse_pressed: HashSet<MouseButton>,
    /// Total raw mouse movement since the last tick, as (dx, dy).
    mouse_delta: (f32, f32),
    /// Total scroll since the last tick, in whatever units the platform reports.
    scroll: f32,
}

#[allow(dead_code)]
impl InputState {
    /// Whether the key is currently held down.
    ///
    /// * `key`: The key to check.
    pub fn key_down(&self, key: Key) -> bool {
        self.held.contains(&key)
    }

    /// Whether the key went down since the last tick. True for one tick per press.
    ///
    /// * `key`: The key to check.
    pub fn key_pressed(&self, key: Key) -> bool {
        self.pressed.contains(&key)
    }

    /// Whether the key came up since the last tick. True for one tick per release.
    ///
    /// * `key`: The key to check.
    pub fn key_released(&self, key: Key) -> bool {
        self.released.contains(&key)
    }

    /// Whether the mouse button is currently held down.
    ///
    /// * `button`: The button to check.
    pub fn mouse_down(&self, button: MouseButton) -> bool {
        self.mouse_held.contains(&button)
    }

    /// Whether the mouse button went down since the last tick. True for one tick per
    /// click.
    ///
    /// * `button`: The button to check.
    pub fn mouse_pressed(&self, button: MouseButton) -> bool {
        self.mouse_pressed.contains(&button)
    }

    /// How far the mouse moved since the last tick, as raw device movement (dx, dy).
    /// Positive dx is right and positive dy is down.
    pub fn mouse_delta(&self) -> (f32, f32) {
        self.mouse_delta
    }

    /// How much the scroll wheel moved since the last tick.
    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    /// Records a key going down or up.
    ///
    /// Only a change counts: a key that's already held doesn't register as pressed
    /// again, so the operating system's key repeat is ignored, and releasing a key
    /// that isn't held does nothing.
    ///
    /// * `key`: The key that changed.
    /// * `is_held_down`: `true` for a press, `false` for a release.
    pub(crate) fn on_key(&mut self, key: Key, is_held_down: bool) {
        if is_held_down {
            if self.held.insert(key) {
                self.pressed.insert(key);
            }
        } else if self.held.remove(&key) {
            self.released.insert(key);
        }
    }

    /// Records a mouse button going down or up. Only a press is remembered as an
    /// event (`mouse_pressed`); a release just clears the held state.
    ///
    /// * `button`: The button that changed.
    /// * `is_held_down`: `true` for a press, `false` for a release.
    pub(crate) fn on_mouse_button(&mut self, button: MouseButton, is_held_down: bool) {
        if is_held_down {
            if self.mouse_held.insert(button) {
                self.mouse_pressed.insert(button);
            }
        } else {
            self.mouse_held.remove(&button);
        }
    }

    /// Adds raw mouse movement to the running total for this tick.
    ///
    /// Several motion events can arrive between ticks, so they're summed.
    ///
    /// * `dx`: Movement along x, positive to the right.
    /// * `dy`: Movement along y, positive downward.
    pub(crate) fn on_mouse_motion(&mut self, dx: f32, dy: f32) {
        self.mouse_delta.0 += dx;
        self.mouse_delta.1 += dy;
    }

    /// Adds scroll movement to the running total for this tick.
    ///
    /// * `amount`: How far the wheel moved.
    pub(crate) fn on_scroll(&mut self, amount: f32) {
        self.scroll += amount;
    }

    /// Treats everything as let go, for when the window loses focus and the
    /// matching key-up events would never arrive.
    ///
    /// Held keys are recorded as released, so `key_released` fires and nothing is
    /// stuck down. Held mouse buttons are cleared without a release event, since
    /// buttons don't track one.
    pub(crate) fn release_all(&mut self) {
        let held: Vec<Key> = self.held.drain().collect();
        self.released.extend(held);
        self.mouse_held.clear();
    }

    /// Ends a tick: forgets the edge state (presses, releases, mouse motion, scroll)
    /// while keeping what's still held.
    ///
    /// The app calls this after every game update, so the update after it sees only
    /// what happened since.
    pub(crate) fn end_tick(&mut self) {
        self.pressed.clear();
        self.released.clear();
        self.mouse_pressed.clear();
        self.mouse_delta = (0.0, 0.0);
        self.scroll = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(key: Key) -> InputState {
        let mut input = InputState::default();
        input.on_key(key, true);
        input
    }

    // Keys

    #[test]
    fn a_press_is_held_and_pressed_for_one_tick() {
        let mut input = pressed(Key::W);
        assert!(input.key_down(Key::W));
        assert!(input.key_pressed(Key::W));

        input.end_tick();
        assert!(input.key_down(Key::W), "still held");
        assert!(!input.key_pressed(Key::W), "but the press was used up");
    }

    #[test]
    fn key_repeat_is_not_a_new_press() {
        let mut input = pressed(Key::W);
        input.end_tick();
        input.on_key(Key::W, true); // the OS repeating a held key
        assert!(!input.key_pressed(Key::W));
    }

    #[test]
    fn a_release_is_seen_for_one_tick() {
        let mut input = pressed(Key::W);
        input.end_tick();
        input.on_key(Key::W, false);
        assert!(!input.key_down(Key::W));
        assert!(input.key_released(Key::W));

        input.end_tick();
        assert!(!input.key_released(Key::W));
    }

    #[test]
    fn releasing_a_key_that_is_not_held_does_nothing() {
        let mut input = InputState::default();
        input.on_key(Key::W, false);
        assert!(!input.key_released(Key::W));
    }

    #[test]
    fn a_tap_between_ticks_is_still_seen() {
        // Down and up before the game updates: the press must not be lost.
        let mut input = pressed(Key::Space);
        input.on_key(Key::Space, false);
        assert!(input.key_pressed(Key::Space));
        assert!(input.key_released(Key::Space));
        assert!(!input.key_down(Key::Space));
    }

    #[test]
    fn keys_are_independent() {
        let input = pressed(Key::W);
        assert!(!input.key_down(Key::S));
        assert!(!input.key_pressed(Key::S));
    }

    // Mouse buttons

    #[test]
    fn a_click_is_held_and_pressed_for_one_tick() {
        let mut input = InputState::default();
        input.on_mouse_button(MouseButton::Left, true);
        assert!(input.mouse_down(MouseButton::Left));
        assert!(input.mouse_pressed(MouseButton::Left));
        assert!(!input.mouse_pressed(MouseButton::Right));

        input.end_tick();
        assert!(input.mouse_down(MouseButton::Left));
        assert!(!input.mouse_pressed(MouseButton::Left));
    }

    #[test]
    fn a_held_button_does_not_click_again_until_released() {
        let mut input = InputState::default();
        input.on_mouse_button(MouseButton::Left, true);
        input.end_tick();

        input.on_mouse_button(MouseButton::Left, true);
        assert!(
            !input.mouse_pressed(MouseButton::Left),
            "still held: not a new click"
        );

        input.on_mouse_button(MouseButton::Left, false);
        assert!(!input.mouse_down(MouseButton::Left));
        input.end_tick();
        input.on_mouse_button(MouseButton::Left, true);
        assert!(
            input.mouse_pressed(MouseButton::Left),
            "released and pressed again"
        );
    }

    // Motion and scroll

    #[test]
    fn motion_adds_up_within_a_tick_and_resets_after() {
        let mut input = InputState::default();
        input.on_mouse_motion(3.0, -1.0);
        input.on_mouse_motion(2.0, 4.0);
        assert_eq!(input.mouse_delta(), (5.0, 3.0));

        input.end_tick();
        assert_eq!(input.mouse_delta(), (0.0, 0.0));
    }

    #[test]
    fn scroll_adds_up_within_a_tick_and_resets_after() {
        let mut input = InputState::default();
        input.on_scroll(0.25);
        input.on_scroll(-1.0);
        assert_eq!(input.scroll(), -0.75);

        input.end_tick();
        assert_eq!(input.scroll(), 0.0);
    }

    // Losing focus

    #[test]
    fn release_all_lets_go_of_everything() {
        let mut input = pressed(Key::W);
        input.on_key(Key::D, true);
        input.on_mouse_button(MouseButton::Right, true);
        input.end_tick();

        input.release_all();
        for key in [Key::W, Key::D] {
            assert!(!input.key_down(key), "{key:?} stuck down");
            assert!(input.key_released(key), "{key:?} release not reported");
        }
        assert!(!input.mouse_down(MouseButton::Right));
    }

    #[test]
    fn after_release_all_the_next_key_down_is_a_fresh_press() {
        // Coming back to the window with the key still physically down.
        let mut input = pressed(Key::W);
        input.release_all();
        input.end_tick();
        input.on_key(Key::W, true);
        assert!(input.key_pressed(Key::W));
    }
}
