//! The surfaces of volcanoes and volcanic land: what TFC's surface builders make of shield
//! volcanoes and their lava flows, stratovolcanoes, cinder cones, tuff rings, tuyas and
//! atolls, and the volcanic soil of the land round them. [`crate::surface`] has every
//! other surface.
//!
//! **Two kinds of builder.** TFC wraps every biome's own builder in five more, one for
//! each kind of centred feature ([`crate::volcano`]), asked from the outside in: cinder
//! cones, tuyas, tuff rings, atolls, stratovolcanoes. The first whose feature reaches the
//! column builds it, whatever the column's own biome is; if none does, the biome's builder
//! ([`VolcanicSurfaces::ground`]) does, and if that isn't a volcanic one,
//! [`VolcanicSurfaces::build`] returns `None` and the column is left to
//! [`crate::surface`].
//!
//! **Layers.** An ordinary [`crate::surface::Surface`] is at most four layers, but a
//! stratovolcano's strata go down a hundred blocks or more. So these builders give a
//! column as a list of [`Material`]s from the top down ([`Layers`]), and the rock layers
//! take over below. A material isn't a block yet: soil turns to snow or gravel by each
//! block's own climate ([`crate::soil_surface`]), and the local rock's stand-ins are
//! swapped in later, as for other surfaces.
//!
//! **Crater lakes** stand far above the sea, and the ground there is the bed, under what
//! the height noise says (the water's level). [`VolcanicSurfaces::ground_and_water`] gives
//! both from the noise alone, so a chunk and its neighbours agree on them.
//!
//! Departures from TFC:
//! - TFC surfaces a crater lake in any cell of that shape, even one too common to hold a
//!   volcano, which leaves a slab of water floating over plain mountains. Here the cell
//!   has to hold one.
//! - The surface is built before the caves, so it's never broken by one (as for all our
//!   surfaces).
//! - Blue ice is plain ice, as packed ice is.
//! - An atoll's sand and rock meet at a height with a noise of its own: TFC seeds it from
//!   the order its biomes are registered in.
//! - No river beds on shield volcanoes yet, nor icebergs off their shores.
//!
//! This depends on the noise and the blocks' names only, never on a chunk.

use crate::{
    biome::Biome,
    biome_noise::{
        clamped_map, glaciated_shield_volcano, hills, lava_flow, shield_volcano_glacier_surface,
        shield_volcano_ice_sheet_surface, simplex,
    },
    fill::{ColumnWater, SEA_LEVEL_Y, TerrainBlock},
    fluid::Fluid,
    noise::Noise2D,
    region::hot_spot_intensity,
    rock::{Rock, RockForm},
    soil::Soil,
    soil_surface::{SoilContext, SoilState, SoilStates, hash},
    surface::{
        Coast, CoastZone, MAX_SOIL_DEPTH, SurfaceContext, SurfaceNoises, UNDERWATER_BELOW, coast,
        soil_depth, volcanic_sand,
    },
    volcano::{
        CentredFeatures, CentredKind, CentredSampler, ChunkFeatures, atoll_integrity,
        cells::{CellularLine, hash_double},
        rare_enough,
        variants::{SurfaceKind, SurfacePlan, VolcanoColumn},
    },
};

use TerrainBlock as T;

/// How far under the ground a shield volcano's or tuff ring's builder looks (TFC's
/// `actualMinSurfaceHeight`).
pub const REACH: i32 = 20;

// ---- materials ----

/// What one block of a volcanic surface is made of, before the climate at that block has
/// its say (TFC's `SurfaceState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    /// This block. `Stone` and `Gravel` are stand-ins for the local rock's.
    Block(TerrainBlock),
    /// Ground of one soil: grass if `top`, else dirt, or `dry` where it's too dry or cold
    /// for soil ([`SoilStates::single_soil`]).
    Soil {
        /// Whether it's the top block.
        top: bool,
        /// The soil: andisol on volcanoes, fluvisol on atolls.
        soil: Soil,
        /// The gravel or sand.
        dry: TerrainBlock,
    },
    /// Ground of whichever soil the climate gives ([`SoilStates::block_or`]).
    Climate {
        /// Which of the soil states.
        state: SoilState,
        /// The gravel or sand where it's too dry or cold for soil.
        dry: TerrainBlock,
    },
    /// This block, or snow where it's cold enough ([`SoilStates::snowy`]).
    Snowy(TerrainBlock),
    /// What a glacier pushes along: gravel with some cobble in it (TFC's `MORAINE` and
    /// `BASALT_MORAINE`).
    Moraine {
        /// Which rock's, or the local rock's if `None`.
        rock: Option<Rock>,
    },
    /// The local rock's sand with its gravel mixed in, or snow if `snowy` and it's cold enough
    /// (TFC's `SAND_AND_GRAVEL` and `SNOWY_SAND_AND_GRAVEL`).
    SandAndGravel {
        /// Whether snow can lie on it.
        snowy: bool,
    },
    /// The local rock's cobble, or snow where it's cold enough (TFC's `SNOWY_COBBLE`).
    SnowyCobble,
}

impl Material {
    /// The local rock, raw: what's there if a builder leaves a block alone.
    pub const STONE: Material = Material::Block(T::Stone);

    /// A rock in one of its forms.
    const fn rock(rock: Rock, form: RockForm) -> Self {
        Material::Block(T::Rock(rock, form))
    }

    /// Volcanic soil's top block, or `dry` (TFC's `VOLCANIC_TOP_GRASS_TO_...`).
    const fn volcanic_top(dry: TerrainBlock) -> Self {
        Material::Soil {
            top: true,
            soil: Soil::Andisol,
            dry,
        }
    }

    /// Volcanic soil under that, or `dry` (TFC's `VOLCANIC_MID_DIRT_TO_...`).
    const fn volcanic_mid(dry: TerrainBlock) -> Self {
        Material::Soil {
            top: false,
            soil: Soil::Andisol,
            dry,
        }
    }

    /// The block it is at one place.
    ///
    /// * `states`: The soil states.
    /// * `c`: The block's place and climate.
    /// * `local`: Looks up the rock there, for the materials with no stand-in of the local
    ///   rock's. Only called for those, as it costs more than the rest.
    ///
    /// Returns the block; `Stone` and `Gravel` still stand for the local rock's.
    pub fn at(
        self,
        states: &SoilStates,
        c: &SoilContext,
        local: impl FnOnce() -> Rock,
    ) -> TerrainBlock {
        match self {
            Material::Block(block) => block,
            Material::Soil { top, soil, dry } => states.single_soil(top, soil, dry, c),
            Material::Climate { state, dry } => states.block_or(state, dry, c),
            Material::Snowy(block) => states.snowy(block, c),
            Material::Moraine { rock } => {
                let [x, y, z] = c.pos;
                let form = if hash(729375982, x, y, z) & 127 > 96 {
                    RockForm::Cobble
                } else {
                    RockForm::Gravel
                };
                T::Rock(rock.unwrap_or_else(local), form)
            }
            Material::SandAndGravel { snowy } => {
                let [x, y, z] = c.pos;
                let block = if hash(728275914, x, y, z) & 127 > 48 {
                    T::Sand
                } else {
                    T::Gravel
                };
                if snowy { states.snowy(block, c) } else { block }
            }
            Material::SnowyCobble => states.snowy(T::Rock(local(), RockForm::Cobble), c),
        }
    }
}

