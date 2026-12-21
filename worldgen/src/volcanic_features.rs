//! What lies on volcanoes: lava and hot water in their craters, fissures running down under
//! them with gems in their walls, rivulets of magma down their sides, pumice and obsidian
//! lying about, and lava springs (TFC's `cinder_cones`, `stratovolcanoes`, `tuyas`,
//! `volcanic` and `shield_volcanoes` feature lists, in the `large_features` of its volcanic
//! biomes, after the forests and before the lakes).
//!
//! The lists are the tables below, in TFC's order, each entry a placed feature: a
//! [`NearCentre`] says where on a volcano it goes (TFC's `tfc:volcano`, `tfc:tuya` and
//! `tfc:stratovolcano` placement modifiers), a [`Feature`] what it does:
//!
//! - **Craters** ([`Feature::Crater`], TFC's `flood_fill_lake` with `overfill`): lava, spring
//!   water or fresh water, filling the hollow at the volcano's centre to its brim. Same code
//!   as the lakes ([`crate::lakes::fill_hollow`]).
//! - **Fissures** ([`Feature::Fissure`], `FissureFeature`): one to three shafts of lava or
//!   spring water walled in basalt, stepping down from the crater to the bottom of the
//!   world, with gems scattered in the rock round them.
//! - **Rivulets** ([`Feature::Rivulet`], `RivuletFeature`): branching channels one block deep
//!   that find their own way downhill, their beds magma (or, on crater lakes, sulfur ore).
//! - **Patches** ([`Feature::Patch`], `random_patch`): pumice and obsidian shards.
//! - **Lava springs** ([`crate::springs::LAVA_SURFACE_SPRING`], `SpringFeature`).
//!
//! Every feature reads the chunk as generated. Features that TFC runs earlier in the same
//! chunk matter in two places, which are kept track of in `Earlier`: a rivulet doesn't cross
//! one already cut, and a fissure isn't stopped by a crater just filled.
//!
//! Departures from TFC:
//! - A rivulet's fluid keeps still. (Craters, which TFC fills as it does lakes, start flowing
//!   when their chunk loads: [`crate::fill::TerrainChunk::wake_fluid`].)
//! - Past the chunk's edge only the terrain's shape is known: a rivulet doesn't see water there
//!   once it's cutting its channel.
//!
//! Must not depend on the engine.

use crate::{
    biome::Biome,
    direction::Direction,
    features::{Condition, Ground, Placement, Placements, SoilChange, Step},
    fill::{TerrainBlock, TerrainChunk, WORLD_HEIGHT},
    fluid::Fluid,
    lakes::{Filling, REACH, fill_hollow},
    ore::{Mineral, Ore},
    placement::{Context, Modifier, feature_rng, place, walk},
    plants::Groundcover,
    rng::Rng,
    rock::{Rock, RockForm},
    springs::{LAVA_SURFACE_SPRING, place_springs},
    volcano::{
        CentredFeatures, CentredKind, VolcanoVariant,
        cells::{Cell, hash_double},
        centred_feature, variants,
    },
};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

const LAVA: TerrainBlock = TerrainBlock::Lava;
const SPRING_WATER: TerrainBlock = TerrainBlock::Water(Fluid::Spring);
const FRESH_WATER: TerrainBlock = TerrainBlock::Water(Fluid::Fresh);

// ---- where on a volcano ----

/// Where on a volcano a feature goes: TFC's `CenterOrDistanceToPlacement` (its
/// `tfc:volcano` and `tfc:tuya` modifiers) and `StratovolcanoPlacement`. Given a position,
/// it gives the volcano's centre if that's in the same chunk, or the position itself if
/// it's near enough to the centre, or nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NearCentre {
    /// The kind of volcano.
    pub kind: CentredKind,
    /// The one variant of stratovolcano it goes on, or `None` for any.
    pub variant: Option<VolcanoVariant>,
    /// The least and most its volcano's own random number may be (TFC's `hash_min` and
    /// `hash_max`, inclusive), which is how volcanoes of a variant differ: lava in one
    /// crater, spring water in the next, nothing in a third. Only for stratovolcanoes.
    pub hash: (f32, f32),
    /// The centre, or anywhere near it.
    pub spot: Spot,
}

/// Which spots of a volcano a [`NearCentre`] takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    /// The volcano's centre (TFC's `center`), or with `use_offset_center` the middle of a
    /// crater lake's island or of the nearest of Kelimutu's craters, each crater with its
    /// own random number.
    Centre {
        /// TFC's `use_offset_center`.
        offset: bool,
    },
    /// Anywhere the easing is over this (TFC's `min_easing`): 1 is the centre, 0 the foot.
    Within(f32),
    /// Anywhere the easing is between these, neither included (TFC's `min_easing` and
    /// `max_easing`): a ring round the centre.
    Ring(f32, f32),
}

/// What [`NearCentre`] looks at: the volcanoes' noises, and the biomes.
pub struct Volcanoes<'a> {
    /// The five kinds of centred feature.
    pub samplers: &'a CentredFeatures,
    /// The biome at a quart position.
    pub biome_at: &'a dyn Fn(i32, i32) -> Biome,
}

impl Volcanoes<'_> {
    /// The biome at a block column.
    fn biome(&self, x: i32, z: i32) -> Biome {
        (self.biome_at)(x >> 2, z >> 2)
    }
}

impl NearCentre {
    /// The column a position gives, if any.
    ///
    /// * `volcanoes`: The noises and biomes.
    /// * `x`, `z`: The position's column, in blocks.
    ///
    /// Returns the centre's column, or the position's own, or `None`.
    pub fn find(&self, volcanoes: &Volcanoes, x: i32, z: i32) -> Option<[i32; 2]> {
        let sampler = volcanoes.samplers.sampler(self.kind);
        let biome = volcanoes.biome(x, z);
        if !sampler.is_valid(biome) {
            return None;
        }
        let in_hash = |cell: &Cell, index: i32| {
            let hash = hash_double(cell.noise, index);
            (f64::from(self.hash.0)..=f64::from(self.hash.1)).contains(&hash)
        };
        // A centre only counts from its own chunk, and if its biome has the volcano too.
        let centre_here = |[cx, cz]: [i32; 2]| {
            let here = cx >> 4 == x >> 4 && cz >> 4 == z >> 4;
            (here && sampler.is_valid(volcanoes.biome(cx, cz))).then_some([cx, cz])
        };
        if self.kind == CentredKind::Stratovolcanoes {
            let cell = sampler.cells().cell(f64::from(x), f64::from(z));
            let variant = sampler.variant(&cell)?;
            if self.variant.is_some_and(|wanted| wanted != variant) {
                return None;
            }
            // These don't check that the cell holds a volcano at all, as TFC's don't.
            if self.spot == (Spot::Centre { offset: true }) {
                let (index, [cx, cz]) = match variant {
                    VolcanoVariant::CraterLake => (3200, variants::wizard_island(&cell)),
                    VolcanoVariant::Kelimutu => nearest_crater(&cell, x, z),
                    _ => (MAIN_HASH, [cell.x, cell.z]),
                };
                return in_hash(&cell, index)
                    .then(|| centre_here([cx as i32, cz as i32]))
                    .flatten();
            }
            if !in_hash(&cell, MAIN_HASH) {
                return None;
            }
        }
        let frequency = sampler.frequency(biome);
        match self.spot {
            Spot::Centre { .. } => {
                let [cx, _, cz] = sampler.centre(x, 0, z, frequency)?;
                centre_here([cx, cz])
            }
            Spot::Within(least) => {
                let easing = sampler.easing(x, z, frequency);
                (easing > least && easing < 1.0).then_some([x, z])
            }
            Spot::Ring(least, most) => {
                let easing = sampler.easing(x, z, frequency);
                (easing > least && easing < most).then_some([x, z])
            }
        }
    }
}

