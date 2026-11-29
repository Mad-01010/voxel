//! Stage 4: turns heights into blocks. For each column: the blended height, a surface
//! (what the top few blocks are made of, from the strongest biome), then stone below,
//! water up to sea level, and air above.
//!
//! A simple version of TFC's `ChunkHeightFiller` plus its surface builders. Still to
//! come: shores clamped to the tide line, rivers, volcanoes, caves, aquifers, rock layers.
//!
//! **Coordinates.** Everything here uses TFC's world y: the world runs from [`MIN_Y`]
//! (-64) up to 319, and sea level is 63. The engine stores local y 0..384, so local y 0
//! is TFC y -64. Convert with `local_y as i32 + MIN_Y`.
//!
//! Which blocks make up the surface is decided in [`crate::surface`].

use std::sync::Arc;

use crate::{
    biome::Biome,
    biome_noise::SEA_LEVEL,
    blend::{BiomeWeights, CHUNK_WIDTH, ChunkBlend, blend_chunk, chunk_biome_area},
    carvers::Carvers,
    caves::{CarvingMask, CaveNoises, carve_noise_caves},
    decoration::{Decorations, ThinSpike},
    features::{Placements, apply, neighbourhood},
    height::BiomeHeights,
    layer::{Layer, biome_stack, block_to_quart},
    litter::{StickShape, place_litter},
    loose_rocks::place_loose_rocks,
    plants::{GrassHeight, GrassSpecies, Plant, place_grasses, place_plants},
    region::RegionGenerator,
    river_carve::{ChunkRivers, RiverNoises},
    rng::Rng,
    rock::{Rock, RockForm},
    rock_layers::{ChunkRocks, RockNoises, RockPoint, rock_stack},
    shore::{Column, ShoreNoises, sample_column},
    slope::{ChunkSlope, HEIGHT_SAMPLES},
    surface::{ChunkClimate, ColumnClimate, Surface, SurfaceContext, SurfaceNoises},
    trees::forest::{ForestType, forest_stack, place_forest},
    veins::Veins,
    wood::{Layers, Wood, WoodPart},
};

/// TFC's world y of the bottom of the world (local chunk y 0).
pub const MIN_Y: i32 = -64;
/// How many blocks tall the world is. Matches the engine's `CHUNK_Y`.
pub const WORLD_HEIGHT: usize = 384;
/// The highest y that's still in the world.
pub const MAX_Y: i32 = MIN_Y + WORLD_HEIGHT as i32 - 1;
/// Sea level, as Minecraft and TFC count it: the first y *above* the water. Water fills
/// every open cell below it, so the top layer of water is at `SEA_LEVEL_Y - 1` (62).
pub const SEA_LEVEL_Y: i32 = SEA_LEVEL as i32;

/// Mixed into the world seed for the surface features' random numbers.
const FEATURES_SALT: u64 = 0x6665_6174_7572_6573; // "features"

/// What worldgen puts in a cell. The engine maps these to its own block ids, so worldgen
/// never depends on the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TerrainBlock {
    Air,
    Stone,
    Dirt,
    Grass,
    /// The local rock's sand (plain for now; per rock with rock layers).
    Sand,
    Gravel,
    Water,
    Snow,
    Ice,
    // Beach sands, by colour, and the sandstone under them.
    YellowSand,
    RedSand,
    BrownSand,
    WhiteSand,
    PinkSand,
    BlackSand,
    GreenSand,
    YellowSandstone,
    RedSandstone,
    BrownSandstone,
    WhiteSandstone,
    PinkSandstone,
    BlackSandstone,
    GreenSandstone,
    /// Wet mud: sea floors, marshes.
    Mud,
    /// Mud dried hard: dry marshes and mud flats (TFC's hardened clay).
    DryMud,
    /// Salt crust on salt flats (TFC's halite).
    SaltedEarth,
    /// Coal, in seams underground. Not in any one rock, so it's its own block.
    BituminousCoal,
    /// Softer, browner coal, in shallower seams.
    Lignite,
    /// Thin spikes of calcite hanging from cave ceilings.
    Calcite(ThinSpike),
    /// Icicles hanging from ceilings and overhangs in cold places.
    Icicle(ThinSpike),
    /// One of the 21 rocks, in one of its forms (raw stone, gravel, an ore...).
    Rock(Rock, RockForm),
    /// Part of a tree: a log, bark, leaves, or a twig on the ground.
    Wood(Wood, WoodPart),
    /// A drift of a tree's fallen leaves on the ground, some layers deep.
    FallenLeaves(Wood, Layers),
    /// A stick lying on the forest floor, in one of four shapes.
    Stick(StickShape),
    /// A pinecone on the floor of a cold forest.
    Pinecone,
    /// A tuft of one of TFC's short grasses, at one of four heights.
    ShortGrass(GrassSpecies, GrassHeight),
    /// A flower, fern or shrub (see [`crate::plants::place_plants`]).
    Plant(Plant),
}

