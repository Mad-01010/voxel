//! Noise caves: TFC's (and Minecraft's) caves made from 3D noise, carved out of the
//! filled terrain.
//!
//! Three kinds, each a "density" that's positive in rock and zero or below in a cave:
//!
//! - **Cheese caves**: big open caverns with pillars, where one large noise is low.
//!   A second noise squashed vertically adds flat layers of caves.
//! - **Spaghetti caves**: long winding tunnels, where a noise is close to zero. Points
//!   where a noise is near zero form thin sheets in 3D; where two such sheets cross,
//!   the line between them is a tunnel. The 2D kind wanders along at one height; the 3D
//!   kind goes anywhere. A roughness noise makes their walls uneven.
//! - **Noodle caves**: very thin wiggly tunnels, switched on and off by a toggle noise,
//!   made the same way from two "ridge" noises.
//!
//! There are also cave entrances, a noise that opens caves to the surface near
//! y = 30 and above. Caves fade out above y = 20, so there are few high up.
//!
//! Sampling all those noises for every block would be slow, so like TFC this samples
//! them on a coarse grid, a point every 4 blocks across and 8 blocks up, and blends
//! between the eight grid points around each block ([`CaveGrid`]). Caves are big and
//! smooth, so the blend loses nothing you'd notice.
//!
//! What a carved block becomes is the aquifers' to say ([`crate::aquifer`], through a
//! [`Filling`]): air, water or lava, or rock still, for a wall round a pool. The same goes for
//! [`crate::carvers`]. Departure: a block next to water over sea level (a volcano's crater
//! lake, which the aquifers know nothing of) is never carved, so the lake doesn't hang over
//! a cave. TFC lets carvers cut into its bed.

use crate::{
    biome_noise::clamped_map,
    fill::{MIN_Y, SEA_LEVEL_Y, TerrainBlock, TerrainChunk, WORLD_HEIGHT},
    perlin::NormalNoise,
};

// ---- what can be carved ----

/// Whether a cave can carve this block away: anything solid except ice (Minecraft's
/// `overworld_carver_replaceables`, roughly). Air and water have nothing to carve.
pub fn carvable(block: TerrainBlock) -> bool {
    !(block.is_water()
        || matches!(
            block,
            TerrainBlock::Air | TerrainBlock::Ice | TerrainBlock::SeaIce
        ))
}

/// What a block becomes when it's carved, or `None` if it's to stay: from the block's position
/// in its chunk (x, y up from [`MIN_Y`], z) and its density, 0 or less (0 for carvers).
pub type Filling<'a> = &'a dyn Fn([usize; 3], f64) -> Option<TerrainBlock>;

/// Whether a block has water right above it or beside it, within the chunk, over sea level.
/// Caves don't carve those, so a crater lake stays where it is rather than hanging over a hole.
///
/// * `lx`, `ly`, `lz`: The block, in chunk-local coordinates (`ly` from 0 at `MIN_Y`).
pub fn touches_high_water(chunk: &TerrainChunk, lx: usize, ly: usize, lz: usize) -> bool {
    const SEA_LEVEL: usize = (SEA_LEVEL_Y - MIN_Y) as usize;
    if ly + 1 < SEA_LEVEL {
        return false;
    }
    let water = |x: usize, y: usize, z: usize| y >= SEA_LEVEL && chunk.get(x, y, z).is_water();
    (ly + 1 < WORLD_HEIGHT && water(lx, ly + 1, lz))
        || (lx > 0 && water(lx - 1, ly, lz))
        || (lx < 15 && water(lx + 1, ly, lz))
        || (lz > 0 && water(lx, ly, lz - 1))
        || (lz < 15 && water(lx, ly, lz + 1))
}

/// Carves one block, if it's carvable and not next to a crater lake.
///
/// * `lx`, `ly`, `lz`: The block, in chunk-local coordinates.
/// * `density`: How solid it is: 0 or less.
/// * `filling`: What it becomes.
///
/// Returns whether it was carved.
pub fn carve(
    chunk: &mut TerrainChunk,
    [lx, ly, lz]: [usize; 3],
    density: f64,
    filling: Filling,
) -> bool {
    if !carvable(chunk.get(lx, ly, lz)) || touches_high_water(chunk, lx, ly, lz) {
        return false;
    }
    let Some(block) = filling([lx, ly, lz], density) else {
        return false;
    };
    chunk.set(lx, ly, lz, block);
    true
}