/// Which of a cell's random numbers [`NearCentre::hash`] is compared with.
const MAIN_HASH: i32 = 3199;

/// The middle of the nearest of Kelimutu's craters to a column, and which of the cell's
/// random numbers goes with it (TFC's `getKelimutuPositions`). Ties go to the second
/// crater over the first, and not to the third.
fn nearest_crater(cell: &Cell, x: i32, z: i32) -> (i32, [f64; 2]) {
    let distance = |[cx, cz]: [f64; 2]| {
        let (dx, dz) = (f64::from(x) - cx, f64::from(z) - cz);
        dx * dx + dz * dz
    };
    let mut craters = variants::kelimutu_craters(cell);
    let main = craters.next().expect("the main crater is always there");
    let second = craters.next().expect("so is the second");
    let mut nearest = if distance(main) < distance(second) {
        (MAIN_HASH, main)
    } else {
        (3201, second)
    };
    if let Some(third) = craters.next()
        && distance(third) < distance(nearest.1)
    {
        nearest = (3202, third);
    }
    nearest
}

// ---- the features ----

/// What a volcano's feature does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Feature {
    /// Something lying about: one patch in three chunks, ten tries each.
    Patch(Groundcover),
    /// Something filling the crater.
    Crater(Filling),
    /// Fissures down under the crater.
    Fissure {
        /// What fills them.
        fluid: TerrainBlock,
        /// The gems in their walls, one entry picked at random for the volcano (TFC's
        /// `simple_random_selector` over a list with repeats). `None` is a fissure without.
        gems: &'static [Option<Mineral>],
    },
    /// Rivulets down the sides.
    Rivulet {
        /// How many tries a chunk gets.
        count: u32,
        /// What their beds are made of.
        bed: RivuletBed,
    },
}

/// One of a volcano's placed features.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolcanicFeature {
    /// TFC's name for it.
    pub name: &'static str,
    /// Where on the volcano it goes; `None` for anywhere in the biome's chunks.
    pub place: Option<NearCentre>,
    /// What it does.
    pub feature: Feature,
}

/// What a rivulet's bed is made of: which rocks turn into what (the block maps of TFC's
/// rivulet configs). The rocks' hardened forms are in them too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RivuletBed {
    /// Basalt to its magma (`volcano_rivulet`, `tuya_rivulet`).
    BasaltMagma,
    /// The four rocks of stratovolcanoes to their magma, and tuff to andesite's
    /// (`stratovolcano_rivulet`).
    Magma,
    /// The four rocks of stratovolcanoes and tuff to sulfur ore (`sulfur_rivulet`).
    Sulfur,
    /// Any igneous rock to its magma (`ocean_ridge_rivulet`).
    IgneousMagma,
}

impl RivuletBed {
    /// What a block becomes in the bed, or `None` if it isn't in the map.
    ///
    /// * `block`: The block.
    pub fn turn(self, block: TerrainBlock) -> Option<TerrainBlock> {
        let TerrainBlock::Rock(rock, RockForm::Raw | RockForm::Hardened) = block else {
            return None;
        };
        let magma = |rock| Some(TerrainBlock::Rock(rock, RockForm::Magma));
        let volcanic = matches!(
            rock,
            Rock::Andesite | Rock::Dacite | Rock::Basalt | Rock::Rhyolite
        );
        match self {
            RivuletBed::BasaltMagma if rock == Rock::Basalt => magma(rock),
            RivuletBed::IgneousMagma if Rock::IGNEOUS.contains(&rock) => magma(rock),
            RivuletBed::Magma if volcanic => magma(rock),
            RivuletBed::Magma if rock == Rock::Tuff => magma(Rock::Andesite),
            RivuletBed::Sulfur if volcanic || rock == Rock::Tuff => {
                let sulfur = RockForm::Ore(Ore::Mineral(Mineral::Sulfur));
                Some(TerrainBlock::Rock(rock, sulfur))
            }
            _ => None,
        }
    }
}

/// A cinder cone's or tuya's crater or fissures.
const fn centre(kind: CentredKind) -> NearCentre {
    NearCentre {
        kind,
        variant: None,
        hash: (0.0, 1.0),
        spot: Spot::Centre { offset: false },
    }
}

/// Anywhere on a volcano with an easing over `least`.
const fn within(kind: CentredKind, least: f32) -> NearCentre {
    NearCentre {
        spot: Spot::Within(least),
        ..centre(kind)
    }
}

/// A stratovolcano's crater or fissures, if its random number is in `hash`.
const fn crater_of(variant: VolcanoVariant, hash: (f32, f32)) -> NearCentre {
    NearCentre {
        variant: Some(variant),
        hash,
        spot: Spot::Centre {
            offset: matches!(
                variant,
                VolcanoVariant::CraterLake | VolcanoVariant::Kelimutu
            ),
        },
        ..centre(CentredKind::Stratovolcanoes)
    }
}

/// A stratovolcano's sides.
const fn sides_of(variant: VolcanoVariant, least: f32, hash: (f32, f32)) -> NearCentre {
    NearCentre {
        spot: Spot::Within(least),
        ..crater_of(variant, hash)
    }
}

/// A placed feature at a place on a volcano.
const fn on(name: &'static str, place: NearCentre, feature: Feature) -> VolcanicFeature {
    VolcanicFeature {
        name,
        place: Some(place),
        feature,
    }
}

/// Lava or spring water to the brim, in place of any fresh water.
const fn brimful(block: TerrainBlock) -> Feature {
    Feature::Crater(Filling {
        block,
        replaces_water: true,
        overfill: true,
    })
}

