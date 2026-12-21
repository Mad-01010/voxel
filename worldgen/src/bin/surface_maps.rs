//! Draws the world from above, coloured by each column's top block: what you'd see flying
//! over it, before textures. Water is drawn as a blue tint over whatever is under it, so
//! sea floors and river beds show through.
//!
//! `cargo run --release -p worldgen --bin surface_maps -- [seed] [size_in_blocks] [step]`
//!
//! Centred on the origin. `step` samples one column every that many blocks (default 4),
//! so big maps stay quick: 4096 blocks at step 4 is a 1024-pixel image. Writes
//! `surface.png`.

use image::{Rgb, RgbImage};
use worldgen::{
    blend::CHUNK_WIDTH,
    fill::{ChunkGenerator, MIN_Y, TerrainBlock as T, WORLD_HEIGHT},
    rock::RockForm,
};

/// A flat colour per block, roughly what its texture looks like from afar.
fn colour(block: T) -> [u8; 3] {
    match block {
        T::Air => [255, 0, 255],
        T::Stone => [130, 130, 130],
        T::Soil(block, _) if block.is_grassy() => [90, 150, 60],
        T::Soil(worldgen::soil::SoilBlock::CoarseDirt, _) => [135, 110, 85],
        T::Soil(worldgen::soil::SoilBlock::Clay, _) => [150, 150, 165],
        T::Soil(worldgen::soil::SoilBlock::Mud, _) => [80, 65, 50],
        // Brown needles and leaf litter.
        T::Soil(worldgen::soil::SoilBlock::Duff | worldgen::soil::SoilBlock::ClayDuff, _) => {
            [105, 80, 50]
        }
        T::Soil(..) => [120, 90, 60],
        T::PeatGrass => [60, 110, 45],
        T::Kaolin(worldgen::soil::Kaolin::Grass) => [95, 155, 65],
        T::Kaolin(_) => [225, 170, 160],
        T::Peat => [55, 40, 30],
        T::PowderSnow => [235, 240, 250],
        T::Sand => [220, 200, 140],
        T::Gravel => [150, 140, 135],
        T::Water(worldgen::fluid::Fluid::Spring) => [90, 200, 210],
        T::Water(_) => [50, 100, 200],
        T::Lava => [255, 140, 20],
        T::Snow => [245, 245, 250],
        T::Ice => [170, 210, 240],
        T::Bamboo(..) => [120, 160, 60],
        T::HydrothermalVent => [70, 60, 60],
        T::SeaIce => [205, 225, 245],
        T::YellowSand => [230, 210, 120],
        T::RedSand => [200, 110, 60],
        T::BrownSand => [160, 120, 80],
        T::WhiteSand => [245, 240, 225],
        T::PinkSand => [240, 170, 180],
        T::BlackSand => [40, 40, 45],
        T::GreenSand => [90, 130, 90],
        T::YellowSandstone => [210, 190, 110],
        T::RedSandstone => [180, 100, 55],
        T::BrownSandstone => [145, 110, 75],
        T::WhiteSandstone => [225, 220, 205],
        T::PinkSandstone => [220, 155, 165],
        T::BlackSandstone => [35, 35, 40],
        T::GreenSandstone => [80, 115, 80],
        T::DryMud => [150, 120, 90],
        T::SaltedEarth => [235, 235, 235],
        T::Rock(_, RockForm::Raw | RockForm::Hardened) => [125, 120, 115],
        T::Rock(_, RockForm::Gravel) => [150, 140, 135],
        T::Rock(_, RockForm::Magma) => [190, 60, 20],
        T::Rock(_, RockForm::Cobble) => [105, 100, 95],
        T::Rock(_, RockForm::MossyCobble) => [85, 110, 75],
        T::Rock(_, RockForm::Deposit(_)) => [170, 130, 90],
        T::Rock(_, RockForm::Ore(_)) => [180, 120, 60],
        T::Rock(_, RockForm::Spike(_) | RockForm::Loose(_) | RockForm::MossyLoose(_)) => {
            [128, 128, 128]
        }
        T::Calcite(_) => [235, 235, 225],
        T::Icicle(_) => [200, 225, 255],
        T::Wood(_, worldgen::wood::WoodPart::Leaves) => [40, 110, 30],
        T::Wood(..) => [100, 70, 40],
        T::FallenLeaves(..) => [150, 100, 40],
        T::Stick(_) | T::Pinecone => [110, 80, 50],
        T::ShortGrass(..) => [90, 150, 60],
        T::Plant(_) | T::TallPlant(..) => [200, 120, 170],
        T::Crop(..) => [210, 190, 90],
        T::BerryBush(..) | T::Cane(..) => [120, 40, 90],
        T::FruitBranch(..) | T::FruitLeaves(_) | T::Banana(_) => [230, 120, 160],
        T::ColumnPlant(..) | T::Vines(_) => [60, 140, 60],
        T::Saguaro(_) | T::SaguaroFruit => [90, 150, 70],
        T::Krummholz(..) => [55, 85, 50],
        T::TreeRoots => [80, 64, 40],
        T::Kelp(..) | T::GiantKelp(_) | T::GiantKelpFlower(..) => [60, 90, 40],
        T::Creeping(..) | T::Rotatable(..) => [200, 90, 120],
        T::Groundcover(_) => [190, 170, 140],
        T::CoralBlock(_) | T::Coral(..) => [240, 110, 140],
        // Bright, so the few there are stand out.
        T::SmallOre(_) => [255, 0, 220],
        T::BituminousCoal => [30, 30, 30],
        T::Lignite => [70, 55, 40],
    }
}

/// Blends a colour towards deep blue, for ground under water.
fn under_water(c: [u8; 3]) -> [u8; 3] {
    let tint = [30.0, 50.0, 110.0];
    std::array::from_fn(|i| (c[i] as f32 * 0.4 + tint[i]) as u8)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let seed: u32 = args
        .next()
        .map_or(42, |s| s.parse().expect("seed must be a number"));
    let size: i32 = args
        .next()
        .map_or(4096, |s| s.parse().expect("size must be a number"));
    let step: i32 = args
        .next()
        .map_or(4, |s| s.parse().expect("step must be a number"));
    assert!(
        step >= 1 && CHUNK_WIDTH % step == 0,
        "step must divide {CHUNK_WIDTH}"
    );

    let chunks = size / CHUNK_WIDTH;
    let first = -chunks / 2;
    let per_chunk = CHUNK_WIDTH / step;
    let pixels = (chunks * per_chunk) as u32;

    let generator = ChunkGenerator::new(seed);
    let started = std::time::Instant::now();
    let mut image = RgbImage::new(pixels, pixels);
    for cz in 0..chunks {
        for cx in 0..chunks {
            let chunk = generator.generate_proto(first + cx, first + cz);
            for pz in 0..per_chunk {
                for px in 0..per_chunk {
                    let (x, z) = ((px * step) as usize, (pz * step) as usize);
                    let top = (chunk.height(x, z) - MIN_Y) as usize;
                    let mut c = colour(chunk.get(x, top, z));
                    if top + 1 < WORLD_HEIGHT && chunk.get(x, top + 1, z).is_water() {
                        c = under_water(c);
                    }
                    image.put_pixel(
                        (cx * per_chunk + px) as u32,
                        (cz * per_chunk + pz) as u32,
                        Rgb(c),
                    );
                }
            }
        }
    }
    println!("{chunks}x{chunks} chunks in {:.2?}", started.elapsed());
    image.save("surface.png").expect("save surface.png");
    println!("wrote surface.png");
}
