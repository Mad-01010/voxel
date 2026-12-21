//! Each biome's height function: the height of the terrain surface at a column, in
//! blocks, before blending. A port of TFC's `BiomeNoise`.
//!
//! Heights are absolute world y, as in TFC, with sea level at [`SEA_LEVEL`]. Every
//! biome is built from the same world seed, so biomes that share a function (plains
//! and river valleys, say) have exactly the same terrain, and biomes with similar ones
//! (plains and hills) line up where they blend.
//!
//! Every TFC biome function is ported (see [`height_noise`]). Cenotes are more than a height:
//! `crate::cenotes` carves them in 3D. Shield volcanoes go by the region's own hotspot noise
//! (`region::hotspots`), which isn't TFC's bit for bit but is what placed their biomes, and
//! rift valleys and ocean ridges run along the edges of the region's own plates
//! ([`region_plates`]) for the same reason; the volcanoes centred on cells are in
//! `crate::volcano`.

use crate::{
    biome::Biome,
    cellular::Cellular2D,
    noise::{Noise2D, OpenSimplex2D},
    region::{
        active_hot_spots, ancient_hot_spots, dormant_hot_spots, extinct_hot_spots,
        hot_spot_intensity, units,
    },
    volcano::cells::{Cellular, DEFAULT_JITTER, hash_double},
};

/// The world y of the sea surface. TFC's `SEA_LEVEL_Y`.
pub const SEA_LEVEL: f64 = 63.0;

/// Simplex noise for a TFC seed plus an offset, as TFC's `new OpenSimplex2D(seed + n)`
/// does: Java folds a 64-bit seed to 32 bits with `seed ^ (seed >> 32)`.
pub fn simplex(seed: u64, offset: u64) -> OpenSimplex2D {
    let s = seed.wrapping_add(offset);
    OpenSimplex2D::new((s ^ (s >> 32)) as u32 as i32)
}

/// Linear map from `in_min..in_max` to `out_min..out_max`, not clamped (TFC's `Mth.map`).
pub fn map(value: f64, in_min: f64, in_max: f64, out_min: f64, out_max: f64) -> f64 {
    out_min + (value - in_min) / (in_max - in_min) * (out_max - out_min)
}

/// Like [`map`], but clamped to the output range (TFC's `Mth.clampedMap`).
pub fn clamped_map(value: f64, in_min: f64, in_max: f64, out_min: f64, out_max: f64) -> f64 {
    let t = ((value - in_min) / (in_max - in_min)).clamp(0.0, 1.0);
    out_min + t * (out_max - out_min)
}

// ---- simple terrain ----

/// Gentle rolling noise between `SEA_LEVEL + min_height` and `SEA_LEVEL + max_height`.
/// The most common height function: plains, hills, plateaus and many more.
pub fn hills(seed: u64, min_height: f64, max_height: f64) -> impl Noise2D {
    simplex(seed, 0)
        .spread(0.05)
        .octaves(4)
        .scaled(SEA_LEVEL + min_height, SEA_LEVEL + max_height)
}

/// A flat surface at `SEA_LEVEL + height`. For biomes whose real shape comes from
/// elsewhere (shores), but still need a height to blend with.
pub fn constant(height: f64) -> impl Noise2D {
    move |_: f64, _: f64| SEA_LEVEL + height
}

/// Flattened noise right around sea level: lots of small pools above and below the
/// water line. Lowlands and salt marshes.
pub fn lowlands(seed: u64) -> impl Noise2D {
    hills(seed, -3.0, -2.0).add(
        simplex(seed, 1)
            .octaves(6)
            .spread(0.55)
            .scaled(-2.0, 2.0)
            .clamped(-2.0, 1.0),
    )
}
/// Small bumps just above sea level, for beaches.
pub fn shore(seed: u64) -> impl Noise2D {
    simplex(seed, 0)
        .octaves(4)
        .spread(0.17)
        .scaled(SEA_LEVEL, SEA_LEVEL + 5.0)
}

/// A lake bed, mostly between 12 below and 2 above sea level, with the odd island.
pub fn lake(seed: u64) -> impl Noise2D {
    simplex(seed, 0)
        .octaves(4)
        .spread(0.15)
        .scaled(SEA_LEVEL - 12.0, SEA_LEVEL + 2.0)
        .add(
            simplex(seed, 1)
                .octaves(5)
                .spread(0.1)
                .map(|v| v * v * v * v)
                .scaled(-2.0, 2.0)
                .clamped(0.0, 2.0),
        )
}

/// Very flat ground just above sea level: mud flats.
pub fn flats(seed: u64) -> impl Noise2D {
    simplex(seed, 0)
        .octaves(4)
        .spread(0.03)
        .scaled(SEA_LEVEL - 12.0, SEA_LEVEL + 8.0)
        .clamped(SEA_LEVEL, SEA_LEVEL + 2.0)
}

/// Flat ground at or just under sea level: salt flats.
pub fn salt_flats(seed: u64) -> impl Noise2D {
    simplex(seed, 0)
        .octaves(4)
        .spread(0.05)
        .scaled(SEA_LEVEL - 16.0, SEA_LEVEL + 10.0)
        .clamped(SEA_LEVEL - 2.0, SEA_LEVEL)
}

/// Long sand dunes, between `SEA_LEVEL + min_height` and `SEA_LEVEL + max_height`.
///
/// A sawtooth of the x coordinate (bent by a slow sine along z and a little noise)
/// makes parallel ridges with one gentle and one steep face, like real dunes.
pub fn dunes(seed: u64, min_height: f64, max_height: f64) -> impl Noise2D {
    simplex(seed, 0)
        .spread(0.02)
        .scaled(-3.0, 3.0)
        .add(|x: f64, z: f64| x / 6.0 + 20.0 * (z / 240.0).sin())
        .map(|v| {
            // Java's % keeps the sign of the dividend, like Rust's.
            let m = v % 5.0;
            1.3 * ((m - 1.0).abs() * if m - (v % 1.0) > 0.0 { 0.5 } else { 2.0 } - 1.0)
        })
        .clamped(-1.0, 1.0)
        .lazy_product(
            simplex(seed, 0)
                .octaves(4)
                .spread(0.1)
                .scaled(-1.0, 2.0)
                .clamped(0.4, 1.0),
        )
        .scaled(SEA_LEVEL + min_height, SEA_LEVEL + max_height)
}

/// Rolling hills stretched along z: glacial drumlins.
pub fn drumlins(seed: u64) -> impl Noise2D {
    simplex(seed, 0)
        .octaves(3)
        .spread(0.04)
        .scaled(SEA_LEVEL - 16.0, SEA_LEVEL + 32.0)
        .stretch_z(2.5)
}

/// Lumpy glacial ground: knobs and kettle holes, with flat ground between.
pub fn knob_and_kettle(seed: u64) -> impl Noise2D {
    simplex(seed, 0)
        .octaves(2)
        .spread(0.03)
        .map(|y| {
            if y > 0.3 {
                y - 0.3
            } else if y < -0.3 {
                y + 0.3
            } else {
                0.0
            }
        })
        .scaled(-12.0, 10.0)
        .add(hills(seed, -3.0, 3.0))
}

// ---- oceans ----

/// Sea floor between `SEA_LEVEL + depth_min` and `SEA_LEVEL + depth_max`, domain-warped
/// into swirls.
pub fn ocean(seed: u64, depth_min: f64, depth_max: f64) -> impl Noise2D {
    let warp = simplex(seed, 0)
        .octaves(2)
        .spread(0.015)
        .scaled(-30.0, 30.0);
    simplex(seed, 1)
        .octaves(4)
        .spread(0.11)
        .scaled(SEA_LEVEL + depth_min, SEA_LEVEL + depth_max)
        .warped(warp)
}

/// Deep sea floor with trenches cut into it: ridged noise, cubed so only the ridge
/// lines go deep.
pub fn ocean_trench(seed: u64, depth_min: f64, depth_max: f64) -> impl Noise2D {
    let warp = simplex(seed, 0)
        .octaves(2)
        .spread(0.015)
        .scaled(-30.0, 30.0);
    let trenches = simplex(seed, 1).octaves(4).spread(0.015).ridged().map(|x| {
        if x > -0.3 {
            let t = (x + 0.3) / 1.3;
            -16.0 * t * t * t
        } else {
            0.0
        }
    });
    simplex(seed, 2)
        .octaves(4)
        .spread(0.11)
        .scaled(SEA_LEVEL + depth_min, SEA_LEVEL + depth_max)
        .add(trenches)
        .warped(warp)
}

/// The shape of the ridges along the middle of oceans, where two plates pull apart and new sea
/// floor wells up, given the plates' edges: TFC's `oceanRidge`, all but the cells.
///
/// A ridge is cut across by faults. Between two of them a stretch of it is shifted sideways by
/// some multiple of 30 blocks, the same way on both plates, and at the fault itself it dips to
/// the plain.
pub struct RidgeShape {
    /// The deep sea's floor, which the ridge stands on.
    plain: Box<dyn Noise2D>,
    /// Which stretch of the ridge a place along the edge is in: each whole number is one, and
    /// the faults are half way between them.
    stretch: OpenSimplex2D,
    /// Roughens the ridge's contours.
    texture: OpenSimplex2D,
}

impl RidgeShape {
    /// The ocean ridges of a world.
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            plain: ocean(seed, -46.0, -30.0).boxed(),
            stretch: simplex(seed, 0)
                .octaves(2)
                .spread(jf(0.0018))
                .scaled(-4.5, 4.5),
            texture: simplex(seed, 0)
                .octaves(2)
                .spread(jf(0.05))
                .scaled(0.0, 20.0),
        }
    }

    /// How far a column is from the ridge's middle line, shifted by the faults and roughened
    /// (TFC's `getOceanRidgeWarpedEdgeDistanceAndScale`).
    ///
    /// * `at`: The plates' edge beside the column.
    /// * `x`, `z`: The column, in blocks.
    ///
    /// Returns the distance, in blocks.
    pub fn distance(&self, at: &PlateEdge, x: f64, z: f64) -> f64 {
        let stretch = self.stretch.get(at.nearest.0, at.nearest.1);
        // Java's `Math.round` takes a half up, where Rust's `round` takes it away from zero.
        let shift = 30.0 * (stretch + 0.5).floor();
        let warp = self.texture.get(x, z) + shift;
        // Opposite signs on the two plates, so both sides move the same way.
        let warp = if at.neighbour_is_east { -warp } else { warp };
        (at.distance + warp).abs()
    }

    /// The height at a column.
    ///
    /// Going out from the middle line: a rift 36 under the sea, rising to the crest 12 under
    /// it at 27 blocks, then a long slope down to the plain by 120.
    ///
    /// * `at`: The plates' edge beside the column.
    /// * `x`, `z`: The column, in blocks.
    ///
    /// Returns the height.
    pub fn height(&self, at: &PlateEdge, x: f64, z: f64) -> f64 {
        let distance = self.distance(at, x, z);
        let crest = SEA_LEVEL - 12.0;
        let ridge = if distance < 27.0 {
            map(distance, 0.0, 27.0, SEA_LEVEL - 36.0, crest)
        } else {
            clamped_map(distance, 27.0, 120.0, crest, SEA_LEVEL - 50.0)
        };
        let plain = self.plain.get(x, z);
        if ridge <= plain {
            return plain;
        }
        // 0 at a fault, 1 a little way off it.
        let stretch = self.stretch.get(at.nearest.0, at.nearest.1);
        let from_fault = (stretch.rem_euclid(1.0) - 0.5).abs();
        map(
            clamped_map(from_fault, 0.0, 0.05, 0.0, 1.0),
            0.0,
            1.0,
            plain,
            ridge,
        )
    }
}

/// The ocean ridges of a world, along the edges of the region's plates (TFC's `oceanRidge`;
/// see [`RidgeShape`]).
///
/// The surface asks for the same distance as the height goes by, so it's a type of its own and
/// not only a noise.
pub struct OceanRidges {
    plates: Cellular2D,
    shape: RidgeShape,
}

impl OceanRidges {
    /// A world's ocean ridges.
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            plates: region_plates(seed as u32),
            shape: RidgeShape::new(seed),
        }
    }

    /// How far a column is from a ridge's middle line ([`RidgeShape::distance`]).
    ///
    /// * `x`, `z`: The column, in blocks.
    ///
    /// Returns the distance, in blocks.
    pub fn distance(&self, x: f64, z: f64) -> f64 {
        self.shape
            .distance(&PlateEdge::beside(&self.plates, x, z), x, z)
    }

    /// The height at a column ([`RidgeShape::height`]).
    ///
    /// * `x`, `z`: The column, in blocks.
    ///
    /// Returns the height.
    pub fn height(&self, x: f64, z: f64) -> f64 {
        self.shape
            .height(&PlateEdge::beside(&self.plates, x, z), x, z)
    }
}

// ---- ground shaped by frost ----

/// How close to the border between two cells the cracks of patterned ground are, as the
/// difference between the squared distances to the two centres.
const CRACK: f64 = 0.12;

