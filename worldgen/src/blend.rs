//! Kernel blending: turns the biome stack's one-biome-per-quart map into a mix of
//! biomes per block column, so terrain can blend smoothly between biomes. A port of
//! TFC's `ChunkBiomeSampler`.
//!
//! Each column gets a set of [`BiomeWeights`] adding up to 1. Later, its height is the
//! weighted sum of each biome's own height function.
//!
//! The blend runs at two scales at once:
//! - **wide**: a 9x9 kernel sampled every 16 blocks, so about 64 blocks of reach
//! - **narrow**: the same kernel sampled every 4 blocks, so about 16 blocks of reach
//!
//! and then [`compose`]s them: how much of a column is land, ocean or lake comes from
//! the narrow blend, and which land (or ocean, or lake) biomes make up that share comes
//! from the wide one. Coastlines stay sharp; plains fade into mountains over a hundred
//! blocks or more.

use crate::{
    biome::Biome,
    layer::{BiomeArea, Layer, block_to_quart},
};

/// Blocks along each side of a chunk. Matches TFC (and the engine).
pub const CHUNK_WIDTH: i32 = 16;

/// Which biomes blend at the narrow scale with each other rather than with everything.
/// TFC's `BiomeBlendType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendGroup {
    Land,
    Ocean,
    Lake,
}

impl BlendGroup {
    /// Every group, in order. A group's position here is its index in per-group arrays.
    pub const ALL: [BlendGroup; 3] = [BlendGroup::Land, BlendGroup::Ocean, BlendGroup::Lake];
}

/// The blend group TFC gives a biome. Everything not listed is land.
pub fn blend_group(biome: Biome) -> BlendGroup {
    use Biome::*;
    match biome {
        Ocean | OceanAtolls | OceanReef | DeepOcean | DeepOceanAtolls | DeepOceanTrench
        | OceanicVolcanicArc | OceanRidge | TidalFlats => BlendGroup::Ocean,
        Lake
        | MeltwaterLake
        | MountainLake
        | OceanicMountainLake
        | OldMountainLake
        | PlateauLake
        | RiftLake
        | SubglacialLake
        | TowerKarstLake
        | VolcanicMountainLake
        | VolcanicOceanicMountainLake => BlendGroup::Lake,
        _ => BlendGroup::Land,
    }
}

// ---- kernels ----

/// A square grid of weights, centred on (0, 0), that add up to 1.
#[derive(Clone, Debug)]
pub struct Kernel {
    /// How far the kernel reaches from its centre, in samples.
    radius: i32,
    /// One weight per sample, row by row from (-radius, -radius).
    values: Vec<f64>,
}

impl Kernel {
    /// Builds a kernel from a function of the offset from the centre.
    ///
    /// * `radius`: How far it reaches, in samples. The kernel is `2 * radius + 1` wide.
    /// * `f`: The weight at each offset `(dx, dz)`.
    ///
    /// # Panics
    ///
    /// If any weight is negative, or they don't add up to 1 (within 1%).
    pub fn new(radius: i32, f: impl Fn(i32, i32) -> f64) -> Self {
        let mut values = Vec::new();
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let value = f(dx, dz);
                assert!(
                    value >= 0.0,
                    "kernel weight at ({dx}, {dz}) is negative: {value}"
                );
                values.push(value);
            }
        }
        let sum: f64 = values.iter().sum();
        assert!(
            (0.99..1.01).contains(&sum),
            "kernel weights add up to {sum}, not 1"
        );
        Self { radius, values }
    }

    /// TFC's 9x9 kernel: a cone, heaviest at the centre and zero at the corners.
    pub fn tfc_9x9() -> Self {
        Self::new(4, |dx, dz| {
            0.0211640211641 * (1.0 - 0.03125 * (dx * dx + dz * dz) as f64)
        })
    }

    /// How far the kernel reaches from its centre, in samples.
    pub fn radius(&self) -> i32 {
        self.radius
    }

    /// The weight at offset `(dx, dz)` from the centre.
    pub fn weight(&self, dx: i32, dz: i32) -> f64 {
        let width = 2 * self.radius + 1;
        self.values[((dx + self.radius) + width * (dz + self.radius)) as usize]
    }
}

