//! The player's body: how it walks, sprints, crouches, falls, jumps, swims and flies.
//!
//! The camera holds where the eye is; this holds how the body is moving, and works out
//! where the eye goes next. Speeds are Minecraft's, per second, and swimming is as it has
//! been since 1.13. Must not depend on rendering or `World`: the world comes in as a
//! function from a cell to its block.

use crate::{
    blocks::{BlockId, collision::Aabb},
    game::physics::{STEP_HEIGHT, collides, move_body, overlaps, river_current},
    world::chunk::CHUNK_Y,
};

/// Half the body's width, in blocks.
const HALF_WIDTH: f32 = 0.3;
/// How high the eye is above the feet, standing. Saved games keep the eye at this height.
pub const EYE_HEIGHT: f32 = 1.62;

/// Walking speed, blocks a second.
pub const WALK_SPEED: f32 = 4.317;
/// Running speed.
pub const SPRINT_SPEED: f32 = 5.612;
/// Creeping along, crouched.
const CROUCH_SPEED: f32 = WALK_SPEED * 0.3;
/// Wading and paddling.
const WADE_SPEED: f32 = 3.0;
/// Swimming flat out (sprinting in water).
const SWIM_FAST: f32 = 5.6;
/// Flying speed. Far faster than Minecraft's: it's for looking round the world.
pub const FLY_SPEED: f32 = 30.0;

/// How fast falling speeds up, blocks a second each second.
const GRAVITY: f32 = 32.0;
/// The fastest fall.
const TERMINAL_SPEED: f32 = 78.4;
/// How high a jump goes, in blocks.
const JUMP_HEIGHT: f32 = 1.25;

/// How fast the body sinks in water with nothing held.
const SINK_SPEED: f32 = 1.0;
/// How fast Space and Shift take it up and down in water.
const DIVE_SPEED: f32 = 3.5;
/// The push upwards that gets a swimmer over the edge of a bank.
const CLIMB_SPEED: f32 = 7.0;

/// How quickly a river takes hold of a body, blocks a second each second.
const CURRENT_PULL: f32 = 24.0;
/// How quickly what the river gave is lost on dry ground.
const GROUND_BRAKE: f32 = 60.0;

/// The longest time between two presses that counts as a double tap, in seconds.
const DOUBLE_TAP: f32 = 0.3;
/// How much wider the view gets while sprinting.
const SPRINT_VIEW: f32 = 0.1;
/// How quickly the view catches up with a change of stance or pace, a fraction a second.
const VIEW_EASE: f32 = 12.0;

/// What the player wants to do this step, already read off the keys.
#[derive(Clone, Copy, Debug, Default)]
pub struct Intent {
    /// The way to go on the flat, `[x, z]`: a unit vector, or zero.
    pub walk: [f32; 2],
    /// Forwards is held: what sprinting needs.
    pub forward: bool,
    /// Forwards went down this step, for the double tap that starts a sprint.
    pub forward_pressed: bool,
    /// How far up the player looks: the sine of the pitch. Steers a fast swim.
    pub look_up: f32,
    /// Space is held: jump, swim up, or fly up.
    pub jump: bool,
    /// Space went down this step.
    pub jump_pressed: bool,
    /// Shift is held: crouch, swim down, or fly down.
    pub sink: bool,
    /// Ctrl is held: sprint.
    pub sprint: bool,
}

/// How the body is holding itself, which sets how tall it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stance {
    /// Upright.
    #[default]
    Standing,
    /// Crouched: slower, and careful at edges.
    Crouching,
    /// Flat out, swimming (or crawling, if there's no room to get up).
    Swimming,
}

impl Stance {
    /// The body's height and its eye's, above the feet (Minecraft's).
    fn size(self) -> (f32, f32) {
        match self {
            Stance::Standing => (1.8, EYE_HEIGHT),
            Stance::Crouching => (1.5, 1.27),
            Stance::Swimming => (0.6, 0.4),
        }
    }