/// The polygons frost cracks the ground into (the cells of TFC's `patternedGround` and
/// `invertedPatternedGround`): about 20 blocks across.
///
/// * `seed`: The world seed.
///
/// Returns a noise that's 0 on the borders between polygons and grows towards their middles.
fn frost_polygons(seed: u64) -> impl Noise2D {
    let cells = Cellular::with(seed, 0.25, 1).spread_f64(0.05);
    move |x: f64, z: f64| {
        let cell = cells.cell(x, z);
        cell.f2 - cell.f1
    }
}

/// The cracks between frost polygons, a block deep, to add to other ground (TFC's
/// `patternedGround`).
///
/// * `seed`: The world seed.
///
/// Returns a noise that's -1 in a crack and 0 elsewhere.
pub fn patterned_ground(seed: u64) -> impl Noise2D {
    frost_polygons(seed).map(|border| if border < CRACK { -1.0 } else { 0.0 })
}

/// Frost polygons with their borders raised and their middles wet (TFC's
/// `invertedPatternedGround`). On ground over the sea the borders stand a block proud; under
/// it every polygon is a pool 3 deep, stepping up to banks just under the surface.
///
/// * `seed`: The world seed.
///
/// Returns the noise.
pub fn inverted_patterned_ground(seed: u64) -> impl Noise2D {
    let ground = hills(seed, -4.0, 3.0);
    let polygons = frost_polygons(seed);
    move |x: f64, z: f64| {
        let height = ground.get(x, z);
        let border = polygons.get(x, z);
        if height >= SEA_LEVEL {
            height + if border < CRACK { 1.0 } else { 0.0 }
        } else if border < CRACK {
            SEA_LEVEL - 1.0
        } else if border < 0.22 {
            SEA_LEVEL - 2.0
        } else {
            SEA_LEVEL - 3.0
        }
    }
}

/// Rings of stones that frost has heaved out of the ground, a block high, to add to other
/// ground (TFC's `stoneCircles`, after Svalbard's).
///
/// * `seed`: The world seed.
///
/// Returns a noise that's 1 on a ring and 0 elsewhere.
pub fn stone_circles(seed: u64) -> impl Noise2D {
    let cells = Cellular::with(seed, 0.26, 1).spread_f64(0.09);
    move |x: f64, z: f64| {
        let from_centre = cells.cell(x, z).f1;
        if from_centre > 0.06 && from_centre < 0.13 {
            1.0
        } else {
            0.0
        }
    }
}

// ---- rugged terrain ----

/// TFC's piecewise curve for [`sharp_hills`]: flattens the middle of the noise's range
/// and steepens the parts either side of it, turning slopes into cliffs.
pub fn sharp_hills_map(value: f64) -> f64 {
    const IN: [f64; 6] = [1.0, 0.67, 0.15, -0.15, -0.67, -1.0];
    const OUT: [f64; 6] = [1.0, 0.7, 0.5, -0.5, -0.7, -1.0];
    for i in 1..5 {
        if value > IN[i] {
            return map(value, IN[i], IN[i - 1], OUT[i], OUT[i - 1]);
        }
    }
    map(value, IN[5], IN[4], OUT[5], OUT[4])
}

/// Hills with sharp, rocky steps, between roughly `SEA_LEVEL - min_height` and
/// `SEA_LEVEL + max_height`.
///
/// A slow noise blends between plain hills and hills put through [`sharp_hills_map`],
/// so some areas are rolling and others are cliffy, and a little extra noise breaks up
/// the flat tops the curve makes.
pub fn sharp_hills(seed: u64, min_height: f64, max_height: f64) -> impl Noise2D {
    let base = simplex(seed, 0).octaves(4).spread(0.08);
    let lerp = simplex(seed, 7198234123)
        .spread(0.013)
        .scaled(-0.3, 1.6)
        .clamped(0.0, 1.0);
    let variance = simplex(seed, 67981832123)
        .octaves(3)
        .spread(0.06)
        .scaled(-0.2, 0.2);
    let lerp_mapped = move |x: f64, z: f64| {
        let value = base.get(x, z);
        let t = lerp.get(x, z);
        value + t * (sharp_hills_map(value) - value)
    };
    lerp_mapped.add(variance).scaled_from(
        -0.75,
        0.7,
        SEA_LEVEL - min_height,
        SEA_LEVEL + max_height,
    )
}

/// Snaking ridges and canyons from heavily domain-warped noise, between
/// `SEA_LEVEL + min_height` and `SEA_LEVEL + max_height`.
pub fn canyons(seed: u64, min_height: f64, max_height: f64) -> impl Noise2D {
    let warp = simplex(seed, 0)
        .octaves(4)
        .spread(0.03)
        .scaled(-100.0, 100.0);
    simplex(seed, 1)
        .octaves(4)
        .spread(0.06)
        .warped(warp)
        .map(|x| if x > 0.4 { x - 0.8 } else { -x })
        .scaled_from(-0.4, 0.8, SEA_LEVEL + min_height, SEA_LEVEL + max_height)
}

/// High, flat ground cut by steep terraced gullies, like mesas: a plateau `height`
/// above sea level, with relief carved up to `depth` deep.
pub fn badlands(seed: u64, height: f64, depth: f64) -> impl Noise2D {
    simplex(seed, 0)
        .octaves(4)
        .spread(0.025)
        .scaled(SEA_LEVEL + height, SEA_LEVEL + height + 10.0)
        .add(
            simplex(seed, 1)
                .octaves(4)
                .spread(0.04)
                .ridged()
                .map(|x| 1.3 * -(if x > 0.0 { x * x * x } else { 0.5 * x }))
                .scaled_from(-1.0, 0.3, -1.0, 1.0)
                .terraces(15)
                .scaled(-depth, 0.0),
        )
        .map(|x| {
            if x < SEA_LEVEL {
                SEA_LEVEL - 0.3 * (SEA_LEVEL - x)
            } else {
                x
            }
        })
}

/// Adds TFC's mountain cliffs to a height function: wherever the terrain rises above a
/// noisy `start` height, cliff noise (zero over half the map) is faded in on top.
fn with_cliffs(
    base: impl Noise2D,
    seed: u64,
    spread_factor: f64,
    cliff_min: f64,
    cliff_max: f64,
    start_min: f64,
    start_max: f64,
) -> impl Noise2D {
    let cliffs = simplex(seed, 2)
        .octaves(2)
        .spread(0.01 * spread_factor)
        .scaled(cliff_min, cliff_max)
        .map(|x| x.max(0.0));
    let start = simplex(seed, 3)
        .octaves(2)
        .spread(0.01 * spread_factor)
        .scaled(start_min, start_max);
    move |x: f64, z: f64| {
        let mut height = base.get(x, z);
        if height > start_min {
            let below_cliff = start.get(x, z) - height;
            if below_cliff < 0.0 {
                height += clamped_map(below_cliff, 0.0, -1.0, 0.0, 1.0) * cliffs.get(x, z);
            }
        }
        height
    }
}

/// Large rounded mountains: fractal noise plus ridges, cubed so most ground stays low
/// and the peaks rise sharply, with cliffs above about y = 120.
///
/// * `base_height`, `scale_height`: The floor is `SEA_LEVEL + base_height`; peaks reach
///   about `scale_height` above it.
/// * `spread_factor`: Scales the size of the features; below 1 makes them larger.
pub fn mountains(
    seed: u64,
    base_height: f64,
    scale_height: f64,
    spread_factor: f64,
) -> impl Noise2D {
    let base = simplex(seed, 0)
        .octaves(6)
        .spread(0.14 * spread_factor)
        .add(
            simplex(seed, 1)
                .octaves(4)
                .spread(0.02 * spread_factor)
                .scaled(-0.9, 0.9)
                .ridged(),
        )
        .map(move |x| {
            let x0 = x + 1.0;
            SEA_LEVEL + base_height + scale_height * 0.125 * x0 * x0 * x0
        });
    with_cliffs(base, seed, spread_factor, -25.0, 25.0, 120.0, 160.0)
}

/// Rocky islands: like [`mountains`], but low, with cliffs near sea level.
pub fn rocky_islands(seed: u64) -> impl Noise2D {
    let base = simplex(seed, 0).octaves(4).spread(0.14).map(|x| {
        let x0 = 0.125 * (x + 1.0) * (x + 1.0) * (x + 1.0);
        SEA_LEVEL - 15.0 + 50.0 * x0
    });
    with_cliffs(
        base,
        seed,
        1.0,
        -10.0,
        18.0,
        SEA_LEVEL - 5.0,
        SEA_LEVEL + 5.0,
    )
}

/// TFC's biggest mountains: long ridges with passes cut through them, warped peaks on
/// top, flat valley floors between, and cliffs high up.
///
/// * `base_height`: Valley floors sit around `SEA_LEVEL + base_height`.
/// * `scale_height`: How far ridges rise above the valleys.
/// * `spread_factor`: Scales the size of the features; below 1 makes them larger.
/// * `cliff_start`, `cliff_variance`: Cliffs appear above `cliff_start`, give or take
///   `cliff_variance`.
pub fn ridge_mountains(
    seed: u64,
    base_height: f64,
    scale_height: f64,
    spread_factor: f64,
    cliff_start: f64,
    cliff_variance: f64,
) -> impl Noise2D {
    // Ridges along the zeros of the noise; valleys pulled down to the base level.
    // Closures that build a fresh copy, because noises aren't `Clone` and these are
    // needed in several places. Each copy has the same seed, so they're identical.
    let ridges = || {
        simplex(seed, 3987677)
            .octaves(4)
            .spread(0.022)
            .map(|y| 1.0 - 2.8 * y * y)
    };
    // Passes cut through the ridges so they can be crossed, deeper near ridge tops.
    let carved = || {
        let passes = simplex(seed, 454379)
            .octaves(2)
            .spread(0.003)
            .map(|y| 16.0 * y * y);
        let pass_floor = ridges().map(|y| clamped_map(y, 0.3, 0.9, 0.3, 0.5));
        ridges().min(passes.add(pass_floor))
    };

    // Peaks on the ridge tops, warped so they aren't in lines, and not all one height.
    let warp = simplex(seed, 0)
        .octaves(3)
        .spread(0.025)
        .scaled(-50.0, 50.0);
    let peaks = simplex(seed, 4242)
        .octaves(3)
        .spread(0.045)
        .scaled(-0.6, 1.0)
        .warped(warp)
        .ease_in(0.4, 0.8, 0.1, 1.0, carved());
    let scale = simplex(seed, 245)
        .octaves(4)
        .spread(0.012)
        .ease_in(0.3, 0.9, 0.0, 1.0, ridges())
        .map(|y| 1.0 + 0.35 * y);

    let flat_valleys = hills(
        seed.wrapping_add(525),
        (base_height - 15.0).trunc(),
        (base_height + 15.0).trunc(),
    );
    let texture = simplex(seed, 5).octaves(6).spread(0.4).scaled(-30.0, 30.0);

    let base = carved()
        .add(peaks)
        .lazy_product(scale)
        .scaled_from(
            0.0,
            1.0,
            SEA_LEVEL + base_height,
            SEA_LEVEL + base_height + scale_height,
        )
        .max(flat_valleys)
        .add(texture)
        .spread(spread_factor);

    let with = with_cliffs(
        base,
        seed,
        spread_factor,
        -25.0,
        25.0,
        cliff_start - cliff_variance,
        cliff_start + cliff_variance,
    );
    move |x: f64, z: f64| {
        let height = with.get(x, z);
        if height > 260.0 {
            clamped_map(height, 260.0, 340.0, 260.0, 300.0)
        } else {
            height
        }
    }
}

// ---- shield volcanoes ----
//
// Each shield volcano biome is a height profile over one of the hotspot layers
// (`region::hotspots`, 0 away from a volcano, rising to about 1 at its heart), plus a
// warped ridge noise for a rough lava surface. The region placed the biomes from the same
// layers, so the profiles land on their islands. Java float literals are kept as the
// doubles they widen to (`jf`).

/// A Java float literal as the double it widens to.
pub(crate) fn jf(v: f32) -> f64 {
    f64::from(v)
}

/// The rough, ridged surface TFC lays over a shield volcano's profile: warped noise
/// folded into ridges, from `min` to `max` blocks.
///
/// * `seed`: The world seed.
/// * `offset`: The noise's seed offset (TFC's `seed + 44`; `seed + 1` for the active
///   volcano).
/// * `warp_offset`: The warp's seed offset (TFC's `seed + 43`; the seed itself for the
///   active volcano).
/// * `spread`: How fast the surface changes (a Java float).
/// * `min`, `max`: Its range, in blocks.
///
/// Returns the noise.
fn volcano_surface(
    seed: u64,
    offset: u64,
    warp_offset: u64,
    spread: f32,
    min: f64,
    max: f64,
) -> impl Noise2D {
    let warp = simplex(seed, warp_offset)
        .octaves(4)
        .spread(jf(0.03))
        .scaled(-100.0, 100.0);
    simplex(seed, offset)
        .octaves(4)
        .spread(jf(spread))
        .warped(warp)
        .map(|x| if x > 0.4 { x - jf(0.8) } else { -x })
        .scaled_from(jf(-0.4), jf(0.8), min, max)
}

/// Ridged noise along which an active volcano has fresh lava flows (TFC's `lavaFlow`):
/// the flows are where it's 0.45 or more.
///
/// * `seed`: The world seed.
///
/// Returns the noise.
pub fn lava_flow(seed: u64) -> impl Noise2D {
    simplex(seed, 23891).ridged().spread(0.01)
}