const PUMICE: Feature = Feature::Patch(Groundcover::Pumice);
const OBSIDIAN_SHARD: Feature = Feature::Patch(Groundcover::ObsidianShard);

const TOPAZ: Option<Mineral> = Some(Mineral::Topaz);
const DIAMOND: Option<Mineral> = Some(Mineral::Diamond);
const SAPPHIRE: Option<Mineral> = Some(Mineral::Sapphire);
const EMERALD: Option<Mineral> = Some(Mineral::Emerald);

/// A cinder cone's or tuya's fissures (`random_volcano_fissure`, `random_tuya_fissure`).
const SMALL_FISSURE: Feature = Feature::Fissure {
    fluid: LAVA,
    gems: &[TOPAZ, TOPAZ, TOPAZ, DIAMOND, None, None, None, None],
};
/// A stratovolcano's lava fissures (`random_<variant>_fissure`).
const LAVA_FISSURE: Feature = Feature::Fissure {
    fluid: LAVA,
    gems: &[TOPAZ, TOPAZ, TOPAZ, DIAMOND, None, None],
};
/// A stratovolcano's hot water fissures (`random_<variant>_spring_water_fissure`).
const SPRING_FISSURE: Feature = Feature::Fissure {
    fluid: SPRING_WATER,
    gems: &[SAPPHIRE, SAPPHIRE, EMERALD, EMERALD, None, None],
};

/// TFC's `#tfc:feature/cinder_cones`, in order.
pub const CINDER_CONES: [VolcanicFeature; 5] = {
    use CentredKind::CinderCones as Cone;
    let rivulet = Feature::Rivulet {
        count: 2,
        bed: RivuletBed::BasaltMagma,
    };
    [
        on("volcano_rivulet", within(Cone, 0.7), rivulet),
        on("volcano_caldera", centre(Cone), brimful(LAVA)),
        on("random_volcano_fissure", centre(Cone), SMALL_FISSURE),
        on("cinder_cone_pumice_patch", within(Cone, 0.8), PUMICE),
        on(
            "cinder_cone_obsidian_shard_patch",
            within(Cone, 0.8),
            OBSIDIAN_SHARD,
        ),
    ]
};

/// TFC's `#tfc:feature/tuyas`, in order.
pub const TUYAS: [VolcanicFeature; 5] = {
    use CentredKind::Tuyas as Tuya;
    let rivulet = Feature::Rivulet {
        count: 2,
        bed: RivuletBed::BasaltMagma,
    };
    [
        on("tuya_rivulet", within(Tuya, 0.84), rivulet),
        on("tuya_caldera", centre(Tuya), brimful(LAVA)),
        on("random_tuya_fissure", centre(Tuya), SMALL_FISSURE),
        on("tuya_pumice_patch", within(Tuya, 0.8), PUMICE),
        on(
            "tuya_obsidian_shard_patch",
            within(Tuya, 0.8),
            OBSIDIAN_SHARD,
        ),
    ]
};

/// TFC's `#tfc:feature/stratovolcanoes`, in order.
pub const STRATOVOLCANOES: [VolcanicFeature; 23] = {
    use VolcanoVariant::{CraterLake, Fuji, Kelimutu, Tahoma};
    let anywhere = within(CentredKind::Stratovolcanoes, 0.8);
    const fn rivulet(count: u32, bed: RivuletBed) -> Feature {
        Feature::Rivulet { count, bed }
    }
    // The random numbers that give a volcano lava, and hot water.
    let (lava, hot) = ((0.0, 0.6), (0.8, 1.0));
    // Kelimutu's craters, each one lava, hot water or fresh.
    let (k_lava, k_hot, k_fresh) = ((0.0, 0.25), (0.25, 0.75), (0.75, 1.0));
    [
        on("stratovolcano_pumice_patch", anywhere, PUMICE),
        on(
            "stratovolcano_obsidian_shard_patch",
            anywhere,
            OBSIDIAN_SHARD,
        ),
        on("fuji_caldera", crater_of(Fuji, lava), brimful(LAVA)),
        on("fuji_spring", crater_of(Fuji, hot), brimful(SPRING_WATER)),
        on("kelimutu_lava", crater_of(Kelimutu, k_lava), brimful(LAVA)),
        on(
            "kelimutu_spring_water",
            crater_of(Kelimutu, k_hot),
            brimful(SPRING_WATER),
        ),
        on(
            "kelimutu_water",
            crater_of(Kelimutu, k_fresh),
            Feature::Crater(Filling {
                block: FRESH_WATER,
                replaces_water: false,
                overfill: true,
            }),
        ),
        on("tahoma_caldera", crater_of(Tahoma, lava), brimful(LAVA)),
        on(
            "tahoma_spring",
            crater_of(Tahoma, hot),
            brimful(SPRING_WATER),
        ),
        on(
            "wizard_island_lava",
            crater_of(CraterLake, lava),
            brimful(LAVA),
        ),
        on(
            "wizard_island_spring",
            crater_of(CraterLake, hot),
            brimful(SPRING_WATER),
        ),
        on("random_fuji_fissure", crater_of(Fuji, lava), LAVA_FISSURE),
        on(
            "random_fuji_spring_water_fissure",
            crater_of(Fuji, hot),
            SPRING_FISSURE,
        ),
        on(
            "random_tahoma_fissure",
            crater_of(Tahoma, lava),
            LAVA_FISSURE,
        ),
        // TFC has `hash_max` 0.8 here where the others have `hash_min`, so most of these
        // volcanoes get hot fissures under their lava, and those with hot craters none.
        on(
            "random_tahoma_spring_water_fissure",
            crater_of(Tahoma, (0.0, 0.8)),
            SPRING_FISSURE,
        ),
        on(
            "random_kelimutu_fissure",
            crater_of(Kelimutu, k_lava),
            LAVA_FISSURE,
        ),
        on(
            "random_kelimutu_spring_water_fissure",
            crater_of(Kelimutu, k_hot),
            SPRING_FISSURE,
        ),
        on(
            "random_crater_lake_fissure",
            crater_of(CraterLake, lava),
            LAVA_FISSURE,
        ),
        on(
            "random_crater_lake_spring_water_fissure",
            crater_of(CraterLake, hot),
            SPRING_FISSURE,
        ),
        on(
            "fuji_rivulet",
            sides_of(Fuji, 0.7, (0.0, 0.4)),
            rivulet(3, RivuletBed::Magma),
        ),
        on(
            "tahoma_rivulet",
            sides_of(Tahoma, 0.83, (0.0, 0.4)),
            rivulet(3, RivuletBed::Magma),
        ),
        on(
            "crater_lake_rivulet",
            sides_of(CraterLake, 0.6, (0.83, 1.0)),
            rivulet(1, RivuletBed::Magma),
        ),
        on(
            "crater_lake_sulfur",
            sides_of(CraterLake, 0.6, (0.83, 1.0)),
            rivulet(1, RivuletBed::Sulfur),
        ),
    ]
};