// ---- weights ----

/// How much of each biome is in one place. Usually adds up to 1.
///
/// A short list rather than a map: a column rarely has more than a handful of biomes,
/// and a list is faster for that and keeps a fixed order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BiomeWeights {
    entries: Vec<(Biome, f64)>,
}

impl BiomeWeights {
    /// Adds `weight` to `biome`'s share.
    pub fn add(&mut self, biome: Biome, weight: f64) {
        match self.entries.iter_mut().find(|(b, _)| *b == biome) {
            Some((_, w)) => *w += weight,
            None => self.entries.push((biome, weight)),
        }
    }

    /// Adds every biome of `other`, each scaled by `t`. Used to interpolate between
    /// samples.
    pub fn add_scaled(&mut self, other: &BiomeWeights, t: f64) {
        if t > 0.0 {
            for &(biome, weight) in &other.entries {
                self.add(biome, weight * t);
            }
        }
    }

    /// `biome`'s share, or 0 if it has none.
    pub fn get(&self, biome: Biome) -> f64 {
        self.entries
            .iter()
            .find(|(b, _)| *b == biome)
            .map_or(0.0, |&(_, w)| w)
    }

    /// The sum of every share.
    pub fn total(&self) -> f64 {
        self.entries.iter().map(|&(_, w)| w).sum()
    }

    /// Every biome with its share, in the order they were first added.
    pub fn iter(&self) -> impl Iterator<Item = (Biome, f64)> + '_ {
        self.entries.iter().copied()
    }

    /// The biome with the biggest share, if there are any.
    pub fn strongest(&self) -> Option<Biome> {
        self.entries
            .iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|&(b, _)| b)
    }
}

/// Samples biomes around one point with a kernel.
///
/// The samples are `1 << spacing_bits` blocks apart: spacing 4 bits (16 blocks) for the
/// wide blend, 2 bits (4 blocks) for the narrow one. Each sample adds the kernel's
/// weight to the biome found there.
///
/// * `biome_at`: The biome at a block position.
/// * `kernel`: The weights.
/// * `spacing_bits`: The distance between samples, as a power of two.
/// * `centre_x`, `centre_z`: The point to sample around, in blocks.
pub fn sample_kernel(
    biome_at: impl Fn(i32, i32) -> Biome,
    kernel: &Kernel,
    spacing_bits: u32,
    centre_x: i32,
    centre_z: i32,
) -> BiomeWeights {
    let mut weights = BiomeWeights::default();
    let radius = kernel.radius();

    for dz in -radius..=radius {
        for dx in -radius..=radius {
            let x = centre_x + (dx << spacing_bits);
            let z = centre_z + (dz << spacing_bits);
            let biome = biome_at(x, z);
            weights.add(biome, kernel.weight(dx, dz));
        }
    }
    weights
}

/// Combines a narrow blend with a wide one: the narrow blend decides how much of each
/// group (land, ocean, lake) there is, and the wide blend decides which biomes make up
/// each group's share.
///
/// Each group's share in `narrow` is handed out to that group's biomes in proportion to
/// their weights in `wide`. TFC's example, with land and ocean:
/// - wide: 30% plains, 40% mountains, 20% hills, 10% ocean
/// - narrow: 60% plains, 40% ocean
/// - land's 60% goes to plains, mountains and hills as 3 : 4 : 2, so 20%, 26.7%, 13.3%
/// - ocean's 40% goes all to ocean
///
/// One difference from TFC: if a group is in `narrow` but missing from `wide` entirely
/// (a small lake the wide samples stepped over), its narrow weights are kept as they
/// are. TFC drops them, so the weights stop adding up to 1 and the column's height sinks.
pub fn compose(narrow: &BiomeWeights, wide: &BiomeWeights) -> BiomeWeights {
    let mut out = BiomeWeights::default();
    for group in BlendGroup::ALL {
        let narrow_total: f64 = narrow
            .iter()
            .filter(|&(b, _)| blend_group(b) == group)
            .map(|(_, w)| w)
            .sum();
        if narrow_total <= 0.0 {
            continue;
        }
        let wide_total: f64 = wide
            .iter()
            .filter(|&(b, _)| blend_group(b) == group)
            .map(|(_, w)| w)
            .sum();
        if wide_total > 0.0 {
            for (biome, w) in wide.iter().filter(|&(b, _)| blend_group(b) == group) {
                out.add(biome, narrow_total * (w / wide_total));
            }
        } else {
            for (biome, w) in narrow.iter().filter(|&(b, _)| blend_group(b) == group) {
                out.add(biome, w)
            }
        }
    }
    out
}