/// The block at world y `y`, in a column whose top solid block is at `height`.
///
/// - Above the ground (`y > height`): `Water` below [`SEA_LEVEL_Y`] (so up to 62),
///   `Air` from there up.
/// - At the ground (`y == height`): `surface.top`.
/// - The next `surface.depth - 1` blocks down: `surface.under`.
/// - The next `surface.subsoil_depth` blocks: `surface.subsoil`.
/// - Below that: `Stone`, a stand-in that `generate` swaps for the rock layers' rock.
///
/// For example, with `height = 70` and grass on dirt to depth 4 with 2 of gravel under
/// it: 70 is grass, 67 to 69 are dirt, 65 and 66 are gravel, and 64 and below are stone.
pub fn block_at(y: i32, height: i32, surface: Surface) -> TerrainBlock {
    if y > height {
        if y < SEA_LEVEL_Y {
            TerrainBlock::Water
        } else {
            TerrainBlock::Air
        }
    } else if y == height {
        surface.top
    } else if y > height - surface.depth {
        surface.under
    } else if y > height - surface.total_depth() {
        surface.subsoil
    } else {
        TerrainBlock::Stone
    }
}

/// Swaps the surface rules' stand-ins for the local rock's own blocks: `Stone` for its
/// raw stone, `Gravel` for its gravel and `Sand` for its sand. Anything else is returned
/// as it is.
///
/// `rock` is only called for a stand-in, since looking up the rock costs more than
/// checking the block.
///
/// * `block`: The block from [`block_at`].
/// * `rock`: Gives the rock at this block.
pub fn local_rock(block: TerrainBlock, rock: impl FnOnce() -> Rock) -> TerrainBlock {
    match block {
        TerrainBlock::Stone => TerrainBlock::Rock(rock(), RockForm::Raw),
        TerrainBlock::Gravel => TerrainBlock::Rock(rock(), RockForm::Gravel),
        TerrainBlock::Sand => rock().sand(),
        other => other,
    }
}

/// One chunk's worth of terrain: `CHUNK_WIDTH x WORLD_HEIGHT x CHUNK_WIDTH` blocks, plus
/// each column's surface height and climate.
///
/// Blocks are laid out like the engine's `Chunk`: x fastest, then y, then z. So copying
/// into an engine chunk walks both in order.
#[derive(Clone)]
pub struct TerrainChunk {
    blocks: Vec<TerrainBlock>,
    heights: Vec<i32>,
    climates: Vec<ColumnClimate>,
}

impl TerrainChunk {
    /// A chunk of all `Air`, with every height at [`MIN_Y`] and a mild climate
    /// ([`ColumnClimate::MILD`]) everywhere.
    pub fn new() -> Self {
        let w = CHUNK_WIDTH as usize;
        Self {
            blocks: vec![TerrainBlock::Air; w * WORLD_HEIGHT * w],
            heights: vec![MIN_Y; w * w],
            climates: vec![ColumnClimate::MILD; w * w],
        }
    }

    fn index(x: usize, y: usize, z: usize) -> usize {
        let w = CHUNK_WIDTH as usize;
        x + w * (y + WORLD_HEIGHT * z)
    }

    /// The block at a local position (`y` is local, 0 to 383). Panics outside the chunk.
    pub fn get(&self, x: usize, y: usize, z: usize) -> TerrainBlock {
        self.blocks[Self::index(x, y, z)]
    }

