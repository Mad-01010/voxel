//! Moving a box through the blocks without passing into any of them.
//!
//! Pure geometry: the world is only a function from a cell to its block, so tests can
//! make one up. Must not depend on input, rendering or `World`.
//!
//! The method is Minecraft's: move along one axis at a time, each time cutting the
//! movement short at the first box in the way. Because the whole path is checked, not
//! just where it ends, nothing is fast enough to pass through a floor.

use worldgen::fluid::Fluid;

use crate::blocks::{BlockId, collision::Aabb, liquid::Liquid};

/// How close counts as touching, in blocks. Positions are `f32`s, which far from the
/// origin are only good to about a thousandth of a block: a body standing on a floor may
/// come out very slightly inside it, and must still be stopped by it.
const SKIN: f32 = 0.01;

/// The highest ledge walked up without jumping, in blocks (Minecraft's step height).
pub const STEP_HEIGHT: f32 = 0.6;

/// What stands for a cell that isn't loaded: a whole block, so nothing falls into land
/// that isn't there yet.
const UNLOADED: Aabb = Aabb {
    min: [0.0; 3],
    max: [1.0; 3],
};

/// How fast a river carries what's in it, blocks a second. A departure: TFC gives its
/// rivers Minecraft's ordinary push, about 1 block a second.
pub const RIVER_SPEED: f32 = 5.0;

/// The way river water in a block carries things, `[x, z]` in blocks a second. `None` if
/// it isn't river water; zero in a river's still patches.
pub fn river_current(block: BlockId) -> Option<[f32; 2]> {
    match block.liquid()?.liquid {
        Liquid::Water(Fluid::River(flow)) => Some(flow.vector().map(|v| v * RIVER_SPEED)),
        _ => None,
    }
}

/// Whether a box is inside any block's collision box (touching doesn't count).
///
/// * `area`: The box, in world blocks.
/// * `block`: The block at a cell, or `None` if it isn't loaded.
/// * `height`: How many cells tall the world is.
pub fn collides(area: Aabb, block: &impl Fn([i32; 3]) -> Option<BlockId>, height: i32) -> bool {
    boxes_in(area, block, height)
        .into_iter()
        .any(|obstacle| overlaps(area, obstacle))
}

/// What happened to a movement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moved {
    /// How far the box actually got, `[x, y, z]`.
    pub by: [f32; 3],
    /// Which axes were cut short by something.
    pub blocked: [bool; 3],
    /// Whether it ended a downward movement on something.
    pub on_ground: bool,
}

/// The collision boxes, in world space, of every cell that a box touches.
///
/// * `area`: The box, in world blocks.
/// * `block`: The block at a cell, or `None` if it isn't loaded.
/// * `height`: How many cells tall the world is: there's nothing above or below it.
fn boxes_in(area: Aabb, block: &impl Fn([i32; 3]) -> Option<BlockId>, height: i32) -> Vec<Aabb> {
    let low = area.min.map(|v| (v - SKIN).floor() as i32);
    let high = area.max.map(|v| (v + SKIN).floor() as i32);
    let mut found = Vec::new();
    for x in low[0]..=high[0] {
        for y in low[1].max(0)..=high[1].min(height - 1) {
            for z in low[2]..=high[2] {
                let cell = [x, y, z];
                let here = |b: Aabb| Aabb {
                    min: std::array::from_fn(|i| b.min[i] + cell[i] as f32),
                    max: std::array::from_fn(|i| b.max[i] + cell[i] as f32),
                };
                match block(cell) {
                    Some(block) => found.extend(block.collision_boxes().iter().copied().map(here)),
                    None => found.push(here(UNLOADED)),
                }
            }
        }
    }
    found
}

/// Whether two boxes overlap by more than the skin: touching doesn't count.
pub fn overlaps(a: Aabb, b: Aabb) -> bool {
    (0..3).all(|i| a.min[i] < b.max[i] - SKIN && a.max[i] > b.min[i] + SKIN)
}