/// Basalt in one of its forms.
const fn basalt(form: RockForm) -> TerrainBlock {
    T::Rock(Rock::Basalt, form)
}

/// A column's surface, block by block from the top down. Blocks below the last one are
/// the local rock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layers {
    /// The ground's top block (TFC y).
    top: i32,
    /// `blocks[i]` is the material at `top - i`.
    blocks: Vec<Material>,
}

impl Layers {
    /// A column nothing has been placed in.
    ///
    /// * `top`: Its top block.
    pub fn new(top: i32) -> Self {
        Self {
            top,
            blocks: Vec::new(),
        }
    }

    /// The ground's top block.
    pub fn top(&self) -> i32 {
        self.top
    }

    /// The material of a block at or below the top.
    ///
    /// * `y`: The block's world y.
    pub fn at(&self, y: i32) -> Material {
        debug_assert!(y <= self.top, "{y} is over the ground at {}", self.top);
        self.blocks
            .get((self.top - y) as usize)
            .copied()
            .unwrap_or(Material::STONE)
    }

    /// Places a material, if the block is in the ground.
    ///
    /// * `y`: The block's world y.
    /// * `material`: The material.
    pub fn set(&mut self, y: i32, material: Material) {
        if y > self.top {
            return;
        }
        let i = (self.top - y) as usize;
        if i >= self.blocks.len() {
            self.blocks.resize(i + 1, Material::STONE);
        }
        self.blocks[i] = material;
    }
}

// ---- the layered builders ----

/// The materials of a builder that lays soil in layers. TFC writes this loop out five
/// times (`NormalSurfaceBuilder`, `ShieldVolcanoSurfaceBuilder`, `TuffRingsSurfaceBuilder`,
/// `VolcanoVariants.buildNormalBatholithSurface`), the same but for these.
#[derive(Clone, Copy, Debug)]
pub struct Layering {
    /// The top block on land.
    pub top: Material,
    /// The soil under it.
    pub mid: Material,
    /// The second layer of soil on land.
    pub second: Material,
    /// The only block of soil on land almost too steep for any.
    pub thin: Material,
    /// The top block and the soil under water.
    pub under_water: Material,
    /// The second layer under water.
    pub second_under_water: Material,
    /// The rock under all that, and what's on land too steep for soil.
    pub rock: Material,
    /// How many blocks of `rock` there are, before the local rock.
    pub rock_depth: i32,
}

/// Lays a column's soil: one block of the top material, then [`soil_depth`] blocks of the
/// first layer, then the second layer (only if there was a first), then the rock. Soil thins
/// out fast on slopes, as on all of TFC's volcanoes.
///
/// * `c`: The column.
/// * `l`: The materials.
/// * `end`: The lowest block to place.
///
/// Returns the layers.
fn lay(c: &SurfaceContext, l: &Layering, end: i32) -> Layers {
    lay_at_least(c, l, -3, end)
}

/// Lays a column's soil like [`lay`].
///
/// * `c`: The column.
/// * `l`: The materials.
/// * `least`: What [`soil_depth`] gives on the steepest land: -3 where soil thins out fast
///   (TFC's `NormalSurfaceBuilder.ROCKY`), -1 elsewhere (`INSTANCE`).
/// * `end`: The lowest block to place.
///
/// Returns the layers.
pub fn lay_at_least(c: &SurfaceContext, l: &Layering, least: i32, end: i32) -> Layers {
    let wet = c.height < UNDERWATER_BELOW;
    let first = soil_depth(
        c.height,
        if wet { -1 } else { least },
        MAX_SOIL_DEPTH,
        c.slope,
    );
    let top = match (first, wet) {
        (..-1, _) => l.rock,
        (-1, true) => l.second_under_water,
        (_, true) => l.under_water,
        (-1, false) => l.thin,
        (_, false) => l.top,
    };
    let (mid, second) = if wet {
        (l.under_water, l.second_under_water)
    } else {
        (l.mid, l.second)
    };
    let second_depth = if first > 0 {
        soil_depth(c.height, 0, MAX_SOIL_DEPTH, c.slope)
    } else {
        0
    };
    let mut layers = Layers::new(c.height);
    let run = |material, count: i32| std::iter::repeat_n(material, count.max(0) as usize);
    layers.blocks = run(top, 1)
        .chain(run(mid, first))
        .chain(run(second, second_depth))
        .chain(run(l.rock, l.rock_depth))
        .take((c.height - end + 1).max(0) as usize)
        .collect();
    layers
}

/// A biome's own volcanic builder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ground {
    /// Volcanic soil over the local rock (TFC's `SimpleSurfaceBuilder.VOLCANIC_SOIL` and
    /// `ROCKY_VOLCANIC_SOIL`, which are the same).
    Soil,
    /// A shield volcano (`ShieldVolcanoSurfaceBuilder`): volcanic soil over basalt, with
    /// or without fresh lava flows (`ACTIVE`, `DORMANT`).
    Shield { lava: bool },
    /// A shield volcano's beach: black or green sand over its sandstone, then basalt
    /// (`SHORE`).
    Beach,
    /// A shield volcano under an ice sheet, or with glaciers on it
    /// (`IceSheetShieldVolcanoSurfaceBuilder`'s `ICE_SHEET` and `GLACIATED`).
    Icy { sheet: bool },
}

/// Which of a biome's builders works on a coast: TFC's `ShoreAndOceanSurfaceBuilder`
/// hands some zones to a volcanic builder.
///
/// * `coast`: The coast.
/// * `zone`: Where the column is on it.
///
/// Returns the builder, or `None` if it's an ordinary coast there.
fn coast_ground(coast: Coast, zone: CoastZone) -> Option<Ground> {
    match (coast, zone) {
        (Coast::VolcanicMountains, CoastZone::Land) => Some(Ground::Soil),
        (Coast::Volcanic, CoastZone::Beach) => Some(Ground::Beach),
        (Coast::Volcanic, CoastZone::Land) => Some(Ground::Shield { lava: true }),
        // TFC means active volcanoes' beaches to have lava flows too, but its check for
        // them is never reached.
        (Coast::ActiveVolcanic, CoastZone::Land) => Some(Ground::Shield { lava: false }),
        _ => None,
    }
}

