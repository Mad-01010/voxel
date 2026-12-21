//! The sea's and the shore's decorations (TFC's `ocean_decorations` and
//! `shore_decorations`, in its surface decoration step, after its `ocean_plants`): kelp
//! in cool seas, shells on the sea floor, and driftwood, seaweed, sticks and guano along
//! the shore.
//!
//! Kelp grows in columns ([`Kelp`], [`KelpPart`]): a patch now and then, each of its
//! tries a column from the sea floor up towards the surface, 7 to 14 blocks tall, its
//! top block a head. The rest are TFC's groundcover blocks ([`Groundcover`], and the
//! forest's sticks): patches of a few, each try on the ground of its own column, under
//! water (holding it) or out of it. Driftwood keeps to the high tide line, sticks to just
//! above it, and guano to bare rock a little way above the sea.
//!
//! A biome runs the sea's decorations or the shore's only if it lists them
//! ([`has_ocean_decorations`], [`has_shore_decorations`]); shells are in both lists, and
//! run if either is.
//!
//! The sea's list starts with TFC's giant kelp, which has its own module
//! ([`crate::giant_kelp`]).
//!
//! Must not depend on the engine: it only produces [`Placements`].

use crate::{
    biome::Biome,
    features::{Condition, Ground, Placement, Placements, Step},
    fill::{MIN_Y, TerrainBlock},
    fluid::Fluid,
    litter::StickShape,
    plants::{Groundcover, Kelp, KelpPart},
    rng::Rng,
    surface::{ChunkClimate, ColumnClimate},
    trees::forest::temperature_at,
};

/// The climate a decoration's patch needs at its centre (TFC's `climate` placement):
/// inclusive bounds on the temperature (°C, cooled for height) and average groundwater
/// (mm: rainfall plus what big rivers add), and whether it's `fuzzy`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Climate {
    /// The temperature, °C: inclusive bounds.
    pub temperature: (f32, f32),
    /// The average groundwater, mm: inclusive bounds.
    pub groundwater: (f32, f32),
    /// Whether, inside the bounds, the edges are thinned (TFC's `fuzzy`): see
    /// [`Climate::fits`].
    pub fuzzy: bool,
}

/// The rain variance bounds every decoration has: TFC's defaults, -1 to 1, the whole
/// range.
const RAIN_VARIANCE: (f32, f32) = (-1.0, 1.0);

impl Climate {
    /// Whether a spot's climate suits the patch (TFC's `ClimatePlacement.isValid`).
    ///
    /// Inside the bounds, a fuzzy climate takes how far the spot is from the middle of
    /// each range, as a fraction of the range's width, and keeps the spot only if the
    /// product of two random numbers from 0 to 1 is over the largest of them: so the
    /// middle always passes, and the edges about a quarter of the time.
    ///
    /// * `temperature`: The temperature there, °C, cooled for its height.
    /// * `groundwater`: The average groundwater there, mm.
    /// * `rain_variance`: The rain variance there, -1 to 1.
    /// * `rng`: Random numbers: two are drawn if it's fuzzy and inside the bounds.
    pub fn fits(
        &self,
        temperature: f32,
        groundwater: f32,
        rain_variance: f32,
        rng: &mut Rng,
    ) -> bool {
        let ranges = [
            (temperature, self.temperature),
            (groundwater, self.groundwater),
            (rain_variance, RAIN_VARIANCE),
        ];
        if !ranges.iter().all(|&(v, (lo, hi))| (lo..=hi).contains(&v)) {
            return false;
        }
        if !self.fuzzy {
            return true;
        }
        // Java's `Math.max` keeps a NaN where Rust's `f32::max` drops it. A range with no
        // bounds has an infinite width and a NaN middle, so its delta is NaN, and in
        // TFC that makes the whole test fail (its rooted dirt never generates).
        let java_max = |a: f32, b: f32| {
            if a.is_nan() || b.is_nan() {
                f32::NAN
            } else {
                a.max(b)
            }
        };
        let off_centre = ranges
            .iter()
            .map(|&(v, (lo, hi))| (v - (lo + hi) / 2.0).abs() / (hi - lo))
            .fold(0.0, java_max);
        // Both numbers are drawn even when the test can't pass, as in Java.
        rng.next_f64() * rng.next_f64() > off_centre as f64
    }