// ---- the carving mask ----

/// Which blocks of a chunk have been carved into cave (Minecraft's `CarvingMask`): one
/// bit per block, 12 KiB a chunk. Cave decorations are placed from it, so they only
/// go in caves, never out under the open sky.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CarvingMask {
    bits: Vec<u64>,
}

impl Default for CarvingMask {
    fn default() -> Self {
        Self::new()
    }
}

impl CarvingMask {
    const BLOCKS: usize = 16 * WORLD_HEIGHT * 16;

    /// An empty mask: nothing carved.
    pub fn new() -> Self {
        Self {
            bits: vec![0; Self::BLOCKS.div_ceil(64)],
        }
    }

    /// A block's bit: x fastest, then z, then y, as Minecraft orders it.
    fn index(lx: usize, ly: usize, lz: usize) -> usize {
        lx | lz << 4 | ly << 8
    }

    /// Marks a block as carved.
    pub fn set(&mut self, lx: usize, ly: usize, lz: usize) {
        let i = Self::index(lx, ly, lz);
        self.bits[i / 64] |= 1 << (i % 64);
    }

    /// Whether a block has been carved.
    pub fn get(&self, lx: usize, ly: usize, lz: usize) -> bool {
        let i = Self::index(lx, ly, lz);
        self.bits[i / 64] & (1 << (i % 64)) != 0
    }

    /// Every carved block, bottom up, as `(lx, ly, lz)`. Skips 64 blocks at a time where
    /// nothing is carved, and jumps straight to each set bit within a word.
    pub fn iter(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        self.bits
            .iter()
            .enumerate()
            .flat_map(|(word_index, &word)| {
                let mut rest = word;
                std::iter::from_fn(move || {
                    if rest == 0 {
                        return None;
                    }
                    let bit = rest.trailing_zeros() as usize;
                    rest &= rest - 1; // clear the lowest set bit
                    let i = word_index * 64 + bit;
                    Some((i & 15, i >> 8, (i >> 4) & 15))
                })
            })
    }

    /// How many blocks are carved.
    pub fn count(&self) -> usize {
        self.bits.iter().map(|w| w.count_ones() as usize).sum()
    }
}

// ---- the noises ----

/// A value going linearly from `from_value` at `from_y` to `to_value` at `to_y`, and
/// held at those values beyond them (Minecraft's `y_clamped_gradient`).
fn y_gradient(y: f64, from_y: f64, to_y: f64, from_value: f64, to_value: f64) -> f64 {
    clamped_map(y, from_y, to_y, from_value, to_value)
}

/// Every noise the caves use, as named in Minecraft's data, with its settings.
pub struct CaveNoises {
    cheese: NormalNoise,
    layer: NormalNoise,
    entrance: NormalNoise,
    roughness: NormalNoise,
    roughness_modulator: NormalNoise,
    spaghetti_2d: NormalNoise,
    spaghetti_2d_elevation: NormalNoise,
    spaghetti_2d_modulator: NormalNoise,
    spaghetti_2d_thickness: NormalNoise,
    spaghetti_3d_1: NormalNoise,
    spaghetti_3d_2: NormalNoise,
    spaghetti_3d_rarity: NormalNoise,
    spaghetti_3d_thickness: NormalNoise,
    noodle: NormalNoise,
    noodle_thickness: NormalNoise,
    noodle_ridge_a: NormalNoise,
    noodle_ridge_b: NormalNoise,
}

/// The four noodle values at a point, before they're combined. Each is blended across
/// the grid separately, as TFC does, and only then combined ([`Noodles::density`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Noodles {
    /// Noodles only where this is 0 or more.
    pub toggle: f64,
    pub thickness: f64,
    pub ridge_a: f64,
    pub ridge_b: f64,
}

impl Noodles {
    /// The noodles' density (TFC's `calculateBlockStateAtNoise`): if the toggle is on,
    /// the larger of the two ridges' `|1.5 * ridge| - thickness`, with the thickness 0.05
    /// to 0.1 from its noise. Each ridge is near zero on a thin sheet, so the larger is
    /// zero or below only where both sheets cross: a thin tunnel. Off, the noodles carve
    /// nothing (infinity, as far as a `min` with the other densities goes).
    pub fn density(&self) -> f64 {
        if self.toggle < 0.0 {
            return f64::INFINITY;
        }
        let thickness = clamped_map(self.thickness, -1.0, 1.0, 0.05, 0.1);
        let a = (1.5 * self.ridge_a).abs() - thickness;
        let b = (1.5 * self.ridge_b).abs() - thickness;
        a.max(b)
    }

