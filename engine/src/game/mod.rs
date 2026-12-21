pub mod breaking;
pub mod camera;
pub mod debug;
pub mod save;
pub mod weather;

use std::path::PathBuf;

use cgmath::Point3;
use worldgen::{
    ore::{Grade, Metal, Ore},
    rock::{Rock, RockForm},
};

use crate::{
    blocks::BlockId,
    blocks::hardness::Tool,
    game::breaking::{Aim, Breaking, Outcome},
    game::camera::Camera,
    game::debug::{DebugInfo, Target},
    game::save::SavedGame,
    game::weather::{LocalWeather, cloud_over, dim},
    platform::WindowInfo,
    platform::app::STEPS_PER_SECOND,
    platform::frame_stats::FrameSummary,
    platform::input::{InputState, Key, MouseButton},
    render::frustum::Frustum,
    world::calendar::Calendar,
    world::chunk::{CHUNK_X, CHUNK_Z},
    world::flow::TICKS_PER_SECOND,
    world::raycast::RayHit,
    world::snapshot::{FogSnapshot, FrameSnapshot, GpuStats, HudSnapshot, MeshUpdate},
    world::visibility::{SECTION_HEIGHT, SectionPos},
    world::{LOAD_RADIUS, World},
};

/// Camera movement speed, in blocks per second.
const MOVE_SPEED: f32 = 30.0;
/// Camera turn rate, in radians per unit of raw mouse movement.
const LOOK_SENSITIVITY: f32 = 0.0025;

/// The seed for terrain generation.
const WORLD_SEED: u32 = 42;

/// How far the player can reach to break or place a block, in blocks.
const REACH: f32 = 6.0;

/// How many steps of time pass per game step while the fast-forward key (T) is held.
/// 60x turns a 24-minute day into 24 seconds, for testing.
const FAST_FORWARD: u64 = 60;

/// Game steps between saves: 30 seconds' worth.
const STEPS_PER_SAVE: u64 = 30 * STEPS_PER_SECOND;

/// How many slots the hotbar has.
const HOTBAR_SLOTS: usize = 9;
/// Distance, in blocks, at which fog is complete: the nearest edge of the loaded world,
/// so the fade finishes before chunks stop.
const FOG_END: f32 = (LOAD_RADIUS * CHUNK_X as i32) as f32;
/// Where the fade begins, as a fraction of [`FOG_END`].
const FOG_START_FRACTION: f32 = 0.5;

/// Moves the selection by `steps` slots, wrapping around the ends.
///
/// * `selected`: The current slot, 0 to 8.
/// * `steps`: How far to move. Positive goes right, negative goes left, and any size
///   is fine.
///
/// Returns the new slot, 0 to 8.
fn cycle_selection(selected: usize, steps: i32) -> usize {
    (selected as i32 + steps).rem_euclid(HOTBAR_SLOTS as i32) as usize
}

/// The world-space box a section's mesh fits in: the section, and a block more all
/// round, for plants nudged off their cell and models that reach past it.
///
/// * `pos`: The section.
///
/// Returns the box's minimum and maximum corners.
fn section_bounds(pos: SectionPos) -> ([f32; 3], [f32; 3]) {
    let size = [CHUNK_X as f32, SECTION_HEIGHT as f32, CHUNK_Z as f32];
    let min = std::array::from_fn(|i| pos[i] as f32 * size[i] - 1.0);
    let max = std::array::from_fn(|i| min[i] + size[i] + 2.0);
    (min, max)
}

