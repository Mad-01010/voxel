//! Base groundwater: the water big rivers add to the land beside them, so that the
//! ground near a wide river is wetter than the rainfall alone makes it.
//!
//! TFC works this out once per chunk, as four values at the chunk's corners that the
//! columns blend between (a `LerpFloatLayer`):
//!
//! 1. **Rivers** (`RegionChunkDataGenerator.generate`): every river segment at least
//!    [`MIN_RIVER_WIDTH`] wide that might come within [`RIVER_INFLUENCE_BLOCKS`] of the
//!    chunk's minimum corner raises each corner by up to [`MAX_RIVER_BOOST`] mm: more for
//!    wider rivers, fading out by squared distance. The highest any river gives wins, and
//!    the corners are clamped to `0..=500`.
//! 2. **Height** (`ChunkData.modifyBaseGroundwater`, once the chunk's heights are known):
//!    each corner is scaled by the height of the corner column, full up to 10 above sea
//!    level and gone by 25 above, so rivers in canyons don't water the plateau above.
//!
//! A column's *groundwater* is then its rainfall plus the base groundwater
//! ([`crate::surface::ColumnClimate::groundwater`]). TFC's surface rules use that (so
//! flooding rivers make fluvisol, see [`crate::soil_surface`]), and so do its climate
//! placements, forests and colour maps, capped at 500
//! ([`crate::surface::ColumnClimate::average_groundwater`]).
//!
//! TFC's quirks are kept: whether a river counts is tested against the chunk's minimum
//! corner only, though its influence is then measured at all four; the height fade
//! reads columns 0 and 15 for corners that sit at 0 and 16; and a column samples the
//! layer at `(x & 15) / 16`, so the far corners' values are never quite reached.
//!
//! This module only needs the rivers ([`crate::river_carve`]) and the maths: it must not
//! depend on filling, surfaces or features.

use crate::{
    biome_noise::map,
    maths::{clamped_map, lerp},
    region::{MAX_WIDTH, units::GRID_WIDTH_IN_BLOCKS},
    river_carve::ChunkRivers,
};

/// Rivers narrower than this (blocks) don't raise the groundwater (TFC's
/// `MIN_RIVER_WIDTH`). Rivers widen downstream, so these are big rivers near the sea.
pub const MIN_RIVER_WIDTH: f64 = 12.0;

/// How far a river's influence reaches, in blocks (TFC's `RIVER_INFLUENCE`, 40 blocks
/// in grid units).
pub const RIVER_INFLUENCE_BLOCKS: f64 = 40.0;

/// The most a river can add, mm: a river of the widest kind, at its centre line.
pub const MAX_RIVER_BOOST: f32 = 300.0;

/// The most groundwater there can be, mm: base groundwater is clamped to this, and so
/// is the average groundwater placements see.
pub const MAX_GROUNDWATER: f32 = 500.0;

/// The heights the height fade runs between (TFC y): full base groundwater at or below
/// sea level + 10, none at or above sea level + 25.
const FADE_FROM: i32 = crate::fill::SEA_LEVEL_Y + 10;
const FADE_TO: i32 = crate::fill::SEA_LEVEL_Y + 25;

/// One chunk's base groundwater, mm: a value at each corner, blended across the chunk
/// (TFC's `LerpFloatLayer` for `baseGroundwater`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BaseGroundwater {
    /// `corners[i][j]` is the value at the chunk's corner `(min_x + 16 i, min_z + 16 j)`.
    corners: [[f32; 2]; 2],
}

impl BaseGroundwater {
    /// No base groundwater anywhere in the chunk: most chunks, far from big rivers.
    pub const NONE: BaseGroundwater = BaseGroundwater {
        corners: [[0.0; 2]; 2],
    };

    /// A layer from its corner values.
    ///
    /// * `corners`: `corners[i][j]` is the value at corner `(min_x + 16 i, min_z + 16 j)`.
    pub fn new(corners: [[f32; 2]; 2]) -> Self {
        Self { corners }
    }

    /// The corner values: `[i][j]` is at corner `(min_x + 16 i, min_z + 16 j)`.
    pub fn corners(&self) -> [[f32; 2]; 2] {
        self.corners
    }

    /// Whether every corner is 0, so the whole chunk has none.
    pub fn is_none(&self) -> bool {
        self.corners.iter().flatten().all(|&v| v == 0.0)
    }

