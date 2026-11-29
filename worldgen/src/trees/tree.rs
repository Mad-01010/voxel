//! Placing one tree (TFC's `RandomTreeFeature`, `OverlayTreeFeature`,
//! `StackedTreeFeature` and `TreeHelpers`).
//!
//! Each tree:
//! 1. picks a random turn and flip for itself;
//! 2. checks the ground under its trunk, and that there's room above it;
//! 3. may grow a plain trunk of logs first, so the same template comes out taller or
//!    shorter;
//! 4. places its template(s) on top, only where nothing solid is in the way (air or
//!    another tree's leaves).
//!
//! The checks read the chunk the tree grows from, and only that chunk (see
//! [`crate::features`]): a tree whose trunk footprint would cross into the next chunk
//! is skipped. The blocks it places can land anywhere in the 3x3 chunks around it.

use super::template::{Template, TemplateId, Transform, template};
use crate::{
    features::{Condition, Placement, Placements, Step},
    fill::{MIN_Y, TerrainBlock, TerrainChunk, WORLD_HEIGHT},
    rng::Rng,
    wood::{Axis, Wood, WoodPart},
};

/// What a tree's trunk must stand on (TFC's `TreePlacementConfig.GroundType`).
///
/// TFC's water kinds let trees grow with their roots in shallow fresh water, or under
/// it. There's no fresh water yet (all water is treated as salt), so for now those grow
/// on dry land only, like `Normal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ground {
    /// Soil.
    Normal,
    /// Soil or sand (palms).
    Sand,
    /// Soil; TFC also allows the bottom of shallow fresh water.
    ShallowWater,
    /// Soil; TFC also allows the bottom of deeper fresh water.
    Submerged,
}

/// Where a tree fits (TFC's `TreePlacementConfig`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreePlacement {
    /// The trunk's footprint is `width` x `width` blocks.
    pub width: i32,
    /// How much clear air there must be above the footprint, counting the bottom block.
    pub height: i32,
    pub ground: Ground,
}

/// A plain trunk of logs grown under the template (TFC's `TrunkConfig`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trunk {
    pub wood: Wood,
    pub min_height: i32,
    pub max_height: i32,
    /// 2x2 instead of 1x1.
    pub wide: bool,
}

/// One layer of a stacked tree: `min_count..=max_count` templates from the list, each
/// on top of the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub templates: &'static [TemplateId],
    pub min_count: i32,
    pub max_count: i32,
}

/// A kind of tree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tree {
    /// One template, picked at random from the list (`tfc:random_tree`).
    Random {
        templates: &'static [TemplateId],
        trunk: Option<Trunk>,
        placement: TreePlacement,
    },
    /// A base template, then an overlay where each block is kept with chance
    /// `integrity` (`tfc:overlay_tree`), so every tree's crown is a bit different.
    Overlay {
        base: TemplateId,
        overlay: TemplateId,
        trunk: Option<Trunk>,
        integrity: f32,
        placement: TreePlacement,
    },
    /// A tall trunk, then layers of templates stacked up it (`tfc:stacked_tree`):
    /// sequoias, big firs and spruces.
    Stacked {
        layers: &'static [Layer],
        trunk: Trunk,
        placement: TreePlacement,
    },
}

/// A uniformly random number in `min..=max`.
fn between(rng: &mut Rng, min: i32, max: i32) -> i32 {
    min + rng.below((max - min + 1) as u32) as i32
}

/// The chunk a tree grows from, as the tree's checks see it.
pub struct Site<'a> {
    pub chunk: &'a TerrainChunk,
    pub chunk_x: i32,
    pub chunk_z: i32,
}

impl Site<'_> {
    /// The block at a world position, or `None` outside this chunk (or the world).
    pub fn block(&self, [x, y, z]: [i32; 3]) -> Option<TerrainBlock> {
        let (lx, lz, ly) = (x - 16 * self.chunk_x, z - 16 * self.chunk_z, y - MIN_Y);
        let inside = (0..16).contains(&lx)
            && (0..16).contains(&lz)
            && (0..WORLD_HEIGHT as i32).contains(&ly);
        inside.then(|| self.chunk.get(lx as usize, ly as usize, lz as usize))
    }
}