/// Moves a box along one axis as far as the obstacles let it, up to `distance`.
///
/// Only boxes ahead of it stop it: one it's already inside doesn't, so a body caught in
/// a block can still walk out.
///
/// Returns how far it went.
fn sweep(body: &mut Aabb, axis: usize, distance: f32, obstacles: &[Aabb]) -> f32 {
    let mut allowed = distance;
    for o in obstacles {
        let in_line = (0..3)
            .filter(|&i| i != axis)
            .all(|i| body.min[i] < o.max[i] - SKIN && body.max[i] > o.min[i] + SKIN);
        if !in_line {
            continue;
        }
        if distance > 0.0 && o.min[axis] >= body.max[axis] - SKIN {
            allowed = allowed.min(o.min[axis] - body.max[axis]);
        } else if distance < 0.0 && o.max[axis] <= body.min[axis] + SKIN {
            allowed = allowed.max(o.max[axis] - body.min[axis]);
        }
    }
    body.min[axis] += allowed;
    body.max[axis] += allowed;
    allowed
}

/// Sweeps along y, then x, then z (the floor first, so walking along it isn't caught on
/// its edges).
fn sweep_all(mut body: Aabb, by: [f32; 3], obstacles: &[Aabb]) -> (Aabb, [f32; 3]) {
    let mut moved = [0.0; 3];
    for axis in [1, 0, 2] {
        moved[axis] = sweep(&mut body, axis, by[axis], obstacles);
    }
    (body, moved)
}

