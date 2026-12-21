//! Breaking a block takes time: hold the button on it and it cracks more and more until it
//! gives way, as in Minecraft. This is the bookkeeping for that, and nothing else: it's told
//! each step what's aimed at, how long that takes and whether the button is down, and says
//! when the block has gone and how cracked it is. It knows nothing about the world, the
//! tool or rendering (so it must not depend on them).

use crate::blocks::BlockId;
use crate::world::snapshot::{CRACK_STAGES, Crack};

/// How long after a block breaks before the next one can start to, in seconds (Minecraft's
/// five ticks), so holding the button down over a row of quick blocks doesn't strip it all
/// in a blink. A fresh click skips the wait.
pub const BREAK_DELAY: f32 = 0.25;

/// What the player is aiming at this step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
    /// The block's cell.
    pub cell: [i32; 3],
    /// The block in it. If this changes under the player's feet (something else is placed
    /// there, say) the cracks start again.
    pub block: BlockId,
    /// How long it takes to break with the tool in hand, or `None` if it can't be.
    pub seconds: Option<f32>,
}

/// What happened in a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing is being broken.
    Idle,
    /// The block is cracking, but holds.
    Digging,
    /// The block has taken all it can: the caller should remove it.
    Broken,
}

/// The progress of breaking one block.
#[derive(Clone, Copy, Debug, Default)]
pub struct Breaking {
    /// The block being dug, as aimed at when it began.
    current: Option<([i32; 3], BlockId)>,
    /// Seconds spent on it.
    elapsed: f32,
    /// How much of its time that is, 0 to 1.
    fraction: f32,
    /// Seconds left before a new block can be started on.
    cooldown: f32,
}

impl Breaking {
    /// Forgets the block being dug: its cracks heal.
    fn reset(&mut self) {
        self.current = None;
        self.elapsed = 0.0;
        self.fraction = 0.0;
    }

    /// Advances by one step.
    ///
    /// Aiming somewhere else, letting go, or the block changing starts over. Blocks that
    /// take no time break on the first step the delay allows, which is the same one as
    /// the click.
    ///
    /// * `dt`: The length of the step, in seconds.
    /// * `held`: Whether the break button is down.
    /// * `pressed`: Whether it went down this step: a fresh click doesn't wait for the
    ///   delay.
    /// * `aim`: What's aimed at, if anything is in reach.
    ///
    /// Returns what happened.
    pub fn update(&mut self, dt: f32, held: bool, pressed: bool, aim: Option<Aim>) -> Outcome {
        if pressed {
            self.cooldown = 0.0;
        }
        let waiting = self.cooldown > 0.0;
        self.cooldown = (self.cooldown - dt).max(0.0);

        let Some((aim, seconds)) = aim
            .filter(|_| held)
            .and_then(|aim| Some((aim, aim.seconds?)))
        else {
            self.reset();
            return Outcome::Idle;
        };
        if self.current != Some((aim.cell, aim.block)) {
            self.reset();
            self.current = Some((aim.cell, aim.block));
        }
        if waiting {
            return Outcome::Digging;
        }

        self.elapsed += dt;
        if self.elapsed >= seconds {
            self.reset();
            self.cooldown = BREAK_DELAY;
            return Outcome::Broken;
        }
        self.fraction = self.elapsed / seconds;
        Outcome::Digging
    }