    /// The box of a body standing like this with its feet at `feet`.
    fn body(self, [x, y, z]: [f32; 3]) -> Aabb {
        Aabb {
            min: [x - HALF_WIDTH, y, z - HALF_WIDTH],
            max: [x + HALF_WIDTH, y + self.size().0, z + HALF_WIDTH],
        }
    }
}

/// Spots two presses of a key close together.
#[derive(Clone, Copy, Debug, Default)]
struct DoubleTap {
    /// Seconds left for the second press.
    window: f32,
}

impl DoubleTap {
    /// Lets `dt` seconds pass. Returns whether this step's press completes a double tap.
    fn update(&mut self, pressed: bool, dt: f32) -> bool {
        self.window = (self.window - dt).max(0.0);
        if !pressed {
            return false;
        }
        let second = self.window > 0.0;
        self.window = if second { 0.0 } else { DOUBLE_TAP };
        second
    }
}

/// How the player's body is moving.
#[derive(Clone, Copy, Debug, Default)]
pub struct Player {
    /// Whether it's flying: no gravity, and straight through blocks. Only in creative.
    pub flying: bool,
    stance: Stance,
    sprinting: bool,
    /// Speed up (positive) or down, blocks a second.
    fall_speed: f32,
    /// What a river has given it, `[x, z]` in blocks a second.
    drift: [f32; 2],
    /// Whether it's standing on something.
    on_ground: bool,
    /// Whether the last step ran into something sideways.
    against_wall: bool,
    jump_taps: DoubleTap,
    forward_taps: DoubleTap,
    /// How far the view still is above where the eye has moved to, after a change of stance.
    eye_lag: f32,
    /// How far the view has widened for a sprint, 0 to 1.
    widening: f32,
}

/// Moves `value` towards `target` by at most `by`.
fn approach(value: f32, target: f32, by: f32) -> f32 {
    value + (target - value).clamp(-by, by)
}

impl Player {
    /// A body at rest.
    ///
    /// * `flying`: Whether it starts off flying, as a saved game may.
    pub fn new(flying: bool) -> Player {
        Player {
            flying,
            ..Player::default()
        }
    }

    /// How far above the eye the view is drawn from, easing to nothing after a change of
    /// stance so it doesn't jolt.
    pub fn view_offset(&self) -> f32 {
        self.eye_lag
    }

    /// What to multiply the field of view by: a little more while sprinting.
    pub fn view_widening(&self) -> f32 {
        1.0 + SPRINT_VIEW * self.widening
    }

    /// Where the eye would be if the body stood up, which is what's saved.
    ///
    /// * `eye`: Where the eye is now.
    pub fn standing_eye(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        [x, y - self.stance.size().1 + EYE_HEIGHT, z]
    }

    /// The feet, for an eye at `eye`.
    fn feet(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        [x, y - self.stance.size().1, z]
    }

    /// Whether a block put in a cell would be inside the body.
    ///
    /// * `eye`: Where the player's eye is.
    /// * `cell`: Where the block would go.
    /// * `block`: The block: one with no collision boxes is never in the way.
    pub fn would_be_inside(&self, eye: [f32; 3], cell: [i32; 3], block: BlockId) -> bool {
        let body = self.stance.body(self.feet(eye));
        block.collision_boxes().iter().any(|b| {
            let placed = Aabb {
                min: std::array::from_fn(|i| b.min[i] + cell[i] as f32),
                max: std::array::from_fn(|i| b.max[i] + cell[i] as f32),
            };
            overlaps(body, placed)
        })
    }

    /// Takes the stance wanted, or the nearest smaller one there's room for.
    fn take_stance(
        &mut self,
        wanted: Stance,
        feet: [f32; 3],
        block: &impl Fn([i32; 3]) -> Option<BlockId>,
    ) {
        let order = [Stance::Standing, Stance::Crouching, Stance::Swimming];
        let next = order
            .into_iter()
            .skip_while(|&stance| stance != wanted)
            .find(|stance| !collides(stance.body(feet), block, CHUNK_Y as i32))
            .unwrap_or(wanted);
        self.eye_lag += self.stance.size().1 - next.size().1;
        self.stance = next;
    }