    /// Blends between two sets of noodle values.
    fn lerp(t: f64, a: Noodles, b: Noodles) -> Noodles {
        let mix = |x: f64, y: f64| x + t * (y - x);
        Noodles {
            toggle: mix(a.toggle, b.toggle),
            thickness: mix(a.thickness, b.thickness),
            ridge_a: mix(a.ridge_a, b.ridge_a),
            ridge_b: mix(a.ridge_b, b.ridge_b),
        }
    }
}

impl CaveNoises {
    /// Minecraft's settings for each noise.
    pub fn new(seed: u64) -> Self {
        let one = |name: &str, first_octave| NormalNoise::new(seed, name, first_octave, &[1.0]);
        Self {
            cheese: NormalNoise::new(
                seed,
                "cave_cheese",
                -8,
                &[0.5, 1.0, 2.0, 1.0, 2.0, 1.0, 0.0, 2.0, 0.0],
            ),
            layer: one("cave_layer", -8),
            entrance: NormalNoise::new(seed, "cave_entrance", -7, &[0.4, 0.5, 1.0]),
            roughness: one("spaghetti_roughness", -5),
            roughness_modulator: one("spaghetti_roughness_modulator", -8),
            spaghetti_2d: one("spaghetti_2d", -7),
            spaghetti_2d_elevation: one("spaghetti_2d_elevation", -8),
            spaghetti_2d_modulator: one("spaghetti_2d_modulator", -11),
            spaghetti_2d_thickness: one("spaghetti_2d_thickness", -11),
            spaghetti_3d_1: one("spaghetti_3d_1", -7),
            spaghetti_3d_2: one("spaghetti_3d_2", -7),
            spaghetti_3d_rarity: one("spaghetti_3d_rarity", -11),
            spaghetti_3d_thickness: one("spaghetti_3d_thickness", -8),
            noodle: one("noodle", -8),
            noodle_thickness: one("noodle_thickness", -8),
            noodle_ridge_a: one("noodle_ridge_a", -7),
            noodle_ridge_b: one("noodle_ridge_b", -7),
        }
    }

    /// Cheese caves: `clamp(0.27 + cheese, -1, 1) + 4 * layer^2`. The cheese noise is
    /// squashed vertically (y scaled by 2/3) so caverns are wider than they are tall.
    /// The layer noise is stretched 8 times vertically, so it changes fast going up and
    /// down: its square is near zero only in thin flat bands, which become cave floors.
    fn cheese(&self, x: f64, y: f64, z: f64) -> f64 {
        (0.27 + self.cheese.sample(x, y * 2.0 / 3.0, z)).clamp(-1.0, 1.0)
            + 4.0 * self.layer.sample(x, 8.0 * y, z).powi(2)
    }

    /// TFC's `Spaghetti2D`: tunnels that wander at about one height.
    ///
    /// - A rarity, 0.5 to 3, stepped from a slow modulator noise. The tunnel noise is
    ///   sampled at the position divided by it, so rarer places have bigger, sparser
    ///   tunnels.
    /// - The tunnel's height: `8 * elevation` (a 2D noise, sampled at y = 0), in units of
    ///   8 blocks: `|elevation - y / 8| - thickness` is negative in a band around it.
    /// - Across: `|rarity * noise| - 0.083 * thickness`, negative near the noise's zero
    ///   sheet.
    /// - The density is the larger of the band's value cubed and the sheet's: negative
    ///   only where the sheet crosses the band.
    fn spaghetti_2d(&self, x: f64, y: f64, z: f64) -> f64 {
        let modulator = self.spaghetti_2d_modulator.sample(2.0 * x, y, 2.0 * z);
        let rarity = match modulator {
            m if m < -0.75 => 0.5,
            m if m < -0.5 => 0.75,
            m if m < 0.5 => 1.0,
            m if m < 0.75 => 2.0,
            _ => 3.0,
        };
        let noise = self.spaghetti_2d.sample(x / rarity, y / rarity, z / rarity);
        let thickness = 0.95 + 0.35 * self.spaghetti_2d_thickness.sample(2.0 * x, y, 2.0 * z);
        let elevation = 8.0 * self.spaghetti_2d_elevation.sample(x, 0.0, z);
        let band = (elevation - y / 8.0).abs() - thickness;
        let sheet = (rarity * noise).abs() - 0.083 * thickness;
        band.powi(3).max(sheet).clamp(-1.0, 1.0)
    }