// ---- per chunk ----

/// The blended biome weights for one chunk, ready to look up per column.
///
/// Holds a 7x7 grid of weights, one every 4 blocks, from one quart before the chunk to
/// two past it, so every column has four samples around it to interpolate between.
pub struct ChunkBlend {
    /// 7x7 samples. Index `(i, j)` is at block `(min_x + 4 * (i - 1), min_z + 4 * (j - 1))`.
    quarts: Vec<BiomeWeights>,
}

/// Samples per side of [`ChunkBlend`]'s grid.
pub const QUART_SAMPLES: usize = 7;

/// Blends a chunk's biomes (TFC's `ChunkBiomeSampler.sampleBiomes`).
///
/// 1. The wide blend, at the corners of the 4x4 chunks around this one (one before, two
///    after, on each axis).
/// 2. For each of the 7x7 quart samples: the narrow blend there, and the wide blend
///    interpolated from the four chunk corners around it, then [`compose`]d.
///
/// * `biome_at`: The biome at a block position. See [`chunk_biome_area`] for the area
///   it has to cover.
/// * `min_x`, `min_z`: The chunk's minimum corner, in blocks.
pub fn blend_chunk(biome_at: impl Fn(i32, i32) -> Biome, min_x: i32, min_z: i32) -> ChunkBlend {
    let kernel = Kernel::tfc_9x9();

    // Wide samples at chunk corners: (i, j) is the corner of chunk (i - 1, j - 1)
    // relative to this one.
    let wide: Vec<BiomeWeights> = (0..16)
        .map(|n| {
            let (i, j) = (n % 4, n / 4);
            sample_kernel(
                &biome_at,
                &kernel,
                4,
                min_x + (i - 1) * CHUNK_WIDTH,
                min_z + (j - 1) * CHUNK_WIDTH,
            )
        })
        .collect();
    let wide_at = |i: i32, j: i32| &wide[(i + 4 * j) as usize];

    let quarts = (0..QUART_SAMPLES * QUART_SAMPLES)
        .map(|n| {
            let (i, j) = ((n % QUART_SAMPLES) as i32, (n / QUART_SAMPLES) as i32);
            let (x, z) = (min_x + 4 * (i - 1), min_z + 4 * (j - 1));
            let narrow = sample_kernel(&biome_at, &kernel, 2, x, z);

            // Which chunk corner is at or before (x, z), and how far past it.
            let (cx, cz) = (
                (x - min_x).div_euclid(CHUNK_WIDTH) + 1,
                (z - min_z).div_euclid(CHUNK_WIDTH) + 1,
            );
            let tx = (x - min_x).rem_euclid(CHUNK_WIDTH) as f64 / CHUNK_WIDTH as f64;
            let tz = (z - min_z).rem_euclid(CHUNK_WIDTH) as f64 / CHUNK_WIDTH as f64;
            let mut wide_here = BiomeWeights::default();
            wide_here.add_scaled(wide_at(cx, cz), (1.0 - tx) * (1.0 - tz));
            wide_here.add_scaled(wide_at(cx + 1, cz), tx * (1.0 - tz));
            wide_here.add_scaled(wide_at(cx, cz + 1), (1.0 - tx) * tz);
            wide_here.add_scaled(wide_at(cx + 1, cz + 1), tx * tz);

            compose(&narrow, &wide_here)
        })
        .collect();
    ChunkBlend { quarts }
}

