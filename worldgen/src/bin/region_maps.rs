//! Renders one PNG per region task over a large area, like TFC's `RegionGeneratorTests`.
//! One pixel is one grid point (128 blocks), so the default 600x400 map is ~77 x 51 km.
//!
//! Usage: cargo run --release --bin region_maps -- [seed] [width] [height]
//! Output goes to ./out/region_<task>.png

use std::collections::HashMap;

use image::{Rgb, RgbImage};
use worldgen::biome::Biome;
use worldgen::cellular::Cell;
use worldgen::region::{
    ALTITUDE_BAND_WIDTH, Altitude, HotspotAge, Ocean, Region, RegionGenerator, RockType, Task,
    Terrain, plate_velocity,
};

fn main() {
    let mut args = std::env::args().skip(1);
    let seed: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1337);
    let width: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(600);
    let height: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(400);

    // The map is centred on grid (0, 0).
    let (origin_x, origin_z) = (-(width as i32) / 2, -(height as i32) / 2);
    let generator = RegionGenerator::new(seed);
    // One image per (task, view). Most tasks have a single unnamed view.
    let mut images: HashMap<(Task, &str), RgbImage> = Task::ALL
        .iter()
        .flat_map(|&t| views(t).iter().map(move |&v| (t, v)))
        .map(|key| (key, RgbImage::new(width, height)))
        .collect();
    let mut covered = vec![false; (width * height) as usize];
    let mut cells = Vec::new();

    for pz in 0..height {
        for px in 0..width {
            if covered[(px + pz * width) as usize] {
                continue;
            }
            // Build the region owning this pixel and paint it into every task's image.
            let cell = generator.sample_cell(origin_x + px as i32, origin_z + pz as i32);
            let region = generator.create_region(cell, &mut |task, region| {
                for &view in views(task) {
                    paint(
                        images.get_mut(&(task, view)).unwrap(),
                        task,
                        view,
                        region,
                        origin_x,
                        origin_z,
                    );
                }
            });
            for (gx, gz, _) in region.iter() {
                let (x, z) = (gx - origin_x, gz - origin_z);
                if x >= 0 && z >= 0 && (x as u32) < width && (z as u32) < height {
                    covered[(x as u32 + z as u32 * width) as usize] = true;
                }
            }
            cells.push(cell);
        }
    }

    // Drawn last so neighbouring plates can't paint over them.
    let boundaries = images.get_mut(&(Task::AnnotateBoundaryTypes, "")).unwrap();
    for cell in &cells {
        draw_velocity_arrow(boundaries, cell, origin_x, origin_z);
    }

    std::fs::create_dir_all("out").expect("create out/");
    for task in Task::ALL {
        for &view in views(task) {
            let path = match view {
                "" => format!("out/region_{}.png", task.name()),
                view => format!("out/region_{}_{view}.png", task.name()),
            };
            images[&(task, view)].save(&path).expect("save png");
            println!("{path}");
        }
    }
    println!(
        "seed {seed}: {} regions over {width}x{height} grid points",
        cells.len()
    );
}

/// The images drawn for each task. `""` is the default single image.
fn views(task: Task) -> &'static [&'static str] {
    match task {
        Task::AnnotateClimate => &["temperature", "rainfall", "rainfall_variance"],
        _ => &[""],
    }
}

