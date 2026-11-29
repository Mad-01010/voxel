//! Draws kernel blending: each block column coloured by the mix of its biome weights,
//! next to the unblended biome of each column, so you can see where biomes fade into
//! each other and where they stay sharp.
//!
//! `cargo run --release --bin blend_maps -- [seed] [size_in_blocks]`
//!
//! Writes two PNGs centred on the origin, one pixel per block:
//! - `blend_biomes.png`: each column's biome from the layer stack, unblended
//! - `blend_weights.png`: each column's biome colours mixed by its blended weights

use std::sync::Arc;

use image::{Rgb, RgbImage};
use worldgen::{
    blend::{BLEND_REACH, CHUNK_WIDTH, blend_chunk},
    colour::biome_colour,
    layer::{biome_stack, block_to_quart},
    region::RegionGenerator,
};

fn main() {
    let mut args = std::env::args().skip(1);
    let seed: u32 = args
        .next()
        .map_or(42, |s| s.parse().expect("seed must be a number"));
    let size: i32 = args
        .next()
        .map_or(2048, |s| s.parse().expect("size must be a number"));
    let size = size / CHUNK_WIDTH * CHUNK_WIDTH; // whole chunks
    let first = -size / 2;

    let generator = Arc::new(RegionGenerator::new(seed));
    let stack = biome_stack(generator, seed as u64);

    // One biome area for the whole map plus the blend's reach, rather than one per
    // chunk: the blend reads well outside each chunk, so neighbours share most of it.
    let started = std::time::Instant::now();
    let q0 = block_to_quart(first - BLEND_REACH);
    let q1 = block_to_quart(first + size + CHUNK_WIDTH + BLEND_REACH);
    let width = (q1 - q0 + 1) as usize;
    let area = stack.area(q0, q0, width, width);
    let biome_at = |x: i32, z: i32| area.get(block_to_quart(x), block_to_quart(z));
    println!("biomes in {:.2?}", started.elapsed());

    let started = std::time::Instant::now();
    let mut biomes = RgbImage::new(size as u32, size as u32);
    let mut blended = RgbImage::new(size as u32, size as u32);
    for cz in (first..first + size).step_by(CHUNK_WIDTH as usize) {
        for cx in (first..first + size).step_by(CHUNK_WIDTH as usize) {
            let blend = blend_chunk(biome_at, cx, cz);
            for lz in 0..CHUNK_WIDTH {
                for lx in 0..CHUNK_WIDTH {
                    let (px, pz) = ((cx + lx - first) as u32, (cz + lz - first) as u32);
                    biomes.put_pixel(px, pz, Rgb(biome_colour(biome_at(cx + lx, cz + lz))));

                    let mut rgb = [0.0; 3];
                    for (biome, weight) in blend.column(lx, lz).iter() {
                        for (c, v) in rgb.iter_mut().zip(biome_colour(biome)) {
                            *c += weight * v as f64;
                        }
                    }
                    blended.put_pixel(px, pz, Rgb(rgb.map(|c| c.round().clamp(0.0, 255.0) as u8)));
                }
            }
        }
    }
    println!(
        "blended {} chunks in {:.2?}",
        (size / CHUNK_WIDTH).pow(2),
        started.elapsed()
    );

    biomes
        .save("blend_biomes.png")
        .expect("save blend_biomes.png");
    blended
        .save("blend_weights.png")
        .expect("save blend_weights.png");
    println!("wrote blend_biomes.png and blend_weights.png");
}