    /// TFC's `Spaghetti3D`: tunnels going any direction, where the zero sheets of two
    /// noises cross. With a rarity of 0.75 to 2 as above, and a thickness of about
    /// 0.08: the larger of `|rarity * noise1|` and `|rarity * noise2|`, less the
    /// thickness.
    fn spaghetti_3d(&self, x: f64, y: f64, z: f64) -> f64 {
        let modulator = self.spaghetti_3d_rarity.sample(2.0 * x, y, 2.0 * z);
        let rarity = match modulator {
            m if m < -0.5 => 0.75,
            m if m < 0.0 => 1.0,
            m if m < 0.5 => 1.5,
            _ => 2.0,
        };
        let thickness = 0.0765 + 0.0115 * self.spaghetti_3d_thickness.sample(x, y, z);
        let a = self
            .spaghetti_3d_1
            .sample(x / rarity, y / rarity, z / rarity);
        let b = self
            .spaghetti_3d_2
            .sample(x / rarity, y / rarity, z / rarity);
        ((rarity * a).abs().max((rarity * b).abs()) - thickness).clamp(-1.0, 1.0)
    }

    /// Rough walls for the spaghetti caves: `(0.4 - |roughness|) * (0.05 + 0.05 *
    /// modulator)`. Small, and added to the spaghetti density, so it nudges the walls in
    /// and out.
    fn roughness(&self, x: f64, y: f64, z: f64) -> f64 {
        (0.4 - self.roughness.sample(x, y, z).abs())
            * (0.05 + 0.05 * self.roughness_modulator.sample(x, y, z))
    }

    /// Cave entrances: `0.37 + entrance noise`, plus 0.3 below y = -10 falling to 0 at
    /// y = 30. So entrances are rare deep down and common from y = 30 up, where they
    /// break through to the surface.
    fn entrances(&self, x: f64, y: f64, z: f64) -> f64 {
        y_gradient(y, -10.0, 30.0, 0.3, 0.0)
            + 0.37
            + self.entrance.sample(0.75 * x, 0.5 * y, 0.75 * z)
    }

    /// The noise caves' density at a point (TFC's `noise_caves` density function):
    ///
    /// ```text
    /// caves = min(cheese, roughness + min(spaghetti_2d, spaghetti_3d), entrances)
    /// fade  = 0 at y = 20, rising to 1 at y = 320
    /// density = clamp(caves, -1, 1) * (1 - fade) + 2.5 * fade
    /// ```
    ///
    /// The `min` makes a point a cave if any one kind says so. The fade blends towards
    /// solid rock going up, so caves get rarer the higher you go.
    pub fn noise_caves(&self, x: f64, y: f64, z: f64) -> f64 {
        let spaghetti =
            self.roughness(x, y, z) + self.spaghetti_2d(x, y, z).min(self.spaghetti_3d(x, y, z));
        let caves = self
            .cheese(x, y, z)
            .min(spaghetti)
            .min(self.entrances(x, y, z));
        let fade = y_gradient(y, 20.0, 320.0, 0.0, 1.0);
        caves.clamp(-1.0, 1.0) * (1.0 - fade) + 2.5 * fade
    }

    /// The noodle noises at a point. Noodles only exist from y = -60 up to 320; outside
    /// that the toggle is off (-1), the thickness 0 and the ridges 1.
    pub fn noodles(&self, x: f64, y: f64, z: f64) -> Noodles {
        if !(-60.0..320.0).contains(&y) {
            return Noodles {
                toggle: -1.0,
                thickness: 0.0,
                ridge_a: 1.0,
                ridge_b: 1.0,
            };
        }
        let r = 8.0 / 3.0;
        Noodles {
            toggle: self.noodle.sample(x, y, z),
            thickness: self.noodle_thickness.sample(x, y, z),
            ridge_a: self.noodle_ridge_a.sample(r * x, r * y, r * z),
            ridge_b: self.noodle_ridge_b.sample(r * x, r * y, r * z),
        }
    }
}

// ---- the grid ----

/// Blocks between grid points across (x and z).
pub const CELL_WIDTH: usize = 4;
/// Blocks between grid points up (y).
pub const CELL_HEIGHT: usize = 8;
/// Grid points across a chunk: one every 4 blocks, including both edges.
const POINTS_ACROSS: usize = 16 / CELL_WIDTH + 1;
/// Grid points up the whole world.
const POINTS_UP: usize = WORLD_HEIGHT / CELL_HEIGHT + 1;

