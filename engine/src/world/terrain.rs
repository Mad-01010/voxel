//! Turning worldgen's chunks into the engine's, and the hand-made test terrain the
//! lighting tests use.

use worldgen::fill::{ChunkGenerator, TerrainBlock, TerrainChunk};

use crate::{
    blocks::BlockId,
    world::chunk::{CHUNK_X, CHUNK_Y, CHUNK_Z, Chunk, ChunkPos},
};

/// The engine block for a worldgen block.
///
/// * `block`: What worldgen put in the cell.
fn block_from_terrain(block: TerrainBlock) -> BlockId {
    match block {
        TerrainBlock::Air => BlockId::Air,
        TerrainBlock::Stone => BlockId::Stone,
        TerrainBlock::Soil(block, soil) => BlockId::Soil(block, soil),
        TerrainBlock::Sand => BlockId::Sand,
        TerrainBlock::Gravel => BlockId::Gravel,
        TerrainBlock::Water(fluid) => BlockId::Water(fluid),
        TerrainBlock::Lava => BlockId::Lava,
        TerrainBlock::Snow => BlockId::Snow,
        TerrainBlock::Ice => BlockId::Ice,
        TerrainBlock::SeaIce => BlockId::SeaIce,
        TerrainBlock::YellowSand => BlockId::YellowSand,
        TerrainBlock::RedSand => BlockId::RedSand,
        TerrainBlock::BrownSand => BlockId::BrownSand,
        TerrainBlock::WhiteSand => BlockId::WhiteSand,
        TerrainBlock::PinkSand => BlockId::PinkSand,
        TerrainBlock::BlackSand => BlockId::BlackSand,
        TerrainBlock::GreenSand => BlockId::GreenSand,
        TerrainBlock::YellowSandstone => BlockId::YellowSandstone,
        TerrainBlock::RedSandstone => BlockId::RedSandstone,
        TerrainBlock::BrownSandstone => BlockId::BrownSandstone,
        TerrainBlock::WhiteSandstone => BlockId::WhiteSandstone,
        TerrainBlock::PinkSandstone => BlockId::PinkSandstone,
        TerrainBlock::BlackSandstone => BlockId::BlackSandstone,
        TerrainBlock::GreenSandstone => BlockId::GreenSandstone,
        TerrainBlock::DryMud => BlockId::DryMud,
        TerrainBlock::SaltedEarth => BlockId::SaltedEarth,
        TerrainBlock::Peat => BlockId::Peat,
        TerrainBlock::PeatGrass => BlockId::PeatGrass,
        TerrainBlock::Kaolin(kaolin) => BlockId::Kaolin(kaolin),
        TerrainBlock::PowderSnow => BlockId::PowderSnow,
        TerrainBlock::Rock(rock, form) => BlockId::Rock(rock, form),
        TerrainBlock::BituminousCoal => BlockId::BituminousCoal,
        TerrainBlock::Lignite => BlockId::Lignite,
        TerrainBlock::Calcite(spike) => BlockId::Calcite(spike),
        TerrainBlock::Icicle(spike) => BlockId::Icicle(spike),
        TerrainBlock::Wood(wood, part) => BlockId::Wood(wood, part),
        TerrainBlock::FallenLeaves(wood, layers) => BlockId::FallenLeaves(wood, layers),
        TerrainBlock::Krummholz(wood, tip) => BlockId::Krummholz(wood, tip),
        TerrainBlock::Stick(shape) => BlockId::Stick(shape),
        TerrainBlock::Pinecone => BlockId::Pinecone,
        TerrainBlock::TreeRoots => BlockId::TreeRoots,
        TerrainBlock::ShortGrass(species, height) => BlockId::ShortGrass(species, height),
        TerrainBlock::Plant(plant) => BlockId::Plant(plant),
        TerrainBlock::TallPlant(plant, half) => BlockId::TallPlant(plant, half),
        TerrainBlock::Crop(crop, half) => BlockId::Crop(crop, half),
        TerrainBlock::BerryBush(bush, stage) => BlockId::BerryBush(bush, stage),
        TerrainBlock::Cane(bush, facing) => BlockId::Cane(bush, facing),
        TerrainBlock::FruitBranch(tree, joins) => BlockId::FruitBranch(tree, joins),
        TerrainBlock::FruitLeaves(tree) => BlockId::FruitLeaves(tree),
        TerrainBlock::Banana(stage) => BlockId::Banana(stage),
        TerrainBlock::SmallOre(metal) => BlockId::SmallOre(metal),
        TerrainBlock::Kelp(kelp, part) => BlockId::Kelp(kelp, part),
        TerrainBlock::ColumnPlant(plant, part) => BlockId::ColumnPlant(plant, part),
        TerrainBlock::Vines(sides) => BlockId::Vines(sides),
        TerrainBlock::Saguaro(joins) => BlockId::Saguaro(joins),
        TerrainBlock::SaguaroFruit => BlockId::SaguaroFruit,
        TerrainBlock::Bamboo(kind, leaves) => BlockId::Bamboo(kind, leaves),
        TerrainBlock::HydrothermalVent => BlockId::HydrothermalVent,
        TerrainBlock::Groundcover(item) => BlockId::Groundcover(item),
        TerrainBlock::Creeping(plant, faces) => BlockId::Creeping(plant, faces),
        TerrainBlock::Rotatable(plant, facing) => BlockId::Rotatable(plant, facing),
        TerrainBlock::GiantKelp(joins) => BlockId::GiantKelp(joins),
        TerrainBlock::GiantKelpFlower(facing, age) => BlockId::GiantKelpFlower(facing, age),
        TerrainBlock::CoralBlock(coral) => BlockId::CoralBlock(coral),
        TerrainBlock::Coral(coral, form) => BlockId::Coral(coral, form),
    }
}

