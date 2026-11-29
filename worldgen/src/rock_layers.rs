//! (`TFCLayers.createOvrworldRockLayer`, `RockLayerSettings` and
//! `RegionChunkDataGenerator.generateRock`).
//!
//! Three pieces, each feeding the next:
//!
//! 1. **The rock map** ([`rock_stack`]): the region simulation gives every grid point a
//!    rock *kind* (land, ocean, volcanic, uplift) and a seed. The same zoom and smooth
//!    layers as the biome stack blow that up to one value per block, so rock regions
//!    get wiggly borders. This map is the same at every depth.
//! 2. **The layer graph** ([`LayerId`], [`sample_at_layer`]): each kind has a list of
//!    rocks the top layer can be, and each of those rocks says which list the layer
//!    under it picks from. Sedimentary rock sits on metamorphic rock, which sits on the
//!    deep igneous "bottom" rocks, for example. A point's seed drives the picks, so the
//!    same seed always gives the same stack of rocks.
//! 3. **Layer depth** ([`RockNoises`]): how far down a block is decides which layer of
//!    that stack it's in. Each layer is 43 to 63 blocks thick, varying with noise, and
//!    the deeper part of each layer is shifted sideways ("skewed") so the borders
//!    between rock regions slant instead of dropping straight down.
//!
//! [`ChunkRocks`] puts them together for one chunk.
//!
//! Fill in the `todo!()`s in the order they appear; the tests are grouped the same way.
//! [`ChunkRocks::column`] and the data tables are done for you.

// Quiet the warnings the stubs cause. Delete once everything's filled in.
#![allow(unused_imports, unused_variables)]

use std::sync::Arc;

use crate::{
    biome_noise::simplex,
    fill::MIN_Y,
    layer::{AdjacentLayer, Area, Layer, smooth::smooth, zoom::ZoomLayer},
    noise::{Noise2D, OpenSimplex2D},
    region::{RegionGenerator, RockType},
    rng::Rng,
    rock::Rock,
};

// ---- 1. The rock map ----

/// What the rock map holds for each cell: the kind of rock region it's in, and the seed
/// that picks its stack of rocks. TFC packs both into one `int` (`ChooseRocks`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RockPoint {
    /// Which list the top layer picks from.
    pub kind: RockType,
    /// Seeds the picks down the layer graph. Points with the same kind and seed have the
    /// same rocks at every depth.
    pub seed: u32,
}

/// The first layer of the rock stack: each grid point's rock kind and seed, straight
/// from the region simulation (TFC's `RegionRockLayer`). Coordinates are grid points,
/// one per 128 blocks.
pub struct RegionRockLayer {
    /// The region simulation, shared between threads.
    pub generator: Arc<RegionGenerator>,
}

impl Layer<RockPoint> for RegionRockLayer {
    /// For each grid point in the rectangle: find its region with
    /// `self.generator.region_at(gx, gz)`, its point with `region.at(gx, gz)` (always
    /// `Some` for a region's own points), and make a [`RockPoint`] from its `rock_type`
    fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> Area<RockPoint> {
        Area::from_fn(x0, z0, width, height, |gx, gz| {
            let region = self.generator.region_at(gx, gz);
            let raw = region.at(gx, gz).unwrap();
            RockPoint {
                kind: raw.rock_type,
                seed: raw.rock_seed,
            }
        })
    }
}

/// The rock map over the region simulation: one [`RockPoint`] per block.
///
/// * `generator`: The region simulation.
/// * `seed`: The world seed.
pub fn rock_stack(generator: Arc<RegionGenerator>, seed: u64) -> Box<dyn Layer<RockPoint>> {
    rock_stack_over(Box::new(RegionRockLayer { generator }), seed)
}

/// [`rock_stack`] over any grid-scale source, so the tests can use a made-up map.
///
/// TFC's stack, from 128-block grid points down to single blocks:
///
/// ```text
/// source            128 blocks per cell
/// zoom x 6          64, 32, 16, 8, 4, 2
/// smooth
/// zoom              1
/// smooth
/// ```
///
/// Seven zooms, since 128 is 2 to the 7th. Unlike the biome stack, TFC gives *every*
/// layer here the same seed, the world seed itself, and this port does too. (The cells
/// still get different random numbers, since `cell_rng` mixes in their position.)
///
/// Build it like `biome_stack_over`: a `ZoomLayer { seed, parent }` and an
/// `AdjacentLayer { seed, parent, rule: smooth }`, each wrapping the one before in a
/// `Box`. The `T` is worked out from `source`.
///
/// * `source`: Rock points on the 128-block grid.
/// * `seed`: The world seed.
pub fn rock_stack_over(source: Box<dyn Layer<RockPoint>>, seed: u64) -> Box<dyn Layer<RockPoint>> {
    let mut layer: Box<dyn Layer<RockPoint>> = source;
    for _ in 0..6 {
        layer = Box::new(ZoomLayer {
            seed,
            parent: layer,
        });
    }
    layer = Box::new(AdjacentLayer {
        seed,
        parent: layer,
        rule: smooth,
    });
    layer = Box::new(ZoomLayer {
        seed,
        parent: layer,
    });
    Box::new(AdjacentLayer {
        seed,
        parent: layer,
        rule: smooth,
    })
}