/// An active shield volcano's height for a hotspot value (the profile in TFC's
/// `activeShieldVolcano`): slopes up from just above sea level to a crater rim 115
/// above it at 0.75, drops 25 down the crater's wall, then down to 60 above sea level
/// in the middle.
///
/// * `y`: The hotspot value, 0 to about 1.
///
/// Returns the height.
pub fn active_shield_profile(y: f64) -> f64 {
    let (edge, caldera_edge, cliff_edge, caldera_centre) = (
        SEA_LEVEL + 1.0,
        SEA_LEVEL + 115.0,
        SEA_LEVEL + 90.0,
        SEA_LEVEL + 60.0,
    );
    if y < 0.75 {
        map(y, 0.0, 0.75, edge, caldera_edge)
    } else if y < 0.78 {
        map(y, 0.75, 0.78, caldera_edge, cliff_edge)
    } else {
        map(y, 0.78, 1.0, cliff_edge, caldera_centre)
    }
}

/// A shield volcano with a wide caldera (the profile TFC's dormant, extinct and
/// glaciated shield volcanoes share): coastal slopes to the mountain's foot at `foot`,
/// the mountainside up to the caldera's rim at `rim`, its cliff down to `cliff`, and a
/// slope down to the caldera's flat floor from `floor` on.
///
/// * `y`: The hotspot value.
/// * `heights`: The heights at sea, the foot, the rim, the cliff's foot and the floor,
///   in blocks above sea level.
/// * `foot`, `rim`, `cliff`, `floor`: The hotspot values where each stretch ends.
///
/// Returns the height.
fn caldera_profile(
    y: f64,
    [sea, base, rim_height, cliff_height, floor_height]: [f64; 5],
    [foot, rim, cliff, floor]: [f64; 4],
) -> f64 {
    let [sea, base, rim_height, cliff_height, floor_height] = [
        SEA_LEVEL + sea,
        SEA_LEVEL + base,
        SEA_LEVEL + rim_height,
        SEA_LEVEL + cliff_height,
        SEA_LEVEL + floor_height,
    ];
    if y < foot {
        map(y, 0.0, foot, sea, base)
    } else if y < rim {
        map(y, foot, rim, base, rim_height)
    } else if y < cliff {
        map(y, rim, cliff, rim_height, cliff_height)
    } else if y < floor {
        map(y, cliff, floor, cliff_height, floor_height)
    } else {
        floor_height
    }
}

/// A dormant shield volcano's height for a hotspot value (TFC's
/// `dormantShieldVolcano`): a caldera rim 70 above sea level, its floor at 15.
///
/// * `y`: The hotspot value.
///
/// Returns the height.
pub fn dormant_shield_profile(y: f64) -> f64 {
    caldera_profile(y, [9.0, 40.0, 70.0, 50.0, 15.0], [0.45, 0.7, 0.73, 0.85])
}

/// An extinct shield volcano's height for a hotspot value (TFC's
/// `extinctShieldVolcano`): lower and more worn, its caldera's floor 10 below sea level.
///
/// * `y`: The hotspot value.
///
/// Returns the height.
pub fn extinct_shield_profile(y: f64) -> f64 {
    caldera_profile(y, [6.0, 25.0, 55.0, 25.0, -10.0], [0.4, 0.6, 0.62, 0.75])
}

/// A glaciated shield volcano's rock for a hotspot value (TFC's
/// `glaciatedShieldVolcano`): taller, with a caldera rim 100 above sea level.
///
/// * `y`: The hotspot value.
///
/// Returns the height.
pub fn glaciated_shield_profile(y: f64) -> f64 {
    caldera_profile(y, [15.0, 70.0, 100.0, 60.0, 50.0], [0.45, 0.72, 0.74, 0.85])
}

/// A sunken shield volcano's height for a hotspot value (TFC's `sunkenShieldVolcano`,
/// in absolute heights): sea floor at 50, up through sea level to a rim at 95, and a
/// flooded caldera at 52. TFC's step from 95 to 94 at the rim is kept.
///
/// * `y`: The hotspot value.
///
/// Returns the height.
pub fn sunken_shield_profile(y: f64) -> f64 {
    if y < 0.25 {
        50.0
    } else if y < 0.45 {
        map(y, 0.25, 0.45, 50.0, SEA_LEVEL)
    } else if y < 0.6 {
        map(y, 0.45, 0.6, SEA_LEVEL, 95.0)
    } else if y < 0.62 {
        map(y, 0.6, 0.62, 94.0, 80.0)
    } else if y < 0.75 {
        map(y, 0.62, 0.75, 80.0, 52.0)
    } else {
        52.0
    }
}

/// An ancient shield volcano's height for a hotspot value (TFC's
/// `ancientShieldVolcano`, in absolute heights): a plateau at 90 up to a worn rim at
/// 130 and back down; TFC's step from 130 to 129 at the rim is kept.
///
/// * `y`: The hotspot value.
///
/// Returns the height.
pub fn ancient_shield_profile(y: f64) -> f64 {
    if y < 0.15 {
        90.0
    } else if y < 0.6 {
        map(y, 0.15, 0.6, 90.0, 130.0)
    } else if y < 0.63 {
        map(y, 0.6, 0.63, 129.0, 108.0)
    } else if y < 0.7 {
        map(y, 0.63, 0.7, 108.0, 90.0)
    } else {
        90.0
    }
}

/// An ice sheet's surface over a shield volcano (TFC's `shieldVolcanoIceSheetSurface`,
/// without the joints of [`glacial_surface_texture`], as there): the plain ice sheet's
/// height, raised by up to 51 towards the volcano's heart.
///
/// * `seed`: The world seed.
/// * `hotspot`: The hotspots.
///
/// Returns the noise.
pub fn shield_volcano_ice_sheet_surface(seed: u64, hotspot: impl Noise2D) -> impl Noise2D {
    hotspot
        .map(|y| {
            if y < 0.9 {
                map(y, 0.0, 0.9, 0.0, 51.0)
            } else {
                51.0
            }
        })
        .add(hills(seed, 23.0, 38.0))
}

/// The glaciers on a glaciated shield volcano (TFC's `shieldVolcanoGlacierSurface`,
/// without the joints of [`glacial_surface_texture`], as there): nothing (60 below sea level) on the lower slopes, then
/// ice rising to 98 above sea level in the caldera.
///
/// * `seed`: The world seed.
/// * `hotspot`: The hotspots.
///
/// Returns the noise.
pub fn shield_volcano_glacier_surface(seed: u64, hotspot: impl Noise2D) -> impl Noise2D {
    let base = simplex(seed, 0)
        .octaves(3)
        .spread(jf(0.05))
        .scaled(-5.0, 5.0);
    let (low, edge, rim, centre) = (
        SEA_LEVEL - 60.0,
        SEA_LEVEL + 75.0,
        SEA_LEVEL + 92.0,
        SEA_LEVEL + 98.0,
    );
    hotspot
        .map(move |y| {
            if y < 0.40 {
                low
            } else if y < 0.58 {
                map(y, 0.40, 0.58, low, edge)
            } else if y < 0.72 {
                map(y, 0.58, 0.72, edge, rim)
            } else if y < 0.9 {
                map(y, 0.72, 0.9, rim, centre)
            } else {
                centre
            }
        })
        .add(base)
}

// ---- ice ----

/// A triangle wave (TFC's `Helpers.triangle`): `midpoint` at 0, rising to
/// `midpoint + amplitude` a quarter of a period later.
///
/// * `amplitude`: How far it goes either side of the midpoint.
/// * `midpoint`: Its middle.
/// * `frequency`: Waves per unit.
/// * `value`: Where along it.
///
/// Returns the wave's height there.
fn triangle(amplitude: f64, midpoint: f64, frequency: f64, value: f64) -> f64 {
    let wave = frequency * value;
    midpoint + amplitude * ((4.0 * wave + 1.0 - 4.0 * (wave + 0.75).floor()).abs() - 1.0)
}

/// The joints in an ice sheet or glacier (TFC's `glacialSurfaceTexture`): two sets of
/// crevasses at right angles, up to 7 deep every 29 blocks along x and up to 10 deep every
/// 40 along z, their lines bent by a little noise. It's added to the ice's height, and is 0
/// between the cracks.
///
/// Each set is a triangle wave cut off at 0, so only its lowest points show. Where they
/// cross, the deeper one wins.
///
/// TFC leaves it out of the heights its surface builders compare with, and so does
/// [`crate::volcanic_surface`].
///
/// * `seed`: The world seed.
///
/// Returns the noise, from -10 to 0.
pub fn glacial_surface_texture(seed: u64) -> impl Noise2D {
    let warp = simplex(seed, 413).spread(0.02).scaled(-12.0, 12.0);
    move |x: f64, z: f64| {
        let across_x = triangle(25.0, 18.0, 0.035, x + warp.get(x, z)).min(0.0);
        // TFC swaps x and z in this warp on purpose, so the two sets bend differently.
        let across_z = triangle(40.0, 30.0, 0.025, z + warp.get(z, x)).min(0.0);
        across_x.min(across_z)
    }
}

// ---- dry cliffs ----

/// Where the valleys of a canyon biome are, and the plateau between them (TFC's
/// `canyonBaseNoise`): from `SEA_LEVEL + min` along the lines where a noise is 0 to
/// `SEA_LEVEL + max` away from them. Every biome made of it has its valleys on the same lines,
/// so a canyon runs on from one to the next.
///
/// * `seed`: The world seed.
/// * `min`, `max`: The heights over the sea.
/// * `valley`: How wide the valley floors are, as how far the noise gets from 0 on them.
///
/// Returns the noise.
fn canyon_base(seed: u64, min: f64, max: f64, valley: f64) -> impl Noise2D {
    simplex(seed, 1)
        .octaves(4)
        .spread(jf(0.03))
        .abs()
        .map(move |n| {
            let (low, high) = (SEA_LEVEL + min, SEA_LEVEL + max);
            clamped_map(n, valley, valley + 0.28, low, high)
        })
}

/// Cuts up to three tiers of cliffs into a slope (TFC's `stairStepCliffs`).
///
/// Ground over a tier's height is lifted by that tier's, so there's a step, or rather a short
/// steep slope, as the lift grows from nothing over the first few blocks. A tier's height is
/// cut off at 0 and at the most, so in many places a tier is missing or whole. The second and
/// third start twice the first's height over the one before: where the first is missing all
/// three start together, and make one tall cliff.
struct StairSteps {
    /// Where the lowest cliff starts.
    start: OpenSimplex2D,
    /// How high each is, before it's cut to 0 and `most`.
    tiers: [OpenSimplex2D; 3],
    /// How steep they are, before the first tier's height has its say.
    slope: OpenSimplex2D,
    /// The most a tier lifts the ground, in blocks.
    most: f64,
}

impl StairSteps {
    /// A world's cliffs.
    ///
    /// * `seed`: The world seed.
    /// * `low`, `high`: How far over the sea the lowest starts.
    /// * `most`: The most a tier lifts the ground.
    fn new(seed: u64, low: f64, high: f64, most: f64) -> Self {
        Self {
            start: simplex(seed, 3)
                .octaves(2)
                .spread(jf(0.008))
                .scaled(SEA_LEVEL + low, SEA_LEVEL + high),
            tiers: [7, 19, 25].map(|offset| {
                simplex(seed, offset)
                    .spread(jf(0.003))
                    .scaled(-most, 2.0 * most)
            }),
            slope: simplex(seed, 33).spread(0.008).scaled(-2.0, 2.0),
            most,
        }
    }

    /// The ground with its cliffs.
    ///
    /// * `height`: The ground without them.
    /// * `x`, `z`: The column.
    fn lift(&self, mut height: f64, x: f64, z: f64) -> f64 {
        let lifts = self
            .tiers
            .each_ref()
            .map(|tier| tier.get(x, z).clamp(0.0, self.most));
        let slope = map(lifts[0], 0.0, 7.0, 3.0, 6.0) + self.slope.get(x, z);
        let mut start = self.start.get(x, z);
        for lift in lifts {
            // TFC's `slopedCliffMap`.
            let over = height - start;
            if over > lift {
                height += lift;
            } else if over > 0.0 {
                height += (over * slope).min(lift);
            }
            start += 2.0 * lifts[0];
        }
        height
    }
}

/// Canyons with stepped sides, mesas or buttes (TFC's `stairCanyons`, `mesas` and `buttes`):
/// one shape, with wider valleys leaving less and less between them.
///
/// * `seed`: The world seed.
/// * `valley`: How wide the valleys are: 0.05 for canyons, 0.12 for mesas, 0.18 for buttes.
///
/// Returns the noise.
pub fn stepped_canyons(seed: u64, valley: f64) -> impl Noise2D {
    let base = canyon_base(seed, 4.0, 22.0, valley);
    let steps = StairSteps::new(seed, 5.0, 12.0, 7.0);
    let rough = simplex(seed, 0).octaves(3).spread(0.08).scaled(-5.0, 5.0);
    move |x: f64, z: f64| steps.lift(base.get(x, z), x, z) + rough.get(x, z)
}

