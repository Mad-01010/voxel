//! Draws the rock layers, to check them by eye.
//!
//! `cargo run --release -p worldgen --bin rock_maps -- [seed] [size_in_blocks]`
//!
//! Writes:
//! - `rocks_layer0.png`, `rocks_layer1.png`, `rocks_layer2.png`: the rock map seen from
//!   above, coloured by the rock each point has in its top, second and third layer
//!   (without the skew). Centred on the origin, one pixel per block. Shows the blobs and
//!   their wiggly borders, and how the regions change rock as you go down.
//! - `rocks_slice.png`: a vertical slice through the world along z = 0, as if every
//!   column's surface were at sea level: the rock at every block from y = 63 down to the
//!   bottom of the world. Shows the layers, their changing thickness and the lean of
//!   the borders between rock regions. Drawn 2 pixels per block so it's not too flat.
//!
//! Default size 1024. Also prints how many blocks of each rock the slice has.

use std::{collections::HashMap, sync::Arc};

use image::{Rgb, RgbImage};
use worldgen::{
    fill::MIN_Y,
    region::RegionGenerator,
    rock::Rock,
    rock_layers::{ChunkRocks, RockNoises, rock_stack, sample_at_layer},
};

/// A flat colour per rock, roughly the colour of its texture, nudged apart so
/// neighbouring rocks are easy to tell apart.
fn colour(rock: Rock) -> [u8; 3] {
    use Rock::*;
    match rock {
        Andesite => [140, 140, 140],
        Basalt => [50, 50, 55],
        Chalk => [240, 240, 230],
        Chert => [160, 110, 80],
        Claystone => [180, 120, 90],
        Conglomerate => [170, 150, 120],
        Dacite => [190, 190, 195],
        Diorite => [215, 215, 210],
        Dolomite => [120, 125, 140],
        Gabbro => [70, 75, 70],
        Gneiss => [125, 115, 100],
        Granite => [175, 130, 115],
        Limestone => [215, 200, 150],
        Marble => [250, 250, 255],
        Phyllite => [110, 125, 135],
        Quartzite => [230, 215, 205],
        Rhyolite => [160, 120, 130],
        Schist => [100, 130, 100],
        Shale => [85, 85, 95],
        Slate => [80, 95, 110],
        Tuff => [120, 130, 90],
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let seed: u32 = args
        .next()
        .map_or(42, |s| s.parse().expect("seed must be a number"));
    let size: i32 = args
        .next()
        .map_or(1024, |s| s.parse().expect("size must be a number"));
    let half = size / 2;

    let regions = Arc::new(RegionGenerator::new(seed));
    let stack = rock_stack(regions, seed as u64);
    let noises = RockNoises::new(seed as u64);

    // ---- from above ----
    let area = stack.area(-half, -half, size as usize, size as usize);
    for layer in 0..3 {
        let mut image = RgbImage::new(size as u32, size as u32);
        for (px, pz, pixel) in image.enumerate_pixels_mut() {
            let point = area.get(px as i32 - half, pz as i32 - half);
            *pixel = Rgb(colour(sample_at_layer(point, layer)));
        }
        let name = format!("rocks_layer{layer}.png");
        image.save(&name).expect("couldn't write the image");
        eprintln!("wrote {name}");
    }

    // ---- the slice ----
    const SURFACE: i32 = 63;
    const SCALE: u32 = 2;
    let depth = (SURFACE - MIN_Y + 1) as u32;
    let mut image = RgbImage::new(size as u32, depth * SCALE);
    let mut counts: HashMap<Rock, usize> = HashMap::new();
    let first_chunk = (-half).div_euclid(16);
    let last_chunk = (half - 1).div_euclid(16);
    for chunk_x in first_chunk..=last_chunk {
        let rocks = ChunkRocks::gather(stack.as_ref(), &noises, chunk_x * 16, 0);
        for lx in 0..16 {
            let x = chunk_x * 16 + lx;
            if !(-half..half).contains(&x) {
                continue;
            }
            let column = rocks.column(x, 0, SURFACE);
            for y in MIN_Y..=SURFACE {
                let rock = column.rock_at(y);
                *counts.entry(rock).or_default() += 1;
                let (px, py) = ((x + half) as u32, (SURFACE - y) as u32 * SCALE);
                for dy in 0..SCALE {
                    image.put_pixel(px, py + dy, Rgb(colour(rock)));
                }
            }
        }
    }
    image
        .save("rocks_slice.png")
        .expect("couldn't write the image");
    eprintln!("wrote rocks_slice.png");

    let mut counts: Vec<(Rock, usize)> = counts.into_iter().collect();
    counts.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    let total: usize = counts.iter().map(|&(_, n)| n).sum();
    for (rock, n) in counts {
        eprintln!(
            "{:>13} {:5.1}%",
            rock.name(),
            100.0 * n as f64 / total as f64
        );
    }
}