    /// Sets the block at a local position. Panics outside the chunk.
    pub fn set(&mut self, x: usize, y: usize, z: usize, block: TerrainBlock) {
        self.blocks[Self::index(x, y, z)] = block;
    }

    /// The world y (TFC) of a column's top solid block.
    pub fn height(&self, x: usize, z: usize) -> i32 {
        self.heights[x + CHUNK_WIDTH as usize * z]
    }

    /// Sets a column's height.
    pub fn set_height(&mut self, x: usize, z: usize, height: i32) {
        self.heights[x + CHUNK_WIDTH as usize * z] = height;
    }

    /// A column's climate: what grows there, and what colour grass and leaves are.
    pub fn climate(&self, x: usize, z: usize) -> ColumnClimate {
        self.climates[x + CHUNK_WIDTH as usize * z]
    }

    /// Sets a column's climate.
    pub fn set_climate(&mut self, x: usize, z: usize, climate: ColumnClimate) {
        self.climates[x + CHUNK_WIDTH as usize * z] = climate;
    }
}

impl Default for TerrainChunk {
    fn default() -> Self {
        Self::new()
    }
}

/// Everything needed to generate chunks for one world seed.
///
/// `Send + Sync`: share one between all the chunk-generation threads (in an `Arc`).
/// The regions and biome height noises it uses are built once, the first time they're
/// needed, and then shared.
pub struct ChunkGenerator {
    seed: u64,
    regions: Arc<RegionGenerator>,
    stack: Box<dyn Layer>,
    heights: BiomeHeights,
    shores: ShoreNoises,
    rivers: RiverNoises,
    surfaces: SurfaceNoises,
    rock_stack: Box<dyn Layer<RockPoint>>,
    rock_noises: RockNoises,
    caves: CaveNoises,
    carvers: Carvers,
    veins: Veins,
    decorations: Decorations,
    forest: Box<dyn Layer<ForestType>>,
}

impl ChunkGenerator {
    /// The generator for a world seed.
    pub fn new(seed: u32) -> Self {
        let regions = Arc::new(RegionGenerator::new(seed));
        let seed = seed as u64;
        Self {
            seed,
            stack: biome_stack(Arc::clone(&regions), seed),
            rock_stack: rock_stack(Arc::clone(&regions), seed),
            regions,
            heights: BiomeHeights::new(seed),
            shores: ShoreNoises::new(seed),
            rivers: RiverNoises::new(seed),
            surfaces: SurfaceNoises::new(seed),
            rock_noises: RockNoises::new(seed),
            caves: CaveNoises::new(seed),
            carvers: Carvers::new(seed),
            veins: Veins::new(seed),
            decorations: Decorations::new(seed),
            forest: forest_stack(seed),
        }
    }

    /// Generates a whole chunk on its own, surface features included: the chunk at
    /// chunk position `(chunk_x, chunk_z)`, blocks `16 * chunk_x ..` along x, and likewise
    /// along z.
    ///
    /// Features can reach in from the chunks around it, so this generates all 9 of them
    /// ([`ChunkGenerator::generate_proto`]) to work out their [features](ChunkGenerator::features),
    /// then [finishes](ChunkGenerator::finish) this one: nine times the work of one
    /// chunk. Fine for tests, tools and the odd chunk; a game generating many chunks
    /// should share each chunk's features between its neighbours instead (the engine's
    /// generation scheduler does). Tools that only look underground can use
    /// `generate_proto` alone.
    pub fn generate(&self, chunk_x: i32, chunk_z: i32) -> TerrainChunk {
        let around = neighbourhood(chunk_x, chunk_z);
        let mut proto = None;
        let placements: Vec<Placements> = around
            .iter()
            .map(|&(cx, cz)| {
                let chunk = self.generate_proto(cx, cz);
                let features = self.features(&chunk, cx, cz);
                if (cx, cz) == (chunk_x, chunk_z) {
                    proto = Some(chunk);
                }
                features
            })
            .collect();
        let origins: Vec<&Placements> = placements.iter().collect();
        Self::finish(
            proto.expect("the chunk is in its own neighbourhood"),
            chunk_x,
            chunk_z,
            &origins,
        )
    }

