//! How TFC's flowers, ferns, shrubs and tall grasses look: their models, already baked
//! into quads, and which one a plant shows where it stands at this time of year. A
//! two-block-tall plant has a look for each half ([`tall_look`]); each half is meshed on
//! its own, in its own cell.
//!
//! A plant can look different in two ways:
//!
//! - **By position.** Some have several models picked at random (a dead bush is large
//!   or small; a flowerbed has one to four flowers): [`PlantLook::variant`] picks one
//!   from a hash of the column, so it's the same every time it's meshed.
//! - **By season.** Most go through six stages a year (TFC's `PlantBlockModel`):
//!   sprouting, budding, blooming, seeding, dying, dormant. When each starts is set per
//!   plant ([`Lifecycle`]), shifted at random by up to half a year by position, more so
//!   in warm (or, for wet-season bloomers, steady-rainfall) places, so a meadow doesn't
//!   flower all at once. See [`Lifecycle::stage`].
//!
//! Some are drawn in parts, one per direction they have, as TFC's multipart models are
//! ([`PlantParts`]): the ocean plants clinging to rock (a part per face they cling to),
//! starfish and large anemones (one, the way they face) and giant kelp (a part per
//! neighbour a stem joins; a flower, the way it faces).
//!
//! The tables are generated from TFC's assets into [`table`].
//!
//! Nothing here knows about chunks or wgpu.

pub mod table;

use worldgen::{
    bamboo::{Bamboo, BambooLeaves},
    berries::BerryBush,
    coral::CoralForm,
    crops::Crop,
    direction::{Direction, Directions},
    fruit_trees::FruitTree,
    plants::{
        ColumnPlant, Coral, CreepingPlant, Groundcover, Half, Kelp, KelpPart, Plant,
        RotatablePlant, TallPlant,
    },
    wood::Wood,
};

use crate::{blocks::appearance::ColourMap, meshing::mesh::Face};

/// One of the plant textures: a PNG, and which 16x16 tile of it to use. Most are 16x16,
/// so tile `[0, 0]` is the whole image. A few of TFC's plants have 32x32 textures (drawn
/// over two blocks): each of their tiles is a texture of its own, and the generator cuts
/// their quads to match, so no detail is lost.
#[derive(Clone, Copy, Debug)]
pub struct PlantTexture {
    pub png: &'static [u8],
    /// Which tile: `[column, row]`, counted in tiles from the top left.
    pub tile: [u8; 2],
}

/// One face of a plant's model, baked: where its corners are and what part of which
/// texture it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantQuad {
    /// The corners, in blocks from the cell's corner, counter-clockwise as seen from the
    /// side that's drawn. Can reach outside the cell (TFC's large plants do).
    pub corners: [[f32; 3]; 4],
    /// Each corner's texture coordinates, 0 to 1.
    pub uvs: [[f32; 2]; 4],
    /// Which of the plant's textures it shows: an index into its
    /// [`PlantLook::textures`].
    pub texture: u8,
    /// Whether it's tinted by the plant's colour map (a model face's `tintindex`).
    pub tinted: bool,
    /// The face it's shaded as. Faces the model marks unshaded are [`Face::PosY`], drawn
    /// at full brightness, as crosses are.
    pub face: Face,
}

/// Shorthand for the generated tables.
pub(crate) const fn q(
    corners: [[f32; 3]; 4],
    uvs: [[f32; 2]; 4],
    texture: u8,
    tinted: bool,
    face: Face,
) -> PlantQuad {
    PlantQuad {
        corners,
        uvs,
        texture,
        tinted,
        face,
    }
}

/// A stage of a plant's year, in the order [`PlantLook::variants`] lists their models.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    Dormant,
    Sprouting,
    Budding,
    Blooming,
    Seeding,
    Dying,
}

/// When a plant's stages fall in the year (fields of TFC's `Plant`), as fractions of a
/// year from the start of its year.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lifecycle {
    /// Blooms in the wet season (its year starts by rainfall) rather than in summer.
    pub wet_season: bool,
    /// When its year starts, before the random shift.
    pub bloom_offset: f32,
    /// When blooming ends, then seeding, dying, dormancy and sprouting: each after
    /// the start of its year. After sprouting it's budding until the next bloom.
    pub blooming_end: f32,
    pub seeding_end: f32,
    pub dying_end: f32,
    pub dormant_end: f32,
    pub sprouting_end: f32,
}

impl Lifecycle {
    /// Which stage a plant is in (TFC's `PlantBlockModel.getModelFromBlockState`).
    ///
    /// Its year starts at `bloom_offset`, plus half a year (or for wet-season plants, a
    /// whole year if the wet season comes in winter, half if in summer), plus a random
    /// shift. The shift is up to ±0.5 of a year: as much as that in hot places (26 °C
    /// and up, falling to ±0.03 at 16 °C and below), or for wet-season plants, where
    /// the rainfall barely changes through the year (falling to ±0.03 at a variance of
    /// 0.3). A shift of more than a quarter of a year also means the plant never goes
    /// dormant: where it would be dying, dormant or sprouting, it's budding, blooming
    /// or seeding instead, as in the tropics.
    ///
    /// Assumes the northern hemisphere, as TFC's default world does.
    ///
    /// * `time`: The time of year, 0 to 1.
    /// * `random`: 0 to 1, picked by the plant's position.
    /// * `temperature`: The average temperature where it is, cooled for height, °C.
    /// * `rain_variance`: How the rainfall changes through the year, -1 to 1.
    pub fn stage(&self, time: f32, random: f32, temperature: f32, rain_variance: f32) -> Stage {
        let (scale, start) = if self.wet_season {
            let scale = clamped_map(rain_variance.abs(), 0.0, 0.3, 0.5, 0.03);
            (
                scale,
                self.bloom_offset + if rain_variance < 0.0 { 1.0 } else { 1.5 },
            )
        } else {
            (
                clamped_map(temperature, 16.0, 26.0, 0.03, 0.5),
                self.bloom_offset + 1.5,
            )
        };
        // Java's nextFloat(-scale, scale), then % 1.
        let start = (start - scale + random * 2.0 * scale).rem_euclid(1.0);
        let non_dormant = scale > 0.25;

        let time = if time < start { time + 1.0 } else { time };
        use Stage::*;
        if time < start + self.blooming_end {
            Blooming
        } else if time < start + self.seeding_end {
            Seeding
        } else if time < start + self.dying_end {
            if non_dormant { Budding } else { Dying }
        } else if time < start + self.dormant_end {
            if non_dormant { Blooming } else { Dormant }
        } else if time < start + self.sprouting_end {
            if non_dormant { Seeding } else { Sprouting }
        } else {
            Budding
        }
    }
}

