//! TFC's coral reefs: its `coral_mushroom`, `coral_tree` and `coral_claw` features, in
//! the `large_features` of its reef biomes ([`has_reefs`]), after the boulders and before
//! the forest.
//!
//! Each is one of Minecraft's coral features (`CoralMushroomFeature`, `CoralTreeFeature`,
//! `CoralClawFeature`), which TFC subclasses only to put its own blocks in
//! (`CoralHelpers.placeCoralBlock`): a reef is a shape of coral blocks
//! ([`TerrainBlock::CoralBlock`], all one colour), each going only into salt water with
//! salt water above it, and each, as it goes in, maybe topped with a coral plant or fan
//! and maybe hung with wall fans on its sides ([`TerrainBlock::Coral`], of any colour):
//! see [`Reef::place_block`]. The three shapes are in [`Reef::grow`].
//!
//! Where: TFC's placement is a climate check (12 to 50 °C at the chunk's corner), then a
//! count from Minecraft's `noise_based_count` (`ceil((noise + 1) * 7)`, 0 to 14 a
//! chunk, from a fixed-seed noise sampled every 160 blocks, so reefs come in patches),
//! then each one at a random column's sea floor (`in_square`, `OCEAN_FLOOR_WG`).
//!
//! As with the giant kelp ([`crate::giant_kelp`]), a reef grows when the chunk's
//! features are worked out, against the terrain and the reef's own blocks so far
//! ([`Reef`]); every reef of a chunk sees the ones before it. The finished blocks go in
//! with [`Condition::Coral`], into salt water only.
//!
//! Departures from TFC:
//! - Minecraft's shape code isn't open source and isn't in TFC's repository: the three
//!   shapes here are written from how Minecraft's features work (as the engine's cave
//!   culling is from its `VisGraph`), not copied from a source we have.
//! - The count's noise ([`patchiness`]) is our `OpenSimplex2D` with Minecraft's seed (2345), standing in
//!   for Minecraft's `BIOME_INFO_NOISE` (a one-octave `PerlinSimplexNoise`): the same
//!   range and scale, a different pattern.
//! - Sea pickles: their texture is Minecraft's, not open source, so none go in; the
//!   random numbers for one are still drawn, so the rest come out as TFC's.
//! - Reefs see the terrain and themselves, not other features (TFC's see the boulders
//!   placed before them), and a reef reaching into the next chunk sees only that chunk's
//!   shape there, as the other features do.
//!
//! Atolls have the same three features, only on the outer slope of the ring (TFC's
//! `atoll_corals` list: [`place_atoll_reefs`]).
//!
//! Must not depend on the engine: it only produces [`Placements`].

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::{
    biome::Biome,
    coast::Climate,
    direction::Direction,
    features::{Condition, Ground, Placement, Placements, Step},
    fill::{MIN_Y, TerrainBlock},
    fluid::Fluid,
    placement::patchiness,
    plants::Coral,
    rng::Rng,
    surface::ChunkClimate,
    volcanic_features::{NearCentre, Spot, Volcanoes},
    volcano::CentredKind,
};

/// What a living coral is, besides its colour: TFC's coral plant, coral fan or wall fan
/// (`tfc:coral/<colour>_coral`, `_coral_fan`, `_coral_wall_fan`). Coral blocks are their
/// own block, [`TerrainBlock::CoralBlock`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CoralForm {
    /// A coral plant standing on a block (drawn as a cross).
    Plant,
    /// A fan standing on a block.
    Fan,
    /// A fan on the side of the block behind it, sticking out the way it faces (TFC's
    /// `CoralWallFanBlock.FACING`): one of the four horizontal directions.
    WallFan(Direction),
}

impl CoralForm {
    /// Every form: the plant, the fan, then the wall fan facing north, south, west and
    /// east (`Direction::ALL` order).
    pub const ALL: [CoralForm; 6] = [
        CoralForm::Plant,
        CoralForm::Fan,
        CoralForm::WallFan(Direction::North),
        CoralForm::WallFan(Direction::South),
        CoralForm::WallFan(Direction::West),
        CoralForm::WallFan(Direction::East),
    ];
}