    /// [`Climate::fits`], for a column's climate at height `y`.
    ///
    /// * `column`: The column's climate.
    /// * `y`: The height the patch was placed at (TFC y), for the temperature.
    /// * `rng`: Random numbers, as for [`Climate::fits`].
    pub fn fits_column(&self, column: ColumnClimate, y: i32, rng: &mut Rng) -> bool {
        self.fits(
            temperature_at(y, column.temperature),
            column.average_groundwater(),
            column.rain_variance,
            rng,
        )
    }
}

/// Whether a biome has TFC's `ocean_decorations` (its kelps and shells): the seas near
/// land, but not the deep ocean or the shores, and the salt marsh.
///
/// * `biome`: The biome.
pub fn has_ocean_decorations(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        GlaciallyCarvedOceanicMountains
            | GlaciallyCarvedVolcanicOceanicMountains
            | GlaciatedOceanicMountains
            | GlaciatedVolcanicOceanicMountains
            | IceSheetOceanicMountains
            | IceSheetOceanicMountainsEdge
            | IceSheetVolcanicOceanicMountains
            | Ocean
            | OceanAtolls
            | OceanReef
            | OceanicMountainLake
            | OceanicMountains
            | OceanicVolcanicArc
            | SaltMarsh
            | VolcanicIsland
            | VolcanicMountainIslands
            | VolcanicOceanicMountainLake
            | VolcanicOceanicMountains
    )
}

/// Whether a biome has TFC's `shore_decorations` (its driftwood, shells, seaweed, sticks
/// and guano): the shores, and the land biomes along them.
///
/// * `biome`: The biome.
pub fn has_shore_decorations(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        CoastalDunes
            | Embayments
            | GuanoIsland
            | IceSheetShore
            | OldShieldVolcanoShore
            | RockyShores
            | SeaStacks
            | SetbackCliffs
            | ShieldVolcanoShore
            | Shore
            | TerraceLower
            | TerraceUpper
            | TidalFlats
            | TowerKarstBay
    )
}

/// One of TFC's kelp features (`plant/winged_kelp`, `plant/leafy_kelp`): its configured
/// feature is a `tfc:kelp` (`TFCKelpFeature`), its placement a one in [`KELP_RARITY`]
/// chance and this climate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KelpPatch {
    /// The kelp.
    pub kelp: Kelp,
    /// The climate at the patch's centre (fuzzy).
    pub climate: Climate,
}

/// TFC's kelps, in its `ocean_decorations` order.
pub const KELP_PATCHES: [KelpPatch; 2] = [
    KelpPatch {
        kelp: Kelp::Winged,
        climate: Climate {
            temperature: (-17.4, 12.6),
            groundwater: (0.0, 450.0),
            fuzzy: true,
        },
    },
    KelpPatch {
        kelp: Kelp::Leafy,
        climate: Climate {
            temperature: (-22.4, 17.6),
            groundwater: (0.0, 500.0),
            fuzzy: true,
        },
    },
];

/// One chunk in this many tries each kelp.
pub const KELP_RARITY: u32 = 2;
/// How many columns a kelp patch tries.
pub const KELP_TRIES: u32 = 64;
/// How far from the patch's centre a column can be, on x and z: less than this.
pub const KELP_RADIUS: u32 = 12;
/// How tall a column grows at most, if the water's deep enough: inclusive bounds.
pub const KELP_HEIGHT: (u32, u32) = (7, 14);

/// What a groundcover patch puts down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// One of the shore's groundcover blocks.
    Groundcover(Groundcover),
    /// A stick, as in the forest.
    Stick,
}

/// Where each try of a groundcover patch goes, and what it checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// On the sea floor, in salt water (the shells: `block_with_fluid` at
    /// `OCEAN_FLOOR_WG`, with `matching_blocks` salt water).
    SaltWater,
    /// On the ground or the sea floor, into air or water (`block_with_fluid` at
    /// `OCEAN_FLOOR_WG`, with `air_or_empty_fluid`), and, if given, only so many blocks
    /// above the high tide line: inclusive bounds (TFC's `intertidal`).
    Bed {
        /// Its height above the high tide line, whole blocks: inclusive bounds.
        above_tide: Option<(i32, i32)>,
    },
    /// On the top of the column (`simple_block` at `WORLD_SURFACE_WG`), on stone, so
    /// many blocks above the high tide line (guano).
    Stone {
        /// Its height above the high tide line, whole blocks: inclusive bounds.
        above_tide: (i32, i32),
    },
}