/// Copies worldgen's chunk into an engine chunk: its blocks, the water its blocks hold
/// (waterlogged small ore on a sea floor, say), and each column's climate. Both lay
/// blocks out x fastest, then y, then z, so this walks both in memory order.
///
/// * `terrain`: The generated chunk.
pub(crate) fn chunk_from_terrain(terrain: &TerrainChunk) -> Chunk {
    let mut chunk = Chunk::new();
    for z in 0..CHUNK_Z {
        for y in 0..CHUNK_Y {
            for x in 0..CHUNK_X {
                chunk.set(x, y, z, block_from_terrain(terrain.get(x, y, z)));
            }
        }
        for x in 0..CHUNK_X {
            chunk.set_climate(x, z, terrain.climate(x, z));
        }
    }
    for ([x, y, z], fluid) in terrain.waterlogged() {
        let held = chunk.set_fluid(x, y, z, Some(fluid));
        debug_assert!(
            held,
            "worldgen waterlogged a block the engine can't: {terrain_block:?}",
            terrain_block = terrain.get(x, y, z)
        );
    }
    for [x, y, z] in terrain.waking_fluids() {
        chunk.wake_fluid(x, y, z);
    }
    chunk
}

/// Generates one chunk of terrain with the TFC-style world generator.
///
/// The world is one chunk tall, so only chunks at y = 0 have terrain; any other
/// height comes back as all air. Local y 0 is TFC's y = -64 (`worldgen::fill::MIN_Y`),
/// so TFC's sea level of 63 is engine y = 127.
///
/// * `generator`: The world's generator, shared between threads.
/// * `pos`: The chunk to generate.
///
/// Returns the chunk's blocks. Its light isn't computed here: a new chunk starts dark
/// and is lit by a relight after it's inserted.
pub fn generate_chunk(generator: &ChunkGenerator, pos: ChunkPos) -> Chunk {
    if pos[1] != 0 {
        return Chunk::new();
    }
    chunk_from_terrain(&generator.generate(pos[0], pos[2]))
}

// ---- test terrain ----
//
// The old hand-made terrain, kept for the lighting tests: they need fixed shapes (a
// dark tunnel, a lit shaft, a shaded overhang) that don't change with worldgen.

/// Deterministic per-column decision, from world coordinates only, so every chunk
/// agrees about it and regeneration gives the same lamps.
///
/// * `world_x`, `world_z`: The column, in world coordinates.
///
/// Returns whether this column gets a lamp on its surface.
#[cfg(test)]
fn is_lamp_column(world_x: i32, world_z: i32) -> bool {
    // One guaranteed lamp on a chunk border (x = 15 | 16) near spawn.
    if (world_x, world_z) == (15, 8) {
        return true;
    }
    let h = (world_x as u32).wrapping_mul(73856093) ^ (world_z as u32).wrapping_mul(19349663);
    h.is_multiple_of(97) // roughly 1 column in 97: about 2 or 3 lamps per chunk
}

/// The terrain's average height, in blocks.
#[cfg(test)]
const BASE_HEIGHT: f32 = 64.0;
/// Height of the test overhang's slab: above the tallest terrain (about 81).
#[cfg(test)]
const SLAB_Y: usize = 96;