/// Hoodoos, spires of rock (TFC's `hoodoos`): canyons as above, with a finer noise cutting the
/// ground between narrow valleys and wide ones into pillars.
///
/// * `seed`: The world seed.
///
/// Returns the noise.
pub fn hoodoos(seed: u64) -> impl Noise2D {
    let most = canyon_base(seed, 4.0, 22.0, 0.03);
    let least = canyon_base(seed, 4.0, 22.0, 0.20);
    let pillars = simplex(seed, 1)
        .octaves(3)
        .spread(jf(0.12))
        .abs()
        .map(|n| clamped_map(n, 0.20, 0.60, SEA_LEVEL + 4.0, SEA_LEVEL + 22.0));
    let steps = StairSteps::new(seed, 5.0, 8.0, 7.0);
    let rough = simplex(seed, 0).octaves(3).spread(0.08).scaled(-3.0, 3.0);
    let base = most.min(pillars).max(least);
    move |x: f64, z: f64| steps.lift(base.get(x, z), x, z) + rough.get(x, z)
}

/// Bowl dolines, shallow round sinkholes, sunk into some ground (TFC's `bowlDolines`).
///
/// * `seed`: The world seed.
/// * `ground`: The ground.
/// * `scale`: How deep they can be in blocks; they're wider the deeper they are.
///
/// Returns the noise.
pub fn bowl_dolines(seed: u64, ground: impl Noise2D, scale: f64) -> impl Noise2D {
    let bowls = simplex(seed, 0)
        .octaves(3)
        .spread(0.72 / scale)
        .map(move |n| {
            let bowl = 0.5 - 0.5 * (std::f64::consts::PI * n).cos();
            -scale * (bowl.max(0.1) - 0.1)
        });
    ground.add(bowls)
}

/// Ground that's flat but for where a noise gets far from 0, either way: hills stand there, with
/// plains winding between them along the noise's zeroes. The shape under all the tower karst.
///
/// * `noise`: The noise, from 0 up.
/// * `edge`: How far from 0 it must be for a hill to start.
/// * `base`: The plains' height over the sea, in blocks.
/// * `scale`: How high over the plains the highest hills could be.
///
/// Returns the noise.
fn karst_hills(noise: impl Noise2D, edge: f64, base: f64, scale: f64) -> impl Noise2D {
    noise
        .scaled_from(edge, 1.0, 0.0, scale)
        .map(move |y| y.max(0.0) + base + SEA_LEVEL)
}

/// Cone karst (TFC's `fengcongPlains`): steep cones standing in a plain.
///
/// * `seed`: The world seed.
/// * `base`: The plain's height over the sea, in blocks.
/// * `scale`: How high over it the highest cones could be.
///
/// Returns the noise.
pub fn fengcong_plains(seed: u64, base: f64, scale: f64) -> impl Noise2D {
    let cones = simplex(seed, 0).spread(0.06).octaves(4).abs();
    karst_hills(cones, 0.25, base, scale)
}

/// Tower karst (TFC's `fenglinPlains`, after Guilin's hills): the cones of [`fengcong_plains`]
/// with two tiers of cliffs up their sides, so they're towers.
///
/// * `seed`: The world seed.
/// * `base`: The plain's height over the sea, in blocks.
/// * `scale`: How high over it the highest towers could be.
///
/// Returns the noise.
pub fn fenglin_plains(seed: u64, base: f64, scale: f64) -> impl Noise2D {
    let noise = |spread: f64| simplex(seed, 0).spread(spread).octaves(3);
    let plain = base + SEA_LEVEL;
    let lower = noise(0.04).scaled(plain, plain + 0.2 * scale);
    let upper = noise(0.04).scaled(plain + 0.15 * scale, plain + 0.3 * scale);
    // Both cliffs are the same height in a column: one noise, sampled once for each.
    let cliff = || noise(0.08).scaled(0.0, 0.1 * scale);
    fengcong_plains(seed, base, 0.9 * scale)
        .cliff_map(upper, cliff())
        .cliff_map(lower, cliff())
}

/// Cockpit karst (TFC's `mogotes`, after Cuba's): broad round hills crowded together, with
/// narrow valleys between them.
///
/// * `seed`: The world seed.
/// * `base`: The valleys' height over the sea, in blocks.
/// * `scale`: How high over them the highest hills could be.
///
/// Returns the noise.
pub fn mogotes(seed: u64, base: f64, scale: f64) -> impl Noise2D {
    let hills = simplex(seed, 0).spread(0.03).octaves(4).abs();
    karst_hills(hills, 0.09, base, scale)
}

/// The plateau the extreme dolines are in (TFC's `mogotePlateau`, after the tower karst):
/// ridges and hollows up to 30 blocks from top to bottom, starting 21 over the sea.
///
/// * `seed`: The world seed.
///
/// Returns the noise.
pub fn mogote_plateau(seed: u64) -> impl Noise2D {
    simplex(seed, 0)
        .spread(0.04)
        .octaves(3)
        .abs()
        .scaled_from(0.05, 1.0, 0.0, 30.0)
        .add_constant(21.0 + SEA_LEVEL)
}

/// Giant sinkholes with two tiers of cliffs (TFC's `tiankeng`, after the Xiaozhai Tiankeng in
/// China): a wide hole 22 deep with a narrower one 24 deep in its floor.
///
/// * `seed`: The world seed.
/// * `ground`: The ground they're in.
///
/// Returns the noise.
pub fn tiankeng(seed: u64, ground: impl Noise2D) -> impl Noise2D {
    let cliff_size = simplex(seed, 78_535_267).spread(0.04).scaled(0.0, 0.04);
    let cliff_start = simplex(seed, 390_798).spread(0.04).scaled(0.0, 0.7);
    let holes = simplex(seed, 0).octaves(2).spread(0.02);
    move |x: f64, z: f64| {
        let start = cliff_start.get(x, z);
        let size = cliff_size.get(x, z);
        let n = holes.get(x, z).abs();
        // How far down a hole starting at `edge` is, 0 to 1, with a cliff at some height.
        let hole = |edge: f64| {
            let n = n - edge;
            let down = if n > 0.0 {
                (n / (1.0 - edge)).sqrt()
            } else {
                0.0
            };
            if down > start {
                down * (1.0 - size) + size
            } else {
                down
            }
        };
        ground.get(x, z) - 22.0 * hole(0.3) - 24.0 * hole(0.65)
    }
}

// ---- bare karst ----

/// The lowest the burren and shilin go: just over the sea, so no fissure holds water.
const KARST_FLOOR: f64 = SEA_LEVEL + 2.0;

/// How far a column is from the burren's fissures, 0 in the middle of one (TFC's
/// `burrenCrevices`). The surface goes by it too ([`crate::karst_surface`]).
///
/// * `seed`: The world seed.
///
/// Returns the noise.
pub fn burren_crevices(seed: u64) -> impl Noise2D {
    simplex(seed, 398_767_567).octaves(2).spread(jf(0.08)).abs()
}

/// Limestone pavement (TFC's `burren`, after the Burren in Ireland): some ground, cut by a net
/// of narrow fissures a block or so deep.
///
/// * `seed`: The world seed.
/// * `ground`: The ground.
/// * `depth`: How deep the fissures are, in blocks.
///
/// Returns the noise.
pub fn burren(seed: u64, ground: impl Noise2D, depth: f64) -> impl Noise2D {
    let crevices = burren_crevices(seed);
    move |x: f64, z: f64| {
        let cut = match crevices.get(x, z) {
            n if n < 0.15 => -depth,
            // Up in one step to a quarter of the depth, then a ramp out.
            n if n < 0.4 => (n - 0.4) * depth,
            _ => 0.0,
        };
        (cut + ground.get(x, z)).max(KARST_FLOOR)
    }
}

/// Where the shilin's walls of rock are (TFC's `shilinRidges`): 1 along their tops, from 1
/// down to a third on their sides, 0 off them. Wandering paths are cut through them, so they
/// can be walked between. The surface goes by it too ([`crate::karst_surface`]).
///
/// * `seed`: The world seed.
///
/// Returns the noise.
pub fn shilin_ridges(seed: u64) -> impl Noise2D {
    /// Half the width of a wall at its top and its foot, as how far the noise gets from 0.
    const TOP: f64 = 0.1;
    const FOOT: f64 = 0.2;
    /// The same of a path, at its bottom and its edges.
    const PATH: f64 = TOP * 0.65;
    const PATH_EDGE: f64 = FOOT * 1.2;

    let walls = simplex(seed, 398_767_567)
        .octaves(2)
        .spread(jf(0.06))
        .abs()
        .map(|n| match n {
            n if n < TOP => 1.0,
            n if n < FOOT => 1.0 + 0.67 * (n - TOP) / (TOP - FOOT),
            _ => 0.0,
        });
    let paths = simplex(seed, 45_764_379)
        .octaves(2)
        .spread(jf(0.03))
        .map(|n| clamped_map(n.abs(), PATH, PATH_EDGE, 0.0, 1.0));
    walls.lazy_product(paths)
}

/// A stone forest (TFC's `shilin`, after the one in China): walls of rock standing out of some
/// ground.
///
/// Off the walls the ground is never lower than half their height. That's TFC's doing: it
/// scales a noise from 0 to 1 as if it went from -1 (kept). So on low ground the walls stand
/// on a level floor.
///
/// * `seed`: The world seed.
/// * `ground`: The ground.
/// * `height`: How high the highest walls are over the sea, in blocks.
///
/// Returns the noise.
pub fn shilin(seed: u64, ground: impl Noise2D, height: f64) -> impl Noise2D {
    let bumps = simplex(seed, 83_436_545_633).spread(0.16).scaled(0.6, 1.0);
    shilin_ridges(seed)
        .lazy_product(bumps)
        .scaled(SEA_LEVEL, SEA_LEVEL + height)
        .max(ground)
        .map(|y| y.max(KARST_FLOOR))
}

// ---- glacial mountains ----

/// How much higher the glacial mountains inland stand than the ones by the sea, rock and ice
/// alike, in blocks (TFC's `addConstant(39)`).
pub const INLAND_CIRQUES: f64 = 39.0;

/// Mountains carved by glaciers, and the glaciers (TFC's `glacialCirques` and
/// `glacialCirquesIceSurfaceHeight`), at the height they have by the sea.
///
/// Three shapes over one another:
///
/// - **Valleys**, long and U-shaped: where one slow noise is near 0, which is a set of winding
///   lines that join up. How far that noise is from 0 stands for the distance from a valley
///   everywhere here ([`GlacialCirques::valley_distance`]).
/// - **Cells** about 100 blocks across. Near a valley each is a **cirque**, the bowl a glacier's
///   head wears into a mountainside, its rims the cells' edges; far from one, a **horn**, the
///   peak left between several.
/// - **Cliffs**: ground over two heights is lifted by some blocks, a step in the slope.
///
/// The ice lies from some way up the valleys' sides, sloping up away from them.
pub struct GlacialCirques {
    /// The noise whose zeroes are the valleys.
    valleys: OpenSimplex2D,
    /// Roughens the valleys' sides.
    valley_texture: OpenSimplex2D,
    /// The cirques and horns.
    cells: Cellular,
    /// Bends their slopes.
    warp: OpenSimplex2D,
    /// How sharp the horns are.
    peaks: OpenSimplex2D,
    /// How high the cliffs in the valleys are, before it's cut to 0 to 10.
    valley_cliffs: OpenSimplex2D,
    /// How high the cliffs over the ice are, before the valleys' shape is added.
    high_cliffs: OpenSimplex2D,
    /// The ice sheet's surface in biomes by the sea, which the cliffs and glaciers go by.
    sheet: Box<dyn Noise2D>,
}

