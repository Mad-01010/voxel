//! What fills the caves: TFC's `TFCAquifer`, after Minecraft's. Every open cell underground is
//! air, water or lava, and some that would be open stay rock, so that pools have walls.
//!
//! Space is cut into boxes 16 across and 12 tall, each with a point somewhere in it, an
//! *aquifer*: a fluid, and the level it stands up to. A cell goes by the aquifer nearest it, so
//! round each point is a room whose water or lava all stands at one level:
//!
//! - Aquifers near the surface or over it stand at **sea level**. So caves that open into the
//!   sea or a river are flooded, with that water.
//! - Deeper ones are grouped into much bigger cells ([`Cellular3D`], some 67 blocks across and
//!   40 tall), so neighbours mostly agree. Five groups in eight are **dry**; the others hold
//!   water, or lava in a third of those whose middle is under y = 40.
//! - Below y = -54 everything open is **lava**.
//!
//! Where two aquifers with different levels meet, the cells about as far from both get rock
//! put back (the *barrier*), more of it the closer the cell is to the levels between them, and
//! roughened by a noise: water stays in its pool with no block of it hanging over a dry cave.
//!
//! Each chunk works its aquifers out for itself ([`ChunkAquifers`]), from positions and noise
//! alone, so neighbouring chunks agree.
//!
//! Must not depend on blocks or chunks: it answers with a [`Contents`].

use crate::{
    biome::Biome,
    cenotes::has_cenotes,
    fill::{LAVA_LEVEL_Y, MIN_Y, SEA_LEVEL_Y, WORLD_HEIGHT},
    perlin::NormalNoise,
    rng::{Rng, Xoroshiro},
    volcano::cells::Cellular3D,
};

/// How big a box with one aquifer in it is, in blocks, across and up.
const BOX_WIDTH: i32 = 16;
const BOX_HEIGHT: i32 = 12;

/// How far apart an aquifer's possible places in its box are, across and up.
const PLACES_ACROSS: i32 = 10;
const PLACES_UP: i32 = 8;

/// The lowest layer of boxes a chunk needs, and how many: one under the bottom of the world to
/// one over its top.
const LOWEST_BOX: i32 = MIN_Y.div_euclid(BOX_HEIGHT) - 1;
const BOX_LAYERS: i32 = (MIN_Y + WORLD_HEIGHT as i32).div_euclid(BOX_HEIGHT) + 2 - LOWEST_BOX;

/// How many boxes a chunk needs across: its own and one each way.
const BOXES_ACROSS: i32 = 3;

/// How many heights across [`ChunkAquifers`] wants: one a chunk, from the chunk before to two
/// after.
pub const HEIGHTS_ACROSS: usize = 4;

/// How far past a chunk's corner the ground is looked at for its aquifers: from this far before
/// its minimum corner to 48 past it.
pub const LOOK_BEHIND: i32 = 32;

/// How near a river's middle no aquifer is let up to it, in blocks.
pub const RIVER_REACH: f64 = 15.0;

/// What an open cell underground holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contents {
    /// Nothing.
    Air,
    /// Water standing at sea level: the same water as the column's over the ground.
    SeaLevelWater,
    /// Water at a level of its own: fresh.
    Water,
    /// Lava.
    Lava,
}

/// One aquifer: a fluid and the level it stands at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Level {
    /// Whether it's lava, not water.
    lava: bool,
    /// The first y above it. A dry one's is under the bottom of the world.
    top: i32,
}

impl Level {
    /// The sea's.
    const SEA: Level = Level {
        lava: false,
        top: SEA_LEVEL_Y,
    };
    /// Nothing at all.
    const DRY: Level = Level {
        lava: false,
        top: MIN_Y - 1,
    };

    /// Whether it has water at a height.
    fn water_at(self, y: i32) -> bool {
        !self.lava && y < self.top
    }

    /// Whether it has lava at a height.
    fn lava_at(self, y: i32) -> bool {
        self.lava && y < self.top
    }
}

/// The noises and seeds of a world's aquifers.
pub struct Aquifers {
    /// Where in its box each aquifer is.
    places: (u64, u64),
    /// Seeds a group's level and fluid.
    group_seed: u64,
    /// The groups.
    groups: Cellular3D,
    /// Roughens the barriers (Minecraft's `aquifer_barrier`).
    barrier: NormalNoise,
}

