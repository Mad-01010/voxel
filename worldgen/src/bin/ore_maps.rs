//! Draws where the ores are, to check the veins by eye.
//!
//! `cargo run --release -p worldgen --bin ore_maps -- [seed] [width_in_blocks] [z]`
//!
//! Writes `ores_slice.png`: a vertical slice through the real generated world along one
//! line of z (default 8), from the bottom of the world up to y = 200, one pixel per
//! block. Rock is drawn dim, so the ores stand out: each metal its own bright colour,
//! minerals white, coal black, dikes (granite, diorite and gabbro) a little lighter
//! than other rock, gravel pockets speckled, and air and water dark blue.
//!
//! Default width 1024, centred on x = 0. Also prints how many blocks of each ore the
//! slice has.

use std::collections::BTreeMap;

use image::{Rgb, RgbImage};
use worldgen::{
    fill::{ChunkGenerator, MIN_Y, TerrainBlock as T},
    ore::{Metal, Ore},
    rock::{Rock, RockForm},
};

/// A colour per metal, as distinct as possible.
fn metal_colour(metal: Metal) -> [u8; 3] {
    use Metal::*;
    match metal {
        NativeCopper => [255, 120, 40],
        NativeGold => [255, 215, 0],
        NativeSilver => [200, 220, 255],
        Hematite => [200, 30, 30],
        Cassiterite => [140, 90, 50],
        Bismuthinite => [120, 255, 200],
        Garnierite => [60, 200, 60],
        Malachite => [0, 160, 110],
        Magnetite => [90, 90, 120],
        Limonite => [220, 170, 60],
        Sphalerite => [255, 100, 200],
        Tetrahedrite => [150, 150, 255],
    }
}

fn colour(block: T) -> [u8; 3] {
    match block {
        T::Air | T::Water(_) => [10, 15, 40],
        T::BituminousCoal | T::Lignite => [0, 0, 0],
        T::Rock(_, RockForm::Ore(Ore::Graded(metal, _))) => metal_colour(metal),
        T::Rock(_, RockForm::Ore(Ore::Mineral(_))) => [255, 255, 255],
        T::Rock(_, RockForm::Gravel) => [110, 100, 95],
        T::Rock(Rock::Granite | Rock::Diorite | Rock::Gabbro, RockForm::Raw) => [85, 80, 80],
        T::Rock(_, RockForm::Raw) => [55, 55, 55],
        _ => [70, 90, 60],
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let seed: u32 = args
        .next()
        .map_or(42, |s| s.parse().expect("seed must be a number"));
    let width: i32 = args
        .next()
        .map_or(1024, |s| s.parse().expect("width must be a number"));
    let z: i32 = args
        .next()
        .map_or(8, |s| s.parse().expect("z must be a number"));
    const TOP: i32 = 200;

    let generator = ChunkGenerator::new(seed);
    let half = width / 2;
    let height = (TOP - MIN_Y + 1) as u32;
    let mut image = RgbImage::new(width as u32, height);
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let (chunk_z, lz) = (z.div_euclid(16), z.rem_euclid(16) as usize);
    for chunk_x in (-half).div_euclid(16)..=(half - 1).div_euclid(16) {
        let chunk = generator.generate_proto(chunk_x, chunk_z);
        for lx in 0..16 {
            let x = chunk_x * 16 + lx;
            if !(-half..half).contains(&x) {
                continue;
            }
            for y in MIN_Y..=TOP {
                let block = chunk.get(lx as usize, (y - MIN_Y) as usize, lz);
                let name = match block {
                    T::Rock(_, RockForm::Ore(ore)) => Some(ore.name()),
                    T::BituminousCoal => Some("bituminous_coal".into()),
                    T::Lignite => Some("lignite".into()),
                    _ => None,
                };
                if let Some(name) = name {
                    *counts.entry(name).or_default() += 1;
                }
                image.put_pixel((x + half) as u32, (TOP - y) as u32, Rgb(colour(block)));
            }
        }
    }
    image
        .save("ores_slice.png")
        .expect("couldn't write the image");
    eprintln!("wrote ores_slice.png");
    for (name, n) in counts {
        eprintln!("{name:>22} {n}");
    }
}
