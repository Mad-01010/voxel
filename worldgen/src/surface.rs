//! What the top few blocks of each column are made of: a small port of TFC's surface
//! builders, for the materials that don't depend on rock layers yet.
//!
//! **Coasts and sea floors** (TFC's `ShoreAndOceanSurfaceBuilder`) work by height
//! against the tide line, not by "is it under water":
//!
//! - well under the tide line (below `tide - 5`): **mud**, the sea floor;
//! - from there up to a few blocks above it (`tide + sand_height`): the shore's own
//!   material, coloured sand over sandstone on beaches, or sand and gravel on rockier
//!   coasts, depending on the climate;
//! - above that: ordinary land, grass and dirt.
//!
//! So a shore biome has a beach strip a few blocks high, with grass on any of it that
//! rises higher, and the sea floor goes from sand to mud as it deepens.
//!
//! An **ocean ridge** is new rock, so it's bare, and the mud gets thicker away from it.
//!
//! **Sand colours.** Beaches are yellow, red or brown in large patches (a very slow noise),
//! with rare white or pink sand, or black and green where the rock at sea level is dark
//! (mafic). Volcanic coasts are black, or green where it's very wet.
//!
//! **Ordinary land** (TFC's `NormalSurfaceBuilder`) is grass, then dirt, then a layer
//! of the local rock's gravel, then rock. How deep the dirt and gravel go depends on how
//! high and how steep the ground is ([`soil_depth`]): up to 5 blocks each on low, flat
//! ground, thinning to 2 by y = 130, and down to nothing on steep slopes. Mountains and
//! other rocky biomes thin out faster, so their slopes are bare rock. Under water it's
//! all gravel.
//!
//! **Lowlands and salt marshes** are a patchwork of grass and mud. **Mud and salt flats**
//! are dry mud and salt crust near sea level.
//!
//! **Climate** comes from the region grid, blended between grid points (TFC's chunk data),
//! so climate thresholds don't make 128-block squares.
//!
//! **The local rock.** `Stone`, `Gravel` and `Sand` here mean *the local rock's* raw
//! stone, gravel and sand. The rules don't know which rock that is; `ChunkGenerator`
//! swaps each one for the real block using the rock at that exact block
//! ([`crate::fill::local_rock`]), as TFC's `RAW`, `GRAVEL` and `SAND` surface states do.
//! So a gravel beach over basalt is basalt gravel, and a dune over chalk is white sand.
//!
//! **Soils by climate.** The grass, dirt and (on ordinary land) gravel here are stand-ins
//! for TFC's climate-sensitive soil states: each block's own rainfall and temperature
//! turn them into a soil's grass or dirt, snow, gravel or coarse dirt
//! ([`crate::soil_surface`]).
//!
//! **Volcanoes and volcanic land** are built by [`crate::volcanic_surface`], which is
//! asked first, **ice sheets and glaciers** by [`crate::ice_surface`], asked next, then **badlands,
//! mesas and the like** by [`crate::dry_surface`], **burren and shilin karst** by
//! [`crate::karst_surface`], and **patterned ground and stone circles** by
//! [`crate::frost_surface`]. The rules here only fill in for them if they're asked directly.
//!
//! **Rivers** lay their own bed ([`river_bed`]) whatever biome they run through, as TFC's river
//! biome does: [`crate::fill`] says where.

use crate::{
    biome::Biome,
    biome_noise::{OceanRidges, clamped_map, simplex},
    blend::CHUNK_WIDTH,
    fill::{SEA_LEVEL_Y, TerrainBlock},
    groundwater::{BaseGroundwater, MAX_GROUNDWATER},
    noise::Noise2D,
    region::{
        RegionGenerator,
        units::{GRID_WIDTH_IN_BLOCKS, block_to_grid},
    },
    rng::Rng,
    rock::Rock,
    shore::tide_level,
};

use TerrainBlock as T;

/// What the top of a column is made of, from the surface down:
///
/// - `top`, one block;
/// - `under`, down to `depth` blocks in total (so `depth - 1` of them);
/// - `subsoil`, the next `subsoil_depth` blocks;
/// - then stone.
///
/// (`Stone`, `Gravel` and `Sand` are the local rock's; see the module docs.)
///
/// `depth` counts the top block, so it's always at least 1. Bare rock is
/// `{ top: Stone, under: Stone, depth: 1 }` with no subsoil.
///
/// Grass and dirt here ([`TerrainBlock::GRASS`], [`TerrainBlock::DIRT`]) are stand-ins
/// too: for TFC's climate-sensitive top and mid soil states, which pick each block's
/// soil, snow or gravel by its climate ([`crate::soil_surface`]). If `soil` is set, so
/// is `Gravel`: for the under state (gravel, or raw rock where it's frozen).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surface {
    pub top: TerrainBlock,
    pub under: TerrainBlock,
    pub depth: i32,
    pub subsoil: TerrainBlock,
    pub subsoil_depth: i32,
    /// Whether its `Gravel` is TFC's `UNDER_GRAVEL` state rather than plain gravel.
    pub soil: bool,
    /// What its grass and dirt are where it's too dry or cold for soil: gravel, or sand in some
    /// biomes (TFC's `TOP_GRASS_TO_SAND` and `MID_DIRT_TO_SAND`).
    pub dry: TerrainBlock,
}

impl Surface {
    /// A surface with no subsoil: `top`, then `under` to `depth` blocks, then stone.
    pub const fn new(top: TerrainBlock, under: TerrainBlock, depth: i32) -> Self {
        Self {
            top,
            under,
            depth,
            subsoil: T::Stone,
            subsoil_depth: 0,
            soil: false,
            dry: T::Gravel,
        }
    }

    /// The same surface, with its gravel as TFC's `UNDER_GRAVEL` state (ordinary land).
    pub const fn with_soil(self) -> Self {
        Self { soil: true, ..self }
    }

    /// The same surface, with sand where it's too dry or cold for soil.
    pub const fn with_dry_sand(self) -> Self {
        Self {
            dry: T::Sand,
            ..self
        }
    }

    /// The same surface with `subsoil_depth` blocks of `subsoil` under it.
    pub const fn with_subsoil(self, subsoil: TerrainBlock, subsoil_depth: i32) -> Self {
        Self {
            subsoil,
            subsoil_depth,
            ..self
        }
    }

    /// How many blocks down from the surface the stone starts.
    pub const fn total_depth(&self) -> i32 {
        self.depth + self.subsoil_depth
    }
}

/// No soil at all.
pub const BARE_ROCK: Surface = Surface::new(T::Stone, T::Stone, 1);
/// Ground below this is under water for the ordinary land rules (TFC's
/// `y < seaLevel - 1`): ground level with the top layer of water keeps its grass.
pub const UNDERWATER_BELOW: i32 = SEA_LEVEL_Y - 1;
/// The most blocks of dirt, or of gravel under it, ordinary land has.
pub const MAX_SOIL_DEPTH: i32 = 5;

// ---- climate ----

/// The climate at one column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnClimate {
    /// Average temperature, °C.
    pub temperature: f32,
    /// Average rainfall, mm. Most of TFC's rules go by groundwater instead
    /// ([`ColumnClimate::groundwater`]), which adds `base_groundwater`.
    pub rainfall: f32,
    /// How much rainfall swings between seasons, -1 to 1 (see
    /// [`crate::region::Point::rainfall_variance`]).
    pub rain_variance: f32,
    /// The groundwater a big river nearby adds, mm (TFC's base groundwater, see
    /// [`crate::groundwater`]): 0 away from rivers at least 12 blocks wide.
    pub base_groundwater: f32,
}

