//! Renders debug PNGs of the cellular noise, in the spirit of TFC's `RegionGeneratorTests`.
//!
//! Usage: cargo run --release --bin voronoi_maps -- [seed] [jitter] [search_radius]
//! Output goes to ./out/

use image::{Rgb, RgbImage};
use worldgen::cellular::{Cell, Cellular2D};

const WIDTH: u32 = 680;
const HEIGHT: u32 = 400;
const CELL_SIZE: f64 = 80.0;

fn main() {
    let mut args = std::env::args().skip(1);
    let seed: u32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1337);
    let jitter: f64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(0.437);
    let radius: i32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(2);

    let noise = Cellular2D::new(seed)
        .with_jitter(jitter)
        .with_cell_size(CELL_SIZE)
        .with_search_radius(radius);

    std::fs::create_dir_all("out").expect("create out/");

    draw("out/cells.png", &noise, |c| hsv(c.hash % 360, 0.38, 0.85));
    draw("out/f1.png", &noise, |c| gray(c.f1 / 0.9));
    draw("out/edges.png", &noise, |c| gray(c.edge_distance() / 0.5));

    println!(
        "seed {seed}, jitter {jitter}, search radius {radius} -> out/cells.png, out/f1.png, out/edges.png"
    );
}

fn draw(path: &str, noise: &Cellular2D, color: impl Fn(&Cell) -> Rgb<u8>) {
    let mut img = RgbImage::new(WIDTH, HEIGHT);
    for (px, pz, pixel) in img.enumerate_pixels_mut() {
        // Sample the centre of each pixel.
        let cell = noise.cell(px as f64 + 0.5, pz as f64 + 0.5);
        *pixel = color(&cell);
    }
    overlay_points(&mut img, noise);
    img.save(path).expect("save png");
}

/// Draws each grid square's feature point as a small dark dot.
fn overlay_points(img: &mut RgbImage, noise: &Cellular2D) {
    let squares_x = (WIDTH as f64 / noise.cell_size()).ceil() as i32;
    let squares_z = (HEIGHT as f64 / noise.cell_size()).ceil() as i32;
    for xi in -1..=squares_x + 1 {
        for zi in -1..=squares_z + 1 {
            let (gx, gz, _) = noise.feature_point(xi, zi);
            let (cx, cz) = (
                (gx * noise.cell_size()) as i32,
                (gz * noise.cell_size()) as i32,
            );
            for dx in -2..=2 {
                for dz in -2..=2 {
                    let (x, z) = (cx + dx, cz + dz);
                    if dx * dx + dz * dz <= 4
                        && x >= 0
                        && z >= 0
                        && (x as u32) < WIDTH
                        && (z as u32) < HEIGHT
                    {
                        img.put_pixel(x as u32, z as u32, Rgb([25, 25, 25]));
                    }
                }
            }
        }
    }
}

fn gray(t: f64) -> Rgb<u8> {
    let v = (t.clamp(0.0, 1.0) * 230.0 + 15.0) as u8;
    Rgb([v, v, v])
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