/// The corals that can grow on top of a coral block, in the order of TFC's
/// `salt_water_corals` tag: each colour's plant, then each colour's fan.
pub const TOPS: [(Coral, CoralForm); 10] = [
    (Coral::Tube, CoralForm::Plant),
    (Coral::Brain, CoralForm::Plant),
    (Coral::Bubble, CoralForm::Plant),
    (Coral::Fire, CoralForm::Plant),
    (Coral::Horn, CoralForm::Plant),
    (Coral::Tube, CoralForm::Fan),
    (Coral::Brain, CoralForm::Fan),
    (Coral::Bubble, CoralForm::Fan),
    (Coral::Fire, CoralForm::Fan),
    (Coral::Horn, CoralForm::Fan),
];

/// The climate a reef needs at its chunk's corner (TFC's `climate` placement): 12 to 50
/// °C, any groundwater, not fuzzy.
pub const CLIMATE: Climate = Climate {
    temperature: (12.0, 50.0),
    groundwater: (f32::NEG_INFINITY, f32::INFINITY),
    fuzzy: false,
};

/// Minecraft's `noise_based_count`, as TFC configures it: reefs per chunk are
/// `ceil((noise + NOISE_OFFSET) * NOISE_TO_COUNT)`, the noise sampled at the chunk's
/// corner divided by `NOISE_FACTOR`.
pub const NOISE_TO_COUNT: f64 = 7.0;
/// See [`NOISE_TO_COUNT`].
pub const NOISE_FACTOR: f64 = 160.0;
/// See [`NOISE_TO_COUNT`].
pub const NOISE_OFFSET: f64 = 1.0;

/// Salt for the reefs' random numbers.
const CORAL_SALT: u64 = 0x636f_7261_6c73; // "corals"

/// Whether a biome has TFC's reef corals (`reef_features` in its biome list): the reef,
/// the volcanic arcs and oceanic mountains, and sunken shield volcanoes.
///
/// * `biome`: The biome.
pub fn has_reefs(biome: Biome) -> bool {
    matches!(
        biome,
        Biome::OceanReef
            | Biome::VolcanicOceanicMountains
            | Biome::OceanicVolcanicArc
            | Biome::SunkenShieldVolcano
    )
}

/// One of Minecraft's three coral features.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// `CoralMushroomFeature`: a hollow box of coral, its edges left out, half sunk.
    Mushroom,
    /// `CoralTreeFeature`: a short trunk with a few branches climbing out from its top.
    Tree,
    /// `CoralClawFeature`: a block with two or three arms reaching one way.
    Claw,
}

impl Shape {
    /// Every shape, in the order TFC's biomes list them.
    pub const ALL: [Shape; 3] = [Shape::Mushroom, Shape::Tree, Shape::Claw];
}

/// How many reefs of each shape a chunk tries (Minecraft's `NoiseBasedCountPlacement`).
///
/// * `x`, `z`: The chunk's minimum corner, in blocks.
///
/// Returns 0 to 14.
pub fn reef_count(x: i32, z: i32) -> u32 {
    let value = patchiness(x as f64 / NOISE_FACTOR, z as f64 / NOISE_FACTOR);
    ((value + NOISE_OFFSET) * NOISE_TO_COUNT).ceil().max(0.0) as u32
}

/// Shuffles a list in place as Minecraft's `Util.shuffle` does: from the end, each
/// place swapped with a random one at or before it.
///
/// * `list`: The list.
/// * `rng`: Random numbers: one per place but the first.
fn shuffle<T>(list: &mut [T], rng: &mut Rng) {
    for j in (2..=list.len()).rev() {
        let k = rng.below(j as u32) as usize;
        list.swap(j - 1, k);
    }
}

/// Reefs growing in one chunk: the terrain around it, and the blocks put in so far, in
/// the order first put in, each as it stands now.
pub struct Reef<'g, G: Ground> {
    ground: &'g G,
    placed: Vec<([i32; 3], TerrainBlock)>,
    /// Where each position is in `placed`.
    index: HashMap<[i32; 3], usize>,
}

impl<'g, G: Ground> Reef<'g, G> {
    /// Nothing grown yet, over this ground.
    ///
    /// * `ground`: The ground around the chunk.
    pub fn new(ground: &'g G) -> Self {
        Reef {
            ground,
            placed: Vec::new(),
            index: HashMap::new(),
        }
    }