/// How each task's snapshot is drawn. Add an arm here when you add a task.
fn paint(
    img: &mut RgbImage,
    task: Task,
    view: &str,
    region: &Region,
    origin_x: i32,
    origin_z: i32,
) {
    let base = hsv(region.cell().hash % 360, 0.38, 0.85);
    for (gx, gz, point) in region.iter() {
        let (x, z) = (gx - origin_x, gz - origin_z);
        if x < 0 || z < 0 || x as u32 >= img.width() || z as u32 >= img.height() {
            continue;
        }
        let color = match task {
            Task::Init => base,
            Task::AnnotateDistanceToEdge => {
                // Cell colour, darkened near the edge. Every 5th step gets a contour line.
                let t = (point.distance_to_edge as f64 / 40.0).min(1.0);
                let shade = if point.distance_to_edge % 5 == 0 {
                    0.55
                } else {
                    0.35 + 0.65 * t
                };
                Rgb(base.0.map(|c| (c as f64 * shade) as u8))
            }
            Task::AnnotateBoundaryTypes => {
                // Near edges: red = colliding, blue = pulling apart, pale = sliding past.
                // Plate interiors are grey.
                if point.distance_to_edge <= 6 {
                    let t = (point.divergence.abs() as f64 / 1.5).min(1.0);
                    let tint = if point.divergence < 0.0 {
                        [220.0, 60.0, 50.0]
                    } else {
                        [50.0, 110.0, 220.0]
                    };
                    Rgb([0, 1, 2].map(|i| (235.0 + (tint[i] - 235.0) * t) as u8))
                } else {
                    Rgb([150, 150, 150])
                }
            }
            Task::AddContinents | Task::FloodFillSmallOceans => terrain_colour(point.terrain),
            Task::AddHotspots => match point.hotspot {
                // Volcanic colours over the terrain map: hot to cold, youngest to oldest.
                Some(HotspotAge::Active) => Rgb([230, 40, 20]),
                Some(HotspotAge::Dormant) => Rgb([240, 140, 30]),
                Some(HotspotAge::Extinct) => Rgb([150, 100, 60]),
                Some(HotspotAge::Ancient) => Rgb([150, 90, 200]),
                None => terrain_colour(point.terrain),
            },
            Task::AnnotateDistanceToOcean => {
                if point.shore {
                    Rgb([110, 210, 230])
                } else if !point.is_land() {
                    Rgb([35, 70, 150])
                } else {
                    distance_colour(point.distance_to_ocean, [96, 160, 72], [200, 175, 110])
                }
            }
            Task::AnnotateBaseLandHeight => {
                if point.is_land() {
                    // Lowland green, through tan, to pale grey-brown inland. Contour every 5.
                    let h = point.base_land_height;
                    let base = if h < 10 {
                        blend([80, 150, 60], [190, 170, 100], h as f64 / 10.0)
                    } else {
                        blend(
                            [190, 170, 100],
                            [235, 230, 220],
                            ((h - 10) as f64 / 20.0).min(1.0),
                        )
                    };
                    let shade = if h % 5 == 0 && h > 0 { 0.85 } else { 1.0 };
                    Rgb(base.map(|c| (c as f64 * shade) as u8))
                } else if point.distance_to_land == u8::MAX {
                    Rgb([10, 20, 60])
                } else {
                    // Shallow light blue to deep navy over 12 steps.
                    Rgb(blend(
                        [120, 190, 235],
                        [15, 30, 90],
                        (point.distance_to_land as f64 / 12.0).min(1.0),
                    ))
                }
            }
            Task::AnnotateDistanceToWestCoast => {
                // Teal (maritime) to orange (continental) over 0..80, darker over ocean.
                let t = (point.distance_to_west_coast as f64 / 80.0).min(1.0);
                let c = blend([40, 170, 170], [230, 130, 40], t);
                if point.is_land() {
                    Rgb(c)
                } else {
                    Rgb(c.map(|v| (v as f64 * 0.55) as u8))
                }
            }
            Task::AddMountains => features_colour(point),
            Task::AddIslands => {
                if point.island {
                    Rgb([245, 200, 60])
                } else {
                    features_colour(point)
                }
            }
            Task::AnnotateBiomeAltitude => {
                if !point.is_land() {
                    terrain_colour(point.terrain)
                } else {
                    let band = match point.altitude() {
                        Altitude::Low => [95, 165, 75],
                        Altitude::Mid => [170, 175, 95],
                        Altitude::High => [185, 140, 95],
                        Altitude::Mountain => [110, 95, 90],
                    };
                    // Lighter towards the top of each band.
                    let within = (point.biome_altitude % ALTITUDE_BAND_WIDTH) as f64
                        / ALTITUDE_BAND_WIDTH as f64;
                    Rgb(blend(band, [255, 255, 255], within * 0.25))
                }
            }
            Task::AnnotateClimate => climate_colour(point, view),
            Task::ChooseRocks => {
                let base = match point.rock_type {
                    RockType::Ocean => [70, 90, 130],
                    RockType::Land => [190, 175, 140],
                    RockType::Volcanic => [170, 60, 50],
                    RockType::Uplift => [120, 110, 150],
                };
                // Vary brightness per rock blob, so the patches show.
                let shade = 0.8 + 0.2 * (point.rock_seed % 100) as f64 / 100.0;
                Rgb(base.map(|c| (c as f64 * shade) as u8))
            }
            Task::AddRiversAndLakes => {
                if point.lake {
                    Rgb([40, 110, 210])
                } else if point.river {
                    Rgb(blend(features_colour(point).0, [120, 180, 230], 0.5))
                } else {
                    features_colour(point)
                }
            }
            Task::ChooseBiomes => match point.biome {
                Some(biome) => Rgb(biome_colour(biome)),
                None => Rgb([255, 0, 255]),
            },
            Task::AnnotateDistanceToDeepOcean => {
                if point.is_deep_ocean() {
                    Rgb([20, 35, 90])
                } else {
                    distance_colour(
                        point.distance_to_deep_ocean,
                        [120, 190, 235],
                        [235, 235, 225],
                    )
                }
            }
        };
        img.put_pixel(x as u32, z as u32, color);
    }
    if task == Task::AddRiversAndLakes {
        draw_rivers(img, region, origin_x, origin_z);
    }
}