impl GlacialCirques {
    /// A world's glacial mountains.
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            valleys: simplex(seed, 0).spread(0.0025),
            valley_texture: simplex(seed, 5287)
                .octaves(4)
                .spread(0.06)
                .scaled(-0.2, 0.2),
            cells: Cellular::with(seed, DEFAULT_JITTER, 2).spread_f64(0.010),
            warp: simplex(seed, 0).spread(0.02),
            peaks: simplex(seed, 0).octaves(3).spread(0.08).scaled(0.6, 1.6),
            valley_cliffs: simplex(seed, 785_267).spread(0.01).scaled(-12.0, 15.0),
            high_cliffs: simplex(seed, 78_267).spread(0.015),
            sheet: hills(seed, 18.0, 26.0).boxed(),
        }
    }

    /// How far from a valley a column is, from 0 in its middle to 1 at most (TFC's
    /// `connectedValleyNoise`).
    fn valley_distance(&self, x: f64, z: f64) -> f64 {
        self.valleys.get(x, z).abs()
    }

    /// The valleys' U shape: 0 in the middle to about 1 (TFC's `glacialValleyShapeNoise`).
    /// Its sides are a parabola up to a gentler slope, which is higher on one side of a valley
    /// than the other, as the noise under it is signed.
    fn valley_shape(&self, x: f64, z: f64) -> f64 {
        let n = self.valleys.get(x, z);
        (6.0 * n * n).min(0.75 + 0.25 * n) + self.valley_texture.get(x, z)
    }

    /// How high the cliffs over the ice are, 0 to 7 blocks (TFC's
    /// `glacialCirquesCliffsScale`).
    fn high_cliff_height(&self, x: f64, z: f64) -> f64 {
        let n = self.high_cliffs.get(x, z) + self.valley_shape(x, z);
        (-1.0 + 9.0 * n).clamp(0.0, 7.0)
    }

    /// The shape of the cirque or horn a column is on: about 0.5 at a cirque's bottom, 1 at
    /// its rims, and up to 2 or so on a horn.
    ///
    /// Which of the two it is goes by the cell's middle, so a mountain is all one or the other.
    fn cell_shape(&self, x: f64, z: f64) -> f64 {
        let cell = self.cells.cell(x, z);
        // 0 on the edge between two cells.
        let inward = if cell.f1 > 0.0 {
            cell.f2 - cell.f1
        } else {
            1.0
        };
        let near = self.valley_distance(x, z);
        let warp = map(self.warp.get(x, z) + near, -1.0, 2.0, -0.25, 0.2);
        let near_middle = self.valley_distance(cell.x, cell.z);
        if near_middle > 0.60 {
            let y = inward + warp;
            let rough = self.peaks.get(x, z);
            let scale = (1.0 + 2.0 * y * (rough - 1.0)).min(rough);
            1.0 + scale * y
        } else {
            let y = 1.0 - (inward - warp);
            // The side towards the valley is open: lower than the rest of the rim.
            let open = (near - near_middle).min(0.0);
            0.5 * (1.0 + y * y) + clamped_map(inward, 0.0, 0.1, 0.0, open)
        }
    }

    /// The rock's height (TFC's `glacialCirques`).
    ///
    /// * `x`, `z`: The column, in blocks.
    pub fn rock(&self, x: f64, z: f64) -> f64 {
        let sheet = self.sheet.get(x, z);
        let mut height = (12.0 + 52.0 * self.cell_shape(x, z)) * self.valley_shape(x, z);
        height += SEA_LEVEL - 15.0;
        if height > sheet - 8.0 {
            height += self.valley_cliffs.get(x, z).clamp(0.0, 10.0);
        }
        // TFC's `glacialCirquesCliffsStartHeight`: 3 over the ice's surface, but rising
        // towards the valleys where the ice ends, so no cliff bars a cirque's mouth.
        let near = self.valley_distance(x, z);
        let start = if near < 0.43 {
            map(near, 0.0, 0.43, 32.0, 0.0)
        } else {
            map(near, 0.43, 1.0, 0.0, 32.0)
        };
        if height > start + sheet {
            height += self.high_cliff_height(x, z);
        }
        height
    }

    /// The glaciers' surface (TFC's `glacialCirquesIceSurfaceHeight`): far underground in the
    /// valleys, where there are none.
    ///
    /// * `x`, `z`: The column, in blocks.
    pub fn ice(&self, x: f64, z: f64) -> f64 {
        let near = self.valley_distance(x, z);
        let rise = if near < 0.38 {
            -100.0
        } else if near < 0.43 {
            map(near, 0.38, 0.43, -50.0, 0.0)
        } else {
            map(near, 0.43, 1.0, 0.0, 32.0)
        };
        rise + self.sheet.get(x, z) - 3.0 + self.high_cliff_height(x, z)
    }
}

/// Glacial mountains' rock ([`GlacialCirques::rock`]) as a height function.
///
/// * `seed`: The world seed.
///
/// Returns the noise.
pub fn glacial_cirques(seed: u64) -> impl Noise2D {
    let cirques = GlacialCirques::new(seed);
    move |x: f64, z: f64| cirques.rock(x, z)
}

/// Their glaciers' surface ([`GlacialCirques::ice`]) as a height function.
///
/// * `seed`: The world seed.
///
/// Returns the noise.
pub fn glacial_cirques_ice(seed: u64) -> impl Noise2D {
    let cirques = GlacialCirques::new(seed);
    move |x: f64, z: f64| cirques.ice(x, z)
}

/// Glacial mountains with glaciers on them, whichever is higher at each column.
///
/// * `seed`: The world seed.
///
/// Returns the noise.
fn glaciated_mountains(seed: u64) -> impl Noise2D {
    let cirques = GlacialCirques::new(seed);
    move |x: f64, z: f64| cirques.rock(x, z).max(cirques.ice(x, z))
}

// ---- rift valleys ----

/// Where a column is beside the edge between two plates: what rift valleys and ocean ridges
/// are shaped by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlateEdge {
    /// The nearest point of the edge, x and z in blocks. (The edge as a straight line that
    /// never ends, so near a corner of three plates it can be past the corner.)
    pub nearest: (f64, f64),
    /// How far away that is, in blocks.
    pub distance: f64,
    /// Whether the other plate is further along x. It's the opposite on the other side, which
    /// is how the two sides bend the valley the same way and not apart.
    pub neighbour_is_east: bool,
    /// The plate's own random number, from -1 to 1.
    pub plate: f64,
}

impl PlateEdge {
    /// The edge between a plate and its neighbour, beside a column. The edge of two
    /// Voronoi cells is the line half way between their centres and square to the line
    /// joining them, so this drops a perpendicular from the column onto it.
    ///
    /// * `column`: The column, x and z in blocks.
    /// * `centre`: The middle of the plate it's on, in blocks.
    /// * `neighbour`: The middle of the next nearest plate.
    /// * `plate`: The plate's own random number, from -1 to 1.
    pub fn new(column: (f64, f64), centre: (f64, f64), neighbour: (f64, f64), plate: f64) -> Self {
        let middle = (
            0.5 * (centre.0 + neighbour.0),
            0.5 * (centre.1 + neighbour.1),
        );
        // Along the edge: the line between the centres, turned a quarter.
        let along = (middle.1 - centre.1, centre.0 - middle.0);
        let offset = (column.0 - middle.0, column.1 - middle.1);
        let t = (offset.0 * along.0 + offset.1 * along.1) / (along.0 * along.0 + along.1 * along.1);
        let nearest = (middle.0 + t * along.0, middle.1 + t * along.1);
        let (dx, dz) = (column.0 - nearest.0, column.1 - nearest.1);
        Self {
            nearest,
            distance: (dx * dx + dz * dz).sqrt(),
            neighbour_is_east: neighbour.0 > centre.0,
            plate,
        }
    }

    /// The edge of the region's plates beside a column.
    ///
    /// * `plates`: The plates, from [`region_plates`].
    /// * `x`, `z`: The column, in blocks.
    fn beside(plates: &Cellular2D, x: f64, z: f64) -> Self {
        let cell = plates.cell(x, z);
        Self::new((x, z), cell.centre, cell.neighbour_centre, cell.value())
    }
}

/// The plates whose edges rift valleys and ocean ridges run along (TFC's
/// `continentCellNoise`), in blocks.
///
/// Departure: these are the region generator's own plates, which aren't TFC's bit for bit,
/// since it's along their edges that it puts those biomes.
///
/// * `seed`: The world seed, as the region generator takes it.
pub fn region_plates(seed: u32) -> Cellular2D {
    Cellular2D::new(seed).with_cell_size(f64::from(
        units::CELL_WIDTH_IN_GRID * units::GRID_WIDTH_IN_BLOCKS,
    ))
}

/// The shape of rift valleys, given the plates' edges: all of TFC's `riftValley` but the
/// cells.
pub struct RiftShape {
    /// The valley floor's height, and the land's beyond it.
    floor: f64,
    edge: f64,
    /// Whether the floor is a lake's bed.
    is_lake: bool,
    roughness: OpenSimplex2D,
    /// How much narrower than usual the valley is (by its place along the edge).
    width: OpenSimplex2D,
    /// Bends the whole valley from side to side (by its place along the edge).
    wiggle: OpenSimplex2D,
    /// Bends its contours.
    texture: OpenSimplex2D,
    /// Where the floor has a range of hills along it, and how high.
    range: OpenSimplex2D,
    /// The valleys cut into its sides.
    side_valleys: Box<dyn Noise2D>,
}

impl RiftShape {
    /// The rift valleys of a world.
    ///
    /// * `seed`: The world seed.
    /// * `floor`: The valley floor's height above the sea.
    /// * `edge`: The height above the sea of the land beyond its sides.
    /// * `is_lake`: Whether the floor is a lake's bed.
    pub fn new(seed: u64, floor: f64, edge: f64, is_lake: bool) -> Self {
        let (floor, edge) = (SEA_LEVEL + floor, SEA_LEVEL + edge);
        let noise = |offset, octaves, spread| simplex(seed, offset).octaves(octaves).spread(spread);
        Self {
            floor,
            edge,
            is_lake,
            roughness: noise(0, 3, jf(0.04)).scaled(-8.0, 8.0),
            width: noise(8424, 2, jf(0.005)).scaled(1.0, 1.4),
            wiggle: noise(94312, 3, jf(0.006)).scaled(-130.0, 130.0),
            texture: noise(2456, 2, jf(0.05)).scaled(-10.0, 10.0),
            range: noise(48993, 2, 0.006).scaled(-2.0, 3.0),
            side_valleys: simplex(seed, 3245)
                .octaves(2)
                .ridged()
                .scaled(edge + 60.0, edge + 3.0)
                .spread(0.01)
                .boxed(),
        }
    }

    /// The height at a column.
    ///
    /// Going out from the rift's middle line, in blocks of the bent distance:
    ///
    /// - to 80, the floor: a lake's bed sloping down 15 to the middle, or flat, with a range
    ///   of hills up to 20 high 48 out, where the `range` noise has them;
    /// - to 192, the side: on three plates in five (by the plate's own number, so a valley's
    ///   two sides can differ) a fault block, a ridge that rises at 128, dips to 160 and then
    ///   climbs to the rim; on the others one slope from 128;
    /// - the rim, 32 above the land, falling away to it by 280.
    ///
    /// Valleys are cut into the side and the rim. Then the whole thing is roughened.
    ///
    /// TFC's quirk kept: the hills' noise scales their height above the bottom of the world,
    /// not above the floor, so they only show where it's close to 1.
    ///
    /// * `at`: The plates' edge beside the column.
    /// * `x`, `z`: The column, in blocks.
    ///
    /// Returns the height.
    pub fn height(&self, at: &PlateEdge, x: f64, z: f64) -> f64 {
        let (floor, edge) = (self.floor, self.edge);
        let (along_x, along_z) = at.nearest;
        let wiggle = self.wiggle.get(along_x, along_z);
        let wiggle = if at.neighbour_is_east {
            -wiggle
        } else {
            wiggle
        };
        let out =
            (at.distance * self.width.get(along_x, along_z) + wiggle + self.texture.get(x, z))
                .abs();
        let slope = |from, to, low, high| clamped_map(out, from, to, low, high);
        let profile = if out < 80.0 {
            if self.is_lake {
                slope(0.0, 80.0, floor - 15.0, floor)
            } else {
                let scale = self.range.get(x, z).clamp(0.0, 1.0);
                let hills = if out < 48.0 {
                    slope(28.0, 48.0, floor, floor + 20.0)
                } else {
                    slope(48.0, 80.0, floor + 20.0, floor)
                };
                floor.max(hills * scale)
            }
        } else {
            let side = if out >= 192.0 {
                slope(192.0, 280.0, edge + 32.0, edge).max(edge)
            } else if hash_double(at.plate, 6353) >= 0.6 {
                slope(128.0, 192.0, floor, edge + 32.0)
            } else if out < 128.0 {
                slope(96.0, 128.0, floor, edge + 2.0)
            } else if out < 160.0 {
                slope(128.0, 160.0, edge + 2.0, edge - 2.0)
            } else {
                slope(160.0, 192.0, edge - 2.0, edge + 32.0)
            };
            side.min(self.side_valleys.get(x, z))
        };
        self.roughness.get(x, z) + profile
    }
}

/// Rift valleys: where two plates pull apart, a long flat-bottomed valley between raised
/// rims (TFC's `riftValley`; see [`RiftShape::height`]).
///
/// * `seed`: The world seed.
/// * `floor`: The valley floor's height above the sea.
/// * `edge`: The height above the sea of the land beyond its sides.
/// * `is_lake`: Whether the floor is a lake's bed.
///
/// Returns the noise.
pub fn rift_valley(seed: u64, floor: f64, edge: f64, is_lake: bool) -> impl Noise2D {
    let plates = region_plates(seed as u32);
    let shape = RiftShape::new(seed, floor, edge, is_lake);
    move |x: f64, z: f64| shape.height(&PlateEdge::beside(&plates, x, z), x, z)
}

// ---- shield volcanoes ----

/// Active shield volcanoes, with minimal erosion, recent lava flows standing a block
/// proud, and small craters (TFC's `activeShieldVolcano`).
///
/// * `seed`: The world seed.
/// * `hotspot`: The active hotspots.
///
/// Returns the noise.
pub fn active_shield_volcano(seed: u64, hotspot: impl Noise2D) -> impl Noise2D {
    let flows = lava_flow(seed).map(|y| if y < 0.45 { 0.0 } else { 1.0 });
    hotspot
        .map(active_shield_profile)
        .add(flows)
        .add(volcano_surface(seed, 1, 0, 0.06, -8.0, 8.0))
}

/// Dormant shield volcanoes: some erosion, no fresh lava, large calderas with open sides
/// (TFC's `dormantShieldVolcano`).
///
/// * `seed`: The world seed.
/// * `hotspot`: The dormant hotspots.
///
/// Returns the noise.
pub fn dormant_shield_volcano(seed: u64, hotspot: impl Noise2D) -> impl Noise2D {
    hotspot
        .map(dormant_shield_profile)
        .add(volcano_surface(seed, 44, 43, 0.06, -12.0, 12.0))
}

