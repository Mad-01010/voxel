//! Placing one tree (TFC's `RandomTreeFeature`, `OverlayTreeFeature`,
//! `StackedTreeFeature` and `TreeHelpers`).
//!
//! Each tree:
//! 1. picks a random turn and flip for itself;
//! 2. checks the ground under its trunk, and that there's room above it;
//! 3. grows its roots, if it has a root system (TFC's `TreeHelpers.placeRoots`): most
//!    turn soil around and under the trunk to rooted dirt and muddy roots; a mangrove's
//!    (`SpecialRootPlacer`) lift the whole tree up to 3 blocks and arch out and down
//!    from its base, as tree roots where there's no soil;
//! 4. may grow a plain trunk of logs, so the same template comes out taller or
//!    shorter;
//! 5. places its template(s) on top, only where nothing solid is in the way (air or
//!    another tree's leaves).
//!
//! The checks read the chunk the tree grows from, and only that chunk (see
//! [`crate::features`]): a tree whose trunk footprint would cross into the next chunk
//! is skipped. The blocks it places can land anywhere in the 3x3 chunks around it.
//!
//! Roots read the ground where they grow, which can be past the chunk's edge. There,
//! the [`features::Ground`] says only whether a block is solid: open ground counts as air or
//! water, solid ground as soil the roots take. (A departure: TFC sees the real block,
//! which may be sand or stone. Only which random numbers are drawn, and where a
//! mangrove's roots go, can differ: at apply time each root still turns only what it
//! can.)

use super::template::{Template, TemplateId, Transform, template};
use crate::{
    direction::Direction,
    features::{self, Condition, Placement, Placements, SoilChange, Step, open_to_roots},
    fill::{MIN_Y, TerrainBlock, TerrainChunk, WORLD_HEIGHT},
    fluid::Fluid,
    rng::Rng,
    wood::{Axis, Wood, WoodPart},
};

/// What a tree's trunk must stand on (TFC's `TreePlacementConfig.GroundType`). "Fresh
/// water" here is Minecraft's water (our [`Fluid::Fresh`]): never river water.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ground {
    /// Dirt, in air.
    Normal,
    /// Dirt or sand, in air (palms).
    Sand,
    /// Dirt in air, or the bed of fresh water (dirt, sand or gravel).
    ShallowWater,
    /// As `ShallowWater`, and its trunk may be under the water too.
    Submerged,
    /// Meant to let salt water in too, but TFC's `mayPlaceInWater` leaves it out, so it's
    /// the same as `Normal` (kept: no tree uses it).
    ShallowAllowSaltwater,
    /// As `Submerged`, in salt water too (dead mangroves).
    SubmergedAllowSaltwater,
    /// Over open ground or water: up to three blocks of air (or water) and then anything
    /// a plant stands on, or water (mangroves).
    Floating,
}

impl Ground {
    /// TFC's `mayPlaceInWater`.
    fn in_water(self) -> bool {
        matches!(
            self,
            Ground::ShallowWater | Ground::Submerged | Ground::SubmergedAllowSaltwater
        )
    }

    /// TFC's `mayPlaceUnderwater`: the trunk may be in water too.
    fn underwater(self) -> bool {
        matches!(self, Ground::Submerged | Ground::SubmergedAllowSaltwater)
    }

    /// TFC's `requiresFreshwater`.
    fn fresh_only(self) -> bool {
        !matches!(
            self,
            Ground::ShallowAllowSaltwater | Ground::SubmergedAllowSaltwater
        )
    }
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

/// A tree's roots (TFC's `RootConfig`). Every one of TFC's root systems turns the same
/// blocks ([`SoilChange::Roots`]: grass and dirt to rooted dirt, mud to muddy roots).
/// Its `required` flag never matters: both of TFC's placers always succeed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootSystem {
    /// How far out roots reach: a plain root system's offsets are `-(width - 1)` to
    /// `width - 1` on each axis; a mangrove's roots bend down once they're about this far
    /// (Manhattan distance) from the trunk.
    pub width: i32,
    /// How deep: a plain root system reaches `height - 1` below the ground; a mangrove's
    /// roots are at most this many blocks long.
    pub height: i32,
    /// How many spots a plain root system tries (a mangrove's ignores it).
    pub tries: i32,
    /// For a mangrove's arching roots (TFC's `special_placer`, `SpecialRootPlacer`): the
    /// chance at each step of a root turning down (`skew_chance`). `None` for the plain
    /// scattering.
    pub special: Option<f32>,
}