impl ColumnClimate {
    /// A mild, wettish climate: 10 °C, 250 mm, even rain all year (TFC's default
    /// colours use 10 °C and 250 mm too). For chunks made by hand.
    pub const MILD: ColumnClimate = ColumnClimate {
        temperature: 10.0,
        rainfall: 250.0,
        rain_variance: 0.0,
        base_groundwater: 0.0,
    };

    /// The groundwater, mm: the rainfall plus what rivers add (TFC's
    /// `SurfaceBuilderContext.groundWater`, which surface rules use). Not capped.
    pub fn groundwater(&self) -> f32 {
        self.rainfall + self.base_groundwater
    }

    /// The groundwater capped at 500 mm (TFC's `ChunkData.getAverageGroundwater`, which
    /// climate placements, forests and colour maps use).
    pub fn average_groundwater(&self) -> f32 {
        self.groundwater().min(MAX_GROUNDWATER)
    }
}

/// The climate around one chunk, from the four region grid points around it, and the
/// base groundwater of it and the 8 chunks around it.
///
/// As in TFC's chunk data, a grid point's climate is taken to sit at the grid point's
/// corner (exact grid position `(gx, gz)`), and columns blend between the four corners
/// around them. Base groundwater is per chunk ([`BaseGroundwater`]): a column reads its
/// own chunk's, as TFC reads the chunk data of the chunk a position is in. Until it's set
/// with [`ChunkClimate::set_base_groundwater`] it's none.
#[derive(Clone, Copy, Debug)]
pub struct ChunkClimate {
    /// The grid square the chunk is in: `corners[i][j]` is grid point `(gx + i, gz + j)`.
    gx: i32,
    gz: i32,
    corners: [[ColumnClimate; 2]; 2],
    /// The chunk itself, in chunks.
    chunk: (i32, i32),
    /// `base[i][j]` is chunk `(chunk.0 + i - 1, chunk.1 + j - 1)`'s base groundwater.
    base: [[BaseGroundwater; 3]; 3],
}

impl ChunkClimate {
    /// Reads the four grid points around the chunk whose minimum corner is `(min_x, min_z)`.
    /// A chunk (16 blocks) never crosses a grid line (every 128), so four are enough.
    pub fn gather(regions: &RegionGenerator, min_x: i32, min_z: i32) -> Self {
        let (gx, gz) = (block_to_grid(min_x), block_to_grid(min_z));
        let at = |gx: i32, gz: i32| {
            let region = regions.region_at(gx, gz);
            let p = region
                .at(gx, gz)
                .expect("a region contains the grid points it's found for");
            ColumnClimate {
                temperature: p.temperature,
                rainfall: p.rainfall,
                rain_variance: p.rainfall_variance,
                base_groundwater: 0.0,
            }
        };
        Self {
            gx,
            gz,
            corners: [
                [at(gx, gz), at(gx, gz + 1)],
                [at(gx + 1, gz), at(gx + 1, gz + 1)],
            ],
            chunk: (min_x.div_euclid(CHUNK_WIDTH), min_z.div_euclid(CHUNK_WIDTH)),
            base: [[BaseGroundwater::NONE; 3]; 3],
        }
    }

    /// The same climate everywhere, its base groundwater included: for tests.
    pub fn uniform(climate: ColumnClimate) -> Self {
        Self {
            gx: 0,
            gz: 0,
            corners: [[climate; 2]; 2],
            chunk: (0, 0),
            base: [[BaseGroundwater::NONE; 3]; 3],
        }
    }

    /// Sets the base groundwater of the chunk or one of the 8 around it.
    ///
    /// * `dx`, `dz`: Which chunk, from this one: each -1, 0 or 1.
    /// * `layer`: Its base groundwater.
    pub fn set_base_groundwater(&mut self, dx: i32, dz: i32, layer: BaseGroundwater) {
        assert!(
            (-1..=1).contains(&dx) && (-1..=1).contains(&dz),
            "not a neighbour"
        );
        self.base[(dx + 1) as usize][(dz + 1) as usize] = layer;
    }

    /// The base groundwater at block column `(x, z)`, from the chunk it's in: none
    /// beyond the 8 chunks around this one.
    fn base_groundwater(&self, x: i32, z: i32) -> f32 {
        let dx = x.div_euclid(CHUNK_WIDTH) - self.chunk.0;
        let dz = z.div_euclid(CHUNK_WIDTH) - self.chunk.1;
        if (-1..=1).contains(&dx) && (-1..=1).contains(&dz) {
            self.base[(dx + 1) as usize][(dz + 1) as usize].at(x, z)
        } else {
            0.0
        }
    }

    /// The climate at block column `(x, z)`: temperature, rainfall and rain variance
    /// blended between the four grid corners; base groundwater from its chunk's layer.
    pub fn at(&self, x: i32, z: i32) -> ColumnClimate {
        let grid = GRID_WIDTH_IN_BLOCKS as f32;
        let tx = (x as f32 / grid - self.gx as f32).clamp(0.0, 1.0);
        let tz = (z as f32 / grid - self.gz as f32).clamp(0.0, 1.0);
        let blend = |f: fn(&ColumnClimate) -> f32| {
            let c = &self.corners;
            let near = f(&c[0][0]) + tx * (f(&c[1][0]) - f(&c[0][0]));
            let far = f(&c[0][1]) + tx * (f(&c[1][1]) - f(&c[0][1]));
            near + tz * (far - near)
        };
        ColumnClimate {
            temperature: blend(|c| c.temperature),
            rainfall: blend(|c| c.rainfall),
            rain_variance: blend(|c| c.rain_variance),
            base_groundwater: self.base_groundwater(x, z),
        }
    }
}

// ---- which builder ----

/// The coastal builders: TFC's `ShoreAndOceanSurfaceBuilder` presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coast {
    /// The sea itself: mixed sand and gravel in the shallows, mud below.
    Ocean,
    /// The ridge along the middle of an ocean: bare new rock, with the mud getting thicker
    /// away from it.
    OceanRidge,
    /// Sandy beaches: coloured sand over sandstone.
    Sandy,
    /// Cliffs over a narrow strip of sand and gravel.
    SeaCliffs,
    /// Bare rock down to the water.
    RockyShore,
    /// Gravel at the foot of mountains.
    Mountains,
    /// Gravel at the foot of volcanic mountains.
    VolcanicMountains,
    /// Black (or green) volcanic sand.
    Volcanic,
    /// A narrow strip of black volcanic sand: active volcano coasts.
    ActiveVolcanic,
}

/// The coastal builder TFC gives a biome, if it has one.
pub fn coast(biome: Biome) -> Option<Coast> {
    use Biome::*;
    Some(match biome {
        Ocean | OceanAtolls | OceanReef | DeepOcean | DeepOceanAtolls | DeepOceanTrench
        | OceanicVolcanicArc => Coast::Ocean,
        OceanRidge => Coast::OceanRidge,
        Shore | TidalFlats | CoastalDunes | SetbackCliffs => Coast::Sandy,
        Embayments | SeaStacks | TerraceUpper | TerraceLower => Coast::SeaCliffs,
        RockyShores | GuanoIsland => Coast::RockyShore,
        OceanicMountains | OceanicMountainLake => Coast::Mountains,
        VolcanicOceanicMountains | VolcanicMountainIslands | VolcanicOceanicMountainLake => {
            Coast::VolcanicMountains
        }
        OldShieldVolcanoShore => Coast::Volcanic,
        ShieldVolcanoShore => Coast::ActiveVolcanic,
        _ => return None,
    })
}