/// TFC's `#tfc:feature/shield_volcanoes`, in order: anywhere near one's biome.
pub const SHIELD_VOLCANOES: [VolcanicFeature; 2] = [
    VolcanicFeature {
        name: "pumice_shield_volcano_patch",
        place: None,
        feature: PUMICE,
    },
    VolcanicFeature {
        name: "obsidian_shard_shield_volcano_patch",
        place: None,
        feature: OBSIDIAN_SHARD,
    },
];

/// Whether a biome's volcanoes are of a kind with features: cinder cones, tuyas and
/// stratovolcanoes (the biomes with `#tfc:feature/volcanic`, the lava springs, are just the
/// ones with one of those three lists).
///
/// * `biome`: The biome.
pub fn has_lava_springs(biome: Biome) -> bool {
    has_cinder_cones(biome) || has_tuyas(biome) || has_stratovolcanoes(biome)
}

/// Whether a biome has the cinder cones' features ([`CINDER_CONES`]).
///
/// * `biome`: The biome.
pub fn has_cinder_cones(biome: Biome) -> bool {
    centred_feature(biome).is_some_and(|f| f.kind == CentredKind::CinderCones)
}

/// Whether a biome has the tuyas' features ([`TUYAS`]).
///
/// * `biome`: The biome.
pub fn has_tuyas(biome: Biome) -> bool {
    centred_feature(biome).is_some_and(|f| f.kind == CentredKind::Tuyas)
}

/// Whether a biome has the stratovolcanoes' features ([`STRATOVOLCANOES`]).
///
/// * `biome`: The biome.
pub fn has_stratovolcanoes(biome: Biome) -> bool {
    centred_feature(biome).is_some_and(|f| f.kind == CentredKind::Stratovolcanoes)
}

/// Whether a biome has the shield volcanoes' features ([`SHIELD_VOLCANOES`]): the shield
/// volcanoes and their shores, but not the icy ones.
///
/// * `biome`: The biome.
pub fn has_shield_volcanoes(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        ActiveShieldVolcano
            | DormantShieldVolcano
            | ExtinctShieldVolcano
            | AncientShieldVolcano
            | SunkenShieldVolcano
            | ShieldVolcanoShore
            | OldShieldVolcanoShore
    )
}

/// Whether a biome has some features.
pub type HasFeatures = fn(Biome) -> bool;

/// What this chunk's volcanic features have done so far that a later one would notice.
#[derive(Default)]
struct Earlier {
    /// The columns cut by rivulets: their top block is gone.
    cut: HashSet<[i32; 2]>,
    /// The cells filled in craters and changed by fissures.
    changed: Changed,
}

/// Every volcanic feature of a chunk, as [`Step::LargeFeatures`] placements: the lists of
/// whichever volcanic biomes are near, in TFC's order, each feature with its own random
/// numbers ([`feature_rng`]).
///
/// * `out`: Where the placements go.
/// * `ctx`: The chunk and what's around it.
/// * `volcanoes`: The volcanoes' noises, and the biomes.
/// * `nearby`: Whether any biome in or next to the chunk passes a test.
/// * `seed`: The world seed.
pub fn place_volcanic_features<G: Ground>(
    out: &mut Placements,
    ctx: &Context<G>,
    volcanoes: &Volcanoes,
    nearby: &dyn Fn(HasFeatures) -> bool,
    seed: u64,
) {
    // Most chunks have none: one look at the biomes, not five.
    if !nearby(|b| has_lava_springs(b) || has_shield_volcanoes(b)) {
        return;
    }
    let mut earlier = Earlier::default();
    let lists: [(HasFeatures, &[VolcanicFeature]); 3] = [
        (has_cinder_cones, &CINDER_CONES),
        (has_stratovolcanoes, &STRATOVOLCANOES),
        (has_tuyas, &TUYAS),
    ];
    for (has, list) in lists {
        if nearby(has) {
            for feature in list {
                place_feature(out, feature, ctx, volcanoes, &mut earlier, seed);
            }
        }
    }
    if nearby(has_lava_springs) {
        place_springs(out, &LAVA_SURFACE_SPRING, ctx, seed);
    }
    if nearby(has_shield_volcanoes) {
        for feature in &SHIELD_VOLCANOES {
            place_feature(out, feature, ctx, volcanoes, &mut earlier, seed);
        }
    }
}

/// Runs one feature in a chunk.
fn place_feature<G: Ground>(
    out: &mut Placements,
    feature: &VolcanicFeature,
    ctx: &Context<G>,
    volcanoes: &Volcanoes,
    earlier: &mut Earlier,
    seed: u64,
) {
    let (chunk_x, chunk_z) = ctx.chunk;
    let rng = &mut feature_rng(seed, feature.name, chunk_x, chunk_z);
    let find = |x, z| match feature.place {
        Some(near) => near.find(volcanoes, x, z),
        None => Some([x, z]),
    };
    // The craters and fissures ask from the chunk's corner.
    let corner = [16 * chunk_x, 16 * chunk_z];
    match feature.feature {
        Feature::Crater(filling) => {
            if let Some([x, z]) = find(corner[0], corner[1]) {
                let start = [x, ctx.ground.world_surface(x, z), z];
                let filled = fill_hollow(out, ctx.ground, ctx.chunk, start, filling);
                earlier
                    .changed
                    .extend(filled.into_iter().map(|pos| (pos, false)));
            }
        }
        Feature::Fissure { fluid, gems } => {
            // The gem is drawn before the place is known, as the selector does.
            let gem = gems[rng.below(gems.len() as u32) as usize];
            if let Some(centre) = find(corner[0], corner[1]) {
                place_fissures(
                    out,
                    ctx.ground,
                    &mut earlier.changed,
                    centre,
                    fluid,
                    gem,
                    rng,
                );
            }
        }
        Feature::Rivulet { count, bed } => {
            let modifiers = [Modifier::Count(count), Modifier::InSquare];
            place(&modifiers, ctx, rng, &mut |[x, _, z], rng| {
                if let Some(start) = find(x, z) {
                    place_rivulet(
                        out,
                        ctx.ground,
                        ctx.chunk,
                        &mut earlier.cut,
                        start,
                        bed,
                        rng,
                    );
                }
            });
        }
        Feature::Patch(item) => {
            let modifiers = [Modifier::Rarity(3), Modifier::InSquare];
            let patch = [
                Modifier::RandomPatch {
                    tries: 10,
                    xz_spread: 10,
                    y_spread: 1,
                },
                Modifier::Heightmap,
                Modifier::Replaceable,
            ];
            place(&modifiers, ctx, rng, &mut |pos, rng| {
                if find(pos[0], pos[2]).is_none() {
                    return;
                }
                walk(&patch, ctx, pos, rng, &mut |pos, _| {
                    out.push(
                        Step::LargeFeatures,
                        Placement {
                            pos,
                            block: TerrainBlock::Groundcover(item),
                            condition: Condition::ForestGroundcover,
                        },
                    );
                });
            });
        }
    }
}