impl Aquifers {
    /// The aquifers of a world.
    ///
    /// * `seed`: The world seed.
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::from_parts(&[seed, 0x6171_7569_6665_7273]); // "aquifers"
        Self::with(
            (rng.next_u64(), rng.next_u64()),
            rng.next_u64(),
            rng.next_u64(),
            NormalNoise::new(seed, "aquifer_barrier", -3, &[1.0]),
        )
    }

    /// Aquifers from their own seeds.
    fn with(places: (u64, u64), group_seed: u64, groups: u64, barrier: NormalNoise) -> Self {
        Self {
            places,
            group_seed,
            groups: Cellular3D::new(groups, 0.015),
            barrier,
        }
    }

    /// The level of the aquifer at a point (TFC's `createAquifer`).
    ///
    /// * `pos`: The point.
    /// * `surface`: The height aquifers round there must stay under, from
    ///   [`surface_heights`].
    fn level(&self, [x, y, z]: [i32; 3], surface: i32) -> Level {
        if y >= surface {
            return Level::SEA;
        }
        // Java divides an int by a float here, so in floats.
        let cell = self
            .groups
            .cell(f64::from(x), f64::from(y as f32 / 0.6), f64::from(z));
        let middle = cell.centre[1] as f32;
        if cell.noise < 0.25 || middle > (SEA_LEVEL_Y - 10) as f32 && cell.noise < 0.5 {
            return Level::DRY;
        }
        // Every aquifer of a group draws the same numbers, so they share a level.
        let mut rng = Xoroshiro::from_state(
            self.group_seed,
            i64::from(cell.noise.to_bits() as i32) as u64,
        );
        let (up, down) = (rng.next_f32(), rng.next_f32());
        let top = ((up - down - 2.0) * 5.0 + middle).min(surface as f32);
        Level {
            lava: middle < 40.0 && rng.below(3) == 0,
            top: top as i32,
        }
    }

    /// The aquifers a chunk needs.
    ///
    /// * `chunk_x`, `chunk_z`: The chunk, in chunks.
    /// * `surface`: How high aquifers may reach round it, from [`surface_heights`].
    pub fn around_chunk(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        surface: [i32; HEIGHTS_ACROSS * HEIGHTS_ACROSS],
    ) -> ChunkAquifers<'_> {
        let first = [chunk_x - 1, LOWEST_BOX, chunk_z - 1];
        let mut found = Vec::with_capacity((BOXES_ACROSS * BOXES_ACROSS * BOX_LAYERS) as usize);
        for j in 0..BOX_LAYERS {
            for k in 0..BOXES_ACROSS {
                for i in 0..BOXES_ACROSS {
                    let at = [first[0] + i, first[1] + j, first[2] + k];
                    let mut rng = Xoroshiro::at_position(self.places.0, self.places.1, at);
                    let mut place = |at: i32, size: i32, places: i32| {
                        at * size + rng.below(places as u32) as i32 + (size - places) / 2
                    };
                    let pos = [
                        place(at[0], BOX_WIDTH, PLACES_ACROSS),
                        place(at[1], BOX_HEIGHT, PLACES_UP),
                        place(at[2], BOX_WIDTH, PLACES_ACROSS),
                    ];
                    let surface = surface[i as usize + HEIGHTS_ACROSS * k as usize];
                    found.push((pos, self.level(pos, surface)));
                }
            }
        }
        ChunkAquifers {
            barrier: &self.barrier,
            first,
            found,
        }
    }
}

/// The aquifers in and around one chunk.
pub struct ChunkAquifers<'a> {
    barrier: &'a NormalNoise,
    /// The first box.
    first: [i32; 3],
    /// Every box's aquifer: its place and level, by y, then z, then x.
    found: Vec<([i32; 3], Level)>,
}