/// Draws each river segment as a line, thicker where the river is wider.
fn draw_rivers(img: &mut RgbImage, region: &Region, origin_x: i32, origin_z: i32) {
    for edge in &region.rivers {
        let (x0, z0) = (
            edge.source.x - origin_x as f64,
            edge.source.z - origin_z as f64,
        );
        let (x1, z1) = (
            edge.drain.x - origin_x as f64,
            edge.drain.z - origin_z as f64,
        );
        let steps = ((x1 - x0).abs().max((z1 - z0).abs()) * 2.0).ceil().max(1.0) as i32;
        let thick = edge.width >= 16;
        for s in 0..=steps {
            let t = s as f64 / steps as f64;
            let (x, z) = ((x0 + (x1 - x0) * t) as i32, (z0 + (z1 - z0) * t) as i32);
            for (dx, dz) in if thick {
                &[(0, 0), (1, 0), (0, 1), (1, 1)][..]
            } else {
                &[(0, 0)][..]
            } {
                let (px, pz) = (x + dx, z + dz);
                if px >= 0 && pz >= 0 && (px as u32) < img.width() && (pz as u32) < img.height() {
                    img.put_pixel(px as u32, pz as u32, Rgb([25, 60, 160]));
                }
            }
        }
    }
}

/// Climate views, drawn over a dimmed ocean so coastlines stay visible.
fn climate_colour(point: &worldgen::region::Point, view: &str) -> Rgb<u8> {
    let colour = match view {
        // Deep blue (-25 C) through white (5 C) to red (35 C).
        "temperature" => {
            let t = ((point.temperature + 25.0) / 60.0).clamp(0.0, 1.0) as f64;
            if t < 0.5 {
                blend([40, 70, 200], [245, 245, 245], t * 2.0)
            } else {
                blend([245, 245, 245], [210, 40, 30], (t - 0.5) * 2.0)
            }
        }
        // Sand (dry) through green to deep blue-green (wet).
        "rainfall" => {
            let t = (point.rainfall / 500.0).clamp(0.0, 1.0) as f64;
            if t < 0.5 {
                blend([225, 200, 130], [90, 170, 70], t * 2.0)
            } else {
                blend([90, 170, 70], [20, 90, 110], (t - 0.5) * 2.0)
            }
        }
        // Purple (wet winters) through grey (even) to orange (wet summers).
        _ => {
            let t = ((point.rainfall_variance + 1.0) / 2.0).clamp(0.0, 1.0) as f64;
            if t < 0.5 {
                blend([130, 70, 180], [200, 200, 200], t * 2.0)
            } else {
                blend([200, 200, 200], [230, 130, 30], (t - 0.5) * 2.0)
            }
        }
    };
    if point.is_land() {
        Rgb(colour)
    } else {
        Rgb(colour.map(|c| (c as f64 * 0.6) as u8))
    }
}