// ---- fissures ----

/// The most fissures a volcano gets, how far apart they start, and how far they may wander
/// (the configs' `count` and `radius`).
const FISSURES: u32 = 3;
const FISSURE_RADIUS: i32 = 6;
/// How many tubes a fissure is made of (TFC's defaults): at least, and fewer than.
const FISSURE_PIECES: (u32, u32) = (10, 24);
/// The longest a tube can be, in every fissure.
const PIECE_LENGTH: u32 = 6;
/// Where a fissure ends (TFC y): 16 above the bottom of the world.
const FISSURE_BOTTOM: i32 = crate::fill::MIN_Y + 16;
/// How many tries of a gem are made for each one that counts, in every config.
const GEM_RARITY: u32 = 3;

/// The gems in the rock round a fissure (the configs' `decoration`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gems {
    /// Which gem.
    pub mineral: Mineral,
    /// How many tries each block of a tube gets, one in three of them made.
    pub tries: u32,
    /// How far out they go: less than this many blocks.
    pub radius: u32,
}

/// How a fissure is made (the arguments of TFC's `placeFissure`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fissure {
    /// How many tubes it's made of: at least, and fewer than.
    pub pieces: (u32, u32),
    /// The height it ends under (TFC y).
    pub bottom: i32,
    /// How far from the centre it may wander before it's turned back, in blocks.
    pub wander: i32,
    /// What fills it.
    pub inside: TerrainBlock,
    /// What its walls are made of.
    pub wall: TerrainBlock,
    /// The gems round it, if any.
    pub gems: Option<Gems>,
}

/// Cells that features have changed, and whether each is air now: what's different from the ground
/// as it was generated, for a feature that looks for caves.
pub type Changed = HashMap<[i32; 3], bool>;

/// One to [`FISSURES`] fissures under a volcano's centre (TFC's `FissureFeature.place`).
fn place_fissures(
    out: &mut Placements,
    ground: &impl Ground,
    changed: &mut Changed,
    [x, z]: [i32; 2],
    fluid: TerrainBlock,
    gem: Option<Mineral>,
    rng: &mut Rng,
) {
    let radius = FISSURE_RADIUS as u32;
    let fissure = volcanic_fissure(fluid, gem);
    for _ in 0..1 + rng.below(FISSURES) {
        let fx = x + spread(rng, radius);
        let fz = z + spread(rng, radius);
        let top = [fx, ground.world_surface(fx, fz), fz];
        place_fissure(out, ground, changed, top, [x, z], &fissure, rng);
    }
}

/// How a volcano's fissures are made: walled in raw basalt.
///
/// * `fluid`: What fills them.
/// * `gem`: The gem round them, if any.
fn volcanic_fissure(fluid: TerrainBlock, gem: Option<Mineral>) -> Fissure {
    Fissure {
        pieces: FISSURE_PIECES,
        bottom: FISSURE_BOTTOM,
        wander: FISSURE_RADIUS,
        inside: fluid,
        wall: TerrainBlock::Rock(Rock::Basalt, RockForm::Raw),
        gems: gem.map(|mineral| Gems {
            mineral,
            tries: 6,
            radius: 3,
        }),
    }
}

/// `nextInt(n) - nextInt(n)`: up to `n - 1` either way, likeliest none.
fn spread(rng: &mut Rng, n: u32) -> i32 {
    rng.below(n) as i32 - rng.below(n) as i32
}

/// One fissure (TFC's `FissureFeature.placeFissure`): tubes one block wide straight down,
/// each a step to the side of the last, walled in.
///
/// * `out`: Where the placements go.
/// * `ground`: The ground it's dug in: a cave stops it.
/// * `changed`: The cells changed before it: one left open stops it like a cave, one filled or
///   walled doesn't. Its own are added.
/// * `top`: The cell above its first block.
/// * `centre`: The column it stays near.
/// * `fissure`: How it's made.
/// * `rng`: Random numbers.
pub fn place_fissure(
    out: &mut Placements,
    ground: &impl Ground,
    changed: &mut Changed,
    mut top: [i32; 3],
    centre: [i32; 2],
    fissure: &Fissure,
    rng: &mut Rng,
) {
    let wall = fissure.wall;
    let put = |out: &mut Placements, changed: &mut Changed, pos, block| {
        changed.insert(pos, block == TerrainBlock::Air);
        out.push(
            Step::LargeFeatures,
            Placement {
                pos,
                block,
                condition: Condition::Always,
            },
        )
    };
    let air = |changed: &Changed, pos: [i32; 3]| {
        let [x, y, z] = pos;
        match (changed.get(&pos), ground.block(x, y, z)) {
            (Some(&air), _) => air,
            (None, Some(block)) => block == TerrainBlock::Air,
            (None, None) => !ground.solid(x, y, z) && !ground.water(x, y, z),
        }
    };
    let (least, most) = fissure.pieces;
    for _ in 0..least + rng.below(most - least) {
        let [x, y, z] = top;
        let depth = 1 + rng.below(PIECE_LENGTH) as i32;
        for dy in 1..=depth {
            // TFC stops it here "before running into rivers": over any cave, in fact.
            if air(changed, [x, y - dy - 2, z]) {
                return;
            }
            let at = [x, y - dy, z];
            put(out, changed, at, fissure.inside);
            for side in Direction::HORIZONTAL {
                put(out, changed, side.step(at), wall);
            }
            let Some(gems) = fissure.gems else { continue };
            for _ in 0..gems.tries {
                if rng.below(GEM_RARITY) == 0 {
                    let gx = x + spread(rng, gems.radius);
                    let gy = y + spread(rng, 3) - dy;
                    let gz = z + spread(rng, gems.radius);
                    // It only turns rock, so it opens and shuts nothing.
                    let gem = Placement {
                        pos: [gx, gy, gz],
                        block: TerrainBlock::Air,
                        condition: Condition::Soil(SoilChange::Gem(gems.mineral)),
                    };
                    out.push(Step::LargeFeatures, gem);
                }
            }
        }
        // A step to the side, the cell there joining this tube's bottom to the next's top.
        let side = bounded_direction(rng, [x - centre[0], z - centre[1]], fissure.wander);
        top = side.step([x, y - depth, z]);
        put(out, changed, top, fissure.inside);
        put(out, changed, Direction::Up.step(top), wall);
        for wall_side in Direction::HORIZONTAL {
            if wall_side != side.opposite() {
                put(out, changed, wall_side.step(top), wall);
            }
        }
        if top[1] < fissure.bottom {
            break;
        }
    }
}