/// The cave noises at a grid of points over one chunk, blended in between.
pub struct CaveGrid {
    /// `noise_caves` at each grid point, indexed by [`CaveGrid::index`].
    caves: Vec<f64>,
    /// The noodle values at each grid point.
    noodles: Vec<Noodles>,
    /// How many grid levels were sampled, from the bottom of the world: the ones above
    /// are never needed, as there's no rock up there to carve.
    levels: usize,
}

impl CaveGrid {
    fn index(i: usize, j: usize, k: usize) -> usize {
        i + POINTS_ACROSS * (k + POINTS_ACROSS * j)
    }

    /// Samples the noises at every grid point of the chunk whose minimum corner is
    /// `(min_x, min_z)`, from the bottom of the world up to the first grid level at or
    /// above `top_y`.
    ///
    /// * `noises`: The cave noises.
    /// * `min_x`, `min_z`: The chunk's minimum corner.
    /// * `top_y`: The highest block that might be carved (the chunk's highest surface).
    pub fn sample(noises: &CaveNoises, min_x: i32, min_z: i32, top_y: i32) -> Self {
        // The level at or below the top block, and the one above it to blend towards.
        let levels = ((top_y - MIN_Y).max(0) as usize / CELL_HEIGHT + 2).min(POINTS_UP);
        let mut caves = vec![0.0; POINTS_ACROSS * POINTS_ACROSS * levels];
        let mut noodles = vec![Noodles::default(); caves.len()];
        for j in 0..levels {
            let y = (MIN_Y + (j * CELL_HEIGHT) as i32) as f64;
            for k in 0..POINTS_ACROSS {
                let z = (min_z + (k * CELL_WIDTH) as i32) as f64;
                for i in 0..POINTS_ACROSS {
                    let x = (min_x + (i * CELL_WIDTH) as i32) as f64;
                    caves[Self::index(i, j, k)] = noises.noise_caves(x, y, z);
                    noodles[Self::index(i, j, k)] = noises.noodles(x, y, z);
                }
            }
        }
        Self {
            caves,
            noodles,
            levels,
        }
    }

    /// The cave density at a block: positive is rock, zero or below is cave.
    ///
    /// Trilinear interpolation: find the grid cell the block is in and how far across
    /// it, `t`, along each axis (0 at the cell's low corner, up to 7/8 or 3/4). Blend the
    /// cell's 8 corners along x, then those 4 results along z, then those 2 along y.
    /// The noodles are blended the same way and only then turned into a density, then
    /// the lower of the two densities wins.
    ///
    /// * `lx`, `lz`: The block's column in the chunk, 0 to 15.
    /// * `ly`: The block's height above the bottom of the world. Must be below the
    ///   grid's top level.
    pub fn density(&self, lx: usize, ly: usize, lz: usize) -> f64 {
        let (i, tx) = (
            lx / CELL_WIDTH,
            (lx % CELL_WIDTH) as f64 / CELL_WIDTH as f64,
        );
        let (k, tz) = (
            lz / CELL_WIDTH,
            (lz % CELL_WIDTH) as f64 / CELL_WIDTH as f64,
        );
        let (j, ty) = (
            ly / CELL_HEIGHT,
            (ly % CELL_HEIGHT) as f64 / CELL_HEIGHT as f64,
        );
        assert!(j + 1 < self.levels, "y {ly} is above the sampled grid");

        let lerp = |t: f64, a: f64, b: f64| a + t * (b - a);
        let caves = |di, dj, dk| self.caves[Self::index(i + di, j + dj, k + dk)];
        let noodles = |di, dj, dk| self.noodles[Self::index(i + di, j + dj, k + dk)];

        let level = |dj| {
            let near = lerp(tx, caves(0, dj, 0), caves(1, dj, 0));
            let far = lerp(tx, caves(0, dj, 1), caves(1, dj, 1));
            lerp(tz, near, far)
        };
        let cave = lerp(ty, level(0), level(1));

        let noodle_level = |dj| {
            let near = Noodles::lerp(tx, noodles(0, dj, 0), noodles(1, dj, 0));
            let far = Noodles::lerp(tx, noodles(0, dj, 1), noodles(1, dj, 1));
            Noodles::lerp(tz, near, far)
        };
        let noodle = Noodles::lerp(ty, noodle_level(0), noodle_level(1)).density();

        cave.min(noodle)
    }
}

