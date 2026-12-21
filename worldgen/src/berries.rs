//! Wild berry bushes: TFC's `berry_bushes` features, the last of its `land_plants` but
//! the fruit trees.
//!
//! Three kinds (see [`BushKind`]), each with its own placed feature:
//!
//! - **Spreading** bushes (blackberry, raspberry, blueberry, elderberry: TFC's
//!   `SpreadingBushBlock`, placed by `SpreadingBushFeature`): at a random column, at the
//!   height of the world surface at the chunk's corner column (`heightmap
//!   WORLD_SURFACE_WG` comes before `in_square`, which moves x and z but keeps y: TFC's
//!   quirk, kept, so on uneven ground most tries float or are buried), five tries, each a stack
//!   of 1 to 3 bushes up to 2 blocks away on x and z and 1 up or down. Each bush but the
//!   top one gets a cane (`SpreadingCaneBlock`) beside it, facing away from it, if there's
//!   room. The bottom bush stands on TFC's `spreading_fruit_grows_on` (its
//!   `bush_plantable_on`: soil, [`crate::features::soil`]), and not on another bush.
//!   The bottom bush has stage `height - 1`, counting down to 0 at the top (the stage is
//!   how big a bush is drawn).
//! - **Stationary** bushes (snowberry, bunchberry, gooseberry, cloudberry, strawberry,
//!   wintergreen berry: `StationaryBerryBushBlock`): random patches of 4 tries, up to 4
//!   blocks away, each at its column's world surface (`WORLD_SURFACE_WG`), in a block a
//!   feature can replace ([`crate::features::worldgen_replaceable`]) on soil. Stage 0.
//! - The **waterlogged** cranberry (`WaterloggedBerryBushBlock`, by `block_with_fluid`):
//!   patches the same, each on the bed under plain fresh water (`OCEAN_FLOOR_WG`, then
//!   `matching_blocks minecraft:water`), however deep, on soil, sand or gravel (TFC's
//!   `bush_plantable_on` or `sea_bush_plantable_on`). It holds the water.
//!
//! Every one checks the climate (temperature, groundwater, forest density) first, before
//! `in_square` picks its column: so at the chunk's corner column, and, with no heightmap
//! step yet, at the bottom of the world (y -64), so never cooled for height (as the wild
//! crops are: see [`crate::crops`]). Then its column, then the rarity.
//!
//! Every bush goes in with the `healthy` lifecycle: TFC changes it to suit the month when
//! the block is next ticked. The engine draws it by the month (see the engine's
//! `blocks::plants::bush_lifecycle`), so that isn't kept.
//!
//! Departures:
//!
//! - Each bush has its own random numbers ([`berry_rng`]), run after the flowers.
//! - `SpreadingBushFeature` draws a stack's height only if its bottom fits, and each
//!   cane's direction only for a bush that goes in. Here, the feature is worked out
//!   against the terrain ([`Ground`]) when the chunk's features are, so the numbers come
//!   out in the same order, but trees, plants and boulders aren't seen then: they're
//!   checked again when the blocks go in ([`Condition::SpreadingBush`],
//!   [`Condition::Cane`]). Past the chunk's edge only the terrain's shape is known, so a
//!   stack there stands on any solid block.
//! - The world surface is the terrain's, not the trees' tops (as for every plant here).
//!
//! Must not depend on the engine.

use crate::{
    direction::Direction,
    features::{Condition, Ground, Placement, Placements, Step, soil, worldgen_replaceable},
    fill::{MIN_Y, TerrainBlock},
    plants::PlantClimate,
    rng::Rng,
    surface::ChunkClimate,
    trees::forest::{ForestType, temperature_at},
};

pub use crate::plants::table::BerryBush;

/// How a berry bush grows, and so how its feature places it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BushKind {
    /// A stack of bushes with canes (TFC's `SpreadingBushBlock`, `tfc:spreading_bush`).
    Spreading,
    /// A single bush on dry land (`StationaryBerryBushBlock`, `simple_block`).
    Stationary,
    /// A single bush under fresh water (`WaterloggedBerryBushBlock`,
    /// `tfc:block_with_fluid`): the cranberry.
    Waterlogged,
}