// ---- 2. The layer graph ----

/// One list of rocks in TFC's layer graph (the `id`s in its `rock_layer_settings`).
///
/// A layer is a list of choices, each a rock and the layer that goes under it. Walking
/// down from the top, every step picks one choice from the current list. The names
/// follow geology: igneous rock (cooled magma) is extrusive if it cooled at the surface,
/// intrusive if underground, and felsic, intermediate or mafic by how much silica it
/// has; metamorphic rock is low or high grade by how much heat and pressure changed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayerId {
    /// The deepest rocks. Each of them has `Bottom` under it again, so the walk can go on
    /// forever.
    Bottom,
    Felsic,
    Intermediate,
    Mafic,
    IgneousExtrusive,
    /// Two layers of extrusive rock: extra-volcanic.
    IgneousExtrusiveX2,
    IgneousIntrusive,
    HighGrade,
    LowGrade,
    Marble,
    Quartzite,
    Sedimentary,
    /// Old deep rock pushed up near mountains.
    Uplift,
}

impl LayerId {
    /// The choices in this layer, in TFC's order: each a rock, and the layer under it.
    pub fn choices(self) -> &'static [(Rock, LayerId)] {
        use LayerId::*;
        use Rock::*;
        match self {
            Bottom => &[
                (Gneiss, Bottom),
                (Schist, Bottom),
                (Diorite, Bottom),
                (Granite, Bottom),
                (Gabbro, Bottom),
            ],
            Felsic => &[(Granite, Bottom)],
            Intermediate => &[(Diorite, Bottom)],
            LayerId::Mafic => &[(Gabbro, Bottom)],
            IgneousExtrusive => &[
                (Andesite, Intermediate),
                (Basalt, LayerId::Mafic),
                (Dacite, Intermediate),
                (Rhyolite, Felsic),
            ],
            IgneousExtrusiveX2 => &[
                (Andesite, IgneousExtrusive),
                (Basalt, IgneousExtrusive),
                (Dacite, IgneousExtrusive),
                (Rhyolite, IgneousExtrusive),
            ],
            IgneousIntrusive => &[
                (Diorite, Intermediate),
                (Gabbro, LayerId::Mafic),
                (Granite, Felsic),
            ],
            HighGrade => &[(Gneiss, Bottom), (Schist, Bottom)],
            LowGrade => &[(Phyllite, HighGrade), (Slate, HighGrade)],
            LayerId::Marble => &[(Rock::Marble, Bottom)],
            LayerId::Quartzite => &[(Rock::Quartzite, Bottom)],
            Sedimentary => &[
                (Chalk, LayerId::Marble),
                (Chert, LayerId::Quartzite),
                (Claystone, LowGrade),
                (Conglomerate, LowGrade),
                (Dolomite, LayerId::Marble),
                (Limestone, LayerId::Marble),
                (Shale, LowGrade),
            ],
            Uplift => &[
                (Diorite, LowGrade),
                (Gabbro, LowGrade),
                (Gneiss, HighGrade),
                (Granite, LowGrade),
                (Rock::Marble, Bottom),
                (Phyllite, HighGrade),
                (Rock::Quartzite, Bottom),
                (Schist, HighGrade),
                (Slate, HighGrade),
            ],
        }
    }

    /// The layers the top layer of each kind of region is made from. A layer listed
    /// twice counts twice: land is sedimentary three times out of four.
    pub fn top(kind: RockType) -> &'static [LayerId] {
        use LayerId::*;
        match kind {
            RockType::Ocean => &[IgneousExtrusive],
            RockType::Land => &[Sedimentary, Sedimentary, Sedimentary, IgneousExtrusive],
            RockType::Volcanic => &[IgneousExtrusive, IgneousExtrusiveX2, IgneousIntrusive],
            RockType::Uplift => &[Uplift, Uplift, Uplift, Sedimentary],
        }
    }
}