/// Carves the noise caves out of a filled chunk.
///
/// Every block from just above the bottom of the world up to its column's surface whose
/// density is zero or below is carved (if it can be: see [`carve`]). Carved blocks with
/// solid rock somewhere above them are marked in `mask`, as TFC does: they're inside a
/// cave. A carved block open to the sky (a cave entrance) isn't. Returns how many blocks
/// were carved.
///
/// * `chunk`: The filled chunk, heights and all.
/// * `noises`: The cave noises.
/// * `filling`: What each becomes.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
pub fn carve_noise_caves(
    chunk: &mut TerrainChunk,
    mask: &mut CarvingMask,
    noises: &CaveNoises,
    filling: Filling,
    chunk_x: i32,
    chunk_z: i32,
) -> usize {
    let top = (0..16)
        .flat_map(|z| (0..16).map(move |x| (x, z)))
        .map(|(x, z)| chunk.height(x, z))
        .max()
        .unwrap();
    let grid = CaveGrid::sample(noises, 16 * chunk_x, 16 * chunk_z, top);
    let mut carved = 0;
    for lz in 0..16 {
        for lx in 0..16 {
            let surface = (chunk.height(lx, lz) - MIN_Y).clamp(-1, WORLD_HEIGHT as i32 - 1);
            // Top down, as TFC fills. The bottom block of the world is never carved, so
            // there's always a floor.
            let mut roofed = false;
            for ly in (1..=surface).rev() {
                let ly = ly as usize;
                let density = grid.density(lx, ly, lz);
                if density <= 0.0 && carve(chunk, [lx, ly, lz], density, filling) {
                    carved += 1;
                    if roofed {
                        mask.set(lx, ly, lz);
                    }
                } else if carvable(chunk.get(lx, ly, lz)) {
                    roofed = true;
                }
            }
        }
    }
    carved
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluid::Fluid;
    use crate::rock::{Rock, RockForm};

    fn rock() -> TerrainBlock {
        TerrainBlock::Rock(Rock::Granite, RockForm::Raw)
    }

    /// A chunk of solid rock up to `height`, with water above it up to `water_top`.
    fn solid_chunk(height: i32, water_top: i32) -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                chunk.set_height(x, z, height);
                for y in MIN_Y..=height.max(water_top) {
                    let block = if y <= height {
                        rock()
                    } else {
                        TerrainBlock::Water(Fluid::Fresh)
                    };
                    chunk.set(x, (y - MIN_Y) as usize, z, block);
                }
            }
        }
        chunk
    }

    // ---- carving rules ----

    #[test]
    fn only_solid_non_ice_blocks_are_carvable() {
        assert!(carvable(rock()) && carvable(TerrainBlock::DIRT) && carvable(TerrainBlock::GRASS));
        assert!(carvable(TerrainBlock::BituminousCoal));
        assert!(
            !carvable(TerrainBlock::Air)
                && !carvable(TerrainBlock::Water(Fluid::Fresh))
                && !carvable(TerrainBlock::Ice)
        );
    }

    #[test]
    fn only_water_over_sea_level_keeps_caves_off() {
        // A lake 20 deep in a crater.
        let mut chunk = solid_chunk(100, 120);
        let floor = (100 - MIN_Y) as usize;
        let dry: Filling = &|_, _| Some(TerrainBlock::Air);
        assert!(touches_high_water(&chunk, 5, floor, 5), "its bed");
        assert!(!carve(&mut chunk, [5, floor, 5], 0.0, dry));
        assert!(!touches_high_water(&chunk, 5, floor - 1, 5), "one down");
        assert!(carve(&mut chunk, [5, floor - 1, 5], 0.0, dry));
        assert_eq!(chunk.get(5, floor - 1, 5), TerrainBlock::Air);
        // Beside water counts too, but not diagonally.
        chunk.set(8, 150, 8, TerrainBlock::Water(Fluid::Fresh));
        assert!(touches_high_water(&chunk, 9, 150, 8) && touches_high_water(&chunk, 8, 150, 7));
        assert!(touches_high_water(&chunk, 8, 149, 8), "below it");
        assert!(!touches_high_water(&chunk, 9, 149, 9));
        // The sea's floor is the aquifers' business.
        let sea = solid_chunk(40, SEA_LEVEL_Y - 1);
        assert!(!touches_high_water(&sea, 5, (40 - MIN_Y) as usize, 5));
    }

    #[test]
    fn a_carved_block_becomes_whats_asked_or_stays() {
        let mut chunk = solid_chunk(40, 40);
        let water = TerrainBlock::Water(Fluid::Fresh);
        let filling: Filling = &|[x, _, _], density| (x > 3 && density < -0.5).then_some(water);
        assert!(carve(&mut chunk, [4, 20, 0], -0.6, filling));
        assert_eq!(chunk.get(4, 20, 0), water);
        assert!(!carve(&mut chunk, [3, 20, 0], -0.6, filling));
        assert!(!carve(&mut chunk, [5, 20, 0], 0.0, filling));
        assert_eq!(chunk.get(5, 20, 0), rock());
    }

    // ---- the noises ----

    #[test]
    fn noodles_only_where_the_toggle_is_on() {
        let off = Noodles {
            toggle: -0.1,
            thickness: 0.0,
            ridge_a: 0.0,
            ridge_b: 0.0,
        };
        assert_eq!(off.density(), f64::INFINITY);
        let on = Noodles { toggle: 0.0, ..off };
        assert!(on.density() < 0.0, "both ridges at their sheet: inside");
        let one_ridge = Noodles { ridge_b: 0.5, ..on };
        assert!(one_ridge.density() > 0.0, "only on one sheet: rock");
        // Thickness -1 to 1 maps to 0.05 to 0.1.
        let thick = Noodles {
            thickness: 1.0,
            ridge_a: 0.06,
            ridge_b: 0.0,
            ..on
        };
        let thin = Noodles {
            thickness: -1.0,
            ..thick
        };
        assert!(
            thick.density() < 0.0 && thin.density() > 0.0,
            "{} {}",
            thick.density(),
            thin.density()
        );
    }

    #[test]
    fn noodles_stop_outside_their_heights() {
        let noises = CaveNoises::new(1);
        assert_eq!(noises.noodles(5.0, -61.0, 5.0).toggle, -1.0);
        assert_eq!(noises.noodles(5.0, 320.0, 5.0).density(), f64::INFINITY);
    }

    #[test]
    fn caves_fade_out_going_up() {
        let noises = CaveNoises::new(42);
        let open = |y: f64| {
            (0..2000)
                .filter(|i| noises.noise_caves((i * 37) as f64, y, (i * -53) as f64) <= 0.0)
                .count()
        };
        let (deep, shallow, high) = (open(-20.0), open(20.0), open(100.0));
        // Entrances get more common up to y = 30, so 20 has as many caves as deep down;
        // above that the fade takes over.
        assert!(
            deep > 100 && shallow > 100,
            "deep {deep}, shallow {shallow} of 2000"
        );
        assert!(high < deep.min(shallow) / 10, "few caves up high: {high}");
        assert_eq!(open(319.0), 0, "the fade makes everything solid at the top");
    }

    #[test]
    fn caves_are_a_minority_of_the_underground() {
        let noises = CaveNoises::new(42);
        let open = (0..4000)
            .filter(|i| {
                let (x, y, z) = ((i * 13) as f64, (-60 + i % 80) as f64, (i * 29) as f64);
                noises
                    .noise_caves(x, y, z)
                    .min(noises.noodles(x, y, z).density())
                    <= 0.0
            })
            .count();
        assert!((80..1600).contains(&open), "{open} of 4000 points are cave");
    }

    // ---- the grid ----

    #[test]
    fn the_grid_matches_the_noise_at_its_points() {
        let noises = CaveNoises::new(42);
        let grid = CaveGrid::sample(&noises, 32, -48, 100);
        for (lx, ly, lz) in [(0, 0, 0), (4, 8, 12), (12, 64, 8), (8, 120, 4)] {
            let (x, y, z) = (
                (32 + lx) as f64,
                (MIN_Y + ly as i32) as f64,
                (-48 + lz) as f64,
            );
            let expected = noises
                .noise_caves(x, y, z)
                .min(noises.noodles(x, y, z).density());
            assert!(
                (grid.density(lx as usize, ly, lz as usize) - expected).abs() < 1e-12,
                "({lx}, {ly}, {lz})"
            );
        }
    }

    #[test]
    fn the_grid_blends_smoothly_between_its_points() {
        let noises = CaveNoises::new(42);
        let grid = CaveGrid::sample(&noises, 0, 0, 200);
        // Halfway between two points along y is the average of them (where the noodles
        // are off, so only the caves count).
        for lx in [0, 4, 8, 12] {
            for ly in (0..200).step_by(8) {
                let (lo, hi, mid) = (
                    grid.density(lx, ly, 0),
                    grid.density(lx, ly + 8, 0),
                    grid.density(lx, ly + 4, 0),
                );
                let caves_only = |j| grid.noodles[CaveGrid::index(lx / 4, j, 0)].toggle < 0.0;
                if caves_only(ly / 8) && caves_only(ly / 8 + 1) {
                    assert!((mid - (lo + hi) / 2.0).abs() < 1e-12, "({lx}, {ly})");
                }
            }
        }
    }

    #[test]
    fn neighbouring_chunks_agree_on_their_shared_edge() {
        let noises = CaveNoises::new(42);
        let left = CaveGrid::sample(&noises, 0, 0, 100);
        let right = CaveGrid::sample(&noises, 16, 0, 100);
        for j in 0..left.levels {
            for k in 0..POINTS_ACROSS {
                assert_eq!(
                    left.caves[CaveGrid::index(4, j, k)],
                    right.caves[CaveGrid::index(0, j, k)]
                );
            }
        }
    }

    #[test]
    fn the_grid_only_samples_as_high_as_needed() {
        let noises = CaveNoises::new(1);
        assert_eq!(
            CaveGrid::sample(&noises, 0, 0, 70).levels,
            (70 - MIN_Y) as usize / 8 + 2
        );
        assert_eq!(CaveGrid::sample(&noises, 0, 0, 1000).levels, POINTS_UP);
    }

    // ---- the mask ----

    #[test]
    fn the_mask_remembers_exactly_what_was_set() {
        let mut mask = CarvingMask::new();
        let marked = [
            (0, 0, 0),
            (15, 383, 15),
            (3, 100, 9),
            (4, 100, 9),
            (3, 101, 9),
        ];
        for &(x, y, z) in &marked {
            mask.set(x, y, z);
        }
        for &(x, y, z) in &marked {
            assert!(mask.get(x, y, z));
        }
        assert!(!mask.get(5, 100, 9) && !mask.get(3, 100, 10));
        assert_eq!(mask.count(), 5);
    }

    #[test]
    fn the_mask_iterates_bottom_up_in_order() {
        let mut mask = CarvingMask::new();
        for &(x, y, z) in &[
            (15, 383, 15),
            (3, 100, 9),
            (0, 0, 0),
            (2, 100, 9),
            (1, 100, 10),
        ] {
            mask.set(x, y, z);
        }
        let found: Vec<_> = mask.iter().collect();
        assert_eq!(
            found,
            vec![
                (0, 0, 0),
                (2, 100, 9),
                (3, 100, 9),
                (1, 100, 10),
                (15, 383, 15)
            ]
        );
    }

    // ---- carving ----

    #[test]
    fn noise_caves_carve_some_rock_but_not_the_sky_or_the_sea() {
        let noises = CaveNoises::new(42);
        let mut total = 0;
        for (cx, cz) in [(0, 0), (3, -7), (-12, 5)] {
            let mut chunk = solid_chunk(40, 62);
            let mut mask = CarvingMask::new();
            let carved = carve_noise_caves(
                &mut chunk,
                &mut mask,
                &noises,
                &|_, _| Some(TerrainBlock::Air),
                cx,
                cz,
            );
            total += carved;
            assert!(mask.count() <= carved);
            for (x, y, z) in mask.iter() {
                assert_eq!(
                    chunk.get(x, y, z),
                    TerrainBlock::Air,
                    "masked blocks are carved"
                );
                assert!(
                    (y + 1..WORLD_HEIGHT).any(|above| carvable(chunk.get(x, above, z))),
                    "and roofed"
                );
            }
            for z in 0..16 {
                for x in 0..16 {
                    // Water untouched, nothing carved right under it.
                    for y in 41..=62 {
                        assert_eq!(
                            chunk.get(x, (y - MIN_Y) as usize, z),
                            TerrainBlock::Water(Fluid::Fresh)
                        );
                    }
                    assert_eq!(
                        chunk.get(x, (40 - MIN_Y) as usize, z),
                        rock(),
                        "the sea floor stays"
                    );
                }
            }
        }
        let solid = 3 * 256 * (40 - MIN_Y + 1) as usize;
        assert!(
            total > 0 && total < solid / 3,
            "{total} of {solid} blocks carved"
        );
    }
}
