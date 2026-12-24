//! Application layer. Transmits events from Platform and Input
//! into `winit` events and renderer calls.

use std::{sync::Arc, time::Instant};

use winit::{
    application::ApplicationHandler, event::WindowEvent, event_loop::ActiveEventLoop,
    window::Window,
};

use crate::{
    game::{Game, save::default_folder},
    platform::frame_stats::{FrameStats, FrameSummary},
    platform::{Platform, PlatformEvent, input::Key},
    render::Renderer,
};

/// Adds one frame's time to the simulation clock and returns how many fixed ticks to run.
///
/// The frame time is capped at [`MAX_FRAME_DT`], so a stall can't trigger a huge burst of
/// catch-up ticks. Whatever is left after the last whole [`TICK`] stays in `accumulator` for
/// the next frame, so no time is lost.
///
/// * `accumulator`: Unsimulated time carried between frames, in seconds.
/// * `frame_dt`: How long the frame took, in seconds.
fn advance_clock(accumulator: &mut f32, frame_dt: f32) -> u32 {
    *accumulator += frame_dt.min(MAX_FRAME_DT);
    let mut ticks = 0;
    while *accumulator >= TICK {
        *accumulator -= TICK;
        ticks += 1;
    }
    ticks
}

/// Fixed simulation steps a second.
pub const STEPS_PER_SECOND: u64 = 60;

/// Length of one fixed simulation step, in seconds (1/60 s, so 60 updates per second).
const TICK: f32 = 1.0 / STEPS_PER_SECOND as f32;

/// The longest frame time, in seconds, that is added to the simulation clock.
///
/// After a stall (dragging the window, a breakpoint, a slow chunk) the game catches
/// up by at most this much, rather than running a huge burst of ticks to make up the
/// whole delay.
const MAX_FRAME_DT: f32 = 0.25;

/// The app's lifecycle state.
///
/// `winit` creates the event loop before a window can exist, so the app starts
/// `Uninitialised` and becomes `Running` once the window, renderer and game have
/// been built in [`ApplicationHandler::resumed`].
#[allow(clippy::large_enum_variant)]
pub enum App {
    /// Nothing is created yet: waiting for the first `resumed` event.
    Uninitialised,
    /// The window, renderer and game exist and frames are being produced.
    Running(Running),
}

/// Everything the app owns once the window exists.
///
/// Holds the pieces that turn input into a simulation step and a simulation state
/// into a frame, and the clock that drives the fixed timestep.
pub struct Running {
    /// The window, plus the input and window state gathered from `winit` events.
    platform: Platform,
    /// The simulation: world, camera, and block editing.
    game: Game,
    /// The GPU side: draws the snapshots the game produces.
    renderer: Renderer,
    /// When the previous frame started, used to measure how long it took.
    last_frame: Instant,
    /// Time in seconds that has passed but not yet been simulated. Each [`TICK`] of
    /// simulation takes one tick's worth out of it.
    accumulator: f32,
    /// Collects frame times, summarising them once a second.
    frame_stats: FrameStats,
    /// The most recent second's frame timing, for the debug screen. `None` until the
    /// first second has passed.
    frame_summary: Option<FrameSummary>,
}

impl ApplicationHandler for App {
    /// Called when the app is ready to create its window (at startup on desktop).
    ///
    /// On the first call, creates the window, platform, renderer and game, and moves
    /// the app to [`App::Running`]. Later calls do nothing. If the window or renderer
    /// can't be created, the error is printed and the event loop exits.
    ///
    /// * `event_loop`: The active event loop, used to create the window and to exit.
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let App::Uninitialised = self {
            let attrs = Window::default_attributes();
            match event_loop.create_window(attrs) {
                Ok(window) => {
                    let platform = Platform::new(Arc::new(window));

                    let renderer =
                        match pollster::block_on(Renderer::new(platform.window().clone())) {
                            Ok(renderer) => renderer,
                            Err(e) => {
                                eprintln!("failed to create renderer: {e}");
                                event_loop.exit();
                                return;
                            }
                        };
                    *self = App::Running(Running {
                        renderer,
                        platform,
                        game: Game::new(default_folder()),
                        last_frame: Instant::now(),
                        accumulator: 0.0,
                        frame_stats: FrameStats::new(1.0),
                        frame_summary: None,
                    });
                }
                Err(e) => {
                    eprintln!("failed to create window: {e}");
                    event_loop.exit();
                }
            }
        }
    }

    /// Handles an event for the window.
    ///
    /// A redraw request runs one whole frame. Every other event (keys, mouse buttons,
    /// resizes, focus, close) is passed to the platform, which records it for the next
    /// frame to act on. Ignored until the app is running.
    ///
    /// * `event_loop`: The active event loop, passed on so a frame can ask to exit.
    /// * `_window_id`: Which window the event is for. Unused: there is only one.
    /// * `event`: The window event.
    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        if let App::Running(running) = self {
            match event {
                WindowEvent::RedrawRequested => running.frame(event_loop),
                other => running.platform.handle_window_event(&other),
            }
        }
    }

    /// Handles an event that isn't tied to the window, such as raw mouse motion.
    ///
    /// Forwarded to the platform. Raw motion is what drives the camera while the
    /// cursor is captured, since the cursor itself no longer moves.
    ///
    /// * `_event_loop`: The active event loop. Unused.
    /// * `_device_id`: Which input device sent the event. Unused.
    /// * `event`: The device event.
    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        if let App::Running(running) = self {
            running.platform.handle_device_event(&event);
        }
    }

    /// Called once, as the event loop ends, whatever ended it: saves the game. (Dropping the
    /// app then waits for the files to be written.)
    ///
    /// * `_event_loop`: The active event loop. Unused.
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let App::Running(running) = self {
            running.game.save();
        }
    }

    /// Called when the event queue is empty and the loop is about to sleep.
    ///
    /// Asks for another redraw, so frames keep coming continuously rather than only
    /// when something happens.
    ///
    /// * `_event_loop`: The active event loop. Unused.
    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let App::Running(running) = self {
            running.platform.request_redraw();
        }
    }
}