/// Minecraft's `Mth.clampedMap`: `value` mapped from `from0..from1` to `to0..to1`,
/// held at the ends.
fn clamped_map(value: f32, from0: f32, from1: f32, to0: f32, to1: f32) -> f32 {
    let t = ((value - from0) / (from1 - from0)).clamp(0.0, 1.0);
    to0 + t * (to1 - to0)
}

/// Everything about how one plant looks (or one half of a tall plant).
#[derive(Debug, PartialEq)]
pub struct PlantLook {
    /// Its textures, as layers counted from the first plant texture: the index into
    /// [`table::PLANT_TEXTURES`].
    pub textures: &'static [u16],
    /// Its models by position, each with a weight (how likely it is) and one model per
    /// [`Stage`], in `Stage` order. Most plants have one.
    pub variants: &'static [(u32, [&'static [PlantQuad]; 6])],
    /// The colour map its tinted faces take, if it has any.
    pub colour: Option<ColourMap>,
    /// Whether it's nudged off the centre of its cell, as grasses are (TFC's
    /// `OffsetType.XZ`: flowers yes, shrubs and flowerbeds no).
    pub offset: bool,
    /// When its stages fall.
    pub lifecycle: Lifecycle,
}

impl PlantLook {
    /// Whether it looks different at different stages of its life, so its mesh changes
    /// with the time of year. Most plants don't (one model for every stage).
    pub fn seasonal(&self) -> bool {
        self.variants
            .iter()
            .any(|(_, models)| models.iter().any(|m| *m != models[0]))
    }

    /// The models (one per stage) a plant shows at a position, by weight.
    ///
    /// * `hash`: Any number picked by the position.
    pub fn variant(&self, hash: u32) -> &[&'static [PlantQuad]; 6] {
        let total: u32 = self.variants.iter().map(|(weight, _)| weight).sum();
        let mut pick = hash % total;
        for (weight, models) in self.variants {
            if pick < *weight {
                return models;
            }
            pick -= weight;
        }
        unreachable!("pick is below the total weight")
    }
}

/// How a plant looks.
pub fn look(plant: Plant) -> &'static PlantLook {
    &table::PLANT_LOOKS[plant as usize]
}

/// How one half of a tall plant looks. Some halves draw nothing (a tall grass's upper
/// half, when its lower half's model reaches up through both cells): their models are
/// empty.
///
/// * `plant`: The plant.
/// * `half`: Which half.
pub fn tall_look(plant: TallPlant, half: Half) -> &'static PlantLook {
    let index = match half {
        Half::Lower => 0,
        Half::Upper => 1,
    };
    &table::TALL_PLANT_LOOKS[plant as usize][index]
}

/// How one part of a kelp column looks: its body (repeated up the column) or its head.
///
/// * `kelp`: The kelp.
/// * `part`: Which part.
pub fn kelp_look(kelp: Kelp, part: KelpPart) -> &'static PlantLook {
    let index = match part {
        KelpPart::Body => 0,
        KelpPart::Head => 1,
    };
    &table::KELP_LOOKS[kelp as usize][index]
}

/// How one part of a column plant looks (a hanging vine, tree fern and the like): its
/// body (along the column) or its head (at its end).
///
/// * `plant`: The plant.
/// * `part`: Which part.
pub fn column_look(plant: ColumnPlant, part: KelpPart) -> &'static PlantLook {
    let index = match part {
        KelpPart::Body => 0,
        KelpPart::Head => 1,
    };
    &table::COLUMN_LOOKS[plant as usize][index]
}

/// How a wild crop (or one half of a tall one) looks: not ripe, then ripe. A crop one
/// block tall has nothing for its upper half.
///
/// * `crop`: The crop.
/// * `half`: Which half.
pub fn crop_looks(crop: Crop, half: Half) -> &'static [PlantLook; 2] {
    let index = match half {
        Half::Lower => 0,
        Half::Upper => 1,
    };
    &table::CROP_LOOKS[crop as usize][index]
}

/// The first and last months in which wild crops are ripe, inclusive, counting January
/// as 0: June and October (TFC's `wildCropMaturityStartMonth` and
/// `wildCropMaturityEndMonth` defaults).
pub const CROPS_RIPE: (u32, u32) = (5, 9);

/// Whether wild crops are ripe at a time of year (TFC's `WildCropBlock.isMature`, for the
/// northern hemisphere): in a month from June to October.
///
/// * `time_of_year`: 0 (the start of January) to 1.
pub fn crop_ripe(time_of_year: f32) -> bool {
    let month = (time_of_year.rem_euclid(1.0) * 12.0) as u32 % 12;
    (CROPS_RIPE.0..=CROPS_RIPE.1).contains(&month)
}

/// Where a berry bush, a fruit tree's leaves or a banana is in its year (TFC's
/// `Lifecycle`, in its order), which changes how it's drawn: bare, in leaf, in flower, in
/// fruit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FruitLifecycle {
    /// Resting: bare, dry-looking twigs.
    Dormant,
    /// Growing: in leaf.
    Healthy,
    /// In flower.
    Flowering,
    /// With ripe berries on it.
    Fruiting,
}