/// Which list of TFC's a groundcover patch is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    /// Only `shore_decorations`.
    Shore,
    /// Both `ocean_decorations` and `shore_decorations` (the shells).
    Both,
}

/// One of TFC's groundcover patches (a `random_patch` of `block_with_fluid` or
/// `simple_block` features): how rare, how big, where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundcoverPatch {
    /// What it puts down.
    pub item: Item,
    /// Which of TFC's lists it's in.
    pub list: List,
    /// One chunk in this many tries the patch.
    pub rarity: u32,
    /// How many it tries to place.
    pub tries: u32,
    /// How far from the patch's centre each lands, on x and z, at most.
    pub spread: u32,
    /// The climate at the patch's centre, if it needs one (never fuzzy).
    pub climate: Option<Climate>,
    /// Where each try goes.
    pub spot: Spot,
}

/// A climate that isn't fuzzy.
const fn plain(temperature: (f32, f32), groundwater: (f32, f32)) -> Option<Climate> {
    Some(Climate {
        temperature,
        groundwater,
        fuzzy: false,
    })
}

/// A shell patch (TFC's `clam_patch`, `mollusk_patch`, `mussel_patch`).
const fn shells(shell: Groundcover, climate: Option<Climate>) -> GroundcoverPatch {
    GroundcoverPatch {
        item: Item::Groundcover(shell),
        list: List::Both,
        rarity: 6,
        tries: 5,
        spread: 15,
        climate,
        spot: Spot::SaltWater,
    }
}

/// TFC's groundcover patches, in the order its features run: driftwood first (it heads
/// `shore_decorations`), then the shells (which follow the kelps in `ocean_decorations`
/// and driftwood in `shore_decorations`), then the rest of the shore's.
pub const GROUNDCOVER_PATCHES: [GroundcoverPatch; 7] = [
    GroundcoverPatch {
        item: Item::Groundcover(Groundcover::Driftwood),
        list: List::Shore,
        rarity: 2,
        tries: 5,
        spread: 15,
        climate: None,
        spot: Spot::Bed {
            above_tide: Some((1, 1)),
        },
    },
    shells(Groundcover::Clam, plain((-50.0, 22.0), (10.0, 450.0))),
    shells(Groundcover::Mollusk, plain((-10.0, 30.0), (150.0, 500.0))),
    shells(Groundcover::Mussel, plain((10.0, 50.0), (100.0, 500.0))),
    GroundcoverPatch {
        item: Item::Groundcover(Groundcover::Seaweed),
        list: List::Shore,
        rarity: 5,
        tries: 8,
        spread: 15,
        climate: plain((-20.0, 50.0), (150.0, 500.0)),
        spot: Spot::Bed { above_tide: None },
    },
    GroundcoverPatch {
        item: Item::Stick,
        list: List::Shore,
        rarity: 2,
        tries: 18,
        spread: 15,
        climate: plain((-50.0, 50.0), (50.0, 500.0)),
        spot: Spot::Bed {
            above_tide: Some((1, 10)),
        },
    },
    GroundcoverPatch {
        item: Item::Groundcover(Groundcover::Guano),
        list: List::Shore,
        rarity: 4,
        tries: 25,
        spread: 6,
        climate: plain((-30.0, 10.0), (100.0, 500.0)),
        spot: Spot::Stone {
            above_tide: (2, 32),
        },
    },
];

/// A chunk's kelp, shells and shore litter: TFC's `ocean_decorations` if `ocean`, its
/// `shore_decorations` if `shore`, as one list in TFC's order. Giant kelp
/// ([`crate::giant_kelp::place_giant_kelp`]) and the other kelps ([`place_kelp`]) go
/// first, then the groundcover patches ([`place_groundcover`]).
///
/// * `out`: Where they go.
/// * `ground`: The ground around the chunk.
/// * `chunk`: Its position, in chunks.
/// * `climate`: Its climate.
/// * `rng`: Its random numbers, for features.
/// * `ocean`: Whether a biome nearby has TFC's `ocean_decorations`.
/// * `shore`: Whether a biome nearby has TFC's `shore_decorations`.
///
/// Returns how many blocks it tried to place.
pub fn place_coast(
    out: &mut Placements,
    ground: &impl Ground,
    chunk: (i32, i32),
    climate: &ChunkClimate,
    rng: &mut Rng,
    ocean: bool,
    shore: bool,
) -> usize {
    let mut tried = 0;
    if ocean {
        tried += crate::giant_kelp::place_giant_kelp(out, ground, chunk, climate, rng);
        for patch in &KELP_PATCHES {
            tried += place_kelp(out, ground, chunk, patch, climate, rng);
        }
    }
    for patch in &GROUNDCOVER_PATCHES {
        let listed = match patch.list {
            List::Shore => shore,
            List::Both => ocean || shore,
        };
        if listed {
            tried += place_groundcover(out, ground, chunk, patch, climate, rng);
        }
    }
    tried
}

