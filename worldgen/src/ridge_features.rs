//! What's on an ocean ridge, where new rock comes up: rivulets of magma, and hydrothermal vents
//! (TFC's `ocean_ridge_rivulet` and `hydrothermal_vent_patch`, the ocean ridge biome's own).
//!
//! Both keep to within 32 blocks of the ridge's middle line.
//!
//! Must not depend on the engine.

use crate::{
    biome::Biome,
    biome_noise::OceanRidges,
    features::{Condition, Ground, Placement, Placements, Step},
    fill::TerrainBlock,
    placement::{Context, Modifier, feature_rng, place, walk},
    volcanic_features::{RivuletBed, place_rivulet},
};
use std::collections::HashSet;

/// How far from the middle of the ridge they go, in blocks (TFC's `tfc:ocean_ridge` placement).
const REACH: f64 = 32.0;

/// Whether a biome has them.
///
/// * `biome`: The biome.
pub fn has_ridge_features(biome: Biome) -> bool {
    biome == Biome::OceanRidge
}

/// A chunk's rivulets of magma, in the large features.
///
/// * `out`: Where the placements go.
/// * `ctx`: The chunk and what's around it.
/// * `ridges`: The ocean ridges.
/// * `seed`: The world seed.
pub fn place_ridge_rivulets<G: Ground>(
    out: &mut Placements,
    ctx: &Context<G>,
    ridges: &OceanRidges,
    seed: u64,
) {
    let (chunk_x, chunk_z) = ctx.chunk;
    let rng = &mut feature_rng(seed, "ocean_ridge_rivulet", chunk_x, chunk_z);
    let mut cut = HashSet::new();
    let modifiers = [Modifier::Count(2), Modifier::InSquare];
    place(&modifiers, ctx, rng, &mut |[x, _, z], rng| {
        if on_ridge(ridges, x, z) {
            let bed = RivuletBed::IgneousMagma;
            place_rivulet(out, ctx.ground, ctx.chunk, &mut cut, [x, z], bed, rng);
        }
    });
}

/// A chunk's hydrothermal vents, in the surface decoration.
///
/// * `out`: Where the placements go.
/// * `ctx`: The chunk and what's around it.
/// * `ridges`: The ocean ridges.
/// * `seed`: The world seed.
pub fn place_vents<G: Ground>(
    out: &mut Placements,
    ctx: &Context<G>,
    ridges: &OceanRidges,
    seed: u64,
) {
    const PATCH: [Modifier; 1] = [Modifier::RandomPatch {
        tries: 8,
        xz_spread: 4,
        y_spread: 2,
    }];
    let (chunk_x, chunk_z) = ctx.chunk;
    let rng = &mut feature_rng(seed, "hydrothermal_vent_patch", chunk_x, chunk_z);
    let modifiers = [Modifier::Rarity(12), Modifier::InSquare];
    place(&modifiers, ctx, rng, &mut |pos, rng| {
        if !on_ridge(ridges, pos[0], pos[2]) {
            return;
        }
        walk(&PATCH, ctx, pos, rng, &mut |[x, _, z], _| {
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos: [x, ctx.ground.height(x, z) + 1, z],
                    block: TerrainBlock::HydrothermalVent,
                    condition: Condition::OnBed,
                },
            );
        });
    });
}

/// Whether a column is near the middle of a ridge.
fn on_ridge(ridges: &OceanRidges, x: i32, z: i32) -> bool {
    (0.0..=REACH).contains(&ridges.distance(x.into(), z.into()))
}