/// Whether a tree can grow on this block (TFC's `tree_grows_on` tag: soils).
pub fn grows_on(block: TerrainBlock) -> bool {
    matches!(
        block,
        TerrainBlock::Grass | TerrainBlock::Dirt | TerrainBlock::Mud
    )
}

/// Whether this block is sand, of any colour.
fn is_sand(block: TerrainBlock) -> bool {
    use TerrainBlock as T;
    matches!(
        block,
        T::Sand
            | T::YellowSand
            | T::RedSand
            | T::BrownSand
            | T::WhiteSand
            | T::PinkSand
            | T::BlackSand
            | T::GreenSand
    )
}

impl TreePlacement {
    /// The trunk's footprint, as offsets from the origin before the transform: from
    /// `(1 - width) / 2` to `width / 2` on each axis (so 0 for width 1, 0..=1 for 2).
    fn footprint(self, transform: Transform) -> impl Iterator<Item = [i32; 3]> {
        let range = (1 - self.width) / 2..=self.width / 2;
        range
            .clone()
            .flat_map(move |x| range.clone().map(move |z| transform.apply([x, 0, z])))
    }

    /// TFC's `isValidGround`: every footprint block is air, standing on something the
    /// tree grows on.
    fn valid_ground(self, site: &Site, origin: [i32; 3], transform: Transform) -> bool {
        self.footprint(transform).all(|[dx, _, dz]| {
            let at = [origin[0] + dx, origin[1], origin[2] + dz];
            let below = [at[0], at[1] - 1, at[2]];
            match (site.block(at), site.block(below)) {
                (Some(TerrainBlock::Air), Some(ground)) => {
                    grows_on(ground) || (self.ground == Ground::Sand && is_sand(ground))
                }
                _ => false,
            }
        })
    }

    /// TFC's `isValidTrunk`: air above the footprint, from 1 up to `height - 1`.
    fn valid_trunk(self, site: &Site, origin: [i32; 3], transform: Transform) -> bool {
        self.footprint(transform).all(|[dx, _, dz]| {
            (1..self.height).all(|dy| {
                site.block([origin[0] + dx, origin[1] + dy, origin[2] + dz])
                    == Some(TerrainBlock::Air)
            })
        })
    }
}

/// Places a trunk of logs, from `origin` up (TFC's `placeTrunk`). They're placed whatever
/// is there, as in TFC. Returns how tall it is.
fn place_trunk(
    rng: &mut Rng,
    trunk: Trunk,
    origin: [i32; 3],
    transform: Transform,
    out: &mut Placements,
) -> i32 {
    let height = between(rng, trunk.min_height, trunk.max_height);
    let footprint: &[[i32; 3]] = if trunk.wide {
        &[[0, 0, 0], [0, 0, 1], [1, 0, 0], [1, 0, 1]]
    } else {
        &[[0, 0, 0]]
    };
    for y in 0..height {
        for &offset in footprint {
            let [dx, _, dz] = transform.apply(offset);
            out.push(
                Step::LargeFeatures,
                Placement {
                    pos: [origin[0] + dx, origin[1] + y, origin[2] + dz],
                    block: TerrainBlock::Wood(trunk.wood, WoodPart::Log(Axis::Y)),
                    condition: Condition::Always,
                },
            );
        }
    }
    height
}

/// Places a template with its centre on `origin` (TFC's `placeTemplate`): each block
/// only where the block there is replaceable (air, or leaves), and if `keep` says so.
fn place_template(
    template: &Template,
    transform: Transform,
    origin: [i32; 3],
    out: &mut Placements,
    mut keep: impl FnMut() -> bool,
) {
    for (pos, wood, part) in template.placed(transform, origin) {
        if keep() {
            out.push(
                Step::LargeFeatures,
                Placement {
                    pos,
                    block: TerrainBlock::Wood(wood, part),
                    condition: Condition::Replaceable,
                },
            );
        }
    }
}

