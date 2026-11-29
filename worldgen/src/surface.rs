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
//! **Not here yet:** soil types by climate (TFC swaps grass for snow, sand or bare gravel,
//! and the gravel layer for rock, by rainfall and temperature), river beds, badlands,
//! volcanic lava fields.

use crate::{
    biome::Biome,
    biome_noise::{clamped_map, simplex},
    fill::{SEA_LEVEL_Y, TerrainBlock},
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surface {
    pub top: TerrainBlock,
    pub under: TerrainBlock,
    pub depth: i32,
    pub subsoil: TerrainBlock,
    pub subsoil_depth: i32,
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
/// Deserts and dunes: the local rock's sand.
pub const SAND: Surface = Surface::new(T::Sand, T::Sand, 4);
/// The deep sea floor.
pub const OCEAN_MUD: Surface = Surface::new(T::Mud, T::Mud, 3);
/// Ice sheets: solid ice.
pub const ICE_SHEET: Surface = Surface::new(T::Ice, T::Ice, 6);
/// Snow on bare rock: glaciers and high peaks.
pub const SNOW_CAP: Surface = Surface::new(T::Snow, T::Stone, 1);

/// Above this, the ground is bare rock.
pub const ROCK_LINE: i32 = SEA_LEVEL_Y + 110;
/// Above this, bare rock gets snow on top.
pub const SNOW_LINE: i32 = SEA_LEVEL_Y + 150;
/// Ground below this is under water for the ordinary land rules (TFC's
/// `y < seaLevel - 1`): ground level with the top layer of water keeps its grass.
pub const UNDERWATER_BELOW: i32 = SEA_LEVEL_Y - 1;
/// How deep a beach's sand and sandstone go.
const BEACH_DEPTH: i32 = 4;
/// The most blocks of dirt, or of gravel under it, ordinary land has.
pub const MAX_SOIL_DEPTH: i32 = 5;

// ---- climate ----

/// The climate at one column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnClimate {
    /// Average temperature, °C.
    pub temperature: f32,
    /// Average rainfall, mm. TFC's surface rules use "groundwater", which is rainfall
    /// plus a boost near big rivers; the river boost isn't here yet.
    pub rainfall: f32,
    /// How much rainfall swings between seasons, -1 to 1 (see
    /// [`crate::region::Point::rainfall_variance`]).
    pub rain_variance: f32,
}

impl ColumnClimate {
    /// A mild, wettish climate: 10 °C, 250 mm, even rain all year (TFC's default
    /// colours use 10 °C and 250 mm too). For chunks made by hand.
    pub const MILD: ColumnClimate = ColumnClimate {
        temperature: 10.0,
        rainfall: 250.0,
        rain_variance: 0.0,
    };
}

/// The climate around one chunk, from the four region grid points around it.
///
/// As in TFC's chunk data, a grid point's climate is taken to sit at the grid point's
/// corner (exact grid position `(gx, gz)`), and columns blend between the four corners
/// around them.
#[derive(Clone, Copy, Debug)]
pub struct ChunkClimate {
    /// The grid square the chunk is in: `corners[i][j]` is grid point `(gx + i, gz + j)`.
    gx: i32,
    gz: i32,
    corners: [[ColumnClimate; 2]; 2],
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
            }
        };
        Self {
            gx,
            gz,
            corners: [
                [at(gx, gz), at(gx, gz + 1)],
                [at(gx + 1, gz), at(gx + 1, gz + 1)],
            ],
        }
    }

    /// The same climate everywhere: for tests.
    pub fn uniform(climate: ColumnClimate) -> Self {
        Self {
            gx: 0,
            gz: 0,
            corners: [[climate; 2]; 2],
        }
    }

    /// The climate at block column `(x, z)`, blended between the four corners.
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
        }
    }
}

// ---- which builder ----

/// The coastal builders: TFC's `ShoreAndOceanSurfaceBuilder` presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coast {
    /// The sea itself: mixed sand and gravel in the shallows, mud below.
    Ocean,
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
        | OceanicVolcanicArc | OceanRidge => Coast::Ocean,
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
    /// How far above the tide line the shore's own material reaches.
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
    ((min as f64 + t * (most - min) as f64) as i32).clamp(min, most)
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