    /// A chunk's surface features ([`crate::features`]), worked out from its own
    /// generated terrain only, as placements that may reach into the chunks next to it.
    ///
    /// So far, in TFC's steps: its forest, trees and the forest floor
    /// ([`crate::trees::forest::place_forest`]); sticks and pinecones
    /// ([`crate::litter::place_litter`]); short grasses
    /// ([`crate::plants::place_grasses`]); flowers, ferns and shrubs
    /// ([`crate::plants::place_plants`]); then loose rocks
    /// ([`crate::loose_rocks::place_loose_rocks`]).
    ///
    /// The features' random numbers come from the world seed and the chunk's position
    /// only, so a chunk's features are the same every time it's generated.
    ///
    /// * `proto`: The chunk, from [`ChunkGenerator::generate_proto`].
    /// * `chunk_x`, `chunk_z`: Its position, in chunks.
    pub fn features(&self, proto: &TerrainChunk, chunk_x: i32, chunk_z: i32) -> Placements {
        let mut placements = Placements::new(chunk_x, chunk_z);
        let climate = ChunkClimate::gather(&self.regions, 16 * chunk_x, 16 * chunk_z);
        let mut rng = Rng::from_parts(&[
            self.seed,
            FEATURES_SALT,
            chunk_x as u32 as u64,
            chunk_z as u32 as u64,
        ]);
        let forest = self.forest_type(chunk_x, chunk_z);
        place_forest(
            &mut placements,
            proto,
            chunk_x,
            chunk_z,
            forest,
            &climate,
            &mut rng,
        );
        place_litter(
            &mut placements,
            chunk_x,
            chunk_z,
            forest,
            &climate,
            &mut rng,
        );
        place_grasses(
            &mut placements,
            proto,
            (chunk_x, chunk_z),
            forest,
            &climate,
            &mut rng,
        );
        place_plants(
            &mut placements,
            proto,
            (chunk_x, chunk_z),
            forest,
            &climate,
            &mut rng,
        );
        place_loose_rocks(&mut placements, proto, chunk_x, chunk_z, &climate, &mut rng);
        placements
    }

    /// A chunk's [`ForestType`]: how wooded it is.
    pub fn forest_type(&self, chunk_x: i32, chunk_z: i32) -> ForestType {
        self.forest
            .area(chunk_x, chunk_z, 1, 1)
            .get(chunk_x, chunk_z)
    }

    /// Finishes a chunk: applies the placements that land in it from the 9 chunks
    /// around it (see [`crate::features::apply`]).
    ///
    /// * `proto`: The chunk, from [`ChunkGenerator::generate_proto`].
    /// * `chunk_x`, `chunk_z`: Its position, in chunks.
    /// * `origins`: The [`ChunkGenerator::features`] of the 9 chunks around it, itself
    ///   included.
    pub fn finish(
        mut proto: TerrainChunk,
        chunk_x: i32,
        chunk_z: i32,
        origins: &[&Placements],
    ) -> TerrainChunk {
        apply(&mut proto, chunk_x, chunk_z, origins);
        proto
    }