    /// The cracks to draw, if a block is cracked at all.
    ///
    /// Returns the block and the picture for how far it's got: the first tenth of the time
    /// is stage 0, and so on up to the last tenth's stage 9.
    pub fn crack(&self) -> Option<Crack> {
        let (cell, _) = self.current?;
        if self.elapsed <= 0.0 {
            return None;
        }
        let stage = (self.fraction * CRACK_STAGES as f32) as u8;
        Some(Crack {
            cell,
            stage: stage.min(CRACK_STAGES - 1),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: f32 = 1.0 / 60.0;

    fn aim(seconds: Option<f32>) -> Option<Aim> {
        Some(Aim {
            cell: [1, 2, 3],
            block: BlockId::Stone,
            seconds,
        })
    }

    /// Holds the button for `seconds` on `aim`, as the first click then held, and says how
    /// many steps it took to break, if it did.
    fn steps_to_break(seconds: f32, limit: u32) -> Option<u32> {
        let mut breaking = Breaking::default();
        for step in 0..limit {
            let outcome = breaking.update(STEP, true, step == 0, aim(Some(seconds)));
            if outcome == Outcome::Broken {
                return Some(step + 1);
            }
        }
        None
    }

    #[test]
    fn a_block_breaks_after_its_time_held() {
        let steps = steps_to_break(1.0, 200).unwrap();
        assert!((59..=61).contains(&steps), "{steps}");
    }

    #[test]
    fn a_block_that_takes_no_time_breaks_on_the_click() {
        assert_eq!(steps_to_break(0.0, 5), Some(1));
    }

    #[test]
    fn letting_go_heals_the_cracks() {
        let mut breaking = Breaking::default();
        for _ in 0..30 {
            breaking.update(STEP, true, false, aim(Some(1.0)));
        }
        assert!(breaking.crack().is_some());
        breaking.update(STEP, false, false, aim(Some(1.0)));
        assert_eq!(breaking.crack(), None);
        // And it starts from nothing again.
        for _ in 0..30 {
            assert_ne!(
                breaking.update(STEP, true, false, aim(Some(1.0))),
                Outcome::Broken
            );
        }
    }

    #[test]
    fn looking_at_another_block_starts_over() {
        let mut breaking = Breaking::default();
        for _ in 0..50 {
            breaking.update(STEP, true, false, aim(Some(1.0)));
        }
        let other = Some(Aim {
            cell: [9, 9, 9],
            block: BlockId::Stone,
            seconds: Some(1.0),
        });
        assert_eq!(breaking.update(STEP, true, false, other), Outcome::Digging);
        assert_eq!(breaking.crack().unwrap().cell, [9, 9, 9]);
        assert_eq!(breaking.crack().unwrap().stage, 0);
    }

    #[test]
    fn the_block_changing_under_the_cracks_starts_over() {
        let mut breaking = Breaking::default();
        for _ in 0..50 {
            breaking.update(STEP, true, false, aim(Some(1.0)));
        }
        let changed = Some(Aim {
            block: BlockId::Sand,
            ..aim(Some(1.0)).unwrap()
        });
        assert_eq!(
            breaking.update(STEP, true, false, changed),
            Outcome::Digging
        );
        assert_eq!(breaking.crack().unwrap().stage, 0);
    }

    #[test]
    fn unbreakable_blocks_never_crack() {
        let mut breaking = Breaking::default();
        for _ in 0..600 {
            assert_eq!(breaking.update(STEP, true, false, aim(None)), Outcome::Idle);
        }
        assert_eq!(breaking.crack(), None);
    }

    #[test]
    fn the_cracks_go_through_every_stage_in_order() {
        let mut breaking = Breaking::default();
        let mut stages = Vec::new();
        while breaking.update(STEP, true, false, aim(Some(2.0))) == Outcome::Digging {
            let stage = breaking.crack().unwrap().stage;
            if stages.last() != Some(&stage) {
                stages.push(stage);
            }
        }
        assert_eq!(stages, (0..CRACK_STAGES).collect::<Vec<_>>());
    }

    #[test]
    fn holding_on_after_a_break_waits_before_the_next_block() {
        let mut breaking = Breaking::default();
        assert_eq!(
            breaking.update(STEP, true, true, aim(Some(0.0))),
            Outcome::Broken
        );
        // Still held, next block, also instant: it waits out the delay.
        let mut waited = 0;
        while breaking.update(STEP, true, false, aim(Some(0.0))) != Outcome::Broken {
            waited += 1;
            assert!(waited < 100);
        }
        let seconds = waited as f32 * STEP;
        assert!((seconds - BREAK_DELAY).abs() < 2.0 * STEP, "{seconds}");
    }

    #[test]
    fn a_fresh_click_skips_the_delay() {
        let mut breaking = Breaking::default();
        breaking.update(STEP, true, true, aim(Some(0.0)));
        breaking.update(STEP, false, false, None);
        assert_eq!(
            breaking.update(STEP, true, true, aim(Some(0.0))),
            Outcome::Broken
        );
    }

    #[test]
    fn a_longer_time_cracks_more_slowly() {
        let stage_after = |seconds: f32| {
            let mut breaking = Breaking::default();
            for _ in 0..30 {
                breaking.update(STEP, true, false, aim(Some(seconds)));
            }
            breaking.crack().unwrap().stage
        };
        assert!(stage_after(1.0) > stage_after(4.0));
    }
}
