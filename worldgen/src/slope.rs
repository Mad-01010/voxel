//! How steep the ground is around each column of a chunk (TFC's slope map, from
//! `ChunkNoiseFiller.buildSlopeMap` and `SurfaceManager.sampleSlope`).
//!
//! TFC uses it to thin the soil on steep ground: a gentle hill keeps its full layers of
//! dirt and gravel, a cliff face is bare rock. See [`crate::surface::soil_depth`].
//!
//! The heights come from the same 7x7 grid of quart samples the biome blend uses, one
//! every 4 blocks from one quart before the chunk to two past it. Each 2x2 square of them
//! gets a slope: how far its four corners are from their average. Columns then blend
//! between the slopes of the squares around them.

/// Quart samples per side of the height grid (the same grid as [`crate::blend::ChunkBlend`]).
pub const HEIGHT_SAMPLES: usize = 7;
/// Slope cells per side: one per 2x2 square of heights.
const CELLS: usize = HEIGHT_SAMPLES - 1;

/// The slope around every column of one chunk.
#[derive(Clone, Debug, PartialEq)]
pub struct ChunkSlope {
    /// One slope per 2x2 square of the height grid: `cells[i + 6 * j]` is the square
    /// whose north-west corner is height sample `(i, j)`.
    cells: [f64; CELLS * CELLS],
}

impl ChunkSlope {
    /// Builds the slope map from the 7x7 surface heights.
    ///
    /// For each square of four neighbouring heights, the slope is the sum of how far each
    /// corner is from the four's average. Flat ground is 0; TFC calls ordinary steep
    /// ground about 13, though there's no real upper limit.
    ///
    /// * `height`: The surface height at sample `(i, j)`, which sits at block
    ///   `(min_x + 4 * (i - 1), min_z + 4 * (j - 1))`.
    pub fn new(height: impl Fn(usize, usize) -> f64) -> Self {
        let mut cells = [0.0; CELLS * CELLS];
        for j in 0..CELLS {
            for i in 0..CELLS {
                let corners = [
                    height(i, j),
                    height(i + 1, j),
                    height(i, j + 1),
                    height(i + 1, j + 1),
                ];
                let centre = corners.iter().sum::<f64>() / 4.0;
                cells[i + CELLS * j] = corners.iter().map(|h| (h - centre).abs()).sum();
            }
        }
        Self { cells }
    }

    /// The slope at column `(local_x, local_z)` of the chunk: the four cells around it,
    /// blended by distance, then scaled by 0.8 (TFC's `sampleSlope`).
    ///
    /// The cells are centred 2 blocks into their squares, hence the `+ 2`.
    ///
    /// * `local_x`, `local_z`: The column inside the chunk, 0 to 15.
    pub fn at(&self, local_x: i32, local_z: i32) -> f64 {
        let (ox, oz) = (local_x + 2, local_z + 2);
        let (cx, cz) = ((ox >> 2) as usize, (oz >> 2) as usize);
        let (tx, tz) = ((ox & 3) as f64 * 0.25, (oz & 3) as f64 * 0.25);
        let cell = |i: usize, j: usize| self.cells[i + CELLS * j];
        let slope = cell(cx, cz) * (1.0 - tx) * (1.0 - tz)
            + cell(cx + 1, cz) * tx * (1.0 - tz)
            + cell(cx, cz + 1) * (1.0 - tx) * tz
            + cell(cx + 1, cz + 1) * tx * tz;
        slope * 0.8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_ground_has_no_slope() {
        let slope = ChunkSlope::new(|_, _| 70.0);
        for z in 0..16 {
            for x in 0..16 {
                assert_eq!(slope.at(x, z), 0.0);
            }
        }
    }

    #[test]
    fn an_even_ramp_has_the_same_slope_everywhere() {
        // Rising 4 blocks per sample along x: each square's corners are 2 from the
        // middle, so 4 * 2 = 8, times 0.8.
        let slope = ChunkSlope::new(|i, _| 60.0 + 4.0 * i as f64);
        for z in 0..16 {
            for x in 0..16 {
                assert!(
                    (slope.at(x, z) - 6.4).abs() < 1e-9,
                    "({x}, {z}): {}",
                    slope.at(x, z)
                );
            }
        }
    }

    #[test]
    fn a_cliff_is_steep_next_to_it_and_flat_away_from_it() {
        // A 30-block step between samples 3 and 4 (blocks 8 and 12).
        let slope = ChunkSlope::new(|i, _| if i <= 3 { 60.0 } else { 90.0 });
        assert!(slope.at(10, 8) > 20.0, "{}", slope.at(10, 8));
        assert_eq!(slope.at(0, 8), 0.0);
        assert!(slope.at(1, 8) < slope.at(10, 8));
    }

    #[test]
    fn steeper_ground_has_more_slope() {
        let gentle = ChunkSlope::new(|i, j| 60.0 + (i + j) as f64);
        let steep = ChunkSlope::new(|i, j| 60.0 + 5.0 * (i + j) as f64);
        assert!(steep.at(7, 7) > gentle.at(7, 7) * 4.0);
    }
}