/// A kind of tree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tree {
    /// One template, picked at random from the list (`tfc:random_tree`).
    Random {
        templates: &'static [TemplateId],
        trunk: Option<Trunk>,
        placement: TreePlacement,
        roots: Option<RootSystem>,
    },
    /// A base template, then an overlay where each block is kept with chance
    /// `integrity` (`tfc:overlay_tree`), so every tree's crown is a bit different.
    Overlay {
        base: TemplateId,
        overlay: TemplateId,
        trunk: Option<Trunk>,
        integrity: f32,
        placement: TreePlacement,
        roots: Option<RootSystem>,
    },
    /// A tall trunk, then layers of templates stacked up it (`tfc:stacked_tree`):
    /// sequoias, big firs and spruces.
    Stacked {
        layers: &'static [Layer],
        trunk: Trunk,
        placement: TreePlacement,
        roots: Option<RootSystem>,
    },
}

/// A uniformly random number in `min..=max`.
fn between(rng: &mut Rng, min: i32, max: i32) -> i32 {
    min + rng.below((max - min + 1) as u32) as i32
}

/// The chunk a tree grows from, as the tree's checks see it.
pub struct Site<'a> {
    pub chunk: &'a TerrainChunk,
    /// The ground around it, for the roots, which may reach past the chunk.
    pub ground: &'a dyn features::Ground,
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

/// Whether a tree can grow on this block (TFC's `tree_grows_on` tag, which is
/// `#minecraft:dirt`: every grass, dirt, coarse dirt, duff and mud, but not clay).
pub fn grows_on(block: TerrainBlock) -> bool {
    crate::features::dirt(block)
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

/// What a tree's roots find at a spot, as the features see it (TFC's
/// `SpecialRootPlacer.canPlaceRoot`, and whether the block map has the block).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RootSpot {
    /// Soil the roots take ([`SoilChange::Roots`]).
    Soil,
    /// Air, water or a plant that gives way ([`open_to_roots`]).
    Open,
    /// Anything else.
    Blocked,
}

/// What a tree's roots find at a spot: in the chunk, its block; past it, solid ground
/// counts as soil and the rest as open (see the module docs).
///
/// * `site`: The chunk the tree grows from.
/// * `pos`: The spot, in world coordinates (TFC y).
fn root_spot(site: &Site, pos: [i32; 3]) -> RootSpot {
    let [x, y, z] = pos;
    match site.block(pos) {
        Some(block) if SoilChange::Roots.turn(block).is_some() => RootSpot::Soil,
        Some(block) if open_to_roots(block) => RootSpot::Open,
        Some(_) => RootSpot::Blocked,
        None if !(MIN_Y..MIN_Y + WORLD_HEIGHT as i32).contains(&y) => RootSpot::Blocked,
        None if site.ground.solid(x, y, z) => RootSpot::Soil,
        None => RootSpot::Open,
    }
}

/// TFC's `Helpers.triangle`: a whole number from `-(range - 1)` to `range - 1`, most
/// often near 0.
fn triangle(rng: &mut Rng, range: i32) -> i32 {
    rng.below(range as u32) as i32 - rng.below(range as u32) as i32
}

impl RootSystem {
    /// Grows the roots of a tree whose trunk's bottom block is at `base` (TFC's
    /// `TreeHelpers.placeRoots`), as [`Step::LargeFeatures`] placements. A mangrove's
    /// roots raise the trunk: `base` is moved up to where the trunk goes.
    ///
    /// * `rng`: The chunk's random numbers.
    /// * `site`: The chunk the tree grows from.
    /// * `base`: The trunk's bottom block: just above the ground, and after, wherever the
    ///   roots have put it.
    /// * `out`: Where the placements go.
    fn place(self, rng: &mut Rng, site: &Site, base: &mut [i32; 3], out: &mut Placements) {
        match self.special {
            Some(skew) => self.place_arching(skew, rng, site, base, out),
            None => self.place_scattered(rng, site, *base, out),
        }
    }