/// The lifecycle a year of them gives at a time of year: the month's (northern
/// hemisphere). TFC moves a plant there a step at a time as it's ticked; here it's simply
/// there.
///
/// * `year`: The lifecycle in each month, January first (TFC's `FruitBlocks` tables:
///   [`bush_year`], [`fruit_tree_year`], [`table::BANANA_LIFECYCLES`]).
/// * `time_of_year`: 0 (the start of January) to 1.
///
/// Returns the lifecycle.
pub fn lifecycle_at(year: &[FruitLifecycle; 12], time_of_year: f32) -> FruitLifecycle {
    let month = (time_of_year.rem_euclid(1.0) * 12.0) as usize % 12;
    year[month]
}

/// A berry bush's lifecycle in each month, January first.
///
/// * `bush`: The bush.
pub fn bush_year(bush: BerryBush) -> &'static [FruitLifecycle; 12] {
    &table::BUSH_LIFECYCLES[bush as usize]
}

/// A fruit tree's lifecycle in each month, January first (its leaves follow it).
///
/// * `tree`: The tree.
pub fn fruit_tree_year(tree: FruitTree) -> &'static [FruitLifecycle; 12] {
    &table::FRUIT_TREE_LIFECYCLES[tree as usize]
}

/// How a fruit tree's branch looks: its core, then a part for each direction it can join,
/// in `Direction::ALL` order.
///
/// * `tree`: The tree.
pub fn fruit_branch_looks(tree: FruitTree) -> &'static [PlantLook; 7] {
    &table::FRUIT_BRANCH_LOOKS[tree as usize]
}

/// How a fruit tree's leaves look (a cube: only their one texture is used), one look per
/// lifecycle, in [`FruitLifecycle`] order.
///
/// * `tree`: The tree.
pub fn fruit_leaves_looks(tree: FruitTree) -> &'static [PlantLook; 4] {
    &table::FRUIT_LEAVES_LOOKS[tree as usize]
}

/// How a block of a banana plant looks, one look per lifecycle, in [`FruitLifecycle`]
/// order. Only its top (stage 2) changes through the year.
///
/// * `stage`: Its stage: 0 and 1 trunk, 2 the top (anything past 2 counts as 2).
pub fn banana_looks(stage: u8) -> &'static [PlantLook; 4] {
    &table::BANANA_LOOKS[(stage as usize).min(2)]
}

/// How a berry bush looks at a stage (0 to 2: small to a full block), one look per
/// lifecycle, in [`FruitLifecycle`] order.
///
/// * `bush`: The bush.
/// * `stage`: Its stage (anything past 2 counts as 2).
///
/// Returns the four looks.
pub fn bush_looks(bush: BerryBush, stage: u8) -> &'static [PlantLook; 4] {
    &table::BUSH_LOOKS[bush as usize][(stage as usize).min(2)]
}

/// How a spreading bush's cane looks, facing a way, one look per lifecycle, in
/// [`FruitLifecycle`] order. Only the spreading bushes have canes; for any other bush (or
/// an up or down facing, which no cane has) this gives `None`.
///
/// * `bush`: The bush the cane belongs to.
/// * `facing`: The way it faces: away from its bush.
///
/// Returns the four looks.
pub fn cane_looks(bush: BerryBush, facing: Direction) -> Option<&'static [PlantLook; 4]> {
    let side = match facing {
        Direction::North => 0,
        Direction::South => 1,
        Direction::West => 2,
        Direction::East => 3,
        Direction::Up | Direction::Down => return None,
    };
    table::CANE_LOOKS
        .get(bush as usize)
        .map(|looks| &looks[side])
}

/// How one block of a krummholz looks: its body, or the tip at the top of its column.
///
/// * `wood`: Its species: one of [`table::KRUMMHOLZ_WOODS`].
/// * `tip`: Whether it's the tip.
///
/// Panics for a wood that has no krummholz.
pub fn krummholz_look(wood: Wood, tip: bool) -> &'static PlantLook {
    let index = table::KRUMMHOLZ_WOODS
        .iter()
        .position(|&w| w == wood)
        .unwrap_or_else(|| panic!("{wood:?} has no krummholz"));
    &table::KRUMMHOLZ_LOOKS[index][tip as usize]
}

/// How a living coral looks: its plant (a cross), its fan, or its wall fan facing a way.
///
/// * `coral`: Its colour.
/// * `form`: Plant, fan or wall fan.
///
/// # Panics
///
/// Panics for a wall fan facing up or down, which corals never do.
pub fn coral_look(coral: Coral, form: CoralForm) -> &'static PlantLook {
    let index = match form {
        CoralForm::Plant => 0,
        CoralForm::Fan => 1,
        CoralForm::WallFan(Direction::Up | Direction::Down) => {
            panic!("a wall fan faces sideways")
        }
        // The table's wall fans follow `Direction::ALL` from north.
        CoralForm::WallFan(facing) => facing as usize,
    };
    &table::CORAL_LOOKS[coral as usize][index]
}

/// A coral block's texture: an index into [`table::PLANT_TEXTURES`].
///
/// * `coral`: Its colour.
pub fn coral_block_texture(coral: Coral) -> u16 {
    table::CORAL_BLOCK_TEXTURES[coral as usize]
}

/// How a groundcover item (a shell, seaweed, driftwood, guano) looks: one of its models,
/// each turned four ways, picked by where it is.
///
/// * `item`: The item.
pub fn groundcover_look(item: Groundcover) -> &'static PlantLook {
    &table::GROUNDCOVER_LOOKS[item as usize]
}