/// The choices for the top layer of a kind of region: the choices of every layer in
/// [`LayerId::top`], one list after another (TFC's `processTopLevel`).
///
/// Land's top is sedimentary three times then igneous extrusive, so its list is the
/// seven sedimentary choices three times over, then the four extrusive ones: 25
/// choices, each equally likely. That's how TFC weights land towards sedimentary rock.
///
/// An iterator rather than a `Vec`, since it's used for every block underground and
/// allocating each time would be slow. `Clone`, so it can be counted and then walked:
/// `flat_map` over `LayerId::top(kind)`, giving each layer's `choices()`, `copied()`.
///
/// (The `todo!()` needs the `empty()` after it to compile: a function returning
/// `impl Iterator` has to return *some* iterator type. Replace both.)
pub fn top_choices(kind: RockType) -> impl Iterator<Item = (Rock, LayerId)> + Clone {
    LayerId::top(kind)
        .iter()
        .flat_map(|&layer_id| layer_id.choices().iter().copied())
}

/// The rock at layer `layer` (0 is the top) of a point's stack (TFC's `sampleAtLayer`).
///
/// - Seed an [`Rng`] with `Rng::new(point.seed as u64)`.
/// - Pick the top choice: from `top_choices(point.kind)`, number `rng.below(count)`
///   (count it on a clone, then take that one with `nth`).
/// - Then `layer` more times: move to the chosen rock's next layer, and pick from its
///   `choices()` the same way (it's a slice, so just index it).
/// - The rock of the last choice picked is the answer.
///
/// Every call starts the rng afresh, so layer 3 of a point always makes the same first
/// three picks as layers 0, 1 and 2 did: the layers below always agree with the layers
/// above.
pub fn sample_at_layer(point: RockPoint, layer: usize) -> Rock {
    let mut rng = Rng::new(point.seed as u64);

    let mut top = top_choices(point.kind);
    let count = top.clone().count() as u32;
    let idx = rng.below(count) as usize;
    let (mut rock, mut next_layer) = top.nth(idx).unwrap();

    for _ in 0..layer {
        let choices = next_layer.choices();
        let next_idx = rng.below(choices.len() as u32);
        (rock, next_layer) = choices[next_idx as usize]
    }
    rock
}

// ---- 3. Layer depth ----

/// TFC flattens mountains for rock purposes: above this y, the surface counts only 30%
/// as high, so tall peaks don't drag the layers up with them.
pub const FLATTEN_ABOVE: i32 = 125;

/// How much the skew grows with depth. TFC's `DELTA_Y_OFFSET`.
pub const SKEW_DEPTH_OFFSET: f64 = 12.0;

/// How far the rock map is sampled away from a block, at most: the skew is clamped to
/// this. TFC doesn't clamp, but the skew only passes this under peaks above about
/// y = 270, and clamping means [`ChunkRocks`] can read from one area of known size.
pub const SKEW_REACH: i32 = 160;

/// The sideways offsets each layer's noise is sampled at, so neighbouring layers have
/// different thicknesses and skews rather than the same noise again. Eight pairs,
/// repeating every eight layers. TFC draws them from a fixed seed; this draws them from
/// the same seed with this crate's rng, so the numbers differ but the idea is the same.
fn layer_offset(layer: usize) -> (i32, i32) {
    static OFFSETS: std::sync::OnceLock<[(i32, i32); 8]> = std::sync::OnceLock::new();
    let offsets = OFFSETS.get_or_init(|| {
        let mut rng = Rng::new(1923874192341);
        std::array::from_fn(|_| (rng.below(100_000) as i32, rng.below(100_000) as i32))
    });
    offsets[layer % 8]
}

/// The surface height the layers are measured down from: `surface_y` itself up to
/// [`FLATTEN_ABOVE`], and above it `125 + 0.3 * (surface_y - 125)`.
///
/// * `surface_y`: The column's top solid block.
pub fn adjusted_surface(surface_y: i32) -> f64 {
    if surface_y <= FLATTEN_ABOVE {
        surface_y as f64
    } else {
        let base = FLATTEN_ABOVE as f64;
        base + 0.3 * ((surface_y - FLATTEN_ABOVE) as f64)
    }
}
/// The noises that decide how thick each layer is and how far it's skewed.
pub struct RockNoises {
    /// Each layer's thickness, 43 to 63 blocks.
    thickness: OpenSimplex2D,
    /// How far the rock map shifts per block of depth, along x and z: -1.8 to 1.8.
    skew_x: OpenSimplex2D,
    skew_z: OpenSimplex2D,
}