impl ChunkAquifers<'_> {
    /// What an open cell holds (TFC's `sampleState`).
    ///
    /// * `x`, `y`, `z`: The cell, in world coordinates: in the chunk.
    /// * `density`: How solid the cell is: 0 or less, down to -1 for the middle of a cave. The
    ///   more open it is the more it takes to wall it up. Carvers have no density: 0.
    ///
    /// Returns what's in it, or `None` if it stays rock.
    pub fn contents(&self, x: i32, y: i32, z: i32, density: f64) -> Option<Contents> {
        if density > 0.0 {
            return None;
        }
        if y < LAVA_LEVEL_Y {
            return Some(Contents::Lava);
        }
        let [near, second, third] = self.nearest([x, y, z]);
        // Near 1 for two aquifers about as far away.
        let alike = |a: i32, b: i32| 1.0 - f64::from((b - a).abs()) / 25.0;
        let levels = [near.1, second.1, third.1];
        let first_second = alike(near.0, second.0);
        let barrier = if levels[0].water_at(y) && y - 1 < LAVA_LEVEL_Y {
            1.0
        } else if first_second > -1.0 {
            let mut noise = None;
            let mut pressure = |a, b| self.pressure([x, y, z], &mut noise, a, b);
            let between_first_two = pressure(levels[0], levels[1]);
            let with_third = pressure(levels[0], levels[2]) * alike(near.0, third.0).max(0.0);
            let others = pressure(levels[1], levels[2]) * alike(second.0, third.0).max(0.0);
            let most = between_first_two.max(with_third.max(others));
            (2.0 * first_second.max(0.0) * most).max(0.0)
        } else {
            0.0
        };
        if density + barrier > 0.0 {
            return None;
        }
        Some(if levels[0].lava_at(y) {
            Contents::Lava
        } else if !levels[0].water_at(y) {
            Contents::Air
        } else if levels[0].top == SEA_LEVEL_Y {
            Contents::SeaLevelWater
        } else {
            Contents::Water
        })
    }

    /// The three aquifers nearest a cell, nearest first, with their squared distances. Of two
    /// as near, the later one counts as nearer, as in TFC.
    fn nearest(&self, [x, y, z]: [i32; 3]) -> [(i32, Level); 3] {
        let low = [
            (x - PLACES_ACROSS / 2).div_euclid(BOX_WIDTH),
            y.div_euclid(BOX_HEIGHT) - 1,
            (z - PLACES_ACROSS / 2).div_euclid(BOX_WIDTH),
        ];
        let mut best = [(i32::MAX, Level::DRY); 3];
        for i in 0..=1 {
            for j in 0..=2 {
                for k in 0..=1 {
                    let [bx, by, bz]: [i32; 3] =
                        std::array::from_fn(|a| low[a] + [i, j, k][a] - self.first[a]);
                    let index = (by * BOXES_ACROSS + bz) * BOXES_ACROSS + bx;
                    let (pos, level) = self.found[index as usize];
                    let (dx, dy, dz) = (pos[0] - x, pos[1] - y, pos[2] - z);
                    let there = (dx * dx + dy * dy + dz * dz, level);
                    if there.0 <= best[0].0 {
                        best = [there, best[0], best[1]];
                    } else if there.0 <= best[1].0 {
                        best = [best[0], there, best[1]];
                    } else if there.0 <= best[2].0 {
                        best[2] = there;
                    }
                }
            }
        }
        best
    }

    /// How hard two aquifers push for a wall between them at a cell (TFC's
    /// `calculatePressure`): as much as can be for lava against water, nothing if their levels
    /// are the same, else more the nearer the cell is to halfway between their levels.
    ///
    /// * `noise`: The barrier's noise at the cell, if an earlier pair has needed it.
    fn pressure(&self, [x, y, z]: [i32; 3], noise: &mut Option<f64>, a: Level, b: Level) -> f64 {
        if a.lava_at(y) && b.water_at(y) || a.water_at(y) && b.lava_at(y) {
            return 1.0;
        }
        let apart = f64::from((a.top - b.top).abs());
        if apart == 0.0 {
            return 0.0;
        }
        let over_middle = f64::from(y) + 0.5 - 0.5 * f64::from(a.top + b.top);
        // Positive between the two levels, negative outside them.
        let between = 0.5 * apart - over_middle.abs();
        let pressure = if over_middle > 0.0 {
            between / if between > 0.0 { 1.5 } else { 2.5 }
        } else {
            (between + 3.0) / if between > -3.0 { 3.0 } else { 10.0 }
        };
        if !(-2.0..=2.0).contains(&pressure) {
            return pressure;
        }
        let noise = *noise.get_or_insert_with(|| {
            self.barrier
                .sample(f64::from(x), f64::from(y) * 0.5, f64::from(z))
        });
        noise + pressure
    }
}

// ---- how high they reach ----