    /// Eases the view towards where the body now is.
    fn settle_view(&mut self, dt: f32) {
        let keep = (1.0 - VIEW_EASE * dt).max(0.0);
        self.eye_lag *= keep;
        let wide = if self.sprinting { 1.0 } else { 0.0 };
        self.widening = wide + (self.widening - wide) * keep;
    }

    /// Cuts a crouched walk short where it would go over an edge (Minecraft's sneaking):
    /// takes off a little at a time until there's something to stand on.
    fn stay_on(
        &self,
        feet: [f32; 3],
        mut by: [f32; 2],
        block: &impl Fn([i32; 3]) -> Option<BlockId>,
    ) -> [f32; 2] {
        let supported = |x: f32, z: f32| {
            let mut under = self.stance.body([feet[0] + x, feet[1], feet[2] + z]);
            under.max[1] = under.min[1];
            under.min[1] -= STEP_HEIGHT;
            collides(under, block, CHUNK_Y as i32)
        };
        let shrink = |v: f32| approach(v, 0.0, 0.02);
        while by[0] != 0.0 && !supported(by[0], 0.0) {
            by[0] = shrink(by[0]);
        }
        while by[1] != 0.0 && !supported(0.0, by[1]) {
            by[1] = shrink(by[1]);
        }
        while by != [0.0; 2] && !supported(by[0], by[1]) {
            by = by.map(shrink);
        }
        by
    }

