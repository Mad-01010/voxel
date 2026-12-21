//! The six directions a block's face can point (Minecraft's `Direction`), and sets of
//! them: what a block state needs to say which way a block faces, or which of its
//! neighbours it clings to or joins.
//!
//! Must not depend on anything else in the crate: it's plain geometry.

use serde::{Deserialize, Serialize};

/// One of the six directions, in Minecraft's `Direction` order (which TFC's code walks
/// in, and so draws random numbers in).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Direction {
    /// Towards -y.
    Down,
    /// Towards +y.
    Up,
    /// Towards -z.
    North,
    /// Towards +z.
    South,
    /// Towards -x.
    West,
    /// Towards +x.
    East,
}

impl Direction {
    /// Every direction, in Minecraft's order. The index is `direction as usize`.
    pub const ALL: [Direction; 6] = [
        Direction::Down,
        Direction::Up,
        Direction::North,
        Direction::South,
        Direction::West,
        Direction::East,
    ];

    /// The four flat directions, in Minecraft's `Direction.Plane.HORIZONTAL` order
    /// (north, then clockwise seen from above).
    pub const HORIZONTAL: [Direction; 4] = [
        Direction::North,
        Direction::East,
        Direction::South,
        Direction::West,
    ];

    /// One step in this direction, as `[x, y, z]`.
    pub fn offset(self) -> [i32; 3] {
        match self {
            Direction::Down => [0, -1, 0],
            Direction::Up => [0, 1, 0],
            Direction::North => [0, 0, -1],
            Direction::South => [0, 0, 1],
            Direction::West => [-1, 0, 0],
            Direction::East => [1, 0, 0],
        }
    }

    /// The position one step from `pos` in this direction.
    ///
    /// * `pos`: Where to step from, `[x, y, z]`.
    pub fn step(self, [x, y, z]: [i32; 3]) -> [i32; 3] {
        let [dx, dy, dz] = self.offset();
        [x + dx, y + dy, z + dz]
    }

    /// The direction pointing the other way.
    pub fn opposite(self) -> Direction {
        match self {
            Direction::Down => Direction::Up,
            Direction::Up => Direction::Down,
            Direction::North => Direction::South,
            Direction::South => Direction::North,
            Direction::West => Direction::East,
            Direction::East => Direction::West,
        }
    }

    /// The horizontal direction a quarter-turn clockwise from this one, seen from above
    /// (Minecraft's `getClockWise`): north to east to south to west.
    ///
    /// # Panics
    ///
    /// Panics for up and down, as Minecraft throws.
    pub fn clockwise(self) -> Direction {
        match self {
            Direction::North => Direction::East,
            Direction::East => Direction::South,
            Direction::South => Direction::West,
            Direction::West => Direction::North,
            Direction::Up | Direction::Down => panic!("no clockwise turn from {self:?}"),
        }
    }

    /// The horizontal direction a quarter-turn anticlockwise from this one, seen from
    /// above (Minecraft's `getCounterClockWise`).
    ///
    /// # Panics
    ///
    /// Panics for up and down.
    pub fn counter_clockwise(self) -> Direction {
        self.clockwise().opposite()
    }
}

/// A set of directions, one bit each (bit `direction as usize`): Minecraft's six
/// boolean direction properties (TFC's `PipeBlock` and `CreepingPlantBlock` states).
/// One byte, so a block that carries one stays small.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct Directions(u8);

impl Directions {
    /// No directions.
    pub const NONE: Directions = Directions(0);

    /// The set with just `direction` in it.
    ///
    /// * `direction`: The direction.
    pub const fn only(direction: Direction) -> Directions {
        Directions(1 << direction as u8)
    }

    /// The set from its bits, bit `direction as usize` for each direction, or `None` if a
    /// bit past the sixth is set.
    ///
    /// * `bits`: The bits.
    pub fn from_bits(bits: u8) -> Option<Directions> {
        (bits < 64).then_some(Directions(bits))
    }

    /// Its bits, bit `direction as usize` for each direction in it: 0 to 63.
    pub fn bits(self) -> u8 {
        self.0
    }

    /// Every set, the empty one first, in order of their bits.
    pub fn all() -> impl Iterator<Item = Directions> {
        (0..64).map(Directions)
    }

    /// This set with `direction` added, or taken out.
    ///
    /// * `direction`: The direction.
    /// * `on`: Whether it's in the set.
    pub fn with(self, direction: Direction, on: bool) -> Directions {
        let bit = 1 << direction as u8;
        Directions(if on { self.0 | bit } else { self.0 & !bit })
    }

    /// Whether `direction` is in the set.
    ///
    /// * `direction`: The direction.
    pub fn contains(self, direction: Direction) -> bool {
        self.0 & (1 << direction as u8) != 0
    }

    /// Whether the set is empty.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The directions in the set, in Minecraft's order.
    pub fn iter(self) -> impl Iterator<Item = Direction> {
        Direction::ALL
            .into_iter()
            .filter(move |&d| self.contains(d))
    }
}

impl std::ops::BitOr for Directions {
    type Output = Directions;

    /// Every direction in either set.
    fn bitor(self, other: Directions) -> Directions {
        Directions(self.0 | other.0)
    }
}

impl FromIterator<Direction> for Directions {
    /// The set of the directions given.
    fn from_iter<I: IntoIterator<Item = Direction>>(directions: I) -> Self {
        directions
            .into_iter()
            .fold(Directions::NONE, |set, d| set.with(d, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarter_turns_go_round_the_compass() {
        assert_eq!(Direction::North.clockwise(), Direction::East);
        assert_eq!(Direction::West.clockwise(), Direction::North);
        assert_eq!(Direction::North.counter_clockwise(), Direction::West);
        for d in Direction::HORIZONTAL {
            assert_eq!(d.clockwise().counter_clockwise(), d);
            assert_eq!(d.clockwise().clockwise(), d.opposite());
        }
    }

    #[test]
    fn opposites_point_back() {
        for d in Direction::ALL {
            assert_ne!(d, d.opposite());
            assert_eq!(d.opposite().opposite(), d);
            let [x, y, z] = d.offset();
            assert_eq!(d.opposite().offset(), [-x, -y, -z]);
        }
    }

    #[test]
    fn the_flat_directions_have_no_height() {
        for d in Direction::HORIZONTAL {
            assert_eq!(d.offset()[1], 0);
        }
        assert_eq!(Direction::North.step([1, 2, 3]), [1, 2, 2]);
    }

    #[test]
    fn a_set_holds_what_was_put_in() {
        let set: Directions = [Direction::Up, Direction::West].into_iter().collect();
        assert!(set.contains(Direction::Up) && set.contains(Direction::West));
        assert!(!set.contains(Direction::Down));
        assert_eq!(
            set.iter().collect::<Vec<_>>(),
            [Direction::Up, Direction::West]
        );
        assert_eq!(
            set.with(Direction::Up, false),
            Directions::only(Direction::West)
        );
        assert_eq!(
            set | Directions::only(Direction::Down),
            set.with(Direction::Down, true)
        );
        assert!(Directions::NONE.is_empty());
    }

    #[test]
    fn every_set_has_its_own_bits() {
        assert_eq!(Directions::all().count(), 64);
        for set in Directions::all() {
            assert_eq!(Directions::from_bits(set.bits()), Some(set));
        }
        assert_eq!(Directions::from_bits(64), None);
        assert_eq!(Directions::only(Direction::East).bits(), 1 << 5);
    }
}