/// A colour per biome, grouped by family so the map reads at a glance.
fn biome_colour(biome: Biome) -> [u8; 3] {
    use Biome::*;
    match biome {
        // Water
        DeepOcean | DeepOceanTrench => [20, 40, 110],
        DeepOceanAtolls => [30, 70, 140],
        Ocean => [50, 100, 180],
        OceanAtolls => [60, 140, 200],
        OceanRidge => [70, 120, 190],
        OceanReef => [90, 210, 200],
        OceanicVolcanicArc => [150, 90, 140],
        Lake
        | River
        | MountainLake
        | VolcanicMountainLake
        | OldMountainLake
        | OceanicMountainLake
        | VolcanicOceanicMountainLake
        | PlateauLake
        | RiftLake
        | MeltwaterLake
        | SubglacialLake
        | TowerKarstLake
        | TowerKarstBay => [70, 150, 220],
        // Ice and post-glacial
        IceSheet | IceSheetTuyas | IceSheetOceanic | IceSheetShore | IceSheetEdge
        | IceSheetTuyasEdge => [240, 245, 250],
        IceSheetMountains
        | IceSheetOceanicMountains
        | IceSheetVolcanicMountains
        | IceSheetVolcanicOceanicMountains
        | IceSheetShieldVolcano
        | IceSheetOceanicMountainsEdge
        | IceSheetMountainsEdge => [205, 215, 230],
        GlaciatedMountains
        | GlaciatedOceanicMountains
        | GlaciatedVolcanicMountains
        | GlaciatedVolcanicOceanicMountains
        | GlaciatedShieldVolcano => [170, 180, 200],
        GlaciallyCarvedMountains
        | GlaciallyCarvedOceanicMountains
        | GlaciallyCarvedVolcanicMountains
        | GlaciallyCarvedVolcanicOceanicMountains => [140, 145, 160],
        Drumlins | Tuyas | KnobAndKettle => [150, 175, 140],
        PatternedGround | InvertedPatternedGround | StoneCircles => [175, 180, 165],
        // Mountains
        Mountains | CollisionalMountains | OldMountains => [110, 95, 80],
        OceanicMountains => [125, 120, 95],
        VolcanicMountains | VolcanicOceanicMountains | VolcanicMountainIslands | VolcanicIsland => {
            [140, 60, 45]
        }
        ActiveShieldVolcano => [230, 50, 20],
        DormantShieldVolcano => [200, 90, 40],
        ExtinctShieldVolcano | AncientShieldVolcano => [150, 100, 70],
        SunkenShieldVolcano | ShieldVolcanoShore | OldShieldVolcanoShore => [120, 110, 170],
        // Dry
        DuneSea | GrassyDunes | CoastalDunes => [235, 210, 140],
        SaltFlats | MudFlats => [230, 225, 205],
        Mesas | Buttes | Hoodoos | Badlands => [200, 120, 70],
        WhorledCanyons | StairStepCanyons | RockyPlateau => [180, 140, 90],
        // Temperate land
        Plains => [130, 185, 90],
        Lowlands | SaltMarsh | TidalFlats | RiverValley => [90, 160, 110],
        Hills | RollingHills => [105, 160, 70],
        Highlands => [150, 160, 90],
        Plateau | PlateauWide => [170, 160, 110],
        Canyons | LowCanyons => [165, 130, 95],
        RiftValley => [110, 140, 60],
        GuanoIsland => [220, 220, 180],
        // Shores and karst (not placed yet)
        _ => [255, 0, 255],
    }
}