    /// What a reef has put at a position, if anything: `None` for the terrain.
    fn placed_at(&self, pos: [i32; 3]) -> Option<TerrainBlock> {
        self.index.get(&pos).map(|&i| self.placed[i].1)
    }

    /// Puts a block in, over whatever's there.
    fn set(&mut self, pos: [i32; 3], block: TerrainBlock) {
        match self.index.get(&pos) {
            Some(&i) => self.placed[i].1 = block,
            None => {
                self.index.insert(pos, self.placed.len());
                self.placed.push((pos, block));
            }
        }
    }

    /// Whether a block is plain salt water (TFC's `isBlock(SALT_WATER)`): in the terrain,
    /// with nothing put there.
    pub fn salt_water(&self, pos: [i32; 3]) -> bool {
        let [x, y, z] = pos;
        self.placed_at(pos).is_none() && self.ground.fluid(x, y, z) == Some(Fluid::Salt)
    }

    /// Whether a block is a coral plant or fan (Minecraft's `corals` tag, which TFC fills
    /// with its `salt_water_corals`): a coral block can go in over one.
    fn standing_coral(&self, pos: [i32; 3]) -> bool {
        matches!(
            self.placed_at(pos),
            Some(TerrainBlock::Coral(_, CoralForm::Plant | CoralForm::Fan))
        )
    }

    /// Puts one coral block in (TFC's `CoralHelpers.placeCoralBlock`), if the block there
    /// is salt water or a coral plant or fan, and the one above it salt water.
    ///
    /// Then, in this order: a quarter of the time, a random plant or fan ([`TOPS`]) goes
    /// on top; else one time in twenty, a sea pickle would (its random number, 1 to 4
    /// pickles, is drawn, but none goes in: see the module's departures). Then each
    /// horizontal side in turn (north, east, south, west), one time in five, gets a wall
    /// fan of a random colour facing out, if that side is salt water.
    ///
    /// * `pos`: Where the coral block goes.
    /// * `coral`: Its colour.
    /// * `rng`: Random numbers.
    ///
    /// Returns whether it went in.
    pub fn place_block(&mut self, pos: [i32; 3], coral: Coral, rng: &mut Rng) -> bool {
        let above = Direction::Up.step(pos);
        if !(self.salt_water(pos) || self.standing_coral(pos)) || !self.salt_water(above) {
            return false;
        }
        self.set(pos, TerrainBlock::CoralBlock(coral));
        if rng.next_f64() < 0.25 {
            let (top, form) = TOPS[rng.below(TOPS.len() as u32) as usize];
            self.set(above, TerrainBlock::Coral(top, form));
        } else if rng.next_f64() < 0.05 {
            let _pickles = rng.below(4) + 1;
        }
        for side in Direction::HORIZONTAL {
            if rng.next_f64() < 0.2 {
                let next = side.step(pos);
                if self.salt_water(next) {
                    let colour = Coral::ALL[rng.below(Coral::ALL.len() as u32) as usize];
                    self.set(next, TerrainBlock::Coral(colour, CoralForm::WallFan(side)));
                }
            }
        }
        true
    }

    /// Grows one reef (Minecraft's `CoralFeature.place`): picks the colour of its blocks
    /// (from Minecraft's `coral_blocks` tag, [`Coral::ALL`]), then the shape.
    ///
    /// * `shape`: Which feature.
    /// * `pos`: Where it starts: the first block above the sea floor.
    /// * `rng`: Random numbers.
    ///
    /// Returns whether the feature says it was placed (only the claw can fail).
    pub fn grow(&mut self, shape: Shape, pos: [i32; 3], rng: &mut Rng) -> bool {
        let coral = Coral::ALL[rng.below(Coral::ALL.len() as u32) as usize];
        match shape {
            Shape::Mushroom => self.mushroom(pos, coral, rng),
            Shape::Tree => self.tree(pos, coral, rng),
            Shape::Claw => self.claw(pos, coral, rng),
        }
    }

