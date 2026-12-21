//! Geodes (TFC's `geode`, the last thing in its list of veins, which is Minecraft's geode
//! feature with TFC's rocks): hollow balls of quartzite with amethyst in their lining and a
//! shell of basalt round them, usually cracked open on one side, deep underground.
//!
//! A geode is three or four points close together, and a field that adds up how near a
//! block is to each of them. Where the field is strongest is the hollow; going out from
//! there it passes through the lining (3 blocks in 10 of it amethyst ore), a layer of plain
//! quartzite and the shell, until it's too weak and the rock outside is left alone. A
//! second field round three more points, off to one side, cuts the crack: a wedge of air
//! right through every layer.
//!
//! Minecraft's code isn't open source, so this is written from how its geodes work and the
//! defaults of its settings, which is all TFC's config leaves to it.
//!
//! Departures: TFC's layers are hardened basalt and quartzite, which look like the raw
//! rock and aren't blocks of their own here; the noise that roughens the layers is our own;
//! and past the chunk's edge a geode can't tell there's a cave in the way.
//!
//! Depends on placements and the rocks only. Must not depend on the engine.

use crate::{
    features::{Condition, Ground, Placement, Placements, Step},
    fill::TerrainBlock,
    noise::OpenSimplex2D,
    ore::{Mineral, Ore},
    placement::feature_rng,
    rng::Rng,
    rock::{Rock, RockForm},
};

/// One chunk in this many tries a geode.
const RARITY: u32 = 50;
/// The heights its middle can be at (TFC y).
const HEIGHTS: std::ops::RangeInclusive<i32> = -48..=30;
/// How far from its middle any block of it can be, on each axis (`min_gen_offset` and
/// `max_gen_offset`).
const REACH: i32 = 16;
/// How thick each layer is, from the middle out: the hollow, the lining, the plain layer
/// and the shell (Minecraft's `GeodeLayerSettings`).
const LAYERS: [f64; 4] = [1.7, 2.2, 3.2, 4.2];
/// The crack's size (`base_crack_size`).
const CRACK: f64 = 2.0;
/// Added to the squared distance from the crack's points (`crack_point_offset`).
const CRACK_OFFSET: f64 = 2.0;
/// How much the noise roughens the layers (`noise_multiplier`).
const ROUGHNESS: f64 = 0.05;
/// How much of the lining is ore (TFC's `use_alternate_layer0_chance`).
const ORE_CHANCE: f64 = 0.3;

/// What a block of a geode is made of, from the middle out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// The hollow, or the crack.
    Air,
    /// The lining: quartzite, some of it amethyst ore.
    Lining,
    /// Plain quartzite.
    Middle,
    /// Basalt.
    Shell,
}

/// A geode's shape: everything about it but where it is and which of its lining is ore.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    /// The points it's grown round, relative to its middle, and what's added to the squared
    /// distance from each.
    points: Vec<([i32; 3], f64)>,
    /// The points of its crack.
    crack: [[i32; 3]; 3],
    /// How strong the field is at the edge of each layer, from the middle out.
    edges: [f64; 4],
    /// How strong the crack's field is at its edge.
    crack_edge: f64,
}

impl Shape {
    /// A random geode.
    ///
    /// 1. Three or four points (`distribution_points`).
    /// 2. The crack's size, and (by a roll that always passes) that it has one.
    /// 3. Each point 4 or 5 blocks out on every axis (`outer_wall_distance`), always the
    ///    same way: so the geode is a little off the spot it was placed at. After it, 1 or
    ///    2 to soften it by (`point_offset`).
    /// 4. Which of four sides the crack is on.
    ///
    /// * `rng`: Random numbers.
    pub fn new(rng: &mut Rng) -> Self {
        let count = 3 + rng.below(2) as i32;
        // More points make a bigger field, so the layers' edges move in to match.
        let crowding = count as f64 / 5.0;
        let edge = |size: f64| 1.0 / size.sqrt();
        let [hollow, lining, middle, shell] = LAYERS;
        let edges = [
            edge(hollow),
            edge(lining + crowding),
            edge(middle + crowding),
            edge(shell + crowding),
        ];
        let crack_size = CRACK + rng.next_f64() / 2.0 + if count > 3 { crowding } else { 0.0 };
        let _always_cracked = rng.next_f64();
        let points = (0..count)
            .map(|_| {
                let at = [(); 3].map(|_| 4 + rng.below(2) as i32);
                (at, 1.0 + rng.below(2) as f64)
            })
            .collect();
        let out = 2 * count + 1;
        let (x, z) = match rng.below(4) {
            0 => (out, 0),
            1 => (0, out),
            2 => (out, out),
            _ => (0, 0),
        };
        Self {
            points,
            crack: [[x, 7, z], [x, 5, z], [x, 1, z]],
            edges,
            crack_edge: edge(crack_size),
        }
    }

    /// The points it's grown round, relative to its middle.
    pub fn points(&self) -> impl Iterator<Item = [i32; 3]> {
        self.points.iter().map(|&(at, _)| at)
    }