/// Test-only terrain from world coordinates: a sine/cosine heightmap with
/// grass on top, dirt below it, stone deeper, and the occasional lamp on the surface.
///
/// For testing sky light, every chunk also gets the same three features (by local
/// coordinates, so they repeat across the grid):
///  - a tunnel running along x through the terrain, which is dark inside,
///  - a skylight shaft from the tunnel up to open air, where sky light pours in,
///  - a stone slab on a pillar: an overhang with a shaded pocket under it.
///
/// * `_seed`: The world seed. Not used yet: the terrain is a fixed formula.
/// * `pos`: The chunk to generate.
///
/// Returns the chunk's blocks. Its light isn't computed here: a new chunk starts dark
/// and is lit by a relight after it's inserted.
#[cfg(test)]
pub fn test_chunk(_seed: u64, pos: ChunkPos) -> Chunk {
    let mut chunk = Chunk::new();
    for z in 0..CHUNK_Z {
        for x in 0..CHUNK_X {
            let world_x = pos[0] * CHUNK_X as i32 + x as i32;
            let world_z = pos[2] * CHUNK_Z as i32 + z as i32;
            let height = (BASE_HEIGHT
                + 8.0 * (world_x as f32 * 0.05).sin()
                + 6.0 * (world_z as f32 * 0.04).cos()
                + 3.0 * ((world_x + world_z) as f32 * 0.13).sin()) as i32;
            for y in 0..CHUNK_Y {
                let wy = pos[1] * CHUNK_Y as i32 + y as i32;
                let depth = height - 1 - wy; // 0 = the surface block
                let block = match depth {
                    i32::MIN..=-1 => continue, // above the surface: air
                    0 => BlockId::GRASS,
                    1..=3 => BlockId::DIRT,
                    _ => BlockId::Stone,
                };
                chunk.set(x, y, z, block);
            }

            // Tunnel: 3 high, 4 wide, running the full width of the chunk along x.
            if (6..=9).contains(&z) {
                for y in 3..=5 {
                    chunk.set(x, y, z, BlockId::Air);
                }
            }
            // Skylight shaft: from the tunnel's roof straight up to the top.
            if (12..=13).contains(&x) && (7..=8).contains(&z) {
                for y in 3..CHUNK_Y {
                    chunk.set(x, y, z, BlockId::Air);
                }
            }

            // A lamp on top of the surface block, if this column has one AND that
            // height falls inside this chunk (it won't for the chunks above/below).
            // Not over a carved-out column, where there's nothing to stand on.
            if is_lamp_column(world_x, world_z) {
                let lamp_y = height - pos[1] * CHUNK_Y as i32; // local y of the air cell
                if (1..CHUNK_Y as i32).contains(&lamp_y)
                    && chunk.get(x, lamp_y as usize - 1, z) != Some(BlockId::Air)
                {
                    chunk.set(x, lamp_y as usize, z, BlockId::Lamp);
                }
            }
        }
    }

    // The overhang: an 8x8 slab at y = 13, held up by a pillar at one corner.
    // Added last so it overwrites whatever terrain is there.
    for z in 2..=9 {
        for x in 2..=9 {
            chunk.set(x, SLAB_Y, z, BlockId::Stone);
        }
    }
    for y in 0..=SLAB_Y {
        chunk.set(2, y, 2, BlockId::Stone);
    }
    chunk
}

#[cfg(test)]
mod tests {
    use super::*;
    use worldgen::fluid::Fluid;

    #[test]
    fn water_held_by_worldgen_blocks_is_kept() {
        use worldgen::{fill::TerrainChunk, ore::Metal};
        let mut terrain = TerrainChunk::new();
        terrain.set_waterlogged(
            3,
            120,
            5,
            TerrainBlock::SmallOre(Metal::Hematite),
            Fluid::Salt,
        );
        terrain.set(4, 120, 5, TerrainBlock::Water(Fluid::Fresh));
        let chunk = chunk_from_terrain(&terrain);
        assert_eq!(
            chunk.get(3, 120, 5),
            Some(BlockId::SmallOre(Metal::Hematite))
        );
        assert_eq!(chunk.fluid(3, 120, 5), Some(Fluid::Salt));
        assert_eq!(chunk.fluid(4, 120, 5), Some(Fluid::Fresh), "plain water");
        assert_eq!(chunk.waterlogged_count(), 1);
    }