// ---- the columns ----

/// A column for these builders: the ordinary surface's context, and what volcanoes add.
#[derive(Clone, Copy, Debug)]
pub struct VolcanicContext<'a> {
    /// The column. Its height is what the noise gives, a crater lake's water included.
    pub surface: SurfaceContext,
    /// The height before the centred features, cut to a whole block (TFC's
    /// `preVolcanicHeight`).
    pub pre_volcanic_height: i32,
    /// The share of the column's biome in its blend (TFC's `localBiomeWeights`): shield
    /// volcanoes' basalt and tuff rings' tuff thin out with it at the biome's edge.
    pub weight: f64,
    /// The centred features round the chunk.
    pub features: &'a ChunkFeatures,
}

/// A centred feature whose builder comes before the atolls' and stratovolcanoes', and
/// reaches the column.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Small {
    /// A cinder cone, and how near its centre the column is.
    CinderCone(f32),
    /// A tuya.
    Tuya,
    /// A tuff ring.
    TuffRing,
}

/// The noises of the volcanic builders, for one world.
pub struct VolcanicSurfaces {
    /// Where active shield volcanoes have lava flows.
    lava_flow: Box<dyn Noise2D>,
    /// What the flows are made of (TFC's `lavaFlowMaterial`).
    lava_material: Box<dyn Noise2D>,
    /// How far up and down an atoll's sand and rock meet (its `heightNoise`).
    atoll_height: Box<dyn Noise2D>,
    /// A stratovolcano's layers of rock (TFC's `Cellular1D` with a spread of 0.25).
    strata: CellularLine,
    /// The rock of an icy shield volcano.
    glacier_base: Box<dyn Noise2D>,
    /// The top of the ice on one under an ice sheet.
    sheet_surface: Box<dyn Noise2D>,
    /// The top of the glaciers on one that isn't.
    glacier_surface: Box<dyn Noise2D>,
}

impl VolcanicSurfaces {
    /// The builders' noises.
    ///
    /// * `seed`: The world seed.
    ///
    /// Returns them.
    pub fn new(seed: u64) -> Self {
        let hot = || hot_spot_intensity(seed as u32);
        let sheet = || hills(seed, 23.0, 38.0);
        Self {
            lava_flow: lava_flow(seed).boxed(),
            lava_material: simplex(seed, 0).octaves(2).spread(0.25).boxed(),
            atoll_height: simplex(seed, 0xa7_0110)
                .octaves(2)
                .spread(f64::from(0.1f32))
                .scaled(-4.0, 4.0)
                .boxed(),
            strata: CellularLine::new(seed, 0.25),
            glacier_base: glaciated_shield_volcano(seed, hot()).boxed(),
            sheet_surface: sheet()
                .max(shield_volcano_ice_sheet_surface(seed, hot()))
                .boxed(),
            glacier_surface: sheet()
                .max(shield_volcano_glacier_surface(seed, hot()))
                .boxed(),
        }
    }

    /// The cinder cone, tuya or tuff ring a column is on, if any, in TFC's order.
    ///
    /// * `centred`: The world's centred features.
    /// * `features`: The ones round the chunk.
    /// * `x`, `z`: The column.
    /// * `height`: Its height.
    /// * `before`: Its height before the features.
    fn small_feature(
        centred: &CentredFeatures,
        features: &ChunkFeatures,
        [x, z]: [i32; 2],
        height: i32,
        before: i32,
    ) -> Option<Small> {
        let easing = |kind| {
            let feature = features.get(kind)?;
            Some(centred.sampler(kind).easing(x, z, feature.frequency))
        };
        if let Some(near) = easing(CentredKind::CinderCones)
            && near > 0.6
            && world_surface(height) > before
        {
            return Some(Small::CinderCone(near));
        }
        if easing(CentredKind::Tuyas).is_some_and(|near| 1.0 - near < 0.16) {
            return Some(Small::Tuya);
        }
        easing(CentredKind::TuffRings)
            .is_some_and(|near| near > 0.6)
            .then_some(Small::TuffRing)
    }

    /// How the stratovolcano round a column surfaces it, if there's one and it does.
    ///
    /// * `centred`, `features`, `height`, `before`: As for the small features.
    /// * `x`, `z`: The column.
    ///
    /// Returns the plan, and the hash of the volcano's cell.
    fn stratovolcano(
        centred: &CentredFeatures,
        features: &ChunkFeatures,
        [x, z]: [i32; 2],
        height: i32,
        before: i32,
    ) -> Option<(SurfacePlan, f64)> {
        use crate::volcano::VolcanoVariant::CraterLake;
        let feature = features.get(CentredKind::Stratovolcanoes)?;
        let volcanoes = &centred.stratovolcanoes;
        let cell = volcanoes.cells().cell(f64::from(x), f64::from(z));
        let variant = volcanoes.variant(&cell)?;
        // TFC doesn't ask: see the module docs.
        if variant == CraterLake && !rare_enough(&cell, feature.frequency) {
            return None;
        }
        let column = VolcanoColumn {
            height_in: f64::from(before),
            x,
            z,
            max_diameter: volcanoes.max_diameter(&cell),
            scale_height: f64::from(feature.scale_height),
            base_height: f64::from(feature.base_height),
            cell: &cell,
        };
        // TFC's `oceanFloorHeight` is the sea floor, but on land the block over it.
        let top = if world_surface(height) == SEA_LEVEL_Y {
            height
        } else {
            height + 1
        };
        let plan = volcanoes.shapes().surface(variant, &column, top)?;
        Some((plan, cell.noise))
    }

    /// Where a column's ground is and what water is over it, once the builders have dug
    /// their lakes: a crater lake's bed and its water, or the fresh water an unbroken
    /// atoll's lagoon has on top. Everywhere else, what it was given.
    ///
    /// * `centred`: The world's centred features.
    /// * `features`: The ones round the chunk.
    /// * `x`, `z`: The column.
    /// * `height`: Its height from the noise.
    /// * `before`: Its height before the features.
    /// * `water`: The water over it otherwise.
    ///
    /// Returns its top solid block, and its water.
    pub fn ground_and_water(
        &self,
        centred: &CentredFeatures,
        features: &ChunkFeatures,
        [x, z]: [i32; 2],
        height: i32,
        before: i32,
        water: ColumnWater,
    ) -> (i32, ColumnWater) {
        let atoll = features.get(CentredKind::Atolls);
        if (atoll.is_none() && features.get(CentredKind::Stratovolcanoes).is_none())
            || Self::small_feature(centred, features, [x, z], height, before).is_some()
        {
            return (height, water);
        }
        let mut water = water;
        if let Some(feature) = atoll {
            let easing = centred.atolls.easing(x, z, feature.frequency);
            let cell = centred.atolls.cells().cell(f64::from(x), f64::from(z));
            water.lagoon = f64::from(easing) > 0.58
                && atoll_integrity(&cell) >= 1.0
                && height < SEA_LEVEL_Y - 1
                && water.fluid == Fluid::Salt;
            if self
                .atoll_base(easing, [x, z], before)
                .is_some_and(|lowest| height > lowest + 2)
            {
                return (height, water);
            }
        }
        match Self::stratovolcano(centred, features, [x, z], height, before) {
            Some((plan, _)) if plan.water > plan.start => {
                let fluid = if plan.spring {
                    Fluid::Spring
                } else {
                    Fluid::Fresh
                };
                let lake = ColumnWater {
                    level: plan.water + 1,
                    ..ColumnWater::still(fluid)
                };
                (plan.start, lake)
            }
            _ => (height, water),
        }
    }