    /// The plain root system: `tries` spots around and under the block below the trunk,
    /// each turned if it's soil the roots take. TFC turns each at once, so a spot tried a
    /// second time is rooted already and left alone (no random number drawn for it).
    fn place_scattered(self, rng: &mut Rng, site: &Site, base: [i32; 3], out: &mut Placements) {
        let origin = [base[0], base[1] - 1, base[2]];
        let mut rooted = Vec::new();
        for _ in 0..self.tries {
            let dx = triangle(rng, self.width);
            let dz = triangle(rng, self.width);
            let dy = -(rng.below(self.height as u32) as i32);
            let pos = [origin[0] + dx, origin[1] + dy, origin[2] + dz];
            if !rooted.contains(&pos) && root_spot(site, pos) == RootSpot::Soil {
                // TFC's weighted pick of the new block: one entry each, but a number is
                // still drawn.
                rng.next_f64();
                rooted.push(pos);
                out.push(
                    Step::LargeFeatures,
                    Placement {
                        pos,
                        block: TerrainBlock::Air,
                        condition: Condition::Soil(SoilChange::Roots),
                    },
                );
            }
        }
    }

    /// A mangrove's roots (TFC's `SpecialRootPlacer.placeRoots`): the trunk's base goes up
    /// 0 to 3 blocks; then from beside it, in each flat direction (one sure to, the
    /// others two times in three), a root is worked out ([`Self::simulate`]). Then the
    /// block under the base, each root's blocks and the four blocks beside the base are
    /// placed, in that order, as [`Condition::Root`].
    fn place_arching(
        self,
        skew: f32,
        rng: &mut Rng,
        site: &Site,
        base: &mut [i32; 3],
        out: &mut Placements,
    ) {
        base[1] += rng.below(4) as i32;
        let base = *base;
        let mut positions = vec![[base[0], base[1] - 1, base[2]]];
        let guaranteed = Direction::HORIZONTAL[rng.below(4) as usize];
        for direction in Direction::HORIZONTAL {
            let beside = direction.step(base);
            if direction == guaranteed || rng.below(3) > 0 {
                let mut used = Vec::new();
                self.simulate(skew, rng, site, beside, direction, base, &mut used, 0);
                positions.extend(used);
            }
            positions.push(beside);
        }
        // TFC places each at once, so a spot listed twice is roots already the second
        // time: left alone, with no random number drawn.
        let mut placed: Vec<[i32; 3]> = Vec::new();
        for pos in positions {
            if placed.contains(&pos) {
                continue;
            }
            match root_spot(site, pos) {
                RootSpot::Blocked => continue,
                // The weighted pick of the rooted block, as for the plain system.
                RootSpot::Soil => _ = rng.next_f64(),
                RootSpot::Open => {}
            }
            placed.push(pos);
            out.push(
                Step::LargeFeatures,
                Placement {
                    pos,
                    block: TerrainBlock::TreeRoots,
                    condition: Condition::Root,
                },
            );
        }
    }

    /// One mangrove root (TFC's `simulateRoots`): from `pos`, each next spot
    /// ([`Self::next_spots`]) that roots can go into is added to `used` and the root goes
    /// on from it, until it's `height` long or `used` is longer than that. Returns
    /// `false` once a root ran out of length, which stops the rest of this one (as TFC's
    /// does).
    ///
    /// * `pos`: Where the root has got to.
    /// * `direction`: Which way it grows.
    /// * `trunk`: The trunk's base, for how far out the root is.
    /// * `used`: The root's blocks so far.
    /// * `length`: How long it is so far.
    #[allow(clippy::too_many_arguments)]
    fn simulate(
        self,
        skew: f32,
        rng: &mut Rng,
        site: &Site,
        pos: [i32; 3],
        direction: Direction,
        trunk: [i32; 3],
        used: &mut Vec<[i32; 3]>,
        length: i32,
    ) -> bool {
        if length == self.height || used.len() > self.height as usize {
            return false;
        }
        for next in self.next_spots(skew, rng, pos, direction, trunk) {
            if root_spot(site, next) != RootSpot::Blocked {
                used.push(next);
                if !self.simulate(skew, rng, site, next, direction, trunk, used, length + 1) {
                    return false;
                }
            }
        }
        true
    }