    /// Generates a chunk's terrain, up to and including its caves, but not the surface
    /// features that can cross into other chunks: the chunk at chunk position
    /// `(chunk_x, chunk_z)`, blocks `16 * chunk_x ..` along x, and likewise along z.
    ///
    /// 1. The chunk's minimum corner in blocks: `(min_x, min_z)`.
    /// 2. Its biomes: `chunk_biome_area(self.stack.as_ref(), min_x, min_z)`, then
    ///    `blend_chunk` with a `biome_at` closure that reads the area. (`height_maps.rs`
    ///    does the same over the whole map.) The rivers near it (`ChunkRivers::gather`),
    ///    its climate (`ChunkClimate::gather`), its rock map (`ChunkRocks::gather`) and
    ///    how steep it is (`self.slope`).
    /// 3. For each column `(lx, lz)`, z outer and x inner:
    ///    - `weights = blend.column(lx, lz)`;
    ///    - `column = self.column(...)`: the blended height, reshaped at shores, clamped
    ///      to the tide line by the sea and carved by rivers, plus the column's biome;
    ///    - the height floored to `i32` and clamped to `MIN_Y..=MAX_Y` (stay inside the
    ///      world, whatever the noise does), stored with `set_height`;
    ///    - the column's rocks: `rocks.column(x, z, height)`;
    ///    - `surface = self.surfaces.surface(...)`, from the biome, the height, the
    ///      climate there, the rock at sea level and the slope (see `surface`);
    ///    - for every local y: `block_at(y, height, surface)`, passed through
    ///      [`local_rock`] with the rock at that block.
    /// 4. The caves, in TFC's order: the noise caves (`carve_noise_caves`), then the
    ///    carvers' tunnels and canyons (`self.carvers.carve`).
    /// 5. The ore veins: `self.veins.place`. After the caves, so ore isn't put where
    ///    there's no longer rock (veins only replace rock), as in TFC.
    /// 6. Cave decoration: `self.decorations.place`, from the blocks the caves carved.
    ///
    /// The surface comes from one biome per column, so surfaces have sharp edges, while
    /// the height stays smoothly blended. That's what TFC does too.
    pub fn generate_proto(&self, chunk_x: i32, chunk_z: i32) -> TerrainChunk {
        let (min_x, min_z) = (chunk_x * CHUNK_WIDTH, chunk_z * CHUNK_WIDTH);
        let area = chunk_biome_area(self.stack.as_ref(), min_x, min_z);
        let blend = blend_chunk(
            |x, z| area.get(block_to_quart(x), block_to_quart(z)),
            min_x,
            min_z,
        );
        let rivers = ChunkRivers::gather(&self.regions, self.seed, min_x, min_z);
        let climate = ChunkClimate::gather(&self.regions, min_x, min_z);
        let rocks = ChunkRocks::gather(self.rock_stack.as_ref(), &self.rock_noises, min_x, min_z);
        let slope = self.slope(&blend, &rivers, min_x, min_z);

        let mut chunk = TerrainChunk::new();
        for lz in 0..CHUNK_WIDTH {
            for lx in 0..CHUNK_WIDTH {
                let (x, z) = (min_x + lx, min_z + lz);
                let weights = blend.column(lx, lz);
                let column = self.column(&weights, &rivers, x, z);
                let height = (column.height.floor() as i32).clamp(MIN_Y, MAX_Y);
                let (ux, uz) = (lx as usize, lz as usize);
                chunk.set_height(ux, uz, height);
                chunk.set_climate(ux, uz, climate.at(x, z));
                let rock_column = rocks.column(x, z, height);
                let context = SurfaceContext {
                    biome: column.biome,
                    height,
                    x,
                    z,
                    climate: climate.at(x, z),
                    sea_level_rock: rock_column.rock_at(SEA_LEVEL_Y),
                    slope: slope.at(lx, lz),
                };
                let surface = self.surfaces.surface(&context);
                for ly in 0..WORLD_HEIGHT {
                    let y = ly as i32 + MIN_Y;
                    let block = local_rock(block_at(y, height, surface), || rock_column.rock_at(y));
                    chunk.set(ux, ly, uz, block);
                }
            }
        }
        let mut mask = CarvingMask::new();
        carve_noise_caves(&mut chunk, &mut mask, &self.caves, chunk_x, chunk_z);
        self.carvers.carve(&mut chunk, &mut mask, chunk_x, chunk_z);
        self.veins.place(&mut chunk, chunk_x, chunk_z);

        let heights: [[i32; 16]; 16] =
            std::array::from_fn(|z| std::array::from_fn(|x| chunk.height(x, z)));
        let rock_at = |x: i32, y: i32, z: i32| {
            rocks
                .column(min_x + x, min_z + z, heights[z as usize][x as usize])
                .rock_at(y)
        };
        let temperature = |x: i32, z: i32| climate.at(min_x + x, min_z + z).temperature;
        self.decorations
            .place(&mut chunk, &mask, chunk_x, chunk_z, &rock_at, &temperature);
        chunk
    }