impl Coast {
    /// How far above the tide line the shore's own material reaches, measured on dry land
    /// by the block above the ground (so its top block is one lower).
    fn sand_height(self) -> i32 {
        match self {
            Coast::SeaCliffs
            | Coast::Mountains
            | Coast::VolcanicMountains
            | Coast::ActiveVolcanic => 2,
            _ => 6,
        }
    }
}

/// Where on a coast a column is, by its height against the tide line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoastZone {
    /// Well under the tide line: mud.
    SeaFloor,
    /// Round the tide line: the shore's own material.
    Beach,
    /// Above that.
    Land,
}

/// Everything a surface rule needs to know about one column.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceContext {
    pub biome: Biome,
    /// The y of the column's top solid block.
    pub height: i32,
    pub x: i32,
    pub z: i32,
    pub climate: ColumnClimate,
    /// The rock at sea level in this column. TFC picks rare beach sand by it: dark
    /// (mafic) rock makes black or green beaches.
    pub sea_level_rock: Rock,
    /// How steep the ground is here: 0 when flat, around 13 for steep ground (see
    /// [`crate::slope::ChunkSlope`]).
    pub slope: f64,
}

/// How many blocks deep a layer of soil is (TFC's `calculateAltitudeSlopeSurfaceDepth`).
///
/// Starts from `max`, then:
/// - **altitude**: above `SEA_LEVEL_Y + 7` the most it can be falls, reaching 2 at
///   `SEA_LEVEL_Y + 67`;
/// - **slope**: steeper ground moves it from that most towards `min`, all the way at a
///   slope of 15;
/// - **under the sea**: deeper ground gets up to 40% more, so the sea floor's gravel is
///   thicker.
///
/// The result is truncated towards zero and kept within `min..=` the altitude's most.
/// `min` can be negative: the builders treat -1 and below as "fewer layers than usual".
///
/// * `y`: The surface height.
/// * `min`: The least it can be.
/// * `max`: The most it can be on low, flat ground ([`MAX_SOIL_DEPTH`]).
/// * `slope`: How steep the ground is.
pub fn soil_depth(y: i32, min: i32, max: i32, slope: f64) -> i32 {
    let sea = SEA_LEVEL_Y;
    let flatness = 1.0 - (slope / 15.0).clamp(0.0, 1.0);
    let deep_water = if y < sea {
        clamped_map((sea - y) as f64 / 15.0, 0.0, 0.4, 1.0, 1.4)
    } else {
        1.0
    };
    let most = if y < sea + 7 {
        max
    } else {
        clamped_map(
            y as f64,
            (sea + 7) as f64,
            (sea + 67) as f64,
            max as f64,
            2.0,
        ) as i32
    };
    let t = flatness * deep_water;
    // Not `clamp`, which panics if `most` is under `min`, as it is for a cinder cone high
    // up (its least is 4): Java's gives `most` then.
    ((min as f64 + t * (most - min) as f64) as i32)
        .max(min)
        .min(most)
}

/// Biomes whose soil thins out fast on slopes (TFC gives them `NormalSurfaceBuilder.ROCKY`):
/// mountains, highlands, tower karst and the like.
pub fn is_rocky(biome: Biome) -> bool {
    use Biome::*;
    biome.is_mountains()
        || matches!(
            biome,
            Highlands
                | MountainLake
                | OldMountainLake
                | TowerKarstPlains
                | TowerKarstCanyons
                | TowerKarstHills
                | TowerKarstHighlands
                | TowerKarstLake
                | TowerKarstBay
                | ExtremeDolinePlateau
                | ExtremeDolineMountains
        )
}

/// The five materials TFC's `NormalSurfaceBuilder` lays a column with. Nearly every other
/// builder is a choice of these.
#[derive(Clone, Copy, Debug)]
struct Soils {
    /// The top block on land (TFC's `topState`).
    top: TerrainBlock,
    /// The soil under it (`midState`).
    mid: TerrainBlock,
    /// The second layer, and the only block on land almost too steep for any (`underState`).
    under: TerrainBlock,
    /// The top block and first layer under water (`underWaterState`).
    wet: TerrainBlock,
    /// The second layer under water, and the only block of it on steep ground
    /// (`thinUnderWaterState`).
    deep_wet: TerrainBlock,
}

impl Soils {
    /// The same material throughout.
    const fn all(block: TerrainBlock) -> Self {
        Self {
            top: block,
            mid: block,
            under: block,
            wet: block,
            deep_wet: block,
        }
    }
}

/// Grass, dirt, gravel: ordinary ground.
const GROUND: Soils = Soils {
    top: T::GRASS,
    mid: T::DIRT,
    ..Soils::all(T::Gravel)
};

/// Lays a column (TFC's `NormalSurfaceBuilder`), with its odd edge cases kept.
///
/// With `first = soil_depth(height, min, 5, slope)` (`min` is -3 on rocky land, -1 on other
/// land and under water, below [`UNDERWATER_BELOW`]) and `second = soil_depth(height, 0, 5,
/// slope)`:
///
/// ```text
///               on land                               under water
/// first < -1    bare rock                             (can't be)
/// first == -1   one block of `under`, then rock       one of `deep_wet`
/// first == 0    one block of `top`, then rock         one of `wet`
/// first > 0     `top`, `first` of `mid`,              `wet`, `first` of `wet`,
///               `second` of `under`, then rock        `second` of `deep_wet`
/// ```
///
/// The `== 0` cases skip the lower layers because TFC only moves on to the next layer
/// after counting the current one down to zero, and a layer of zero never counts.
///
/// * `c`: The column.
/// * `rocky`: Whether its soil thins out fast on slopes ([`is_rocky`]).
/// * `soils`: The materials.
fn lay(c: &SurfaceContext, rocky: bool, soils: &Soils) -> Surface {
    let wet = c.height < UNDERWATER_BELOW;
    let (top, mid, under) = if wet {
        (soils.wet, soils.wet, soils.deep_wet)
    } else {
        (soils.top, soils.mid, soils.under)
    };
    let least = if rocky && !wet { -3 } else { -1 };
    let first = soil_depth(c.height, least, MAX_SOIL_DEPTH, c.slope);
    match first {
        ..-1 => BARE_ROCK,
        -1 => Surface::new(under, under, 1),
        0 => Surface::new(top, mid, 1),
        _ => {
            let second = soil_depth(c.height, 0, MAX_SOIL_DEPTH, c.slope);
            Surface::new(top, mid, 1 + first).with_subsoil(under, second)
        }
    }
}

/// Ordinary land: grass, dirt, then gravel, and all gravel under water (see [`lay`]).
///
/// * `c`: The column.
/// * `rocky`: Whether its soil thins out fast on slopes ([`is_rocky`]).
pub fn normal(c: &SurfaceContext, rocky: bool) -> Surface {
    let surface = lay(c, rocky, &GROUND);
    if c.height < UNDERWATER_BELOW || surface == BARE_ROCK {
        surface
    } else {
        surface.with_soil()
    }
}

/// The sea floor: fluvisol mud whatever the climate (TFC's `OCEAN_MUD` state).
///
/// * `c`: The column.
fn ocean_mud(c: &SurfaceContext) -> Surface {
    lay(c, false, &Soils::all(T::OCEAN_MUD))
}