/// Extinct shield volcanoes: more worn, calderas below sea level (TFC's
/// `extinctShieldVolcano`).
///
/// * `seed`: The world seed.
/// * `hotspot`: The extinct hotspots.
///
/// Returns the noise.
pub fn extinct_shield_volcano(seed: u64, hotspot: impl Noise2D) -> impl Noise2D {
    hotspot
        .map(extinct_shield_profile)
        .add(volcano_surface(seed, 44, 43, 0.06, -9.0, 9.0))
}

/// Glaciated shield volcanoes' rock: large calderas and a very rough surface for the
/// glaciers to fill (TFC's `glaciatedShieldVolcano`).
///
/// * `seed`: The world seed.
/// * `hotspot`: The hotspots (TFC gives it all four layers at once).
///
/// Returns the noise.
pub fn glaciated_shield_volcano(seed: u64, hotspot: impl Noise2D) -> impl Noise2D {
    hotspot
        .map(glaciated_shield_profile)
        .add(volcano_surface(seed, 44, 43, 0.02, -48.0, 32.0))
}

/// Sunken shield volcanoes: a ring of island round a caldera the sea has flooded,
/// some bigger than others (TFC's `sunkenShieldVolcano`).
///
/// * `seed`: The world seed.
/// * `hotspot`: The ancient hotspots.
///
/// Returns the noise.
pub fn sunken_shield_volcano(seed: u64, hotspot: impl Noise2D) -> impl Noise2D {
    let scale = simplex(seed, 789913)
        .octaves(2)
        .spread(jf(0.008))
        .scaled(0.45, 1.0);
    hotspot
        .map(sunken_shield_profile)
        .lazy_product(scale)
        .add(volcano_surface(seed, 44, 43, 0.06, -6.0, 6.0))
}

/// Ancient shield volcanoes: heavily worn plateaus with valleys cut into them (TFC's
/// `ancientShieldVolcano`).
///
/// * `seed`: The world seed.
/// * `min_elevation`, `max_elevation`: The valleys' range (TFC's biome gives 90 and
///   130): ridged noise from `max_elevation * 2.2` down to `min_elevation`, below which
///   nothing is cut.
/// * `hotspot`: The ancient hotspots.
///
/// Returns the noise.
pub fn ancient_shield_volcano(
    seed: u64,
    min_elevation: f64,
    max_elevation: f64,
    hotspot: impl Noise2D,
) -> impl Noise2D {
    let valleys = simplex(seed, 90183)
        .spread(0.01)
        .ridged()
        .octaves(3)
        .scaled(max_elevation * 2.2, min_elevation);
    let scale = simplex(seed, 789913)
        .octaves(2)
        .spread(jf(0.008))
        .scaled(0.6, 1.0);
    hotspot
        .map(ancient_shield_profile)
        .lazy_product(scale)
        .min(valleys)
        .add(volcano_surface(seed, 44, 43, 0.06, -20.0, 0.0))
}

// ---- which biome gets which ----