impl Running {
    /// Runs one frame: handles platform events, steps the simulation, and draws.
    ///
    /// In order:
    /// 1. Platform events: a close request exits, a resize resizes the renderer.
    /// 2. The simulation runs in fixed [`TICK`] steps. The time since the last frame
    ///    (capped at [`MAX_FRAME_DT`]) goes into the accumulator, and the game is
    ///    updated once for each whole tick it holds, so the simulation runs at the
    ///    same speed whatever the frame rate.
    /// 3. The cursor is captured only while the game wants it and the window has focus.
    /// 4. Finished chunk meshes are collected and uploaded.
    /// 5. A snapshot of the game is rendered, unless the window can't be drawn to
    ///    (minimised or zero-sized).
    ///
    /// Exits the event loop on a close request or if rendering fails.
    ///
    /// * `event_loop`: The active event loop, used to exit.
    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        for event in self.platform.take_events() {
            match event {
                PlatformEvent::CloseRequested => {
                    event_loop.exit();
                    return;
                }
                PlatformEvent::Resized => {
                    let (w, h) = self.platform.window_info.size;
                    self.renderer.resize(w, h);
                }
                PlatformEvent::FocusLost | PlatformEvent::FocusGained => {}
            }
        }
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32();
        self.last_frame = now;
        // `Option::or` keeps the new summary if there is one, else the previous one.
        self.frame_summary = self.frame_stats.record(dt).or(self.frame_summary);

        for _ in 0..advance_clock(&mut self.accumulator, dt) {
            self.game.update(&self.platform.input, TICK);
            // The renderer's business, not the game's. Read here, before the press is
            // forgotten: when frames are quick, most of them run no ticks at all.
            if self.platform.input.key_pressed(Key::F4) {
                self.renderer.toggle_frame_cap();
            }
            self.platform.input.end_tick();
        }
        let want = self.game.wants_capture() && self.platform.window_info.focused;
        self.platform.set_captured(want);

        let updates = self.game.update_world();
        self.renderer.apply_mesh_update(updates);

        if self.platform.window_info.is_renderable() {
            let snapshot = self.game.snapshot(
                &self.platform.window_info,
                self.frame_summary,
                self.renderer.stats(),
            );
            if let Err(e) = self.renderer.render(&snapshot) {
                eprintln!("render error: {e:?}");
                event_loop.exit();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Simulated time plus what's left over must equal the time put in.
    fn assert_no_time_lost(ticks: u32, leftover: f32, put_in: f32) {
        let accounted = ticks as f32 * TICK + leftover;
        assert!(
            (accounted - put_in).abs() < 1e-5,
            "{put_in}s in, {accounted}s accounted for"
        );
    }

    #[test]
    fn a_short_frame_runs_no_ticks_but_keeps_its_time() {
        let mut acc = 0.0;
        assert_eq!(advance_clock(&mut acc, TICK * 0.4), 0);
        assert!((acc - TICK * 0.4).abs() < 1e-6);
    }

    #[test]
    fn short_frames_add_up_to_a_tick() {
        let mut acc = 0.0;
        assert_eq!(advance_clock(&mut acc, TICK * 0.6), 0);
        assert_eq!(advance_clock(&mut acc, TICK * 0.6), 1);
        assert!(
            (acc - TICK * 0.2).abs() < 1e-6,
            "the extra 0.2 ticks carry over"
        );
    }

    #[test]
    fn a_long_frame_runs_several_ticks() {
        let mut acc = 0.0;
        let ticks = advance_clock(&mut acc, 0.105);
        assert_eq!(ticks, 6);
        assert_no_time_lost(ticks, acc, 0.105);
    }

    #[test]
    fn a_stall_only_catches_up_to_the_cap() {
        let mut acc = 0.0;
        let ticks = advance_clock(&mut acc, 10.0);
        assert_no_time_lost(ticks, acc, MAX_FRAME_DT);
    }

    #[test]
    fn leftover_is_always_less_than_a_tick() {
        let mut acc = 0.0;
        for dt in [0.001, 0.016, 0.017, 0.033, 0.25, 3.0, 0.0] {
            advance_clock(&mut acc, dt);
            assert!(
                (0.0..TICK).contains(&acc),
                "leftover {acc} after a {dt}s frame"
            );
        }
    }
}