/// The simulation: the world, the player's camera, and everything that changes them.
/// Knows nothing about wgpu: the renderer only ever sees the snapshots and mesh
/// updates it produces.
pub struct Game {
    /// The player's view. There is no separate body yet: the camera is the player.
    camera: Camera,
    /// The world: blocks, and everything that loads, lights and meshes them.
    world: World,
    /// The world's seed.
    seed: u32,
    /// Whether the game wants the mouse grabbed for looking around.
    wants_capture: bool,
    /// The block in each hotbar slot, or `None` for an empty slot.
    hotbar: [Option<BlockId>; 9],
    /// Which hotbar slot is selected, 0 to 8.
    selected: usize,
    /// What the player breaks blocks with: sets how long each takes (see [`Tool`]). Bare
    /// hands until there are tools to pick up.
    tool: Tool,
    /// How far the block being broken has got.
    breaking: Breaking,
    /// Whether the break button went down while the mouse was grabbed and is still down:
    /// holding on from the click that grabbed it doesn't start breaking.
    break_armed: bool,
    /// The date and time of day. A new game starts at 06:00 on June 1, as TFC's does.
    calendar: Calendar,
    /// The weather round the camera.
    weather: LocalWeather,
    /// Game steps taken, to pick out the ones that are a game tick.
    steps: u64,
    /// Scroll movement not yet turned into whole slot steps.
    scroll_remainder: f32,
    /// Whether the F3 debug screen is showing.
    show_debug: bool,
}

/// Reads two keys as one axis of movement.
///
/// * `input`: The current input state.
/// * `pos`: The key that pushes the axis positive.
/// * `neg`: The key that pushes it negative.
///
/// Returns `1.0` if only `pos` is held, `-1.0` if only `neg` is, and `0.0` if neither
/// or both are.
fn axis(input: &InputState, pos: Key, neg: Key) -> f32 {
    (input.key_down(pos) as i8 - input.key_down(neg) as i8) as f32
}

impl Game {
    /// Goes on with the game saved in a folder, or starts a new one there.
    ///
    /// A new game has the camera standing over the origin, looking along -z. Either way the
    /// mouse is captured, and the world starts with the chunk the camera is in, so there's
    /// something to see on the first frame; the rest streams in from there.
    ///
    /// * `folder`: The save's folder, or `None` to start afresh and save nothing.
    pub fn new(folder: Option<PathBuf>) -> Self {
        let saved = folder.as_deref().and_then(SavedGame::read);
        let seed = saved.map_or(WORLD_SEED, |saved| saved.seed);
        let start = saved.map_or([0.0, 0.0, 2.0], |saved| saved.eye);
        let world = World::new(seed, start, folder);

        let mut camera = Camera::new(Point3::from(start));
        if let Some(saved) = saved {
            camera.yaw = saved.yaw;
            camera.pitch = saved.pitch;
        } else {
            // Stand just above whatever's at the origin (ground, a plant or the sea). Engine
            // y 127 is sea level, so the camera never starts underwater.
            let ground = world.top_block_y(0, 2).unwrap_or(0);
            camera.position.y = ground.max(127) as f32 + 3.0;
        }

        Self {
            camera,
            world,
            seed,
            wants_capture: true,
            hotbar: [
                Some(BlockId::Stone),
                Some(BlockId::DIRT),
                Some(BlockId::GRASS),
                Some(BlockId::Lamp),
                Some(BlockId::Sand),
                Some(BlockId::Rock(
                    Rock::Basalt,
                    RockForm::Ore(Ore::Graded(Metal::NativeCopper, Grade::Rich)),
                )),
                Some(BlockId::TallGrass),
                Some(BlockId::Snow),
                Some(BlockId::Ice),
            ],
            tool: Tool::HAND,
            breaking: Breaking::default(),
            break_armed: false,
            selected: saved.map_or(0, |saved| saved.selected.min(HOTBAR_SLOTS - 1)),
            calendar: saved.map_or_else(|| Calendar::new(STEPS_PER_SECOND), |saved| saved.calendar),
            weather: LocalWeather::new(seed),
            steps: 0,
            scroll_remainder: 0.0,
            show_debug: false,
        }
    }

    /// Saves the game: the world's changes, where the player is, and the time. Does nothing if
    /// the game has no folder. Happens by itself every [`STEPS_PER_SAVE`] steps.
    pub fn save(&mut self) {
        let saved = SavedGame {
            seed: self.seed,
            calendar: self.calendar,
            eye: self.camera.position.into(),
            yaw: self.camera.yaw,
            pitch: self.camera.pitch,
            selected: self.selected,
        };
        self.world.save_file(save::FILE, saved.to_bytes());
        time_if_slow!("saving", 2.0, self.world.save());
    }