fn blend(a: [u8; 3], b: [u8; 3], t: f64) -> [u8; 3] {
    [0, 1, 2].map(|i| (a[i] as f64 + (b[i] as f64 - a[i] as f64) * t) as u8)
}

/// Blends from `near` to `far` over 40 steps, with a darker contour every 5 steps.
/// Unreached points (`u8::MAX`) are magenta.
fn distance_colour(distance: u8, near: [u8; 3], far: [u8; 3]) -> Rgb<u8> {
    if distance == u8::MAX {
        return Rgb([255, 0, 255]);
    }
    let t = (distance as f64 / 40.0).min(1.0);
    let shade = if distance.is_multiple_of(5) { 0.8 } else { 1.0 };
    Rgb([0, 1, 2].map(|i| ((near[i] as f64 + (far[i] as f64 - near[i] as f64) * t) * shade) as u8))
}

/// Terrain with mountains, volcanic arcs and barrier islands drawn on top.
fn features_colour(point: &worldgen::region::Point) -> Rgb<u8> {
    if point.barrier_island {
        Rgb([240, 225, 150]) // sand
    } else if point.mountain && point.volcanic {
        Rgb([150, 55, 40])
    } else if point.coastal_mountain {
        Rgb([150, 135, 110])
    } else if point.mountain {
        Rgb([105, 90, 75])
    } else if point.volcanic {
        Rgb([200, 110, 160]) // volcanic reef
    } else {
        terrain_colour(point.terrain)
    }
}

fn terrain_colour(terrain: Terrain) -> Rgb<u8> {
    match terrain {
        Terrain::Land => Rgb([96, 160, 72]),
        Terrain::Ocean(Ocean::Shelf) => Rgb([120, 180, 230]),
        Terrain::Ocean(Ocean::Ridge) => Rgb([70, 130, 200]),
        Terrain::Ocean(Ocean::AbyssalPlain) => Rgb([35, 70, 150]),
        Terrain::Ocean(Ocean::Trench) => Rgb([15, 25, 70]),
        Terrain::Ocean(Ocean::Reef) => Rgb([100, 220, 200]),
        Terrain::Unset => Rgb([255, 0, 255]),
    }
}

/// A line from the plate's feature point in the direction it's moving, with a dot at the centre.
fn draw_velocity_arrow(img: &mut RgbImage, cell: &Cell, origin_x: i32, origin_z: i32) {
    let (cx, cz) = (
        cell.centre.0 - origin_x as f64,
        cell.centre.1 - origin_z as f64,
    );
    let (vx, vz) = plate_velocity(cell);
    let length = 30.0;
    let mut put = |x: f64, z: f64| {
        let (x, z) = (x.round() as i32, z.round() as i32);
        if x >= 0 && z >= 0 && (x as u32) < img.width() && (z as u32) < img.height() {
            img.put_pixel(x as u32, z as u32, Rgb([20, 20, 20]));
        }
    };
    for step in 0..=60 {
        let t = step as f64 / 60.0 * length;
        put(cx + vx * t, cz + vz * t);
    }
    for dx in -2..=2 {
        for dz in -2..=2 {
            put(cx + dx as f64, cz + dz as f64);
        }
    }
}

fn hsv(hue_deg: u32, s: f64, v: f64) -> Rgb<u8> {
    let h = hue_deg as f64 / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let to_u8 = |f: f64| ((f + m) * 255.0) as u8;
    Rgb([to_u8(r), to_u8(g), to_u8(b)])
}