    /// `CoralMushroomFeature`: a box 4 to 6 blocks wide (x), tall (y) and deep (z), sunk
    /// 1 to 3 blocks, of which only the faces get coral, not the edges or the inside, and
    /// each block of the faces one time in ten not even tried.
    fn mushroom(&mut self, pos: [i32; 3], coral: Coral, rng: &mut Rng) -> bool {
        let height = rng.below(3) as i32 + 3;
        let width = rng.below(3) as i32 + 3;
        let depth = rng.below(3) as i32 + 3;
        let sink = rng.below(3) as i32 + 1;
        for x in 0..=width {
            for y in 0..=height {
                for z in 0..=depth {
                    let edge_x = x == 0 || x == width;
                    let edge_y = y == 0 || y == height;
                    let edge_z = z == 0 || z == depth;
                    // On a face (one coordinate at its edge), but not on an edge of the
                    // box (two at once); Java's `&&`s stop before drawing a number.
                    let on_face = edge_x || edge_y || edge_z;
                    let on_edge = (edge_x && edge_y) || (edge_z && edge_y) || (edge_x && edge_z);
                    if on_face && !on_edge && rng.next_f64() >= 0.1 {
                        let at = [pos[0] + x, pos[1] + y - sink, pos[2] + z];
                        self.place_block(at, coral, rng);
                    }
                }
            }
        }
        true
    }

    /// `CoralTreeFeature`: a trunk 1 to 3 blocks up from `pos` (stopping, and the
    /// feature done, at the first block that won't go in), then 2 to 4 of the four sides
    /// (picked by shuffling them) each grow a branch: from beside the trunk's top, 2 to 6
    /// blocks climbing upwards, stepping outwards after the first and then, after two or
    /// more blocks up, one time in four.
    fn tree(&mut self, pos: [i32; 3], coral: Coral, rng: &mut Rng) -> bool {
        let mut at = pos;
        let trunk = rng.below(3) + 1;
        for _ in 0..trunk {
            if !self.place_block(at, coral, rng) {
                return true;
            }
            at = Direction::Up.step(at);
        }
        let top = at;
        let branches = rng.below(3) as usize + 2;
        let mut sides = Direction::HORIZONTAL;
        shuffle(&mut sides, rng);
        for &side in &sides[..branches] {
            let mut at = side.step(top);
            let length = rng.below(5) + 2;
            let mut climbed = 0;
            for j in 0..length {
                if !self.place_block(at, coral, rng) {
                    break;
                }
                climbed += 1;
                at = Direction::Up.step(at);
                if j == 0 || (climbed >= 2 && rng.next_f64() < 0.25) {
                    at = side.step(at);
                    climbed = 0;
                }
            }
        }
        true
    }

    /// `CoralClawFeature`: a block at `pos` (or nothing, and failure), then a random
    /// facing, and 2 or 3 of that facing and the sides either side of it (picked by
    /// shuffling them) each grow an arm. An arm starts beside `pos` (and a block up, for
    /// the sides), runs 1 or 2 blocks along its way (the facing; for a side, the side or
    /// up, at random), then back a step and up one, and reaches 2 to 4 blocks (3 to 5
    /// from a side) along the facing, stepping up one time in four, until a block won't
    /// go in.
    fn claw(&mut self, pos: [i32; 3], coral: Coral, rng: &mut Rng) -> bool {
        if !self.place_block(pos, coral, rng) {
            return false;
        }
        let facing = Direction::HORIZONTAL[rng.below(4) as usize];
        let arms = rng.below(2) as usize + 2;
        let mut ways = [facing, facing.clockwise(), facing.counter_clockwise()];
        shuffle(&mut ways, rng);
        for &way in &ways[..arms] {
            let mut at = way.step(pos);
            let base = rng.below(2) + 1;
            let (along, reach) = if way == facing {
                (facing, rng.below(3) + 2)
            } else {
                at = Direction::Up.step(at);
                let along = [way, Direction::Up][rng.below(2) as usize];
                (along, rng.below(3) + 3)
            };
            for _ in 0..base {
                if !self.place_block(at, coral, rng) {
                    break;
                }
                at = along.step(at);
            }
            at = Direction::Up.step(along.opposite().step(at));
            for _ in 0..reach {
                at = facing.step(at);
                if !self.place_block(at, coral, rng) {
                    break;
                }
                if rng.next_f64() < 0.25 {
                    at = Direction::Up.step(at);
                }
            }
        }
        true
    }

    /// Every block the reefs put in, as they stand now, in the order first put in.
    pub fn blocks(&self) -> impl Iterator<Item = ([i32; 3], TerrainBlock)> + '_ {
        self.placed.iter().copied()
    }
}