impl ChunkBlend {
    /// The biome weights for one column, interpolated between the four quart samples
    /// around it (TFC's `sampleBiomesColumn`).
    ///
    /// Sample `(i, j)` sits at local block `(4 * (i - 1), 4 * (j - 1))`, so the sample at
    /// or before the column is `((local_x >> 2) + 1, (local_z >> 2) + 1)`, and the
    /// column is `(local_x & 3) / 4` of the way to the next one on x (likewise on z).
    /// Blend the four with [`BiomeWeights::add_scaled`], as [`blend_chunk`] does for
    /// its chunk corners.
    ///
    /// * `local_x`, `local_z`: The column inside the chunk, 0 to 15.
    pub fn column(&self, local_x: i32, local_z: i32) -> BiomeWeights {
        let i0 = (local_x >> 2) + 1;
        let j0 = (local_z >> 2) + 1;

        let tx = (local_x & 3) as f64 / 4.0;
        let tz = (local_z & 3) as f64 / 4.0;

        let quart_at = |i: i32, j: i32| &self.quarts[(i + QUART_SAMPLES as i32 * j) as usize];

        let mut out = BiomeWeights::default();
        out.add_scaled(quart_at(i0, j0), (1.0 - tx) * (1.0 - tz));
        out.add_scaled(quart_at(i0 + 1, j0), tx * (1.0 - tz));
        out.add_scaled(quart_at(i0, j0 + 1), (1.0 - tx) * tz);
        out.add_scaled(quart_at(i0 + 1, j0 + 1), tx * tz);
        out
    }
    /// The weights at one of the 7x7 quart samples: `(i, j)` is at block
    /// `(min_x + 4 * (i - 1), min_z + 4 * (j - 1))`, so `(1, 1)` is the chunk's corner.
    ///
    /// * `i`, `j`: The sample, 0 to 6 each.
    pub fn quart(&self, i: usize, j: usize) -> &BiomeWeights {
        &self.quarts[i + QUART_SAMPLES * j]
    }
}

/// How far outside a chunk [`blend_chunk`] looks, in blocks: the farthest wide sample
/// is one chunk out plus the kernel's reach of 4 samples, 16 blocks apart.
pub const BLEND_REACH: i32 = CHUNK_WIDTH + 4 * 16;