/// How high a biome lets aquifers stand at a column (TFC's `aquiferHeightOffset`): its own
/// ground there, or so far under it. Over 16 under sea level, the biomes with caves of their own
/// open to the sea's water have none.
///
/// * `biome`: The biome.
/// * `ground`: Its height there, before any blending.
pub fn biome_surface(biome: Biome, ground: f64) -> f64 {
    use Biome::*;
    let under = match biome {
        biome if has_cenotes(biome) => return f64::from(SEA_LEVEL_Y - 16),
        MountainLake
        | OldMountainLake
        | OceanicMountainLake
        | VolcanicMountainLake
        | VolcanicOceanicMountainLake
        | PlateauLake
        | SubglacialLake => return f64::from(SEA_LEVEL_Y - 16),
        Hills
        | OceanicMountains
        | VolcanicOceanicMountains
        | VolcanicMountainIslands
        | VolcanicIsland => 8.0,
        Plains => 12.0,
        RiftLake
        | Lowlands
        | SaltMarsh
        | LowCanyons
        | RiverValley
        | Shore
        | TidalFlats
        | Lake
        | TowerKarstLake
        | TowerKarstBay
        | ActiveShieldVolcano
        | DormantShieldVolcano
        | ExtinctShieldVolcano
        | AncientShieldVolcano
        | SunkenShieldVolcano
        | ShieldVolcanoShore
        | OldShieldVolcanoShore
        | MeltwaterLake
        | KnobAndKettle => 16.0,
        Ocean
        | OceanReef
        | DeepOcean
        | DeepOceanTrench
        | OceanicVolcanicArc
        | OceanAtolls
        | DeepOceanAtolls
        | OceanRidge
        | MudFlats
        | SaltFlats
        | DuneSea
        | GrassyDunes
        | WhorledCanyons
        | StairStepCanyons
        | Mesas
        | Buttes
        | Hoodoos
        | IceSheetOceanicMountainsEdge
        | IceSheetShore
        | GlaciatedOceanicMountains
        | GlaciatedVolcanicOceanicMountains
        | GlaciallyCarvedOceanicMountains
        | GlaciallyCarvedVolcanicOceanicMountains => 24.0,
        SeaStacks | TerraceUpper | TerraceLower | SetbackCliffs | CoastalDunes | RockyShores
        | Embayments => 40.0,
        _ => 0.0,
    };
    ground - under
}

