pub mod breaking;
pub mod camera;
pub mod debug;
pub mod items;
pub mod particles;
pub mod physics;
pub mod player;
pub mod save;
pub mod status;
pub mod weather;

use std::path::PathBuf;

use cgmath::Point3;

use worldgen::fluid::Fluid;

use crate::{
    blocks::BlockId,
    blocks::display::display_name,
    blocks::hardness::Tool,
    game::breaking::{Aim, Breaking, Outcome},
    game::camera::Camera,
    game::debug::{DebugInfo, Target},
    game::items::{
        GameMode, HOTBAR_SLOTS, Hotbar, ItemStack,
        dropped::{BREAK_DELAY, DroppedItem, DroppedItems, THROW_DELAY},
        drops::DropTable,
        needed_tool,
    },
    game::particles::{Conditions, Particles},
    game::player::{Intent, Player},
    game::save::SavedGame,
    game::status::Status,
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
    world::snapshot::{
        FogSnapshot, FrameSnapshot, GpuStats, HudSnapshot, ItemSprite, MeshUpdate, Tooltip,
    },
    world::visibility::{SECTION_HEIGHT, SectionPos},
    world::{LOAD_RADIUS, Submersion, World},
};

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

/// The player's drop table: beside the world's folder, so deleting the world keeps it.
const DROPS_FILE: &str = "drops.json";
/// How far off dropped items are still drawn, in blocks.
const ITEMS_DRAWN_WITHIN: f32 = 48.0;
/// How fast a thrown item leaves the player, in blocks a tick.
const THROW_SPEED: f32 = 0.3;
/// Distance, in blocks, at which fog is complete: the nearest edge of the loaded world,
/// so the fade finishes before chunks stop.
const FOG_END: f32 = (LOAD_RADIUS * CHUNK_X as i32) as f32;
/// The fog with the camera in water or lava. Distances are near Minecraft's feel; the
/// colours (linear RGB) are ours, the spring's after TFC's tint.
///
/// * `submersion`: What the camera is in.
/// * `lit`: How well lit the camera's cell is, 0 to 1.
fn underwater_fog(submersion: Submersion, lit: f32) -> FogSnapshot {
    let (colour, start, end) = match submersion {
        Submersion::Water => ([0.012, 0.055, 0.16], -4.0, 40.0),
        Submersion::SpringWater => ([0.05, 0.28, 0.25], -4.0, 32.0),
        Submersion::Lava => ([0.6, 0.1, 0.0], 0.0, 1.5),
    };
    // Never quite black, so the water still reads as water in a cave. Lava lights itself.
    let brightness = if submersion == Submersion::Lava {
        1.0
    } else {
        lit.max(0.08)
    };
    FogSnapshot {
        colour: colour.map(|c| c * brightness),
        start,
        end,
        submerged: true,
    }
}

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
    /// The player's view. It's at the eye of the player's body.
    camera: Camera,
    /// How the body under the camera is moving.
    player: Player,
    /// The world: blocks, and everything that loads, lights and meshes them.
    world: World,
    /// The world's seed.
    seed: u32,
    /// Whether the game wants the mouse grabbed for looking around.
    wants_capture: bool,
    /// What's in each hotbar slot.
    hotbar: Hotbar,
    /// Survival or creative.
    mode: GameMode,
    /// The passing message over the hotbar.
    status: Status,
    /// The items lying about.
    items: DroppedItems,
    /// What breaking blocks gives.
    drops: DropTable,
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
    /// The particles about.
    particles: Particles,
    /// Where the camera was at the last game tick.
    last_eye: [f32; 3],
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
        let seed = saved.as_ref().map_or(WORLD_SEED, |saved| saved.seed);
        let start = saved.as_ref().map_or([0.0, 0.0, 2.0], |saved| saved.eye);
        let own_drops = folder
            .as_deref()
            .and_then(std::path::Path::parent)
            .and_then(|data| std::fs::read_to_string(data.join(DROPS_FILE)).ok());
        let world = World::new(seed, start, folder);

        let mut camera = Camera::new(Point3::from(start));
        if let Some(saved) = &saved {
            camera.yaw = saved.yaw;
            camera.pitch = saved.pitch;
        } else {
            // Stand just above whatever's at the origin (ground, a plant or the sea). Engine
            // y 127 is sea level, so the camera never starts underwater.
            let ground = world.top_block_y(0, 2).unwrap_or(0);
            camera.position.y = ground.max(127) as f32 + 3.0;
        }

        let player = Player::new(saved.as_ref().is_some_and(|saved| saved.flying));

        Self {
            camera,
            player,
            world,
            seed,
            wants_capture: true,
            hotbar: saved.as_ref().map(|saved| saved.hotbar).unwrap_or_default(),
            mode: saved.as_ref().map(|saved| saved.mode).unwrap_or_default(),
            status: Status::default(),
            items: DroppedItems::restore(
                saved
                    .as_ref()
                    .map(|saved| saved.items.clone())
                    .unwrap_or_default(),
            ),
            drops: DropTable::new(own_drops.as_deref(), u64::from(seed)),
            tool: Tool::HAND,
            breaking: Breaking::default(),
            break_armed: false,
            selected: saved
                .as_ref()
                .map_or(0, |saved| saved.selected.min(HOTBAR_SLOTS - 1)),
            calendar: saved
                .as_ref()
                .map_or_else(|| Calendar::new(STEPS_PER_SECOND), |saved| saved.calendar),
            weather: LocalWeather::new(seed),
            particles: Particles::new(u64::from(seed)),
            last_eye: [0.0; 3],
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
            eye: self.player.standing_eye(self.camera.position.into()),
            yaw: self.camera.yaw,
            pitch: self.camera.pitch,
            selected: self.selected,
            mode: self.mode,
            flying: self.player.flying,
            hotbar: self.hotbar,
            items: self.items.all().to_vec(),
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
        let Some(block) = self.world.block(hit.block) else {
            return;
        };
        if self.world.remove_block(hit.block).is_ok() {
            self.particles.broken(&self.world, hit.block, block);
            if self.mode == GameMode::Survival {
                self.drop_from(block, hit.block);
            }
            self.break_unsupported([hit.block[0], hit.block[1] + 1, hit.block[2]]);
        }
    }

    /// Lets fall what a block that's been broken gives.
    ///
    /// * `block`: What it was.
    /// * `cell`: Where it was.
    fn drop_from(&mut self, block: BlockId, cell: [i32; 3]) {
        for stack in self.drops.roll(block) {
            let [x, y, z] = cell.map(|c| c as f32 + 0.5);
            let velocity = self.drops.toss();
            let item = DroppedItem::new(stack, [x, y - 0.25, z], velocity, BREAK_DELAY);
            self.items.spawn(item);
        }
    }

    /// Throws what's in the selected slot the way the player looks.
    ///
    /// * `all`: The whole stack, rather than one.
    fn throw(&mut self, all: bool) {
        let count = if all { u8::MAX } else { 1 };
        let Some(stack) = self.hotbar.take(self.selected, count) else {
            return;
        };
        let eye: [f32; 3] = self.camera.position.into();
        let way: [f32; 3] = self.camera.forward().into();
        let position = [eye[0], eye[1] - 0.3, eye[2]];
        let velocity = way.map(|v| v * THROW_SPEED);
        let item = DroppedItem::new(stack, position, velocity, THROW_DELAY);
        self.items.spawn(item);
    }

    /// Puts the targeted block in the hand, as the middle button does in creative: selects
    /// the slot that has it, or puts it in the selected one.
    fn pick_block(&mut self) {
        let Some(block) = self.target().and_then(|hit| self.world.block(hit.block)) else {
            return;
        };
        // A pile is picked as the single thing it's made of.
        let block = block.as_item();
        match self.hotbar.slot_of(block) {
            Some(slot) => self.selected = slot,
            None => {
                self.hotbar.0[self.selected] = Some(ItemStack {
                    item: block,
                    count: 1,
                });
            }
        }
    }

    /// Switches between survival and creative, and says which it is now.
    fn switch_mode(&mut self) {
        self.mode = self.mode.toggled();
        self.status.show(match self.mode {
            GameMode::Survival => "Survival mode",
            GameMode::Creative => "Creative mode",
        });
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
            // Creative breaks anything breakable at once.
            seconds: block.break_cost().map(|cost| match self.mode {
                GameMode::Survival => self.tool.seconds_for(cost),
                GameMode::Creative => 0.0,
            }),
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
        self.hotbar.0[self.selected].map(|stack| stack.item)
    }

    /// Puts one more of the held item on a pile, keeping any water round it.
    ///
    /// * `pos`: Where the pile is.
    /// * `pile`: What it becomes.
    fn add_to_pile(&mut self, pos: [i32; 3], pile: BlockId) {
        let water = self.world.fluid(pos);
        if self.world.set_block(pos, pile).is_err() {
            return;
        }
        // A full block of leaves can hold water too, so this only fails if the world is
        // busy, and then only the water is lost.
        if water.is_some() {
            let _ = self.world.set_fluid(pos, water);
        }
        if self.mode == GameMode::Survival {
            self.hotbar.take(self.selected, 1);
        }
    }

    /// Breaks what was lying or growing on a block that has just gone, with its drops.
    ///
    /// * `pos`: The cell above it.
    fn break_unsupported(&mut self, pos: [i32; 3]) {
        let below = self.world.block([pos[0], pos[1] - 1, pos[2]]);
        let (Some(block), Some(below)) = (self.world.block(pos), below) else {
            return;
        };
        if block.rests_on(below) {
            return;
        }
        // Not `remove_block`: that takes snow off a layer at a time.
        let left = self.world.fluid(pos).map_or(BlockId::Air, BlockId::Water);
        if self.world.set_block(pos, left).is_ok() && self.mode == GameMode::Survival {
            self.drop_from(block, pos);
        }
    }

    /// Places the selected block against the face of the targeted block.
    ///
    /// Does nothing if nothing is in reach, if the space isn't loaded and open (air, water or lava), if
    /// the block would be inside the player's body, or if the world can't take the edit this frame
    /// (see [`World::set_block`]).
    fn place_block(&mut self) {
        let Some(hit) = self.target() else { return };
        let Some(block) = self.selected_block() else {
            return;
        };
        // Clicking a loose rock or fallen leaves with more of the same adds to the pile.
        // A full one is clicked on like anything else.
        let target = self.world.block(hit.block);
        if let Some(pile) = target.and_then(|target| target.piled_with(block)) {
            self.add_to_pile(hit.block, pile);
            return;
        }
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
        if self
            .player
            .would_be_inside(self.camera.position.into(), cell, block)
        {
            return;
        }
        // Sticks, loose rocks and such can't hang in the air or off a wall.
        let below = [cell[0], cell[1] - 1, cell[2]];
        if !self
            .world
            .block(below)
            .is_some_and(|below| block.rests_on(below))
        {
            return;
        }
        // What can stand in water goes into still fresh or salt water without pushing it
        // out, as TFC's waterloggable blocks do.
        let water = match self.world.block(cell) {
            Some(BlockId::Water(fluid @ (Fluid::Fresh | Fluid::Salt)))
                if block.can_hold_fluid() =>
            {
                Some(fluid)
            }
            _ => None,
        };
        if self.world.set_block(cell, block).is_err() {
            return;
        }
        if water.is_some() {
            // Edits are made at once, so this can't be busy if that one wasn't.
            let _ = self.world.set_fluid(cell, water);
        }
        if self.mode == GameMode::Survival {
            self.hotbar.take(self.selected, 1);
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
        // Drawn from a copy, so easing the view doesn't move the player.
        let mut view = self.camera;
        view.position.y += self.player.view_offset();
        view.fovy *= self.player.view_widening();
        let view_proj = view.view_proj(aspect);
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
        let daylight = dim(time.daylight(), weather.level);
        FrameSnapshot {
            view_proj,
            visible_sections,
            target_shape: self
                .target()
                .filter(|_| self.wants_capture)
                .map_or_else(Vec::new, |hit| self.world.shape(hit.block)),
            crack: self.breaking.crack(),
            crack_shape: self
                .breaking
                .crack()
                .map_or_else(Vec::new, |crack| self.world.shape(crack.cell)),
            daylight,
            sky_colour: cloud_over(time.sky_colour(), weather.level),
            sun_direction: time.sun_direction(),
            time_of_year: self.calendar.fraction_of_year(),
            warmth_of_year: self.calendar.warmth_of_year(),
            hud: HudSnapshot {
                hotbar: self.hotbar.0,
                selected: self.selected,
                counts: self.mode == GameMode::Survival,
                tooltip: self.tooltip(),
                status: self.status.current(),
            },
            items: self.item_sprites(),
            eye: self.camera.position.into(),
            fog: self.fog(cloud_over(time.horizon_colour(), weather.level), daylight),
            weather,
            particles: self.particles.sprites(self.between_ticks()),
            debug_lines,
            ui_scale: window.scale_factor as f32,
        }
    }

    /// What the tooltip says, if a block is being looked at (and, as for its outline, the
    /// mouse is captured).
    fn tooltip(&self) -> Option<Tooltip> {
        let hit = self.target().filter(|_| self.wants_capture)?;
        let block = self.world.block(hit.block)?;
        let item = block.as_item();
        Some(Tooltip {
            item,
            name: display_name(item),
            tool: needed_tool(self.selected_block(), block),
            gives: self.mode == GameMode::Survival && self.drops.gives(block),
        })
    }

    /// The fog this frame: the distance haze in air, or close and coloured with the
    /// camera in water or lava.
    ///
    /// * `horizon`: The colour distant terrain fades to in air.
    /// * `daylight`: How much sky light reaches the ground, 0 to 1.
    fn fog(&self, horizon: [f32; 3], daylight: f32) -> FogSnapshot {
        let eye: [f32; 3] = self.camera.position.into();
        let Some(submersion) = self.world.submerged_in(eye) else {
            return FogSnapshot {
                colour: horizon,
                start: FOG_END * FOG_START_FRACTION,
                end: FOG_END,
                submerged: false,
            };
        };
        let cell = eye.map(|v| v.floor() as i32);
        let sky = f32::from(self.world.sky_light(cell)) / 15.0 * daylight;
        let lit = sky.max(f32::from(self.world.block_light(cell)) / 15.0);
        underwater_fog(submersion, lit)
    }

    /// The dropped items near enough to draw, as they are between the last tick and the
    /// next.
    fn item_sprites(&self) -> Vec<ItemSprite> {
        let eye: [f32; 3] = self.camera.position.into();
        let between = self.between_ticks();
        self.items
            .all()
            .iter()
            .filter(|item| (0..3).all(|i| (item.position[i] - eye[i]).abs() < ITEMS_DRAWN_WITHIN))
            .map(|item| {
                let mut position: [f32; 3] = std::array::from_fn(|i| {
                    item.previous[i] + (item.position[i] - item.previous[i]) * between
                });
                let cell = position.map(|v| v.floor() as i32);
                let age = item.age as f32 + between;
                // It bobs as it turns, a little above where it lies.
                position[1] += 0.06 + 0.05 * (age * 0.1).sin();
                let climate =
                    self.world
                        .climate_at(cell[0], cell[2])
                        .map_or([10.0, 250.0, 0.0, 0.0], |c| {
                            [
                                c.temperature,
                                c.rainfall,
                                c.rain_variance,
                                c.base_groundwater,
                            ]
                        });
                ItemSprite {
                    item: item.stack.item,
                    position,
                    angle: age / 20.0,
                    climate,
                    light: [self.world.sky_light(cell), self.world.block_light(cell)]
                        .map(|level| f32::from(level) / 15.0),
                }
            })
            .collect()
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
            mode: self.mode,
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
        if self.wants_capture {
            if input.key_pressed(Key::G) {
                self.switch_mode();
            }
            if input.key_pressed(Key::Q) {
                self.throw(input.key_down(Key::LControl));
            }
            if self.mode == GameMode::Creative && input.mouse_pressed(MouseButton::Middle) {
                self.pick_block();
            }
        }
        self.update_breaking(input, dt, can_edit);
        self.status.tick(dt);

        self.move_player(input, dt);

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
            self.world
                .tick_weather(self.camera.position.into(), &self.calendar);
            self.weather
                .tick(&self.world, self.camera.position.into(), &self.calendar);
            self.tick_particles();
            let world = &self.world;
            self.items.tick(
                |cell| world.block(cell),
                self.camera.position.into(),
                &mut self.hotbar,
            );
        }
        if self.steps.is_multiple_of(STEPS_PER_SAVE) {
            self.save();
        }
        if input.key_pressed(Key::Y) {
            self.calendar.skip_days(self.calendar.days_in_month());
        }
    }

    /// Walks, falls or flies the player by one step, and takes the camera with it.
    ///
    /// * `input`: The input state for this step.
    /// * `dt`: The length of the step, in seconds.
    fn move_player(&mut self, input: &InputState, dt: f32) {
        let forward = axis(input, Key::W, Key::S);
        let strafe = axis(input, Key::D, Key::A);
        let (s, c) = self.camera.yaw.sin_cos();
        let walk = [forward * s + strafe * c, -forward * c + strafe * s];
        // Two keys at once go no faster than one.
        let length = walk[0].hypot(walk[1]).max(1.0);
        let intent = Intent {
            walk: walk.map(|v| v / length),
            forward: forward > 0.0,
            forward_pressed: input.key_pressed(Key::W),
            look_up: self.camera.pitch.sin(),
            jump: input.key_down(Key::Space),
            jump_pressed: input.key_pressed(Key::Space),
            sink: input.key_down(Key::LShift),
            sprint: input.key_down(Key::LControl),
        };
        // `world` is borrowed on its own so the closure doesn't borrow all of `self`,
        // which `self.player.step` needs to change part of.
        let world = &self.world;
        let eye = self.player.step(
            self.camera.position.into(),
            intent,
            self.mode == GameMode::Creative,
            dt,
            |cell| world.block(cell),
        );
        self.camera.position = Point3::from(eye);
    }

    /// How far the moment is from the last game tick to the next, 0 to 1.
    fn between_ticks(&self) -> f32 {
        let per_tick = STEPS_PER_SECOND / TICKS_PER_SECOND;
        (self.steps % per_tick) as f32 / per_tick as f32
    }

    /// Moves the particles on a game tick, and lets the blocks round the camera make more.
    fn tick_particles(&mut self) {
        let eye: [f32; 3] = self.camera.position.into();
        let conditions = Conditions {
            eye,
            moved: eye != self.last_eye,
            calendar: &self.calendar,
            weather: self.weather.weather(),
            precipitating: self.weather.raining(),
        };
        self.particles.tick(&self.world, &conditions);
        self.last_eye = eye;
        // Bits fly off the block being dug.
        if self.breaking.crack().is_some()
            && let Some(hit) = self.target()
            && let Some(block) = self.world.block(hit.block)
        {
            self.particles
                .chip(&self.world, hit.block, block, hit.normal);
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
    use crate::game::player::{EYE_HEIGHT, FLY_SPEED};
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
        game.mode = GameMode::Creative;
        game.hotbar.0[2] = Some(stone(12));
        game.throw(false); // nothing in slot 4
        game.items.spawn(DroppedItem::new(
            stone(3),
            [70.5, 195.0, -20.5],
            [0.0; 3],
            10,
        ));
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
        assert_eq!(game.mode, GameMode::Creative);
        assert_eq!(game.hotbar.0[2], Some(stone(12)));
        assert_eq!(game.items.all()[0].stack, stone(3));
    }

    // Items

    /// A game looking straight down at a stone floor three blocks below.
    fn over_stone() -> (Game, [i32; 3]) {
        let mut game = Game::new(None);
        game.camera.position = Point3::new(8.5, 203.7, 8.5);
        game.camera.pitch = -1.55;
        let cell = [8, 200, 8];
        for x in 6..11 {
            for z in 6..11 {
                game.world.set_block([x, 200, z], BlockId::Stone).unwrap();
            }
        }
        (game, cell)
    }

    fn stone(count: u8) -> ItemStack {
        ItemStack {
            item: BlockId::Stone,
            count,
        }
    }

    #[test]
    fn a_new_game_carries_nothing_and_is_survival() {
        let game = Game::new(None);
        assert_eq!(game.hotbar, Hotbar::default());
        assert_eq!(game.mode, GameMode::Survival);
    }

    #[test]
    fn breaking_drops_the_block_in_survival_and_not_in_creative() {
        for (mode, dropped) in [(GameMode::Survival, 1), (GameMode::Creative, 0)] {
            let (mut game, cell) = over_stone();
            game.mode = mode;
            game.break_block();
            assert_eq!(game.world.block(cell), Some(BlockId::Air));
            assert_eq!(game.items.all().len(), dropped, "{mode:?}");
        }
    }

    #[test]
    fn creative_breaks_on_the_click() {
        let mut game = flat_game(GROUND as f32 + 2.7);
        game.mode = GameMode::Creative;
        let mut input = InputState::default();
        input.on_mouse_button(MouseButton::Left, true);
        game.update(&input, 1.0 / 60.0);
        assert_eq!(game.world.block(TOP), Some(BlockId::Air));
        assert!(game.items.all().is_empty());
    }

    #[test]
    fn g_switches_the_mode_and_says_so() {
        let mut game = Game::new(None);
        let mut input = holding(&[Key::G]);
        for (mode, says) in [
            (GameMode::Creative, "Creative mode"),
            (GameMode::Survival, "Survival mode"),
        ] {
            game.update(&input, 1.0 / 60.0);
            assert_eq!(game.mode, mode);
            assert_eq!(game.status.current().map(|m| m.text), Some(says));
            input.end_tick();
            input.on_key(Key::G, false);
            input.end_tick();
            input.on_key(Key::G, true);
        }
    }

    #[test]
    fn placing_uses_up_the_stack_in_survival_and_not_in_creative() {
        for (mode, left) in [
            (GameMode::Survival, None),
            (GameMode::Creative, Some(stone(1))),
        ] {
            let (mut game, cell) = over_stone();
            game.mode = mode;
            game.hotbar.0[0] = Some(stone(1));
            game.place_block();
            assert_eq!(
                game.world.block([cell[0], cell[1] + 1, cell[2]]),
                Some(BlockId::Stone)
            );
            assert_eq!(game.hotbar.0[0], left, "{mode:?}");
        }
    }

    #[test]
    fn a_stick_cant_go_on_a_wall_and_comes_away_with_its_ground() {
        let stick = BlockId::Stick(worldgen::litter::StickShape::ALL[0]);
        let (mut game, cell) = over_stone();
        game.hotbar.0[0] = Some(ItemStack {
            item: stick,
            count: 2,
        });
        // Against the side of a block with nothing under the space.
        game.world.set_block([8, 202, 7], BlockId::Stone).unwrap();
        game.camera.position = Point3::new(8.5, 202.5, 9.5);
        game.camera.yaw = 0.0;
        game.camera.pitch = 0.0;
        game.place_block();
        assert_eq!(game.world.block([8, 202, 8]), Some(BlockId::Air));
        assert_eq!(game.hotbar.0[0].map(|s| s.count), Some(2), "none used up");

        // On the floor it goes, and leaves when the floor does.
        game.camera.position = Point3::new(8.5, 203.7, 8.5);
        game.camera.pitch = -1.55;
        game.place_block();
        let above = [cell[0], cell[1] + 1, cell[2]];
        assert_eq!(game.world.block(above), Some(stick));
        game.world.set_block(cell, BlockId::Air).unwrap();
        game.break_unsupported(above);
        assert_eq!(game.world.block(above), Some(BlockId::Air));
    }

    #[test]
    fn a_held_rock_joins_the_one_on_the_ground() {
        use worldgen::rock::{Pebbles, Rock, RockForm};
        let rock = |n| BlockId::Rock(Rock::Granite, RockForm::Loose(n));
        let (mut game, cell) = over_stone();
        let above = [cell[0], cell[1] + 1, cell[2]];
        game.world.set_block(above, rock(Pebbles::One)).unwrap();
        game.world.set_fluid(above, Some(Fluid::Fresh)).unwrap();
        game.hotbar.0[0] = Some(ItemStack {
            item: rock(Pebbles::One),
            count: 3,
        });
        game.place_block();
        game.place_block();
        assert_eq!(game.world.block(above), Some(rock(Pebbles::Three)));
        assert_eq!(
            game.world.fluid(above),
            Some(Fluid::Fresh),
            "still under water"
        );
        assert_eq!(game.hotbar.0[0].map(|s| s.count), Some(1));
        // The pile is full: nothing goes on top of it.
        game.place_block();
        assert_eq!(game.hotbar.0[0].map(|s| s.count), Some(1));
    }

    #[test]
    fn a_rock_put_into_water_leaves_the_water_there() {
        use worldgen::rock::{Pebbles, Rock, RockForm};
        let rock = BlockId::Rock(Rock::Granite, RockForm::Loose(Pebbles::One));
        for (block, held) in [(rock, Some(Fluid::Fresh)), (BlockId::Stone, None)] {
            let (mut game, cell) = over_stone();
            let above = [cell[0], cell[1] + 1, cell[2]];
            game.world
                .set_block(above, BlockId::Water(Fluid::Fresh))
                .unwrap();
            game.hotbar.0[0] = Some(ItemStack {
                item: block,
                count: 1,
            });
            game.place_block();
            assert_eq!(game.world.block(above), Some(block));
            assert_eq!(game.world.fluid(above), held, "{block:?}");
        }
    }

    #[test]
    fn throwing_takes_one_or_the_whole_stack() {
        let mut game = Game::new(None);
        game.hotbar.0[0] = Some(stone(5));
        game.throw(false);
        assert_eq!(game.hotbar.0[0], Some(stone(4)));
        game.throw(true);
        assert_eq!(game.hotbar.0[0], None);
        let counts: Vec<u8> = game.items.all().iter().map(|i| i.stack.count).collect();
        assert_eq!(counts, [1, 4]);
        game.throw(true); // an empty hand throws nothing
        assert_eq!(game.items.all().len(), 2);
    }

    #[test]
    fn the_middle_button_picks_the_block_looked_at() {
        let (mut game, _) = over_stone();
        game.hotbar.0[3] = Some(stone(2));
        game.pick_block();
        assert_eq!(game.selected, 3, "the slot that has it");
        game.hotbar.0[3] = None;
        game.selected = 6;
        game.pick_block();
        assert_eq!(game.hotbar.0[6], Some(stone(1)));
    }

    // Movement and looking

    /// A creative player flying high over the world, clear of everything.
    fn flying_game() -> Game {
        let mut game = Game::new(None);
        game.mode = GameMode::Creative;
        game.player.flying = true;
        game.camera.position.y = 350.0;
        game
    }

    #[test]
    fn w_held_moves_forward() {
        let mut game = flying_game();
        let start_z = game.camera.position[2];
        game.update(&holding(&[Key::W]), 0.1);
        assert!(game.camera.position[2] < start_z);
    }

    #[test]
    fn d_held_strafes_right() {
        let mut game = flying_game();
        let start_x = game.camera.position[0];
        game.update(&holding(&[Key::D]), 0.1);
        assert!(game.camera.position[0] > start_x);
    }

    #[test]
    fn forward_follows_the_camera_yaw() {
        let mut game = flying_game();
        game.camera.yaw = FRAC_PI_2; // facing +x
        let start = game.camera.position;
        game.update(&holding(&[Key::W]), 0.1);
        assert!((game.camera.position.x - start.x - FLY_SPEED * 0.1).abs() < 1e-4);
        assert!((game.camera.position.z - start.z).abs() < 1e-4);
    }

    #[test]
    fn going_diagonally_is_no_faster() {
        let mut game = flying_game();
        let start = game.camera.position;
        game.update(&holding(&[Key::W, Key::D]), 0.1);
        let by = game.camera.position - start;
        assert!((by.x.hypot(by.z) - FLY_SPEED * 0.1).abs() < 1e-4);
    }

    #[test]
    fn space_rises_and_shift_sinks_in_flight() {
        let mut game = flying_game();
        game.update(&holding(&[Key::Space]), 0.1);
        assert!(game.camera.position.y > 350.0);

        let mut game = flying_game();
        game.update(&holding(&[Key::LShift]), 0.1);
        assert!(game.camera.position.y < 350.0);
    }

    #[test]
    fn a_survival_player_falls_and_stands_on_the_ground() {
        let mut game = flat_game(GROUND as f32 + 6.0);
        for _ in 0..90 {
            game.update(&InputState::default(), 1.0 / 60.0);
        }
        assert!((game.camera.position.y - (GROUND as f32 + EYE_HEIGHT)).abs() < 0.01);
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
        let hit = flat_game(GROUND as f32 + 2.7)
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
        let mut game = flat_game(GROUND as f32 + 2.7);
        game.break_block();
        assert_eq!(game.world.block(TOP), Some(BlockId::Air));
    }

    #[test]
    fn place_puts_the_selected_block_against_the_hit_face() {
        let mut game = flat_game(GROUND as f32 + 2.7);
        game.hotbar.0[1] = Some(ItemStack {
            item: BlockId::DIRT,
            count: 2,
        });
        game.selected = 1;
        game.place_block();
        assert_eq!(game.world.block(ABOVE_TOP), Some(BlockId::DIRT));
    }

    #[test]
    fn an_empty_slot_places_nothing() {
        let mut game = flat_game(GROUND as f32 + 2.7);
        game.hotbar.0[8] = None;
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
        let mut game = flat_game(GROUND as f32 + 2.7);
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
        let mut game = flat_game(GROUND as f32 + 2.7);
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
        let mut game = flat_game(GROUND as f32 + 2.7);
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
        let mut game = flat_game(GROUND as f32 + 2.7);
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
        let mut game = flat_game(GROUND as f32 + 2.7);
        game.wants_capture = false;
        let mut input = InputState::default();
        input.on_mouse_button(MouseButton::Left, true);
        game.update(&input, 0.1);
        input.end_tick();
        game.update(&input, 0.1);
        assert_eq!(game.breaking.crack(), None);
    }
}
