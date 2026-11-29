//! Tree templates: TFC's trees, built by hand and saved as Minecraft structure files
//! (NBT), and how they're turned and flipped when placed.
//!
//! A structure file is gzipped NBT holding a compound like this:
//!
//! ```text
//! size:    [9, 18, 9]                       the bounding box, x y z
//! palette: [ {Name: "tfc:wood/log/oak", Properties: {axis: "y", ...}}, ... ]
//! blocks:  [ {state: 0, pos: [4, 0, 4]}, ... ]   index into the palette, and where
//! ```
//!
//! Air isn't listed, so a tree is a few hundred entries. This module is the only place
//! that knows that layout: everything else sees a [`Template`].

use std::{collections::HashMap, io::Read, sync::OnceLock};

use flate2::read::GzDecoder;
use serde::Deserialize;

use super::table::TEMPLATE_FILES;
use crate::{
    rng::Rng,
    wood::{Axis, Wood, WoodPart},
};

/// Which template, as an index into [`TEMPLATE_FILES`] (and [`templates`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TemplateId(pub u16);

/// One block of a template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TemplateBlock {
    /// Where it is in the template's box, from `(0, 0, 0)`.
    pub pos: [i32; 3],
    pub wood: Wood,
    pub part: WoodPart,
}

/// A tree (or a piece of one), ready to place.
#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    /// The bounding box, x y z.
    pub size: [i32; 3],
    /// Every block that isn't air, in the file's order.
    pub blocks: Vec<TemplateBlock>,
}

// ---- reading NBT ----

/// The parts of a structure file this reads. `fastnbt` fills these in through serde,
/// matching the NBT tags by name and ignoring the rest (`entities`, `DataVersion`).
#[derive(Deserialize)]
struct RawTemplate {
    size: Vec<i32>,
    palette: Vec<RawState>,
    blocks: Vec<RawBlock>,
}

#[derive(Deserialize)]
struct RawState {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Properties", default)]
    properties: HashMap<String, String>,
}

#[derive(Deserialize)]
struct RawBlock {
    state: usize,
    pos: Vec<i32>,
}

/// The tree block for one palette entry: `tfc:wood/<part>/<wood>`, where `part` is
/// `log` (with an `axis`), `wood` (bark all round) or `leaves`.
fn block_from_state(state: &RawState) -> Result<(Wood, WoodPart), String> {
    let path = state
        .name
        .strip_prefix("tfc:wood/")
        .ok_or_else(|| format!("not a tree block: {}", state.name))?;
    let (part, wood) = path
        .split_once('/')
        .ok_or_else(|| format!("not a tree block: {}", state.name))?;
    let wood = Wood::from_name(wood).ok_or_else(|| format!("unknown wood in {}", state.name))?;
    let part = match part {
        "log" => WoodPart::Log(match state.properties.get("axis").map(String::as_str) {
            Some("x") => Axis::X,
            Some("z") => Axis::Z,
            _ => Axis::Y,
        }),
        "wood" => WoodPart::Bark,
        "leaves" => WoodPart::Leaves,
        _ => return Err(format!("unknown tree part in {}", state.name)),
    };
    Ok((wood, part))
}

impl Template {
    /// Reads a template from a structure file as TFC ships it: gzipped NBT.
    pub fn from_nbt(gzipped: &[u8]) -> Result<Template, String> {
        let mut bytes = Vec::new();
        GzDecoder::new(gzipped)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("not gzip: {e}"))?;
        let raw: RawTemplate = fastnbt::from_bytes(&bytes).map_err(|e| format!("bad NBT: {e}"))?;