    /// Builds a column's surface, if it's a volcanic one (the chain of builders in the
    /// module docs).
    ///
    /// * `centred`: The world's centred features.
    /// * `surfaces`: The ordinary surfaces, for the coasts.
    /// * `c`: The column.
    ///
    /// Returns its layers, down from its top solid block (under the water, in a crater
    /// lake), or `None` if [`SurfaceNoises::surface`] is to build it.
    pub fn build(
        &self,
        centred: &CentredFeatures,
        surfaces: &SurfaceNoises,
        c: &VolcanicContext,
    ) -> Option<Layers> {
        self.centred(centred, surfaces, c)
            .or_else(|| self.ground(surfaces, c))
    }

    /// As [`Self::build`], but only for the centred features, not the biome's own builder.
    ///
    /// * `centred`: The centred features' noises.
    /// * `surfaces`: The ordinary surfaces, for the shore.
    /// * `c`: The column.
    ///
    /// Returns its surface, or `None` if it's on none of them.
    pub fn centred(
        &self,
        centred: &CentredFeatures,
        surfaces: &SurfaceNoises,
        c: &VolcanicContext,
    ) -> Option<Layers> {
        let (s, before) = (&c.surface, c.pre_volcanic_height);
        let at = [s.x, s.z];
        match Self::small_feature(centred, c.features, at, s.height, before) {
            Some(Small::CinderCone(easing)) => return Some(cinder_cone(s, before, easing)),
            Some(Small::Tuya) => return Some(tuya(s, before)),
            Some(Small::TuffRing) => return Some(tuff_ring(s, c.weight)),
            None => {}
        }
        if let Some(layers) = self.atoll(centred, c) {
            return Some(layers);
        }
        if let Some((plan, noise)) = Self::stratovolcano(centred, c.features, at, s.height, before)
        {
            let shore = 4 + surfaces.tide(s.x, s.z);
            return Some(self.volcano(s, &plan, noise, shore));
        }
        None
    }

    /// The biome's own builder, for volcanic biomes.
    ///
    /// * `surfaces`: The ordinary surfaces, for the shore.
    /// * `c`: The column.
    ///
    /// Returns its surface, or `None` if the biome isn't volcanic.
    pub fn ground(&self, surfaces: &SurfaceNoises, c: &VolcanicContext) -> Option<Layers> {
        use Biome::*;
        let s = &c.surface;
        let ground = match s.biome {
            Canyons
            | DolineCanyons
            | VolcanicIsland
            | VolcanicMountains
            | VolcanicMountainLake
            | GlaciallyCarvedVolcanicMountains
            | GlaciallyCarvedVolcanicOceanicMountains => Ground::Soil,
            ActiveShieldVolcano => Ground::Shield { lava: true },
            DormantShieldVolcano | ExtinctShieldVolcano | AncientShieldVolcano
            | SunkenShieldVolcano => Ground::Shield { lava: false },
            IceSheetShieldVolcano => Ground::Icy { sheet: true },
            GlaciatedShieldVolcano => Ground::Icy { sheet: false },
            biome => {
                let coast = coast(biome)?;
                coast_ground(coast, surfaces.coast_zone(coast, s))?
            }
        };
        match ground {
            Ground::Icy { sheet } => {
                if world_surface(s.height) > SEA_LEVEL_Y {
                    return Some(self.icy_shield(c, sheet));
                }
                // Under the sea it's an old shield volcano's shore.
                let zone = surfaces.coast_zone(Coast::Volcanic, s);
                match coast_ground(Coast::Volcanic, zone) {
                    Some(ground) => Some(self.plain(c, ground)),
                    None => Some(sea_floor(s)),
                }
            }
            ground => Some(self.plain(c, ground)),
        }
    }

    /// A builder with no ice.
    fn plain(&self, c: &VolcanicContext, ground: Ground) -> Layers {
        let s = &c.surface;
        match ground {
            Ground::Soil => lay(s, &VOLCANIC_SOIL, s.height - REACH),
            Ground::Beach => {
                let (sand, sandstone) = volcanic_sand(s);
                shield(
                    c,
                    Material::Block(sand),
                    Material::Block(sand),
                    Material::Block(sandstone),
                    Material::Block(sand),
                )
            }
            Ground::Shield { lava } => self.shield_volcano(c, lava),
            Ground::Icy { .. } => unreachable!("built by `icy_shield`"),
        }
    }

    /// The slopes of a shield volcano (TFC's `ShieldVolcanoSurfaceBuilder`): volcanic
    /// soil over basalt. On an active one, `lava_flow` draws long ridges of fresh lava:
    /// gravel at their edges, then gravel and cobble, then bare basalt with a little
    /// cobble in the middle.
    ///
    /// * `c`: The column.
    /// * `lava`: Whether it's active.
    fn shield_volcano(&self, c: &VolcanicContext, lava: bool) -> Layers {
        use RockForm::{Cobble, Gravel, Raw};
        let fresh = |form: RockForm, under: RockForm, wet: RockForm| {
            shield(
                c,
                Material::Snowy(basalt(form)),
                Material::Block(basalt(form)),
                Material::Block(basalt(under)),
                Material::Block(basalt(wet)),
            )
        };
        if lava {
            let (x, z) = (f64::from(c.surface.x), f64::from(c.surface.z));
            let flow = self.lava_flow.get(x, z);
            if flow >= 0.40 {
                let material = self.lava_material.get(x, z);
                if flow >= 0.75 {
                    let form = if material > -0.6 { Raw } else { Cobble };
                    return fresh(form, Raw, Cobble);
                }
                if material > 0.0 {
                    return fresh(Gravel, Raw, Gravel);
                }
                if flow >= 0.50 {
                    return fresh(Cobble, Raw, Cobble);
                }
            }
        }
        shield(
            c,
            Material::volcanic_top(basalt(Gravel)),
            Material::volcanic_mid(basalt(Gravel)),
            Material::Block(basalt(Gravel)),
            Material::Block(basalt(Gravel)),
        )
    }