    /// What's at a block of it, or `None` outside it.
    ///
    /// * `at`: The block, relative to the geode's middle.
    /// * `roughness`: The noise there, which makes the layers uneven.
    pub fn layer(&self, at: [i32; 3], roughness: f64) -> Option<Layer> {
        let near = |p: [i32; 3], offset: f64| {
            let distance_sq: i32 = (0..3).map(|i| (at[i] - p[i]).pow(2)).sum();
            1.0 / (distance_sq as f64 + offset).sqrt() + roughness
        };
        let field: f64 = self.points.iter().map(|&(p, offset)| near(p, offset)).sum();
        let crack: f64 = self.crack.iter().map(|&p| near(p, CRACK_OFFSET)).sum();
        let [hollow, lining, middle, shell] = self.edges;
        if field < shell {
            None
        } else if field >= hollow || crack >= self.crack_edge {
            Some(Layer::Air)
        } else if field >= lining {
            Some(Layer::Lining)
        } else if field >= middle {
            Some(Layer::Middle)
        } else {
            Some(Layer::Shell)
        }
    }
}

/// Maybe a geode, as [`Step::UndergroundOres`] placements that replace whatever is there.
///
/// One chunk in 50; a random column and height in it; then the shape ([`Shape::new`]). If
/// two or more of its points are in the open (air, water, lava or ice: one is let off), it
/// isn't placed.
///
/// * `out`: Where it goes.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `seed`: The world seed.
///
/// Returns the geode's middle, if there is one.
pub fn place_geode(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    seed: u64,
) -> Option<[i32; 3]> {
    let rng = &mut feature_rng(seed, "geode", chunk_x, chunk_z);
    if !rng.one_in(RARITY) {
        return None;
    }
    let x = 16 * chunk_x + rng.below(16) as i32;
    let z = 16 * chunk_z + rng.below(16) as i32;
    let y = HEIGHTS.start() + rng.below((HEIGHTS.end() - HEIGHTS.start() + 1) as u32) as i32;
    let shape = Shape::new(rng);
    let open = shape
        .points()
        .filter(|&[dx, dy, dz]| {
            let (x, y, z) = (x + dx, y + dy, z + dz);
            match ground.block(x, y, z) {
                Some(block) => matches!(
                    block,
                    TerrainBlock::Air
                        | TerrainBlock::Water(_)
                        | TerrainBlock::Lava
                        | TerrainBlock::Ice
                        | TerrainBlock::SeaIce
                ),
                None => !ground.solid(x, y, z),
            }
        })
        .count();
    if open > 1 {
        return None;
    }
    let noise = OpenSimplex2D::new(seed as u32 as i32);
    let quartzite = TerrainBlock::Rock(Rock::Quartzite, RockForm::Hardened);
    let amethyst = RockForm::Ore(Ore::Mineral(Mineral::Amethyst));
    for dz in -REACH..=REACH {
        for dy in -REACH..=REACH {
            for dx in -REACH..=REACH {
                let pos = [x + dx, y + dy, z + dz];
                let [nx, ny, nz] = pos.map(|c| c as f64 / 16.0);
                let roughness = ROUGHNESS * noise.get_3d(nx, ny, nz);
                let Some(layer) = shape.layer([dx, dy, dz], roughness) else {
                    continue;
                };
                let block = match layer {
                    Layer::Air => TerrainBlock::Air,
                    Layer::Lining if rng.next_f64() < ORE_CHANCE => {
                        TerrainBlock::Rock(Rock::Quartzite, amethyst)
                    }
                    Layer::Lining | Layer::Middle => quartzite,
                    Layer::Shell => TerrainBlock::Rock(Rock::Basalt, RockForm::Hardened),
                };
                out.push(
                    Step::UndergroundOres,
                    Placement {
                        pos,
                        block,
                        condition: Condition::Always,
                    },
                );
            }
        }
    }
    Some([x, y, z])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// How many blocks of each layer a geode has, without noise.
    fn layers(shape: &Shape) -> HashMap<&'static str, usize> {
        let mut counts = HashMap::new();
        for x in -REACH..=REACH {
            for y in -REACH..=REACH {
                for z in -REACH..=REACH {
                    let name = match shape.layer([x, y, z], 0.0) {
                        None => continue,
                        Some(Layer::Air) => "air",
                        Some(Layer::Lining) => "lining",
                        Some(Layer::Middle) => "middle",
                        Some(Layer::Shell) => "shell",
                    };
                    *counts.entry(name).or_insert(0) += 1;
                }
            }
        }
        counts
    }

    #[test]
    fn every_geode_is_hollow_with_every_layer_and_fits_in_its_box() {
        for seed in 0..30 {
            let shape = Shape::new(&mut Rng::new(seed));
            assert!((3..=4).contains(&shape.points.len()));
            let counts = layers(&shape);
            for layer in ["air", "lining", "middle", "shell"] {
                assert!(counts[layer] > 20, "seed {seed}: {counts:?}");
            }
            for a in -REACH..=REACH {
                for b in -REACH..=REACH {
                    for side in [-REACH, REACH] {
                        for at in [[side, a, b], [a, side, b], [a, b, side]] {
                            assert_eq!(shape.layer(at, 0.0), None, "seed {seed}: {at:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_layers_come_in_order_going_out() {
        let shape = Shape::new(&mut Rng::new(3));
        // Straight up from the middle of the points, away from the crack below and beside.
        let order = [Layer::Air, Layer::Lining, Layer::Middle, Layer::Shell];
        let mut last = 0;
        for y in 4..=REACH {
            let Some(layer) = shape.layer([4, y, 4], 0.0) else {
                last = order.len();
                continue;
            };
            let at = order.iter().position(|&l| l == layer).unwrap();
            assert!(at >= last, "y {y}: {layer:?}");
            last = at;
        }
        assert_eq!(last, order.len(), "it ends");
    }
}