impl RockNoises {
    /// TFC's settings, each from its own seed (use `simplex(seed, offset)` with three
    /// different offsets, as `SurfaceNoises::new` does):
    ///
    /// ```text
    /// thickness  octaves(3)  scaled(43, 63)      spread(0.014)
    /// skew_x     octaves(2)  scaled(-1.8, 1.8)   spread(0.01)
    /// skew_z     octaves(2)  scaled(-1.8, 1.8)   spread(0.01)
    /// ```
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        Self {
            thickness: simplex(seed, 0x70_0001)
                .octaves(3)
                .scaled(43.0, 63.0)
                .spread(0.014),
            skew_x: simplex(seed, 0x70_0002)
                .octaves(2)
                .scaled(-1.8, 1.8)
                .spread(0.01),
            skew_z: simplex(seed, 0x70_0003)
                .octaves(2)
                .scaled(-1.8, 1.8)
                .spread(0.01),
        }
    }
    /// The shape of layer `layer` in the column at `(x, z)`: all three noises, sampled at
    /// the column moved by `layer_offset(layer)`.
    ///
    /// * `x`, `z`: The column.
    /// * `layer`: Which layer, 0 at the top.
    pub fn layer(&self, x: i32, z: i32, layer: usize) -> LayerShape {
        let (ox, oz) = layer_offset(layer);
        let sx = (x + ox) as f64;
        let sz = (z + oz) as f64;

        LayerShape {
            thickness: self.thickness.get(sx, sz),
            skew_x: self.skew_x.get(sx, sz),
            skew_z: self.skew_z.get(sx, sz),
        }
    }
}

/// One layer of one column: how thick it is, and how much it leans. These depend only
/// on the column and the layer, not on the block's height, so a column works them out
/// once ([`RockColumn`]) instead of for every block. (TFC caches them per chunk for the
/// same reason.)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerShape {
    /// Blocks from the top of the layer to the bottom: 43 to 63.
    pub thickness: f64,
    /// How far the rock map shifts per block of depth, along x and z: -1.8 to 1.8.
    pub skew_x: f64,
    pub skew_z: f64,
}

impl LayerShape {
    /// How far, in blocks, the rock map is read away from the column for a block
    /// `depth_in_layer` blocks into this layer.
    ///
    /// Each skew times `depth_in_layer + SKEW_DEPTH_OFFSET`, truncated towards zero with
    /// `as i32` (TFC's `(int)` cast). So the further down a layer, the further it's
    /// shifted, and every border between rock regions leans.
    ///
    /// Returns `(dx, dz)`, not clamped.
    pub fn skew(&self, depth_in_layer: f64) -> (i32, i32) {
        let factor = depth_in_layer + SKEW_DEPTH_OFFSET;
        let dx = (self.skew_x * factor) as i32;
        let dz = (self.skew_z * factor) as i32;
        (dx, dz)
    }
}

/// Which layer a block `depth` blocks below the (adjusted) surface is in, and how far
/// down into that layer it is.
///
/// Walk down from layer 0: while `depth` is more than the current layer's thickness,
/// take the thickness off `depth` and move to the next layer. Stop at the first layer
/// `depth` fits in (`depth <= thickness`), and return that layer's index and the
/// `depth` that's left.
///
/// A block at or above the surface (`depth <= 0`) is in layer 0 with its depth
/// unchanged. If `depth` goes past every layer in `layers`, it's in the last one.
///
/// * `layers`: The column's layers, top first. Never empty.
/// * `depth`: Blocks below the adjusted surface: `adjusted_surface(s) - y`.
pub fn layer_at(layers: &[LayerShape], mut depth: f64) -> (usize, f64) {
    if depth <= 0.0 {
        return (0, depth);
    }

    for (idx, layer) in layers.iter().enumerate() {
        if depth <= layer.thickness {
            return (idx, depth);
        }
        depth -= layer.thickness;
    }

    (layers.len() - 1, depth)
}

// ---- Putting it together ----

/// The rock map around one chunk, ready to answer "which rock is at this block?".
pub struct ChunkRocks<'a> {
    /// The rock map over the chunk plus [`SKEW_REACH`] on every side.
    area: Area<RockPoint>,
    noises: &'a RockNoises,
}

