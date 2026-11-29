//! Each biome's height function: the height of the terrain surface at a column, in
//! blocks, before blending. A port of TFC's `BiomeNoise`.
//!
//! Heights are absolute world y, as in TFC, with sea level at [`SEA_LEVEL`]. Every
//! biome is built from the same world seed, so biomes that share a function (plains
//! and river valleys, say) have exactly the same terrain, and biomes with similar ones
//! (plains and hills) line up where they blend.
//!
//! Not every TFC biome function is ported yet. The rest get a stand-in close to the
//! real terrain (see [`height_noise`]): the karst and glacial biomes wrap a base terrain
//! that is ported, and volcanoes come later as features.

use crate::{
    biome::Biome,
    noise::{Noise2D, OpenSimplex2D},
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
    OpenSimplex2D::new(seed as i32)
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

// ---- which biome gets which ----

/// The height function TFC gives a biome, with TFC's parameters.
///
/// Biomes whose TFC function isn't ported yet get the closest stand-in, marked
/// "stand-in" below. Karst and glacial biomes use the base terrain TFC builds them on;
/// shield volcanoes, ocean ridges and rift valleys use something of similar height.
pub fn height_noise(biome: Biome, seed: u64) -> Box<dyn Noise2D> {
    use Biome::*;
    match biome {
        // Oceans
        Ocean | OceanicVolcanicArc | OceanAtolls => ocean(seed, -26.0, -12.0).boxed(),
        OceanReef => ocean(seed, -16.0, -8.0).boxed(),
        DeepOcean | DeepOceanAtolls => ocean(seed, -46.0, -30.0).boxed(),
        DeepOceanTrench => ocean_trench(seed, -60.0, -46.0).boxed(),
        OceanRidge => ocean(seed, -46.0, -30.0).boxed(), // stand-in: TFC's abyssal plain without the ridge

        // Plate boundaries
        RiftValley => hills(seed, 2.0, 25.0).boxed(), // stand-in
        RiftLake => lake(seed).boxed(),               // stand-in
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
        StairStepCanyons | Mesas | Buttes | Hoodoos => badlands(seed, 22.0, 19.5).boxed(), // stand-in
        RockyPlateau => hills(seed, 22.0, 32.0).boxed(), // stand-in: TFC's base terrain

        // Karst, stand-ins: the base terrain TFC carves its features into
        BurrenPlateau | DolinePlateau | CenotePlateau => hills(seed, 22.0, 32.0).boxed(),
        BurrenBadlands => badlands(seed, 22.0, 19.5).boxed(),
        BurrenBadlandsTall => badlands(seed, 35.0, 33.0).boxed(),
        BurrenPlains => hills(seed, 6.0, 12.0).boxed(),
        BurrenRocheMoutonee => drumlins(seed).boxed(),
        ShilinPlains | DolinePlains | CenotePlains => hills(seed, 4.0, 10.0).boxed(),
        ShilinCanyons => canyons(seed, -2.0, 30.0).boxed(),
        ShilinHills => hills(seed, -2.0, 16.0).boxed(),
        ShilinHighlands => sharp_hills(seed, 0.0, 32.0).boxed(),
        ShilinPlateau => hills(seed, 12.0, 22.0).boxed(),
        DolineHills | CenoteHills => hills(seed, -5.0, 16.0).boxed(),
        DolineRollingHills | CenoteRollingHills => hills(seed, -5.0, 28.0).boxed(),
        DolineHighlands => sharp_hills(seed, -3.0, 20.0).boxed(),
        DolineCanyons => canyons(seed, -2.0, 34.0).boxed(),
        CenoteCanyons => canyons(seed, 2.0, 28.0).boxed(),
        CenoteHighlands => sharp_hills(seed, 0.0, 24.0).boxed(),
        TowerKarstPlains | TowerKarstHills => hills(seed, 0.0, 10.0).boxed(),
        TowerKarstCanyons | TowerKarstHighlands => hills(seed, 6.0, 16.0).boxed(),
        TowerKarstLake => hills(seed, -8.0, 2.0).boxed(),
        TowerKarstBay => hills(seed, -12.0, -2.0).boxed(),
        ExtremeDolinePlateau => hills(seed, 18.0, 24.0).boxed(),
        ExtremeDolineMountains => mountains(seed, 16.0, 40.0, 1.3).boxed(),

        // Hotspots, stand-ins until volcanoes are features
        ActiveShieldVolcano | DormantShieldVolcano | ExtinctShieldVolcano
        | AncientShieldVolcano => mountains(seed, 10.0, 60.0, 0.6).boxed(),
        SunkenShieldVolcano => ocean(seed, -26.0, -12.0).boxed(),

        // Ice. The sheet surfaces are TFC's (minus their jointed texture); the cirques
        // and glaciated volcanoes are stand-ins.
        IceSheet | IceSheetTuyas | SubglacialLake => hills(seed, 23.0, 38.0).boxed(),
        IceSheetOceanic => hills(seed, 18.0, 26.0).boxed(),
        IceSheetMountains | IceSheetVolcanicMountains => hills(seed, 40.0, 48.0)
            .max(mountains(seed, 39.0, 60.0, 1.0))
            .boxed(),
        IceSheetOceanicMountains | IceSheetVolcanicOceanicMountains => hills(seed, 18.0, 26.0)
            .max(mountains(seed, 0.0, 60.0, 1.0))
            .boxed(),
        IceSheetShieldVolcano | GlaciatedShieldVolcano => mountains(seed, 20.0, 60.0, 0.6).boxed(),
        IceSheetEdge | IceSheetTuyasEdge => knob_and_kettle(seed).add_constant(1.5).boxed(),
        IceSheetShore => ocean(seed, -16.0, -8.0).boxed(),
        IceSheetMountainsEdge
        | GlaciatedMountains
        | GlaciatedVolcanicMountains
        | GlaciallyCarvedMountains
        | GlaciallyCarvedVolcanicMountains => mountains(seed, 39.0, 60.0, 1.0).boxed(),
        IceSheetOceanicMountainsEdge
        | GlaciatedOceanicMountains
        | GlaciatedVolcanicOceanicMountains
        | GlaciallyCarvedOceanicMountains
        | GlaciallyCarvedVolcanicOceanicMountains => mountains(seed, 0.0, 60.0, 1.0).boxed(),

        // Post-glacial
        Drumlins | Tuyas => drumlins(seed).boxed(),
        KnobAndKettle => knob_and_kettle(seed).boxed(),
        PatternedGround => hills(seed, -4.0, 3.0).boxed(), // TFC adds a polygon pattern on top
        InvertedPatternedGround => hills(seed, -3.0, 1.0).boxed(), // stand-in
        StoneCircles => hills(seed, -2.0, 4.0).boxed(),    // TFC adds rings on top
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
}