/// A chunk's reefs, if a biome around it has them, as [`Step::LargeFeatures`]
/// placements with [`Condition::Coral`].
///
/// For each shape in TFC's order (mushroom, tree, claw), from its own random numbers
/// (TFC seeds every feature separately): if the chunk's corner is warm enough
/// ([`CLIMATE`], at the bottom of the world, where the temperature isn't cooled),
/// [`reef_count`] reefs, each at a random column of the chunk, on its sea floor
/// ([`Reef::grow`]).
///
/// * `out`: Where they go.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `climate`: The chunk's climate.
/// * `seed`: The world seed.
/// * `nearby`: Whether any biome in the chunk or the 8 around it has reefs.
///
/// Returns how many blocks it placed.
pub fn place_reefs(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    climate: &ChunkClimate,
    seed: u64,
    nearby: bool,
) -> usize {
    if !nearby {
        return 0;
    }
    grow_reefs(
        out,
        ground,
        (chunk_x, chunk_z),
        climate,
        (seed, CORAL_SALT),
        |_, _| true,
    )
}

/// Where on an atoll corals grow (TFC's `atoll` placement): a band outside the ring's top.
const ATOLL_BAND: NearCentre = NearCentre {
    kind: CentredKind::Atolls,
    variant: None,
    hash: (0.0, 1.0),
    spot: Spot::Ring(0.3, 0.42),
};

/// Salt for the atoll reefs' random numbers.
const ATOLL_SALT: u64 = 0x61_746f_6c6c; // "atoll"

/// A chunk's reefs round an atoll (TFC's `atoll_corals`): as [`place_reefs`], but only those
/// whose column is in [`ATOLL_BAND`].
///
/// * `out`: Where they go.
/// * `ground`: The ground around the chunk.
/// * `chunk`: The chunk, in chunks.
/// * `climate`: The chunk's climate.
/// * `volcanoes`: The atolls' noise, and the biomes.
/// * `seed`: The world seed.
///
/// Returns how many blocks it placed.
pub fn place_atoll_reefs(
    out: &mut Placements,
    ground: &impl Ground,
    chunk: (i32, i32),
    climate: &ChunkClimate,
    volcanoes: &Volcanoes,
    seed: u64,
) -> usize {
    grow_reefs(out, ground, chunk, climate, (seed, ATOLL_SALT), |x, z| {
        ATOLL_BAND.find(volcanoes, x, z).is_some()
    })
}