    /// A shield volcano above the sea with ice on it (TFC's
    /// `IceSheetShieldVolcanoSurfaceBuilder`): snow over ice down to the rock, moraine
    /// where the ice has run out, and an ordinary shield volcano where the rock stands
    /// out of the ice or it's too low for any.
    ///
    /// * `c`: The column.
    /// * `sheet`: Whether an ice sheet covers it, rather than glaciers high up.
    fn icy_shield(&self, c: &VolcanicContext, sheet: bool) -> Layers {
        let s = &c.surface;
        let (x, z) = (f64::from(s.x), f64::from(s.z));
        let (surface, lowest_ice) = if sheet {
            (&self.sheet_surface, SEA_LEVEL_Y)
        } else {
            (&self.glacier_surface, SEA_LEVEL_Y + 30)
        };
        let base = self.glacier_base.get(x, z).ceil() as i32;
        let surface = surface.get(x, z).ceil() as i32;
        let start = s.height + 1;
        if start < lowest_ice
            || f64::from(start) > f64::from(surface) + 2.5
            || f64::from(start) < f64::from(base) - 1.5
        {
            return self.shield_volcano(c, false);
        }

        const BASALT_MORAINE: Material = Material::Moraine {
            rock: Some(Rock::Basalt),
        };
        let mut layers = Layers::new(s.height);
        let mut ice_depth = 35;
        let top = s.height;
        let steep = soil_depth(top, -3, MAX_SOIL_DEPTH, s.slope) <= -1;
        match (steep, top) {
            // No ice on a steep slope of bare rock.
            (true, y) if y <= base => ice_depth = 0,
            (true, y) => layers.set(y, Material::Block(T::Ice)),
            (false, y) if y < base || y <= SEA_LEVEL_Y => layers.set(y, BASALT_MORAINE),
            (false, y) => layers.set(y, Material::Block(T::Snow)),
        }
        for y in (base - 22..top).rev() {
            let material = if y <= base {
                Material::rock(Rock::Basalt, RockForm::Raw)
            } else if ice_depth > 0 {
                ice_depth -= 1;
                Material::Block(T::Ice)
            } else {
                BASALT_MORAINE
            };
            layers.set(y, material);
        }
        layers
    }

    /// The lowest block of an atoll's own rock (TFC's `maxDepth`): under it is the old
    /// volcano the reef grew on, or the sea floor.
    ///
    /// * `easing`: How near the atoll's centre the column is.
    /// * `x`, `z`: The column.
    /// * `before`: The sea floor before the atoll.
    ///
    /// Returns it, or `None` off the atoll.
    fn atoll_base(&self, easing: f32, [x, z]: [i32; 2], before: i32) -> Option<i32> {
        if easing <= 0.0 {
            return None;
        }
        let random_height = self.atoll_height.get(f64::from(x), f64::from(z));
        let sea = f64::from(SEA_LEVEL_Y);
        let volcano = clamped_map(
            f64::from(easing),
            0.4,
            0.7,
            sea - 70.0,
            sea - 8.0 + random_height,
        ) as i32;
        Some(before.max(volcano))
    }

    /// An atoll (TFC's `AtollSurfaceBuilder`): grass on sand above the beach, sand down
    /// to a dozen blocks under the sea, then limestone or dolomite down to the old
    /// volcano it grew on. The sand is white, or three times in ten pink where it's wet
    /// and yellow elsewhere.
    ///
    /// Returns `None` off the reef.
    fn atoll(&self, centred: &CentredFeatures, c: &VolcanicContext) -> Option<Layers> {
        let feature = c.features.get(CentredKind::Atolls)?;
        let s = &c.surface;
        let easing = centred.atolls.easing(s.x, s.z, feature.frequency);
        let lowest = self.atoll_base(easing, [s.x, s.z], c.pre_volcanic_height)?;
        if s.height <= lowest + 2 {
            return None;
        }
        let (x, z) = (f64::from(s.x), f64::from(s.z));
        let random_height = self.atoll_height.get(x, z);
        let sea = f64::from(SEA_LEVEL_Y);

        let cell = centred.atolls.cells().cell(x, z);
        let sand = if hash_double(cell.noise, 6324) <= 0.7 {
            T::WhiteSand
        } else if s.climate.rainfall > 375.0 {
            T::PinkSand
        } else {
            T::YellowSand
        };
        let grass = Material::Soil {
            top: true,
            soil: Soil::Fluvisol,
            dry: sand,
        };
        let sand = Material::Block(sand);
        let rock = if hash_double(cell.noise, 624) > 0.7 {
            Rock::Dolomite
        } else {
            Rock::Limestone
        };
        let rock = Material::rock(rock, RockForm::Raw);

        let sandy = |y: i32| f64::from(y) > sea - 11.0 + random_height;
        let mut layers = Layers::new(s.height);
        layers.set(
            s.height,
            if s.height > SEA_LEVEL_Y + 2 {
                grass
            } else if sandy(s.height) {
                sand
            } else {
                rock
            },
        );
        let mut depth = 0;
        for y in (lowest..s.height).rev() {
            if f64::from(depth) < 5.0 + random_height && sandy(y) {
                layers.set(y, sand);
                depth += 1;
            } else {
                layers.set(y, rock);
                depth = 20;
            }
        }
        Some(layers)
    }

    /// The block of a stratovolcano's strata at a depth under the plain cone (TFC's
    /// `getStratifiedStoneBlock`): layers of tuff, a few of basalt, and the rest the
    /// volcano's own lava, andesite, dacite or rhyolite.
    ///
    /// * `depth`: How far under the cone.
    /// * `cell_noise`: The hash of the volcano's cell, which picks its lava.
    /// * `form`: Raw or gravel.
    fn stratum(&self, depth: i32, cell_noise: f64, form: RockForm) -> Material {
        let layer = self.strata.noise(f64::from(depth));
        let rock = if layer > 0.3 {
            Rock::Tuff
        } else if layer < -0.8 {
            Rock::Basalt
        } else {
            match hash_double(hash_double(cell_noise, 856), 9673) {
                n if n > 0.67 => Rock::Andesite,
                n if n > 0.33 => Rock::Dacite,
                _ => Rock::Rhyolite,
            }
        };
        Material::rock(rock, form)
    }