impl Tree {
    /// Tries to grow this tree with its trunk's bottom block at `origin`, the air block
    /// just above the ground. Adds its blocks to `out` and returns `true`, or returns
    /// `false` and adds nothing if it doesn't fit.
    ///
    /// * `rng`: The chunk's random numbers.
    /// * `site`: The chunk the tree grows from: the checks read only this chunk.
    pub fn place(
        &self,
        rng: &mut Rng,
        site: &Site,
        origin: [i32; 3],
        out: &mut Placements,
    ) -> bool {
        // Turned and flipped first, as TFC makes its placement settings before anything else.
        let transform = Transform::random(rng);
        match *self {
            Tree::Random {
                templates,
                trunk,
                placement,
            } => {
                let chosen = template(templates[rng.below(templates.len() as u32) as usize]);
                if !(placement.valid_ground(site, origin, transform)
                    && placement.valid_trunk(site, origin, transform))
                {
                    return false;
                }
                let height =
                    trunk.map_or(0, |trunk| place_trunk(rng, trunk, origin, transform, out));
                place_template(
                    chosen,
                    transform,
                    [origin[0], origin[1] + height, origin[2]],
                    out,
                    || true,
                );
            }
            Tree::Overlay {
                base,
                overlay,
                trunk,
                integrity,
                placement,
            } => {
                if !(placement.valid_ground(site, origin, transform)
                    && placement.valid_trunk(site, origin, transform))
                {
                    return false;
                }
                let height =
                    trunk.map_or(0, |trunk| place_trunk(rng, trunk, origin, transform, out));
                let top = [origin[0], origin[1] + height, origin[2]];
                place_template(template(base), transform, top, out, || true);
                place_template(template(overlay), transform, top, out, || {
                    rng.next_f64() as f32 <= integrity
                });
            }
            Tree::Stacked {
                layers,
                trunk,
                placement,
            } => {
                // Only the ground is checked, as in TFC: the layers check nothing.
                if !placement.valid_ground(site, origin, transform) {
                    return false;
                }
                let mut at = origin;
                at[1] += place_trunk(rng, trunk, origin, transform, out);
                for layer in layers {
                    for _ in 0..between(rng, layer.min_count, layer.max_count) {
                        let piece = template(
                            layer.templates[rng.below(layer.templates.len() as u32) as usize],
                        );
                        place_template(piece, transform, at, out, || true);
                        at[1] += piece.size[1];
                    }
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trees::table::TEMPLATE_FILES;

    /// Grass at y = 63 everywhere, air above.
    fn meadow() -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::Grass);
                chunk.set_height(x, z, 63);
            }
        }
        chunk
    }

    fn id(name: &str) -> TemplateId {
        TemplateId(TEMPLATE_FILES.iter().position(|(n, _)| *n == name).unwrap() as u16)
    }

    fn oak() -> Tree {
        Tree::Random {
            templates: Box::leak(Box::new([id("oak/3")])),
            trunk: None,
            placement: TreePlacement {
                width: 1,
                height: 5,
                ground: Ground::Normal,
            },
        }
    }

    #[test]
    fn a_tree_on_grass_places_its_whole_template() {
        let chunk = meadow();
        let site = Site {
            chunk: &chunk,
            chunk_x: 0,
            chunk_z: 0,
        };
        let mut out = Placements::new(0, 0);
        assert!(oak().place(&mut Rng::new(1), &site, [8, 64, 8], &mut out));
        let placed = out.step(Step::LargeFeatures);
        assert_eq!(placed.len(), 364);
        assert!(placed.iter().any(|p| p.pos == [8, 64, 8]
            && p.block == TerrainBlock::Wood(Wood::Oak, WoodPart::Log(Axis::Y))));
        assert!(placed.iter().all(|p| p.condition == Condition::Replaceable));
    }

    #[test]
    fn no_tree_on_stone_or_in_the_air() {
        let mut chunk = meadow();
        chunk.set(8, (63 - MIN_Y) as usize, 8, TerrainBlock::Stone);
        let site = Site {
            chunk: &chunk,
            chunk_x: 0,
            chunk_z: 0,
        };
        let mut out = Placements::new(0, 0);
        assert!(
            !oak().place(&mut Rng::new(1), &site, [8, 64, 8], &mut out),
            "on stone"
        );
        assert!(
            !oak().place(&mut Rng::new(1), &site, [5, 70, 5], &mut out),
            "floating"
        );
        assert!(out.is_empty());
    }