    /// Moves the player on by one step.
    ///
    /// * `eye`: Where the eye is now.
    /// * `intent`: What the player wants to do.
    /// * `may_fly`: Whether flying is allowed (creative).
    /// * `dt`: The length of the step, in seconds.
    /// * `block`: The block at a cell, or `None` if it isn't loaded.
    ///
    /// Returns where the eye is after the step.
    pub fn step(
        &mut self,
        eye: [f32; 3],
        intent: Intent,
        may_fly: bool,
        dt: f32,
        block: impl Fn([i32; 3]) -> Option<BlockId>,
    ) -> [f32; 3] {
        if self.jump_taps.update(intent.jump_pressed, dt) {
            self.flying = !self.flying;
            self.fall_speed = 0.0;
        }
        self.flying &= may_fly;
        let tapped = self.forward_taps.update(intent.forward_pressed, dt);
        let feet = self.feet(eye);

        // What the body is in: liquid low down, and whether that's a river.
        let at = |y: f32| block([feet[0], y, feet[2]].map(|v| v.floor() as i32));
        let low = at(feet[1] + 0.3);
        let in_liquid = low.and_then(BlockId::liquid).is_some();
        let river = low.and_then(river_current);
        let head_under = block(eye.map(|v| v.floor() as i32))
            .and_then(BlockId::liquid)
            .is_some();

        self.sprinting = intent.forward
            && (self.sprinting || intent.sprint || tapped)
            && river.is_none()
            && self.stance != Stance::Crouching
            && (in_liquid || !self.against_wall);

        // A fast swim starts with the head under, and lasts while the body is in water.
        let swimming_fast = !self.flying
            && self.sprinting
            && in_liquid
            && (head_under || self.stance == Stance::Swimming);
        let wanted = if swimming_fast {
            Stance::Swimming
        } else if intent.sink && !in_liquid && !self.flying {
            Stance::Crouching
        } else {
            Stance::Standing
        };
        if self.flying {
            self.eye_lag += self.stance.size().1 - EYE_HEIGHT;
            self.stance = Stance::Standing;
        } else {
            self.take_stance(wanted, feet, &block);
        }
        let eye_height = self.stance.size().1;
        self.settle_view(dt);

        if self.flying {
            let rise = f32::from(i8::from(intent.jump) - i8::from(intent.sink));
            self.on_ground = false;
            self.drift = [0.0; 2];
            return [
                eye[0] + intent.walk[0] * FLY_SPEED * dt,
                feet[1] + EYE_HEIGHT + rise * FLY_SPEED * dt,
                eye[2] + intent.walk[1] * FLY_SPEED * dt,
            ];
        }

        let mut speed = match self.stance {
            _ if in_liquid => WADE_SPEED,
            Stance::Standing if self.sprinting => SPRINT_SPEED,
            Stance::Standing => WALK_SPEED,
            // Crawling is as slow as crouching.
            Stance::Crouching | Stance::Swimming => CROUCH_SPEED,
        };
        let before = self.fall_speed;
        if in_liquid {
            let dive = f32::from(i8::from(intent.jump) - i8::from(intent.sink));
            self.fall_speed = if intent.jump && self.against_wall {
                CLIMB_SPEED
            } else if dive != 0.0 {
                dive * DIVE_SPEED
            } else if swimming_fast {
                // Where the player looks, but no leaping out of the water by looking up.
                let up = intent.look_up * SWIM_FAST;
                if head_under { up } else { up.min(0.0) }
            } else {
                // A fall into water is soon slowed to a sink.
                (before - GRAVITY * dt).max(-SINK_SPEED)
            };
            if swimming_fast {
                speed = SWIM_FAST * (1.0 - intent.look_up * intent.look_up).max(0.0).sqrt();
            }
        } else if intent.jump && self.on_ground {
            // v² = 2gh gives the speed that just reaches the height.
            self.fall_speed = (2.0 * GRAVITY * JUMP_HEIGHT).sqrt();
        }
        let start = self.fall_speed;
        if !in_liquid {
            self.fall_speed = (start - GRAVITY * dt).max(-TERMINAL_SPEED);
        }
        // The average of the speed at the step's two ends: exact for steady gravity, so
        // a jump reaches the same height whatever the step length.
        let rise = (start + self.fall_speed) / 2.0 * dt;

        // A river takes hold gradually, and lets go at once on dry ground. In the air
        // the body keeps what it has.
        if let Some(current) = river {
            for i in 0..2 {
                self.drift[i] = approach(self.drift[i], current[i], CURRENT_PULL * dt);
            }
        } else if self.on_ground || in_liquid {
            self.drift = self.drift.map(|v| approach(v, 0.0, GROUND_BRAKE * dt));
        }

        let mut across: [f32; 2] =
            std::array::from_fn(|i| (intent.walk[i] * speed + self.drift[i]) * dt);
        if self.stance == Stance::Crouching && self.on_ground && rise <= 0.0 {
            across = self.stay_on(feet, across, &block);
        }
        let moved = move_body(
            self.stance.body(feet),
            [across[0], rise, across[1]],
            self.on_ground,
            &block,
            CHUNK_Y as i32,
        );
        self.on_ground = moved.on_ground;
        self.against_wall = moved.blocked[0] || moved.blocked[2];
        if moved.blocked[1] {
            self.fall_speed = 0.0;
        }
        [
            eye[0] + moved.by[0],
            feet[1] + eye_height + moved.by[1],
            eye[2] + moved.by[2],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::physics::RIVER_SPEED;
    use worldgen::{flow::Flow, fluid::Fluid};

    const DT: f32 = 1.0 / 60.0;

    /// Stone below y = 10, air above.
    fn flat(cell: [i32; 3]) -> Option<BlockId> {
        Some(if cell[1] < 10 {
            BlockId::Stone
        } else {
            BlockId::Air
        })
    }

    /// Water from y = 10 up to 20 over a stone bed.
    fn pool(fluid: Fluid) -> impl Fn([i32; 3]) -> Option<BlockId> {
        move |cell| match cell[1] {
            10..20 => Some(BlockId::Water(fluid)),
            _ => flat(cell),
        }
    }

    fn standing() -> [f32; 3] {
        [0.5, 10.0 + EYE_HEIGHT, 0.5]
    }

    /// Runs `steps` steps with the same intent. Returns where the eye ends up.
    fn run(
        player: &mut Player,
        mut eye: [f32; 3],
        intent: Intent,
        steps: usize,
        block: impl Fn([i32; 3]) -> Option<BlockId>,
    ) -> [f32; 3] {
        for _ in 0..steps {
            eye = player.step(eye, intent, false, DT, &block);
        }
        eye
    }

    /// Walking east.
    fn east() -> Intent {
        Intent {
            walk: [1.0, 0.0],
            forward: true,
            ..Intent::default()
        }
    }

    #[test]
    fn a_dropped_player_lands_on_the_ground() {
        let mut player = Player::default();
        let eye = run(&mut player, [0.5, 20.0, 0.5], Intent::default(), 120, flat);
        assert!((eye[1] - (10.0 + EYE_HEIGHT)).abs() < 0.01);
        assert!(player.on_ground);
    }

    #[test]
    fn a_jump_clears_a_block_and_comes_down() {
        let mut player = Player::default();
        run(&mut player, standing(), Intent::default(), 2, flat);
        let jump = Intent {
            jump: true,
            ..Intent::default()
        };
        let mut eye = player.step(standing(), jump, false, DT, flat);
        let mut top = eye[1];
        for _ in 0..60 {
            eye = player.step(eye, Intent::default(), false, DT, flat);
            top = top.max(eye[1]);
        }
        let height = top - standing()[1];
        assert!((height - JUMP_HEIGHT).abs() < 0.02, "{height}");
        assert!((eye[1] - standing()[1]).abs() < 0.01);
    }

    #[test]
    fn walking_and_sprinting_go_at_their_speeds() {
        for (sprint, speed) in [(false, WALK_SPEED), (true, SPRINT_SPEED)] {
            let mut player = Player::default();
            let intent = Intent { sprint, ..east() };
            let eye = run(&mut player, standing(), intent, 60, flat);
            assert!((eye[0] - 0.5 - speed).abs() < 0.01, "{sprint}: {}", eye[0]);
        }
    }

    #[test]
    fn a_double_tap_of_forward_sprints_until_it_is_let_go() {
        let tap = Intent {
            forward_pressed: true,
            ..east()
        };
        let mut player = Player::default();
        player.step(standing(), tap, false, DT, flat);
        player.step(standing(), Intent::default(), false, DT, flat);
        player.step(standing(), tap, false, DT, flat);
        player.step(standing(), east(), false, DT, flat);
        assert!(player.sprinting && player.view_widening() > 1.0);
        player.step(standing(), Intent::default(), false, DT, flat);
        assert!(!player.sprinting);
    }

    #[test]
    fn crouching_is_low_slow_and_stops_at_edges() {
        // Ground only where x < 2.
        let ledge = |c: [i32; 3]| {
            Some(if c[1] < 10 && c[0] < 2 {
                BlockId::Stone
            } else {
                BlockId::Air
            })
        };
        let crouch = Intent {
            sink: true,
            ..east()
        };
        let mut player = Player::default();
        let eye = run(&mut player, standing(), crouch, 300, ledge);
        assert!(
            (eye[1] - 11.27).abs() < 0.01,
            "low, and not fallen: {eye:?}"
        );
        assert!(eye[0] > 2.0 && eye[0] < 2.3, "at the edge: {eye:?}");
        assert!((player.standing_eye(eye)[1] - standing()[1]).abs() < 0.01);
    }

    #[test]
    fn there_is_no_standing_up_under_a_low_roof() {
        let roof = |c: [i32; 3]| match c[1] {
            11 => Some(BlockId::Stone),
            _ => flat(c),
        };
        // Already lying flat, as after swimming into a gap.
        let mut player = Player {
            stance: Stance::Swimming,
            ..Player::default()
        };
        run(&mut player, [0.5, 10.4, 0.5], Intent::default(), 5, roof);
        assert_eq!(player.stance, Stance::Swimming);
    }

    #[test]
    fn a_fast_swim_goes_where_the_player_looks() {
        let dive = Intent {
            sprint: true,
            look_up: -0.6,
            ..east()
        };
        let mut player = Player::default();
        let eye = run(&mut player, [0.5, 17.0, 0.5], dive, 60, pool(Fluid::Fresh));
        assert_eq!(player.stance, Stance::Swimming);
        assert!((eye[0] - 0.5 - 0.8 * SWIM_FAST).abs() < 0.1, "{eye:?}");
        // The eye also drops as the body lies flat: the feet show how far it dived.
        let fallen = 17.0 - EYE_HEIGHT - player.feet(eye)[1];
        assert!((fallen - 0.6 * SWIM_FAST).abs() < 0.1, "{fallen}");
    }

    #[test]
    fn a_river_carries_the_player_and_there_is_no_sprinting_in_it() {
        let river = pool(Fluid::River(Flow::E));
        let mut player = Player::default();
        let still = Intent::default();
        let from = run(&mut player, [0.5, 15.0, 0.5], still, 60, &river);
        let to = run(&mut player, from, still, 60, &river);
        assert!(
            (to[0] - from[0] - RIVER_SPEED).abs() < 0.1,
            "{}",
            to[0] - from[0]
        );
        let sprint = Intent {
            sprint: true,
            ..east()
        };
        run(&mut player, to, sprint, 2, &river);
        assert!(!player.sprinting);
        assert_eq!(player.stance, Stance::Standing);
    }

    #[test]
    fn a_swimmer_climbs_out_onto_a_bank() {
        // Water one deep over its bed at y = 10, and from x = 2 a bank level with its top.
        let shore = |c: [i32; 3]| match (c[0], c[1]) {
            (..2, 9..11) => Some(BlockId::Water(Fluid::Fresh)),
            (..2, ..9) => Some(BlockId::Stone),
            (_, ..11) => Some(BlockId::Stone),
            _ => Some(BlockId::Air),
        };
        let out = Intent {
            jump: true,
            ..east()
        };
        let mut player = Player::default();
        let eye = run(&mut player, [0.5, 9.0 + EYE_HEIGHT, 0.5], out, 180, shore);
        assert!(eye[0] > 3.0, "{eye:?}");
    }

    #[test]
    fn a_double_tap_flies_in_creative_only() {
        let tap = Intent {
            jump: true,
            jump_pressed: true,
            ..Intent::default()
        };
        for may_fly in [false, true] {
            let mut player = Player::default();
            player.step(standing(), tap, may_fly, DT, flat);
            player.step(standing(), Intent::default(), may_fly, DT, flat);
            player.step(standing(), tap, may_fly, DT, flat);
            assert_eq!(player.flying, may_fly);
        }
    }

    #[test]
    fn taps_far_apart_are_not_a_double_tap() {
        let mut taps = DoubleTap::default();
        assert!(!taps.update(true, DT));
        assert!(!taps.update(true, 1.0));
        assert!(taps.update(true, DT));
    }

    #[test]
    fn a_solid_block_cant_go_where_the_body_is_but_a_plant_can() {
        let (player, eye) = (Player::default(), standing());
        let inside = |cell, block| player.would_be_inside(eye, cell, block);
        assert!(inside([0, 10, 0], BlockId::Stone), "the feet");
        assert!(inside([0, 11, 0], BlockId::Stone), "the head");
        assert!(!inside([0, 9, 0], BlockId::Stone), "stood on");
        assert!(!inside([1, 10, 0], BlockId::Stone));
        assert!(!inside([0, 10, 0], BlockId::TallGrass));
    }
}