    /// A stratovolcano (TFC's `buildStrataSurfaceOnly`, `buildNormalSurfaceWithStrata`
    /// and `buildNormalBatholithSurface`).
    ///
    /// * `s`: The column.
    /// * `plan`: How its shape surfaces it.
    /// * `cell_noise`: The hash of its cell.
    /// * `shore`: Ground below this is gravel: the tide line plus 4.
    fn volcano(
        &self,
        s: &SurfaceContext,
        plan: &SurfacePlan,
        cell_noise: f64,
        shore: i32,
    ) -> Layers {
        let stratum = |y, form| self.stratum(plan.uneroded - y, cell_noise, form);
        let lake = plan.water > plan.start;
        match plan.kind {
            SurfaceKind::Batholith { granite } => {
                let rock = if granite {
                    Rock::Granite
                } else {
                    Rock::Diorite
                };
                let gravel = T::Rock(rock, RockForm::Gravel);
                let layering = Layering {
                    top: Material::volcanic_top(gravel),
                    mid: Material::volcanic_mid(gravel),
                    second: Material::Block(gravel),
                    thin: Material::Block(gravel),
                    under_water: Material::Block(gravel),
                    second_under_water: Material::Block(gravel),
                    rock: Material::rock(rock, RockForm::Raw),
                    rock_depth: i32::MAX,
                };
                lay(s, &layering, plan.base)
            }
            SurfaceKind::BareStrata => {
                let mut layers = Layers::new(s.height);
                for y in (plan.base..=plan.start.min(s.height)).rev() {
                    layers.set(y, stratum(y, RockForm::Raw));
                }
                layers
            }
            SurfaceKind::Strata => {
                let mut layers = Layers::new(if lake { plan.start } else { s.height });
                let mut ground = plan.start.min(s.height);
                if lake {
                    // The bed: gravel, and solid rock under it whatever was there.
                    layers.set(ground, stratum(ground, RockForm::Gravel));
                    for y in (ground - 5..ground).rev() {
                        layers.set(y, stratum(y, RockForm::Raw));
                    }
                    ground -= 1;
                }
                let gravelly = lake || ground < shore;
                let least = if gravelly { -1 } else { -3 };
                let soil = soil_depth(ground, least, MAX_SOIL_DEPTH, s.slope);
                for y in (plan.base..=ground).rev() {
                    let depth = ground - y;
                    let material = if depth > soil.max(0) || soil < -1 {
                        stratum(y, RockForm::Raw)
                    } else if gravelly || soil == -1 {
                        stratum(y, RockForm::Gravel)
                    } else if depth == 0 {
                        Material::volcanic_top(TUFF_GRAVEL)
                    } else {
                        Material::volcanic_mid(TUFF_GRAVEL)
                    };
                    layers.set(y, material);
                }
                layers
            }
        }
    }
}

/// Tuff gravel: what volcanic soil on a stratovolcano gives way to.
const TUFF_GRAVEL: TerrainBlock = T::Rock(Rock::Tuff, RockForm::Gravel);

/// The volcanic soil of the land round volcanoes, over the local rock.
const VOLCANIC_SOIL: Layering = Layering {
    top: Material::volcanic_top(T::Gravel),
    mid: Material::volcanic_mid(T::Gravel),
    second: Material::volcanic_mid(T::Gravel),
    thin: Material::volcanic_mid(T::Gravel),
    under_water: Material::Block(T::Gravel),
    second_under_water: Material::Block(T::Gravel),
    rock: Material::STONE,
    rock_depth: 0,
};

/// The first block over a column's ground or the sea (TFC's `startY`). Like
/// `WORLD_SURFACE_WG`, plus one.
///
/// * `height`: The ground's top block.
pub fn world_surface(height: i32) -> i32 {
    (height + 1).max(SEA_LEVEL_Y)
}

/// A volcanic peak that stands out of an ice sheet or glacier (what TFC's
/// `IceSheetSurfaceBuilder` gives `NormalSurfaceBuilder.ROCKY`): volcanic soil, or basalt
/// gravel where it's too cold or dry for any, then the local rock's gravel.
///
/// * `s`: The column.
pub fn volcanic_peak(s: &SurfaceContext) -> Layers {
    let gravel = Material::Block(T::Gravel);
    let layering = Layering {
        top: Material::volcanic_top(basalt(RockForm::Gravel)),
        mid: Material::volcanic_mid(basalt(RockForm::Gravel)),
        second: gravel,
        thin: gravel,
        under_water: gravel,
        second_under_water: gravel,
        rock: Material::STONE,
        rock_depth: 0,
    };
    lay(s, &layering, s.height - REACH)
}

/// The sea floor: ocean mud, in the ordinary builder's two layers (TFC's
/// `ShoreAndOceanSurfaceBuilder` well under the tide line).
fn sea_floor(s: &SurfaceContext) -> Layers {
    let mud = Material::Block(T::OCEAN_MUD);
    let layering = Layering {
        top: mud,
        mid: mud,
        second: mud,
        thin: mud,
        under_water: mud,
        second_under_water: mud,
        rock: Material::STONE,
        rock_depth: 0,
    };
    lay(s, &layering, s.height - REACH)
}

/// One shield volcano column (the private `buildSurface` of TFC's
/// `ShieldVolcanoSurfaceBuilder`), over up to 20 blocks of basalt.
///
/// * `c`: The column.
/// * `top`, `mid`, `under`, `wet`: TFC's `topState`, `midState`, `underState` and
///   `underWaterState`.
fn shield(
    c: &VolcanicContext,
    top: Material,
    mid: Material,
    under: Material,
    wet: Material,
) -> Layers {
    let layering = Layering {
        top,
        mid,
        // On land the second layer is the same soil again: TFC only changes it under
        // water.
        second: mid,
        thin: under,
        under_water: wet,
        second_under_water: under,
        rock: Material::rock(Rock::Basalt, RockForm::Raw),
        rock_depth: (f64::from(REACH) * c.weight) as i32,
    };
    lay(&c.surface, &layering, c.surface.height - REACH)
}

/// A tuff ring (TFC's `TuffRingsSurfaceBuilder`): volcanic soil over tuff, or black or
/// green sand down by the sea.
///
/// * `s`: The column.
/// * `weight`: Its biome's share: how much of 20 blocks of tuff there is.
fn tuff_ring(s: &SurfaceContext, weight: f64) -> Layers {
    let tuff = Material::rock(Rock::Tuff, RockForm::Raw);
    let (top, mid) = if world_surface(s.height) < SEA_LEVEL_Y + 3 {
        let sand = Material::Block(volcanic_sand(s).0);
        (sand, sand)
    } else {
        (VOLCANIC_SOIL.top, VOLCANIC_SOIL.mid)
    };
    let layering = Layering {
        top,
        mid,
        second: tuff,
        thin: tuff,
        under_water: Material::Block(TUFF_GRAVEL),
        second_under_water: Material::Block(TUFF_GRAVEL),
        rock: tuff,
        rock_depth: (f64::from(REACH) * weight) as i32,
    };
    lay(s, &layering, s.height - REACH)
}