/// Where and how often a bush grows: TFC's placed feature for it (rarity, climate) and,
/// for patches, the configured feature (a random patch of tries).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BushPatch {
    /// One chunk in this many tries the bush at all.
    pub rarity: u32,
    /// How many bushes (or stacks of them) it tries to place.
    pub tries: u32,
    /// How far from the centre they land, on x and z, at most.
    pub spread: u32,
    /// The climate at the centre.
    pub climate: PlantClimate,
    /// The forest density at the chunk, 0 (none) to 4 (thickest): inclusive bounds.
    pub forest: (u8, u8),
}

impl BerryBush {
    /// The bush at a stage (0 to 2: how big it's drawn).
    ///
    /// * `stage`: The stage.
    pub fn block(self, stage: u8) -> TerrainBlock {
        TerrainBlock::BerryBush(self, stage)
    }
}

/// The most bushes a spreading bush's stack has (TFC: `1 + nextInt(3)`).
pub const MAX_STACK: u32 = 3;

/// Salt for the berry bushes' random numbers.
const BERRY_SALT: u64 = 0x6265_7272_6965_7321; // "berries!"

/// A chunk's random numbers for its berry bushes.
///
/// * `seed`: The world seed.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
pub fn berry_rng(seed: u64, chunk_x: i32, chunk_z: i32) -> Rng {
    Rng::from_parts(&[
        seed,
        BERRY_SALT,
        chunk_x as u32 as u64,
        chunk_z as u32 as u64,
    ])
}

/// Whether a bush of a spreading kind can stand on a block (TFC's
/// `SpreadingBushBlock.canSurvive`): soil, or a bush of the same kind that isn't at stage
/// 0 (the stack's top).
///
/// * `bush`: The bush.
/// * `below`: The block under it.
pub fn spreading_bush_survives(bush: BerryBush, below: TerrainBlock) -> bool {
    match below {
        TerrainBlock::BerryBush(other, stage) => other == bush && stage != 0,
        other => soil(other),
    }
}

/// Whether a stationary bush can go in a cell (TFC's `replaceable` and `would_survive`
/// filters): the cell is one a feature can replace with no water in it, on soil (TFC's
/// `bush_plantable_on`).
///
/// * `cell`, `fluid`: The block in the cell, and any water there.
/// * `below`: The block under it.
pub fn stationary_bush_fits(
    cell: TerrainBlock,
    fluid: Option<crate::fluid::Fluid>,
    below: TerrainBlock,
) -> bool {
    worldgen_replaceable(cell) && fluid.is_none() && soil(below)
}

/// Whether a cranberry can go in a cell (TFC's `matching_blocks minecraft:water` and
/// `would_survive_with_fluid`): plain fresh water, on soil or the sea bed's sand and
/// gravel ([`crate::features::sea_bed`]).
///
/// * `cell`: The block in the cell.
/// * `below`: The block under it.
pub fn waterlogged_bush_fits(cell: TerrainBlock, below: TerrainBlock) -> bool {
    cell == TerrainBlock::Water(crate::fluid::Fluid::Fresh)
        && (soil(below) || crate::features::sea_bed(below))
}

/// What a spreading bush's feature has put in, as it works the feature out: the blocks of
/// its stacks so far, which later tries see.
#[derive(Default)]
struct Grown {
    blocks: Vec<([i32; 3], TerrainBlock)>,
}

impl Grown {
    fn get(&self, pos: [i32; 3]) -> Option<TerrainBlock> {
        self.blocks
            .iter()
            .rev()
            .find(|(at, _)| *at == pos)
            .map(|&(_, block)| block)
    }
}

/// Whether a cell would take one of a spreading bush's blocks (TFC's
/// `isWorldgenReplaceable`), as far as the terrain and the feature's own blocks say.
fn open(ground: &impl Ground, grown: &Grown, [x, y, z]: [i32; 3]) -> bool {
    if grown.get([x, y, z]).is_some() {
        return false;
    }
    match ground.block(x, y, z) {
        Some(block) => worldgen_replaceable(block),
        None => !ground.solid(x, y, z) && !ground.water(x, y, z),
    }
}

/// Whether the bottom of a spreading bush's stack can stand at a cell (TFC's
/// `canSurvive`, and not on the same bush), as far as the terrain and the feature's own
/// blocks say. Past the chunk's edge, any solid block counts as soil.
fn footing(ground: &impl Ground, grown: &Grown, [x, y, z]: [i32; 3]) -> bool {
    // On a bush of its own (the same kind, so not to be stood on) or a cane: no.
    if grown.get([x, y - 1, z]).is_some() {
        return false;
    }
    match ground.block(x, y - 1, z) {
        Some(block) => soil(block),
        None => ground.solid(x, y - 1, z) && !ground.water(x, y - 1, z),
    }
}

