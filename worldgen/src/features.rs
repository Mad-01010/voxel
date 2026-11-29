//! Surface features that cross chunk borders: trees, plants, loose rocks.
//!
//! In Minecraft (and TFC), a chunk's features are placed with its 8 neighbours loaded,
//! and can write into any of them. That only works because chunks are saved: each is
//! decorated once, ever. This engine regenerates chunks when you come back to them, so
//! decorating has to give the same answer every time, whichever chunks happen to be
//! around.
//!
//! So decorating is split in two, and both halves are pure functions:
//!
//! 1. **Features** ([`crate::fill::ChunkGenerator::features`]): each chunk works out
//!    its own features from its own generated terrain only, as a list of
//!    [`Placement`]s: put this block here, if this condition holds. A tree whose
//!    origin is in this chunk can list blocks in the next chunk over.
//! 2. **Apply** ([`apply`]): a chunk is finished by applying the placements of all 9
//!    chunks around it (itself included) that land inside it. Each placement's
//!    condition is checked against the chunk as it stands at that moment, and only ever
//!    reads the same column (the block, the one below it, and the column's surface
//!    height), so it never needs to see another chunk. That's also how things on the
//!    ground can be scattered into the next chunk: [`Condition::OnSurface`] finds the
//!    ground there when it's applied.
//!
//! The placements are applied in a fixed order: all trees first (TFC's large features
//! step), then all plants (surface decoration), then loose rocks and snow (top layer),
//! and within a step, by origin chunk then in the order they were listed. So a chunk
//! comes out the same however and whenever it's generated.

use crate::{
    fill::{MIN_Y, TerrainBlock, TerrainChunk, WORLD_HEIGHT},
    wood::WoodPart,
};

/// TFC's feature steps that run after the caves, in order. Every chunk's placements for
/// one step are applied before any for the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Step {
    /// Trees (TFC's `large_features`).
    LargeFeatures,
    /// Plants and grasses (`surface_decoration`).
    SurfaceDecoration,
    /// Loose rocks, snow and ice (`top_layer_modification`).
    TopLayer,
}

impl Step {
    /// Every step, in order.
    pub const ALL: [Step; 3] = [Step::LargeFeatures, Step::SurfaceDecoration, Step::TopLayer];
}

/// When a placement goes ahead, checked against the target chunk as it is then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Condition {
    /// Always.
    Always,
    /// If the block there can be replaced by a feature: air (see [`replaceable`]).
    Replaceable,
    /// If the block there is air and the block below it is soil: grass, dirt (for
    /// plants).
    OnSoil,
    /// On the ground, wherever that is in this column: the placement's y is ignored,
    /// and it goes just above the column's surface (its height), if that's air and the
    /// surface is solid ground ([`ground`]). For things lying about: loose rocks,
    /// twigs, fallen leaves. Not under water: there's nothing to keep them dry.
    OnSurface,
    /// Like [`Condition::OnSurface`], but only if the surface is soil ([`soil`]): for
    /// plants.
    OnSurfaceSoil,
    /// Like [`Condition::OnSurface`], but only if the surface is dry ground ([`dry`]): for
    /// desert plants.
    OnSurfaceDry,
}

/// Whether a feature can put a block where this one is: air, or leaves (so trees'
/// crowns can grow into each other, as in TFC). Plants will join them when they exist.
pub fn replaceable(block: TerrainBlock) -> bool {
    matches!(
        block,
        TerrainBlock::Air | TerrainBlock::Wood(_, WoodPart::Leaves)
    )
}

/// Whether a plant can grow on this block.
pub fn soil(block: TerrainBlock) -> bool {
    matches!(block, TerrainBlock::Grass | TerrainBlock::Dirt)
}

/// Whether a desert plant can grow on this block (TFC's `dry_plant_plantable_on`): soil,
/// sand, gravel or sandstone.
pub fn dry(block: TerrainBlock) -> bool {
    use crate::rock::RockForm;
    use TerrainBlock::*;
    soil(block)
        || matches!(
            block,
            Sand | Gravel
                | YellowSand
                | RedSand
                | BrownSand
                | WhiteSand
                | PinkSand
                | BlackSand
                | GreenSand
                | YellowSandstone
                | RedSandstone
                | BrownSandstone
                | WhiteSandstone
                | PinkSandstone
                | BlackSandstone
                | GreenSandstone
                | Rock(_, RockForm::Gravel),
        )
}