/// One kelp feature (TFC's `TFCKelpFeature`, with its placement: the chunk corner's
/// `OCEAN_FLOOR_WG` height, then `in_square`, the rarity, the climate and
/// `air_or_empty_fluid`).
///
/// TFC takes the height at the chunk's corner before moving to a random column, and
/// checks the climate and that the spot is open (air or water) at that height in the
/// new column: kept here.
///
/// Then up to [`KELP_TRIES`] columns, each at an offset `below(12) - below(12)` on x,
/// then z: on the column's floor, if it's salt water, a column of a random height up to
/// [`KELP_HEIGHT`], bodies up to a head, which goes either at the top or just under the
/// last of the water. TFC gives the head a random age (22 to 25); it only matters to
/// growth, which isn't done, but the number is drawn all the same.
///
/// The blocks are listed bottom up, each with [`Condition::Kelp`], so that when the chunk
/// is finished, a column whose floor is taken (by a sea grass) doesn't grow.
///
/// * `out`: Where it goes.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `patch`: Which kelp.
/// * `climate`: The chunk's climate.
/// * `rng`: Random numbers.
///
/// Returns how many blocks it tried to place.
pub fn place_kelp(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    patch: &KelpPatch,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    let (x0, z0) = (16 * chunk_x, 16 * chunk_z);
    let y = ground.height(x0, z0) + 1;
    let (x, z) = (x0 + rng.below(16) as i32, z0 + rng.below(16) as i32);
    if rng.next_f64() >= 1.0 / KELP_RARITY as f64 {
        return 0;
    }
    if !patch.climate.fits_column(climate.at(x, z), y, rng) || ground.solid(x, y, z) {
        return 0;
    }
    let mut tried = 0;
    for _ in 0..KELP_TRIES {
        let mut offset = || rng.below(KELP_RADIUS) as i32 - rng.below(KELP_RADIUS) as i32;
        let (tx, tz) = (x + offset(), z + offset());
        let floor = ground.height(tx, tz) + 1;
        // The kelp holds only salt water: in fresh water (or air) TFC's `fillWithFluid`
        // gives nothing, and it moves on.
        if ground.fluid(tx, floor, tz) != Some(Fluid::Salt) {
            continue;
        }
        let height = KELP_HEIGHT.0 + rng.below(KELP_HEIGHT.1 - KELP_HEIGHT.0 + 1);
        for i in 0..height as i32 {
            let ty = floor + i;
            // Out of the water: nothing above can stand on it.
            if !ground.water(tx, ty, tz) {
                break;
            }
            let top = i + 1 == height as i32 || !ground.water(tx, ty + 1, tz);
            let part = if top { KelpPart::Head } else { KelpPart::Body };
            out.push(
                Step::SurfaceDecoration,
                Placement {
                    pos: [tx, ty, tz],
                    block: TerrainBlock::Kelp(patch.kelp, part),
                    condition: Condition::Kelp,
                },
            );
            tried += 1;
            if top {
                let _age = 22 + rng.below(4);
                break;
            }
        }
    }
    tried
}