    /// Where a mangrove root may go next from `pos` (TFC's `potentialRootPositions`): out
    /// (the way it grows) or down, nearer the trunk mostly at random, around `width`
    /// from it down (and maybe out and down too), and past it only down.
    ///
    /// * `pos`: Where the root has got to.
    /// * `direction`: Which way it grows.
    /// * `trunk`: The trunk's base.
    fn next_spots(
        self,
        skew: f32,
        rng: &mut Rng,
        pos: [i32; 3],
        direction: Direction,
        trunk: [i32; 3],
    ) -> Vec<[i32; 3]> {
        let below = |[x, y, z]: [i32; 3]| [x, y - 1, z];
        let out = direction.step(pos);
        let distance = (0..3).map(|i| (pos[i] - trunk[i]).abs()).sum::<i32>();
        if distance > self.width - 3 && distance <= self.width {
            if (rng.next_f64() as f32) < skew {
                vec![below(pos), below(out)]
            } else {
                vec![below(pos)]
            }
        } else if distance > self.width || (rng.next_f64() as f32) < skew {
            vec![below(pos)]
        } else if rng.next_bool() {
            vec![out]
        } else {
            vec![below(pos)]
        }
    }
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

    /// TFC's `isValidGround`: every footprint block is somewhere the tree may stand, by
    /// its ground type. A floating tree checks only the first footprint block (TFC
    /// returns from inside its loop).
    fn valid_ground(self, site: &Site, origin: [i32; 3], transform: Transform) -> bool {
        let mut spots = self
            .footprint(transform)
            .map(|[dx, _, dz]| [origin[0] + dx, origin[1], origin[2] + dz]);
        if self.ground == Ground::Floating {
            return spots.next().is_some_and(|at| valid_floating(site, at));
        }
        spots.all(|at| {
            if self.ground.underwater() {
                self.valid_maybe_underwater(site, at)
            } else {
                self.valid_spot(site, at)
            }
        })
    }

    /// TFC's `isValidPosition`: air over dirt (or sand, for [`Ground::Sand`]); for the
    /// water kinds, also fresh water over a water plant's bed ([`features::sea_bed`]).
    fn valid_spot(self, site: &Site, at: [i32; 3]) -> bool {
        let (Some(here), Some(below)) = (site.block(at), site.block(below(at))) else {
            return false;
        };
        let in_water = self.ground.in_water() && here == TerrainBlock::Water(Fluid::Fresh);
        (here == TerrainBlock::Air || in_water)
            && (grows_on(below)
                || (self.ground == Ground::Sand && is_sand(below))
                || (in_water && features::sea_bed(below)))
    }

    /// TFC's `isValidPositionPossiblyUnderwater`: fresh water (salt too, if the ground
    /// type allows) over a water plant's bed, or air over dirt (or sand). Never river
    /// water, nor spring water.
    fn valid_maybe_underwater(self, site: &Site, at: [i32; 3]) -> bool {
        let (Some(here), Some(below)) = (site.block(at), site.block(below(at))) else {
            return false;
        };
        let water = here == TerrainBlock::Water(Fluid::Fresh)
            || (!self.ground.fresh_only() && here == TerrainBlock::Water(Fluid::Salt));
        if water {
            features::sea_bed(below)
        } else {
            here == TerrainBlock::Air
                && (grows_on(below) || (self.ground == Ground::Sand && is_sand(below)))
        }
    }

    /// TFC's `isValidTrunk`: above the footprint, from 1 up to `height - 1`, air (or, if
    /// the trunk may be underwater, water of any kind).
    fn valid_trunk(self, site: &Site, origin: [i32; 3], transform: Transform) -> bool {
        let underwater = self.ground.underwater();
        self.footprint(transform).all(|[dx, _, dz]| {
            (1..self.height).all(|dy| {
                match site.block([origin[0] + dx, origin[1] + dy, origin[2] + dz]) {
                    Some(TerrainBlock::Air) => true,
                    Some(TerrainBlock::Water(_)) => underwater,
                    _ => false,
                }
            })
        })
    }
}

/// The block under a position.
fn below([x, y, z]: [i32; 3]) -> [i32; 3] {
    [x, y - 1, z]
}