/// A plant drawn in parts, one per direction it has (TFC's multipart models, whose
/// parts each apply when their direction is set): its part for each direction, closed
/// and open, and which directions it has.
///
/// TFC's ocean plants have an `open` property, set when they're placed in salt water:
/// open anemones spread their tentacles, closed ones (above the water at low tide) pull
/// them in. Plants without one have the same parts both ways.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantParts {
    /// Its part for each direction, in `Direction::ALL` order, closed.
    pub closed: &'static [PlantLook; 6],
    /// Its part for each direction, open.
    pub open: &'static [PlantLook; 6],
    /// The directions it has: a part is drawn for each.
    pub directions: Directions,
}

impl PlantParts {
    /// The parts to draw, each with its direction, in `Direction::ALL` order.
    ///
    /// * `open`: Whether the plant is open (TFC's `open`).
    pub fn looks(self, open: bool) -> impl Iterator<Item = (Direction, &'static PlantLook)> {
        let looks = if open { self.open } else { self.closed };
        self.directions.iter().map(move |d| (d, &looks[d as usize]))
    }
}

/// How a creeping ocean plant (an anemone, barnacles, mussels) looks: a part on each face
/// of its cell it clings to.
///
/// * `plant`: The plant.
/// * `faces`: The faces it clings to.
pub fn creeping_parts(plant: CreepingPlant, faces: Directions) -> PlantParts {
    let [closed, open] = &table::CREEPING_LOOKS[plant as usize];
    PlantParts {
        closed,
        open,
        directions: faces,
    }
}

/// How a rotatable ocean plant (a starfish, a large anemone) looks: one part, the way it
/// faces, its back against the block it's attached to.
///
/// * `plant`: The plant.
/// * `facing`: Which way it faces.
pub fn rotatable_parts(plant: RotatablePlant, facing: Direction) -> PlantParts {
    let [closed, open] = &table::ROTATABLE_LOOKS[plant as usize];
    PlantParts {
        closed,
        open,
        directions: Directions::only(facing),
    }
}

/// How a block of giant kelp's stem looks: a part reaching to each neighbour it joins.
///
/// * `joins`: The neighbours it joins.
pub fn giant_kelp_parts(joins: Directions) -> PlantParts {
    PlantParts {
        closed: &table::GIANT_KELP_LOOKS,
        open: &table::GIANT_KELP_LOOKS,
        directions: joins,
    }
}

/// How jungle vines look: a part on each side they cling to.
///
/// * `sides`: The sides they cling to.
pub fn vine_parts(sides: Directions) -> PlantParts {
    PlantParts {
        closed: &table::JUNGLE_VINE_LOOKS,
        open: &table::JUNGLE_VINE_LOOKS,
        directions: sides,
    }
}

/// How a block of a saguaro's stem looks: a part reaching to each side it joins.
///
/// * `joins`: The sides it joins.
pub fn saguaro_parts(joins: Directions) -> PlantParts {
    PlantParts {
        closed: &table::SAGUARO_LOOKS,
        open: &table::SAGUARO_LOOKS,
        directions: joins,
    }
}

/// How a saguaro's fruit looks.
pub fn saguaro_fruit_look() -> &'static PlantLook {
    &table::SAGUARO_FRUIT_LOOK
}

/// How a block of bamboo looks.
///
/// * `kind`: Which bamboo.
/// * `leaves`: The leaves on it.
pub fn bamboo_look(kind: Bamboo, leaves: BambooLeaves) -> &'static PlantLook {
    &table::BAMBOO_LOOKS[kind as usize][leaves as usize]
}

/// How a giant kelp's flower looks: alive or dead, facing a way.
///
/// * `facing`: Which way it faces.
/// * `dead`: Whether it's dead (TFC's age 5).
pub fn giant_kelp_flower_parts(facing: Direction, dead: bool) -> PlantParts {
    let looks = &table::GIANT_KELP_FLOWER_LOOKS[usize::from(dead)];
    PlantParts {
        closed: looks,
        open: looks,
        directions: Directions::only(facing),
    }
}