/// A random flat direction, turned back if it leads away from somewhere already too far
/// (TFC's `randomBoundedDirection`).
///
/// * `offset`: How far from the centre it starts, on x and z.
/// * `wander`: How far it may be.
fn bounded_direction(rng: &mut Rng, [dx, dz]: [i32; 2], wander: i32) -> Direction {
    let direction = Direction::HORIZONTAL[rng.below(4) as usize];
    let [step_x, _, step_z] = direction.offset();
    if dx * step_x + dz * step_z > wander {
        direction.opposite()
    } else {
        direction
    }
}

// ---- rivulets ----

/// A rivulet (TFC's `RivuletFeature.place`): from its start it goes step by step to a random
/// neighbour that's no higher, now and then leaving a branch to come back to, and each
/// column on its way becomes a [`Condition::Rivulet`].
///
/// * `out`: Where the placements go.
/// * `ground`: The ground it runs over.
/// * `chunk`: The chunk, in chunks: it may go [`REACH`] blocks out of it.
/// * `cut`: The columns rivulets have cut in this chunk: not crossed, and added to.
/// * `start`: The column it starts in.
/// * `bed`: What its bed is made of.
/// * `rng`: Random numbers.
pub fn place_rivulet(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    cut: &mut HashSet<[i32; 2]>,
    [x, z]: [i32; 2],
    bed: RivuletBed,
    rng: &mut Rng,
) {
    // The cell above each column's ground: TFC's `OCEAN_FLOOR_WG` height.
    let above = |x, z| ground.height(x, z) + 1;
    let inside = |x: i32, z: i32| {
        (16 * chunk_x - REACH..=16 * chunk_x + 15 + REACH).contains(&x)
            && (16 * chunk_z - REACH..=16 * chunk_z + 15 + REACH).contains(&z)
    };
    let start = [x, above(x, z), z];
    if ground.water(x, start[1] - 1, z) {
        return;
    }
    // Sorted, so the placements come out in the same order every time.
    let mut chosen = BTreeSet::new();
    let mut branches = VecDeque::from([start]);
    let mut extra = 12;
    while let Some(branch) = branches.pop_front() {
        let length = 5 + rng.below(8) + extra;
        extra = 0;
        let mut last = branch;
        chosen.insert(branch);
        for _ in 0..length {
            let mut next = None;
            let mut options = 0;
            for direction in Direction::HORIZONTAL {
                let [nx, ny, nz] = direction.step(last);
                if !inside(nx, nz) || ground.water(nx, ny - 1, nz) {
                    continue;
                }
                let height = above(nx, nz);
                let solid = ground.solid(nx, height - 1, nz) && !cut.contains(&[nx, nz]);
                if height <= ny && solid {
                    // Each option replaces the last with a fair chance: whichever is left
                    // is equally likely to be any of them.
                    options += 1;
                    if next.is_none() || rng.below(options) == 0 {
                        next = Some([nx, height, nz]);
                    }
                }
            }
            let Some(next) = next else { break };
            if options > 1 && rng.below(3) == 0 {
                branches.push_back(last);
            }
            let wet = ground.water(next[0], next[1] - 1, next[2]);
            if wet || !chosen.insert(next) {
                break;
            }
            last = next;
        }
    }
    for pos in chosen {
        cut.insert([pos[0], pos[2]]);
        out.push(
            Step::LargeFeatures,
            Placement {
                pos,
                block: TerrainBlock::Air,
                condition: Condition::Rivulet(bed),
            },
        );
    }
}

