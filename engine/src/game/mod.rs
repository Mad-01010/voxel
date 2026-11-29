pub mod camera;

use std::sync::Arc;

use cgmath::Point3;
use worldgen::{
    fill::{ChunkGenerator, MIN_Y},
    ore::{Grade, Metal, Ore},
    rock::{Rock, RockForm},
};

use crate::{
    game::camera::Camera,
    world::chunk::{BlockId, CHUNK_X, CHUNK_Y, CHUNK_Z, ChunkPos},
    world::daylight::TimeOfDay,
    render::frustum::Frustum,
    world::generation::GenScheduler,
    platform::input::{InputState, Key, MouseButton},
    world::light_scheduler::LightScheduler,
    meshing::{MeshJob, MeshScheduler},
    platform::WindowInfo,
    world::raycast::{RayHit, raycast},
    world::snapshot::{FogSnapshot, FrameSnapshot, HudSnapshot, MeshUpdate},
    world::{World, generate_chunk, split_world_pos},
};

/// Camera movement speed, in blocks per second.
const MOVE_SPEED: f32 = 30.0;
/// Camera turn rate, in radians per unit of raw mouse movement.
const LOOK_SENSITIVITY: f32 = 0.0025;

/// Chunks are kept loaded this many chunks out from the camera, on x and z.
const LOAD_RADIUS: i32 = 16;
/// Chunks are only unloaded beyond this many chunks. It's one more than
/// `LOAD_RADIUS`, so walking back and forth over a boundary doesn't unload and
/// reload the same chunks every few steps.
const UNLOAD_RADIUS: i32 = LOAD_RADIUS + 1;
/// The seed for terrain generation.
const WORLD_SEED: u64 = 42;

/// Mesh jobs running on worker threads at once.
const MAX_IN_FLIGHT: usize = 8;
/// Finished meshes handed to the renderer per frame, so GPU uploads are spread out.
const MAX_UPLOADS_PER_FRAME: usize = 4;

/// Finished chunks inserted into the world per frame: spreads out the relights and
/// meshes each insert sets off.
const MAX_INSERTS_PER_FRAME: usize = 4;

/// A mesh reads light from the 3x3x3 chunks around it, and a relight's region is the
/// same size, so chunks within this many chunks of each other interact.
const LIGHT_INTERACTION_RADIUS: i32 = 2;
/// How far the player can reach to break or place a block, in blocks.
const REACH: f32 = 6.0;

/// How many ticks pass per game tick while the fast-forward key is held. 60x
/// turns a 20-minute day into 20 seconds, for testing.
const FAST_FORWARD: u32 = 60;

/// How many slots the hotbar has.
const HOTBAR_SLOTS: usize = 9;
/// Distance, in blocks, at which fog is complete: the nearest edge of the loaded world,
/// so the fade finishes before chunks stop.
const FOG_END: f32 = (LOAD_RADIUS * CHUNK_X as i32) as f32;
/// Where the fade begins, as a fraction of [`FOG_END`].
const FOG_START_FRACTION: f32 = 0.5;

/// Main-thread time per frame for starting relights and applying finished ones.
const LIGHT_BUDGET: std::time::Duration = std::time::Duration::from_millis(3);

/// The most chunks generating at once. Enough to keep every worker busy, few enough
/// that a fast turn doesn't queue up chunks that are out of range by the time they run.
const MAX_GEN_IN_FLIGHT: usize = 16;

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

/// The world-space box a chunk occupies.
///
/// * `pos`: The chunk.
///
/// Returns the box's minimum and maximum corners.
fn chunk_bounds(pos: ChunkPos) -> ([f32; 3], [f32; 3]) {
    let size = [CHUNK_X as f32, CHUNK_Y as f32, CHUNK_Z as f32];
    let min = std::array::from_fn(|i| pos[i] as f32 * size[i]);
    let max = std::array::from_fn(|i| min[i] + size[i]);
    (min, max)
}