/// The height function TFC gives a biome, with TFC's parameters.
///
/// * `biome`: The biome.
/// * `seed`: The world seed.
///
/// Returns its height function.
pub fn height_noise(biome: Biome, seed: u64) -> Box<dyn Noise2D> {
    use Biome::*;
    // The region's hotspot noise takes the seed as the u32 every world seed is.
    let hot = seed as u32;
    match biome {
        // Oceans
        Ocean | OceanicVolcanicArc | OceanAtolls => ocean(seed, -26.0, -12.0).boxed(),
        OceanReef => ocean(seed, -16.0, -8.0).boxed(),
        DeepOcean | DeepOceanAtolls => ocean(seed, -46.0, -30.0).boxed(),
        DeepOceanTrench => ocean_trench(seed, -60.0, -46.0).boxed(),
        OceanRidge => {
            let ridges = OceanRidges::new(seed);
            Box::new(move |x: f64, z: f64| ridges.height(x, z))
        }

        // Plate boundaries
        RiftValley => rift_valley(seed, 2.0, 25.0, false).boxed(),
        RiftLake => rift_valley(seed, -10.0, 25.0, true).boxed(),
        CollisionalMountains => ridge_mountains(seed, 18.0, 130.0, 0.3, 170.0, 35.0).boxed(),

        // Common land
        Plains | RiverValley | River => hills(seed, -2.0, 4.0).boxed(),
        Hills => hills(seed, -5.0, 16.0).boxed(),
        Lowlands | SaltMarsh => lowlands(seed).boxed(),
        LowCanyons => canyons(seed, -8.0, 21.0).boxed(),
        RollingHills | VolcanicIsland => hills(seed, -5.0, 28.0).boxed(),
        Highlands => sharp_hills(seed, -3.0, 28.0).boxed(),
        Badlands => badlands(seed, 22.0, 19.5).boxed(),
        Plateau | PlateauWide | PlateauLake => hills(seed, 20.0, 30.0).boxed(),
        Canyons => canyons(seed, -2.0, 40.0).boxed(),
        Mountains | MountainLake => ridge_mountains(seed, 10.0, 90.0, 0.4, 140.0, 40.0).boxed(),
        VolcanicMountains | VolcanicMountainLake => {
            ridge_mountains(seed, 10.0, 80.0, 0.4, 130.0, 40.0).boxed()
        }
        OldMountains => mountains(seed, 16.0, 40.0, 1.0).boxed(),
        OceanicMountains | OldMountainLake | OceanicMountainLake => {
            mountains(seed, -16.0, 60.0, 1.0).boxed()
        }
        VolcanicOceanicMountains | VolcanicMountainIslands | VolcanicOceanicMountainLake => {
            mountains(seed, -24.0, 50.0, 1.0).boxed()
        }
        GuanoIsland => rocky_islands(seed).boxed(),

        // Shores
        Shore | TidalFlats | Embayments | ShieldVolcanoShore | OldShieldVolcanoShore => {
            shore(seed).boxed()
        }
        SeaStacks => hills(seed, 10.0, 30.0).boxed(),
        SetbackCliffs => hills(seed, 20.0, 30.0).boxed(),
        TerraceUpper | TerraceLower | CoastalDunes => constant(0.0).boxed(),
        RockyShores => constant(-15.0).boxed(),

        // Fresh water
        Lake | MeltwaterLake => lake(seed).boxed(),

        // Dry
        MudFlats => flats(seed).boxed(),
        SaltFlats => salt_flats(seed).boxed(),
        DuneSea | GrassyDunes => dunes(seed, 2.0, 16.0).boxed(),
        WhorledCanyons => canyons(seed, 8.0, 60.0).boxed(),
        StairStepCanyons => stepped_canyons(seed, 0.05).boxed(),
        Mesas => stepped_canyons(seed, 0.12).boxed(),
        Buttes => stepped_canyons(seed, 0.18).boxed(),
        Hoodoos => hoodoos(seed).boxed(),
        RockyPlateau => bowl_dolines(seed, hills(seed, 22.0, 32.0), 16.0)
            .max(canyons(seed, 0.0, 52.0).spread(1.5))
            .boxed(),

        // Bare karst
        BurrenPlateau => burren(seed, hills(seed, 22.0, 32.0), 1.4).boxed(),
        BurrenBadlands => burren(seed, badlands(seed, 22.0, 19.5), 1.0).boxed(),
        BurrenBadlandsTall => burren(seed, badlands(seed, 35.0, 33.0), 1.0).boxed(),
        BurrenPlains => burren(seed, hills(seed, 6.0, 12.0), 1.5).boxed(),
        BurrenRocheMoutonee => burren(seed, drumlins(seed), 1.5).boxed(),
        ShilinPlains => shilin(seed, hills(seed, 4.0, 10.0), 28.0).boxed(),
        ShilinCanyons => shilin(seed, canyons(seed, -2.0, 30.0), 26.0).boxed(),
        ShilinHills => shilin(seed, hills(seed, -2.0, 16.0), 26.0).boxed(),
        ShilinHighlands => shilin(seed, sharp_hills(seed, 0.0, 32.0), 32.0).boxed(),
        ShilinPlateau => shilin(seed, hills(seed, 12.0, 22.0), 32.0).boxed(),

        // Sinkholes. The cenotes' are carved out of this in 3D: see `crate::cenotes`
        DolinePlains => bowl_dolines(seed, hills(seed, 4.0, 10.0), 6.0).boxed(),
        DolineHills => bowl_dolines(seed, hills(seed, -5.0, 16.0), 10.0).boxed(),
        DolineRollingHills => bowl_dolines(seed, hills(seed, -5.0, 28.0), 18.0).boxed(),
        DolineHighlands => bowl_dolines(seed, sharp_hills(seed, -3.0, 20.0), 22.0).boxed(),
        DolinePlateau => bowl_dolines(seed, hills(seed, 22.0, 32.0), 22.0).boxed(),
        DolineCanyons => bowl_dolines(seed, canyons(seed, -2.0, 34.0), 15.0).boxed(),
        CenotePlains => hills(seed, 4.0, 10.0).boxed(),
        CenoteHills => hills(seed, -5.0, 16.0).boxed(),
        CenoteRollingHills => hills(seed, -5.0, 28.0).boxed(),
        CenoteCanyons => canyons(seed, 2.0, 28.0).boxed(),
        CenoteHighlands => sharp_hills(seed, 0.0, 24.0).boxed(),
        CenotePlateau => hills(seed, 20.0, 30.0).boxed(),
        ExtremeDolinePlateau => mogote_plateau(seed).boxed(),
        ExtremeDolineMountains => tiankeng(seed, mountains(seed, 16.0, 40.0, 1.3)).boxed(),

        // Tower karst
        TowerKarstPlains => fengcong_plains(seed, 0.0, 90.0).boxed(),
        TowerKarstHills => fenglin_plains(seed, 0.0, 90.0).boxed(),
        TowerKarstCanyons | TowerKarstHighlands => mogotes(seed, 6.0, 110.0).boxed(),
        TowerKarstLake => fenglin_plains(seed, -8.0, 98.0).boxed(),
        TowerKarstBay => fenglin_plains(seed, -12.0, 102.0).boxed(),

        // Hotspots: each over its own layer of the region's hotspot noise
        ActiveShieldVolcano => active_shield_volcano(seed, active_hot_spots(hot)).boxed(),
        DormantShieldVolcano => dormant_shield_volcano(seed, dormant_hot_spots(hot)).boxed(),
        ExtinctShieldVolcano => extinct_shield_volcano(seed, extinct_hot_spots(hot)).boxed(),
        AncientShieldVolcano => {
            ancient_shield_volcano(seed, 90.0, 130.0, ancient_hot_spots(hot)).boxed()
        }
        SunkenShieldVolcano => sunken_shield_volcano(seed, ancient_hot_spots(hot)).boxed(),

        // Ice
        IceSheet | IceSheetTuyas | SubglacialLake => hills(seed, 23.0, 38.0)
            .add(glacial_surface_texture(seed))
            .boxed(),
        IceSheetOceanic => hills(seed, 18.0, 26.0)
            .add(glacial_surface_texture(seed))
            .boxed(),
        IceSheetMountains | IceSheetVolcanicMountains => hills(seed, 40.0, 48.0)
            .add(glacial_surface_texture(seed))
            .max(glaciated_mountains(seed).add_constant(INLAND_CIRQUES))
            .boxed(),
        IceSheetOceanicMountains | IceSheetVolcanicOceanicMountains => hills(seed, 18.0, 26.0)
            .add(glacial_surface_texture(seed))
            .max(glaciated_mountains(seed))
            .boxed(),
        IceSheetShieldVolcano => glaciated_shield_volcano(seed, hot_spot_intensity(hot))
            .max(
                shield_volcano_ice_sheet_surface(seed, hot_spot_intensity(hot))
                    .add(glacial_surface_texture(seed)),
            )
            .boxed(),
        GlaciatedShieldVolcano => glaciated_shield_volcano(seed, hot_spot_intensity(hot))
            .max(
                shield_volcano_glacier_surface(seed, hot_spot_intensity(hot))
                    .add(glacial_surface_texture(seed)),
            )
            .boxed(),
        IceSheetEdge | IceSheetTuyasEdge => knob_and_kettle(seed).add_constant(1.5).boxed(),
        IceSheetShore => ocean(seed, -16.0, -8.0).boxed(),
        IceSheetMountainsEdge | GlaciatedMountains | GlaciatedVolcanicMountains => {
            glaciated_mountains(seed)
                .add_constant(INLAND_CIRQUES)
                .boxed()
        }
        IceSheetOceanicMountainsEdge
        | GlaciatedOceanicMountains
        | GlaciatedVolcanicOceanicMountains => glaciated_mountains(seed).boxed(),
        GlaciallyCarvedMountains | GlaciallyCarvedVolcanicMountains => {
            glacial_cirques(seed).add_constant(INLAND_CIRQUES).boxed()
        }
        GlaciallyCarvedOceanicMountains | GlaciallyCarvedVolcanicOceanicMountains => {
            glacial_cirques(seed).boxed()
        }

        // Post-glacial
        Drumlins | Tuyas => drumlins(seed).boxed(),
        KnobAndKettle => knob_and_kettle(seed).boxed(),
        PatternedGround => hills(seed, -4.0, 3.0).add(patterned_ground(seed)).boxed(),
        InvertedPatternedGround => inverted_patterned_ground(seed).boxed(),
        StoneCircles => hills(seed, -2.0, 4.0).add(stone_circles(seed)).boxed(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lowest and highest values a noise gives over a large patch of the map.
    fn range(noise: &impl Noise2D) -> (f64, f64) {
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for i in 0..200 {
            for j in 0..200 {
                let v = noise.get(i as f64 * 7.3 - 700.0, j as f64 * 6.1 - 600.0);
                assert!(v.is_finite(), "not finite at ({i}, {j})");
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        (lo, hi)
    }

    fn within(noise: &impl Noise2D, min: f64, max: f64) {
        let (lo, hi) = range(noise);
        assert!(
            lo >= min - 1e-6 && hi <= max + 1e-6,
            "range {lo:.2}..{hi:.2} is outside {min}..{max}"
        );
        assert!(
            hi - lo > 0.2 * (max - min),
            "range {lo:.2}..{hi:.2} barely uses {min}..{max}"
        );
    }

    /// From TFC's own `OpenSimplex2D`, compiled: a seed of more than 32 bits is folded, not cut.
    #[test]
    fn hills_match_tfcs_for_a_long_seed() {
        let hills = hills(0x9234_5678_9ABC_DEF0, 10.0, 40.0);
        for (x, z, height) in [
            (137.0, -912.0, 90.06660002470016),
            (-5000.0, 3021.0, 85.76823692023754),
            (20011.0, 7.0, 85.36947648227215),
        ] {
            assert!((hills.get(x, z) - height).abs() < 1e-4, "{x}, {z}");
        }
    }

    #[test]
    fn hills_stay_in_their_band_around_sea_level() {
        within(&hills(42, -5.0, 16.0), SEA_LEVEL - 5.0, SEA_LEVEL + 16.0);
    }

    #[test]
    fn a_constant_is_constant() {
        assert_eq!(constant(-15.0).get(123.0, -456.0), SEA_LEVEL - 15.0);
    }

    #[test]
    fn flats_are_clamped_flat() {
        let (lo, hi) = range(&flats(42));
        assert!(lo >= SEA_LEVEL && hi <= SEA_LEVEL + 2.0, "{lo}..{hi}");
        let (lo, hi) = range(&salt_flats(42));
        assert!(lo >= SEA_LEVEL - 2.0 && hi <= SEA_LEVEL, "{lo}..{hi}");
    }

    #[test]
    fn oceans_stay_in_their_depth_band() {
        // Warping moves where values are, never what they are.
        within(&ocean(42, -46.0, -30.0), SEA_LEVEL - 46.0, SEA_LEVEL - 30.0);
        within(&ocean(42, -26.0, -12.0), SEA_LEVEL - 26.0, SEA_LEVEL - 12.0);
    }

    #[test]
    fn trenches_cut_below_the_ocean_floor_they_sit_in() {
        let (lo, hi) = range(&ocean_trench(42, -60.0, -46.0));
        assert!(
            lo < SEA_LEVEL - 60.0,
            "no trench below the floor: lowest {lo}"
        );
        assert!(
            lo >= SEA_LEVEL - 60.0 - 16.0 && hi <= SEA_LEVEL - 46.0 + 1e-6,
            "{lo}..{hi}"
        );
    }

    #[test]
    fn shores_sit_just_above_the_water() {
        within(&shore(42), SEA_LEVEL, SEA_LEVEL + 5.0);
    }

    #[test]
    fn lowlands_hover_around_sea_level() {
        let (lo, hi) = range(&lowlands(42));
        assert!(lo >= SEA_LEVEL - 5.0 && hi <= SEA_LEVEL + 1.0, "{lo}..{hi}");
        assert!(
            lo < SEA_LEVEL && hi > SEA_LEVEL - 2.5,
            "pools above and below the water line: {lo}..{hi}"
        );
    }

    #[test]
    fn the_sharp_hills_curve_is_continuous_and_keeps_the_ends() {
        assert!((sharp_hills_map(1.0) - 1.0).abs() < 1e-9);
        assert!((sharp_hills_map(-1.0) + 1.0).abs() < 1e-9);
        for &knot in &[0.67, 0.15, -0.15, -0.67] {
            let (below, above) = (sharp_hills_map(knot - 1e-9), sharp_hills_map(knot + 1e-9));
            assert!(
                (below - above).abs() < 1e-6,
                "jump at {knot}: {below} vs {above}"
            );
        }
        let mut previous = sharp_hills_map(-1.0);
        for i in 1..=200 {
            let v = sharp_hills_map(-1.0 + i as f64 / 100.0);
            assert!(v >= previous, "the curve should never go down");
            previous = v;
        }
    }

    #[test]
    fn mountains_rise_well_above_sea_level() {
        let (lo, hi) = range(&mountains(42, 16.0, 40.0, 1.0));
        assert!(lo >= SEA_LEVEL + 16.0 - 1e-6, "below the floor: {lo}");
        assert!(hi > SEA_LEVEL + 40.0, "no real peaks: {hi}");
    }

    #[test]
    fn ridge_mountains_are_tall_but_capped() {
        let (lo, hi) = range(&ridge_mountains(42, 10.0, 90.0, 0.4, 140.0, 40.0));
        assert!(hi > 140.0, "peaks too low: {hi}");
        assert!(hi <= 300.0, "above TFC's cap: {hi}");
        assert!(lo > SEA_LEVEL - 40.0, "valleys too deep: {lo}");
    }

    #[test]
    fn badlands_never_cut_much_below_sea_level() {
        let (lo, _) = range(&badlands(42, 22.0, 19.5));
        assert!(lo > SEA_LEVEL - 5.0, "{lo}");
    }

    #[test]
    fn biomes_sharing_a_function_share_their_terrain() {
        let (plains, valley) = (
            height_noise(Biome::Plains, 7),
            height_noise(Biome::RiverValley, 7),
        );
        for i in 0..50 {
            let (x, z) = (i as f64 * 13.0, i as f64 * -9.0);
            assert_eq!(plains.get(x, z), valley.get(x, z));
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_terrain() {
        let (a, b) = (
            height_noise(Biome::Mountains, 99),
            height_noise(Biome::Mountains, 99),
        );
        let c = height_noise(Biome::Mountains, 100);
        assert_eq!(a.get(100.0, 200.0), b.get(100.0, 200.0));
        assert_ne!(a.get(100.0, 200.0), c.get(100.0, 200.0));
    }

    /// Columns of TFC's own `riftValley` (the valley, then the lake) and
    /// `glacialSurfaceTexture`, compiled and run for seed 42: 3000 random ones agreed to
    /// 5e-5, and these cover the floor, its hills, the sides, the rim and both joints.
    #[test]
    fn rift_valleys_and_ice_joints_match_tfcs() {
        let valley = RiftShape::new(42, 2.0, 25.0, false);
        let lake = RiftShape::new(42, -10.0, 25.0, true);
        let joints = glacial_surface_texture(42);
        for (x, z, valley_height, lake_height, joint) in [
            (10747, 16560, 60.4921, 36.0324, 0.0000),
            (21049, 17236, 65.7061, 40.2172, -9.6917),
            (-15327, 16688, 65.7565, 53.7565, 0.0000),
            (15169, 28609, 63.0690, 51.0690, 0.0000),
            (-25700, 13089, 76.3101, 47.8684, -1.4825),
            (-27922, -3065, 75.1573, 46.3395, 0.0000),
            (-25542, 14842, 111.6664, 111.6664, 0.0000),
            (-15549, -15343, 106.9249, 106.9249, -5.7557),
            (13844, -4059, 120.1753, 120.1753, 0.0000),
            (-3321, -6802, 83.2437, 75.7519, -9.1289),
            (22022, -7483, 79.4396, 69.6778, -4.6226),
            (21370, -26255, 85.1384, 85.1384, -8.6186),
        ] {
            let (x, z) = (f64::from(x), f64::from(z));
            let at = tfc_edge(x, z);
            let close = |ours: f64, tfc: f64| (ours - tfc).abs() < 2e-4;
            assert!(close(valley.height(&at, x, z), valley_height), "{x}, {z}");
            assert!(close(lake.height(&at, x, z), lake_height), "{x}, {z}");
            assert!(close(joints.get(x, z), joint), "{x}, {z}");
        }
    }

    /// The edge of TFC's own plates beside a column: not the region's, so as to be the same as
    /// TFC's.
    fn tfc_edge(x: f64, z: f64) -> PlateEdge {
        let plates = Cellular::with(42, DEFAULT_JITTER, 2).spread(1.0 / 128.0 / 96.0);
        let cell = plates.cell(x, z);
        let neighbour = (cell.neighbour_x, cell.neighbour_z);
        PlateEdge::new((x, z), (cell.x, cell.z), neighbour, cell.noise)
    }

    /// Columns of TFC's own `oceanRidge`, and how far out it makes them, compiled and run for
    /// seed 42: 5000 random ones agreed to 6e-4. These cover the rift, the crest, the slope,
    /// a fault and the plain.
    #[test]
    fn ocean_ridges_match_tfcs() {
        let ridges = RidgeShape::new(42);
        for (x, z, distance, height) in [
            (-3931, 18619, 7.284, 33.4748),
            (-26496, -14467, 22.898, 47.3538),
            (17081, 1215, 34.705, 47.8519),
            (10525, 29896, 62.818, 36.3646),
            (14666, 31675, 101.604, 25.3586),
            (18359, -38983, 36.468, 31.7440),
            (22004, -14761, 1027.633, 27.5271),
        ] {
            let (x, z) = (f64::from(x), f64::from(z));
            let at = tfc_edge(x, z);
            let ours = (ridges.distance(&at, x, z), ridges.height(&at, x, z));
            assert!((ours.0 - distance).abs() < 2e-3, "{x}, {z}: {ours:?}");
            assert!((ours.1 - height).abs() < 2e-3, "{x}, {z}: {ours:?}");
        }
    }

    #[test]
    fn an_ocean_ridge_is_a_rift_between_two_crests_where_the_plates_meet() {
        let shape = RidgeShape::new(42);
        // Walk out from a point on an edge to both sides, away from the faults.
        let edge = (0..4000)
            .map(|i| (f64::from(i) * 10.0, 0.0))
            .find(|&(x, z)| (shape.stretch.get(x, z).rem_euclid(1.0) - 0.5).abs() > 0.3)
            .unwrap();
        let side = |out: f64, east: bool| {
            let at = PlateEdge {
                nearest: edge,
                distance: out,
                neighbour_is_east: east,
                plate: 0.0,
            };
            let x = edge.0 + if east { -out } else { out };
            (shape.distance(&at, x, 0.0), shape.height(&at, x, 0.0))
        };
        let all: Vec<(f64, f64)> = (0..400)
            .flat_map(|out| [side(f64::from(out), true), side(f64::from(out), false)])
            .collect();
        let highest = |from: f64, to: f64| {
            all.iter()
                .filter(|&&(d, _)| d >= from && d < to)
                .map(|&(_, h)| h)
                .fold(f64::MIN, f64::max)
        };
        assert!(highest(0.0, 5.0) < SEA_LEVEL - 30.0);
        assert!(highest(22.0, 32.0) > SEA_LEVEL - 17.0);
        assert!(highest(130.0, 400.0) <= SEA_LEVEL - 30.0);
        // No step where the plates meet: both sides bend the same way.
        let (a, b) = (side(0.0, true), side(0.0, false));
        assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
    }

    /// Columns of TFC's own patterned ground, inverted patterned ground and stone circles,
    /// compiled and run for seed 42: 15 000 random ones agreed to 2e-6.
    #[test]
    fn frost_patterns_match_tfcs() {
        for (biome, x, z, height) in [
            (Biome::PatternedGround, 39573, -24372, 61.4554),
            (Biome::PatternedGround, 19379, 35866, 63.7621),
            (Biome::InvertedPatternedGround, 32961, -29262, 60.0000),
            (Biome::InvertedPatternedGround, 9164, -10515, 61.0000),
            (Biome::InvertedPatternedGround, 6325, 8880, 62.0000),
            (Biome::InvertedPatternedGround, 9422, 25835, 63.8404),
            (Biome::InvertedPatternedGround, -20254, -35689, 64.5969),
            (Biome::StoneCircles, -36135, 4497, 62.6317),
            (Biome::StoneCircles, -11415, 34096, 64.4060),
            (Biome::StoneCircles, -37342, -23797, 66.0706),
        ] {
            let ours = height_noise(biome, 42).get(f64::from(x), f64::from(z));
            assert!((ours - height).abs() < 1e-3, "{biome:?} {x}, {z}: {ours}");
        }
    }

    /// Columns of TFC's own `stairCanyons`, `mesas`, `buttes`, `hoodoos` and rocky plateau,
    /// compiled and run for seed 42: 20 000 random ones agreed to 4e-4.
    #[test]
    fn dry_cliffs_match_tfcs() {
        use Biome::*;
        let biomes = [StairStepCanyons, Mesas, Buttes, Hoodoos, RockyPlateau];
        for (x, z, heights) in [
            (-15910, -18947, [63.588, 63.588, 63.588, 64.953, 93.219]),
            (-1761, 15758, [67.908, 66.085, 66.085, 71.298, 87.789]),
            (-8791, 18267, [75.191, 67.526, 66.460, 66.676, 89.456]),
            (-303, 7385, [84.072, 78.126, 71.707, 72.691, 91.258]),
            (-15770, 18440, [91.734, 87.988, 82.413, 81.920, 91.124]),
            (19109, -5333, [103.622, 103.622, 102.680, 101.433, 90.831]),
        ] {
            for (biome, height) in biomes.into_iter().zip(heights) {
                let ours = height_noise(biome, 42).get(f64::from(x), f64::from(z));
                assert!(
                    (ours - height).abs() < 2e-3,
                    "{biome:?} at {x}, {z}: {ours}"
                );
            }
        }
    }

    /// Columns of TFC's own `bowlDolines`, `mogotePlateau` and `tiankeng`, compiled and run for
    /// seed 42: 20 000 random ones agreed to 3e-3.
    #[test]
    fn sinkholes_match_tfcs() {
        use Biome::*;
        for (biome, x, z, height) in [
            (DolinePlains, -17213, 4209, 71.05295),
            (DolineHills, 16728, 14106, 61.27289),
            (DolineRollingHills, 17608, -11489, 77.78496),
            (DolineHighlands, 18405, 14381, 75.52230),
            (DolinePlateau, -15968, -12558, 89.88806),
            (DolineCanyons, -12260, 16733, 67.07759),
            (CenotePlateau, 18236, -11331, 88.60962),
            (ExtremeDolinePlateau, 15107, 16814, 92.46887),
            (ExtremeDolineMountains, 14738, -5332, 93.61175),
        ] {
            let ours = height_noise(biome, 42).get(f64::from(x), f64::from(z));
            assert!((ours - height).abs() < 4e-3, "{biome:?}: {ours}");
        }
    }

    /// Columns of TFC's own `fengcongPlains`, `fenglinPlains` and `mogotes`, compiled and run
    /// for seed 42: 20 000 random ones agreed to 5e-5.
    #[test]
    fn tower_karst_matches_tfcs() {
        use Biome::*;
        for (biome, x, z, height) in [
            (TowerKarstPlains, 9205, -14178, 91.59451),
            (TowerKarstPlains, -13414, 2921, 88.73735),
            (TowerKarstHills, 18935, -5652, 100.73914),
            (TowerKarstHills, -11606, 3, 100.12873),
            (TowerKarstCanyons, 18377, -6459, 109.32439),
            (TowerKarstHighlands, 8198, 16452, 99.23261),
            (TowerKarstLake, -10375, 8190, 112.98207),
            (TowerKarstBay, 5030, -2981, 98.46482),
        ] {
            let ours = height_noise(biome, 42).get(f64::from(x), f64::from(z));
            assert!((ours - height).abs() < 1e-3, "{biome:?}: {ours}");
        }
    }

    #[test]
    fn towers_have_cliffs_where_cones_have_slopes() {
        // Towers start from cones a tenth lower, then step up by the cliffs.
        let (cones, towers) = (
            fengcong_plains(42, 0.0, 81.0),
            fenglin_plains(42, 0.0, 90.0),
        );
        let steepest = |noise: &dyn Noise2D| {
            (0..20_000)
                .map(|x| (noise.get(f64::from(x + 1), 0.0) - noise.get(f64::from(x), 0.0)).abs())
                .fold(0.0, f64::max)
        };
        let (cone, tower) = (steepest(&cones), steepest(&towers));
        assert!(tower > cone + 3.0, "{tower} against {cone}");
        // Both have flat plains between.
        for noise in [&cones as &dyn Noise2D, &towers] {
            let flat = (0..20_000).filter(|&x| noise.get(f64::from(x), 0.0) == SEA_LEVEL);
            assert!(flat.count() > 2_000);
        }
    }

    /// Columns of TFC's own `glacialCirques` and `glacialCirquesIceSurfaceHeight`, compiled
    /// and run for seed 42: 20 000 random ones agreed to 6e-4.
    #[test]
    fn glacial_mountains_match_tfcs() {
        let cirques = GlacialCirques::new(42);
        for (x, z, rock, ice) in [
            (-3351, 18850, 46.378, -16.275),
            (-1117, -2949, 50.795, -18.313),
            (-15764, -10836, 71.975, 95.899),
            (-19348, 7637, 74.804, 98.977),
            (1587, 15539, 133.316, 113.280),
            (-9807, -4825, 134.718, 106.146),
            (-2556, -4410, 99.545, 73.140),
            (16109, -13281, 106.178, 44.434),
            (978, 12985, 101.067, -10.236),
            (1233, -14188, 102.626, -12.460),
        ] {
            let (x, z) = (f64::from(x), f64::from(z));
            assert!((cirques.rock(x, z) - rock).abs() < 2e-3, "rock at {x}, {z}");
            assert!((cirques.ice(x, z) - ice).abs() < 2e-3, "ice at {x}, {z}");
        }
    }

    #[test]
    fn a_plate_edge_is_half_way_between_the_plates() {
        // Plates at (0, 0) and (100, 0): their edge is the line x = 50.
        let at = PlateEdge::new((30.0, 70.0), (0.0, 0.0), (100.0, 0.0), 0.0);
        assert_eq!((at.nearest, at.distance), ((50.0, 70.0), 20.0));
        assert!(at.neighbour_is_east);
        let other = PlateEdge::new((60.0, 70.0), (100.0, 0.0), (0.0, 0.0), 0.0);
        assert_eq!((other.nearest, other.distance), ((50.0, 70.0), 10.0));
        assert!(!other.neighbour_is_east);
    }

    #[test]
    fn a_rift_valley_has_no_step_where_the_plates_meet() {
        // Where the valley's middle is bent away from the edge, the two sides only meet if
        // they're bent the same way.
        let shape = RiftShape::new(42, 2.0, 25.0, false);
        for i in 0..200 {
            let z = f64::from(i) * 37.0;
            let side = |from: f64, to: f64| {
                let at = PlateEdge::new((6000.0, z), (from, 0.0), (to, 0.0), 0.0);
                shape.height(&at, 6000.0, z)
            };
            assert!(
                (side(0.0, 12000.0) - side(12000.0, 0.0)).abs() < 25.0,
                "{z}"
            );
        }
    }

    #[test]
    fn every_kind_of_biome_has_a_sensible_height() {
        use Biome::*;
        for biome in [
            Ocean,
            DeepOceanTrench,
            OceanRidge,
            RiftValley,
            CollisionalMountains,
            Plains,
            Lowlands,
            LowCanyons,
            Highlands,
            Badlands,
            Canyons,
            Mountains,
            OldMountains,
            GuanoIsland,
            Shore,
            RockyShores,
            Lake,
            MudFlats,
            DuneSea,
            Mesas,
            BurrenBadlandsTall,
            ShilinHighlands,
            TowerKarstBay,
            ActiveShieldVolcano,
            DormantShieldVolcano,
            ExtinctShieldVolcano,
            AncientShieldVolcano,
            SunkenShieldVolcano,
            IceSheetShieldVolcano,
            GlaciatedShieldVolcano,
            IceSheet,
            IceSheetMountains,
            GlaciatedOceanicMountains,
            Drumlins,
            KnobAndKettle,
            StoneCircles,
        ] {
            let noise = height_noise(biome, 42);
            for i in 0..40 {
                let v = noise.get(i as f64 * 37.0 - 500.0, i as f64 * 29.0 - 300.0);
                assert!(
                    v.is_finite() && (-20.0..=320.0).contains(&v),
                    "{biome:?} gave {v}"
                );
            }
        }
    }

    /// A shield volcano's height for a hotspot value.
    type Profile = fn(f64) -> f64;

    /// The profile's value just below and just above a hotspot value.
    fn either_side(profile: Profile, at: f64) -> (f64, f64) {
        (profile(at - 1e-9), profile(at + 1e-9))
    }

    #[test]
    fn an_active_shield_volcano_rises_to_a_crater_rim_and_dips_inside() {
        assert!((active_shield_profile(0.0) - (SEA_LEVEL + 1.0)).abs() < 1e-9);
        assert!((active_shield_profile(0.75) - (SEA_LEVEL + 115.0)).abs() < 1e-9);
        assert!((active_shield_profile(0.78) - (SEA_LEVEL + 90.0)).abs() < 1e-9);
        assert!((active_shield_profile(1.0) - (SEA_LEVEL + 60.0)).abs() < 1e-9);
    }

    #[test]
    fn shield_volcano_profiles_are_continuous_but_for_tfcs_one_block_steps() {
        let knots = [
            0.15, 0.25, 0.4, 0.45, 0.58, 0.6, 0.62, 0.63, 0.7, 0.72, 0.73, 0.74, 0.75, 0.78, 0.85,
            0.9,
        ];
        let profiles: [(&str, Profile); 6] = [
            ("active", active_shield_profile),
            ("dormant", dormant_shield_profile),
            ("extinct", extinct_shield_profile),
            ("glaciated", glaciated_shield_profile),
            ("sunken", sunken_shield_profile),
            ("ancient", ancient_shield_profile),
        ];
        for (name, profile) in profiles {
            for at in knots {
                let (below, above) = either_side(profile, at);
                // TFC's rims step down a block: 95 to 94 (sunken), 130 to 129 (ancient).
                let step = match (name, at) {
                    ("sunken", 0.6) | ("ancient", 0.6) => 1.0,
                    _ => 0.0,
                };
                // The steepest stretches climb ~700 blocks a unit, so allow for that.
                assert!(
                    (below - above - step).abs() < 1e-4,
                    "{name} jumps at {at}: {below} to {above}"
                );
            }
        }
    }

    #[test]
    fn calderas_sit_below_their_rims() {
        for (profile, rim, floor) in [
            (dormant_shield_profile as Profile, 0.7, 0.9),
            (extinct_shield_profile, 0.6, 0.9),
            (glaciated_shield_profile, 0.72, 0.9),
            (sunken_shield_profile, 0.6, 0.9),
            (ancient_shield_profile, 0.6, 0.9),
        ] {
            assert!(profile(floor) < profile(rim) - 20.0);
        }
        // An extinct volcano's caldera and a sunken one's are flooded by the sea.
        assert!(extinct_shield_profile(0.9) < SEA_LEVEL);
        assert!(sunken_shield_profile(0.9) < SEA_LEVEL);
    }

    /// A spot where the active hotspots of seed 42 are strong, and their value there.
    fn strong_active_hotspot() -> (f64, f64, f64) {
        let active = active_hot_spots(42);
        (0..400)
            .flat_map(|i| {
                (0..400).map(move |j| (i as f64 * 97.0 - 19_400.0, j as f64 * 89.0 - 17_800.0))
            })
            .map(|(x, z)| (x, z, active.get(x, z)))
            .find(|&(_, _, y)| y > 0.6)
            .expect("no strong active hotspot within 19 000 blocks")
    }

    #[test]
    fn shield_volcanoes_stand_on_the_regions_hotspots() {
        let (x, z, y) = strong_active_hotspot();
        let height = height_noise(Biome::ActiveShieldVolcano, 42).get(x, z);
        // The profile, plus at most a block of lava flow and 8 of rough surface.
        let profile = active_shield_profile(y);
        assert!(
            (profile - 8.0..=profile + 9.0).contains(&height),
            "height {height} at ({x}, {z}) is off the profile's {profile}"
        );
        assert!(height > SEA_LEVEL + 50.0, "{height}");
    }

    #[test]
    fn older_shield_volcanoes_follow_their_own_hotspot_layer() {
        let layers = crate::region::HotspotNoise::new(42);
        let cases: [(Biome, usize, Profile, f64, f64); 2] = [
            (
                Biome::DormantShieldVolcano,
                1,
                dormant_shield_profile,
                -12.0,
                12.0,
            ),
            (
                Biome::ExtinctShieldVolcano,
                2,
                extinct_shield_profile,
                -9.0,
                9.0,
            ),
        ];
        for (biome, layer, profile, low, high) in cases {
            let noise = height_noise(biome, 42);
            for i in 0..200 {
                let (x, z) = (i as f64 * 211.0 - 21_000.0, i as f64 * -173.0 + 17_000.0);
                let expected = profile(layers.layers(x, z)[layer]);
                let height = noise.get(x, z);
                assert!(
                    (expected + low - 1e-6..=expected + high + 1e-6).contains(&height),
                    "{biome:?} at ({x}, {z}): {height}, profile {expected}"
                );
            }
        }
    }

    #[test]
    fn lava_flows_raise_an_active_volcano_by_one_block() {
        let (flows, profile_only) = (
            height_noise(Biome::ActiveShieldVolcano, 42),
            active_hot_spots(42)
                .map(active_shield_profile)
                .add(volcano_surface(42, 1, 0, 0.06, -8.0, 8.0)),
        );
        let lava = lava_flow(42);
        for i in 0..100 {
            let (x, z) = (i as f64 * 13.0, i as f64 * 7.0);
            let raised = if lava.get(x, z) < 0.45 { 0.0 } else { 1.0 };
            // The same sums, added in another order.
            assert!((flows.get(x, z) - (profile_only.get(x, z) + raised)).abs() < 1e-9);
        }
    }
}