        let triple = |v: &[i32]| -> Result<[i32; 3], String> {
            v.try_into()
                .map_err(|_| format!("expected 3 numbers, got {}", v.len()))
        };
        let palette = raw
            .palette
            .iter()
            .map(block_from_state)
            .collect::<Result<Vec<_>, _>>()?;
        let blocks = raw
            .blocks
            .iter()
            .map(|b| {
                let &(wood, part) = palette
                    .get(b.state)
                    .ok_or_else(|| format!("palette index {} out of range", b.state))?;
                Ok(TemplateBlock {
                    pos: triple(&b.pos)?,
                    wood,
                    part,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Template {
            size: triple(&raw.size)?,
            blocks,
        })
    }

    /// The block placed on the origin: the middle of the bottom layer, rounding down
    /// (TFC's `transformCenter`, before the transform).
    pub fn centre(&self) -> [i32; 3] {
        [(self.size[0] - 1) / 2, 0, (self.size[2] - 1) / 2]
    }

    /// Every block, moved so the template's [centre](Template::centre) lands on
    /// `origin`, turned and flipped by `transform` around it.
    ///
    /// Returns (world position, wood, part), with logs' axes turned to match.
    pub fn placed(
        &self,
        transform: Transform,
        origin: [i32; 3],
    ) -> impl Iterator<Item = ([i32; 3], Wood, WoodPart)> + '_ {
        let centre = self.centre();
        self.blocks.iter().map(move |b| {
            let [x, y, z] = transform.apply([
                b.pos[0] - centre[0],
                b.pos[1] - centre[1],
                b.pos[2] - centre[2],
            ]);
            let part = match b.part {
                WoodPart::Log(axis) => WoodPart::Log(transform.axis(axis)),
                other => other,
            };
            ([origin[0] + x, origin[1] + y, origin[2] + z], b.wood, part)
        })
    }
}

/// Every tree template, read the first time they're needed and then shared, indexed by
/// [`TemplateId`].
///
/// Panics if one of the embedded files doesn't read: they're fixed at compile time, so
/// that's a bug, not something to recover from.
pub fn templates() -> &'static [Template] {
    static TEMPLATES: OnceLock<Vec<Template>> = OnceLock::new();
    TEMPLATES.get_or_init(|| {
        TEMPLATE_FILES
            .iter()
            .map(|(name, bytes)| {
                Template::from_nbt(bytes).unwrap_or_else(|e| panic!("tree template {name}: {e}"))
            })
            .collect()
    })
}

/// The template with this id.
pub fn template(id: TemplateId) -> &'static Template {
    &templates()[id.0 as usize]
}

// ---- turning and flipping ----

/// A quarter-turn about the y axis (Minecraft's `Rotation`, in its order).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rotation {
    None,
    Clockwise90,
    Clockwise180,
    Counterclockwise90,
}

/// A flip (Minecraft's `Mirror`, in its order).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mirror {
    None,
    /// z becomes -z.
    LeftRight,
    /// x becomes -x.
    FrontBack,
}

/// How a template is turned and flipped when it's placed: flipped first, then turned
/// (TFC's `transformMutable`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Transform {
    pub rotation: Rotation,
    pub mirror: Mirror,
}

impl Transform {
    /// Leaves everything where it is.
    pub const IDENTITY: Transform = Transform {
        rotation: Rotation::None,
        mirror: Mirror::None,
    };

    /// A random rotation, then a random mirror (TFC's `getPlacementSettings` order).
    pub fn random(rng: &mut Rng) -> Transform {
        let rotation = match rng.below(4) {
            0 => Rotation::None,
            1 => Rotation::Clockwise90,
            2 => Rotation::Clockwise180,
            _ => Rotation::Counterclockwise90,
        };
        let mirror = match rng.below(3) {
            0 => Mirror::None,
            1 => Mirror::LeftRight,
            _ => Mirror::FrontBack,
        };
        Transform { rotation, mirror }
    }

    /// Where an offset from the pivot ends up. y never changes.
    pub fn apply(self, [x, y, z]: [i32; 3]) -> [i32; 3] {
        let (x, z) = match self.mirror {
            Mirror::None => (x, z),
            Mirror::LeftRight => (x, -z),
            Mirror::FrontBack => (-x, z),
        };
        match self.rotation {
            Rotation::None => [x, y, z],
            Rotation::Clockwise90 => [-z, y, x],
            Rotation::Clockwise180 => [-x, y, -z],
            Rotation::Counterclockwise90 => [z, y, -x],
        }
    }