/// Whether the banks of a biome's rivers can be sandy (TFC's
/// `BiomeExtension.hasSandyRiverShores`).
///
/// * `biome`: The biome the river runs through.
pub fn has_sandy_rivers(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        Plains
            | Hills
            | RiverValley
            | RollingHills
            | Highlands
            | Badlands
            | VolcanicIsland
            | River
            | DuneSea
            | GrassyDunes
            | WhorledCanyons
            | StairStepCanyons
            | Mesas
            | Buttes
            | Hoodoos
            | TowerKarstPlains
            | TowerKarstHills
            | ShilinPlains
            | ShilinCanyons
            | ShilinHills
            | ShilinHighlands
            | ShilinPlateau
            | DolinePlains
            | DolineHills
            | DolineRollingHills
            | DolineHighlands
            | CenotePlains
            | CenoteHills
            | CenoteRollingHills
            | ExtremeDolinePlateau
            | ShieldVolcanoShore
            | OldShieldVolcanoShore
            | Drumlins
            | Tuyas
            | KnobAndKettle
            | PatternedGround
            | InvertedPatternedGround
            | StoneCircles
    )
}

/// A river's bed and banks, in place of the surface of the biome it runs through (TFC's
/// `RiverSurfaceBuilder`): gravel, with grass where the bank is nearly level and the sand of
/// the rock at sea level where it slopes a little. Where the banks aren't sandy
/// ([`has_sandy_rivers`]), ordinary ground.
///
/// * `c`: The column; its biome is the one the river runs through.
pub fn river_bed(c: &SurfaceContext) -> Surface {
    if !has_sandy_rivers(c.biome) {
        return normal(c, false);
    }
    let top = if c.slope < 2.0 {
        T::GRASS
    } else if c.slope < 5.0 {
        c.sea_level_rock.sand()
    } else {
        T::Gravel
    };
    let soils = Soils {
        top,
        ..Soils::all(T::Gravel)
    };
    lay(c, false, &soils)
}

/// The sea floor on and round an ocean ridge (TFC's `OceanRidgeSurfaceBuilder`): new rock, too
/// young for any mud to have settled on it, then mud that gets thicker going out.
///
/// TFC does that by stopping the mud at a height that sinks from the sea's surface, 50 blocks
/// from the ridge, to 20 under the floor at 200. So how far out the mud starts goes by how
/// deep the floor is: 92 blocks for one 17 under the sea.
///
/// * `c`: The column, under water.
/// * `distance`: How far it is from the ridge's middle line ([`OceanRidges::distance`]).
fn ridge_floor(c: &SurfaceContext, distance: f64) -> Surface {
    if distance < 50.0 {
        return BARE_ROCK;
    }
    let (sea, deepest) = (f64::from(SEA_LEVEL_Y), f64::from(c.height - 20));
    let lowest = clamped_map(distance, 50.0, 200.0, sea, deepest) as i32;
    let depth = ocean_mud(c).total_depth().min(c.height - lowest + 1);
    if depth < 1 {
        BARE_ROCK
    } else {
        Surface::new(T::OCEAN_MUD, T::OCEAN_MUD, depth)
    }
}

// ---- the rules ----

/// The noises the surface rules use. Built once per world seed.
pub struct SurfaceNoises {
    seed: u64,
    tide: Box<dyn Noise2D>,
    /// Which sand colour, in patches thousands of blocks across. TFC's fixed seed: the
    /// same in every world.
    sand_variant: Box<dyn Noise2D>,
    /// Sand or gravel on mixed coasts. So slow it's nearly constant over a region; the
    /// climate decides most of it.
    sand_or_gravel: Box<dyn Noise2D>,
    /// Grass or mud in lowlands.
    lowland_mud: Box<dyn Noise2D>,
    /// The ocean ridges, for how far a column is from one.
    ridges: OceanRidges,
}

