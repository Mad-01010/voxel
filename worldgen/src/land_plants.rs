//! TFC's `land_plants` features that run from their own placements
//! ([`crate::placement`]): the column plants ([`crate::vines`]), the creeping plants
//! on land ([`crate::clinging::place_creeping_feature`]), the jungle vines
//! ([`crate::vines::place_jungle_vines`]) and the saguaro ([`crate::saguaro`]), in the
//! order of TFC's `land_plants` tag, which [`crate::plants::table::LAND_FEATURES`] lists.
//!
//! After the crops and the forest's sticks and pinecones come the forest's groundcover
//! items (TFC's `forest_plants`: [`crate::plants::table::FOREST_FEATURES`], the salt
//! lick), each a patch of the item on the ground. The rest of `land_plants` (crops,
//! forest litter, grasses, the flower patches, berry bushes and fruit trees) are placed by
//! their own modules.
//!
//! Must not depend on the engine.

use crate::{
    clinging::{CreepingFeature, place_creeping_feature},
    features::{Condition, Ground, Placement, Placements, Step},
    fill::TerrainBlock,
    placement::{Context, Modifier, feature_rng, place},
    plants::Groundcover,
    rng::Rng,
    saguaro::place_saguaros,
    vines::{ColumnFeature, place_column_feature, place_jungle_vines},
};

/// A placed feature whose configuration is all in its code: its name and placements.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedFeature {
    /// TFC's name for it.
    pub name: &'static str,
    /// Where it's tried in a chunk (its modifiers).
    pub placement: &'static [Modifier],
}

/// A forest groundcover feature: a patch of one item on the ground (a `random_patch` of a
/// `simple_block`, its placements flattened into one list).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundcoverFeature {
    /// TFC's name for the patch's placed feature.
    pub name: &'static str,
    /// The item.
    pub item: Groundcover,
    /// Where each item is tried (the patch's modifiers, its spread, and the item's own).
    pub placement: &'static [Modifier],
}

/// One of the features this module runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LandFeature {
    /// A weeping or twisting column plant.
    Column(&'static ColumnFeature),
    /// A creeping plant's cover or patch.
    Creeping(&'static CreepingFeature),
    /// The jungle vines.
    JungleVines(&'static PlacedFeature),
    /// The saguaro's patch.
    Saguaro(&'static PlacedFeature),
    /// A patch of a forest groundcover item.
    Groundcover(&'static GroundcoverFeature),
}

impl LandFeature {
    /// TFC's name for its placed feature.
    pub fn name(self) -> &'static str {
        match self {
            LandFeature::Column(f) => f.name,
            LandFeature::Creeping(f) => f.name,
            LandFeature::JungleVines(f) | LandFeature::Saguaro(f) => f.name,
            LandFeature::Groundcover(f) => f.name,
        }
    }
}

/// Runs features in a chunk, in order, each with its own random numbers
/// ([`feature_rng`]).
///
/// * `out`: Where the blocks go.
/// * `features`: The features ([`crate::plants::table::LAND_FEATURES`] or
///   [`crate::plants::table::FOREST_FEATURES`]).
/// * `ctx`: The chunk and what's around it.
/// * `seed`: The world seed.
///
/// Returns how many times a feature ran (a column tried, a patch started).
pub fn place_land_features<G: Ground>(
    out: &mut Placements,
    features: &[LandFeature],
    ctx: &Context<G>,
    seed: u64,
) -> usize {
    let (chunk_x, chunk_z) = ctx.chunk;
    features
        .iter()
        .map(|feature| {
            let rng = &mut feature_rng(seed, feature.name(), chunk_x, chunk_z);
            match *feature {
                LandFeature::Column(f) => place_column_feature(out, f, ctx, rng),
                LandFeature::Creeping(f) => place_creeping_feature(out, f, ctx, rng),
                LandFeature::JungleVines(f) => place_jungle_vines(out, f, ctx, rng),
                LandFeature::Saguaro(f) => place_saguaros(out, f, ctx, rng),
                LandFeature::Groundcover(f) => place_groundcover(out, f, ctx, rng),
            }
        })
        .sum()
}

/// Runs a forest groundcover feature in a chunk: the item at each position its
/// placements give, checked when the chunk is finished ([`Condition::ForestGroundcover`]:
/// TFC's `would_survive`).
///
/// * `out`: Where the items go.
/// * `feature`: The feature.
/// * `ctx`: The chunk and what's around it.
/// * `rng`: The feature's random numbers in this chunk.
///
/// Returns how many items it tried.
fn place_groundcover<G: Ground>(
    out: &mut Placements,
    feature: &GroundcoverFeature,
    ctx: &Context<G>,
    rng: &mut Rng,
) -> usize {
    let mut tried = 0;
    place(feature.placement, ctx, rng, &mut |pos, _| {
        tried += 1;
        out.push(
            Step::SurfaceDecoration,
            Placement {
                pos,
                block: TerrainBlock::Groundcover(feature.item),
                condition: Condition::ForestGroundcover,
            },
        );
    });
    tried
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plants::table::{FOREST_FEATURES, LAND_FEATURES};

    #[test]
    fn the_features_run_in_tfcs_land_plants_order() {
        let names: Vec<&str> = LAND_FEATURES.iter().map(|f| f.name()).collect();
        assert_eq!(
            names[..10],
            [
                "hanging_vines",
                "hanging_vines_cave",
                "spanish_moss",
                "saguaro_patch",
                "jungle_vines",
                "liana",
                "moss_cover",
                "reindeer_lichen_cover",
                "morning_glory_cover",
                "philodendron_cover"
            ]
        );
        assert!(names.contains(&"ivy_patch") && names.contains(&"arundo_forest"));
        let forest: Vec<&str> = FOREST_FEATURES.iter().map(|f| f.name()).collect();
        assert_eq!(forest, ["salt_lick_patch"]);
    }

    #[test]
    fn a_salt_lick_lies_dry_on_a_whole_top() {
        use crate::{
            features::apply,
            fill::{MIN_Y, TerrainChunk},
            fluid::Fluid,
        };
        let mut chunk = TerrainChunk::new();
        let ground = (64 - MIN_Y) as usize;
        for x in 0..16 {
            for z in 0..16 {
                chunk.set(x, ground, z, TerrainBlock::GRASS);
            }
        }
        chunk.set(3, ground + 1, 3, TerrainBlock::Water(Fluid::Fresh));
        let mut out = Placements::new(0, 0);
        for pos in [[1, 65, 1], [3, 65, 3], [5, 70, 5]] {
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos,
                    block: TerrainBlock::Groundcover(Groundcover::SaltLick),
                    condition: Condition::ForestGroundcover,
                },
            );
        }
        // On the grass, yes; in the water or in the air, no.
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), 1);
        assert_eq!(
            chunk.get(1, ground + 1, 1),
            TerrainBlock::Groundcover(Groundcover::SaltLick)
        );
    }
}