    /// How steep the ground is around the chunk: the column height at each of the
    /// blend's 7x7 quart samples (one every 4 blocks, from 4 before the chunk to 20 past
    /// its corner), floored to whole blocks as TFC's are, made into a [`ChunkSlope`].
    ///
    /// * `blend`: The chunk's biome blend.
    /// * `rivers`: The rivers near the chunk.
    /// * `min_x`, `min_z`: The chunk's minimum corner.
    fn slope(
        &self,
        blend: &ChunkBlend,
        rivers: &ChunkRivers,
        min_x: i32,
        min_z: i32,
    ) -> ChunkSlope {
        let mut heights = [[0.0; HEIGHT_SAMPLES]; HEIGHT_SAMPLES];
        for (j, row) in heights.iter_mut().enumerate() {
            for (i, height) in row.iter_mut().enumerate() {
                let (x, z) = (min_x + 4 * (i as i32 - 1), min_z + 4 * (j as i32 - 1));
                *height = self.column(blend.quart(i, j), rivers, x, z).height.floor();
            }
        }
        ChunkSlope::new(|i, j| heights[j][i])
    }

    /// One column's height and biome, from its blended biome weights: the plain weighted
    /// height, then shores and the tide clamp (`shore::sample_column`), then rivers.
    ///
    /// * `weights`: The column's biome weights (from `blend.column`).
    /// * `rivers`: The rivers near this column's chunk (from `ChunkRivers::gather`).
    /// * `x`, `z`: The column, in blocks.
    pub fn column(&self, weights: &BiomeWeights, rivers: &ChunkRivers, x: i32, z: i32) -> Column {
        let biome_height = |biome: Biome| self.heights.noise(biome).get(x as f64, z as f64);
        let mut column = sample_column(weights, biome_height, &self.shores, x, z);
        if let Some(info) = rivers.info_at(x, z) {
            column.height = self.rivers.blend(weights, &info, x, z, column.height);
        }
        column
    }