impl SurfaceNoises {
    /// The ocean ridges, which the features on them go by too.
    pub fn ridges(&self) -> &OceanRidges {
        &self.ridges
    }

    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            tide: tide_level(seed).boxed(),
            sand_variant: simplex(36263276, 0).octaves(5).spread(0.0003).abs().boxed(),
            sand_or_gravel: simplex(124154, 0).octaves(3).spread(0.00002).boxed(),
            lowland_mud: simplex(seed, 0x5f_0000).octaves(2).spread(0.04).boxed(),
            ridges: OceanRidges::new(seed),
        }
    }

    /// The surface for one column. Check top to bottom; the first match wins:
    ///
    /// ```text
    /// coastal biome (see `coast`)             -> by height against the tide line
    /// lowlands, salt marsh                    -> grass and mud patches
    /// mud flats, salt flats (near sea level)  -> dry mud, salt crust
    /// river valley                            -> `normal`, but sand where it's dry
    /// anything else                           -> `normal`: grass, dirt, gravel
    /// ```
    ///
    /// * `c`: The column.
    pub fn surface(&self, c: &SurfaceContext) -> Surface {
        use Biome::*;
        match c.biome {
            b if let Some(coast) = coast(b) => self.coast(coast, c),
            Lowlands | SaltMarsh => self.lowlands(c),
            MudFlats | SaltFlats => flats(c.biome, c),
            RiverValley => normal(c, false).with_dry_sand(),
            b => normal(c, is_rocky(b)),
        }
    }

    /// The surface for a floor under a column's ground, in a hollow. As
    /// [`SurfaceNoises::surface`], but a coast's material is the one its top has: TFC picks it
    /// once a column, so the floor under a cliff is the cliff's, not the beach's.
    ///
    /// * `c`: The column, `height` the floor.
    /// * `ground`: The y of the column's top solid block.
    pub fn floor(&self, c: &SurfaceContext, ground: i32) -> Surface {
        match coast(c.biome) {
            Some(coast) => {
                let top = SurfaceContext {
                    height: ground,
                    ..*c
                };
                self.coast_in(coast, self.coast_zone(coast, &top), c)
            }
            None => self.surface(c),
        }
    }

    /// The tide line at a column, cut to a whole block as TFC's builders do.
    ///
    /// * `x`, `z`: The column.
    pub fn tide(&self, x: i32, z: i32) -> i32 {
        self.tide.get(x as f64, z as f64) as i32
    }

    /// Where on a coast a column is.
    ///
    /// * `coast`: The coast, for how high its beach goes.
    /// * `c`: The column.
    pub fn coast_zone(&self, coast: Coast, c: &SurfaceContext) -> CoastZone {
        let tide = self.tide(c.x, c.z);
        // TFC measures the sea floor by its top block, but land by the block over it.
        let ground = if c.height < SEA_LEVEL_Y {
            c.height
        } else {
            c.height + 1
        };
        if ground < tide - 5 {
            CoastZone::SeaFloor
        } else if ground > tide + coast.sand_height() {
            CoastZone::Land
        } else {
            CoastZone::Beach
        }
    }

    /// A coast (TFC's `ShoreAndOceanSurfaceBuilder.buildSurface`): mud well under the tide
    /// line, the shore's own material up to `sand_height` above it, land above that.
    ///
    /// * `coast`: The coast.
    /// * `c`: The column.
    pub fn coast(&self, coast: Coast, c: &SurfaceContext) -> Surface {
        self.coast_in(coast, self.coast_zone(coast, c), c)
    }

    /// The surface of one zone of a coast.
    ///
    /// * `coast`: The coast.
    /// * `zone`: The zone.
    /// * `c`: The column.
    fn coast_in(&self, coast: Coast, zone: CoastZone, c: &SurfaceContext) -> Surface {
        match zone {
            CoastZone::SeaFloor => {
                return match coast {
                    Coast::OceanRidge => {
                        ridge_floor(c, self.ridges.distance(c.x.into(), c.z.into()))
                    }
                    _ => ocean_mud(c),
                };
            }
            // TFC hands the land above the beach to the rocky normal builder.
            CoastZone::Land => {
                return match coast {
                    Coast::Ocean => ocean_mud(c),
                    Coast::RockyShore | Coast::OceanRidge => BARE_ROCK,
                    _ => normal(c, true),
                };
            }
            CoastZone::Beach => {}
        }
        let (top, under) = match coast {
            Coast::Ocean | Coast::OceanRidge | Coast::SeaCliffs => {
                (self.shore_surface(c), self.shore_underlayer(c))
            }
            Coast::Sandy => (self.shore_sand(c), self.shore_sandstone(c)),
            Coast::RockyShore => (T::Stone, T::Stone),
            Coast::Mountains | Coast::VolcanicMountains => (T::Gravel, T::Stone),
            Coast::Volcanic | Coast::ActiveVolcanic => volcanic_sand(c),
        };
        let soils = Soils {
            under,
            ..Soils::all(top)
        };
        lay(c, false, &soils)
    }

    /// The sand-colour noise at a column.
    fn variant(&self, c: &SurfaceContext) -> f64 {
        self.sand_variant.get(c.x as f64, c.z as f64)
    }

    /// Whether a mixed coast is gravel here: more likely the colder it is.
    fn is_gravel(&self, c: &SurfaceContext) -> bool {
        let cutoff = clamped_map(c.climate.temperature as f64, -15.0, 25.0, -0.7, 0.7);
        self.sand_or_gravel.get(c.x as f64, c.z as f64) > cutoff
    }

    /// TFC's `SHORE_SAND`: mostly yellow, red or brown, occasionally a rare colour.
    fn shore_sand(&self, c: &SurfaceContext) -> TerrainBlock {
        let v = self.variant(c);
        if v > 0.55 {
            rare_sand(c).0
        } else if v > 0.2 {
            T::YellowSand
        } else if v > 0.1 {
            T::BrownSand
        } else {
            T::RedSand
        }
    }

    /// TFC's `SHORE_SANDSTONE`: the sandstone under a beach. Its colour bands differ from
    /// the sand's on purpose (TFC's thresholds), so cliffs show different layers.
    fn shore_sandstone(&self, c: &SurfaceContext) -> TerrainBlock {
        let v = self.variant(c);
        if v > 0.8 {
            rare_sand(c).1
        } else if v > 0.4 {
            T::YellowSandstone
        } else if v > 0.2 {
            T::RedSandstone
        } else {
            T::BrownSandstone
        }
    }

    /// TFC's `SHORE_SURFACE`: gravel or shore sand.
    fn shore_surface(&self, c: &SurfaceContext) -> TerrainBlock {
        if self.is_gravel(c) {
            T::Gravel
        } else {
            self.shore_sand(c)
        }
    }

    /// TFC's `SHORE_UNDERLAYER`: rock under gravel, sandstone under sand.
    fn shore_underlayer(&self, c: &SurfaceContext) -> TerrainBlock {
        if self.is_gravel(c) {
            T::Stone
        } else {
            self.shore_sandstone(c)
        }
    }

    /// Lowlands and salt marshes (TFC's `LowlandsSurfaceBuilder`): grass or mud in patches,
    /// with a speckle of randomness along the patch edges. Mud dries to hard mud where
    /// it's dry; wet mud is TFC's climate-sensitive `MUD` state ([`T::MUD`]), so it takes
    /// the local soil (and is snow, gravel or coarse dirt where grass would be). Under
    /// water: dirt or mud.
    fn lowlands(&self, c: &SurfaceContext) -> Surface {
        let speckle =
            Rng::from_parts(&[self.seed, c.x as u32 as u64, c.z as u32 as u64]).next_f64();
        let noise = self.lowland_mud.get(c.x as f64, c.z as f64) * 0.9 + speckle * 0.1;
        let mud = if c.climate.groundwater() < 130.0 {
            T::DryMud
        } else {
            T::MUD
        };
        let soils = Soils {
            top: if noise < 0.0 { T::GRASS } else { mud },
            mid: mud,
            under: T::DIRT,
            wet: if noise > 0.0 { T::DIRT } else { mud },
            deep_wet: mud,
        };
        lay(c, false, &soils)
    }
}

/// TFC's rare shore sand and its sandstone: pink on hot, wet coasts; on dark (mafic)
/// rock, green where it's wet and black otherwise; white everywhere else.
fn rare_sand(c: &SurfaceContext) -> (TerrainBlock, TerrainBlock) {
    let wet = c.climate.groundwater() > 300.0;
    if wet && c.climate.temperature > 15.0 {
        (T::PinkSand, T::PinkSandstone)
    } else if c.sea_level_rock.is_mafic() {
        if wet {
            (T::GreenSand, T::GreenSandstone)
        } else {
            (T::BlackSand, T::BlackSandstone)
        }
    } else {
        (T::WhiteSand, T::WhiteSandstone)
    }
}

/// Volcanic coasts: black sand, green where it's very wet, and its sandstone.
pub fn volcanic_sand(c: &SurfaceContext) -> (TerrainBlock, TerrainBlock) {
    if c.climate.groundwater() > 420.0 {
        (T::GreenSand, T::GreenSandstone)
    } else {
        (T::BlackSand, T::BlackSandstone)
    }
}