/// Grows a chunk's reefs: see [`place_reefs`].
///
/// * `seed`, `salt`: The world seed, and what tells their random numbers from others'.
/// * `fits`: Whether a reef can start in a column.
///
/// Returns how many blocks it placed.
fn grow_reefs(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    climate: &ChunkClimate,
    (seed, salt): (u64, u64),
    fits: impl Fn(i32, i32) -> bool,
) -> usize {
    let (x0, z0) = (16 * chunk_x, 16 * chunk_z);
    let mut reef = Reef::new(ground);
    for (i, shape) in Shape::ALL.into_iter().enumerate() {
        let mut rng = Rng::from_parts(&[
            seed,
            salt,
            i as u64,
            chunk_x as u32 as u64,
            chunk_z as u32 as u64,
        ]);
        if !CLIMATE.fits_column(climate.at(x0, z0), MIN_Y, &mut rng) {
            continue;
        }
        for _ in 0..reef_count(x0, z0) {
            let x = x0 + rng.below(16) as i32;
            let z = z0 + rng.below(16) as i32;
            if !fits(x, z) {
                continue;
            }
            let pos = [x, ground.height(x, z) + 1, z];
            reef.grow(shape, pos, &mut rng);
        }
    }
    let mut placed = 0;
    for (pos, block) in reef.blocks() {
        out.push(
            Step::LargeFeatures,
            Placement {
                pos,
                block,
                condition: Condition::Coral,
            },
        );
        placed += 1;
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fill::SEA_LEVEL_Y,
        rock::Rock,
        surface::{ChunkClimate, ColumnClimate},
    };

    /// A sea for tests: flat ground at `floor`, `water` over it up to sea level.
    struct Sea {
        floor: i32,
        water: Fluid,
    }

    impl Ground for Sea {
        fn height(&self, _: i32, _: i32) -> i32 {
            self.floor
        }
        fn solid(&self, _: i32, y: i32, _: i32) -> bool {
            y <= self.floor
        }
        fn fluid(&self, _: i32, y: i32, _: i32) -> Option<Fluid> {
            (y > self.floor && y < SEA_LEVEL_Y).then_some(self.water)
        }
        fn block(&self, _: i32, _: i32, _: i32) -> Option<TerrainBlock> {
            None
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Granite
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            SEA_LEVEL_Y as f64
        }
    }

    const DEEP: Sea = Sea {
        floor: 40,
        water: Fluid::Salt,
    };

    fn warm() -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature: 25.0,
            ..ColumnClimate::MILD
        })
    }

    fn reefs(ground: &Sea, climate: &ChunkClimate, seed: u64) -> Placements {
        let mut out = Placements::new(0, 0);
        place_reefs(&mut out, ground, (0, 0), climate, seed, true);
        out
    }

    #[test]
    fn coral_blocks_need_salt_water_with_salt_water_above() {
        let sea = DEEP;
        let mut reef = Reef::new(&sea);
        let mut rng = Rng::new(1);
        // In the ground, no.
        assert!(!reef.place_block([0, 40, 0], Coral::Fire, &mut rng));
        // The top layer of the sea: air above, no.
        assert!(!reef.place_block([0, SEA_LEVEL_Y - 1, 0], Coral::Fire, &mut rng));
        // On the sea floor, yes; then not again in the same place.
        assert!(reef.place_block([0, 41, 0], Coral::Fire, &mut rng));
        assert!(!reef.place_block([0, 41, 0], Coral::Fire, &mut rng));
        let fresh = Sea {
            floor: 40,
            water: Fluid::Fresh,
        };
        let mut reef = Reef::new(&fresh);
        assert!(!reef.place_block([0, 41, 0], Coral::Fire, &mut rng));
    }

    #[test]
    fn a_coral_block_can_go_over_a_standing_coral_but_not_a_wall_fan() {
        let sea = DEEP;
        let mut reef = Reef::new(&sea);
        let mut rng = Rng::new(1);
        reef.set([0, 45, 0], TerrainBlock::Coral(Coral::Horn, CoralForm::Fan));
        assert!(reef.place_block([0, 45, 0], Coral::Tube, &mut rng));
        assert_eq!(
            reef.placed_at([0, 45, 0]),
            Some(TerrainBlock::CoralBlock(Coral::Tube))
        );
        let wall = TerrainBlock::Coral(Coral::Horn, CoralForm::WallFan(Direction::North));
        reef.set([5, 45, 0], wall);
        assert!(!reef.place_block([5, 45, 0], Coral::Tube, &mut rng));
    }

    #[test]
    fn coral_blocks_grow_plants_on_top_and_fans_on_their_sides() {
        let sea = DEEP;
        let mut reef = Reef::new(&sea);
        let mut rng = Rng::new(7);
        let mut tops = 0;
        let mut walls = 0;
        // Well apart, so they don't touch.
        for i in 0..400 {
            let pos = [4 * i, 41, 0];
            assert!(reef.place_block(pos, Coral::Brain, &mut rng));
            if let Some(TerrainBlock::Coral(_, form)) = reef.placed_at(Direction::Up.step(pos)) {
                assert!(matches!(form, CoralForm::Plant | CoralForm::Fan));
                tops += 1;
            }
            for side in Direction::HORIZONTAL {
                if let Some(block) = reef.placed_at(side.step(pos)) {
                    assert!(
                        matches!(block, TerrainBlock::Coral(_, CoralForm::WallFan(f)) if f == side),
                        "a wall fan faces away from its block: {block:?}"
                    );
                    walls += 1;
                }
            }
        }
        // About a quarter topped, and a fifth of the sides hung.
        assert!((70..130).contains(&tops), "{tops} tops");
        assert!((260..380).contains(&walls), "{walls} wall fans");
    }

    #[test]
    fn a_mushroom_is_a_hollow_box_without_edges() {
        let sea = DEEP;
        for seed in 0..20 {
            let mut reef = Reef::new(&sea);
            let mut rng = Rng::new(seed);
            reef.mushroom([0, 50, 0], Coral::Bubble, &mut rng);
            let blocks: Vec<[i32; 3]> = reef
                .blocks()
                .filter(|(_, b)| matches!(b, TerrainBlock::CoralBlock(_)))
                .map(|(p, _)| p)
                .collect();
            // Faces at least 2 blocks across inside their edges: some always go in.
            assert!(blocks.len() > 10, "{}", blocks.len());
            let range = |i: usize| {
                let values = blocks.iter().map(|p| p[i]);
                (values.clone().min().unwrap(), values.max().unwrap())
            };
            let (xs, ys, zs) = (range(0), range(1), range(2));
            // Sunk 1 to 3 below where it started, 4 to 6 across each way.
            assert!((47..=49).contains(&ys.0), "{ys:?}");
            for (lo, hi) in [xs, ys, zs] {
                assert!((3..=6).contains(&(hi - lo)), "{lo}..{hi}");
            }
            for p in &blocks {
                let at_edge = [xs, ys, zs]
                    .iter()
                    .zip(p)
                    .filter(|&(&(lo, hi), &v)| v == lo || v == hi)
                    .count();
                assert_eq!(at_edge, 1, "{p:?} is on a face, not an edge or inside");
            }
        }
    }

    #[test]
    fn a_tree_starts_with_a_trunk_on_the_sea_floor() {
        let sea = DEEP;
        let mut reef = Reef::new(&sea);
        let mut rng = Rng::new(11);
        assert!(reef.grow(Shape::Tree, [0, 41, 0], &mut rng));
        assert!(matches!(
            reef.placed_at([0, 41, 0]),
            Some(TerrainBlock::CoralBlock(_))
        ));
        // Every coral block is one colour.
        let colours: std::collections::HashSet<_> = reef
            .blocks()
            .filter_map(|(_, b)| match b {
                TerrainBlock::CoralBlock(c) => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(colours.len(), 1);
    }

    #[test]
    fn a_claw_fails_where_its_first_block_cant_go() {
        let sea = DEEP;
        let mut reef = Reef::new(&sea);
        let mut rng = Rng::new(5);
        assert!(!reef.grow(Shape::Claw, [0, 30, 0], &mut rng));
        assert_eq!(reef.blocks().count(), 0);
        assert!(reef.grow(Shape::Claw, [0, 41, 0], &mut rng));
        assert!(reef.blocks().count() > 1);
    }

    #[test]
    fn shuffling_keeps_every_item_once() {
        let mut rng = Rng::new(9);
        for _ in 0..50 {
            let mut sides = Direction::HORIZONTAL;
            shuffle(&mut sides, &mut rng);
            for d in Direction::HORIZONTAL {
                assert_eq!(sides.iter().filter(|&&s| s == d).count(), 1);
            }
        }
    }

    #[test]
    fn reef_counts_run_from_none_to_fourteen() {
        let counts: Vec<u32> = (0..200)
            .flat_map(|i| (0..200).map(move |j| reef_count(16 * i, 16 * j)))
            .collect();
        assert!(counts.iter().all(|&c| c <= 14));
        assert!(counts.iter().any(|&c| c <= 2) && counts.iter().any(|&c| c >= 12));
        // Patches: neighbouring chunks are close.
        assert!(reef_count(0, 0).abs_diff(reef_count(16, 0)) <= 2);
    }

    #[test]
    fn reefs_need_warm_salt_water_and_a_reef_biome() {
        let warm = warm();
        let placed = reefs(&DEEP, &warm, 42);
        let blocks = placed.step(Step::LargeFeatures);
        assert!(!blocks.is_empty() || reef_count(0, 0) == 0);
        assert!(blocks.iter().all(|p| p.condition == Condition::Coral));
        // Too cold.
        let cold = ChunkClimate::uniform(ColumnClimate::MILD);
        assert!(reefs(&DEEP, &cold, 42).step(Step::LargeFeatures).is_empty());
        // Fresh water.
        let lake = Sea {
            floor: 40,
            water: Fluid::Fresh,
        };
        assert!(reefs(&lake, &warm, 42).step(Step::LargeFeatures).is_empty());
        // No reef biome nearby.
        let mut out = Placements::new(0, 0);
        assert_eq!(place_reefs(&mut out, &DEEP, (0, 0), &warm, 42, false), 0);
    }
}