/// One spreading bush feature (TFC's `SpreadingBushFeature.place`), worked out against
/// the terrain: five tries around `origin`, each a stack of bushes with canes beside all
/// but the top one. Every block becomes a [`Step::SurfaceDecoration`] placement, checked
/// again as it goes in.
///
/// * `out`: Where the blocks go.
/// * `ground`: The terrain around the chunk.
/// * `bush`: The bush.
/// * `origin`: The feature's position (the world surface at its column), `[x, y, z]`.
/// * `rng`: The bush's random numbers.
///
/// Returns how many blocks it placed.
fn place_spreading(
    out: &mut Placements,
    ground: &impl Ground,
    bush: BerryBush,
    [x, y, z]: [i32; 3],
    rng: &mut Rng,
) -> usize {
    let mut grown = Grown::default();
    for _ in 0..5 {
        let dx = rng.below(3) as i32 - rng.below(3) as i32;
        let dy = rng.below(2) as i32 - rng.below(2) as i32;
        let dz = rng.below(3) as i32 - rng.below(3) as i32;
        let mut cursor = [x + dx, y + dy, z + dz];
        if !footing(ground, &grown, cursor) {
            continue;
        }
        let height = 1 + rng.below(MAX_STACK);
        for i in 0..height {
            if !open(ground, &grown, cursor) {
                break;
            }
            let stage = (height - i - 1) as u8;
            grown.blocks.push((cursor, bush.block(stage)));
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos: cursor,
                    block: bush.block(stage),
                    condition: Condition::SpreadingBush,
                },
            );
            let facing = Direction::HORIZONTAL[rng.below(4) as usize];
            let beside = facing.step(cursor);
            if stage > 0 && open(ground, &grown, beside) {
                let cane = TerrainBlock::Cane(bush, facing);
                grown.blocks.push((beside, cane));
                out.push(
                    Step::SurfaceDecoration,
                    Placement {
                        pos: beside,
                        block: cane,
                        condition: Condition::Cane,
                    },
                );
            }
            cursor[1] += 1;
        }
    }
    grown.blocks.len()
}