/// Ordinary land (TFC's `NormalSurfaceBuilder`), with its odd edge cases kept.
///
/// Above water, with `first = soil_depth(height, min, 5, slope)` (`min` is -3 for rocky
/// biomes, -1 otherwise) and `second = soil_depth(height, 0, 5, slope)`:
///
/// ```text
/// first < -1    bare rock
/// first == -1   one block of gravel, then rock
/// first == 0    grass straight on rock
/// first > 0     grass, `first` dirt, `second` gravel, rock
/// ```
///
/// Under water (below [`UNDERWATER_BELOW`]), with `first` using -1 for every biome: one
/// block of gravel if `first` is 0 or less, else `1 + first + second` blocks of it.
///
/// The `== 0` cases skip the lower layers because TFC only moves on to the next layer
/// after counting the current one down to zero, and a layer of zero never counts.
fn normal(c: &SurfaceContext, rocky: bool) -> Surface {
    let second = soil_depth(c.height, 0, MAX_SOIL_DEPTH, c.slope);
    if c.height < UNDERWATER_BELOW {
        let first = soil_depth(c.height, -1, MAX_SOIL_DEPTH, c.slope);
        let depth = if first <= 0 { 1 } else { 1 + first + second };
        return Surface::new(T::Gravel, T::Gravel, depth);
    }
    let first = soil_depth(
        c.height,
        if rocky { -3 } else { -1 },
        MAX_SOIL_DEPTH,
        c.slope,
    );
    match first {
        ..-1 => BARE_ROCK,
        -1 => Surface::new(T::Gravel, T::Gravel, 1),
        0 => Surface::new(T::Grass, T::Dirt, 1),
        _ => Surface::new(T::Grass, T::Dirt, 1 + first).with_subsoil(T::Gravel, second),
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
}

impl SurfaceNoises {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            tide: tide_level(seed).boxed(),
            sand_variant: simplex(36263276, 0).octaves(5).spread(0.0003).abs().boxed(),
            sand_or_gravel: simplex(124154, 0).octaves(3).spread(0.00002).boxed(),
            lowland_mud: simplex(seed, 0x5f_0000).octaves(2).spread(0.04).boxed(),
        }
    }

    /// The surface for one column. Check top to bottom; the first match wins:
    ///
    /// ```text
    /// ice sheet biome                         -> ICE_SHEET
    /// coastal biome (see `coast`)             -> by height against the tide line
    /// lowlands, salt marsh                    -> grass and mud patches
    /// mud flats, salt flats (near sea level)  -> dry mud, salt crust
    /// under water (height < 62)               -> `normal`: gravel
    /// height >= SNOW_LINE                     -> SNOW_CAP
    /// height >= ROCK_LINE                     -> BARE_ROCK
    /// glaciated                               -> SNOW_CAP
    /// dunes                                   -> SAND
    /// anything else                           -> `normal`: grass, dirt, gravel
    /// ```
    pub fn surface(&self, c: &SurfaceContext) -> Surface {
        use Biome::*;
        let b = c.biome;
        if b.is_ice_sheet() {
            ICE_SHEET
        } else if let Some(coast) = coast(b) {
            self.coast(coast, c)
        } else if matches!(b, Lowlands | SaltMarsh) {
            self.lowlands(c)
        } else if matches!(b, MudFlats | SaltFlats) {
            flats(b, c)
        } else if c.height < UNDERWATER_BELOW {
            normal(c, is_rocky(b))
        } else if c.height >= SNOW_LINE {
            SNOW_CAP
        } else if c.height >= ROCK_LINE {
            BARE_ROCK
        } else if b.is_ice_sheet_or_glaciated() {
            SNOW_CAP
        } else if matches!(b, DuneSea | GrassyDunes) {
            SAND
        } else {
            normal(c, is_rocky(b))
        }
    }

    /// A coast (TFC's `ShoreAndOceanSurfaceBuilder.buildSurface`): mud well under the tide
    /// line, the shore's own material up to `sand_height` above it, land above that.
    fn coast(&self, coast: Coast, c: &SurfaceContext) -> Surface {
        // TFC truncates the tide line to a whole block.
        let tide = self.tide.get(c.x as f64, c.z as f64) as i32;
        if c.height < tide - 5 {
            return OCEAN_MUD;
        }
        if c.height > tide + coast.sand_height() {
            // TFC hands the land above the beach to the rocky normal builder.
            return match coast {
                Coast::Ocean => OCEAN_MUD,
                Coast::RockyShore => BARE_ROCK,
                _ => normal(c, true),
            };
        }
        let (top, under) = match coast {
            Coast::Ocean | Coast::SeaCliffs => (self.shore_surface(c), self.shore_underlayer(c)),
            Coast::Sandy => (self.shore_sand(c), self.shore_sandstone(c)),
            Coast::RockyShore => (T::Stone, T::Stone),
            Coast::Mountains | Coast::VolcanicMountains => (T::Gravel, T::Stone),
            Coast::Volcanic | Coast::ActiveVolcanic => volcanic_sand(c),
        };
        Surface::new(top, under, BEACH_DEPTH)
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
    /// it's dry. Under water: dirt or mud.
    fn lowlands(&self, c: &SurfaceContext) -> Surface {
        let speckle =
            Rng::from_parts(&[self.seed, c.x as u32 as u64, c.z as u32 as u64]).next_f64();
        let noise = self.lowland_mud.get(c.x as f64, c.z as f64) * 0.9 + speckle * 0.1;
        let mud = if c.climate.rainfall < 130.0 {
            T::DryMud
        } else {
            T::Mud
        };
        if c.height < UNDERWATER_BELOW {
            let top = if noise > 0.0 { T::Dirt } else { mud };
            Surface::new(top, mud, 3)
        } else if noise < 0.0 {
            Surface::new(T::Grass, mud, 4)
        } else {
            Surface::new(mud, mud, 4)
        }
    }
}