/// Whether something can lie on top of this block: anything solid, but not ice (TFC's
/// loose rocks refuse ice) and not anything that's only part of a block.
pub fn ground(block: TerrainBlock) -> bool {
    use crate::rock::RockForm;
    !matches!(
        block,
        TerrainBlock::Air
            | TerrainBlock::Water
            | TerrainBlock::Ice
            | TerrainBlock::Calcite(_)
            | TerrainBlock::Icicle(_)
            | TerrainBlock::Wood(..)
            | TerrainBlock::FallenLeaves(..)
            | TerrainBlock::Stick(_)
            | TerrainBlock::Pinecone
            | TerrainBlock::ShortGrass(..)
            | TerrainBlock::Plant(_)
            | TerrainBlock::Rock(
                _,
                RockForm::Spike(_) | RockForm::Loose(_) | RockForm::MossyLoose(_)
            )
    )
}

/// One block a feature wants to place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Placement {
    /// Where, in world coordinates (TFC y).
    pub pos: [i32; 3],
    pub block: TerrainBlock,
    pub condition: Condition,
}

/// Every placement one chunk's features want to make, by step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placements {
    /// The chunk whose features these are.
    chunk: (i32, i32),
    /// One list per step, in [`Step::ALL`] order.
    by_step: [Vec<Placement>; 3],
}

impl Placements {
    /// No placements yet, for the chunk `(chunk_x, chunk_z)`.
    pub fn new(chunk_x: i32, chunk_z: i32) -> Self {
        Self {
            chunk: (chunk_x, chunk_z),
            by_step: Default::default(),
        }
    }

    /// The chunk whose features these are.
    pub fn chunk(&self) -> (i32, i32) {
        self.chunk
    }

    /// Adds a placement, after the others for its step.
    pub fn push(&mut self, step: Step, placement: Placement) {
        self.by_step[step as usize].push(placement);
    }

    /// The placements for one step, in the order they were added.
    pub fn step(&self, step: Step) -> &[Placement] {
        &self.by_step[step as usize]
    }