/// A chunk's berry bushes: each of TFC's `berry_bushes` features in its order.
///
/// For each bush: a random column; if the climate there and the chunk's forest density
/// suit it and a one in `rarity` chance comes up, the bush's feature: a spreading bush's
/// stacks from there, at the height of the world surface at the chunk's corner
/// ([`Ground::world_surface`]: see the module docs), or a patch of
/// `tries` bushes up to `spread` blocks away on x and z (as Minecraft's `random_patch`
/// scatters them), each on its own column's surface (or bed, for the cranberry).
///
/// * `out`: Where the bushes go.
/// * `ground`: The terrain around the chunk.
/// * `chunk`: Its position, in chunks.
/// * `forest`: Its forest type.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers for berry bushes ([`berry_rng`]).
///
/// Returns how many blocks (spreading bushes) and tries (patches) it placed.
pub fn place_berry_bushes(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    forest: ForestType,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let (x0, z0) = (16 * chunk_x, 16 * chunk_z);
    let density = forest.stats().density;
    let mut placed = 0;
    for bush in BerryBush::ALL {
        let patch = bush.patch();
        // `tfc:climate` comes first in every one of them (see the module docs).
        let column = climate.at(x0, z0);
        if !(patch.forest.0..=patch.forest.1).contains(&density)
            || !patch.climate.fits(
                temperature_at(MIN_Y, column.temperature),
                column.average_groundwater(),
                column.rain_variance,
            )
        {
            continue;
        }
        let (x, z) = (x0 + rng.below(16) as i32, z0 + rng.below(16) as i32);
        if rng.below(patch.rarity) != 0 {
            continue;
        }
        match bush.kind() {
            BushKind::Spreading => {
                // `heightmap` before `in_square`: the corner column's height.
                let origin = [x, ground.world_surface(x0, z0), z];
                placed += place_spreading(out, ground, bush, origin, rng);
            }
            BushKind::Stationary | BushKind::Waterlogged => {
                let condition = match bush.kind() {
                    BushKind::Waterlogged => Condition::WaterloggedBush,
                    _ => Condition::StationaryBush,
                };
                for _ in 0..patch.tries {
                    let mut spread =
                        |reach: u32| rng.below(reach + 1) as i32 - rng.below(reach + 1) as i32;
                    let (dx, _dy, dz) = (spread(patch.spread), spread(1), spread(patch.spread));
                    out.push(
                        Step::SurfaceDecoration,
                        Placement {
                            pos: [x + dx, 0, z + dz],
                            block: bush.block(0),
                            condition,
                        },
                    );
                }
                placed += patch.tries as usize;
            }
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        features::apply, fill::TerrainChunk, fluid::Fluid, rock::Rock, surface::ColumnClimate,
    };
    use std::collections::HashSet;

    /// The ground's top, everywhere: grass at y 63 (TFC).
    const TOP: i32 = 63;

    fn cell(y: i32) -> usize {
        (y - MIN_Y) as usize
    }

    /// Flat grass at y 63, everywhere.
    fn meadow() -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set(x, cell(TOP), z, TerrainBlock::GRASS);
                chunk.set(x, cell(TOP - 1), z, TerrainBlock::DIRT);
                chunk.set_height(x, z, TOP);
            }
        }
        chunk
    }

    /// The ground the features see: one chunk, `(0, 0)`, known block by block; flat grass
    /// at y 63 everywhere else.
    struct Field<'a>(&'a TerrainChunk);

    impl Ground for Field<'_> {
        fn height(&self, _: i32, _: i32) -> i32 {
            TOP
        }
        fn solid(&self, x: i32, y: i32, z: i32) -> bool {
            match self.block(x, y, z) {
                Some(b) => !matches!(b, TerrainBlock::Air | TerrainBlock::Water(_)),
                None => y <= TOP,
            }
        }
        fn fluid(&self, x: i32, y: i32, z: i32) -> Option<Fluid> {
            match self.block(x, y, z) {
                Some(TerrainBlock::Water(fluid)) => Some(fluid),
                _ => None,
            }
        }
        fn block(&self, x: i32, y: i32, z: i32) -> Option<TerrainBlock> {
            ((0..16).contains(&x) && (0..16).contains(&z))
                .then(|| self.0.get(x as usize, cell(y), z as usize))
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Granite
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            64.0
        }
    }

    /// Every bush and cane in a chunk: `(x, y, z, block)`.
    fn bushes_in(chunk: &TerrainChunk) -> Vec<(usize, i32, usize, TerrainBlock)> {
        let mut found = vec![];
        for z in 0..16 {
            for x in 0..16 {
                for y in TOP..TOP + 6 {
                    let block = chunk.get(x, cell(y), z);
                    if matches!(block, TerrainBlock::BerryBush(..) | TerrainBlock::Cane(..)) {
                        found.push((x, y, z, block));
                    }
                }
            }
        }
        found
    }

    #[test]
    fn the_spreading_bushes_come_first_then_the_patches_then_the_cranberry() {
        let kinds: Vec<BushKind> = BerryBush::ALL.iter().map(|b| b.kind()).collect();
        assert_eq!(kinds[..4], [BushKind::Spreading; 4]);
        assert_eq!(kinds[4..10], [BushKind::Stationary; 6]);
        assert_eq!(kinds[10], BushKind::Waterlogged);
        assert_eq!(BerryBush::Cranberry.patch().rarity, 5);
        assert_eq!(BerryBush::Blackberry.patch().tries, 5);
        assert_eq!(BerryBush::Strawberry.patch().spread, 4);
    }

    #[test]
    fn a_spreading_bush_stacks_up_with_canes_beside_all_but_its_top() {
        let mut stacks = 0;
        for seed in 0..40 {
            let mut chunk = meadow();
            let mut out = Placements::new(0, 0);
            let origin = [8, TOP + 1, 8];
            let mut rng = Rng::new(seed);
            let placed = place_spreading(
                &mut out,
                &Field(&chunk),
                BerryBush::Blackberry,
                origin,
                &mut rng,
            );
            assert_eq!(
                apply(&mut chunk, 0, 0, &[&out]),
                placed,
                "nothing was in the way"
            );
            for (x, y, z, block) in bushes_in(&chunk) {
                match block {
                    TerrainBlock::BerryBush(bush, stage) => {
                        assert_eq!(bush, BerryBush::Blackberry);
                        let below = chunk.get(x, cell(y - 1), z);
                        assert!(spreading_bush_survives(bush, below), "{below:?}");
                        // The stage counts down to 0 at the stack's top, unless an earlier
                        // stack's cane cut it short (as in TFC).
                        let above = chunk.get(x, cell(y + 1), z);
                        match above {
                            TerrainBlock::BerryBush(_, up) => assert_eq!(up + 1, stage),
                            TerrainBlock::Air => assert_eq!(stage, 0),
                            other => assert!(matches!(other, TerrainBlock::Cane(..)), "{other:?}"),
                        }
                        if stage == 2 {
                            stacks += 1;
                        }
                    }
                    TerrainBlock::Cane(bush, facing) => {
                        let [bx, by, bz] = facing.opposite().step([x as i32, y, z as i32]);
                        let behind = chunk.get(bx as usize, cell(by), bz as usize);
                        assert!(
                            matches!(behind, TerrainBlock::BerryBush(b, s) if b == bush && s > 0),
                            "a cane grows out of a bush below its stack's top: {behind:?}"
                        );
                    }
                    _ => unreachable!(),
                }
            }
        }
        assert!(stacks > 0, "some stacks are three tall");
    }

    #[test]
    fn a_spreading_bush_never_starts_on_its_own_stack_top_or_in_the_air() {
        assert!(spreading_bush_survives(
            BerryBush::Raspberry,
            TerrainBlock::GRASS
        ));
        assert!(spreading_bush_survives(
            BerryBush::Raspberry,
            BerryBush::Raspberry.block(1)
        ));
        assert!(!spreading_bush_survives(
            BerryBush::Raspberry,
            BerryBush::Raspberry.block(0)
        ));
        assert!(!spreading_bush_survives(
            BerryBush::Raspberry,
            BerryBush::Blueberry.block(2)
        ));
        assert!(!spreading_bush_survives(
            BerryBush::Raspberry,
            TerrainBlock::Air
        ));
        assert!(!spreading_bush_survives(
            BerryBush::Raspberry,
            TerrainBlock::Sand
        ));
    }

    #[test]
    fn a_stack_whose_bottom_is_taken_by_then_does_not_go_in() {
        // Worked out on bare ground, then a tree's trunk takes the column: none of the
        // stack goes in, and no cane hangs off nothing.
        let mut chunk = meadow();
        let mut out = Placements::new(0, 0);
        place_spreading(
            &mut out,
            &Field(&chunk),
            BerryBush::Elderberry,
            [8, TOP + 1, 8],
            &mut Rng::new(3),
        );
        let columns: HashSet<(i32, i32)> = out
            .step(Step::SurfaceDecoration)
            .iter()
            .filter(|p| p.condition == Condition::SpreadingBush)
            .map(|p| (p.pos[0], p.pos[2]))
            .collect();
        let log = TerrainBlock::Wood(
            crate::wood::Wood::Oak,
            crate::wood::WoodPart::Log(crate::wood::Axis::Y),
        );
        for &(x, z) in &columns {
            for y in TOP + 1..TOP + 8 {
                chunk.set(x as usize, cell(y), z as usize, log);
            }
        }
        apply(&mut chunk, 0, 0, &[&out]);
        assert!(bushes_in(&chunk).is_empty());
    }

    #[test]
    fn a_stationary_bush_grows_on_soil_in_air_but_not_in_water_or_on_sand() {
        let grass = TerrainBlock::GRASS;
        assert!(stationary_bush_fits(TerrainBlock::Air, None, grass));
        assert!(stationary_bush_fits(
            TerrainBlock::Plant(crate::plants::Plant::Dandelion),
            None,
            grass
        ));
        assert!(!stationary_bush_fits(
            TerrainBlock::Plant(crate::plants::Plant::Goldenrod),
            Some(Fluid::Fresh),
            grass
        ));
        assert!(!stationary_bush_fits(
            TerrainBlock::Air,
            None,
            TerrainBlock::Sand
        ));
        assert!(!stationary_bush_fits(
            TerrainBlock::Water(Fluid::Fresh),
            None,
            grass
        ));
    }

    #[test]
    fn a_cranberry_grows_under_fresh_water_holding_it_but_not_in_salt_water() {
        let mut chunk = meadow();
        // A pond two deep at (3, 3), a salt one at (5, 5).
        for (x, water) in [(3, Fluid::Fresh), (5, Fluid::Salt)] {
            chunk.set(x, cell(TOP), x, TerrainBlock::Sand);
            chunk.set(x, cell(TOP + 1), x, TerrainBlock::Water(water));
            chunk.set(x, cell(TOP + 2), x, TerrainBlock::Water(water));
            chunk.set_height(x, x, TOP);
        }
        let mut out = Placements::new(0, 0);
        for at in [3, 5, 8] {
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos: [at, 0, at],
                    block: BerryBush::Cranberry.block(0),
                    condition: Condition::WaterloggedBush,
                },
            );
        }
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), 1);
        let bush = BerryBush::Cranberry.block(0);
        assert_eq!(chunk.get(3, cell(TOP + 1), 3), bush);
        assert_eq!(chunk.fluid(3, cell(TOP + 1), 3), Some(Fluid::Fresh));
        assert!(bush.can_hold(Fluid::Fresh));
        assert!(!BerryBush::Snowberry.block(0).can_hold(Fluid::Fresh));
    }

    #[test]
    fn a_flower_gives_way_to_a_bush_but_a_tall_grass_does_not() {
        use crate::plants::{Half, Plant, TallPlant};
        assert!(worldgen_replaceable(TerrainBlock::Plant(Plant::Poppy)));
        assert!(worldgen_replaceable(TerrainBlock::TallPlant(
            TallPlant::Rose,
            Half::Lower
        )));
        assert!(!worldgen_replaceable(TerrainBlock::Plant(Plant::LadyFern)));
        assert!(!worldgen_replaceable(TerrainBlock::TallPlant(
            TallPlant::TallFescueGrass,
            Half::Lower
        )));
    }

    /// Which bushes a 40x40-chunk flat land of one climate and forest grows.
    fn bushes_grown(temperature: f32, rainfall: f32, forest: ForestType) -> HashSet<BerryBush> {
        let climate = ChunkClimate::uniform(ColumnClimate {
            temperature,
            rainfall,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        });
        let chunk = meadow();
        let mut seen = HashSet::new();
        for cx in 0..40 {
            for cz in 0..40 {
                let mut out = Placements::new(cx, cz);
                place_berry_bushes(
                    &mut out,
                    &Field(&chunk),
                    (cx, cz),
                    forest,
                    &climate,
                    &mut berry_rng(7, cx, cz),
                );
                seen.extend(out.step(Step::SurfaceDecoration).iter().filter_map(
                    |p| match p.block {
                        TerrainBlock::BerryBush(bush, _) | TerrainBlock::Cane(bush, _) => {
                            Some(bush)
                        }
                        _ => None,
                    },
                ));
            }
        }
        seen
    }

    #[test]
    fn spreading_bushes_grow_in_the_open_and_patches_in_the_woods() {
        // 10 °C, 300 mm: blackberry, raspberry and elderberry fit, blueberry is too warm.
        let open = bushes_grown(10.0, 300.0, ForestType::Grassland);
        assert_eq!(
            open,
            HashSet::from([
                BerryBush::Blackberry,
                BerryBush::Raspberry,
                BerryBush::Elderberry
            ])
        );
        // In an edge forest (density 2), both: gooseberries and strawberries too.
        let edge = bushes_grown(10.0, 300.0, ForestType::EdgeDiverse);
        for bush in [
            BerryBush::Blackberry,
            BerryBush::Gooseberry,
            BerryBush::Strawberry,
        ] {
            assert!(edge.contains(&bush), "{bush:?}");
        }
        assert!(!edge.contains(&BerryBush::Bunchberry), "too warm");
        // A thick forest only the patches.
        let thick = bushes_grown(0.0, 450.0, ForestType::PrimaryDiverse);
        assert!(thick.contains(&BerryBush::Cranberry));
        assert!(thick.iter().all(|b| b.kind() != BushKind::Spreading));
    }

    #[test]
    fn a_bush_grows_only_within_its_temperatures_at_sea_level() {
        // Read at the bottom of the world, so the column's sea level temperature as it is.
        assert_eq!(temperature_at(MIN_Y, 15.0), 15.0);
        // 15 °C: past the raspberry's 14, within the blackberry's 19.4.
        let grown = bushes_grown(15.0, 300.0, ForestType::Grassland);
        assert!(!grown.contains(&BerryBush::Raspberry));
        assert!(grown.contains(&BerryBush::Blackberry));
    }
}