    /// The base groundwater a chunk gets: from the rivers near it, then faded by its
    /// corner heights. The heights are only asked for if some river reaches the chunk.
    ///
    /// * `rivers`: The rivers near the chunk (`ChunkRivers::gather` for this chunk).
    /// * `min_x`, `min_z`: The chunk's minimum corner, in blocks.
    /// * `height`: The surface height (TFC y) of a column, from its local `(x, z)`.
    ///
    /// Returns the layer, [`BaseGroundwater::NONE`] if no big river is near.
    pub fn of_chunk(
        rivers: &ChunkRivers,
        min_x: i32,
        min_z: i32,
        height: impl Fn(i32, i32) -> i32,
    ) -> Self {
        let layer = Self::from_rivers(rivers, min_x, min_z);
        if layer.is_none() {
            layer
        } else {
            layer.faded_by_height(height)
        }
    }

    /// Step 1, the rivers (TFC's river loop in `RegionChunkDataGenerator.generate`, and
    /// `adjustGroundwaterNearRiver`).
    ///
    /// * `rivers`: The rivers near the chunk.
    /// * `min_x`, `min_z`: The chunk's minimum corner, in blocks.
    ///
    /// Returns each corner's boost: the largest any river gives, clamped to
    /// `0..=MAX_GROUNDWATER`.
    pub fn from_rivers(rivers: &ChunkRivers, min_x: i32, min_z: i32) -> Self {
        let grid = GRID_WIDTH_IN_BLOCKS as f64;
        let origin = (min_x as f64 / grid, min_z as f64 / grid);
        let chunk = 16.0 / grid;
        let influence = RIVER_INFLUENCE_BLOCKS / grid;
        // TFC squares the influence as a float.
        let influence_sq = (influence as f32) * (influence as f32);

        let mut corners = [[0.0f32; 2]; 2];
        for river in &rivers.rivers {
            // Only the minimum corner is tested, as in TFC.
            if river.width < MIN_RIVER_WIDTH || !river.fractal.maybe_intersect(origin, influence) {
                continue;
            }
            let width_influence = map(river.width, MIN_RIVER_WIDTH, MAX_WIDTH as f64, 0.0, 1.0);
            for (i, row) in corners.iter_mut().enumerate() {
                for (j, value) in row.iter_mut().enumerate() {
                    let p = (origin.0 + i as f64 * chunk, origin.1 + j as f64 * chunk);
                    // A squared distance, mapped as it is: the fade is by distance squared.
                    let distance = river.fractal.intersect_distance(p) as f32;
                    let distance_influence = clamped_map(distance, 0.0, influence_sq, 1.0, 0.0);
                    *value =
                        value.max(distance_influence * width_influence as f32 * MAX_RIVER_BOOST);
                }
            }
        }
        for value in corners.iter_mut().flatten() {
            *value = value.clamp(0.0, MAX_GROUNDWATER);
        }
        Self { corners }
    }

    /// Step 2, the height fade (TFC's `ChunkData.modifyBaseGroundwater`): each corner
    /// scaled by its corner column's height, 1 up to sea level + 10, 0 from sea level + 25.
    /// The corners at 16 read columns 15, as TFC's do.
    ///
    /// * `height`: The surface height (TFC y) of a column, from its local `(x, z)`.
    ///
    /// Returns the faded layer.
    pub fn faded_by_height(self, height: impl Fn(i32, i32) -> i32) -> Self {
        let fade = |h: i32| clamped_map(h as f32, FADE_FROM as f32, FADE_TO as f32, 1.0, 0.0);
        let mut corners = self.corners;
        for (i, row) in corners.iter_mut().enumerate() {
            for (j, value) in row.iter_mut().enumerate() {
                *value *= fade(height(15 * i as i32, 15 * j as i32));
            }
        }
        Self { corners }
    }

    /// The base groundwater at a column, blended between the corners at
    /// `((x & 15) / 16, (z & 15) / 16)`, as TFC's `ChunkData.getBaseGroundwater` does.
    ///
    /// * `x`, `z`: The column, in blocks (only its place in its chunk matters).
    ///
    /// Returns the base groundwater, mm.
    pub fn at(&self, x: i32, z: i32) -> f32 {
        let dx = x.rem_euclid(16) as f32 / 16.0;
        let dz = z.rem_euclid(16) as f32 / 16.0;
        let [[v00, v01], [v10, v11]] = self.corners;
        lerp(dz, lerp(dx, v00, v10), lerp(dx, v01, v11))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        river_carve::{BISECTIONS, MidpointFractal, NearbyRiver},
        rng::Rng,
    };