/// One groundcover patch (Minecraft's `random_patch`, with TFC's placement: the rarity,
/// then `in_square`, then its climate, if it has one).
///
/// The patch's own placement takes no height, so its climate is read at the bottom of the
/// world (where the temperature isn't cooled). Then `tries` tries, each at an offset
/// `below(spread + 1) - below(spread + 1)` along x, then the same for 1 along y
/// (unused), then along z, each on its own column (see [`Spot`]). The height above the
/// high tide line is checked here, against the terrain, as TFC truncates it
/// (`(int) (y - tide)`); the rest when the chunk it lands in is finished
/// ([`Condition::Groundcover`], [`Condition::OnStone`]).
///
/// A stick's shape isn't TFC's: TFC picks one of its models from the position when it
/// draws it, and so does this, from the column, so no random number is drawn for it.
///
/// * `out`: Where it goes.
/// * `ground`: The ground around the chunk.
/// * `chunk_x`, `chunk_z`: The chunk, in chunks.
/// * `patch`: The patch.
/// * `climate`: The chunk's climate.
/// * `rng`: Random numbers.
///
/// Returns how many it tried to place.
pub fn place_groundcover(
    out: &mut Placements,
    ground: &impl Ground,
    (chunk_x, chunk_z): (i32, i32),
    patch: &GroundcoverPatch,
    climate: &ChunkClimate,
    rng: &mut Rng,
) -> usize {
    if rng.next_f64() >= 1.0 / patch.rarity as f64 {
        return 0;
    }
    let x = 16 * chunk_x + rng.below(16) as i32;
    let z = 16 * chunk_z + rng.below(16) as i32;
    if let Some(needs) = patch.climate
        && !needs.fits_column(climate.at(x, z), MIN_Y, rng)
    {
        return 0;
    }
    for _ in 0..patch.tries {
        let mut spread = |reach: u32| rng.below(reach + 1) as i32 - rng.below(reach + 1) as i32;
        let (dx, _dy, dz) = (spread(patch.spread), spread(1), spread(patch.spread));
        let (tx, tz) = (x + dx, z + dz);
        let (y, above_tide, condition) = match patch.spot {
            Spot::SaltWater => (
                ground.height(tx, tz) + 1,
                None,
                Condition::Groundcover {
                    salt_water_only: true,
                },
            ),
            Spot::Bed { above_tide } => (
                ground.height(tx, tz) + 1,
                above_tide,
                Condition::Groundcover {
                    salt_water_only: false,
                },
            ),
            Spot::Stone { above_tide } => (
                ground.world_surface(tx, tz),
                Some(above_tide),
                Condition::OnStone,
            ),
        };
        if let Some((least, most)) = above_tide {
            let elevation = (y as f64 - ground.tide(tx, tz)) as i32;
            if !(least..=most).contains(&elevation) {
                continue;
            }
        }
        let block = match patch.item {
            Item::Groundcover(item) => TerrainBlock::Groundcover(item),
            Item::Stick => TerrainBlock::Stick(StickShape::ALL[(tx ^ tz).rem_euclid(4) as usize]),
        };
        out.push(
            Step::SurfaceDecoration,
            Placement {
                pos: [tx, 0, tz],
                block,
                condition,
            },
        );
    }
    patch.tries as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fill::SEA_LEVEL_Y, rock::Rock};

    /// A sea for tests: flat ground at `floor` everywhere, `water` over it up to sea
    /// level, and the high tide line at `tide`.
    struct Sea {
        floor: i32,
        water: Fluid,
        tide: f64,
    }

    impl Sea {
        /// Salt water over a floor at `floor`, the tide at sea level.
        fn salt(floor: i32) -> Self {
            Sea {
                floor,
                water: Fluid::Salt,
                tide: SEA_LEVEL_Y as f64,
            }
        }
    }

    impl Ground for Sea {
        fn height(&self, _: i32, _: i32) -> i32 {
            self.floor
        }
        fn solid(&self, _: i32, y: i32, _: i32) -> bool {
            y <= self.floor
        }
        fn fluid(&self, _: i32, y: i32, _: i32) -> Option<Fluid> {
            (y > self.floor && y < SEA_LEVEL_Y).then_some(self.water)
        }
        fn block(&self, _: i32, _: i32, _: i32) -> Option<TerrainBlock> {
            None
        }
        fn surface_rock(&self, _: i32, _: i32) -> Rock {
            Rock::Granite
        }
        fn tide(&self, _: i32, _: i32) -> f64 {
            self.tide
        }
    }

    /// A climate the same everywhere.
    fn climate(temperature: f32, rainfall: f32) -> ChunkClimate {
        ChunkClimate::uniform(ColumnClimate {
            temperature,
            rainfall,
            rain_variance: 0.0,
            base_groundwater: 0.0,
        })
    }

    /// Every kelp column over many chunks' tries, one per try: each starts on the floor.
    /// (Two tries can pick the same column: the second fails when the chunk is
    /// finished, as in TFC.)
    fn kelp_columns(sea: &Sea, seeds: u64) -> Vec<Vec<Placement>> {
        let mut columns: Vec<Vec<Placement>> = Vec::new();
        for seed in 0..seeds {
            let mut out = Placements::new(0, 0);
            place_kelp(
                &mut out,
                sea,
                (0, 0),
                &KELP_PATCHES[0],
                &climate(0.0, 200.0),
                &mut Rng::new(seed),
            );
            for &p in out.step(Step::SurfaceDecoration) {
                match columns.last_mut() {
                    Some(column) if p.pos[1] != sea.floor + 1 => column.push(p),
                    _ => columns.push(vec![p]),
                }
            }
        }
        columns
    }

    #[test]
    fn biomes_list_their_sea_and_shore_decorations() {
        assert!(has_ocean_decorations(Biome::Ocean));
        assert!(has_ocean_decorations(Biome::SaltMarsh));
        assert!(!has_ocean_decorations(Biome::DeepOcean));
        assert!(!has_ocean_decorations(Biome::Shore));
        assert!(has_shore_decorations(Biome::Shore));
        assert!(has_shore_decorations(Biome::TidalFlats));
        assert!(!has_shore_decorations(Biome::Ocean));
        assert!(!has_shore_decorations(Biome::Plains));
    }

    #[test]
    fn a_fuzzy_climate_keeps_its_middle_and_thins_its_edges() {
        let fuzzy = KELP_PATCHES[0].climate;
        let middle = (fuzzy.temperature.0 + fuzzy.temperature.1) / 2.0;
        let edge = fuzzy.temperature.1 - 0.5;
        let mut rng = Rng::new(1);
        let kept =
            |t: f32, rng: &mut Rng| (0..1000).filter(|_| fuzzy.fits(t, 225.0, 0.0, rng)).count();
        // At the middle of every range, only two numbers multiplied over 0 fail it.
        assert_eq!(kept(middle, &mut rng), 1000);
        // Almost half a range off: kept only when the product is over ~0.48.
        let near_edge = kept(edge, &mut rng);
        assert!((50..250).contains(&near_edge), "{near_edge}");
    }

    #[test]
    fn a_climate_outside_its_bounds_draws_no_numbers() {
        let fuzzy = KELP_PATCHES[0].climate;
        let mut rng = Rng::new(7);
        let before = rng.clone().next_u64();
        assert!(!fuzzy.fits(30.0, 200.0, 0.0, &mut rng));
        assert_eq!(rng.next_u64(), before);
    }

    #[test]
    fn kelp_grows_up_from_the_floor_and_ends_in_a_head() {
        let sea = Sea::salt(30);
        let columns = kelp_columns(&sea, 40);
        assert!(columns.len() > 100, "{} columns", columns.len());
        for column in columns {
            let (lo, hi) = KELP_HEIGHT;
            assert!((lo as usize..=hi as usize).contains(&column.len()));
            for (i, p) in column.iter().enumerate() {
                assert_eq!(p.pos[1], sea.floor + 1 + i as i32);
                assert_eq!(p.condition, Condition::Kelp);
                let part = if i + 1 == column.len() {
                    KelpPart::Head
                } else {
                    KelpPart::Body
                };
                assert_eq!(p.block, TerrainBlock::Kelp(Kelp::Winged, part));
            }
        }
    }

    #[test]
    fn kelp_in_shallow_water_tops_out_just_under_the_surface() {
        // Four blocks of water, 59 to 62.
        let sea = Sea::salt(58);
        let columns = kelp_columns(&sea, 40);
        assert!(!columns.is_empty());
        for column in columns {
            assert_eq!(column.len(), 4);
            let top = column.last().unwrap();
            assert_eq!(top.pos[1], SEA_LEVEL_Y - 1);
            assert_eq!(top.block, TerrainBlock::Kelp(Kelp::Winged, KelpPart::Head));
        }
    }

    #[test]
    fn kelp_doesnt_grow_in_fresh_water() {
        let lake = Sea {
            water: Fluid::Fresh,
            ..Sea::salt(30)
        };
        assert!(kelp_columns(&lake, 40).is_empty());
    }

    #[test]
    fn kelp_keeps_to_its_climate() {
        let sea = Sea::salt(30);
        for seed in 0..40 {
            let mut out = Placements::new(0, 0);
            let placed = place_kelp(
                &mut out,
                &sea,
                (0, 0),
                &KELP_PATCHES[0],
                &climate(25.0, 200.0),
                &mut Rng::new(seed),
            );
            assert_eq!(placed, 0);
        }
    }

    /// Every placement of one groundcover patch over many chunks' tries.
    fn groundcover(sea: &Sea, patch: &GroundcoverPatch, temperature: f32) -> Vec<Placement> {
        let mut all = Vec::new();
        for seed in 0..200 {
            let mut out = Placements::new(0, 0);
            place_groundcover(
                &mut out,
                sea,
                (0, 0),
                patch,
                &climate(temperature, 300.0),
                &mut Rng::new(seed),
            );
            all.extend_from_slice(out.step(Step::SurfaceDecoration));
        }
        all
    }

    fn patch(item: Item) -> &'static GroundcoverPatch {
        GROUNDCOVER_PATCHES
            .iter()
            .find(|p| p.item == item)
            .expect("there's a patch of it")
    }

    #[test]
    fn shells_go_to_the_floor_of_salt_water() {
        let clams = groundcover(
            &Sea::salt(40),
            patch(Item::Groundcover(Groundcover::Clam)),
            10.0,
        );
        assert!(!clams.is_empty());
        for p in clams {
            assert_eq!(p.block, TerrainBlock::Groundcover(Groundcover::Clam));
            assert_eq!(
                p.condition,
                Condition::Groundcover {
                    salt_water_only: true
                }
            );
        }
    }

    #[test]
    fn driftwood_keeps_to_the_high_tide_line() {
        let driftwood = patch(Item::Groundcover(Groundcover::Driftwood));
        // Ground at 63, so the spot is at 64: one block above a tide at 63.
        let beach = Sea::salt(63);
        assert!(!groundcover(&beach, driftwood, 10.0).is_empty());
        // A block higher, or a block lower, and there's none.
        for floor in [62, 64] {
            assert!(groundcover(&Sea::salt(floor), driftwood, 10.0).is_empty());
        }
    }

    #[test]
    fn sticks_wash_up_on_beaches_above_the_tide() {
        let sticks = patch(Item::Stick);
        for floor in [63, 72] {
            let placed = groundcover(&Sea::salt(floor), sticks, 10.0);
            assert!(!placed.is_empty(), "none at {floor}");
            assert!(
                placed
                    .iter()
                    .all(|p| matches!(p.block, TerrainBlock::Stick(_)))
            );
        }
        assert!(groundcover(&Sea::salt(73), sticks, 10.0).is_empty());
        assert!(groundcover(&Sea::salt(50), sticks, 10.0).is_empty());
    }

    #[test]
    fn guano_lies_on_cold_cliffs() {
        let guano = patch(Item::Groundcover(Groundcover::Guano));
        let cliff = Sea::salt(80);
        let placed = groundcover(&cliff, guano, 0.0);
        assert!(!placed.is_empty());
        assert!(placed.iter().all(|p| p.condition == Condition::OnStone));
        // Too warm, and under the sea.
        assert!(groundcover(&cliff, guano, 20.0).is_empty());
        assert!(groundcover(&Sea::salt(40), guano, 0.0).is_empty());
    }

    #[test]
    fn only_the_listed_decorations_run() {
        let sea = Sea::salt(40);
        let climate = climate(5.0, 300.0);
        // Every block placed over 50 chunks' tries.
        let placed = |ocean, shore| {
            (0..50)
                .flat_map(|seed| {
                    let mut out = Placements::new(0, 0);
                    place_coast(
                        &mut out,
                        &sea,
                        (0, 0),
                        &climate,
                        &mut Rng::new(seed),
                        ocean,
                        shore,
                    );
                    out.step(Step::SurfaceDecoration)
                        .iter()
                        .map(|p| p.block)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        assert!(placed(false, false).is_empty());
        let ocean = placed(true, false);
        assert!(ocean.iter().any(|b| matches!(b, TerrainBlock::Kelp(..))));
        assert!(ocean.iter().all(|b| !matches!(
            b,
            TerrainBlock::Stick(_) | TerrainBlock::Groundcover(Groundcover::Seaweed)
        )));
        let shore = placed(false, true);
        assert!(shore.iter().all(|b| !matches!(b, TerrainBlock::Kelp(..))));
        assert!(shore.contains(&TerrainBlock::Groundcover(Groundcover::Seaweed)));
    }
}