/// The simulation: the world, the player's camera, and everything that changes them.
/// Knows nothing about wgpu: the renderer only ever sees the snapshots and mesh
/// updates it produces.
pub struct Game {
    /// The player's view. There is no separate body yet: the camera is the player.
    camera: Camera,
    /// All loaded chunks and their light.
    world: World,
    /// Whether the game wants the mouse grabbed for looking around.
    wants_capture: bool,
    /// Builds chunk meshes on worker threads.
    mesh_scheduler: MeshScheduler,
    /// Computes chunk light on worker threads.
    light_scheduler: LightScheduler,
    /// The block in each hotbar slot, or `None` for an empty slot.
    hotbar: [Option<BlockId>; 9],
    /// Which hotbar slot is selected, 0 to 8.
    selected: usize,
    /// The time of day. Starts at [`TimeOfDay::NOON`], so a new game begins in full daylight.
    time: TimeOfDay,
    /// Scroll movement not yet turned into whole slot steps.
    scroll_remainder: f32,
    /// Generates chunks on worker threads. Owns the world generator.
    gen_scheduler: GenScheduler,
}

/// The squared distance between two chunk positions, in chunks.
///
/// Squared, because it's only used to sort by nearness and the square root would
/// change nothing.
///
/// * `a`, `b`: The two chunk positions.
fn chunk_dist2(a: ChunkPos, b: ChunkPos) -> i64 {
    (0..3).map(|i| (a[i] as i64 - b[i] as i64).pow(2)).sum()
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
    /// Creates a game with the camera standing over the origin, looking along -z, the
    /// mouse captured, and a single chunk at the origin so there's something to
    /// see on the first frame. The rest of the world streams in from there.
    pub fn new() -> Self {
        let generator = Arc::new(ChunkGenerator::new(WORLD_SEED as u32));

        let mut world = World::new();
        world.insert_chunk([0, 0, 0], generate_chunk(&generator, [0, 0, 0]));

        // Stand just above the ground (or the sea) at the origin. Worldgen heights are
        // TFC y, so `- MIN_Y` turns them into engine y; local y 127 is sea level.
        let ground = generator.generate(0, 0).height(0, 2) - MIN_Y;
        let eye = ground.max(127) as f32 + 3.0;

        Self {
            camera: Camera::new(Point3::new(0.0, eye, 2.0)),
            world,
            gen_scheduler: GenScheduler::new(generator),
            wants_capture: true,
            mesh_scheduler: MeshScheduler::new(),
            light_scheduler: LightScheduler::new(),
            hotbar: [
                Some(BlockId::Stone),
                Some(BlockId::Dirt),
                Some(BlockId::Grass),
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
            selected: 0,
            time: TimeOfDay::NOON,
            scroll_remainder: 0.0,
        }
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
        raycast(
            self.camera.position.into(),
            self.camera.forward().into(),
            REACH,
            |p| self.world.block(p).is_some_and(|b| b != BlockId::Air),
        )
    }

    /// Whether an edit at `world_pos` is safe to make right now.
    ///
    /// A relight in flight near an edit would overwrite the edit's light with a
    /// snapshot taken before it. Rare, and a retry a frame later is fine.
    ///
    /// * `world_pos`: The block position about to change.
    fn can_edit(&self, world_pos: [i32; 3]) -> bool {
        let (chunk, _) = split_world_pos(world_pos);
        !self.light_scheduler.conflicts(chunk)
    }

    /// Breaks the targeted block, replacing it with air.
    ///
    /// Does nothing if nothing is in reach, or if a relight nearby makes the edit
    /// unsafe (see [`Game::can_edit`]).
    fn break_block(&mut self) {
        let Some(hit) = self.target() else { return };
        if !self.can_edit(hit.block) {
            return;
        }
        self.world.set_block(hit.block, BlockId::Air);
    }

    /// The block in the selected hotbar slot, or `None` if that slot is empty.
    fn selected_block(&self) -> Option<BlockId> {
        self.hotbar[self.selected]
    }

    /// Places the selected block against the face of the targeted block.
    ///
    /// Does nothing if nothing is in reach, if the space isn't loaded and empty, if
    /// it's the cell the camera is in, or if a relight nearby makes the edit unsafe
    /// (see [`Game::can_edit`]).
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
        if self.world.block(cell) != Some(BlockId::Air) {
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
        if !self.can_edit(cell) {
            return;
        }
        self.world.set_block(cell, block);
    }

    /// Keeps the square of chunks around the camera loaded: inserts chunks the workers
    /// have finished generating (unlit; `update_lighting` lights them), asks for missing
    /// ones nearest first, and unloads the ones beyond [`UNLOAD_RADIUS`].
    ///
    /// Generation happens on worker threads, so a chunk asked for this frame arrives in
    /// a later one. At most [`MAX_INSERTS_PER_FRAME`] are inserted per call and
    /// [`MAX_GEN_IN_FLIGHT`] generate at once. Only the chunk layer at y = 0 is loaded.
    fn update_loaded_chunks(&mut self) {
        let camera_chunk = self.camera_chunk();
        let [cam_chunk_x, _, cam_chunk_z] = camera_chunk;
        let in_range = |pos: ChunkPos| {
            (pos[0] - cam_chunk_x).abs() <= UNLOAD_RADIUS
                && (pos[2] - cam_chunk_z).abs() <= UNLOAD_RADIUS
        };

        // Insert what's finished, unless the camera has moved away from it meanwhile.
        for result in self.gen_scheduler.poll(MAX_INSERTS_PER_FRAME) {
            if in_range(result.pos) && !self.world.contains(result.pos) {
                self.world.insert_chunk(result.pos, result.chunk);
            }
        }

        // Ask for what's missing, nearest first, skipping anything already on its way.
        let mut missing: Vec<ChunkPos> = Vec::new();
        for dz in -LOAD_RADIUS..=LOAD_RADIUS {
            for dx in -LOAD_RADIUS..=LOAD_RADIUS {
                let pos: ChunkPos = [cam_chunk_x + dx, 0, cam_chunk_z + dz];
                if !self.world.contains(pos) && !self.gen_scheduler.is_in_flight(pos) {
                    missing.push(pos);
                }
            }
        }
        missing.sort_by_key(|p| chunk_dist2(*p, camera_chunk));

        let room = MAX_GEN_IN_FLIGHT.saturating_sub(self.gen_scheduler.in_flight_count());
        for pos in missing.into_iter().take(room) {
            self.gen_scheduler.submit(pos);
        }

        let to_remove: Vec<ChunkPos> = self
            .world
            .chunk_positions()
            .filter(|&pos| !in_range(pos))
            .collect();
        for pos in to_remove {
            self.world.remove_chunk(pos);
        }
        self.gen_scheduler.forget(|x, z| {
            (x - cam_chunk_x).abs() <= UNLOAD_RADIUS + 1
                && (z - cam_chunk_z).abs() <= UNLOAD_RADIUS + 1
        });
    }
    /// Applies finished relights, then starts new ones for unlit chunks, nearest first.
    /// A relight is only started when no running one overlaps it: overlapping relights
    /// would race, and the light they miss is never recomputed.
    ///
    /// Both halves share [`LIGHT_BUDGET`] of main-thread time per call, checked before
    /// each step, so a frame takes on only as much as fits (one step can still overrun).
    fn update_lighting(&mut self) {
        let start = std::time::Instant::now();

        while start.elapsed() < LIGHT_BUDGET {
            let Some(result) = self.light_scheduler.poll(1).pop() else {
                break; // nothing else has finished
            };
            self.world.apply_light_result(result);
        }

        let camera_chunk = self.camera_chunk();
        for pos in self.world.nearest_unlit(camera_chunk, usize::MAX) {
            if start.elapsed() >= LIGHT_BUDGET {
                break;
            }
            if self.light_scheduler.conflicts(pos) {
                continue; // stays unlit; tried again next frame
            }
            self.world.clear_unlit(pos);
            let Some(job) = self.world.light_job(pos) else {
                continue; // unloaded since it was queued
            };
            self.light_scheduler.submit(job);
        }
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
    /// Only chunks that might be in view are listed as visible: loaded chunks whose
    /// box is entirely outside the camera's view frustum are left out, so the
    /// renderer doesn't draw them. (Their meshes are still built, so turning around
    /// doesn't wait for them.) The targeted block is only set while the mouse is
    /// captured, so no outline shows while the cursor is free.
    ///
    /// * `window`: The window's current size, for the aspect ratio.
    pub fn snapshot(&self, window: &WindowInfo) -> FrameSnapshot {
        let aspect = window.size.0 as f32 / window.size.1 as f32;
        let view_proj = self.camera.view_proj(aspect);
        let frustum = Frustum::from_view_proj(view_proj);
        FrameSnapshot {
            view_proj,
            visible_chunks: self
                .world
                .chunk_positions()
                .filter(|&pos| {
                    let (min, max) = chunk_bounds(pos);
                    frustum.intersects_aabb(min, max)
                })
                .collect(),
            target_block: if self.wants_capture {
                self.target().map(|hit| hit.block)
            } else {
                None
            },
            daylight: self.time.daylight(),
            sky_colour: self.time.sky_colour(),
            sun_direction: self.time.sun_direction(),
            hud: HudSnapshot {
                hotbar: self.hotbar,
                selected: self.selected,
            },
            eye: self.camera.position.into(),
            fog: FogSnapshot {
                colour: self.time.horizon_colour(),
                start: FOG_END * FOG_START_FRACTION,
                end: FOG_END,
            },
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
        if was_capturing && self.wants_capture {
            if input.mouse_pressed(MouseButton::Left) {
                self.break_block();
            }
            if input.mouse_pressed(MouseButton::Right) {
                self.place_block();
            }
        }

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
        self.time.advance(step);
    }

    /// One frame of world upkeep: load and light chunks, start meshing the ones that are
    /// ready, and collect finished meshes for the renderer.
    ///
    /// A dirty chunk is held back while a chunk near it is waiting for light or being
    /// lit, since its mesh reads their light. Stale results (for a chunk that has
    /// changed or been unloaded since the job started) are dropped. A chunk that has
    /// been unloaded produces an update with no mesh, so the renderer frees its GPU
    /// buffers.
    ///
    /// Returns the mesh changes for the renderer to apply: new meshes for a chunk, or a
    /// removal (see [`MeshUpdate`]).
    pub fn update_world(&mut self) -> Vec<MeshUpdate> {
        time_if_slow!("load chunks", 2.0, self.update_loaded_chunks());
        time_if_slow!("lighting", 2.0, self.update_lighting());

        let mut updates = Vec::new();
        let camera_chunk = self.camera_chunk();

        let available = MAX_IN_FLIGHT.saturating_sub(self.mesh_scheduler.in_flight_count());
        let mut submitted = 0;
        let candidates = self.world.nearest_dirty(camera_chunk, usize::MAX, |_| true);

        for pos in candidates {
            if !self.world.contains(pos) {
                self.world.clear_dirty(pos);
                updates.push(MeshUpdate::removed(pos));
                continue;
            }

            // Not ready: a chunk near this one is still waiting for, or having, its
            // light computed. It stays dirty and is tried again next frame.
            if self.world.unlit_within(pos, LIGHT_INTERACTION_RADIUS)
                || self.light_scheduler.conflicts(pos)
            {
                continue;
            }

            if self.mesh_scheduler.is_in_flight(pos) {
                continue;
            }
            if submitted >= available {
                break;
            }

            self.world.clear_dirty(pos);

            let version = self.world.version(pos).unwrap();
            let input = self.world.mesh_input(pos).unwrap();
            self.mesh_scheduler.submit(MeshJob {
                pos,
                version,
                input,
            });
            submitted += 1;
        }

        let results = self.mesh_scheduler.poll(MAX_UPLOADS_PER_FRAME);
        for result in results {
            if !self.world.contains(result.pos) {
                continue;
            }
            if self.world.version(result.pos) != Some(result.version) {
                continue;
            }
            updates.push(MeshUpdate::from_mesh(result.pos, result.mesh));
        }

        updates
    }

    /// The chunk the camera is in. Only x and z vary: the world is one chunk high.
    fn camera_chunk(&self) -> ChunkPos {
        [
            (self.camera.position.x / CHUNK_X as f32).floor() as i32,
            0,
            (self.camera.position.z / CHUNK_Z as f32).floor() as i32,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::chunk::Chunk;
    use std::f32::consts::FRAC_PI_2;

    const LOAD_SIDE: i32 = 2 * LOAD_RADIUS + 1;

    /// Runs frames until chunk loading has caught up: nothing generating, nothing
    /// missing and nothing left to unload. Generation is on worker threads, so this
    /// waits for them (with a generous timeout so a bug fails rather than hangs).
    fn settle(game: &mut Game) {
        let start = std::time::Instant::now();
        loop {
            game.update_loaded_chunks();
            let [cx, _, cz] = game.camera_chunk();
            let all_in = (-LOAD_RADIUS..=LOAD_RADIUS).all(|dz| {
                (-LOAD_RADIUS..=LOAD_RADIUS).all(|dx| game.world.contains([cx + dx, 0, cz + dz]))
            });
            if all_in && game.gen_scheduler.in_flight_count() == 0 {
                // One more frame, so anything now out of range is unloaded.
                game.update_loaded_chunks();
                return;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(120),
                "chunk loading never settled"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn loaded(game: &Game) -> usize {
        game.world.chunk_positions().count()
    }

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
    fn chunk_bounds_cover_the_chunk_in_world_blocks() {
        let (min, max) = chunk_bounds([-1, 0, 2]);
        assert_eq!(min, [-(CHUNK_X as f32), 0.0, 2.0 * CHUNK_Z as f32]);
        assert_eq!(max, [0.0, CHUNK_Y as f32, 3.0 * CHUNK_Z as f32]);
    }

    #[test]
    fn camera_chunk_floors_negative_positions() {
        // `as i32` alone would truncate -0.5 to chunk 0; it belongs to chunk -1.
        let mut game = Game::new();
        game.camera.position = Point3::new(-0.5, 100.0, -(CHUNK_Z as f32) - 0.5);
        assert_eq!(game.camera_chunk(), [-1, 0, -2]);

        game.camera.position = Point3::new(CHUNK_X as f32, 100.0, 0.0);
        assert_eq!(
            game.camera_chunk(),
            [1, 0, 0],
            "a chunk's lower edge is inside it"
        );
    }

    // Movement and looking

    #[test]
    fn w_held_moves_forward() {
        let mut game = Game::new();
        let start_z = game.camera.position[2];
        game.update(&holding(&[Key::W]), 0.1);
        assert!(game.camera.position[2] < start_z);
    }

    #[test]
    fn d_held_strafes_right() {
        let mut game = Game::new();
        let start_x = game.camera.position[0];
        game.update(&holding(&[Key::D]), 0.1);
        assert!(game.camera.position[0] > start_x);
    }

    #[test]
    fn forward_follows_the_camera_yaw() {
        let mut game = Game::new();
        game.camera.yaw = FRAC_PI_2; // facing +x
        let start = game.camera.position;
        game.update(&holding(&[Key::W]), 0.1);
        assert!((game.camera.position.x - start.x - MOVE_SPEED * 0.1).abs() < 1e-4);
        assert!((game.camera.position.z - start.z).abs() < 1e-4);
    }

    #[test]
    fn space_rises_and_shift_sinks() {
        let mut game = Game::new();
        let start_y = game.camera.position.y;
        game.update(&holding(&[Key::Space]), 0.1);
        assert!(game.camera.position.y > start_y);

        let mut game = Game::new();
        game.update(&holding(&[Key::LShift]), 0.1);
        assert!(game.camera.position.y < start_y);
    }

    #[test]
    fn mouse_delta_turns_camera() {
        let mut game = Game::new();
        let mut input = InputState::default();
        input.on_mouse_motion(100.0, 0.0);
        game.update(&input, 0.016);
        assert!(game.camera.yaw > 0.0);
    }

    #[test]
    fn pitch_stops_short_of_straight_up_and_down() {
        // At exactly +-90 degrees the view matrix degenerates (see camera.rs).
        let mut game = Game::new();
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
        let mut game = Game::new();
        game.wants_capture = false;
        let mut input = InputState::default();
        input.on_mouse_motion(100.0, 100.0);
        game.update(&input, 0.016);
        assert_eq!((game.camera.yaw, game.camera.pitch), (0.0, 0.0));
    }

    #[test]
    fn escape_releases_and_click_recaptures() {
        let mut game = Game::new();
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
        let mut game = Game::new();
        game.update(&InputState::default(), 0.016);
        let mut expected = TimeOfDay::NOON;
        expected.advance(1);
        assert_eq!(game.time, expected);

        game.update(&holding(&[Key::T]), 0.016);
        expected.advance(FAST_FORWARD);
        assert_eq!(game.time, expected);
    }

    // Hotbar

    #[test]
    fn number_keys_jump_to_their_slot() {
        let mut game = Game::new();
        game.update(&holding(&[Key::NUMBERS[4]]), 0.016);
        assert_eq!(game.selected, 4);
    }

    #[test]
    fn small_scrolls_add_up_to_a_step() {
        let mut game = Game::new();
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
        let mut game = Game::new();
        game.world = World::new();
        game.world.insert_chunk([0, 0, 0], chunk);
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
        assert_eq!(game.world.block(ABOVE_TOP), Some(BlockId::Dirt));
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

    // Chunk loading

    #[test]
    fn the_first_frame_asks_for_the_nearest_chunks() {
        let mut game = Game::new(); // only [0, 0, 0] is loaded
        game.update_loaded_chunks();
        // Nothing arrives in the same frame: generation is on worker threads.
        assert_eq!(loaded(&game), 1);
        assert_eq!(game.gen_scheduler.in_flight_count(), MAX_GEN_IN_FLIGHT);
        for pos in [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]] {
            assert!(
                game.gen_scheduler.is_in_flight(pos),
                "neighbour {pos:?} asked for first"
            );
        }
        assert!(
            !game.gen_scheduler.is_in_flight([LOAD_RADIUS, 0, 0]),
            "far chunks wait their turn"
        );
        assert!(
            !game.gen_scheduler.is_in_flight([0, 0, 0]),
            "already loaded"
        );
    }

    #[test]
    fn finished_chunks_are_inserted_a_few_per_frame() {
        let mut game = Game::new();
        game.update_loaded_chunks();
        // Give the workers time to finish everything they were given.
        let start = std::time::Instant::now();
        while game.gen_scheduler.in_flight_count() > 0 {
            game.update_loaded_chunks();
            assert!(start.elapsed() < std::time::Duration::from_secs(60));
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(loaded(&game) > 1, "finished chunks get inserted");
        assert!(game.world.contains([1, 0, 0]));
    }

    #[test]
    fn loads_a_square_around_the_camera() {
        let mut game = Game::new();
        settle(&mut game);
        assert_eq!(loaded(&game), (LOAD_SIDE * LOAD_SIDE) as usize);
        assert!(
            game.world.contains([LOAD_RADIUS, 0, -LOAD_RADIUS]),
            "corners are in"
        );
        assert!(!game.world.contains([LOAD_RADIUS + 1, 0, 0]));
    }

    #[test]
    fn far_chunks_are_unloaded() {
        let mut game = Game::new();
        settle(&mut game);
        // Far enough that even the nearest old column (x = LOAD_RADIUS) is beyond the
        // unload radius, so only the new square is left.
        let chunks = LOAD_RADIUS + UNLOAD_RADIUS + 1;
        game.camera.position.x += (chunks * CHUNK_X as i32) as f32;
        settle(&mut game);
        assert!(!game.world.contains([0, 0, 0]));
        assert!(
            !game.world.contains([LOAD_RADIUS, 0, 0]),
            "the nearest old column is gone too"
        );
        assert_eq!(loaded(&game), (LOAD_SIDE * LOAD_SIDE) as usize);
    }

    #[test]
    fn chunks_just_outside_the_load_radius_stay_loaded() {
        let mut game = Game::new();
        settle(&mut game);
        game.camera.position.x += CHUNK_X as f32; // one chunk along +x
        settle(&mut game);
        // The x = -LOAD_RADIUS column is now one past the load radius, but inside
        // the unload radius: still loaded, next to the newly loaded square.
        assert!(game.world.contains([-LOAD_RADIUS, 0, 0]));
        assert_eq!(loaded(&game), ((LOAD_SIDE + 1) * LOAD_SIDE) as usize);
    }
}