    /// The rivers near the chunk whose minimum corner is `(min_x, min_z)`, for [`column`].
    ///
    /// [`column`]: ChunkGenerator::column
    pub fn rivers_near(&self, min_x: i32, min_z: i32) -> ChunkRivers {
        ChunkRivers::gather(&self.regions, self.seed, min_x, min_z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::{SNOW_CAP, Surface};

    /// Grass on 3 dirt, no subsoil.
    const SOIL: Surface = Surface::new(Grass, Dirt, 4);
    /// Gravel 2 deep.
    const SEABED_GRAVEL: Surface = Surface::new(Gravel, Gravel, 2);
    use TerrainBlock::*;

    // ---- constants ----

    #[test]
    fn world_spans_tfc_heights() {
        assert_eq!(MIN_Y, -64);
        assert_eq!(MAX_Y, 319);
        assert_eq!(SEA_LEVEL_Y, 63);
    }

    // ---- block_at ----

    #[test]
    fn soil_column_matches_the_doc_example() {
        let at = |y| block_at(y, 70, SOIL);
        assert_eq!(at(71), Air);
        assert_eq!(at(70), Grass);
        assert_eq!(at(69), Dirt);
        assert_eq!(at(67), Dirt);
        assert_eq!(at(66), Stone);
        assert_eq!(at(MIN_Y), Stone);
    }

    #[test]
    fn subsoil_column_matches_the_doc_example() {
        let at = |y| block_at(y, 70, SOIL.with_subsoil(Gravel, 2));
        assert_eq!(at(70), Grass);
        assert_eq!(at(67), Dirt);
        assert_eq!(at(66), Gravel);
        assert_eq!(at(65), Gravel);
        assert_eq!(at(64), Stone);
    }

    #[test]
    fn water_fills_up_to_sea_level_over_low_ground() {
        let at = |y| block_at(y, 40, SEABED_GRAVEL);
        assert_eq!(at(SEA_LEVEL_Y), Air);
        assert_eq!(at(SEA_LEVEL_Y - 1), Water);
        assert_eq!(at(41), Water);
        assert_eq!(at(40), Gravel);
        assert_eq!(at(39), Gravel);
        assert_eq!(at(38), Stone);
    }

    #[test]
    fn no_water_above_land() {
        for y in 71..=MAX_Y {
            assert_eq!(block_at(y, 70, SOIL), Air, "y {y}");
        }
    }

    #[test]
    fn depth_one_surface_is_just_the_top_block() {
        let at = |y| block_at(y, 200, SNOW_CAP);
        assert_eq!(at(200), Snow);
        assert_eq!(at(199), Stone);
    }

    #[test]
    fn column_counts_add_up() {
        // Every y gets exactly one block, and the soil band is `depth` blocks.
        let counts = |block| {
            (MIN_Y..=MAX_Y)
                .filter(|&y| block_at(y, 100, SOIL) == block)
                .count()
        };
        assert_eq!(counts(Grass), 1);
        assert_eq!(counts(Dirt), 3);
        assert_eq!(counts(Water), 0);
        assert_eq!(
            counts(Grass) + counts(Dirt) + counts(Stone) + counts(Air),
            WORLD_HEIGHT
        );
    }

    // ---- TerrainChunk ----

    #[test]
    fn terrain_chunk_get_set_round_trip() {
        let mut c = TerrainChunk::new();
        assert_eq!(c.get(3, 200, 7), Air);
        c.set(3, 200, 7, Sand);
        assert_eq!(c.get(3, 200, 7), Sand);
        assert_eq!(c.get(4, 200, 7), Air);
        assert_eq!(c.get(3, 201, 7), Air);
        c.set_height(15, 15, 99);
        assert_eq!(c.height(15, 15), 99);
        assert_eq!(c.height(0, 0), MIN_Y);
    }

    // ---- ChunkGenerator ----

    fn generator() -> &'static ChunkGenerator {
        static GENERATOR: std::sync::OnceLock<ChunkGenerator> = std::sync::OnceLock::new();
        GENERATOR.get_or_init(|| ChunkGenerator::new(42))
    }

    #[test]
    fn generated_chunks_record_each_columns_climate() {
        let g = generator();
        let chunk = g.generate_proto(3, -2);
        let climate = ChunkClimate::gather(&g.regions, 48, -32);
        for (x, z) in [(0, 0), (15, 0), (7, 9), (15, 15)] {
            assert_eq!(
                chunk.climate(x, z),
                climate.at(48 + x as i32, -32 + z as i32),
                "({x}, {z})"
            );
        }
    }

    #[test]
    fn generator_is_shareable_between_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ChunkGenerator>();
    }

    #[test]
    fn generated_columns_agree_with_their_heights() {
        let chunk = generator().generate(3, -2);
        for z in 0..16 {
            for x in 0..16 {
                let h = chunk.height(x, z);
                assert!((MIN_Y..=MAX_Y).contains(&h));
                let top = (h - MIN_Y) as usize;
                assert_ne!(chunk.get(x, top, z), Air, "top solid block at ({x}, {z})");
                assert_ne!(chunk.get(x, top, z), Water, "top solid block at ({x}, {z})");
                if top + 1 < WORLD_HEIGHT {
                    let above = chunk.get(x, top + 1, z);
                    assert!(
                        matches!(above, Air | Water),
                        "above the surface at ({x}, {z}): {above:?}"
                    );
                }
                let bottom = chunk.get(x, 0, z);
                assert!(
                    matches!(bottom, Rock(_, RockForm::Raw)),
                    "bottom of the world at ({x}, {z}): {bottom:?}"
                );
                assert_eq!(
                    chunk.get(x, WORLD_HEIGHT - 1, z),
                    Air,
                    "top of the world at ({x}, {z})"
                );
            }
        }
    }

    #[test]
    fn local_rock_swaps_only_the_stand_ins() {
        let basalt = || crate::rock::Rock::Basalt;
        assert_eq!(
            local_rock(Stone, basalt),
            Rock(crate::rock::Rock::Basalt, RockForm::Raw)
        );
        assert_eq!(
            local_rock(Gravel, basalt),
            Rock(crate::rock::Rock::Basalt, RockForm::Gravel)
        );
        assert_eq!(local_rock(Sand, basalt), BlackSand);
        assert_eq!(local_rock(Sand, || crate::rock::Rock::Chalk), WhiteSand);
        for block in [Air, Water, Grass, Dirt, Mud, YellowSand, RedSandstone] {
            assert_eq!(
                local_rock(block, || panic!("no rock needed for {block:?}")),
                block
            );
        }
    }