    /// Changes the selected hotbar slot: the scroll wheel moves it along the row (up
    /// goes left, as in Minecraft), and the number keys jump straight to a slot.
    ///
    /// * `input`: The input state for this step.
    fn update_selection(&mut self, input: &InputState) {
        // A mouse wheel gives whole notches, but a touchpad gives many small amounts.
        // Collect them and only act on whole steps, keeping the leftover for next time,
        // or slow touchpad scrolling would round to nothing and be lost.
        self.scroll_remainder += input.scroll();
        let whole = self.scroll_remainder.trunc();
        self.scroll_remainder -= whole;
        if whole != 0.0 {
            self.selected = cycle_selection(self.selected, -(whole as i32));
        }

        for (slot, key) in Key::NUMBERS.into_iter().enumerate() {
            if input.key_pressed(key) {
                self.selected = slot;
            }
        }
    }

    /// The block the camera is looking at, if one is within [`REACH`].
    ///
    /// Any block other than `Air` counts, whether or not it's opaque. Space that
    /// isn't loaded can't be targeted. Used for breaking, placing and the outline,
    /// so all three always agree.
    fn target(&self) -> Option<RayHit> {
        self.world.raycast(
            self.camera.position.into(),
            self.camera.forward().into(),
            REACH,
        )
    }

    /// Breaks the targeted block, leaving air, or water if the block was standing in it
    /// (see [`World::remove_block`]).
    ///
    /// Does nothing if nothing is in reach, or if the world can't take the edit this
    /// frame (see [`World::set_block`]): the click is simply lost, as before.
    fn break_block(&mut self) {
        let Some(hit) = self.target() else { return };
        let _ = self.world.remove_block(hit.block);
    }

    /// What the player is aiming at, and how long it takes to break with the tool in hand.
    ///
    /// Returns `None` if nothing loaded is in reach.
    fn aim(&self) -> Option<Aim> {
        let hit = self.target()?;
        let block = self.world.block(hit.block)?;
        Some(Aim {
            cell: hit.block,
            block,
            seconds: block.break_cost().map(|cost| self.tool.seconds_for(cost)),
        })
    }

    /// Carries on breaking the block under the crosshair, if the button is down: cracks it
    /// a little more, or removes it when its time is up.
    ///
    /// * `input`: The input state for this step.
    /// * `dt`: The length of the step, in seconds.
    /// * `can_edit`: Whether the mouse was already grabbed before this step (see
    ///   [`Game::update`]).
    fn update_breaking(&mut self, input: &InputState, dt: f32, can_edit: bool) {
        let pressed = can_edit && input.mouse_pressed(MouseButton::Left);
        let down = can_edit && input.mouse_down(MouseButton::Left);
        // A click that's over within the step still counts for that step.
        let held = (down || pressed) && (pressed || self.break_armed);
        self.break_armed = held;
        let aim = self.aim();
        if self.breaking.update(dt, held, pressed, aim) == Outcome::Broken {
            self.break_block();
        }
    }

    /// The block in the selected hotbar slot, or `None` if that slot is empty.
    fn selected_block(&self) -> Option<BlockId> {
        self.hotbar[self.selected]
    }

    /// Places the selected block against the face of the targeted block.
    ///
    /// Does nothing if nothing is in reach, if the space isn't loaded and open (air, water or lava), if
    /// it's the cell the camera is in, or if the world can't take the edit this frame
    /// (see [`World::set_block`]).
    fn place_block(&mut self) {
        let Some(hit) = self.target() else { return };
        let Some(block) = self.selected_block() else {
            return;
        };
        let cell = [
            hit.block[0] + hit.normal[0],
            hit.block[1] + hit.normal[1],
            hit.block[2] + hit.normal[2],
        ];
        // Water and lava give way to a block, as in Minecraft.
        let open = |block: BlockId| block == BlockId::Air || block.liquid().is_some();
        if !self.world.block(cell).is_some_and(open) {
            return;
        }
        let eye = self.camera.position;
        if cell
            == [
                eye.x.floor() as i32,
                eye.y.floor() as i32,
                eye.z.floor() as i32,
            ]
        {
            return;
        }
        let _ = self.world.set_block(cell, block);
    }