    /// A straight river along x = 0 (grid units), from z = -10 to 10 grid points.
    fn straight_river(width: f64) -> ChunkRivers {
        let (source, drain) = ((0.0, -10.0), (0.0, 10.0));
        // No wiggles: built point by point.
        let mut fractal = MidpointFractal::new(&mut Rng::new(1), BISECTIONS, source, drain);
        let n = fractal.points.len();
        fractal.points = (0..n)
            .map(|k| (0.0, -10.0 + 20.0 * k as f64 / (n - 1) as f64))
            .collect();
        ChunkRivers {
            rivers: vec![NearbyRiver {
                fractal,
                source,
                drain,
                width,
                drain_width: width,
            }],
        }
    }

    #[test]
    fn a_wide_river_gives_the_most_at_its_centre_line() {
        let layer = BaseGroundwater::from_rivers(&straight_river(MAX_WIDTH as f64), 0, 0);
        let [[v00, v01], [v10, v11]] = layer.corners();
        assert_eq!(v00, MAX_RIVER_BOOST);
        assert_eq!(v01, MAX_RIVER_BOOST);
        // 16 blocks off: (16/40)² of the way to nothing.
        let expected = MAX_RIVER_BOOST * (1.0 - (16.0f32 / 40.0).powi(2));
        assert!((v10 - expected).abs() < 0.1, "{v10} vs {expected}");
        assert_eq!(v10, v11);
    }

    #[test]
    fn narrow_rivers_give_nothing() {
        let layer = BaseGroundwater::from_rivers(&straight_river(MIN_RIVER_WIDTH - 2.0), 0, 0);
        assert!(layer.is_none());
        // Exactly the narrowest that counts adds nothing either: its width influence is 0.
        let layer = BaseGroundwater::from_rivers(&straight_river(MIN_RIVER_WIDTH), 0, 0);
        assert!(layer.is_none());
    }

    #[test]
    fn rivers_past_the_influence_give_nothing() {
        // The minimum corner 48 blocks from the river: too far to count at all.
        let layer = BaseGroundwater::from_rivers(&straight_river(MAX_WIDTH as f64), 48, 0);
        assert!(layer.is_none());
    }

    #[test]
    fn the_corners_nearer_the_river_get_more() {
        // Minimum corner 30 blocks west of the river, the far corners 14 blocks west.
        let layer = BaseGroundwater::from_rivers(&straight_river(MAX_WIDTH as f64), -30, 0);
        let [[v00, v01], [v10, v11]] = layer.corners();
        assert!(v00 > 0.0 && v10 > v00, "{:?}", layer.corners());
        assert_eq!((v00, v10), (v01, v11));
    }

    #[test]
    fn high_corners_lose_their_groundwater() {
        let layer = BaseGroundwater::new([[100.0, 100.0], [100.0, 100.0]]);
        // Corner columns (0, 0) low, (15, 0) at the top of the fade, (0, 15) halfway,
        // (15, 15) above it.
        let faded = layer.faded_by_height(|x, z| match (x, z) {
            (0, 0) => 60,
            (15, 0) => FADE_FROM,
            (0, 15) => (FADE_FROM + FADE_TO) / 2,
            _ => FADE_TO + 5,
        });
        let [[v00, v01], [v10, v11]] = faded.corners();
        assert_eq!((v00, v10, v11), (100.0, 100.0, 0.0));
        assert!((v01 - 100.0 * (1.0 - 7.0 / 15.0)).abs() < 1e-3, "{v01}");
    }

    #[test]
    fn heights_are_only_read_when_a_river_is_near() {
        let far = straight_river(MAX_WIDTH as f64);
        let layer = BaseGroundwater::of_chunk(&far, 200, 0, |_, _| panic!("height read"));
        assert_eq!(layer, BaseGroundwater::NONE);
    }

    #[test]
    fn columns_blend_between_the_corners_like_tfc() {
        let layer = BaseGroundwater::new([[0.0, 160.0], [16.0, 176.0]]);
        assert_eq!(layer.at(0, 0), 0.0);
        assert_eq!(layer.at(8, 0), 8.0);
        assert_eq!(layer.at(0, 8), 80.0);
        // Column 15 is 15/16 of the way, never the far corner.
        assert_eq!(layer.at(15, 15), 15.0 + 150.0);
        // Only the place in the chunk counts: x = -1 is column 15 of its chunk.
        assert_eq!(layer.at(-1, 32), layer.at(15, 0));
    }
}