    #[test]
    fn no_tree_without_room_above() {
        let mut chunk = meadow();
        chunk.set(8, (67 - MIN_Y) as usize, 8, TerrainBlock::Stone); // 4 above the trunk base
        let site = Site {
            chunk: &chunk,
            chunk_x: 0,
            chunk_z: 0,
        };
        assert!(!oak().place(
            &mut Rng::new(1),
            &site,
            [8, 64, 8],
            &mut Placements::new(0, 0)
        ));
    }

    #[test]
    fn a_wide_footprint_across_the_chunk_edge_is_refused() {
        let chunk = meadow();
        let site = Site {
            chunk: &chunk,
            chunk_x: 0,
            chunk_z: 0,
        };
        let wide = TreePlacement {
            width: 2,
            height: 5,
            ground: Ground::Normal,
        };
        // Every transform puts some of the 2x2 footprint outside chunk 0 at the corner.
        let corner = [15, 64, 15];
        let outside = |t: Transform| {
            wide.footprint(t)
                .any(|[dx, _, dz]| corner[0] + dx > 15 || corner[2] + dz > 15)
        };
        let mut rng = Rng::new(5);
        for _ in 0..50 {
            let t = Transform::random(&mut rng);
            assert_eq!(wide.valid_ground(&site, corner, t), !outside(t));
        }
    }

    #[test]
    fn trunks_grow_the_tree_taller() {
        let chunk = meadow();
        let site = Site {
            chunk: &chunk,
            chunk_x: 0,
            chunk_z: 0,
        };
        let tree = Tree::Random {
            templates: Box::leak(Box::new([id("oak/3")])),
            trunk: Some(Trunk {
                wood: Wood::Oak,
                min_height: 3,
                max_height: 3,
                wide: false,
            }),
            placement: TreePlacement {
                width: 1,
                height: 5,
                ground: Ground::Normal,
            },
        };
        let mut out = Placements::new(0, 0);
        assert!(tree.place(&mut Rng::new(2), &site, [8, 64, 8], &mut out));
        let placed = out.step(Step::LargeFeatures);
        let trunk: Vec<_> = placed
            .iter()
            .filter(|p| p.condition == Condition::Always)
            .collect();
        assert_eq!(
            trunk.iter().map(|p| p.pos[1]).collect::<Vec<_>>(),
            vec![64, 65, 66]
        );
        assert!(
            placed
                .iter()
                .any(|p| p.pos == [8, 67, 8] && p.condition == Condition::Replaceable),
            "template on top"
        );
    }

    #[test]
    fn overlays_keep_about_their_integrity() {
        let chunk = meadow();
        let site = Site {
            chunk: &chunk,
            chunk_x: 0,
            chunk_z: 0,
        };
        let (base, overlay) = (id("white_cedar/base"), id("white_cedar/overlay"));
        let tree = Tree::Overlay {
            base,
            overlay,
            trunk: None,
            integrity: 0.5,
            placement: TreePlacement {
                width: 1,
                height: 5,
                ground: Ground::Normal,
            },
        };
        let (b, o) = (template(base).blocks.len(), template(overlay).blocks.len());
        let mut out = Placements::new(0, 0);
        assert!(tree.place(&mut Rng::new(4), &site, [8, 64, 8], &mut out));
        let kept = out.len() - b;
        assert!(kept > o / 4 && kept < o * 3 / 4, "kept {kept} of {o}");
    }

    #[test]
    fn palms_grow_on_sand() {
        let mut chunk = meadow();
        chunk.set(8, (63 - MIN_Y) as usize, 8, TerrainBlock::YellowSand);
        let site = Site {
            chunk: &chunk,
            chunk_x: 0,
            chunk_z: 0,
        };
        let on = |ground| {
            TreePlacement {
                width: 1,
                height: 5,
                ground,
            }
            .valid_ground(&site, [8, 64, 8], Transform::IDENTITY)
        };
        assert!(on(Ground::Sand));
        assert!(!on(Ground::Normal));
    }
}