/// Mud and salt flats (TFC's `FlatsSurfaceBuilder`): near sea level, dry mud (or a salt
/// crust on salt flats) over dry mud, with wet mud (the climate-sensitive `MUD` state)
/// under water. Higher up, or where a big river wets the ground (base groundwater 25 mm or
/// more), ordinary soil, with sand where it's too dry for any.
fn flats(biome: Biome, c: &SurfaceContext) -> Surface {
    // TFC goes by the block over the ground.
    if c.height >= 65 || c.climate.base_groundwater >= 25.0 {
        return normal(c, false).with_dry_sand();
    }
    let soils = Soils {
        top: if biome == Biome::SaltFlats {
            T::SaltedEarth
        } else {
            T::DryMud
        },
        mid: T::DryMud,
        under: T::DryMud,
        wet: T::MUD,
        deep_wet: T::MUD,
    };
    lay(c, false, &soils)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Biome::*;

    const MILD: ColumnClimate = ColumnClimate {
        temperature: 10.0,
        rainfall: 250.0,
        rain_variance: 0.0,
        base_groundwater: 0.0,
    };

    fn noises() -> SurfaceNoises {
        SurfaceNoises::new(42)
    }

    fn ctx(biome: Biome, height: i32) -> SurfaceContext {
        SurfaceContext {
            biome,
            height,
            x: 1000,
            z: -2000,
            climate: MILD,
            sea_level_rock: Rock::Granite,
            slope: 0.0,
        }
    }

    fn with(c: SurfaceContext, temperature: f32, rainfall: f32) -> SurfaceContext {
        SurfaceContext {
            climate: ColumnClimate {
                temperature,
                rainfall,
                rain_variance: 0.0,
                base_groundwater: 0.0,
            },
            ..c
        }
    }

    fn tide(n: &SurfaceNoises, c: &SurfaceContext) -> i32 {
        n.tide.get(c.x as f64, c.z as f64) as i32
    }

    const SANDS: [TerrainBlock; 7] = [
        T::YellowSand,
        T::RedSand,
        T::BrownSand,
        T::WhiteSand,
        T::PinkSand,
        T::BlackSand,
        T::GreenSand,
    ];
    const SANDSTONES: [TerrainBlock; 7] = [
        T::YellowSandstone,
        T::RedSandstone,
        T::BrownSandstone,
        T::WhiteSandstone,
        T::PinkSandstone,
        T::BlackSandstone,
        T::GreenSandstone,
    ];

    /// How much mud TFC's own `OceanRidgeSurfaceBuilder` laid, compiled and run for seed 42:
    /// 5000 random columns agreed.
    #[test]
    fn ridge_floors_match_tfcs() {
        for (height, slope, distance, mud) in [
            (42, 4.0, 47.9240, 0),
            (36, 9.0, 62.8182, 0),
            (25, 9.0, 101.6038, 0),
            (53, 20.0, 107.0287, 1),
            (54, 11.0, 121.8359, 3),
            (45, 9.0, 140.6482, 5),
            (27, 4.0, 228.0454, 11),
            (27, 20.0, 1027.6328, 1),
        ] {
            let c = SurfaceContext {
                slope,
                ..ctx(OceanRidge, height)
            };
            let floor = ridge_floor(&c, distance);
            if mud == 0 {
                assert_eq!(floor, BARE_ROCK, "{distance} out");
            } else {
                assert_eq!((floor.top, floor.under), (T::OCEAN_MUD, T::OCEAN_MUD));
                assert_eq!(floor.total_depth(), mud, "{distance} out");
            }
        }
    }

    // ---- coasts ----

    #[test]
    fn a_beach_is_sand_over_sandstone_up_to_five_above_the_tide() {
        let n = noises();
        let t = tide(&n, &ctx(Shore, 0));
        // TFC compares the block above the ground with six over the tide, so the sand's
        // own top block is at most five over it.
        for height in t - 5..=t + 5 {
            let s = n.surface(&ctx(Shore, height));
            assert!(SANDS.contains(&s.top), "{height}: {s:?}");
            let below = if height < UNDERWATER_BELOW {
                &SANDS
            } else {
                &SANDSTONES
            };
            assert!(below.contains(&s.subsoil), "{height}: {s:?}");
        }
        assert_eq!(
            n.surface(&ctx(Shore, t + 6)).top,
            T::GRASS,
            "grass above the beach"
        );
        assert_eq!(
            n.surface(&ctx(Shore, t - 6)).top,
            T::OCEAN_MUD,
            "mud well under the tide"
        );
    }

    #[test]
    fn the_deep_sea_floor_is_mud_and_the_shallows_are_sand_or_gravel() {
        let n = noises();
        let floor = n.surface(&ctx(Ocean, 30));
        assert_eq!((floor.top, floor.under), (T::OCEAN_MUD, T::OCEAN_MUD));
        assert_eq!(floor.total_depth(), 11, "one, then five, then five");
        let steep = SurfaceContext {
            slope: 13.0,
            ..ctx(DeepOcean, 10)
        };
        assert_eq!(n.surface(&steep).total_depth(), 1);
        let t = tide(&n, &ctx(Ocean, 0));
        let shallow = n.surface(&ctx(Ocean, t - 2)).top;
        assert!(
            shallow == T::Gravel || SANDS.contains(&shallow),
            "{shallow:?}"
        );
    }

    #[test]
    fn cold_coasts_lean_to_gravel_and_warm_ones_to_sand() {
        let n = noises();
        let t = tide(&n, &ctx(Embayments, 0));
        let cold = with(ctx(Embayments, t), -20.0, 200.0);
        let hot = with(ctx(Embayments, t), 30.0, 200.0);
        // The cutoff runs from -0.7 (all gravel) at -15 °C to 0.7 (all sand) at 25 °C, and
        // the noise is roughly -1..1, so these two extremes come out each way almost always.
        assert_eq!(n.surface(&cold).top, T::Gravel);
        assert!(SANDS.contains(&n.surface(&hot).top));
    }

    #[test]
    fn sea_cliffs_only_have_a_narrow_strip_of_beach() {
        let n = noises();
        let t = tide(&n, &ctx(SeaStacks, 0));
        assert_ne!(n.surface(&ctx(SeaStacks, t + 1)).top, T::GRASS);
        assert_eq!(n.surface(&ctx(SeaStacks, t + 2)).top, T::GRASS);
    }

    #[test]
    fn rocky_shores_are_bare_rock_above_and_below_the_tide() {
        let n = noises();
        let t = tide(&n, &ctx(RockyShores, 0));
        assert_eq!(n.surface(&ctx(RockyShores, t)).top, T::Stone);
        assert_eq!(n.surface(&ctx(RockyShores, t + 20)), BARE_ROCK);
    }

    #[test]
    fn volcanic_coasts_are_black_or_green() {
        let n = noises();
        let t = tide(&n, &ctx(OldShieldVolcanoShore, 0));
        let dry = with(ctx(OldShieldVolcanoShore, t), 15.0, 200.0);
        let wet = with(ctx(OldShieldVolcanoShore, t), 15.0, 450.0);
        assert_eq!(n.surface(&dry).top, T::BlackSand);
        assert_eq!(n.surface(&dry).subsoil, T::BlackSandstone);
        assert_eq!(n.surface(&wet).top, T::GreenSand);
    }

    #[test]
    fn rare_sand_is_pink_where_hot_and_wet_and_white_otherwise() {
        let c = ctx(Shore, 65);
        assert_eq!(rare_sand(&with(c, 20.0, 350.0)).0, T::PinkSand);
        assert_eq!(rare_sand(&with(c, 20.0, 200.0)).0, T::WhiteSand);
        assert_eq!(rare_sand(&with(c, 5.0, 350.0)).0, T::WhiteSand);
    }

    #[test]
    fn rare_sand_is_black_or_green_on_dark_rock() {
        let basalt = SurfaceContext {
            sea_level_rock: Rock::Basalt,
            ..ctx(Shore, 65)
        };
        assert_eq!(
            rare_sand(&with(basalt, 5.0, 200.0)),
            (T::BlackSand, T::BlackSandstone)
        );
        assert_eq!(
            rare_sand(&with(basalt, 5.0, 350.0)),
            (T::GreenSand, T::GreenSandstone)
        );
        assert_eq!(
            rare_sand(&with(basalt, 20.0, 350.0)).0,
            T::PinkSand,
            "pink still wins where hot and wet"
        );
        let gabbro = SurfaceContext {
            sea_level_rock: Rock::Gabbro,
            ..ctx(Shore, 65)
        };
        assert_eq!(rare_sand(&with(gabbro, 5.0, 200.0)).0, T::BlackSand);
    }

    #[test]
    fn beaches_come_in_several_colours_across_the_world() {
        // The colour noise is very slow, so sample far apart.
        let n = noises();
        let mut seen = std::collections::HashSet::new();
        for i in 0..400 {
            let c = SurfaceContext {
                x: i * 2500 - 500_000,
                z: i * -1700 + 300_000,
                ..ctx(Shore, 0)
            };
            let t = tide(&n, &c);
            seen.insert(n.surface(&SurfaceContext { height: t, ..c }).top);
        }
        assert!(seen.len() >= 3, "only {seen:?}");
    }

    #[test]
    fn every_coastal_biome_has_a_coast_and_inland_ones_dont() {
        for land in [
            Plains,
            Hills,
            RollingHills,
            Highlands,
            Plateau,
            PlateauWide,
            OldMountains,
        ] {
            let shore = land.shore();
            if crate::shore::is_shore(shore) {
                assert!(coast(shore).is_some(), "{shore:?}");
            }
        }
        for biome in [Plains, Hills, Mountains, Lowlands, Lake] {
            assert!(coast(biome).is_none(), "{biome:?}");
        }
    }

    // ---- lowlands and flats ----

    #[test]
    fn lowlands_are_a_mix_of_grass_and_mud() {
        let n = noises();
        let (mut grass, mut mud) = (0, 0);
        for i in 0..400 {
            let c = SurfaceContext {
                x: i * 23,
                z: i * -11,
                ..ctx(Lowlands, 64)
            };
            match n.surface(&c).top {
                T::GRASS => grass += 1,
                T::MUD | T::DryMud => mud += 1,
                other => panic!("{other:?}"),
            }
        }
        assert!(grass > 50 && mud > 50, "grass {grass}, mud {mud}");
    }

    #[test]
    fn lowland_mud_dries_out_where_it_is_dry() {
        let n = noises();
        for i in 0..200 {
            let c = with(
                SurfaceContext {
                    x: i * 23,
                    z: i * -11,
                    ..ctx(SaltMarsh, 64)
                },
                15.0,
                100.0,
            );
            assert_ne!(n.surface(&c).top, T::MUD, "wet mud in a dry place");
        }
    }

    #[test]
    fn salt_flats_have_a_salt_crust_near_sea_level() {
        assert_eq!(flats(SaltFlats, &ctx(SaltFlats, 63)).top, T::SaltedEarth);
        assert_eq!(flats(MudFlats, &ctx(MudFlats, 63)).top, T::DryMud);
        assert_eq!(
            flats(SaltFlats, &ctx(SaltFlats, 58)).top,
            T::MUD,
            "wet mud under water"
        );
        assert_eq!(
            flats(SaltFlats, &ctx(SaltFlats, 70)).top,
            T::GRASS,
            "ordinary soil higher up"
        );
    }

    // ---- inland ----

    #[test]
    fn ground_level_with_the_water_keeps_its_grass() {
        let n = noises();
        assert_eq!(n.surface(&ctx(Plains, UNDERWATER_BELOW)).top, T::GRASS);
        assert_eq!(n.surface(&ctx(Plains, UNDERWATER_BELOW - 1)).top, T::Gravel);
    }

    #[test]
    fn high_ground_has_thin_soil_and_none_where_its_steep() {
        let n = noises();
        let top = n.surface(&ctx(Mountains, 200));
        assert_eq!((top.top, top.depth, top.subsoil_depth), (T::GRASS, 3, 2));
        let cliff = SurfaceContext {
            slope: 13.0,
            ..ctx(Mountains, 200)
        };
        assert_eq!(n.surface(&cliff), BARE_ROCK);
    }

    #[test]
    fn river_valleys_and_high_flats_turn_to_sand_where_its_dry() {
        let n = noises();
        assert_eq!(n.surface(&ctx(RiverValley, 70)).dry, T::Sand);
        assert_eq!(n.surface(&ctx(MudFlats, 70)).dry, T::Sand);
        assert_eq!(n.surface(&ctx(Plains, 70)).dry, T::Gravel);
    }

    #[test]
    fn river_banks_go_from_grass_to_sand_to_gravel_as_they_steepen() {
        let bank = |biome, height, slope| {
            river_bed(&SurfaceContext {
                slope,
                ..ctx(biome, height)
            })
        };
        assert_eq!(bank(Plains, 63, 1.0).top, T::GRASS);
        assert_eq!(bank(Plains, 63, 1.0).under, T::Gravel);
        assert_eq!(bank(Plains, 63, 3.0).top, Rock::Granite.sand());
        assert_eq!(bank(Plains, 63, 6.0).top, T::Gravel);
        assert_eq!(bank(Plains, 55, 3.0).top, T::Gravel, "under the water");
        // A canyon's banks are never sandy.
        assert_eq!(
            bank(Canyons, 63, 3.0),
            normal(
                &SurfaceContext {
                    slope: 3.0,
                    ..ctx(Canyons, 63)
                },
                false
            )
        );
    }

    /// The layers TFC's own `NormalSurfaceBuilder` laid, compiled and run: every height from 20
    /// to 219 and slope from 0 to 20 agreed. As (height, slope, rocky, layers).
    #[test]
    fn layers_match_tfcs() {
        let soils = Soils {
            top: T::GRASS,
            mid: T::DIRT,
            under: T::Gravel,
            wet: T::Sand,
            deep_wet: T::Snow,
        };
        for (height, slope, rocky, tfc) in [
            (32, 2.5, false, "wet*6 deep_wet*5"),
            (73, 15.0, true, ""),
            (90, 0.0, false, "top*1 mid*4 under*4"),
            (162, 7.5, true, "top*1"),
            (50, 9.0, true, "wet*3 deep_wet*2"),
            (93, 11.0, true, "under*1"),
            (170, 4.5, false, "top*1 mid*1 under*1"),
            (66, 6.5, true, "top*1 mid*1 under*2"),
            (49, 19.0, true, "deep_wet*1"),
            (35, 11.0, false, "wet*2 deep_wet*1"),
            (100, 1.0, false, "top*1 mid*2 under*2"),
            (34, 13.5, false, "wet*1"),
            (27, 7.5, false, "wet*4 deep_wet*3"),
            (27, 10.0, true, "wet*2 deep_wet*2"),
        ] {
            let c = SurfaceContext {
                slope,
                ..ctx(Plains, height)
            };
            let surface = lay(&c, rocky, &soils);
            assert_eq!(describe(height, surface), tfc, "{height}, {slope}");
        }
    }

    /// A column's blocks from the top down, as "top*1 mid*3 under*3".
    fn describe(height: i32, surface: Surface) -> String {
        let blocks: Vec<&str> = (height - 15..=height)
            .rev()
            .map(
                |y| match crate::fill::block_at(y, height, surface, crate::fluid::Fluid::Fresh) {
                    T::GRASS => "top",
                    T::DIRT => "mid",
                    T::Gravel => "under",
                    T::Sand => "wet",
                    T::Snow => "deep_wet",
                    _ => "rock",
                },
            )
            .collect();
        blocks
            .chunk_by(|a, b| a == b)
            .filter(|run| run[0] != "rock")
            .map(|run| format!("{}*{}", run[0], run.len()))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn ice_and_glaciers() {
        let n = noises();
        assert_eq!(n.surface(&ctx(IceSheetEdge, 70)).top, T::GRASS);
    }

    #[test]
    fn ordinary_land_is_soil() {
        let n = noises();
        for biome in [Plains, Hills, Highlands, RollingHills] {
            let s = n.surface(&ctx(biome, 80));
            assert_eq!(
                (s.top, s.under, s.subsoil),
                (T::GRASS, T::DIRT, T::Gravel),
                "{biome:?}"
            );
        }
    }

    // ---- soil depth and ordinary land ----

    #[test]
    fn soil_is_five_deep_on_low_flat_ground() {
        assert_eq!(soil_depth(64, -1, 5, 0.0), 5);
        assert_eq!(soil_depth(69, 0, 5, 0.0), 5);
    }

    #[test]
    fn soil_thins_with_altitude_down_to_two() {
        assert_eq!(soil_depth(SEA_LEVEL_Y + 7, 0, 5, 0.0), 5);
        assert_eq!(
            soil_depth(SEA_LEVEL_Y + 37, 0, 5, 0.0),
            3,
            "halfway: 3.5, truncated"
        );
        assert_eq!(soil_depth(SEA_LEVEL_Y + 67, 0, 5, 0.0), 2);
        assert_eq!(soil_depth(250, 0, 5, 0.0), 2, "no thinner however high");
    }

    #[test]
    fn soil_thins_with_slope_down_to_the_minimum() {
        assert_eq!(soil_depth(64, -1, 5, 7.5), 2, "halfway from -1 to 5");
        assert_eq!(soil_depth(64, -1, 5, 15.0), -1);
        assert_eq!(
            soil_depth(64, -3, 5, 30.0),
            -3,
            "steeper than 15 changes nothing more"
        );
        assert_eq!(soil_depth(64, -3, 5, 9.0), 0, "-3 + 0.4 * 8 = 0.2");
    }

    #[test]
    fn deep_sea_floors_get_more_soil_before_the_steepness_bites() {
        // At a slope of 7.5 the land gets halfway; 6+ blocks under the sea gets 40% more.
        assert_eq!(soil_depth(SEA_LEVEL_Y - 10, -1, 5, 7.5), 3);
        assert_eq!(
            soil_depth(SEA_LEVEL_Y - 10, -1, 5, 0.0),
            5,
            "still no more than the most"
        );
    }

    fn sloped(biome: Biome, height: i32, slope: f64) -> SurfaceContext {
        SurfaceContext {
            slope,
            ..ctx(biome, height)
        }
    }

    #[test]
    fn flat_land_is_grass_dirt_then_gravel() {
        let s = normal(&sloped(Plains, 64, 0.0), false);
        assert_eq!(
            s,
            Surface::new(T::GRASS, T::DIRT, 6)
                .with_subsoil(T::Gravel, 5)
                .with_soil()
        );
        assert_eq!(s.total_depth(), 11);
    }

    #[test]
    fn steep_land_loses_its_layers_in_order() {
        // first: -1 + t * 6, second: t * 5, where t = 1 - slope / 15.
        let at = |slope| normal(&sloped(Plains, 64, slope), false);
        assert_eq!(
            at(10.0),
            Surface::new(T::GRASS, T::DIRT, 2)
                .with_subsoil(T::Gravel, 1)
                .with_soil(),
            "t = 1/3"
        );
        assert_eq!(
            at(12.0),
            Surface::new(T::GRASS, T::DIRT, 1).with_soil(),
            "first is 0: grass straight on rock"
        );
        assert_eq!(
            at(15.0),
            Surface::new(T::Gravel, T::Gravel, 1).with_soil(),
            "first is -1: one block of the under state: one gravel block"
        );
    }

    #[test]
    fn rocky_biomes_go_bare_on_steep_ground() {
        assert_eq!(normal(&sloped(Mountains, 100, 15.0), true), BARE_ROCK);
        assert_eq!(
            normal(&sloped(Mountains, 100, 15.0), false),
            Surface::new(T::Gravel, T::Gravel, 1).with_soil()
        );
        assert_eq!(
            normal(&sloped(Mountains, 100, 0.0), true).top,
            T::GRASS,
            "flat mountain tops keep grass"
        );
        assert!(is_rocky(Mountains) && is_rocky(Highlands) && !is_rocky(Plains));
    }

    #[test]
    fn under_water_it_is_all_gravel() {
        let flat = normal(&sloped(Lake, 50, 0.0), false);
        assert_eq!(
            (flat.top, flat.under, flat.subsoil),
            (T::Gravel, T::Gravel, T::Gravel)
        );
        assert_eq!(flat.total_depth(), 11, "1 + 5 + 5");
        let steep = normal(&sloped(Lake, 50, 20.0), false);
        assert_eq!(steep, Surface::new(T::Gravel, T::Gravel, 1));
    }

    #[test]
    fn total_depth_counts_the_subsoil() {
        assert_eq!(BARE_ROCK.total_depth(), 1);
        assert_eq!(
            Surface::new(T::GRASS, T::DIRT, 3)
                .with_subsoil(T::Gravel, 2)
                .total_depth(),
            5
        );
    }

    // ---- climate ----

    #[test]
    fn chunk_climate_blends_between_the_corners() {
        let cold = ColumnClimate {
            temperature: 0.0,
            rainfall: 100.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        };
        let hot = ColumnClimate {
            temperature: 20.0,
            rainfall: 300.0,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        };
        let c = ChunkClimate {
            gx: 0,
            gz: 0,
            corners: [[cold, cold], [hot, hot]],
            chunk: (0, 0),
            base: [[BaseGroundwater::NONE; 3]; 3],
        };
        assert_eq!(c.at(0, 0), cold);
        let half = c.at(64, 30);
        assert!((half.temperature - 10.0).abs() < 1e-4 && (half.rainfall - 200.0).abs() < 1e-3);
    }

    #[test]
    fn columns_read_their_own_chunks_base_groundwater() {
        let mut c = ChunkClimate::uniform(ColumnClimate::MILD);
        c.set_base_groundwater(0, 0, BaseGroundwater::new([[10.0; 2]; 2]));
        c.set_base_groundwater(-1, 1, BaseGroundwater::new([[40.0; 2]; 2]));
        assert_eq!(c.at(5, 5).base_groundwater, 10.0);
        assert_eq!(c.at(-3, 20).base_groundwater, 40.0);
        // A neighbour left unset has none, and so does anything past the neighbours.
        assert_eq!(c.at(20, 5).base_groundwater, 0.0);
        assert_eq!(c.at(-20, 20).base_groundwater, 0.0);
        // The rest of the climate doesn't care which chunk.
        assert_eq!(c.at(-3, 20).rainfall, ColumnClimate::MILD.rainfall);
    }

    #[test]
    fn groundwater_adds_rivers_to_rain_and_the_average_is_capped() {
        let c = ColumnClimate {
            rainfall: 400.0,
            base_groundwater: 150.0,
            ..ColumnClimate::MILD
        };
        assert_eq!(c.groundwater(), 550.0);
        assert_eq!(c.average_groundwater(), MAX_GROUNDWATER);
        assert_eq!(
            ColumnClimate::MILD.groundwater(),
            ColumnClimate::MILD.rainfall
        );
    }

    #[test]
    fn a_big_river_turns_flats_to_soil() {
        let wet = SurfaceContext {
            climate: ColumnClimate {
                base_groundwater: 30.0,
                ..ColumnClimate::MILD
            },
            ..ctx(MudFlats, 63)
        };
        assert_eq!(flats(MudFlats, &ctx(MudFlats, 63)).top, T::DryMud);
        assert_eq!(flats(MudFlats, &wet), normal(&wet, false).with_dry_sand());
    }

    #[test]
    fn chunk_climate_reads_real_regions() {
        let regions = RegionGenerator::new(42);
        let c = ChunkClimate::gather(&regions, 160, -320);
        let here = c.at(165, -310);
        assert!((-40.0..=40.0).contains(&here.temperature), "{here:?}");
        assert!((0.0..=500.0).contains(&here.rainfall), "{here:?}");
    }
}