/// TFC's rare shore sand and its sandstone: pink on hot, wet coasts; on dark (mafic)
/// rock, green where it's wet and black otherwise; white everywhere else.
fn rare_sand(c: &SurfaceContext) -> (TerrainBlock, TerrainBlock) {
    let wet = c.climate.rainfall > 300.0;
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

/// Volcanic coasts: black sand, green where it's very wet.
fn volcanic_sand(c: &SurfaceContext) -> (TerrainBlock, TerrainBlock) {
    if c.climate.rainfall > 420.0 {
        (T::GreenSand, T::GreenSandstone)
    } else {
        (T::BlackSand, T::BlackSandstone)
    }
}

/// Mud and salt flats (TFC's `FlatsSurfaceBuilder`): near sea level, dry mud (or a salt
/// crust on salt flats) over dry mud, with wet mud under water. Higher up, ordinary soil.
///
/// (TFC also turns the flats to soil near big rivers, where the ground is wetter. That
/// river boost isn't here yet, so the flats are flats all the way to the river.)
fn flats(biome: Biome, c: &SurfaceContext) -> Surface {
    if c.height >= 66 {
        return normal(c, false);
    }
    if c.height < UNDERWATER_BELOW {
        return Surface::new(T::Mud, T::Mud, 3);
    }
    let top = if biome == Biome::SaltFlats {
        T::SaltedEarth
    } else {
        T::DryMud
    };
    Surface::new(top, T::DryMud, 3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Biome::*;

    const MILD: ColumnClimate = ColumnClimate {
        temperature: 10.0,
        rainfall: 250.0,
        rain_variance: 0.0,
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

    // ---- coasts ----

    #[test]
    fn a_beach_is_sand_over_sandstone_up_to_six_above_the_tide() {
        let n = noises();
        let t = tide(&n, &ctx(Shore, 0));
        for height in t - 5..=t + 6 {
            let s = n.surface(&ctx(Shore, height));
            assert!(SANDS.contains(&s.top), "{height}: {s:?}");
            assert!(SANDSTONES.contains(&s.under), "{height}: {s:?}");
        }
        assert_eq!(
            n.surface(&ctx(Shore, t + 7)).top,
            T::Grass,
            "grass above the beach"
        );
        assert_eq!(
            n.surface(&ctx(Shore, t - 6)),
            OCEAN_MUD,
            "mud well under the tide"
        );
    }

    #[test]
    fn the_deep_sea_floor_is_mud_and_the_shallows_are_sand_or_gravel() {
        let n = noises();
        assert_eq!(n.surface(&ctx(Ocean, 30)), OCEAN_MUD);
        assert_eq!(n.surface(&ctx(DeepOcean, 10)), OCEAN_MUD);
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
        assert_ne!(n.surface(&ctx(SeaStacks, t + 2)).top, T::Grass);
        assert_eq!(n.surface(&ctx(SeaStacks, t + 3)).top, T::Grass);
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
        assert_eq!(n.surface(&dry).under, T::BlackSandstone);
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
                T::Grass => grass += 1,
                T::Mud | T::DryMud => mud += 1,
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
            assert_ne!(n.surface(&c).top, T::Mud, "wet mud in a dry place");
        }
    }

    #[test]
    fn salt_flats_have_a_salt_crust_near_sea_level() {
        assert_eq!(flats(SaltFlats, &ctx(SaltFlats, 63)).top, T::SaltedEarth);
        assert_eq!(flats(MudFlats, &ctx(MudFlats, 63)).top, T::DryMud);
        assert_eq!(
            flats(SaltFlats, &ctx(SaltFlats, 58)).top,
            T::Mud,
            "wet mud under water"
        );
        assert_eq!(
            flats(SaltFlats, &ctx(SaltFlats, 70)).top,
            T::Grass,
            "ordinary soil higher up"
        );
    }

    // ---- inland ----

    #[test]
    fn ground_level_with_the_water_keeps_its_grass() {
        let n = noises();
        assert_eq!(n.surface(&ctx(Plains, UNDERWATER_BELOW)).top, T::Grass);
        assert_eq!(n.surface(&ctx(Plains, UNDERWATER_BELOW - 1)).top, T::Gravel);
    }

    #[test]
    fn high_ground_is_rock_then_snow() {
        let n = noises();
        assert_eq!(n.surface(&ctx(Mountains, ROCK_LINE - 1)).top, T::Grass);
        assert_eq!(n.surface(&ctx(Mountains, ROCK_LINE)), BARE_ROCK);
        assert_eq!(n.surface(&ctx(Mountains, SNOW_LINE)), SNOW_CAP);
        assert_eq!(n.surface(&ctx(Plains, ROCK_LINE)), BARE_ROCK);
    }

    #[test]
    fn ice_and_glaciers() {
        let n = noises();
        assert_eq!(n.surface(&ctx(IceSheet, 80)), ICE_SHEET);
        assert_eq!(n.surface(&ctx(GlaciatedMountains, 100)), SNOW_CAP);
        assert_eq!(n.surface(&ctx(IceSheetEdge, 70)).top, T::Grass);
    }

    #[test]
    fn ordinary_land_is_soil() {
        let n = noises();
        for biome in [Plains, Hills, Highlands, RollingHills] {
            let s = n.surface(&ctx(biome, 80));
            assert_eq!(
                (s.top, s.under, s.subsoil),
                (T::Grass, T::Dirt, T::Gravel),
                "{biome:?}"
            );
        }
        assert_eq!(n.surface(&ctx(DuneSea, 80)), SAND);
    }

    #[test]
    fn every_surface_has_at_least_one_block() {
        for s in [BARE_ROCK, SAND, OCEAN_MUD, ICE_SHEET, SNOW_CAP] {
            assert!(s.depth >= 1, "{s:?}");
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
            Surface::new(T::Grass, T::Dirt, 6).with_subsoil(T::Gravel, 5)
        );
        assert_eq!(s.total_depth(), 11);
    }

    #[test]
    fn steep_land_loses_its_layers_in_order() {
        // first: -1 + t * 6, second: t * 5, where t = 1 - slope / 15.
        let at = |slope| normal(&sloped(Plains, 64, slope), false);
        assert_eq!(
            at(10.0),
            Surface::new(T::Grass, T::Dirt, 2).with_subsoil(T::Gravel, 1),
            "t = 1/3"
        );
        assert_eq!(
            at(12.0),
            Surface::new(T::Grass, T::Dirt, 1),
            "first is 0: grass straight on rock"
        );
        assert_eq!(
            at(15.0),
            Surface::new(T::Gravel, T::Gravel, 1),
            "first is -1: one gravel block"
        );
    }

    #[test]
    fn rocky_biomes_go_bare_on_steep_ground() {
        assert_eq!(normal(&sloped(Mountains, 100, 15.0), true), BARE_ROCK);
        assert_eq!(
            normal(&sloped(Mountains, 100, 15.0), false),
            Surface::new(T::Gravel, T::Gravel, 1)
        );
        assert_eq!(
            normal(&sloped(Mountains, 100, 0.0), true).top,
            T::Grass,
            "flat mountain tops keep grass"
        );
        assert!(is_rocky(Mountains) && is_rocky(Highlands) && !is_rocky(Plains));
    }

    #[test]
    fn under_water_it_is_all_gravel() {
        let flat = normal(&sloped(Lake, 50, 0.0), false);
        assert_eq!(flat, Surface::new(T::Gravel, T::Gravel, 11), "1 + 5 + 5");
        let steep = normal(&sloped(Lake, 50, 20.0), false);
        assert_eq!(steep, Surface::new(T::Gravel, T::Gravel, 1));
    }

    #[test]
    fn total_depth_counts_the_subsoil() {
        assert_eq!(BARE_ROCK.total_depth(), 1);
        assert_eq!(
            Surface::new(T::Grass, T::Dirt, 3)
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
        };
        let hot = ColumnClimate {
            temperature: 20.0,
            rainfall: 300.0,
            rain_variance: 0.0,
        };
        let c = ChunkClimate {
            gx: 0,
            gz: 0,
            corners: [[cold, cold], [hot, hot]],
        };
        assert_eq!(c.at(0, 0), cold);
        let half = c.at(64, 30);
        assert!((half.temperature - 10.0).abs() < 1e-4 && (half.rainfall - 200.0).abs() < 1e-3);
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