    #[test]
    fn generated_chunks_have_no_stand_ins_left() {
        // Everything the surface rules call stone, gravel or sand becomes the local rock's.
        for (cx, cz) in [(-5, 9), (40, -7), (-20, 13)] {
            let chunk = generator().generate(cx, cz);
            for z in 0..16 {
                for x in 0..16 {
                    for y in 0..WORLD_HEIGHT {
                        let block = chunk.get(x, y, z);
                        assert!(
                            !matches!(block, Stone | Gravel | Sand),
                            "({x}, {y}, {z}) in ({cx}, {cz}): {block:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn generation_is_deterministic() {
        let a = generator().generate(-5, 9);
        let b = ChunkGenerator::new(42).generate(-5, 9);
        for z in 0..16 {
            for x in 0..16 {
                assert_eq!(a.height(x, z), b.height(x, z));
            }
        }
        assert!(a.blocks == b.blocks);
    }

    #[test]
    fn neighbouring_chunks_meet_without_a_cliff() {
        // Blending makes heights continuous, so the columns either side of a chunk
        // border should be close.
        let (a, b) = (generator().generate(0, 0), generator().generate(1, 0));
        for z in 0..16 {
            let step = (a.height(15, z) - b.height(0, z)).abs();
            assert!(step <= 4, "step of {step} between chunks at z {z}");
        }
    }

    #[test]
    fn column_without_rivers_matches_sample_column() {
        let g = generator();
        let mut w = BiomeWeights::default();
        w.add(Biome::Hills, 0.3);
        w.add(Biome::Shore, 0.3);
        w.add(Biome::Ocean, 0.4);
        // No rivers nearby: exactly the shore step's result.
        let c = g.column(&w, &ChunkRivers::default(), 100, -200);
        let expected = sample_column(
            &w,
            |b| g.heights.noise(b).get(100.0, -200.0),
            &g.shores,
            100,
            -200,
        );
        assert_eq!(c, expected);
    }

    #[test]
    fn rivers_cut_water_filled_channels_into_land() {
        // Somewhere in seed 42's first few thousand blocks, a river runs through land:
        // a column under sea level (so it's water) beside the river, with dry land
        // within a few river widths of it.
        let g = generator();
        let mut found = false;
        'search: for cz in -24..24 {
            for cx in -24..24 {
                let (min_x, min_z) = (cx * 64, cz * 64);
                let rivers = g.rivers_near(min_x, min_z);
                for (x, z) in [(min_x, min_z), (min_x + 8, min_z + 8)] {
                    let Some(info) = rivers.info_at(x, z) else {
                        continue;
                    };
                    if info.norm_dist_sq() > 0.2 {
                        continue;
                    }
                    let area = chunk_biome_area(g.stack.as_ref(), min_x, min_z);
                    let blend = blend_chunk(
                        |x, z| area.get(block_to_quart(x), block_to_quart(z)),
                        min_x,
                        min_z,
                    );
                    let weights = blend.column(x - min_x, z - min_z);
                    let carved = g.column(&weights, &rivers, x, z).height;
                    let uncarved = g.column(&weights, &ChunkRivers::default(), x, z).height;
                    if uncarved > SEA_LEVEL + 3.0 && carved < SEA_LEVEL {
                        found = true;
                        break 'search;
                    }
                }
            }
        }
        assert!(found, "no river channel cut through land near the origin");
    }

    #[test]
    fn the_world_has_both_land_and_sea() {
        // Seed 42 around the origin has coast in it (see heights.png).
        let (mut land, mut sea) = (false, false);
        for cz in -4..4 {
            for cx in -4..4 {
                let chunk = generator().generate(cx * 8, cz * 8);
                land |= chunk.height(8, 8) >= SEA_LEVEL_Y;
                sea |= chunk.height(8, 8) < SEA_LEVEL_Y;
            }
        }
        assert!(land && sea);
    }
}
