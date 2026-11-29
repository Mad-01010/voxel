//! How TFC's flowers, ferns and shrubs look: their models, already baked into quads,
//! and which one a plant shows where it stands at this time of year.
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
//! The tables are generated from TFC's assets into [`table`].

pub mod table;

use worldgen::plants::Plant;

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

/// Everything about how one plant looks.
#[derive(Debug)]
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
    fn column_hashes_differ_by_column_and_salt() {
        assert_ne!(column_hash(0, 0, 0), column_hash(1, 0, 0));
        assert_ne!(column_hash(0, 0, 0), column_hash(0, 1, 0));
        assert_ne!(column_hash(5, 7, 0), column_hash(5, 7, 1));
        assert_eq!(column_hash(-3, 9, 2), column_hash(-3, 9, 2));
    }
}
