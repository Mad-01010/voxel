//! Draws the terrain height: what the world's surface will look like, with shores, the
//! tide clamp and rivers, before caves.
//!
//! `cargo run --release --bin height_maps -- [seed] [size_in_blocks]`
//!
//! Writes `heights.png`, centred on the origin, one pixel per block column: water
//! shaded by depth, land coloured by height (green lowland, brown hills, grey rock,
//! white peaks), with hill shading lit from the north-west so slopes read as 3D.

use std::sync::Arc;

use image::{Rgb, RgbImage};
use worldgen::{
    biome_noise::SEA_LEVEL,
    blend::{BLEND_REACH, CHUNK_WIDTH, blend_chunk},
    height::BiomeHeights,
    layer::{biome_stack, block_to_quart},
    region::RegionGenerator,
    river_carve::{ChunkRivers, RiverNoises},
    shore::{ShoreNoises, sample_column},
};

/// Colour for a surface height, before shading.
fn height_colour(height: f64) -> [f64; 3] {
    // (height, colour) stops, blended linearly between.
    const LAND: [(f64, [f64; 3]); 6] = [
        (SEA_LEVEL, [200.0, 190.0, 140.0]),     // beach
        (SEA_LEVEL + 4.0, [95.0, 150.0, 70.0]), // lowland green
        (SEA_LEVEL + 30.0, [130.0, 150.0, 80.0]),
        (SEA_LEVEL + 60.0, [140.0, 115.0, 80.0]), // brown hills
        (SEA_LEVEL + 110.0, [130.0, 125.0, 120.0]), // grey rock
        (SEA_LEVEL + 170.0, [245.0, 245.0, 250.0]), // snow
    ];
    if height < SEA_LEVEL {
        let depth = ((SEA_LEVEL - height) / 50.0).clamp(0.0, 1.0);
        return [
            70.0 - 50.0 * depth,
            140.0 - 100.0 * depth,
            210.0 - 90.0 * depth,
        ];
    }
    for pair in LAND.windows(2) {
        let ((h0, c0), (h1, c1)) = (pair[0], pair[1]);
        if height <= h1 {
            let t = (height - h0) / (h1 - h0);
            return std::array::from_fn(|i| c0[i] + t * (c1[i] - c0[i]));
        }
    }
    LAND[LAND.len() - 1].1
}

fn main() {
    let mut args = std::env::args().skip(1);
    let seed: u32 = args
        .next()
        .map_or(42, |s| s.parse().expect("seed must be a number"));
    let size: i32 = args
        .next()
        .map_or(2048, |s| s.parse().expect("size must be a number"));
    let size = size / CHUNK_WIDTH * CHUNK_WIDTH;
    let first = -size / 2;

    let generator = Arc::new(RegionGenerator::new(seed));
    let stack = biome_stack(Arc::clone(&generator), seed as u64);
    let heights = BiomeHeights::new(seed as u64);
    let shores = ShoreNoises::new(seed as u64);
    let river_noises = RiverNoises::new(seed as u64);

    let started = std::time::Instant::now();
    let q0 = block_to_quart(first - BLEND_REACH);
    let q1 = block_to_quart(first + size + CHUNK_WIDTH + BLEND_REACH);
    let area = stack.area(q0, q0, (q1 - q0 + 1) as usize, (q1 - q0 + 1) as usize);
    let biome_at = |x: i32, z: i32| area.get(block_to_quart(x), block_to_quart(z));

    let n = size as usize;
    let mut height = vec![0.0; n * n];
    for cz in (first..first + size).step_by(CHUNK_WIDTH as usize) {
        for cx in (first..first + size).step_by(CHUNK_WIDTH as usize) {
            let blend = blend_chunk(biome_at, cx, cz);
            let rivers = ChunkRivers::gather(&generator, seed as u64, cx, cz);
            for lz in 0..CHUNK_WIDTH {
                for lx in 0..CHUNK_WIDTH {
                    let (x, z) = (cx + lx, cz + lz);
                    let weights = blend.column(lx, lz);
                    let biome_height = |b| heights.noise(b).get(x as f64, z as f64);
                    let mut h = sample_column(&weights, biome_height, &shores, x, z).height;
                    if let Some(info) = rivers.info_at(x, z) {
                        h = river_noises.blend(&weights, &info, x, z, h);
                    }
                    height[(x - first) as usize + n * (z - first) as usize] = h;
                }
            }
        }
    }
    let (lo, hi) = height
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), &h| (lo.min(h), hi.max(h)));
    println!(
        "{n}x{n} columns in {:.2?}, heights {lo:.0}..{hi:.0}",
        started.elapsed()
    );

    let mut image = RgbImage::new(n as u32, n as u32);
    let at = |x: usize, z: usize| height[x.min(n - 1) + n * z.min(n - 1)];
    for z in 0..n {
        for x in 0..n {
            let h = at(x, z);
            // Hill shading: brighter on slopes facing the light (north-west), darker
            // facing away. Water stays flat.
            let shade = if h < SEA_LEVEL {
                1.0
            } else {
                let (dx, dz) = (
                    at(x + 1, z) - at(x.saturating_sub(1), z),
                    at(x, z + 1) - at(x, z.saturating_sub(1)),
                );
                (1.0 - 0.08 * (dx + dz)).clamp(0.55, 1.35)
            };
            let colour = height_colour(h).map(|c| (c * shade).round().clamp(0.0, 255.0) as u8);
            image.put_pixel(x as u32, z as u32, Rgb(colour));
        }
    }
    image.save("heights.png").expect("save heights.png");
    println!("wrote heights.png");
}