/// TFC's `isValidFloatingPosition`, for [`Ground::Floating`]: going down from `at`, up to
/// four blocks that give way (TFC's `isWorldgenReplaceable`, which is
/// [`open_to_roots`]), the first with something under it a plant stands on
/// ([`features::soil`], [`features::sea_bed`]) or water of any kind.
fn valid_floating(site: &Site, at: [i32; 3]) -> bool {
    let mut at = at;
    for _ in 0..=3 {
        if !site.block(at).is_some_and(open_to_roots) {
            return false;
        }
        at = below(at);
        match site.block(at) {
            Some(b) if features::soil(b) || features::sea_bed(b) => return true,
            Some(TerrainBlock::Water(_)) => return true,
            _ => {}
        }
    }
    false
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

/// Grows a tree's roots, if it has any ([`RootSystem::place`]).
///
/// * `roots`: Its root system.
/// * `rng`: The chunk's random numbers.
/// * `site`: The chunk the tree grows from.
/// * `origin`: The trunk's bottom block, just above the ground.
/// * `out`: Where the placements go.
///
/// Returns where the trunk's bottom block goes: `origin`, raised by a mangrove's roots.
fn grow_roots(
    roots: Option<RootSystem>,
    rng: &mut Rng,
    site: &Site,
    origin: [i32; 3],
    out: &mut Placements,
) -> [i32; 3] {
    let mut base = origin;
    if let Some(roots) = roots {
        roots.place(rng, site, &mut base, out);
    }
    base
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
                roots,
            } => {
                let chosen = template(templates[rng.below(templates.len() as u32) as usize]);
                if !(placement.valid_ground(site, origin, transform)
                    && placement.valid_trunk(site, origin, transform))
                {
                    return false;
                }
                let base = grow_roots(roots, rng, site, origin, out);
                let height = trunk.map_or(0, |trunk| place_trunk(rng, trunk, base, transform, out));
                place_template(
                    chosen,
                    transform,
                    [base[0], base[1] + height, base[2]],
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
                roots,
            } => {
                if !(placement.valid_ground(site, origin, transform)
                    && placement.valid_trunk(site, origin, transform))
                {
                    return false;
                }
                let at = grow_roots(roots, rng, site, origin, out);
                let height = trunk.map_or(0, |trunk| place_trunk(rng, trunk, at, transform, out));
                let top = [at[0], at[1] + height, at[2]];
                place_template(template(base), transform, top, out, || true);
                place_template(template(overlay), transform, top, out, || {
                    rng.next_f64() as f32 <= integrity
                });
            }
            Tree::Stacked {
                layers,
                trunk,
                placement,
                roots,
            } => {
                // Only the ground is checked, as in TFC: the layers check nothing.
                if !placement.valid_ground(site, origin, transform) {
                    return false;
                }
                let base = grow_roots(roots, rng, site, origin, out);
                let mut at = base;
                at[1] += place_trunk(rng, trunk, base, transform, out);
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

/// The ground of one chunk, its edge columns carried on past it: for tests.
#[cfg(test)]
pub(crate) struct Only<'a>(pub &'a TerrainChunk);

#[cfg(test)]
impl features::Ground for Only<'_> {
    fn height(&self, x: i32, z: i32) -> i32 {
        self.0
            .height(x.clamp(0, 15) as usize, z.clamp(0, 15) as usize)
    }
    fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        y <= self.height(x, z)
    }
    fn fluid(&self, _: i32, _: i32, _: i32) -> Option<crate::fluid::Fluid> {
        None
    }
    fn block(&self, x: i32, y: i32, z: i32) -> Option<TerrainBlock> {
        ((0..16).contains(&x) && (0..16).contains(&z))
            .then(|| self.0.get(x as usize, (y - MIN_Y) as usize, z as usize))
    }
    fn surface_rock(&self, _: i32, _: i32) -> crate::rock::Rock {
        crate::rock::Rock::Granite
    }
    fn tide(&self, _: i32, _: i32) -> f64 {
        crate::fill::SEA_LEVEL_Y as f64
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
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::GRASS);
                chunk.set_height(x, z, 63);
            }
        }
        chunk
    }

    /// Grass at y = 63 over dirt down to y = 50, air above.
    fn deep_meadow() -> TerrainChunk {
        let mut chunk = meadow();
        for z in 0..16 {
            for x in 0..16 {
                for y in 50..63 {
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::DIRT);
                }
            }
        }
        chunk
    }

    const KAPOK_ROOTS: RootSystem = RootSystem {
        width: 4,
        height: 6,
        tries: 20,
        special: None,
    };

    const MANGROVE_ROOTS: RootSystem = RootSystem {
        width: 15,
        height: 8,
        tries: 1,
        special: Some(0.2),
    };

    #[test]
    fn plain_roots_turn_soil_around_and_under_the_trunk() {
        let chunk = deep_meadow();
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
            chunk_x: 0,
            chunk_z: 0,
        };
        let mut reached = (0, 0);
        for seed in 0..50 {
            let mut out = Placements::new(0, 0);
            let mut base = [8, 64, 8];
            KAPOK_ROOTS.place(&mut Rng::new(seed), &site, &mut base, &mut out);
            assert_eq!(base, [8, 64, 8], "plain roots don't move the trunk");
            let placed = out.step(Step::LargeFeatures);
            assert!(!placed.is_empty() && placed.len() <= 20);
            for p in placed {
                assert_eq!(p.condition, Condition::Soil(SoilChange::Roots));
                let [x, y, z] = p.pos;
                assert!((x - 8).abs() <= 3 && (z - 8).abs() <= 3, "{:?}", p.pos);
                assert!((58..=63).contains(&y), "from the ground down 5: {y}");
                reached.0 = reached.0.max((x - 8).abs());
                reached.1 = reached.1.max(63 - y);
            }
            let mut spots: Vec<_> = placed.iter().map(|p| p.pos).collect();
            spots.sort();
            spots.dedup();
            assert_eq!(spots.len(), placed.len(), "each spot once");
        }
        assert_eq!(reached, (3, 5), "as far out and down as they go");
    }

    #[test]
    fn plain_roots_leave_what_they_cant_take() {
        // Stone under the grass: only the grass layer can be rooted.
        let mut chunk = meadow();
        for z in 0..16 {
            for x in 0..16 {
                for y in 50..63 {
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::Stone);
                }
            }
        }
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
            chunk_x: 0,
            chunk_z: 0,
        };
        let mut out = Placements::new(0, 0);
        KAPOK_ROOTS.place(&mut Rng::new(3), &site, &mut [8, 64, 8], &mut out);
        assert!(out.step(Step::LargeFeatures).iter().all(|p| p.pos[1] == 63));
    }

    #[test]
    fn mangrove_roots_lift_the_tree_and_arch_out_from_its_base() {
        let chunk = deep_meadow();
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
            chunk_x: 0,
            chunk_z: 0,
        };
        let mut lifts = Vec::new();
        for seed in 0..60 {
            let mut out = Placements::new(0, 0);
            let mut base = [8, 64, 8];
            MANGROVE_ROOTS.place(&mut Rng::new(seed), &site, &mut base, &mut out);
            let lift = base[1] - 64;
            lifts.push(lift);
            let placed = out.step(Step::LargeFeatures);
            assert!(placed.iter().all(|p| p.condition == Condition::Root));
            // First the block under the base, and the four beside it are all there.
            assert_eq!(placed[0].pos, [8, base[1] - 1, 8]);
            for d in Direction::HORIZONTAL {
                assert!(placed.iter().any(|p| p.pos == d.step(base)), "{d:?}");
            }
            for p in placed {
                let [x, y, z] = p.pos;
                // A root is at most 8 long, starting beside the base.
                assert!((x - 8).abs() + (z - 8).abs() <= 9, "{:?}", p.pos);
                assert!(y < base[1] || p.pos != [8, y, 8], "nothing in the trunk");
                assert!(y >= base[1] - 9 && y <= base[1], "{:?}", p.pos);
            }
        }
        lifts.sort();
        lifts.dedup();
        assert_eq!(lifts, [0, 1, 2, 3]);
    }

    #[test]
    fn a_mangrove_grows_its_trunk_on_its_raised_base() {
        let chunk = deep_meadow();
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
            chunk_x: 0,
            chunk_z: 0,
        };
        let tree = Tree::Random {
            templates: Box::leak(Box::new([id("oak/3")])),
            trunk: Some(Trunk {
                wood: Wood::Oak,
                min_height: 2,
                max_height: 2,
                wide: false,
            }),
            placement: TreePlacement {
                width: 1,
                height: 5,
                ground: Ground::Normal,
            },
            roots: Some(MANGROVE_ROOTS),
        };
        let mut lowest_logs = Vec::new();
        for seed in 0..30 {
            let mut out = Placements::new(0, 0);
            assert!(tree.place(&mut Rng::new(seed), &site, [8, 64, 8], &mut out));
            let lowest = out
                .step(Step::LargeFeatures)
                .iter()
                .filter(|p| p.condition == Condition::Always)
                .map(|p| p.pos[1])
                .min()
                .unwrap();
            lowest_logs.push(lowest);
        }
        lowest_logs.sort();
        lowest_logs.dedup();
        assert_eq!(
            lowest_logs,
            [64, 65, 66, 67],
            "the trunk starts on the lifted base"
        );
    }

    /// Dirt at y = 62, then `water` from 63 to 65, air above.
    fn pond(water: Fluid) -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (62 - MIN_Y) as usize, z, TerrainBlock::DIRT);
                for y in 63..=65 {
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::Water(water));
                }
                chunk.set_height(x, z, 62);
            }
        }
        chunk
    }

    /// Whether a footprint 1 wide and 3 tall of this ground type fits at `at`.
    fn fits(chunk: &TerrainChunk, ground: Ground, at: [i32; 3]) -> bool {
        let only = Only(chunk);
        let site = Site {
            chunk,
            ground: &only,
            chunk_x: 0,
            chunk_z: 0,
        };
        let placement = TreePlacement {
            width: 1,
            height: 3,
            ground,
        };
        placement.valid_ground(&site, at, Transform::IDENTITY)
            && placement.valid_trunk(&site, at, Transform::IDENTITY)
    }

    #[test]
    fn submerged_trees_stand_in_fresh_water_and_only_some_in_salt() {
        let fresh = pond(Fluid::Fresh);
        let salt = pond(Fluid::Salt);
        let river = pond(Fluid::River(crate::flow::Flow::N));
        let bed = [8, 63, 8];
        assert!(!fits(&fresh, Ground::Normal, bed));
        assert!(fits(&fresh, Ground::Submerged, bed));
        assert!(!fits(&salt, Ground::Submerged, bed));
        assert!(fits(&salt, Ground::SubmergedAllowSaltwater, bed));
        assert!(fits(&fresh, Ground::SubmergedAllowSaltwater, bed));
        assert!(
            !fits(&river, Ground::SubmergedAllowSaltwater, bed),
            "never rivers"
        );
        // Shallow water lets the roots in water, but the trunk must be in air.
        assert!(!fits(&fresh, Ground::ShallowWater, bed));
        assert!(
            !fits(&fresh, Ground::ShallowWater, [8, 65, 8]),
            "nor on the water"
        );
        assert!(
            !fits(&fresh, Ground::ShallowAllowSaltwater, bed),
            "TFC's bug: like normal"
        );
        // On dry land they all grow, as normal trees do.
        for ground in [
            Ground::ShallowWater,
            Ground::Submerged,
            Ground::SubmergedAllowSaltwater,
        ] {
            assert!(fits(&meadow(), ground, [8, 64, 8]), "{ground:?}");
        }
    }

    #[test]
    fn shallow_water_trees_stand_in_water_one_deep() {
        let mut chunk = pond(Fluid::Fresh);
        for z in 0..16 {
            for x in 0..16 {
                for y in 64..=65 {
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::Air);
                }
            }
        }
        assert!(fits(&chunk, Ground::ShallowWater, [8, 63, 8]));
        assert!(!fits(&chunk, Ground::Normal, [8, 63, 8]));
    }

    #[test]
    fn a_floating_tree_needs_something_under_it_within_four_blocks() {
        let salt = pond(Fluid::Salt);
        // Just above the water: it floats on it.
        assert!(fits(&salt, Ground::Floating, [8, 66, 8]));
        // On a meadow: over the grass, or up to three blocks of air above it.
        assert!(fits(&meadow(), Ground::Floating, [8, 64, 8]));
        assert!(fits(&meadow(), Ground::Floating, [8, 67, 8]));
        assert!(!fits(&meadow(), Ground::Floating, [8, 68, 8]), "too high");
        assert!(
            !fits(&meadow(), Ground::Floating, [8, 63, 8]),
            "in the grass"
        );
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
            roots: None,
        }
    }

    #[test]
    fn a_tree_on_grass_places_its_whole_template() {
        let chunk = meadow();
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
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
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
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
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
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
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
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
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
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
            roots: None,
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
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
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
            roots: None,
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
        let ground = Only(&chunk);
        let site = Site {
            chunk: &chunk,
            ground: &ground,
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