/// The quarts [`blend_chunk`] reads for the chunk at `(min_x, min_z)`, from the biome
/// stack in one call.
///
/// Look up a block with `area.get(block_to_quart(x), block_to_quart(z))`.
///
/// * `stack`: The biome stack.
/// * `min_x`, `min_z`: The chunk's minimum corner, in blocks.
pub fn chunk_biome_area(stack: &dyn Layer, min_x: i32, min_z: i32) -> BiomeArea {
    let first_x = block_to_quart(min_x - BLEND_REACH);
    let first_z = block_to_quart(min_z - BLEND_REACH);
    // The far side reaches one chunk further: corners run up to two chunks past min.
    let last_x = block_to_quart(min_x + CHUNK_WIDTH + BLEND_REACH);
    let last_z = block_to_quart(min_z + CHUNK_WIDTH + BLEND_REACH);
    stack.area(
        first_x,
        first_z,
        (last_x - first_x + 1) as usize,
        (last_z - first_z + 1) as usize,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use Biome::{DeepOcean, Hills, Lake, Mountains, Ocean, Plains};

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    // ---- kernel ----

    #[test]
    fn the_tfc_kernel_adds_up_to_one_and_peaks_in_the_middle() {
        let k = Kernel::tfc_9x9();
        assert_eq!(k.radius(), 4);
        let mut sum = 0.0;
        for dz in -4..=4 {
            for dx in -4..=4 {
                let w = k.weight(dx, dz);
                assert!(w >= 0.0 && w <= k.weight(0, 0), "({dx}, {dz})");
                assert_eq!(w, k.weight(-dx, dz), "symmetric in x");
                assert_eq!(w, k.weight(dz, dx), "symmetric under swapping x and z");
                sum += w;
            }
        }
        assert!((sum - 1.0).abs() < 1e-6, "sum {sum}");
        assert_eq!(k.weight(4, 4), 0.0, "zero at the corners");
    }

    #[test]
    #[should_panic(expected = "not 1")]
    fn a_kernel_that_does_not_add_up_to_one_is_refused() {
        Kernel::new(1, |_, _| 1.0);
    }

    // ---- weights ----

    #[test]
    fn weights_accumulate_per_biome() {
        let mut w = BiomeWeights::default();
        w.add(Plains, 0.25);
        w.add(Hills, 0.5);
        w.add(Plains, 0.25);
        assert!(close(w.get(Plains), 0.5));
        assert!(close(w.get(Hills), 0.5));
        assert_eq!(w.get(Ocean), 0.0);
        assert!(close(w.total(), 1.0));
        assert_eq!(w.iter().count(), 2, "one entry per biome");
    }

    #[test]
    fn strongest_is_the_biggest_share() {
        let mut w = BiomeWeights::default();
        w.add(Plains, 0.3);
        w.add(Hills, 0.7);
        assert_eq!(w.strongest(), Some(Hills));
        assert_eq!(BiomeWeights::default().strongest(), None);
    }

    // ---- sample_kernel ----

    #[test]
    fn sampling_one_biome_gives_all_of_it() {
        let w = sample_kernel(|_, _| Plains, &Kernel::tfc_9x9(), 2, 10, -7);
        assert!((w.get(Plains) - 1.0).abs() < 1e-9);
        assert_eq!(w.iter().count(), 1);
    }

    #[test]
    fn samples_are_spread_by_the_spacing() {
        // Hills only at x >= 16: a 4-block spacing around x = 0 reaches x = 16 (dx = 4,
        // weight 0 at dz = 4 only), a 16-block one reaches x = 64.
        let biome_at = |x: i32, _: i32| if x >= 16 { Hills } else { Plains };
        let k = Kernel::tfc_9x9();
        let narrow = sample_kernel(biome_at, &k, 2, 0, 0);
        let wide = sample_kernel(biome_at, &k, 4, 0, 0);
        let column_weight: f64 = (-4..=4).map(|dz| k.weight(4, dz)).sum();
        assert!(
            close(narrow.get(Hills), column_weight),
            "only the dx = 4 column is hills"
        );
        assert!(wide.get(Hills) > 0.3, "half the wide kernel is past x = 16");
    }

    #[test]
    fn sample_weights_always_add_up_to_one() {
        let biome_at =
            |x: i32, z: i32| [Plains, Hills, Ocean, Lake][(x * 3 + z * 5).rem_euclid(4) as usize];
        for bits in [2, 4] {
            let w = sample_kernel(biome_at, &Kernel::tfc_9x9(), bits, 7, 3);
            assert!((w.total() - 1.0).abs() < 1e-9);
        }
    }

    // ---- compose ----

    fn weights(entries: &[(Biome, f64)]) -> BiomeWeights {
        let mut w = BiomeWeights::default();
        for &(b, x) in entries {
            w.add(b, x);
        }
        w
    }

    #[test]
    fn compose_matches_tfcs_worked_example() {
        let wide = weights(&[(Plains, 0.3), (Mountains, 0.4), (Hills, 0.2), (Ocean, 0.1)]);
        let narrow = weights(&[(Plains, 0.6), (Ocean, 0.4)]);
        let out = compose(&narrow, &wide);
        assert!(close(out.get(Plains), 0.6 * 0.3 / 0.9));
        assert!(close(out.get(Mountains), 0.6 * 0.4 / 0.9));
        assert!(close(out.get(Hills), 0.6 * 0.2 / 0.9));
        assert!(close(out.get(Ocean), 0.4));
        assert!(close(out.total(), 1.0));
    }

    #[test]
    fn a_group_absent_from_the_narrow_blend_gets_nothing() {
        // The wide blend sees ocean, but right here it's all land: no ocean at all.
        let wide = weights(&[(Plains, 0.5), (Ocean, 0.5)]);
        let narrow = weights(&[(Plains, 1.0)]);
        let out = compose(&narrow, &wide);
        assert_eq!(out.get(Ocean), 0.0);
        assert!(close(out.get(Plains), 1.0));
    }

    #[test]
    fn ocean_biomes_mix_with_each_other_at_the_wide_scale() {
        let wide = weights(&[(Ocean, 0.25), (DeepOcean, 0.25), (Plains, 0.5)]);
        let narrow = weights(&[(Ocean, 0.5), (Plains, 0.5)]);
        let out = compose(&narrow, &wide);
        assert!(close(out.get(Ocean), 0.25));
        assert!(
            close(out.get(DeepOcean), 0.25),
            "deep ocean shares the ocean's half"
        );
    }

    #[test]
    fn a_group_the_wide_blend_missed_keeps_its_narrow_weights() {
        // A small lake between wide samples: TFC would drop it and lose 20% of the weight.
        let wide = weights(&[(Plains, 1.0)]);
        let narrow = weights(&[(Plains, 0.8), (Lake, 0.2)]);
        let out = compose(&narrow, &wide);
        assert!(close(out.get(Lake), 0.2));
        assert!(close(out.total(), 1.0));
    }

    // ---- chunks ----

    #[test]
    fn a_uniform_world_blends_to_that_biome_everywhere() {
        let blend = blend_chunk(|_, _| Hills, 32, -48);
        for z in 0..16 {
            for x in 0..16 {
                let w = blend.column(x, z);
                assert!((w.get(Hills) - 1.0).abs() < 1e-9, "({x}, {z})");
            }
        }
    }

    #[test]
    fn column_weights_always_add_up_to_one() {
        let biome_at = |x: i32, z: i32| {
            if x + z / 3 < 40 {
                Plains
            } else if x < 70 {
                Mountains
            } else {
                Ocean
            }
        };
        let blend = blend_chunk(biome_at, 48, 16);
        for z in 0..16 {
            for x in 0..16 {
                assert!(
                    (blend.column(x, z).total() - 1.0).abs() < 1e-9,
                    "({x}, {z})"
                );
            }
        }
    }

    #[test]
    fn neighbouring_chunks_agree_along_their_shared_edge() {
        // The last column of one chunk and the first of the next are one block apart,
        // so their weights should be close: no seam.
        let biome_at = |x: i32, z: i32| if x * 2 + z < 50 { Plains } else { Mountains };
        let left = blend_chunk(biome_at, 0, 0);
        let right = blend_chunk(biome_at, 16, 0);
        for z in 0..16 {
            let (a, b) = (left.column(15, z), right.column(0, z));
            assert!(
                (a.get(Plains) - b.get(Plains)).abs() < 0.1,
                "row {z}: {a:?} vs {b:?}"
            );
        }
    }

    #[test]
    fn a_column_on_a_quart_sample_is_exactly_that_sample() {
        // Column (4, 8) sits on quart sample (2, 3): no interpolation at all.
        let biome_at = |x: i32, z: i32| if x < 20 && z < 10 { Plains } else { Ocean };
        let blend = blend_chunk(biome_at, 0, 0);
        assert_eq!(blend.column(4, 8), blend.quarts[2 + QUART_SAMPLES * 3]);
    }

    #[test]
    fn land_and_sea_stay_sharp_while_land_biomes_blend_wide() {
        // Plains and mountains meet at x = 0; land meets sea at z = 0. Measure how far
        // from each border the blend still mixes the two sides.
        let biome_at = |x: i32, z: i32| {
            if z >= 0 {
                Ocean
            } else if x < 0 {
                Plains
            } else {
                Mountains
            }
        };
        let column = |x: i32, z: i32| {
            let (cx, cz) = (x.div_euclid(16) * 16, z.div_euclid(16) * 16);
            blend_chunk(biome_at, cx, cz).column(x - cx, z - cz)
        };
        // 40 blocks into the land from the coast, there's no ocean left...
        assert_eq!(column(-100, -40).get(Ocean), 0.0);
        // ...but 40 blocks from the plains/mountains border, the other side still shows.
        assert!(column(-40, -200).get(Mountains) > 0.0);
    }

    /// A biome stack that's plains everywhere.
    struct AllPlains;

    impl Layer for AllPlains {
        fn area(&self, x0: i32, z0: i32, width: usize, height: usize) -> BiomeArea {
            BiomeArea::new(x0, z0, width, height, Plains)
        }
    }

    #[test]
    fn the_chunk_area_covers_everything_the_blend_reads() {
        let stack = AllPlains;
        for (min_x, min_z) in [(0, 0), (-16, 32), (160, -4096)] {
            let area = chunk_biome_area(&stack, min_x, min_z);
            // `get` panics outside the area, so this fails loudly if it's too small.
            blend_chunk(
                |x, z| area.get(block_to_quart(x), block_to_quart(z)),
                min_x,
                min_z,
            );
        }
    }
}