impl<'a> ChunkRocks<'a> {
    /// Reads the rock map for the 16x16 chunk whose minimum corner is `(min_x, min_z)`.
    ///
    /// * `stack`: The rock map, from [`rock_stack`].
    /// * `noises`: The layer noises.
    /// * `min_x`, `min_z`: The chunk's minimum corner, in blocks.
    pub fn gather(
        stack: &dyn Layer<RockPoint>,
        noises: &'a RockNoises,
        min_x: i32,
        min_z: i32,
    ) -> Self {
        let size = (16 + 2 * SKEW_REACH) as usize;
        let area = stack.area(min_x - SKEW_REACH, min_z - SKEW_REACH, size, size);
        Self { area, noises }
    }

    /// The rocks of one column of this chunk.
    ///
    /// * `x`, `z`: The column, in blocks. Must be in this chunk.
    /// * `surface_y`: The column's top solid block.
    pub fn column(&self, x: i32, z: i32, surface_y: i32) -> RockColumn<'_> {
        RockColumn::new(self, x, z, surface_y)
    }
}

/// One column's rocks: its layers worked out once, then any block's rock looked up.
pub struct RockColumn<'a> {
    chunk: &'a ChunkRocks<'a>,
    x: i32,
    z: i32,
    /// `adjusted_surface(surface_y)`: where the layers are measured down from.
    surface: f64,
    /// Enough layers, top first, to reach the bottom of the world.
    layers: Vec<LayerShape>,
}

impl<'a> RockColumn<'a> {
    /// Works out a column's layers.
    ///
    /// The deepest block is `adjusted_surface(surface_y) - MIN_Y` below the surface. Add
    /// `chunk.noises.layer(x, z, n)` for `n = 0, 1, 2...` until their thicknesses add
    /// up to at least that (always at least one layer, even if the surface is below
    /// `MIN_Y`).
    ///
    /// * `chunk`: The chunk's rock map and noises.
    /// * `x`, `z`: The column, in blocks.
    /// * `surface_y`: The column's top solid block.
    pub fn new(chunk: &'a ChunkRocks<'a>, x: i32, z: i32, surface_y: i32) -> Self {
        let surface = adjusted_surface(surface_y);
        let target_depth = surface - (MIN_Y as f64);

        let mut layers = Vec::new();
        let mut accumulated = 0.0_f64;
        let mut n = 0_usize;

        loop {
            let shape = chunk.noises.layer(x, z, n);
            accumulated += shape.thickness;
            layers.push(shape);
            n += 1;

            if accumulated >= target_depth {
                break;
            }
        }

        Self {
            chunk,
            x,
            z,
            surface,
            layers,
        }
    }