/// A cinder cone (TFC's `CinderConeSurfaceBuilder`): bare basalt, 3 to 5 blocks of it,
/// thickest low down near the middle.
///
/// * `s`: The column.
/// * `before`: The ground before the cone.
/// * `easing`: How near the cone's centre it is, 0.6 to 1.
fn cinder_cone(s: &SurfaceContext, before: i32, easing: f32) -> Layers {
    let depth = soil_depth(s.height, 4, MAX_SOIL_DEPTH, s.slope);
    let depth = ((depth as f32 * (easing - 0.6) / 0.4) as i32).clamp(2, 11);
    let mut layers = Layers::new(s.height);
    for y in (s.height - depth).max(before - 5)..=s.height {
        layers.set(y, Material::rock(Rock::Basalt, RockForm::Raw));
    }
    layers
}

/// A tuya (TFC's `TuyaSurfaceBuilder`): basalt, as much of it as rises over the old
/// ground, down to 20 blocks under the top (TFC would take it to 40, but its builders are
/// stopped at 20).
///
/// * `s`: The column.
/// * `before`: The ground before the tuya.
fn tuya(s: &SurfaceContext, before: i32) -> Layers {
    let mut layers = Layers::new(s.height);
    for y in (s.height - REACH).max(before + 1)..=s.height {
        layers.set(y, Material::rock(Rock::Basalt, RockForm::Raw));
    }
    layers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{surface::ColumnClimate, volcano::VolcanoVariant};

    /// A material's name, as the Java harness writes them.
    fn name(m: Material) -> String {
        match m {
            Material::STONE => "stone/raw".into(),
            Material::Soil { top: true, .. } => "top".into(),
            Material::Soil { top: false, .. } => "mid".into(),
            Material::Block(T::Rock(rock, form)) => format!("{rock:?}/{form:?}").to_lowercase(),
            other => format!("{other:?}"),
        }
    }

    /// A column on dry, temperate ground.
    fn column(biome: Biome, height: i32, slope: f64) -> SurfaceContext {
        SurfaceContext {
            biome,
            height,
            x: 0,
            z: 0,
            climate: ColumnClimate {
                temperature: 12.0,
                rainfall: 300.0,
                rain_variance: 0.0,
                base_groundwater: 0.0,
            },
            sea_level_rock: Rock::Granite,
            slope,
        }
    }

    /// One of the Java harness's lines, worked out here: the runs of blocks from the top
    /// down, `none` if the volcano doesn't surface the column.
    fn stratovolcano_runs(
        centred: &CentredFeatures,
        ours: &VolcanicSurfaces,
        surfaces: &SurfaceNoises,
        (x, z, before, height, slope): (i32, i32, i32, i32, f64),
    ) -> (VolcanoVariant, String) {
        let volcanoes = &centred.stratovolcanoes;
        let cell = volcanoes.cells().cell(f64::from(x), f64::from(z));
        let variant = volcanoes.variant(&cell).expect("a volcano");
        let c = VolcanoColumn {
            height_in: f64::from(before),
            x,
            z,
            max_diameter: volcanoes.max_diameter(&cell),
            scale_height: 200.0,
            base_height: 12.0,
            cell: &cell,
        };
        let top = if world_surface(height) == SEA_LEVEL_Y {
            height
        } else {
            height + 1
        };
        let Some(plan) = volcanoes.shapes().surface(variant, &c, top) else {
            return (variant, "none".into());
        };
        let s = SurfaceContext {
            x,
            z,
            ..column(Biome::VolcanicMountains, height, slope)
        };
        let layers = ours.volcano(&s, &plan, cell.noise, 4 + surfaces.tide(x, z));
        let lake = plan.water > plan.start;
        let level = if lake { plan.water + 1 } else { SEA_LEVEL_Y };
        let highest = (level - 1).max(layers.top());
        let lowest = (height.min(before) - 25).max(-60);
        let mut runs: Vec<(String, i32)> = Vec::new();
        for y in (lowest..=highest).rev() {
            let block = if y > layers.top() {
                if lake && plan.spring {
                    "spring"
                } else {
                    "water"
                }
                .into()
            } else {
                name(layers.at(y))
            };
            match runs.last_mut() {
                Some((last, n)) if *last == block => *n += 1,
                _ => runs.push((block, 1)),
            }
        }
        let runs: Vec<_> = runs.iter().map(|(b, n)| format!("{b}*{n}")).collect();
        (variant, format!("{highest} {}", runs.join(" ")))
    }

    /// The runs of material in a column, top down.
    fn runs(layers: &Layers, depth: i32) -> Vec<(String, i32)> {
        let mut runs: Vec<(String, i32)> = Vec::new();
        for y in (layers.top() - depth + 1..=layers.top()).rev() {
            let block = name(layers.at(y));
            match runs.last_mut() {
                Some((last, n)) if *last == block => *n += 1,
                _ => runs.push((block, 1)),
            }
        }
        runs
    }

    /// A shield volcano column with no centred features near.
    fn shield_context(features: &ChunkFeatures, height: i32, weight: f64) -> VolcanicContext<'_> {
        VolcanicContext {
            surface: column(Biome::DormantShieldVolcano, height, 0.0),
            pre_volcanic_height: height,
            weight,
            features,
        }
    }

    /// Columns surfaced by TFC's own `VolcanoVariants.buildSurface` (compiled from its
    /// source with blocks as strings, against Minecraft 1.21.1's `Mth`), for seed 42 and
    /// volcanoes of base 12 and scale 200: (x, z, ground before, height, slope), then the
    /// top block's y and the runs of blocks down from it. 20 000 random columns were
    /// compared when this was written, and all agreed.
    #[test]
    fn stratovolcano_surfaces_match_tfcs() {
        let centred = CentredFeatures::new(42);
        let ours = VolcanicSurfaces::new(42);
        let surfaces = SurfaceNoises::new(42);
        #[rustfmt::skip]
        let cases = [
            ((10664, 15813, 95, 98, 13.5), "98 diorite/raw*4 stone/raw*25"),
            ((-15489, 1509, 61, 131, 13.5), "131 rhyolite/raw*15 tuff/raw*8 rhyolite/raw*8 tuff/raw*8 rhyolite/raw*12 basalt/raw*4 rhyolite/raw*8 tuff/raw*8 stone/raw*25"),
            ((-10269, 4713, 95, 106, 0.5), "106 top*1 mid*2 diorite/gravel*2 diorite/raw*7 stone/raw*25"),
            ((-1348, -12644, 40, 137, 0.5), "137 rhyolite/raw*4 basalt/raw*4 rhyolite/raw*16 tuff/raw*8 rhyolite/raw*8 tuff/raw*8 rhyolite/raw*12 basalt/raw*4 rhyolite/raw*8 tuff/raw*8 rhyolite/raw*4 tuff/raw*4 rhyolite/raw*8 tuff/raw*2 stone/raw*25"),
            ((-1977, -5388, 70, 115, 0.5), "115 water*4 tuff/gravel*3 rhyolite/gravel*1 rhyolite/raw*7 tuff/raw*4 rhyolite/raw*4 basalt/raw*8 rhyolite/raw*4 tuff/raw*4 rhyolite/raw*4 stone/raw*28"),
            ((-14926, -530, 61, 114, 0.5), "114 top*1 mid*1 rhyolite/raw*1 tuff/raw*4 rhyolite/raw*8 tuff/raw*4 rhyolite/raw*4 basalt/raw*8 rhyolite/raw*4 tuff/raw*4 rhyolite/raw*8 tuff/raw*4 rhyolite/raw*3 stone/raw*25"),
            ((-2401, 8819, 95, 156, 4.0), "156 top*1 tuff/raw*4 andesite/raw*4 basalt/raw*4 andesite/raw*16 tuff/raw*8 andesite/raw*8 tuff/raw*8 andesite/raw*9 stone/raw*25"),
            ((12337, -15970, 70, 123, 9.0), "123 rhyolite/gravel*1 rhyolite/raw*5 basalt/raw*4 rhyolite/raw*8 tuff/raw*8 rhyolite/raw*4 tuff/raw*4 rhyolite/raw*8 tuff/raw*4 rhyolite/raw*4 basalt/raw*4 stone/raw*25"),
            ((11647, -5745, 40, 115, 4.0), "115 spring*3 tuff/gravel*2 andesite/gravel*1 andesite/raw*3 tuff/raw*4 andesite/raw*8 tuff/raw*4 andesite/raw*4 basalt/raw*8 andesite/raw*4 tuff/raw*2 stone/raw*58"),
            ((14198, 13240, 40, 59, 0.5), "62 water*3 basalt/gravel*2 andesite/gravel*4 tuff/raw*7 andesite/raw*4 basalt/raw*3 stone/raw*25"),
            ((4602, -6503, 40, 45, 9.0), "62 water*17 tuff/gravel*3 andesite/raw*3 stone/raw*25"),
            ((-14382, 1065, 95, 95, 4.0), "none"),
        ];
        for (at, tfcs) in cases {
            let (variant, got) = stratovolcano_runs(&centred, &ours, &surfaces, at);
            assert_eq!(got, tfcs, "{variant:?} at {at:?}");
        }
    }

    #[test]
    fn a_shield_volcano_is_soil_over_basalt() {
        let ours = VolcanicSurfaces::new(42);
        let features = ChunkFeatures::default();
        // Flat and low: the top, then the soil's two layers of five, then 20 blocks of
        // basalt, stopped 20 under the top.
        let layers = ours.shield_volcano(&shield_context(&features, 65, 1.0), false);
        let expected = [
            ("top", 1),
            ("mid", 10),
            ("basalt/raw", 10),
            ("stone/raw", 9),
        ];
        assert_eq!(
            runs(&layers, 30),
            expected.map(|(b, n)| (b.to_string(), n)).to_vec()
        );
        // At the biome's edge the basalt is thinner.
        let layers = ours.shield_volcano(&shield_context(&features, 65, 0.25), false);
        assert_eq!(runs(&layers, 30)[2], ("basalt/raw".to_string(), 5));
    }

    #[test]
    fn a_steep_shield_volcano_is_bare_basalt() {
        let ours = VolcanicSurfaces::new(42);
        let features = ChunkFeatures::default();
        let mut c = shield_context(&features, 100, 1.0);
        c.surface.slope = 20.0;
        let layers = ours.shield_volcano(&c, false);
        assert_eq!(runs(&layers, 10), [("basalt/raw".to_string(), 10)]);
    }

    #[test]
    fn active_volcanoes_have_fresh_lava_and_soil() {
        let ours = VolcanicSurfaces::new(42);
        let features = ChunkFeatures::default();
        let (mut soil, mut fresh) = (0, 0);
        for x in (0..4000).step_by(40) {
            for z in (0..4000).step_by(40) {
                let mut c = shield_context(&features, 100, 1.0);
                (c.surface.x, c.surface.z) = (x, z);
                match ours.shield_volcano(&c, true).at(100) {
                    Material::Snowy(T::Rock(Rock::Basalt, _)) => fresh += 1,
                    Material::Soil { .. } => soil += 1,
                    other => panic!("{other:?}"),
                }
            }
        }
        assert!(fresh > 100 && soil > 100, "{fresh} fresh, {soil} soil");
    }

    #[test]
    fn a_tuff_ring_by_the_sea_is_sandy() {
        let beach = tuff_ring(&column(Biome::ShieldVolcanoShore, 64, 0.0), 1.0);
        assert!(matches!(
            beach.at(64),
            Material::Block(T::BlackSand | T::GreenSand)
        ));
        let slope = tuff_ring(&column(Biome::DormantShieldVolcano, 65, 0.0), 1.0);
        assert_eq!(name(slope.at(65)), "top");
        // Either way there's tuff under it, where a shield volcano has soil again.
        assert_eq!(runs(&slope, 12)[2], ("tuff/raw".to_string(), 6));
    }

    #[test]
    fn a_cinder_cone_is_thickest_in_the_middle() {
        let s = column(Biome::Canyons, 69, 0.0);
        let basalt = |easing| runs(&cinder_cone(&s, 50, easing), 20)[0].clone();
        assert_eq!(basalt(0.61), ("basalt/raw".to_string(), 3));
        assert_eq!(basalt(1.0), ("basalt/raw".to_string(), 5));
        // It never goes more than 5 under the old ground.
        let layers = cinder_cone(&s, 72, 1.0);
        assert_eq!(runs(&layers, 20)[0], ("basalt/raw".to_string(), 3));
    }

    #[test]
    fn a_tuya_is_basalt_down_to_the_old_ground() {
        let s = column(Biome::Tuyas, 100, 0.0);
        let basalt = |before| runs(&tuya(&s, before), 60)[0].clone();
        assert_eq!(basalt(90), ("basalt/raw".to_string(), 10));
        assert_eq!(basalt(40), ("basalt/raw".to_string(), 21));
    }

    #[test]
    fn layers_leave_out_what_is_over_the_ground() {
        let mut layers = Layers::new(70);
        layers.set(71, Material::Moraine { rock: None });
        assert_eq!(layers.at(70), Material::STONE);
        layers.set(67, Material::Moraine { rock: None });
        assert_eq!(layers.at(67), Material::Moraine { rock: None });
        assert_eq!(
            (layers.at(68), layers.at(0)),
            (Material::STONE, Material::STONE)
        );
    }
}