    /// Whether the game wants the mouse grabbed.
    ///
    /// The app combines this with whether the window has focus to decide whether to
    /// actually capture the cursor.
    pub fn wants_capture(&self) -> bool {
        self.wants_capture
    }
    /// Everything the renderer needs to draw the current state, as a plain-data copy.
    ///
    /// Only sections that might be in view are listed as visible: sections with a mesh
    /// whose box is entirely outside the camera's view frustum are left out, so the
    /// renderer doesn't draw them. (Their meshes stay on the GPU, so turning around
    /// doesn't wait for them.) The targeted block is only set while the mouse is
    /// captured, so no outline shows while the cursor is free.
    ///
    /// The debug screen's lines are only built while it's showing.
    ///
    /// * `window`: The window's current size, for the aspect ratio.
    /// * `frame`: The last second's frame timing, for the debug screen.
    /// * `gpu`: What the renderer holds, for the debug screen.
    pub fn snapshot(
        &self,
        window: &WindowInfo,
        frame: Option<FrameSummary>,
        gpu: GpuStats,
    ) -> FrameSnapshot {
        let aspect = window.size.0 as f32 / window.size.1 as f32;
        let view_proj = self.camera.view_proj(aspect);
        let frustum = Frustum::from_view_proj(view_proj);
        let visible_sections: Vec<SectionPos> = self
            .world
            .drawn_sections()
            .filter(|&pos| {
                let (min, max) = section_bounds(pos);
                frustum.intersects_aabb(min, max)
            })
            .collect();
        let debug_lines = if self.show_debug {
            debug::lines(&self.debug_info(frame, gpu, visible_sections.len()))
        } else {
            Vec::new()
        };
        let time = self.calendar.time_of_day();
        let weather = self.weather.snapshot();
        FrameSnapshot {
            view_proj,
            visible_sections,
            target_block: if self.wants_capture {
                self.target().map(|hit| hit.block)
            } else {
                None
            },
            crack: self.breaking.crack(),
            daylight: dim(time.daylight(), weather.level),
            sky_colour: cloud_over(time.sky_colour(), weather.level),
            sun_direction: time.sun_direction(),
            time_of_year: self.calendar.fraction_of_year(),
            warmth_of_year: self.calendar.warmth_of_year(),
            hud: HudSnapshot {
                hotbar: self.hotbar,
                selected: self.selected,
            },
            eye: self.camera.position.into(),
            fog: FogSnapshot {
                colour: cloud_over(time.horizon_colour(), weather.level),
                start: FOG_END * FOG_START_FRACTION,
                end: FOG_END,
            },
            weather,
            debug_lines,
            ui_scale: window.scale_factor as f32,
        }
    }

    /// Gathers what the debug screen shows this frame.
    ///
    /// * `frame`: The last second's frame timing.
    /// * `gpu`: What the renderer holds.
    /// * `visible_sections`: How many sections with something to draw are in view.
    fn debug_info(
        &self,
        frame: Option<FrameSummary>,
        gpu: GpuStats,
        visible_sections: usize,
    ) -> DebugInfo {
        let eye = self.camera.position;
        let (x, z) = (eye.x.floor() as i32, eye.z.floor() as i32);
        DebugInfo {
            eye: eye.into(),
            yaw: self.camera.yaw,
            pitch: self.camera.pitch,
            frame,
            world: self.world.stats(),
            gpu,
            visible_sections,
            climate: self.world.climate_at(x, z),
            weather: self.world.climate_at(x, z).map(|climate| {
                self.weather
                    .now(&climate, eye.y.floor() as i32, z, &self.calendar)
            }),
            forest: self.world.forest_type_at(x, z),
            date: self.calendar.date(),
            // Unlike the outline, shown even while the mouse is free.
            target: self.target().and_then(|hit| {
                Some(Target {
                    block: self.world.block(hit.block)?,
                    pos: hit.block,
                    normal: hit.normal,
                })
            }),
        }
    }