    /// How many placements there are, over every step.
    pub fn len(&self) -> usize {
        self.by_step.iter().map(Vec::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Where a placement lands in chunk `(chunk_x, chunk_z)`, as local indices, or `None`
/// if it's in another chunk (or outside the world).
///
/// For [`Condition::OnSurface`] the y comes from the column: the block above its surface.
fn local(
    placement: &Placement,
    chunk: &TerrainChunk,
    chunk_x: i32,
    chunk_z: i32,
) -> Option<(usize, usize, usize)> {
    let [x, y, z] = placement.pos;
    let (lx, lz) = (x - 16 * chunk_x, z - 16 * chunk_z);
    if !(0..16).contains(&lx) || !(0..16).contains(&lz) {
        return None;
    }
    let y = match placement.condition {
        Condition::OnSurface | Condition::OnSurfaceSoil | Condition::OnSurfaceDry => {
            chunk.height(lx as usize, lz as usize) + 1
        }
        _ => y,
    };
    let ly = y - MIN_Y;
    (0..WORLD_HEIGHT as i32)
        .contains(&ly)
        .then_some((lx as usize, ly as usize, lz as usize))
}

/// Whether a placement's condition holds in the chunk, at its local position.
fn holds(chunk: &TerrainChunk, condition: Condition, (x, y, z): (usize, usize, usize)) -> bool {
    let on = |test: fn(TerrainBlock) -> bool| {
        chunk.get(x, y, z) == TerrainBlock::Air && y > 0 && test(chunk.get(x, y - 1, z))
    };
    match condition {
        Condition::Always => true,
        Condition::Replaceable => replaceable(chunk.get(x, y, z)),
        Condition::OnSoil => on(soil),
        Condition::OnSurface => on(ground),
        Condition::OnSurfaceSoil => on(soil),
        Condition::OnSurfaceDry => on(dry),
    }
}

/// Finishes chunk `(chunk_x, chunk_z)` by applying every placement that lands in it,
/// from the placements of the chunks around it.
///
/// For each step in order, the origins in order of chunk position (x, then z), and each
/// origin's placements in order: if the placement is inside this chunk and its
/// condition holds now, set the block. Placements outside the chunk are skipped: the
/// chunk they're in applies them.
///
/// * `chunk`: The generated chunk, before features.
/// * `chunk_x`, `chunk_z`: Its position, in chunks.
/// * `origins`: The placements of the 9 chunks around it, itself included, in any order.
///   (Others can be passed too; only the placements inside this chunk count.)
///
/// Returns how many blocks were placed.
pub fn apply(
    chunk: &mut TerrainChunk,
    chunk_x: i32,
    chunk_z: i32,
    origins: &[&Placements],
) -> usize {
    let mut ordered: Vec<&Placements> = origins.to_vec();
    ordered.sort_by_key(|p| p.chunk);
    let mut placed = 0;
    for step in Step::ALL {
        for origin in &ordered {
            for placement in origin.step(step) {
                let Some(at) = local(placement, chunk, chunk_x, chunk_z) else {
                    continue;
                };
                if holds(chunk, placement.condition, at) {
                    chunk.set(at.0, at.1, at.2, placement.block);
                    placed += 1;
                }
            }
        }
    }
    placed
}

/// The 9 chunk positions around `(chunk_x, chunk_z)`, itself included, x outer.
pub fn neighbourhood(chunk_x: i32, chunk_z: i32) -> [(i32, i32); 9] {
    std::array::from_fn(|i| (chunk_x + i as i32 / 3 - 1, chunk_z + i as i32 % 3 - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STONE: TerrainBlock = TerrainBlock::Stone;
    const DIRT: TerrainBlock = TerrainBlock::Dirt;

    fn place(pos: [i32; 3], block: TerrainBlock, condition: Condition) -> Placement {
        Placement {
            pos,
            block,
            condition,
        }
    }

    fn at(chunk: &TerrainChunk, [x, y, z]: [i32; 3]) -> TerrainBlock {
        chunk.get(x as usize, (y - MIN_Y) as usize, z as usize)
    }

    /// Grass at y = 63, air above.
    fn grassland() -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, (63 - MIN_Y) as usize, z, TerrainBlock::Grass);
            }
        }
        chunk
    }

    #[test]
    fn only_placements_inside_the_chunk_are_applied() {
        let mut from_west = Placements::new(-1, 0);
        from_west.push(
            Step::LargeFeatures,
            place([-1, 70, 5], STONE, Condition::Always),
        );
        from_west.push(
            Step::LargeFeatures,
            place([0, 70, 5], STONE, Condition::Always),
        );
        let mut chunk = grassland();
        assert_eq!(apply(&mut chunk, 0, 0, &[&from_west]), 1);
        assert_eq!(at(&chunk, [0, 70, 5]), STONE);
    }

    #[test]
    fn conditions_are_checked_against_the_chunk_as_it_is() {
        let mut p = Placements::new(0, 0);
        p.push(
            Step::SurfaceDecoration,
            place([3, 64, 3], DIRT, Condition::OnSoil),
        );
        p.push(
            Step::SurfaceDecoration,
            place([3, 66, 3], DIRT, Condition::OnSoil),
        );
        p.push(
            Step::SurfaceDecoration,
            place([3, 63, 3], STONE, Condition::Replaceable),
        );
        let mut chunk = grassland();
        assert_eq!(
            apply(&mut chunk, 0, 0, &[&p]),
            1,
            "only the first: on grass, into air"
        );
        assert_eq!(at(&chunk, [3, 64, 3]), DIRT);
        assert_eq!(
            at(&chunk, [3, 63, 3]),
            TerrainBlock::Grass,
            "grass isn't replaceable"
        );
    }

    #[test]
    fn steps_go_in_order_across_every_origin() {
        // A plant from chunk (0, 0) and a tree trunk from chunk (1, 0) want the same
        // block. Trees go first, so the plant finds it taken, whatever order the origins
        // are passed in.
        let mut plants = Placements::new(0, 0);
        plants.push(
            Step::SurfaceDecoration,
            place([5, 64, 5], DIRT, Condition::OnSoil),
        );
        let mut trees = Placements::new(1, 0);
        trees.push(
            Step::LargeFeatures,
            place([5, 64, 5], STONE, Condition::Replaceable),
        );
        for order in [[&plants, &trees], [&trees, &plants]] {
            let mut chunk = grassland();
            apply(&mut chunk, 0, 0, &order);
            assert_eq!(at(&chunk, [5, 64, 5]), STONE);
        }
    }

    #[test]
    fn within_a_step_lower_origins_go_first() {
        let mut a = Placements::new(-1, 0);
        a.push(
            Step::LargeFeatures,
            place([2, 70, 2], STONE, Condition::Replaceable),
        );
        let mut b = Placements::new(0, 0);
        b.push(
            Step::LargeFeatures,
            place([2, 70, 2], DIRT, Condition::Replaceable),
        );
        for order in [[&a, &b], [&b, &a]] {
            let mut chunk = grassland();
            apply(&mut chunk, 0, 0, &order);
            assert_eq!(
                at(&chunk, [2, 70, 2]),
                STONE,
                "chunk -1 comes before chunk 0"
            );
        }
    }

    #[test]
    fn things_on_the_surface_find_the_ground_in_their_own_column() {
        let mut chunk = grassland(); // grass at y 63
        // A hill in one column, a hole in another, water in a third.
        chunk.set(4, (70 - MIN_Y) as usize, 4, TerrainBlock::Stone);
        chunk.set_height(4, 4, 70);
        chunk.set(6, (63 - MIN_Y) as usize, 6, TerrainBlock::Air);
        chunk.set(8, (64 - MIN_Y) as usize, 8, TerrainBlock::Water);
        for z in 0..16 {
            for x in 0..16 {
                if (x, z) != (4, 4) {
                    chunk.set_height(x, z, 63);
                }
            }
        }
        let mut p = Placements::new(-1, 0); // from the chunk next door
        for (x, z) in [(2, 2), (4, 4), (6, 6), (8, 8)] {
            p.push(
                Step::TopLayer,
                place([x, 999, z], DIRT, Condition::OnSurface),
            );
        }
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 2);
        assert_eq!(
            at(&chunk, [2, 64, 2]),
            DIRT,
            "on the grass, whatever y it was given"
        );
        assert_eq!(at(&chunk, [4, 71, 4]), DIRT, "on top of the hill");
        assert_eq!(
            at(&chunk, [6, 64, 6]),
            TerrainBlock::Air,
            "nothing to lie on"
        );
        assert_eq!(
            at(&chunk, [8, 64, 8]),
            TerrainBlock::Water,
            "not under water"
        );

        // Plants want soil: grass, but not the stone hilltop.
        let mut p = Placements::new(0, 0);
        p.push(
            Step::SurfaceDecoration,
            place([3, 0, 3], STONE, Condition::OnSurfaceSoil),
        );
        p.push(
            Step::SurfaceDecoration,
            place([4, 0, 4], STONE, Condition::OnSurfaceSoil),
        );
        assert_eq!(apply(&mut chunk, 0, 0, &[&p]), 1);
        assert_eq!(at(&chunk, [3, 64, 3]), STONE);
        assert_eq!(at(&chunk, [4, 72, 4]), TerrainBlock::Air);
    }

    #[test]
    fn neighbourhood_is_the_3x3_around_a_chunk() {
        let around = neighbourhood(5, -2);
        assert_eq!(around.len(), 9);
        assert!(
            around.contains(&(5, -2)) && around.contains(&(4, -3)) && around.contains(&(6, -1))
        );
        assert_eq!(
            around
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            9
        );
    }

    #[test]
    fn placements_count_and_sort_by_step() {
        let mut p = Placements::new(2, 3);
        assert!(p.is_empty());
        p.push(Step::TopLayer, place([0, 0, 0], STONE, Condition::Always));
        p.push(
            Step::LargeFeatures,
            place([1, 0, 0], STONE, Condition::Always),
        );
        assert_eq!(p.len(), 2);
        assert_eq!(p.step(Step::LargeFeatures)[0].pos, [1, 0, 0]);
        assert_eq!(p.chunk(), (2, 3));
    }
}