/// How high aquifers may stand round a chunk (TFC's `sampleAquiferSurfaceHeight`): for each of
/// 4x4 chunks, from the one before it, the lowest of the ground at 5x5 places up to a chunk
/// away, less what its biome takes off, with rivers holding them well down and what's over sea
/// level counting for less. Anything above stands at sea level.
///
/// * `min_x`, `min_z`: The chunk's minimum corner, in blocks.
/// * `biome_at`: The biome at a column, from [`LOOK_BEHIND`] blocks before the corner to 48
///   past it. Never a river.
/// * `height_of`: A biome's own height at a column.
/// * `by_river`: Whether a river's middle is within [`RIVER_REACH`] of a column.
pub fn surface_heights(
    (min_x, min_z): (i32, i32),
    biome_at: impl Fn(i32, i32) -> Biome,
    height_of: impl Fn(Biome, i32, i32) -> f64,
    by_river: impl Fn(i32, i32) -> bool,
) -> [i32; HEIGHTS_ACROSS * HEIGHTS_ACROSS] {
    const SAMPLES: usize = 11;
    let sea = f64::from(SEA_LEVEL_Y);
    let mut sampled = [0.0; SAMPLES * SAMPLES];
    for (i, height) in sampled.iter_mut().enumerate() {
        let x = min_x - LOOK_BEHIND + 8 * (i % SAMPLES) as i32;
        let z = min_z - LOOK_BEHIND + 8 * (i / SAMPLES) as i32;
        let biome = biome_at(x, z);
        *height = biome_surface(biome, height_of(biome, x, z));
        if biome.has_rivers() && *height > sea - 24.0 && by_river(x, z) {
            *height = sea - 24.0;
        }
        if *height > sea {
            *height = 0.3 * sea + 0.7 * *height;
        }
    }
    std::array::from_fn(|i| {
        let (x, z) = (2 * (i % HEIGHTS_ACROSS), 2 * (i / HEIGHTS_ACROSS));
        (0..25)
            .map(|j| sampled[x + j % 5 + SAMPLES * (z + j / 5)])
            .fold(f64::MAX, f64::min) as i32
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cells of a chunk of TFC's own `TFCAquifer`, compiled and run with its barrier noise at
    /// 0: all 40 000 random cells of 200 chunks came out the same.
    #[test]
    fn aquifers_match_tfcs() {
        use Contents::*;
        let aquifers = Aquifers::with(
            (99, -77i64 as u64),
            -804_926_673_978_931_997i64 as u64,
            5_862_044_310_927_054_844,
            NormalNoise::new(1, "none", -3, &[0.0]),
        );
        let surface = [
            92, 32, 25, 38, 23, 94, 84, 99, 96, 53, 40, 38, 43, 58, 58, 36,
        ];
        let chunk = aquifers.around_chunk(89, -979, surface);
        for (x, y, z, density, expected) in [
            (1438, 20, -15661, 0.0, Some(Water)),
            (1432, 35, -15651, -0.039, Some(Water)),
            (1425, 57, -15649, -0.305, Some(Water)),
            (1428, -29, -15655, -0.258, Some(Air)),
            (1432, -17, -15660, 0.0, Some(Air)),
            (1431, 39, -15664, -0.974, Some(SeaLevelWater)),
            (1426, 36, -15651, -0.947, Some(SeaLevelWater)),
            (1424, 19, -15659, 0.0, None),
            (1437, 53, -15649, -0.111, None),
            (1430, -14, -15651, -0.941, None),
            (1430, -60, -15664, -0.294, Some(Lava)),
            (1433, -61, -15658, -0.024, Some(Lava)),
        ] {
            assert_eq!(chunk.contents(x, y, z, density), expected, "{x}, {y}, {z}");
        }
    }

    #[test]
    fn solid_cells_stay_solid_and_the_bottom_of_the_world_is_lava() {
        let aquifers = Aquifers::new(42);
        let chunk = aquifers.around_chunk(0, 0, [60; 16]);
        assert_eq!(chunk.contents(3, 10, 4, 0.01), None);
        for y in MIN_Y..LAVA_LEVEL_Y {
            assert_eq!(chunk.contents(3, y, 4, 0.0), Some(Contents::Lava));
        }
    }

    #[test]
    fn no_water_stands_beside_open_air_under_its_level() {
        // Every cell as open as a carver leaves it: water's neighbours are water or wall.
        let aquifers = Aquifers::new(42);
        let (mut beside, mut walls, mut wet) = (0, 0, 0);
        for c in 0..12 {
            let chunk = aquifers.around_chunk(c, 3 * c, [70; 16]);
            for i in 0..15 * 15 * 110 {
                let (x, y, z) = (16 * c + i % 15, i / 225 - 50, 48 * c + i / 15 % 15);
                match chunk.contents(x, y, z, 0.0) {
                    Some(Contents::Water) => wet += 1,
                    None => {
                        walls += 1;
                        continue;
                    }
                    _ => continue,
                }
                for (dx, dz) in [(1, 0), (0, 1)] {
                    let there = chunk.contents(x + dx, y, z + dz, 0.0);
                    beside += usize::from(there == Some(Contents::Air));
                }
            }
        }
        assert!(wet > 1000 && walls > 1000, "{wet} wet, {walls} walls");
        assert!(beside * 20 < wet, "{beside} of {wet} would spill");
    }

    #[test]
    fn neighbouring_chunks_agree_on_their_aquifers() {
        let aquifers = Aquifers::new(42);
        let west = aquifers.around_chunk(4, -3, [50; 16]);
        let east = aquifers.around_chunk(5, -3, [50; 16]);
        // Every box they share.
        let shared = west.found.iter().filter(|a| east.found.contains(a)).count();
        assert_eq!(shared as i32, 2 * BOXES_ACROSS * BOX_LAYERS);
    }

    #[test]
    fn rivers_and_low_ground_hold_aquifers_down() {
        let heights = |ground: f64, river: bool| {
            surface_heights(
                (0, 0),
                |_, _| Biome::Badlands,
                |_, _, _| ground,
                |_, _| river,
            )[5]
        };
        assert_eq!(heights(50.0, false), 50);
        assert_eq!(heights(163.0, false), 133, "0.7 of what's over the sea");
        assert_eq!(heights(163.0, true), SEA_LEVEL_Y - 24);
        assert_eq!(biome_surface(Biome::Ocean, 40.0), 16.0);
        assert_eq!(biome_surface(Biome::CenotePlains, 80.0), 47.0);
        // One low spot is enough, for every window it is in.
        let dip = surface_heights(
            (0, 0),
            |_, _| Biome::Badlands,
            |_, x, z| if (x, z) == (16, 16) { 20.0 } else { 60.0 },
            |_, _| false,
        );
        assert_eq!((dip[5], dip[0], dip[15]), (20, 60, 20));
    }
}