/// Cuts one column of a rivulet into a chunk (the end of TFC's `RivuletFeature.place`):
/// whatever stands on the ground is cleared, up to the first air or fluid; the top block
/// goes; and if the one under it is a rock the bed is made from, it and the one below become
/// the bed. What's cleared becomes the fluid beside it, if there's any, else air.
///
/// * `chunk`: The chunk.
/// * `at`: The cell above the ground, local; at least 3 up.
/// * `bed`: What the bed is made of.
pub fn cut_rivulet(chunk: &mut TerrainChunk, (x, y, z): (usize, usize, usize), bed: RivuletBed) {
    let clear = |chunk: &mut TerrainChunk, y: usize| {
        let beside = Direction::HORIZONTAL.into_iter().find_map(|side| {
            let [dx, _, dz] = side.offset();
            let nx = x.checked_add_signed(dx as isize).filter(|&n| n < 16)?;
            let nz = z.checked_add_signed(dz as isize).filter(|&n| n < 16)?;
            match chunk.get(nx, y, nz) {
                TerrainBlock::Lava => Some(LAVA),
                _ => chunk.fluid(nx, y, nz).map(TerrainBlock::Water),
            }
        });
        chunk.set(x, y, z, beside.unwrap_or(TerrainBlock::Air));
    };
    let open = |block| {
        matches!(
            block,
            TerrainBlock::Air | TerrainBlock::Water(_) | TerrainBlock::Lava
        )
    };
    let mut up = y;
    while up < WORLD_HEIGHT && !open(chunk.get(x, up, z)) {
        clear(chunk, up);
        up += 1;
    }
    clear(chunk, y - 1);
    if let Some(block) = bed.turn(chunk.get(x, y - 2, z)) {
        chunk.set(x, y - 2, z, block);
        chunk.set(x, y - 3, z, block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fill::{ChunkGenerator, MIN_Y},
        trees::tree::Only,
    };

    const BASALT: TerrainBlock = TerrainBlock::Rock(Rock::Basalt, RockForm::Raw);
    const ORIGIN: (i32, i32) = (0, 0);

    /// A chunk of basalt from y 0 up to each column's `top` (TFC y).
    fn basalt(top: impl Fn(i32, i32) -> i32) -> TerrainChunk {
        let mut chunk = TerrainChunk::new();
        for z in 0..16 {
            for x in 0..16 {
                let top = top(x, z);
                for y in 0..=top {
                    let y = (y - MIN_Y) as usize;
                    chunk.set(x as usize, y, z as usize, BASALT);
                }
                chunk.set_height(x as usize, z as usize, top);
            }
        }
        chunk
    }

    fn placed(out: &Placements) -> &[Placement] {
        out.step(Step::LargeFeatures)
    }

    // ---- where on a volcano ----

    /// The centres the chunks of a 15x15 square find from their corners.
    fn centres(near: NearCentre, (chunk_x, chunk_z): (i32, i32)) -> Vec<[i32; 2]> {
        let samplers = CentredFeatures::new(42);
        // The biome doesn't matter but for its kind: every chunk is in the same one.
        let biome = match near.kind {
            CentredKind::CinderCones => Biome::Canyons,
            _ => Biome::VolcanicOceanicMountains,
        };
        let volcanoes = Volcanoes {
            samplers: &samplers,
            biome_at: &|_, _| biome,
        };
        (-7..=7)
            .flat_map(|dx| (-7..=7).map(move |dz| (chunk_x + dx, chunk_z + dz)))
            .filter_map(|(cx, cz)| near.find(&volcanoes, 16 * cx, 16 * cz))
            .collect()
    }

    #[test]
    fn only_the_chunk_a_volcanos_centre_is_in_finds_it() {
        // Seed 42's cinder cone in the canyons.
        let found = centres(centre(CentredKind::CinderCones), (774 >> 4, -381 >> 4));
        assert_eq!(found.len(), 1, "{found:?}");
        let [x, z] = found[0];
        assert!((x - 774).abs() < 20 && (z + 381).abs() < 20, "{x}, {z}");
    }

    #[test]
    fn kelimutus_craters_are_each_found_once_by_one_of_its_three_fillings() {
        use VolcanoVariant::Kelimutu;
        let at = (1589 >> 4, 4630 >> 4);
        let all = |hash| centres(crater_of(Kelimutu, hash), at);
        let craters = all((0.0, 1.0));
        assert!((2..=3).contains(&craters.len()), "{craters:?}");
        let mut by_filling = [(0.0, 0.25), (0.25, 0.75), (0.75, 1.0)].map(all).concat();
        by_filling.sort();
        let mut sorted = craters;
        sorted.sort();
        assert_eq!(by_filling, sorted);
    }

    #[test]
    fn a_variants_features_stay_off_the_other_variants() {
        use VolcanoVariant::{CraterLake, Fuji};
        let at = (368 >> 4, 2203 >> 4);
        assert_eq!(centres(crater_of(Fuji, (0.0, 1.0)), at).len(), 1);
        assert!(centres(crater_of(CraterLake, (0.0, 1.0)), at).is_empty());
    }

    #[test]
    fn a_position_is_near_the_centre_only_if_its_easing_is_over_the_least() {
        let samplers = CentredFeatures::new(42);
        let volcanoes = Volcanoes {
            samplers: &samplers,
            biome_at: &|_, _| Biome::Canyons,
        };
        let near = within(CentredKind::CinderCones, 0.7);
        let [x, z] = centres(centre(CentredKind::CinderCones), (774 >> 4, -381 >> 4))[0];
        assert_eq!(near.find(&volcanoes, x + 3, z), Some([x + 3, z]));
        assert_eq!(near.find(&volcanoes, x + 90, z), None);
        let elsewhere = Volcanoes {
            samplers: &samplers,
            biome_at: &|_, _| Biome::Plains,
        };
        assert_eq!(near.find(&elsewhere, x + 3, z), None, "the wrong biome");
    }

    // ---- the lists ----

    #[test]
    fn every_feature_has_its_own_name_and_so_its_own_random_numbers() {
        let names: Vec<&str> = [
            &CINDER_CONES[..],
            &TUYAS,
            &STRATOVOLCANOES,
            &SHIELD_VOLCANOES,
        ]
        .concat()
        .iter()
        .map(|f| f.name)
        .collect();
        let unique: HashSet<&str> = names.iter().copied().collect();
        assert_eq!(unique.len(), names.len());
        assert_eq!(names.len(), 35);
    }

    #[test]
    fn the_biomes_are_the_ones_tfcs_lists_are_in() {
        use Biome::*;
        assert!(has_cinder_cones(DolineCanyons) && has_cinder_cones(RiftValley));
        assert!(has_stratovolcanoes(VolcanicIsland) && has_stratovolcanoes(OceanicVolcanicArc));
        assert!(has_stratovolcanoes(IceSheetVolcanicMountains));
        assert!(has_tuyas(Tuyas) && has_tuyas(IceSheetTuyasEdge));
        for biome in [Canyons, VolcanicMountains, IceSheetTuyas] {
            assert!(has_lava_springs(biome), "{biome:?}");
            assert!(!has_shield_volcanoes(biome), "{biome:?}");
        }
        for biome in [Plains, OceanAtolls, IceSheetShieldVolcano] {
            assert!(!has_lava_springs(biome), "{biome:?}");
            assert!(!has_shield_volcanoes(biome), "{biome:?}");
        }
        assert!(has_shield_volcanoes(ShieldVolcanoShore));
        assert!(has_lava_springs(Biome::ActiveShieldVolcano));
        assert!(!has_lava_springs(Biome::DormantShieldVolcano));
    }

    // ---- fissures ----

    #[test]
    fn a_fissure_goes_down_to_the_bottom_walled_in_and_never_wanders_far() {
        let chunk = basalt(|_, _| 100);
        for seed in 0..50 {
            let mut out = Placements::new(0, 0);
            let rng = &mut Rng::new(seed);
            let top = [8, 101, 8];
            place_fissure(
                &mut out,
                &Only(&chunk),
                &mut Changed::new(),
                top,
                [8, 8],
                &volcanic_fissure(LAVA, None),
                rng,
            );
            let lava: Vec<[i32; 3]> = placed(&out)
                .iter()
                .filter(|p| p.block == LAVA)
                .map(|p| p.pos)
                .collect();
            assert_eq!(lava[0], [8, 100, 8], "starting with the top block");
            // Each block of lava touches the last.
            for pair in lava.windows(2) {
                let d: i32 = (0..3).map(|i| (pair[0][i] - pair[1][i]).abs()).sum();
                assert!(d <= 1, "seed {seed}: {pair:?}");
            }
            for [x, y, z] in lava {
                // A step past the radius is turned back, so one more is the most.
                let far = (x - 8).abs().max((z - 8).abs());
                assert!(far <= FISSURE_RADIUS + 1, "seed {seed}: {far} out");
                assert!(y >= FISSURE_BOTTOM - PIECE_LENGTH as i32);
            }
        }
    }

    #[test]
    fn a_fissure_stops_over_a_cave_but_not_over_a_crater_just_filled() {
        let mut chunk = basalt(|_, _| 100);
        for z in 0..16 {
            for x in 0..16 {
                for y in 90..94 {
                    chunk.set(x, (y - MIN_Y) as usize, z, TerrainBlock::Air);
                }
            }
        }
        let lowest = |mut changed: Changed| {
            let mut out = Placements::new(0, 0);
            let rng = &mut Rng::new(5);
            place_fissure(
                &mut out,
                &Only(&chunk),
                &mut changed,
                [8, 101, 8],
                [8, 8],
                &volcanic_fissure(LAVA, None),
                rng,
            );
            placed(&out).iter().map(|p| p.pos[1]).min()
        };
        // Two blocks of rock are left over the cave's roof at 94.
        assert_eq!(lowest(Changed::new()), Some(96));
        let cells = |ys: std::ops::Range<i32>, air: bool| -> Changed {
            (0..16)
                .flat_map(|x| (0..16).map(move |z| (x, z)))
                .flat_map(|(x, z)| ys.clone().map(move |y| ([x, y, z], air)))
                .collect()
        };
        assert!(lowest(cells(90..94, false)) < Some(90));
        // And what an earlier fissure or pool left open stops it too.
        assert_eq!(lowest(cells(97..98, true)), Some(100));
    }

    #[test]
    fn gems_only_go_in_raw_igneous_and_metamorphic_rock_and_keep_the_rock() {
        let gem = SoilChange::Gem(Mineral::Topaz);
        let rocks = Rock::ALL
            .into_iter()
            .filter(|&r| gem.turn(TerrainBlock::Rock(r, RockForm::Raw)).is_some())
            .count();
        assert_eq!(rocks, 13);
        assert_eq!(
            gem.turn(BASALT),
            Some(TerrainBlock::Rock(
                Rock::Basalt,
                RockForm::Ore(Ore::Mineral(Mineral::Topaz))
            ))
        );
        assert_eq!(
            gem.turn(TerrainBlock::Rock(Rock::Basalt, RockForm::Gravel)),
            None
        );
        assert_eq!(gem.turn(LAVA), None);
    }

    // ---- rivulets ----

    /// The columns of a rivulet started at `start`, as the cell above each.
    fn rivulet(
        chunk: &TerrainChunk,
        cut: &mut HashSet<[i32; 2]>,
        start: [i32; 2],
        seed: u64,
    ) -> Vec<[i32; 3]> {
        let mut out = Placements::new(0, 0);
        let (bed, rng) = (RivuletBed::BasaltMagma, &mut Rng::new(seed));
        place_rivulet(&mut out, &Only(chunk), ORIGIN, cut, start, bed, rng);
        placed(&out).iter().map(|p| p.pos).collect()
    }

    #[test]
    fn a_rivulet_runs_downhill_and_never_back_up() {
        // A slope down to the east.
        let chunk = basalt(|x, _| 100 - x);
        for seed in 0..50 {
            let path = rivulet(&chunk, &mut HashSet::new(), [5, 8], seed);
            assert!(path.len() > 1, "seed {seed}");
            assert!(path.contains(&[5, 96, 8]), "its start");
            assert!(path.iter().all(|p| p[0] >= 5), "seed {seed}: {path:?}");
        }
    }

    #[test]
    fn a_rivulet_doesnt_cross_one_already_cut() {
        // A valley one column wide, running east: there's only one way to go.
        let chunk = basalt(|_, z| if z == 8 { 80 } else { 100 });
        let mut cut = HashSet::from([[10, 8]]);
        for seed in 0..50 {
            let path = rivulet(&chunk, &mut cut.clone(), [5, 8], seed);
            assert!(path.iter().all(|p| p[0] < 10), "seed {seed}: {path:?}");
        }
        let path = rivulet(&chunk, &mut cut, [5, 8], 1);
        assert!(path.iter().all(|p| cut.contains(&[p[0], p[2]])), "recorded");
    }

    #[test]
    fn a_cut_column_loses_its_top_and_what_stood_on_it_and_gets_a_bed_of_magma() {
        let mut chunk = basalt(|_, _| 70);
        let at = |y: i32| (y - MIN_Y) as usize;
        chunk.set(4, at(71), 4, TerrainBlock::Groundcover(Groundcover::Pumice));
        cut_rivulet(&mut chunk, (4, at(71), 4), RivuletBed::BasaltMagma);
        let magma = TerrainBlock::Rock(Rock::Basalt, RockForm::Magma);
        let column: Vec<TerrainBlock> = (67..=71).rev().map(|y| chunk.get(4, at(y), 4)).collect();
        let air = TerrainBlock::Air;
        assert_eq!(column, [air, air, magma, magma, BASALT]);
        // Beside lava, what's cleared fills with it.
        chunk.set(8, at(70), 7, LAVA);
        cut_rivulet(&mut chunk, (8, at(71), 8), RivuletBed::BasaltMagma);
        assert_eq!(chunk.get(8, at(70), 8), LAVA);
    }

    #[test]
    fn a_bed_turns_the_rocks_its_config_lists() {
        let raw = |rock| TerrainBlock::Rock(rock, RockForm::Raw);
        let magma = |rock| Some(TerrainBlock::Rock(rock, RockForm::Magma));
        use RivuletBed::*;
        assert_eq!(BasaltMagma.turn(raw(Rock::Basalt)), magma(Rock::Basalt));
        assert_eq!(BasaltMagma.turn(raw(Rock::Andesite)), None);
        assert_eq!(Magma.turn(raw(Rock::Tuff)), magma(Rock::Andesite));
        assert_eq!(Magma.turn(raw(Rock::Granite)), None);
        let sulfur = RockForm::Ore(Ore::Mineral(Mineral::Sulfur));
        assert_eq!(
            Sulfur.turn(raw(Rock::Tuff)),
            Some(TerrainBlock::Rock(Rock::Tuff, sulfur))
        );
        // Every magma made is of a rock that has one.
        for bed in [BasaltMagma, Magma] {
            for rock in Rock::ALL {
                if let Some(TerrainBlock::Rock(turned, _)) = bed.turn(raw(rock)) {
                    assert!(Rock::IGNEOUS.contains(&turned), "{turned:?}");
                }
            }
        }
    }

    // ---- lava springs ----

    #[test]
    fn a_cinder_cone_has_a_lake_of_lava_to_its_brim_and_magma_down_its_sides() {
        let generator = ChunkGenerator::new(42);
        let chunk = generator.generate(774 >> 4, -381 >> 4);
        let mut lava = 0;
        let mut surface = HashSet::new();
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
            // Above the lava that fills the deepest caves.
            for y in 10..WORLD_HEIGHT - 1 {
                if chunk.get(x, y, z) == LAVA {
                    lava += 1;
                    if chunk.get(x, y + 1, z) == TerrainBlock::Air {
                        surface.insert(y);
                    }
                }
            }
        }
        assert!(lava > 100, "{lava}");
        assert_eq!(surface.len(), 1, "level: {surface:?}");
    }

    #[test]
    fn land_without_volcanoes_has_none_of_this() {
        let generator = ChunkGenerator::new(42);
        let proto = generator.generate_proto(12, 2);
        let features = generator.features(&proto, 12, 2);
        assert!(placed(&features).iter().all(|p| {
            p.block != LAVA
                && !matches!(
                    p.condition,
                    Condition::Rivulet(_) | Condition::Spring { .. }
                )
        }));
    }
}