    /// Advances the simulation by one fixed step.
    ///
    /// Handles, in order: releasing and re-grabbing the mouse, looking around,
    /// breaking and placing blocks, and movement.
    ///
    /// * `input`: The input state for this step.
    /// * `dt`: The length of the step, in seconds.
    pub fn update(&mut self, input: &InputState, dt: f32) {
        let was_capturing = self.wants_capture; // before a click can change it

        if input.key_pressed(Key::F3) {
            self.show_debug = !self.show_debug;
        }

        // Escape releases the mouse; a left click grabs it again.
        if input.key_pressed(Key::Escape) {
            self.wants_capture = false;
        }
        if !self.wants_capture && input.mouse_pressed(MouseButton::Left) {
            self.wants_capture = true;
        }

        if self.wants_capture {
            let (dx, dy) = input.mouse_delta();
            self.camera.yaw += dx * LOOK_SENSITIVITY;
            self.camera.pitch = (self.camera.pitch - dy * LOOK_SENSITIVITY).clamp(-1.55, 1.55);
            self.update_selection(input);
        }

        // Edit blocks. Needs the mouse to have been grabbed BEFORE this frame, so the
        // click that re-grabs it doesn't also break the block you're facing.
        let can_edit = was_capturing && self.wants_capture;
        if can_edit && input.mouse_pressed(MouseButton::Right) {
            self.place_block();
        }
        self.update_breaking(input, dt, can_edit);

        let forward = axis(input, Key::W, Key::S);
        let strafe = axis(input, Key::D, Key::A);
        let rise = axis(input, Key::Space, Key::LShift);

        let (s, c) = self.camera.yaw.sin_cos();
        self.camera.position[0] += (forward * s + strafe * c) * MOVE_SPEED * dt;
        self.camera.position[2] += (-forward * c + strafe * s) * MOVE_SPEED * dt;
        self.camera.position[1] += rise * MOVE_SPEED * dt;

        let step = if input.key_down(Key::T) {
            FAST_FORWARD
        } else {
            1
        };
        self.calendar.step(step);
        // Water and lava go at the speed of the game, not of the clock: T doesn't hurry them.
        self.steps += 1;
        if self
            .steps
            .is_multiple_of(STEPS_PER_SECOND / TICKS_PER_SECOND)
        {
            self.world.tick_fluids();
            self.weather
                .tick(&self.world, self.camera.position.into(), &self.calendar);
        }
        if self.steps.is_multiple_of(STEPS_PER_SAVE) {
            self.save();
        }
        if input.key_pressed(Key::Y) {
            self.calendar.skip_days(self.calendar.days_in_month());
        }
    }