/// Moves a body through the world.
///
/// If it's on the ground and something low is in the way (up to [`STEP_HEIGHT`]), it
/// steps up onto it.
///
/// * `body`: The box, in world blocks.
/// * `by`: How far it wants to go, `[x, y, z]`.
/// * `was_on_ground`: Whether it was standing on something: only then does it step up.
/// * `block`: The block at a cell, or `None` if it isn't loaded.
/// * `height`: How many cells tall the world is.
///
/// Returns what happened; the caller moves its body by [`Moved::by`].
pub fn move_body(
    body: Aabb,
    by: [f32; 3],
    was_on_ground: bool,
    block: &impl Fn([i32; 3]) -> Option<BlockId>,
    height: i32,
) -> Moved {
    // Everything that could be in the way: all the cells the movement passes through.
    let mut area = body;
    for i in 0..3 {
        area.min[i] += by[i].min(0.0);
        area.max[i] += by[i].max(0.0);
    }
    area.max[1] += STEP_HEIGHT;
    area.min[1] -= STEP_HEIGHT;
    let obstacles = boxes_in(area, block, height);

    let (_, mut moved) = sweep_all(body, by, &obstacles);
    let mut blocked: [bool; 3] = std::array::from_fn(|i| moved[i] != by[i]);
    let mut on_ground = blocked[1] && by[1] < 0.0;

    if (blocked[0] || blocked[2]) && (was_on_ground || on_ground) {
        // Try again from higher up: up, across, and back down onto whatever's there.
        let mut raised = body;
        let up = sweep(&mut raised, 1, STEP_HEIGHT, &obstacles);
        let x = sweep(&mut raised, 0, by[0], &obstacles);
        let z = sweep(&mut raised, 2, by[2], &obstacles);
        let down = sweep(&mut raised, 1, -up + by[1].min(0.0), &obstacles);
        if x * x + z * z > moved[0] * moved[0] + moved[2] * moved[2] {
            moved = [x, up + down, z];
            blocked = [x != by[0], true, z != by[2]];
            on_ground = true;
        }
    }

    Moved {
        by: moved,
        blocked,
        on_ground,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEIGHT: i32 = 100;

    /// A stone floor filling y = 0..10, and whatever `extra` adds on top of it.
    fn world(extra: impl Fn([i32; 3]) -> Option<BlockId>) -> impl Fn([i32; 3]) -> Option<BlockId> {
        move |cell| {
            Some(match extra(cell) {
                Some(block) => block,
                None if cell[1] < 10 => BlockId::Stone,
                None => BlockId::Air,
            })
        }
    }

    fn flat() -> impl Fn([i32; 3]) -> Option<BlockId> {
        world(|_| None)
    }

    /// A body 0.6 wide and 1.8 tall with its feet at `[x, y, z]`.
    fn body([x, y, z]: [f32; 3]) -> Aabb {
        Aabb {
            min: [x - 0.3, y, z - 0.3],
            max: [x + 0.3, y + 1.8, z + 0.3],
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_fall_stops_on_the_floor_however_fast() {
        for speed in [-0.5, -3.0, -80.0] {
            let moved = move_body(
                body([0.5, 10.2, 0.5]),
                [0.0, speed, 0.0],
                false,
                &flat(),
                HEIGHT,
            );
            assert!(close(moved.by[1], -0.2), "{speed}: {moved:?}");
            assert!(moved.on_ground);
        }
    }

    #[test]
    fn a_wall_stops_one_axis_and_the_other_slides_along_it() {
        let wall = world(|[x, y, _]| (x == 2 && (10..13).contains(&y)).then_some(BlockId::Stone));
        let moved = move_body(body([1.5, 10.0, 0.5]), [1.0, 0.0, 1.0], true, &wall, HEIGHT);
        assert!(close(moved.by[0], 0.2), "up to the wall: {moved:?}");
        assert!(close(moved.by[2], 1.0));
        assert_eq!(moved.blocked, [true, false, false]);
    }

    #[test]
    fn a_low_ledge_is_stepped_up_but_a_whole_block_isnt() {
        // Five layers of snow are half a block high to walk on.
        let snow = world(|[x, y, _]| (x == 1 && y == 10).then_some(BlockId::SnowLayers(5)));
        let moved = move_body(body([0.5, 10.0, 0.5]), [0.5, 0.0, 0.0], true, &snow, HEIGHT);
        assert!(close(moved.by[0], 0.5), "{moved:?}");
        assert!(close(moved.by[1], 0.5));

        let block = world(|[x, y, _]| (x == 1 && y == 10).then_some(BlockId::Stone));
        let moved = move_body(
            body([0.5, 10.0, 0.5]),
            [0.5, 0.0, 0.0],
            true,
            &block,
            HEIGHT,
        );
        assert!(close(moved.by[0], 0.2), "{moved:?}");
        assert!(close(moved.by[1], 0.0));
    }

    #[test]
    fn nothing_is_stepped_up_in_mid_air() {
        let snow = world(|[x, y, _]| (x == 1 && y == 12).then_some(BlockId::SnowLayers(5)));
        let moved = move_body(
            body([0.5, 12.0, 0.5]),
            [0.5, 0.0, 0.0],
            false,
            &snow,
            HEIGHT,
        );
        assert!(close(moved.by[1], 0.0), "{moved:?}");
        assert!(moved.blocked[0]);
    }

    #[test]
    fn a_ceiling_stops_a_jump() {
        let roof = world(|[_, y, _]| (y == 12).then_some(BlockId::Stone));
        let moved = move_body(body([0.5, 10.0, 0.5]), [0.0, 1.0, 0.0], true, &roof, HEIGHT);
        assert!(close(moved.by[1], 0.2), "{moved:?}");
        assert!(!moved.on_ground);
    }

    #[test]
    fn a_floor_a_hair_above_the_feet_still_holds() {
        // Far from the origin, rounding leaves feet slightly inside the floor.
        let moved = move_body(
            body([0.5, 9.999, 0.5]),
            [0.0, -0.1, 0.0],
            true,
            &flat(),
            HEIGHT,
        );
        assert!(moved.on_ground);
        assert!(moved.by[1] >= 0.0 && moved.by[1] < SKIN, "{moved:?}");
    }

    #[test]
    fn a_body_caught_in_a_block_can_walk_out() {
        let block = world(|cell| (cell == [0, 10, 0]).then_some(BlockId::Stone));
        let moved = move_body(
            body([0.5, 10.0, 0.5]),
            [1.0, 0.0, 0.0],
            true,
            &block,
            HEIGHT,
        );
        assert!(close(moved.by[0], 1.0), "{moved:?}");
    }

    #[test]
    fn unloaded_space_is_solid_and_above_the_world_is_open() {
        let nothing = |_: [i32; 3]| None;
        let moved = move_body(
            body([0.5, 50.0, 0.5]),
            [0.0, -5.0, 0.0],
            false,
            &nothing,
            HEIGHT,
        );
        assert!(moved.on_ground);
        let moved = move_body(
            body([0.5, 101.0, 0.5]),
            [3.0, 3.0, 0.0],
            false,
            &nothing,
            HEIGHT,
        );
        assert_eq!(moved.by, [3.0, 3.0, 0.0]);
    }
}