    /// The rock at height `y` in this column (TFC's `generateRock`).
    ///
    /// 1. `depth = self.surface - y`.
    /// 2. `(layer, depth_in_layer) = layer_at(&self.layers, depth)`.
    /// 3. `(dx, dz) = self.layers[layer].skew(depth_in_layer)`, each clamped to
    ///    `-SKEW_REACH..=SKEW_REACH`.
    /// 4. The point is the chunk's rock map at `(x + dx, z + dz)`.
    /// 5. The rock is `sample_at_layer(point, layer)`.
    ///
    /// * `y`: The block's height (TFC y).
    pub fn rock_at(&self, y: i32) -> Rock {
        let depth = self.surface - (y as f64);
        let (layer, depth_in_layer) = layer_at(&self.layers, depth);
        let (raw_dx, raw_dz) = self.layers[layer].skew(depth_in_layer);
        let dx = raw_dx.clamp(-SKEW_REACH, SKEW_REACH);
        let dz = raw_dz.clamp(-SKEW_REACH, SKEW_REACH);

        let point = self.chunk.area.get(self.x + dx, self.z + dz);
        sample_at_layer(point, layer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layer::tests::FnLayer;
    use std::collections::HashSet;

    // ---- the layer graph ----

    #[test]
    fn every_layer_has_choices_and_every_rock_but_tuff_appears_somewhere() {
        use LayerId::*;
        let all = [
            Bottom,
            Felsic,
            Intermediate,
            Mafic,
            IgneousExtrusive,
            IgneousExtrusiveX2,
            IgneousIntrusive,
            HighGrade,
            LowGrade,
            Marble,
            Quartzite,
            Sedimentary,
            Uplift,
        ];
        let mut rocks = HashSet::new();
        for layer in all {
            assert!(!layer.choices().is_empty(), "{layer:?}");
            rocks.extend(layer.choices().iter().map(|&(rock, _)| rock));
        }
        // Tuff isn't in TFC's layers: it only comes from volcanoes.
        let missing: Vec<Rock> = Rock::ALL
            .into_iter()
            .filter(|r| !rocks.contains(r))
            .collect();
        assert_eq!(missing, [Rock::Tuff]);
    }

    #[test]
    fn top_choices_lists_each_top_layer_in_turn() {
        let land: Vec<_> = top_choices(RockType::Land).collect();
        assert_eq!(land.len(), 3 * 7 + 4);
        assert_eq!(land[..7], *LayerId::Sedimentary.choices());
        assert_eq!(land[7..14], *LayerId::Sedimentary.choices());
        assert_eq!(land[21..], *LayerId::IgneousExtrusive.choices());
        assert!(
            top_choices(RockType::Ocean).eq(LayerId::IgneousExtrusive.choices().iter().copied())
        );
        assert_eq!(top_choices(RockType::Volcanic).count(), 4 + 4 + 3);
        assert_eq!(top_choices(RockType::Uplift).count(), 3 * 9 + 7);
    }

    #[test]
    fn sampling_is_the_same_every_time() {
        let point = RockPoint {
            kind: RockType::Land,
            seed: 1234,
        };
        for layer in 0..6 {
            assert_eq!(sample_at_layer(point, layer), sample_at_layer(point, layer));
        }
    }

    #[test]
    fn the_top_layer_comes_from_the_kinds_top_choices() {
        for kind in [
            RockType::Ocean,
            RockType::Land,
            RockType::Volcanic,
            RockType::Uplift,
        ] {
            let allowed: HashSet<Rock> = top_choices(kind).map(|(r, _)| r).collect();
            for seed in 0..200 {
                let rock = sample_at_layer(RockPoint { kind, seed }, 0);
                assert!(allowed.contains(&rock), "{kind:?} seed {seed}: {rock:?}");
            }
        }
    }

    #[test]
    fn each_layer_follows_from_the_one_above() {
        // Whatever the top is, the next layer down must be one of the choices of the
        // layer that rock points to. Check by replaying the walk. A rock can be in more
        // than one list (volcanic andesite can sit on intermediate rock or on more
        // extrusive rock), so keep every list it could have come from.
        for kind in [
            RockType::Ocean,
            RockType::Land,
            RockType::Volcanic,
            RockType::Uplift,
        ] {
            for seed in 0..200 {
                let point = RockPoint { kind, seed };
                let mut options: Vec<(Rock, LayerId)> = top_choices(kind).collect();
                for layer in 0..8 {
                    let rock = sample_at_layer(point, layer);
                    let next: HashSet<LayerId> = options
                        .iter()
                        .filter(|&&(r, _)| r == rock)
                        .map(|&(_, next)| next)
                        .collect();
                    assert!(
                        !next.is_empty(),
                        "{kind:?} seed {seed} layer {layer}: {rock:?} isn't a choice"
                    );
                    options = next
                        .iter()
                        .flat_map(|l| l.choices().iter().copied())
                        .collect();
                }
            }
        }
    }

    #[test]
    fn ocean_floors_are_volcanic_rock_on_igneous_rock() {
        let extrusive = [Rock::Andesite, Rock::Basalt, Rock::Dacite, Rock::Rhyolite];
        for seed in 0..100 {
            let point = RockPoint {
                kind: RockType::Ocean,
                seed,
            };
            assert!(
                extrusive.contains(&sample_at_layer(point, 0)),
                "seed {seed}"
            );
            let below = sample_at_layer(point, 1);
            assert!(
                matches!(below, Rock::Granite | Rock::Diorite | Rock::Gabbro),
                "seed {seed}: {below:?}"
            );
        }
    }

    #[test]
    fn land_is_mostly_sedimentary_on_top() {
        let sedimentary = (0..2000)
            .filter(|&seed| {
                let rock = sample_at_layer(
                    RockPoint {
                        kind: RockType::Land,
                        seed,
                    },
                    0,
                );
                rock.category() == crate::rock::RockCategory::Sedimentary
            })
            .count();
        // 21 of the 25 top choices: 84%.
        assert!((1550..1800).contains(&sedimentary), "{sedimentary} of 2000");
    }

    #[test]
    fn deep_down_everything_is_a_bottom_rock() {
        let bottom: HashSet<Rock> = LayerId::Bottom.choices().iter().map(|&(r, _)| r).collect();
        for kind in [
            RockType::Ocean,
            RockType::Land,
            RockType::Volcanic,
            RockType::Uplift,
        ] {
            for seed in 0..100 {
                let rock = sample_at_layer(RockPoint { kind, seed }, 6);
                assert!(bottom.contains(&rock), "{kind:?} seed {seed}: {rock:?}");
            }
        }
    }

    // ---- the rock map ----

    #[test]
    fn the_rock_map_is_one_cell_per_block_and_keeps_big_regions() {
        // A made-up grid: the left half land seed 1, the right half volcanic seed 2.
        let source = FnLayer(|gx: i32, _gz: i32| {
            if gx < 0 {
                RockPoint {
                    kind: RockType::Land,
                    seed: 1,
                }
            } else {
                RockPoint {
                    kind: RockType::Volcanic,
                    seed: 2,
                }
            }
        });
        let stack = rock_stack_over(Box::new(source), 42);
        // Well inside each half (two grid cells, 256 blocks, from the border) the zooms
        // can't reach.
        let area = stack.area(-600, 0, 1200, 8);
        assert_eq!(area.get(-500, 3).kind, RockType::Land);
        assert_eq!(area.get(500, 3).kind, RockType::Volcanic);
        // Near the border, both appear.
        let near: HashSet<RockType> = (-256..256).map(|x| area.get(x, 4).kind).collect();
        assert_eq!(near.len(), 2);
        // And the cells are the source's, not something the zooms made up.
        assert!((0..8).all(|z| (-600..600).all(|x| [1, 2].contains(&area.get(x, z).seed))));
    }

    #[test]
    fn rock_map_borders_wiggle() {
        let source = FnLayer(|gx: i32, _gz: i32| RockPoint {
            kind: if gx < 0 {
                RockType::Land
            } else {
                RockType::Uplift
            },
            seed: 0,
        });
        let stack = rock_stack_over(Box::new(source), 7);
        let area = stack.area(-200, 0, 400, 300);
        // Where the border crosses each row.
        let crossings: HashSet<i32> = (0..300)
            .map(|z| {
                (-200..200)
                    .find(|&x| area.get(x, z).kind == RockType::Uplift)
                    .unwrap()
            })
            .collect();
        assert!(
            crossings.len() > 10,
            "the border is nearly straight: {crossings:?}"
        );
    }

    #[test]
    fn the_real_rock_map_is_seamless() {
        let stack = rock_stack(Arc::new(RegionGenerator::new(42)), 42);
        let big = stack.area(1000, -300, 64, 64);
        let small = stack.area(1013, -281, 9, 11);
        for z in -281..-270 {
            for x in 1013..1022 {
                assert_eq!(small.get(x, z), big.get(x, z), "({x}, {z})");
            }
        }
    }

    // ---- layer depth ----

    #[test]
    fn the_surface_is_flattened_above_125() {
        assert_eq!(adjusted_surface(60), 60.0);
        assert_eq!(adjusted_surface(125), 125.0);
        assert_eq!(adjusted_surface(135), 128.0);
        assert_eq!(adjusted_surface(225), 155.0);
    }

    #[test]
    fn layers_are_43_to_63_blocks_thick_and_lean_at_most_1_8() {
        let noises = RockNoises::new(42);
        let (mut low, mut high, mut lean) = (f64::MAX, f64::MIN, 0.0f64);
        for i in 0..2000 {
            let shape = noises.layer(i * 37, i * -53, i as usize % 10);
            low = low.min(shape.thickness);
            high = high.max(shape.thickness);
            lean = lean.max(shape.skew_x.abs()).max(shape.skew_z.abs());
        }
        assert!(low >= 43.0 && high <= 63.0, "{low}..{high}");
        assert!(
            high - low > 10.0,
            "the thickness hardly varies: {low}..{high}"
        );
        assert!(lean <= 1.8 && lean > 1.0, "{lean}");
    }

    #[test]
    fn neighbouring_layers_have_different_shapes() {
        let noises = RockNoises::new(42);
        assert_ne!(noises.layer(100, 100, 0), noises.layer(100, 100, 1));
        assert_ne!(
            noises.layer(100, 100, 0).skew_x,
            noises.layer(100, 100, 0).skew_z
        );
    }

    fn shape(thickness: f64) -> LayerShape {
        LayerShape {
            thickness,
            skew_x: 0.0,
            skew_z: 0.0,
        }
    }

    #[test]
    fn layer_at_walks_down_through_the_thicknesses() {
        let layers = [shape(50.0), shape(45.0), shape(60.0)];
        assert_eq!(layer_at(&layers, 5.0), (0, 5.0));
        assert_eq!(layer_at(&layers, -20.0), (0, -20.0), "above the surface");
        assert_eq!(
            layer_at(&layers, 50.0),
            (0, 50.0),
            "the bottom block is still in it"
        );
        assert_eq!(layer_at(&layers, 51.0), (1, 1.0));
        assert_eq!(layer_at(&layers, 97.5), (2, 2.5));
    }

    #[test]
    fn past_the_last_layer_is_still_the_last_layer() {
        let layers = [shape(50.0), shape(45.0)];
        assert_eq!(layer_at(&layers, 120.0), (1, 70.0));
        assert_eq!(layer_at(&[shape(50.0)], 80.0), (0, 80.0));
    }

    #[test]
    fn skew_grows_with_depth() {
        let leaning = LayerShape {
            thickness: 50.0,
            skew_x: 0.5,
            skew_z: -1.5,
        };
        assert_eq!(
            leaning.skew(0.0),
            (6, -18),
            "12 blocks of offset even at the top"
        );
        assert_eq!(leaning.skew(48.0), (30, -90));
    }

    #[test]
    fn skew_truncates_towards_zero() {
        let leaning = LayerShape {
            thickness: 50.0,
            skew_x: 0.7,
            skew_z: -0.7,
        };
        // 0.7 * 13 = 9.1 and -9.1: both lose the .1 towards zero.
        assert_eq!(leaning.skew(1.0), (9, -9));
        // Under one block either way is no skew at all.
        assert_eq!(leaning.skew(-11.0), (0, 0));
    }

    // ---- a chunk's rocks ----

    struct World {
        stack: Box<dyn Layer<RockPoint>>,
        noises: RockNoises,
    }

    fn world() -> World {
        World {
            stack: rock_stack(Arc::new(RegionGenerator::new(42)), 42),
            noises: RockNoises::new(42),
        }
    }

    #[test]
    fn a_column_has_enough_layers_to_reach_the_bottom_of_the_world() {
        let w = world();
        let rocks = ChunkRocks::gather(w.stack.as_ref(), &w.noises, 0, 0);
        for surface in [MIN_Y - 5, 0, 63, 125, 300] {
            let column = rocks.column(3, 4, surface);
            let total: f64 = column.layers.iter().map(|l| l.thickness).sum();
            assert!(
                total >= adjusted_surface(surface) - MIN_Y as f64,
                "surface {surface}"
            );
            assert!(!column.layers.is_empty());
            // ...and no more than it needs.
            let all_but_last = total - column.layers.last().unwrap().thickness;
            assert!(
                all_but_last < adjusted_surface(surface) - MIN_Y as f64 || column.layers.len() == 1
            );
            for (n, layer) in column.layers.iter().enumerate() {
                assert_eq!(*layer, w.noises.layer(3, 4, n));
            }
        }
    }

    #[test]
    fn column_rocks_follow_the_recipe() {
        let w = world();
        let rocks = ChunkRocks::gather(w.stack.as_ref(), &w.noises, 160, -320);
        let full = w.stack.area(160 - SKEW_REACH, -320 - SKEW_REACH, 336, 336);
        for (x, z) in [(160, -320), (175, -305), (168, -311)] {
            for (y, surface) in [(60, 70), (0, 70), (-60, 150), (100, 200), (-64, 300)] {
                let column = rocks.column(x, z, surface);
                let (layer, left) = layer_at(&column.layers, adjusted_surface(surface) - y as f64);
                let (dx, dz) = column.layers[layer].skew(left);
                let point = full.get(
                    x + dx.clamp(-SKEW_REACH, SKEW_REACH),
                    z + dz.clamp(-SKEW_REACH, SKEW_REACH),
                );
                assert_eq!(
                    column.rock_at(y),
                    sample_at_layer(point, layer),
                    "({x}, {y}, {z})"
                );
            }
        }
    }

    #[test]
    fn a_column_has_several_rocks_from_top_to_bottom() {
        let w = world();
        let rocks = ChunkRocks::gather(w.stack.as_ref(), &w.noises, 0, 0);
        let column = rocks.column(8, 8, 70);
        let distinct: HashSet<Rock> = (-64..70).map(|y| column.rock_at(y)).collect();
        assert!(distinct.len() >= 2, "134 blocks of only {distinct:?}");
    }

    #[test]
    fn a_columns_rock_comes_in_runs() {
        // Layers are tens of blocks thick, so going down a column the rock should change
        // only a handful of times, not every few blocks.
        let w = world();
        let rocks = ChunkRocks::gather(w.stack.as_ref(), &w.noises, -48, 96);
        for (x, z) in [(-48, 96), (-40, 100), (-33, 111)] {
            let column = rocks.column(x, z, 90);
            let runs: Vec<Rock> = (-64..=90).rev().map(|y| column.rock_at(y)).collect();
            let changes = runs.windows(2).filter(|w| w[0] != w[1]).count();
            assert!(changes <= 12, "({x}, {z}) changes rock {changes} times");
        }
    }
}