    /// One frame of world upkeep, around the camera: see [`World::update`].
    ///
    /// Returns the mesh changes for the renderer to apply (see [`MeshUpdate`]).
    pub fn update_world(&mut self) -> Vec<MeshUpdate> {
        self.world.set_plant_season(self.calendar.plant_season());
        self.world.update(self.camera.position.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::hardness::Material;
    use crate::world::chunk::Chunk;
    use crate::world::save::tests::Folder;
    use std::f32::consts::FRAC_PI_2;

    fn holding(keys: &[Key]) -> InputState {
        let mut input = InputState::default();
        for &key in keys {
            input.on_key(key, true);
        }
        input
    }

    // Pure helpers

    #[test]
    fn cycle_selection_wraps_both_ways_for_any_step() {
        assert_eq!(cycle_selection(0, 1), 1);
        assert_eq!(cycle_selection(8, 1), 0);
        assert_eq!(cycle_selection(0, -1), 8);
        assert_eq!(cycle_selection(3, 9 * 5), 3, "whole laps change nothing");
        assert_eq!(cycle_selection(3, -9 * 5 - 1), 2);
    }

    #[test]
    fn section_bounds_cover_the_section_and_a_block_round_it() {
        let (min, max) = section_bounds([-1, 2, 2]);
        assert_eq!(min, [-17.0, 31.0, 31.0]);
        assert_eq!(max, [1.0, 49.0, 49.0]);
    }

    #[test]
    fn a_game_goes_on_where_it_was_left() {
        let folder = Folder::new("game");
        let open = || Game::new(Some(folder.0.clone()));
        let mut game = open();
        game.camera.position = Point3::new(70.5, 190.0, -20.25);
        game.camera.yaw = 1.25;
        game.selected = 4;
        game.calendar.skip_days(11);
        // A chunk built in, at the point the game will start from next time.
        game.world = World::new(WORLD_SEED, [70.5, 190.0, -20.25], Some(folder.0.clone()));
        game.world.set_block([70, 200, -20], BlockId::Lamp).unwrap();
        game.save();
        let calendar = game.calendar;
        drop(game); // waits for the files

        let game = open();
        assert_eq!(game.camera.position, Point3::new(70.5, 190.0, -20.25));
        assert_eq!((game.camera.yaw, game.selected), (1.25, 4));
        assert_eq!(game.calendar, calendar);
        assert_eq!(game.world.block([70, 200, -20]), Some(BlockId::Lamp));
        assert_eq!(game.world.block([71, 200, -20]), Some(BlockId::Air));
    }

    // Movement and looking

    #[test]
    fn w_held_moves_forward() {
        let mut game = Game::new(None);
        let start_z = game.camera.position[2];
        game.update(&holding(&[Key::W]), 0.1);
        assert!(game.camera.position[2] < start_z);
    }

    #[test]
    fn d_held_strafes_right() {
        let mut game = Game::new(None);
        let start_x = game.camera.position[0];
        game.update(&holding(&[Key::D]), 0.1);
        assert!(game.camera.position[0] > start_x);
    }

    #[test]
    fn forward_follows_the_camera_yaw() {
        let mut game = Game::new(None);
        game.camera.yaw = FRAC_PI_2; // facing +x
        let start = game.camera.position;
        game.update(&holding(&[Key::W]), 0.1);
        assert!((game.camera.position.x - start.x - MOVE_SPEED * 0.1).abs() < 1e-4);
        assert!((game.camera.position.z - start.z).abs() < 1e-4);
    }

    #[test]
    fn space_rises_and_shift_sinks() {
        let mut game = Game::new(None);
        let start_y = game.camera.position.y;
        game.update(&holding(&[Key::Space]), 0.1);
        assert!(game.camera.position.y > start_y);

        let mut game = Game::new(None);
        game.update(&holding(&[Key::LShift]), 0.1);
        assert!(game.camera.position.y < start_y);
    }

    #[test]
    fn mouse_delta_turns_camera() {
        let mut game = Game::new(None);
        let mut input = InputState::default();
        input.on_mouse_motion(100.0, 0.0);
        game.update(&input, 0.016);
        assert!(game.camera.yaw > 0.0);
    }

    #[test]
    fn pitch_stops_short_of_straight_up_and_down() {
        // At exactly +-90 degrees the view matrix degenerates (see camera.rs).
        let mut game = Game::new(None);
        let mut input = InputState::default();
        input.on_mouse_motion(0.0, 1e6);
        game.update(&input, 0.016);
        assert!(game.camera.pitch < 0.0 && game.camera.pitch > -FRAC_PI_2);

        input.end_tick();
        input.on_mouse_motion(0.0, -1e7);
        game.update(&input, 0.016);
        assert!(game.camera.pitch > 0.0 && game.camera.pitch < FRAC_PI_2);
    }

    #[test]
    fn the_free_mouse_does_not_turn_the_camera() {
        let mut game = Game::new(None);
        game.wants_capture = false;
        let mut input = InputState::default();
        input.on_mouse_motion(100.0, 100.0);
        game.update(&input, 0.016);
        assert_eq!((game.camera.yaw, game.camera.pitch), (0.0, 0.0));
    }

    #[test]
    fn escape_releases_and_click_recaptures() {
        let mut game = Game::new(None);
        let mut input = InputState::default();

        input.on_key(Key::Escape, true);
        game.update(&input, 0.016);
        assert!(!game.wants_capture());

        input.end_tick();
        input.on_mouse_button(MouseButton::Left, true);
        game.update(&input, 0.016);
        assert!(game.wants_capture());
    }

    // Time

    #[test]
    fn holding_t_fast_forwards_the_clock() {
        let mut game = Game::new(None);
        game.update(&InputState::default(), 0.016);
        let mut expected = Calendar::new(STEPS_PER_SECOND);
        expected.step(1);
        assert_eq!(game.calendar, expected);

        game.update(&holding(&[Key::T]), 0.016);
        expected.step(FAST_FORWARD);
        assert_eq!(game.calendar, expected);
    }

    #[test]
    fn pressing_y_skips_a_month() {
        let mut game = Game::new(None);
        let mut input = InputState::default();
        input.on_key(Key::Y, true);
        game.update(&input, 0.016);
        let date = game.calendar.date();
        assert_eq!(
            (date.month, date.day),
            (crate::world::calendar::Month::July, 1)
        );
    }

    // Debug screen

    #[test]
    fn f3_toggles_the_debug_screen() {
        let mut game = Game::new(None);
        let window = WindowInfo {
            size: (800, 600),
            scale_factor: 1.0,
            focused: true,
        };
        assert!(
            game.snapshot(&window, None, GpuStats::default())
                .debug_lines
                .is_empty()
        );

        let mut input = holding(&[Key::F3]);
        game.update(&input, 0.016);
        assert!(
            !game
                .snapshot(&window, None, GpuStats::default())
                .debug_lines
                .is_empty()
        );

        // Held down: not a new press, so it stays on.
        input.end_tick();
        game.update(&input, 0.016);
        assert!(
            !game
                .snapshot(&window, None, GpuStats::default())
                .debug_lines
                .is_empty()
        );

        input.on_key(Key::F3, false);
        input.end_tick();
        input.on_key(Key::F3, true);
        game.update(&input, 0.016);
        assert!(
            game.snapshot(&window, None, GpuStats::default())
                .debug_lines
                .is_empty()
        );
    }

    // Hotbar

    #[test]
    fn number_keys_jump_to_their_slot() {
        let mut game = Game::new(None);
        game.update(&holding(&[Key::NUMBERS[4]]), 0.016);
        assert_eq!(game.selected, 4);
    }

    #[test]
    fn small_scrolls_add_up_to_a_step() {
        let mut game = Game::new(None);
        let mut input = InputState::default();
        for _ in 0..2 {
            input.on_scroll(0.4);
            game.update(&input, 0.016);
            input.end_tick();
        }
        assert_eq!(game.selected, 0, "0.8 of a notch is not a step yet");

        input.on_scroll(0.4);
        game.update(&input, 0.016);
        assert_eq!(game.selected, 8, "scrolling up moves left, wrapping");
        assert!(
            (game.scroll_remainder - 0.2).abs() < 1e-5,
            "the leftover is kept"
        );
    }

    // Breaking and placing

    /// Stone fills y = 0..GROUND, so the top solid block is at y = GROUND - 1.
    const GROUND: usize = 50;
    const TOP: [i32; 3] = [8, GROUND as i32 - 1, 8];
    const ABOVE_TOP: [i32; 3] = [8, GROUND as i32, 8];

    /// A game whose world is one chunk of flat stone at the origin, with the camera
    /// at `eye_y` above the middle of it, looking (almost) straight down.
    fn flat_game(eye_y: f32) -> Game {
        let mut chunk = Chunk::new();
        for z in 0..CHUNK_Z {
            for y in 0..GROUND {
                for x in 0..CHUNK_X {
                    chunk.set(x, y, z, BlockId::Stone);
                }
            }
        }
        let mut game = Game::new(None);
        game.world = World::with_chunks([([0, 0, 0], chunk)]);
        game.camera.position = Point3::new(8.5, eye_y, 8.5);
        game.camera.pitch = -1.55;
        game
    }

    #[test]
    fn target_is_the_block_below_and_its_top_face() {
        let hit = flat_game(GROUND as f32 + 2.5)
            .target()
            .expect("ground in reach");
        assert_eq!(hit.block, TOP);
        assert_eq!(hit.normal, [0, 1, 0]);
    }

    #[test]
    fn nothing_beyond_reach_is_targeted() {
        assert!(flat_game(GROUND as f32 + REACH + 1.0).target().is_none());
    }

    #[test]
    fn break_turns_the_target_to_air() {
        let mut game = flat_game(GROUND as f32 + 2.5);
        game.break_block();
        assert_eq!(game.world.block(TOP), Some(BlockId::Air));
    }

    #[test]
    fn place_puts_the_selected_block_against_the_hit_face() {
        let mut game = flat_game(GROUND as f32 + 2.5);
        game.selected = 1; // dirt
        game.place_block();
        assert_eq!(game.world.block(ABOVE_TOP), Some(BlockId::DIRT));
    }

    #[test]
    fn an_empty_slot_places_nothing() {
        let mut game = flat_game(GROUND as f32 + 2.5);
        game.hotbar[8] = None;
        game.selected = 8;
        game.place_block();
        assert_eq!(game.world.block(ABOVE_TOP), Some(BlockId::Air));
    }

    #[test]
    fn you_cannot_place_a_block_inside_your_own_head() {
        let mut game = flat_game(GROUND as f32 + 0.5); // the eye is in ABOVE_TOP
        game.place_block();
        assert_eq!(game.world.block(ABOVE_TOP), Some(BlockId::Air));
    }

    #[test]
    fn the_click_that_recaptures_the_mouse_does_not_break_a_block() {
        let mut game = flat_game(GROUND as f32 + 2.5);
        game.tool = Tool::HAND.with_speed(Material::Stone, 1000.0);
        game.wants_capture = false;
        let mut input = InputState::default();

        input.on_mouse_button(MouseButton::Left, true);
        game.update(&input, 0.016);
        assert!(game.wants_capture());
        assert_eq!(game.world.block(TOP), Some(BlockId::Stone));

        // The next click, with the mouse already grabbed, does break it.
        input.on_mouse_button(MouseButton::Left, false);
        input.end_tick();
        input.on_mouse_button(MouseButton::Left, true);
        game.update(&input, 0.016);
        assert_eq!(game.world.block(TOP), Some(BlockId::Air));
    }

    #[test]
    fn stone_takes_time_to_break_by_hand_and_cracks_as_it_goes() {
        let mut game = flat_game(GROUND as f32 + 2.5);
        let mut input = InputState::default();
        input.on_mouse_button(MouseButton::Left, true);
        game.update(&input, 0.1);
        assert_eq!(
            game.world.block(TOP),
            Some(BlockId::Stone),
            "not on the click"
        );
        assert_eq!(game.breaking.crack().map(|crack| crack.cell), Some(TOP));

        input.end_tick();
        let mut seconds = 0.1;
        while game.world.block(TOP) == Some(BlockId::Stone) {
            game.update(&input, 0.1);
            seconds += 0.1;
            assert!(seconds < 9.0, "never broke");
        }
        assert!((7.0..8.0).contains(&seconds), "{seconds}");
        assert_eq!(game.breaking.crack(), None, "the cracks go with the block");
    }

    #[test]
    fn a_better_tool_breaks_faster() {
        let mut game = flat_game(GROUND as f32 + 2.5);
        game.tool = Tool::HAND.with_speed(Material::Stone, 5.0);
        let mut input = InputState::default();
        input.on_mouse_button(MouseButton::Left, true);
        for _ in 0..16 {
            game.update(&input, 0.1);
            input.end_tick();
        }
        assert_eq!(game.world.block(TOP), Some(BlockId::Air));
    }

    #[test]
    fn letting_go_stops_the_breaking() {
        let mut game = flat_game(GROUND as f32 + 2.5);
        let mut input = InputState::default();
        input.on_mouse_button(MouseButton::Left, true);
        game.update(&input, 0.1);
        input.end_tick();
        input.on_mouse_button(MouseButton::Left, false);
        game.update(&input, 0.1);
        assert_eq!(game.breaking.crack(), None);
    }

    #[test]
    fn holding_on_from_the_click_that_recaptures_the_mouse_does_not_start_breaking() {
        let mut game = flat_game(GROUND as f32 + 2.5);
        game.wants_capture = false;
        let mut input = InputState::default();
        input.on_mouse_button(MouseButton::Left, true);
        game.update(&input, 0.1);
        input.end_tick();
        game.update(&input, 0.1);
        assert_eq!(game.breaking.crack(), None);
    }
}