    /// Which way a log's grain runs after the transform: a quarter-turn swaps x and z,
    /// and flips don't change an axis.
    pub fn axis(self, axis: Axis) -> Axis {
        match (self.rotation, axis) {
            (Rotation::Clockwise90 | Rotation::Counterclockwise90, Axis::X) => Axis::Z,
            (Rotation::Clockwise90 | Rotation::Counterclockwise90, Axis::Z) => Axis::X,
            _ => axis,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rotations() -> [Rotation; 4] {
        [
            Rotation::None,
            Rotation::Clockwise90,
            Rotation::Clockwise180,
            Rotation::Counterclockwise90,
        ]
    }

    fn mirrors() -> [Mirror; 3] {
        [Mirror::None, Mirror::LeftRight, Mirror::FrontBack]
    }

    fn turn(rotation: Rotation) -> Transform {
        Transform {
            rotation,
            mirror: Mirror::None,
        }
    }

    #[test]
    fn four_quarter_turns_come_back_round() {
        let p = [3, 7, -2];
        let mut q = p;
        for _ in 0..4 {
            q = turn(Rotation::Clockwise90).apply(q);
        }
        assert_eq!(q, p);
    }

    #[test]
    fn clockwise_turns_east_to_south() {
        // East is +x and south is +z, as in Minecraft: clockwise seen from above.
        assert_eq!(turn(Rotation::Clockwise90).apply([1, 0, 0]), [0, 0, 1]);
        assert_eq!(
            turn(Rotation::Counterclockwise90).apply([1, 0, 0]),
            [0, 0, -1]
        );
    }

    #[test]
    fn mirroring_twice_is_nothing() {
        for mirror in mirrors() {
            let t = Transform {
                rotation: Rotation::None,
                mirror,
            };
            assert_eq!(t.apply(t.apply([5, 1, -3])), [5, 1, -3]);
        }
    }

    #[test]
    fn transforms_keep_distances_and_height() {
        for rotation in rotations() {
            for mirror in mirrors() {
                let [x, y, z] = Transform { rotation, mirror }.apply([4, 9, -1]);
                assert_eq!(y, 9);
                assert_eq!(x * x + z * z, 17);
            }
        }
    }

    #[test]
    fn quarter_turns_swap_log_axes() {
        assert_eq!(turn(Rotation::Clockwise90).axis(Axis::X), Axis::Z);
        assert_eq!(turn(Rotation::Clockwise180).axis(Axis::X), Axis::X);
        assert_eq!(turn(Rotation::Counterclockwise90).axis(Axis::Y), Axis::Y);
    }

    #[test]
    fn random_transforms_cover_all_twelve() {
        let mut rng = Rng::new(3);
        let seen: std::collections::HashSet<_> =
            (0..500).map(|_| Transform::random(&mut rng)).collect();
        assert_eq!(seen.len(), 12);
    }

    #[test]
    fn every_template_reads() {
        let all = templates();
        assert_eq!(all.len(), TEMPLATE_FILES.len());
        for (t, (name, _)) in all.iter().zip(TEMPLATE_FILES.iter()) {
            assert!(!t.blocks.is_empty(), "{name} is empty");
            for b in &t.blocks {
                assert!(
                    (0..3).all(|i| (0..t.size[i]).contains(&b.pos[i])),
                    "{name}: {:?} outside {:?}",
                    b.pos,
                    t.size
                );
            }
        }
    }

    #[test]
    fn the_oak_template_matches_the_file() {
        // oak/3: a 9x18x9 box with its trunk up the middle, as the file says.
        let (id, _) = TEMPLATE_FILES
            .iter()
            .enumerate()
            .find(|(_, (n, _))| *n == "oak/3")
            .unwrap();
        let oak = template(TemplateId(id as u16));
        assert_eq!(oak.size, [9, 18, 9]);
        assert_eq!(oak.blocks.len(), 364);
        assert_eq!(
            oak.blocks[0],
            TemplateBlock {
                pos: [4, 0, 4],
                wood: Wood::Oak,
                part: WoodPart::Log(Axis::Y)
            }
        );
        assert_eq!(oak.centre(), [4, 0, 4]);
    }

    #[test]
    fn placing_puts_the_centre_on_the_origin() {
        let (id, _) = TEMPLATE_FILES
            .iter()
            .enumerate()
            .find(|(_, (n, _))| *n == "oak/3")
            .unwrap();
        let oak = template(TemplateId(id as u16));
        let t = Transform {
            rotation: Rotation::Clockwise90,
            mirror: Mirror::LeftRight,
        };
        let first = oak.placed(t, [100, 64, -50]).next().unwrap();
        assert_eq!(first.0, [100, 64, -50], "the trunk's bottom block");
        assert_eq!(oak.placed(t, [0, 0, 0]).count(), 364);
    }

    #[test]
    fn non_tree_blocks_are_refused() {
        let stone = RawState {
            name: "minecraft:stone".into(),
            properties: HashMap::new(),
        };
        assert!(block_from_state(&stone).is_err());
        let log = RawState {
            name: "tfc:wood/log/oak".into(),
            properties: [("axis".into(), "x".into())].into(),
        };
        assert_eq!(
            block_from_state(&log),
            Ok((Wood::Oak, WoodPart::Log(Axis::X)))
        );
    }
}