    #[test]
    fn a_generated_sea_floor_has_waterlogged_ore() {
        // Seed 42's chunk (-6, -5): see worldgen's
        // `veins_put_small_ore_holding_water_on_a_shallow_sea_floor`. (Seaweed holds the
        // sea's water there too.)
        let chunk = generate_chunk(&ChunkGenerator::new(42), [-6, 0, -5]);
        let ore = chunk
            .waterlogged()
            .filter(|&([x, y, z], _)| matches!(chunk.get(x, y, z), Some(BlockId::SmallOre(_))))
            .count();
        assert!(ore > 0);
    }

    #[test]
    fn the_test_terrains_border_lamp_is_on_the_surface() {
        let c = test_chunk(0, [0, 0, 0]);
        let lamps: Vec<usize> = (0..CHUNK_Y)
            .filter(|&y| c.get(15, y, 8) == Some(BlockId::Lamp))
            .collect();
        assert_eq!(lamps.len(), 1);
        assert_eq!(c.get(15, lamps[0] - 1, 8), Some(BlockId::GRASS));
    }

    #[test]
    fn generated_chunks_keep_worldgens_climate() {
        let generator = ChunkGenerator::new(42);
        let terrain = generator.generate_proto(2, -3);
        let chunk = chunk_from_terrain(&terrain);
        assert_eq!(chunk.climate(4, 11), terrain.climate(4, 11));
    }

    #[test]
    fn every_terrain_block_maps_to_the_block_of_the_same_name() {
        use worldgen::fill::TerrainBlock as T;
        let all = [
            T::Air,
            T::Stone,
            T::DIRT,
            T::GRASS,
            T::Sand,
            T::Gravel,
            T::Water(Fluid::Fresh),
            T::Water(Fluid::Salt),
            T::Water(Fluid::Spring),
            T::Snow,
            T::Ice,
            T::SeaIce,
            T::HydrothermalVent,
        ];
        for t in all {
            assert_eq!(format!("{t:?}"), format!("{:?}", block_from_terrain(t)));
        }
    }

    #[test]
    fn generated_chunk_copies_worldgen_exactly() {
        let generator = ChunkGenerator::new(42);
        let terrain = generator.generate(2, -3);
        let chunk = generate_chunk(&generator, [2, 0, -3]);
        for z in 0..CHUNK_Z {
            for y in 0..CHUNK_Y {
                for x in 0..CHUNK_X {
                    assert_eq!(
                        chunk.get(x, y, z),
                        Some(block_from_terrain(terrain.get(x, y, z)))
                    );
                }
            }
        }
    }

    #[test]
    fn chunks_off_the_y0_layer_are_empty() {
        let generator = ChunkGenerator::new(42);
        let chunk = generate_chunk(&generator, [0, 1, 0]);
        assert_eq!(chunk.get(5, 5, 5), Some(BlockId::Air));
    }

    #[test]
    fn generation_is_deterministic() {
        let generator = ChunkGenerator::new(42);
        let a = generate_chunk(&generator, [3, 0, -2]);
        let b = generate_chunk(&ChunkGenerator::new(42), [3, 0, -2]);
        for z in 0..CHUNK_Z {
            for y in 0..CHUNK_Y {
                for x in 0..CHUNK_X {
                    assert_eq!(a.get(x, y, z), b.get(x, y, z), "({x}, {y}, {z})");
                }
            }
        }
    }

    #[test]
    fn sea_level_lands_at_engine_y_127() {
        // Every column whose ground is below the sea has water (salt or fresh, plain or
        // held by a plant) up to local y 126 (TFC y 62), and none at 127 (TFC y 63, sea
        // level: air, or a plant floating on the water). Caves can open air anywhere on
        // land, so only the sea's columns are checked.
        let generator = ChunkGenerator::new(42);
        let mut checked = 0;
        for (cx, cz) in [(0, 0), (-20, 13), (40, -7), (-10, 0)] {
            let terrain = generator.generate_proto(cx, cz);
            let chunk = generate_chunk(&generator, [cx, 0, cz]);
            for z in 0..CHUNK_Z {
                for x in 0..CHUNK_X {
                    if terrain.height(x, z) < 62 {
                        let at = format!("chunk ({cx}, {cz}) column ({x}, {z})");
                        assert!(chunk.fluid(x, 126, z).is_some(), "{at}");
                        assert_eq!(chunk.fluid(x, 127, z), None, "{at}");
                        checked += 1;
                    }
                }
            }
        }
        assert!(
            checked > 0,
            "none of these chunks reach the sea: pick others"
        );
    }
}