/// A number picked by a column's position: the same every time. Different `salt`s give
/// unrelated numbers for the same column.
pub fn column_hash(x: i32, z: i32, salt: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (z as u32).wrapping_mul(0x85EB_CA77)
        ^ salt.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wild_crops_are_ripe_from_june_to_october() {
        let ripe: Vec<bool> = (0..12)
            .map(|m| crop_ripe((m as f32 + 0.5) / 12.0))
            .collect();
        assert_eq!(
            ripe,
            [
                false, false, false, false, false, true, true, true, true, true, false, false
            ]
        );
    }

    #[test]
    fn every_crop_looks_different_ripe_and_only_tall_ones_have_a_top() {
        use worldgen::crops::{Crop, CropKind};
        for crop in Crop::ALL {
            let [unripe, ripe] = crop_looks(crop, Half::Lower);
            assert!(!ripe.variant(0)[0].is_empty(), "{crop:?}");
            assert!(!unripe.variant(0)[0].is_empty(), "{crop:?}");
            assert_ne!(ripe.variant(0)[0], unripe.variant(0)[0], "{crop:?}");
            let tall = crop.kind() == CropKind::Tall;
            for top in crop_looks(crop, Half::Upper) {
                assert_eq!(!top.variant(0)[0].is_empty(), tall, "{crop:?}");
            }
            // The ripe look's grass is tinted with the grass colours, as TFC's are.
            assert_eq!(ripe.colour, Some(ColourMap::Grass), "{crop:?}");
        }
        let [_, wheat] = crop_looks(Crop::Wheat, Half::Lower);
        assert!(wheat.variant(0)[0].iter().any(|q| q.tinted));
    }

    #[test]
    fn a_blackberry_flowers_in_june_fruits_in_august_and_rests_in_winter() {
        let at = |month: f32| lifecycle_at(bush_year(BerryBush::Blackberry), (month + 0.5) / 12.0);
        assert_eq!(at(0.0), FruitLifecycle::Dormant);
        assert_eq!(at(3.0), FruitLifecycle::Healthy);
        assert_eq!(at(5.0), FruitLifecycle::Flowering);
        assert_eq!(at(7.0), FruitLifecycle::Fruiting);
        assert_eq!(at(11.0), FruitLifecycle::Dormant);
        // The strawberry runs the other way round the year (TFC's table).
        let strawberry =
            |month: f32| lifecycle_at(bush_year(BerryBush::Strawberry), (month + 0.5) / 12.0);
        assert_eq!(strawberry(2.0), FruitLifecycle::Fruiting);
        assert_eq!(strawberry(6.0), FruitLifecycle::Dormant);
    }

    #[test]
    fn every_bush_looks_different_by_lifecycle_and_only_spreading_ones_have_canes() {
        use worldgen::berries::BushKind;
        for bush in BerryBush::ALL {
            for stage in 0..3 {
                let looks = bush_looks(bush, stage);
                for look in looks {
                    assert!(!look.variant(0)[0].is_empty(), "{bush:?} {stage}");
                    assert_eq!(look.colour, None, "{bush:?}: TFC doesn't tint them");
                }
                // The same shape: each lifecycle has its own texture.
                assert_ne!(looks[0].textures, looks[3].textures, "{bush:?}");
            }
            // A bigger bush is a different shape.
            assert_ne!(
                bush_looks(bush, 0)[1].variant(0)[0],
                bush_looks(bush, 2)[1].variant(0)[0],
                "{bush:?}"
            );
            let spreading = bush.kind() == BushKind::Spreading;
            for facing in Direction::HORIZONTAL {
                assert_eq!(cane_looks(bush, facing).is_some(), spreading, "{bush:?}");
            }
        }
        assert!(cane_looks(BerryBush::Blackberry, Direction::Up).is_none());
        // Each facing turns the cane.
        let north = &cane_looks(BerryBush::Blackberry, Direction::North).unwrap()[1];
        let east = &cane_looks(BerryBush::Blackberry, Direction::East).unwrap()[1];
        assert_ne!(north.variant(0)[0], east.variant(0)[0]);
        assert_eq!(north.textures, east.textures);
    }

    #[test]
    fn column_plants_have_a_body_and_a_head_tinted_as_tfc_tints_them() {
        for plant in ColumnPlant::ALL {
            let body = column_look(plant, KelpPart::Body);
            let head = column_look(plant, KelpPart::Head);
            assert!(!std::ptr::eq(body, head), "{plant:?}");
            assert!(!body.variants.is_empty() && !head.variants.is_empty());
        }
        // Hanging vines take the foliage colour (TFC's WEEPING plants), lianas none.
        let vines = column_look(ColumnPlant::HangingVines, KelpPart::Body);
        assert_eq!(vines.colour, Some(ColourMap::Evergreen));
        assert_eq!(column_look(ColumnPlant::Liana, KelpPart::Head).colour, None);
        // The cycad's head is tinted, its trunk not.
        assert!(
            column_look(ColumnPlant::Cycad, KelpPart::Head)
                .colour
                .is_some()
        );
        assert_eq!(column_look(ColumnPlant::Cycad, KelpPart::Body).colour, None);
        // The flame vine flowers: its look changes with the year.
        assert!(column_look(ColumnPlant::FlameVine, KelpPart::Head).seasonal());
    }

    #[test]
    fn fruit_trees_and_bananas_change_through_the_year() {
        // A cherry flowers in April, fruits in June and rests from July (TFC's table).
        let cherry = fruit_tree_year(FruitTree::Cherry);
        assert_eq!(lifecycle_at(cherry, 3.5 / 12.0), FruitLifecycle::Flowering);
        assert_eq!(lifecycle_at(cherry, 5.5 / 12.0), FruitLifecycle::Fruiting);
        assert_eq!(lifecycle_at(cherry, 8.5 / 12.0), FruitLifecycle::Dormant);
        for tree in FruitTree::ALL {
            let looks = fruit_leaves_looks(tree);
            // Leaves are one texture, different in each lifecycle.
            for look in looks {
                assert_eq!(look.textures.len(), 1, "{tree:?}");
            }
            assert_ne!(looks[0].textures, looks[3].textures, "{tree:?}");
            // A branch's core and each of its six parts draw something.
            for (i, part) in fruit_branch_looks(tree).iter().enumerate() {
                assert!(!part.variant(0)[0].is_empty(), "{tree:?} part {i}");
            }
        }
        // Only the banana's top changes with the year.
        assert_eq!(
            banana_looks(0)[0].variant(0)[0],
            banana_looks(0)[3].variant(0)[0]
        );
        assert_ne!(
            banana_looks(2)[0].variant(0)[0],
            banana_looks(2)[3].variant(0)[0]
        );
        assert_eq!(
            lifecycle_at(&table::BANANA_LIFECYCLES, 8.5 / 12.0),
            FruitLifecycle::Fruiting
        );
    }

    const DEFAULT: Lifecycle = Lifecycle {
        wet_season: false,
        bloom_offset: -0.124,
        blooming_end: 0.25,
        seeding_end: 0.42,
        dying_end: 0.5,
        dormant_end: 0.75,
        sprouting_end: 0.88,
    };

    #[test]
    fn a_temperate_plant_runs_through_its_year_in_order() {
        // At 10 °C the shift is ±0.03; with random 0.5 it's none. The year starts at
        // -0.124 + 1.5 = 0.376 (mod 1).
        let at = |t: f32| DEFAULT.stage(t, 0.5, 10.0, 0.0);
        assert_eq!(at(0.40), Stage::Blooming);
        assert_eq!(at(0.376 + 0.30), Stage::Seeding);
        assert_eq!(at(0.376 + 0.45), Stage::Dying);
        assert_eq!(at((0.376 + 0.6) % 1.0), Stage::Dormant);
        assert_eq!(at((0.376 + 0.8) % 1.0), Stage::Sprouting);
        assert_eq!(at((0.376 + 0.95) % 1.0), Stage::Budding);
    }

    #[test]
    fn hot_places_never_go_dormant() {
        for i in 0..100 {
            let t = i as f32 / 100.0;
            for r in [0.0, 0.5, 0.99] {
                let s = DEFAULT.stage(t, r, 30.0, 0.0);
                assert!(
                    !matches!(s, Stage::Dormant | Stage::Dying | Stage::Sprouting),
                    "{t} {r}: {s:?}"
                );
            }
        }
    }

    #[test]
    fn the_shift_spreads_a_meadow_out() {
        // In a warm place, plants at the same time of year are at different stages.
        let stages: std::collections::HashSet<Stage> = (0..50)
            .map(|i| DEFAULT.stage(0.8, i as f32 / 50.0, 22.0, 0.0))
            .collect();
        assert!(stages.len() > 1);
    }

    #[test]
    fn variants_follow_their_weights() {
        let look = look(Plant::Sagebrush);
        assert!(look.variants.len() > 1);
        let heavy = look.variants[0].0;
        let total: u32 = look.variants.iter().map(|v| v.0).sum();
        let picks = (0..total * 100)
            .filter(|h| std::ptr::eq(look.variant(*h), &look.variants[0].1))
            .count();
        assert_eq!(picks as u32, heavy * 100);
    }

    #[test]
    fn every_quad_uses_one_of_its_plants_textures() {
        for plant in Plant::ALL {
            let look = look(plant);
            for (_, models) in look.variants {
                for model in models {
                    for quad in model.iter() {
                        assert!((quad.texture as usize) < look.textures.len(), "{plant:?}");
                    }
                }
            }
            for &t in look.textures {
                assert!((t as usize) < table::PLANT_TEXTURES.len());
            }
        }
    }

    #[test]
    fn a_cross_reaches_the_corners_like_minecrafts() {
        // Poppy is a plain cross: two planes, each drawn from both sides, from 0.05 to
        // 0.95 across the diagonal, a block tall.
        let quads = look(Plant::Poppy).variant(0)[Stage::Blooming as usize];
        assert_eq!(quads.len(), 4);
        for quad in quads {
            for [x, y, z] in quad.corners {
                assert!([0.05, 0.95].iter().any(|v| (x - v).abs() < 1e-4), "{x}");
                assert!([0.05, 0.95].iter().any(|v| (z - v).abs() < 1e-4), "{z}");
                assert!(y == 0.0 || y == 1.0);
            }
            assert_eq!(quad.face, Face::PosY, "crosses are unshaded");
        }
    }

    #[test]
    fn quads_stay_inside_their_tiles() {
        // A quad cut to a tile of a large texture shows only that tile: its texture
        // coordinates stay in 0..1.
        for look in &table::PLANT_LOOKS {
            for (_, models) in look.variants {
                for model in models {
                    for quad in model.iter() {
                        for [u, v] in quad.uvs {
                            assert!(
                                (-1e-4..=1.0001).contains(&u) && (-1e-4..=1.0001).contains(&v),
                                "{u} {v}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn large_textures_are_cut_into_tiles() {
        // Heather's 32x32 textures: several of its textures are tiles other than [0, 0].
        let look = look(Plant::Heather);
        assert!(
            look.textures
                .iter()
                .any(|&t| table::PLANT_TEXTURES[t as usize].tile != [0, 0])
        );
        assert!(look.textures.len() > 2);
    }

    #[test]
    fn every_tall_plant_has_a_look_for_each_half() {
        for plant in TallPlant::ALL {
            for half in Half::ALL {
                let look = tall_look(plant, half);
                assert!(!look.variants.is_empty(), "{plant:?} {half:?}");
                for (_, models) in look.variants {
                    for model in models {
                        for quad in model.iter() {
                            assert!((quad.texture as usize) < look.textures.len());
                        }
                    }
                }
            }
            // Something shows, in one half or the other.
            let drawn = |half| {
                tall_look(plant, half)
                    .variants
                    .iter()
                    .any(|(_, models)| models.iter().any(|m| !m.is_empty()))
            };
            assert!(drawn(Half::Lower) || drawn(Half::Upper), "{plant:?}");
        }
    }

    #[test]
    fn a_rose_is_a_cross_in_each_half() {
        // TFC's rose: a cross in the lower cell, another in the upper, each a block tall.
        for half in Half::ALL {
            let quads = tall_look(TallPlant::Rose, half).variant(0)[Stage::Blooming as usize];
            assert_eq!(quads.len(), 4, "{half:?}");
            for quad in quads {
                for [_, y, _] in quad.corners {
                    assert!(y == 0.0 || y == 1.0);
                }
            }
        }
    }

    #[test]
    fn a_tall_grass_draws_both_cells_from_its_lower_half() {
        // Switchgrass's upper half is TFC's `block/empty`; its lower half's model is two
        // blocks tall, and how tall depends on its age (four looks, one per age 0 to 3).
        let upper = tall_look(TallPlant::Switchgrass, Half::Upper);
        assert!(
            upper
                .variants
                .iter()
                .all(|(_, m)| m.iter().all(|q| q.is_empty()))
        );
        let lower = tall_look(TallPlant::Switchgrass, Half::Lower);
        assert_eq!(lower.variants.len(), 4);
        let top = |models: &[&[PlantQuad]; 6]| {
            models[Stage::Blooming as usize]
                .iter()
                .flat_map(|q| q.corners)
                .map(|[_, y, _]| y)
                .fold(0.0f32, f32::max)
        };
        assert!(
            top(&lower.variants[3].1) > 1.0,
            "the full height reaches the upper cell"
        );
        assert!(
            lower.colour == Some(ColourMap::TallGrass),
            "TFC's tall grass colours"
        );
    }

    #[test]
    fn some_tall_water_plants_draw_both_cells_from_their_upper_half() {
        // Cordgrass's lower half is TFC's `block/empty`: its upper half reaches down
        // into the lower cell.
        let lower = tall_look(TallPlant::Cordgrass, Half::Lower);
        assert!(lower.textures.is_empty());
        let upper = tall_look(TallPlant::Cordgrass, Half::Upper);
        let bottom = upper
            .variants
            .iter()
            .flat_map(|(_, models)| models[Stage::Blooming as usize].iter())
            .flat_map(|q| q.corners)
            .map(|[_, y, _]| y)
            .fold(f32::MAX, f32::min);
        assert!(bottom < 0.0, "it reaches the lower cell: {bottom}");
    }

    #[test]
    fn water_plants_take_the_colours_tfc_gives_them() {
        // Sago (fresh water) is a foliage type; gutweed (salt water) isn't, so it takes
        // the grass colours; cattails are tall but not tall grass.
        assert_eq!(look(Plant::Sago).colour, Some(ColourMap::Evergreen));
        assert_eq!(look(Plant::Gutweed).colour, Some(ColourMap::Grass));
        assert_eq!(
            tall_look(TallPlant::Cattail, Half::Lower).colour,
            Some(ColourMap::Grass)
        );
        assert_eq!(look(Plant::ManateeGrass).colour, None, "not tinted");
    }

    /// Every quad of every model of a look, at its first stage.
    fn quads(look: &PlantLook) -> impl Iterator<Item = &PlantQuad> {
        look.variants
            .iter()
            .flat_map(|(_, models)| models[0].iter())
    }

    #[test]
    fn every_kelp_and_groundcover_item_has_a_look() {
        let looks = Kelp::ALL
            .into_iter()
            .flat_map(|kelp| KelpPart::ALL.map(|part| kelp_look(kelp, part)))
            .chain(Groundcover::ALL.map(groundcover_look));
        for look in looks {
            assert!(quads(look).next().is_some(), "something to draw");
            for quad in quads(look) {
                assert!((quad.texture as usize) < look.textures.len());
            }
            assert_eq!(look.colour, None, "not tinted");
            assert!(!look.offset, "not nudged");
        }
    }

    #[test]
    fn kelp_fills_its_cell_top_to_bottom() {
        // Each part is a pair of crossed planes the height of the cell, so a column
        // joins up.
        for part in KelpPart::ALL {
            let ys: Vec<f32> = quads(kelp_look(Kelp::Winged, part))
                .flat_map(|q| q.corners)
                .map(|[_, y, _]| y)
                .collect();
            let lowest = ys.iter().copied().fold(f32::MAX, f32::min);
            let highest = ys.iter().copied().fold(f32::MIN, f32::max);
            assert_eq!((lowest, highest), (0.0, 1.0), "{part:?}");
        }
    }

    #[test]
    fn groundcover_lies_flat_and_turns_four_ways() {
        for item in Groundcover::ALL {
            let look = groundcover_look(item);
            // Driftwood has six models, the rest one, each turned four ways.
            assert_eq!(look.variants.len() % 4, 0, "{item:?}");
            let highest = quads(look)
                .flat_map(|q| q.corners)
                .map(|[_, y, _]| y)
                .fold(f32::MIN, f32::max);
            assert!(highest <= 1.0, "{item:?} stays in its cell: {highest}");
        }
    }

    /// Every part look of every plant drawn in parts, closed and open, with a name.
    fn part_looks() -> Vec<(String, &'static PlantLook)> {
        let all = Directions::all().last().expect("there are sets");
        let mut parts: Vec<(String, PlantParts)> = Vec::new();
        for plant in CreepingPlant::ALL {
            parts.push((format!("{plant:?}"), creeping_parts(plant, all)));
        }
        for plant in RotatablePlant::ALL {
            for facing in Direction::ALL {
                parts.push((
                    format!("{plant:?} {facing:?}"),
                    rotatable_parts(plant, facing),
                ));
            }
        }
        parts.push(("giant kelp".into(), giant_kelp_parts(all)));
        // Every side but underneath, where jungle vines never are.
        parts.push(("vines".into(), vine_parts(all.with(Direction::Down, false))));
        parts.push(("saguaro".into(), saguaro_parts(all)));
        for facing in Direction::ALL {
            for dead in [false, true] {
                let name = format!("flower {facing:?} dead {dead}");
                parts.push((name, giant_kelp_flower_parts(facing, dead)));
            }
        }
        parts
            .into_iter()
            .flat_map(|(name, parts)| {
                [false, true].into_iter().flat_map(move |open| {
                    let name = name.clone();
                    parts
                        .looks(open)
                        .map(move |(d, look)| (format!("{name} {d:?} open {open}"), look))
                })
            })
            .collect()
    }

    #[test]
    fn every_part_draws_something_from_its_own_textures_all_year() {
        let looks = part_looks();
        let creeping = CreepingPlant::ALL.len() * 6;
        assert_eq!(looks.len(), 2 * (creeping + 3 * 6 + 6 + 12 + 5 + 6));
        for (name, look) in looks {
            assert!(quads(look).next().is_some(), "{name}: something to draw");
            for quad in quads(look) {
                assert!((quad.texture as usize) < look.textures.len(), "{name}");
            }
            // No seasons but the morning glory's flowers: every stage is the same model.
            if !name.starts_with("MorningGlory") {
                assert!(!look.seasonal(), "{name}");
            }
            assert!(!look.offset, "{name}: not nudged");
        }
    }

    #[test]
    fn a_part_is_drawn_for_each_direction_set() {
        let faces = Directions::only(Direction::Down).with(Direction::East, true);
        let parts = creeping_parts(CreepingPlant::Barnacles, faces);
        let directions: Vec<Direction> = parts.looks(true).map(|(d, _)| d).collect();
        assert_eq!(directions, [Direction::Down, Direction::East]);
        assert_eq!(
            creeping_parts(CreepingPlant::Mussels, Directions::NONE)
                .looks(false)
                .count(),
            0
        );
    }

    #[test]
    fn barnacles_lie_against_the_face_they_cling_to() {
        // The part for a face is a thin layer on that side of the cell.
        let parts = creeping_parts(CreepingPlant::Barnacles, Directions::NONE);
        let extent = |d: Direction, axis: usize| {
            quads(&parts.closed[d as usize])
                .flat_map(|q| q.corners)
                .map(|c| c[axis])
                .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
        };
        let (_, top_of_down) = extent(Direction::Down, 1);
        assert!(top_of_down < 0.25, "{top_of_down}");
        let (bottom_of_up, _) = extent(Direction::Up, 1);
        assert!(bottom_of_up > 0.75, "{bottom_of_up}");
        let (west_of_east, _) = extent(Direction::East, 0);
        assert!(west_of_east > 0.75, "{west_of_east}");
        let (_, north_reach) = extent(Direction::North, 2);
        assert!(north_reach < 0.25, "{north_reach}");
    }

    #[test]
    fn open_anemones_look_different_from_closed_ones() {
        let parts = creeping_parts(CreepingPlant::AnemonePurple, Directions::NONE);
        assert_ne!(parts.open[0], parts.closed[0]);
        let stem = giant_kelp_parts(Directions::NONE);
        assert_eq!(stem.open, stem.closed);
    }

    #[test]
    fn the_woods_with_krummholz_are_the_forests_krummholz_species() {
        let forest: Vec<Wood> = worldgen::trees::table::FOREST_ENTRIES
            .iter()
            .filter(|e| e.krummholz)
            .map(|e| e.wood)
            .collect();
        assert_eq!(table::KRUMMHOLZ_WOODS.to_vec(), forest);
    }

    #[test]
    fn a_krummholz_is_its_own_logs_and_leaves_in_the_seasons_colours() {
        for wood in table::KRUMMHOLZ_WOODS {
            let body = krummholz_look(wood, false);
            let tip = krummholz_look(wood, true);
            assert!(!std::ptr::eq(body, tip));
            // Nine shapes for the body, three for the tip, each also turned a quarter,
            // all as likely (a shape that looks the same turned is one variant of
            // weight 2).
            let weight = |look: &PlantLook| look.variants.iter().map(|(w, _)| w).sum::<u32>();
            assert_eq!(weight(body), 18, "{wood:?}");
            assert_eq!(weight(tip), 6, "{wood:?}");
            for look in [body, tip] {
                assert_eq!(
                    look.colour,
                    Some(ColourMap::Seasonal(wood.autumn_index())),
                    "TFC's seasonal colours, even for conifers"
                );
                assert!(!look.offset);
                assert_eq!(look.textures.len(), 2, "a log and its leaves");
                // Only the leaves are tinted: the trunk's faces aren't.
                let quads = look.variants.iter().flat_map(|(_, m)| m[0].iter());
                let (tinted, plain): (Vec<_>, Vec<_>) = quads.partition(|q| q.tinted);
                assert!(!tinted.is_empty() && !plain.is_empty());
                let texture = |q: &PlantQuad| q.texture;
                assert!(tinted.iter().all(|q| texture(q) == tinted[0].texture));
                assert!(plain.iter().all(|q| q.texture != tinted[0].texture));
            }
        }
    }

    #[test]
    #[should_panic(expected = "no krummholz")]
    fn an_oak_has_no_krummholz() {
        krummholz_look(Wood::Oak, false);
    }

    #[test]
    fn every_coral_form_has_a_look_of_its_own() {
        for coral in Coral::ALL {
            let looks: Vec<&PlantLook> = CoralForm::ALL
                .into_iter()
                .map(|form| coral_look(coral, form))
                .collect();
            for (i, a) in looks.iter().enumerate() {
                for b in &looks[i + 1..] {
                    assert!(!std::ptr::eq(*a, *b), "{coral:?}");
                }
            }
        }
    }

    #[test]
    fn wall_fans_lean_out_from_the_wall_they_face_away_from() {
        // A wall fan facing north hangs on the block to its south, so its quads sit in
        // the cell's southern half.
        let look = coral_look(Coral::Tube, CoralForm::WallFan(Direction::North));
        let quads = look.variants[0].1[0];
        assert!(!quads.is_empty());
        let max_z = quads
            .iter()
            .flat_map(|q| q.corners.iter().map(|c| c[2]))
            .fold(f32::MIN, f32::max);
        assert!(max_z > 0.9, "{max_z}");
    }

    #[test]
    #[should_panic(expected = "sideways")]
    fn a_wall_fan_facing_up_is_refused() {
        coral_look(Coral::Fire, CoralForm::WallFan(Direction::Up));
    }

    #[test]
    fn each_coral_block_has_its_own_texture_unused_by_the_living_corals() {
        let blocks: Vec<u16> = Coral::ALL.into_iter().map(coral_block_texture).collect();
        for (i, t) in blocks.iter().enumerate() {
            assert!((*t as usize) < table::PLANT_TEXTURES.len());
            assert!(!blocks[i + 1..].contains(t));
        }
        for coral in Coral::ALL {
            for form in CoralForm::ALL {
                for t in coral_look(coral, form).textures {
                    assert!(!blocks.contains(t), "{coral:?} {form:?}");
                }
            }
        }
    }

    #[test]
    fn column_hashes_differ_by_column_and_salt() {
        assert_ne!(column_hash(0, 0, 0), column_hash(1, 0, 0));
        assert_ne!(column_hash(0, 0, 0), column_hash(0, 1, 0));
        assert_ne!(column_hash(5, 7, 0), column_hash(5, 7, 1));
        assert_eq!(column_hash(-3, 9, 2), column_hash(-3, 9, 2));
    }
}
