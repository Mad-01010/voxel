//! Task 16 (TFC's last): choose a biome for every point. Complete reference; nothing to fill in.
//!
//! It's one big decision per point, roughly in priority order:
//!
//! 1. **Special places**: islands, rift valleys.
//! 2. **Mountains**: which kind depends on how they formed (collision, coastal, inland) and on
//!    whether they're volcanic, then how glaciated they are from temperature vs. rainfall.
//! 3. **Other land**: ice sheet, ice-sheet edge, post-glacial landforms, then by rainfall
//!    (desert, semi-arid, normal), each picking from a table for the point's altitude band.
//! 4. **Sea**: barrier islands, reefs, then by ocean depth (with atolls in warm water).
//!
//! Then a few overrides: hotspot volcanoes, salt flats and dunes in very dry areas, badlands
//! turned to highlands where it's too wet, glaciated volcanoes, karst, and salt marshes on hot
//! wet coasts.
//!
//! **Variety within a rule.** Where a rule has a list of options, the pick comes from small
//! Voronoi blobs (`generator.biome_blobs()`), so a whole blob gets the same biome. The blob's
//! hash is XORed with a per-region random number, so the same list maps blobs to options
//! differently in each region.
//!
//! **"Ice sheet temperature".** Many rules compare temperature to `-16 + 0.006 * rainfall`
//! (the constant varies a little): the colder it is *for how wet it is*, the more ice. A wet
//! place can glaciate at a temperature where a dry one stays bare, because there's snow to
//! build glaciers from.
//!
//! **Karst.** Where the surface rock is one that water dissolves (chalk, dolomite, limestone
//! or marble: [`has_karst_surface`]) and there's over 250 mm of rain, ordinary land becomes the
//! karst biome nearest it in shape: tower karst where it's hot and very wet, stone forests
//! (shilin), bare pavements (burren), bowls (dolines) or sinkholes (cenotes).
//!
//! From TFC's `ChooseBiomes`. Unit conversions as usual: TFC's distance to edge, and distance
//! to ocean on land, are ours minus 1.

use super::continents::continent_value;
use super::{Altitude, HotspotAge, Ocean, Point, Region, RegionGenerator, Task, Terrain};
use crate::biome::Biome::{self, *};
use crate::rock_layers::{RockPoint, sample_at_layer};

// Choice tables, one row per altitude band (Low, Mid, High). Repeats are deliberate: they make
// an option more likely.

const ALTITUDE_BIOMES: [&[Biome]; 3] = [
    &[
        Plains,
        Plains,
        Hills,
        Hills,
        RollingHills,
        LowCanyons,
        Lowlands,
        Lowlands,
    ],
    &[
        Plains,
        Hills,
        RollingHills,
        RollingHills,
        RollingHills,
        Highlands,
        Buttes,
        Mesas,
        Badlands,
        PlateauWide,
        Canyons,
        Canyons,
        LowCanyons,
    ],
    &[
        Highlands,
        Highlands,
        Highlands,
        Highlands,
        RollingHills,
        RollingHills,
        Badlands,
        Badlands,
        StairStepCanyons,
        Plateau,
        Plateau,
        Plateau,
        PlateauWide,
        OldMountains,
        OldMountains,
        OldMountains,
        OldMountains,
    ],
];

const ICE_SHEET_ALTITUDE_BIOMES: [&[Biome]; 3] = [
    &[
        IceSheet,
        IceSheet,
        IceSheet,
        IceSheet,
        IceSheet,
        IceSheetTuyas,
    ],
    &[
        IceSheet,
        IceSheet,
        IceSheet,
        IceSheet,
        IceSheet,
        IceSheetTuyas,
        IceSheet,
        IceSheetTuyas,
    ],
    &[
        IceSheet,
        IceSheet,
        IceSheet,
        IceSheet,
        IceSheetTuyas,
        IceSheetTuyas,
        IceSheetMountains,
        IceSheetMountains,
    ],
];

const PALEO_ICE_SHEET_ALTITUDE_BIOMES: [&[Biome]; 3] = [
    &[
        PatternedGround,
        InvertedPatternedGround,
        KnobAndKettle,
        KnobAndKettle,
        KnobAndKettle,
        Drumlins,
        Tuyas,
        Lowlands,
        Lowlands,
    ],
    &[
        PatternedGround,
        KnobAndKettle,
        Drumlins,
        Drumlins,
        Drumlins,
        Drumlins,
        Tuyas,
        Tuyas,
    ],
    &[
        Drumlins,
        Drumlins,
        Drumlins,
        Badlands,
        Badlands,
        Plateau,
        Plateau,
        Plateau,
        PlateauWide,
        IceSheetMountains,
    ],
];

const DESERT_ALTITUDE_BIOMES: [&[Biome]; 3] = [
    &[
        Buttes,
        GrassyDunes,
        DuneSea,
        DuneSea,
        DuneSea,
        SaltFlats,
        SaltFlats,
    ],
    &[
        DuneSea,
        Buttes,
        Buttes,
        Hoodoos,
        Mesas,
        Mesas,
        StairStepCanyons,
        Badlands,
        Plateau,
        Canyons,
        WhorledCanyons,
    ],
    &[
        Hoodoos,
        Mesas,
        StairStepCanyons,
        StairStepCanyons,
        RockyPlateau,
        RockyPlateau,
        OldMountains,
        OldMountains,
        OldMountains,
        WhorledCanyons,
    ],
];

const SEMI_ARID_ALTITUDE_BIOMES: [&[Biome]; 3] = [
    &[
        Plains,
        Hills,
        Hills,
        GrassyDunes,
        GrassyDunes,
        GrassyDunes,
        GrassyDunes,
        LowCanyons,
        Lowlands,
        Lowlands,
        MudFlats,
    ],
    &[
        Plains,
        Hills,
        RollingHills,
        RollingHills,
        Highlands,
        Highlands,
        Badlands,
        Badlands,
        PlateauWide,
        Canyons,
        LowCanyons,
        WhorledCanyons,
        Buttes,
        Mesas,
        Mesas,
        Hoodoos,
    ],
    &[
        Highlands,
        Highlands,
        Mesas,
        Hoodoos,
        RollingHills,
        RollingHills,
        Badlands,
        Badlands,
        PlateauWide,
        RockyPlateau,
        StairStepCanyons,
        StairStepCanyons,
        OldMountains,
        OldMountains,
        WhorledCanyons,
    ],
];

const KNOB_AND_KETTLE_BIOMES: &[Biome] = &[KnobAndKettle, PatternedGround, InvertedPatternedGround];
const ISLAND_BIOMES: &[Biome] = &[
    RollingHills,
    VolcanicOceanicMountains,
    VolcanicMountainIslands,
    GuanoIsland,
];
const RIFT_VALLEY_BIOMES: &[Biome] = &[RiftValley, RiftValley, RiftValley, RiftLake, RiftLake];
const VOLCANIC_ARC_BIOMES: &[Biome] = &[
    VolcanicOceanicMountains,
    VolcanicOceanicMountains,
    VolcanicOceanicMountains,
    VolcanicIsland,
    OceanicVolcanicArc,
];
const BARRIER_ISLAND_BIOMES: &[Biome] = &[Plains, Plains, Plains, SaltMarsh, TidalFlats];

/// Picks from `choices` by blob: `(rng_seed ^ area_seed) mod len` (TFC's `randomSeededFrom`).
fn pick(rng_seed: u64, area_seed: u32, choices: &[Biome]) -> Biome {
    choices[((rng_seed ^ area_seed as u64) % choices.len() as u64) as usize]
}

/// Row in the altitude tables. Non-mountain land never reaches the `Mountain` band, but if it
/// did, the `High` row is the closest fit.
fn altitude_row(point: &Point) -> usize {
    match point.altitude() {
        Altitude::Low => 0,
        Altitude::Mid => 1,
        Altitude::High | Altitude::Mountain => 2,
    }
}

/// Glaciation for mountains: four steps from fully ice-covered to bare, depending on how far
/// above the "ice sheet temperature" `max_ice` the point is. The thresholds differ by mountain kind.
fn glaciated(temperature: f32, max_ice: f32, steps: [f32; 3], biomes: [Biome; 4]) -> Biome {
    if temperature < max_ice + steps[0] {
        biomes[0]
    } else if temperature < max_ice + steps[1] {
        biomes[1]
    } else if temperature < max_ice + steps[2] {
        biomes[2]
    } else {
        biomes[3]
    }
}

const OCEANIC_MOUNTAIN_ICE: [Biome; 4] = [
    IceSheetOceanicMountains,
    GlaciatedOceanicMountains,
    GlaciallyCarvedOceanicMountains,
    OceanicMountains,
];
const VOLCANIC_OCEANIC_MOUNTAIN_ICE: [Biome; 4] = [
    IceSheetVolcanicOceanicMountains,
    GlaciatedVolcanicOceanicMountains,
    GlaciallyCarvedVolcanicOceanicMountains,
    VolcanicOceanicMountains,
];
const COLLISIONAL_MOUNTAIN_ICE: [Biome; 4] = [
    IceSheetMountains,
    GlaciatedMountains,
    GlaciallyCarvedMountains,
    CollisionalMountains,
];
const MOUNTAIN_ICE: [Biome; 4] = [
    IceSheetMountains,
    GlaciatedMountains,
    GlaciallyCarvedMountains,
    Mountains,
];
const VOLCANIC_MOUNTAIN_ICE: [Biome; 4] = [
    IceSheetVolcanicMountains,
    GlaciatedVolcanicMountains,
    GlaciallyCarvedVolcanicMountains,
    VolcanicMountains,
];

/// The biome for a mountain point.
fn mountain_biome(generator: &RegionGenerator, gx: i32, gz: i32, p: &Point) -> Biome {
    let t = p.temperature;
    let tfc_edge = p.distance_to_edge as f64 - 1.0;
    let tfc_ocean = p.distance_to_ocean as f32 - 1.0;

    // Collision ranges (and the oceanic ranges beside them): the same band as the mountains
    // task used, a little narrower (1.2 instead of 1.5).
    if p.divergence < 0.0 && tfc_edge < 1.2 * continent_value(generator, gx, gz, p) - 5.2 {
        let max_ice = -16.0 + 0.006 * p.rainfall;
        return if tfc_ocean < 3.0 {
            glaciated(t, max_ice, [2.0, 6.0, 10.0], OCEANIC_MOUNTAIN_ICE)
        } else {
            glaciated(t, max_ice, [4.0, 8.0, 11.0], COLLISIONAL_MOUNTAIN_ICE)
        };
    }
    if p.coastal_mountain {
        let max_ice = -16.0 + 0.006 * p.rainfall;
        let table = if p.volcanic {
            VOLCANIC_OCEANIC_MOUNTAIN_ICE
        } else {
            OCEANIC_MOUNTAIN_ICE
        };
        return glaciated(t, max_ice, [2.0, 6.0, 10.0], table);
    }
    let max_ice = -14.0 + 0.006 * p.rainfall;
    let table = if p.volcanic {
        VOLCANIC_MOUNTAIN_ICE
    } else {
        MOUNTAIN_ICE
    };
    glaciated(t, max_ice, [4.0, 8.0, 11.0], table)
}

/// The biome for non-mountain land.
fn land_biome(rng_seed: u64, area_seed: u32, p: &Point) -> Biome {
    let (t, rain) = (p.temperature, p.rainfall);
    let max_ice = -17.0 + 0.006 * rain;
    let row = altitude_row(p);
    if t < max_ice {
        let biome = pick(rng_seed, area_seed, ICE_SHEET_ALTITUDE_BIOMES[row]);
        // TFC distance to ocean < 3, i.e. ours < 4: ice sheets meeting the sea.
        if p.distance_to_ocean < 4 && biome.is_flat_ice_sheet() {
            IceSheetOceanic
        } else {
            biome
        }
    } else if t < max_ice + 1.0 {
        IceSheetEdge
    } else if t < max_ice + 2.5 {
        pick(rng_seed, area_seed, KNOB_AND_KETTLE_BIOMES)
    } else if t < max_ice + 6.0 {
        pick(rng_seed, area_seed, PALEO_ICE_SHEET_ALTITUDE_BIOMES[row])
    } else if rain < 60.0 {
        pick(rng_seed, area_seed, DESERT_ALTITUDE_BIOMES[row])
    } else if rain < 155.0 {
        pick(rng_seed, area_seed, SEMI_ARID_ALTITUDE_BIOMES[row])
    } else {
        pick(rng_seed, area_seed, ALTITUDE_BIOMES[row])
    }
}

/// The biome for sea: barrier islands, reefs, then by depth.
fn sea_biome(rng_seed: u64, area_seed: u32, p: &Point) -> Biome {
    if p.barrier_island {
        return if p.volcanic {
            pick(rng_seed, area_seed, VOLCANIC_ARC_BIOMES)
        } else {
            pick(rng_seed, area_seed, BARRIER_ISLAND_BIOMES)
        };
    }
    let warm = p.temperature > 12.0;
    match p.terrain {
        Terrain::Ocean(Ocean::Reef) => {
            if p.volcanic {
                OceanicVolcanicArc
            } else {
                OceanReef
            }
        }
        Terrain::Ocean(Ocean::Shelf) => {
            if warm && p.distance_to_land > 4 {
                OceanAtolls
            } else {
                Ocean
            }
        }
        Terrain::Ocean(Ocean::Ridge) => OceanRidge,
        Terrain::Ocean(Ocean::Trench) => DeepOceanTrench,
        // Abyssal plain (and anything unexpected).
        _ => {
            if warm && p.distance_to_land > 3 {
                DeepOceanAtolls
            } else {
                DeepOcean
            }
        }
    }
}

/// The base biome, before the climate overrides.
fn base_biome(
    generator: &RegionGenerator,
    rng_seed: u64,
    area_seed: u32,
    gx: i32,
    gz: i32,
    p: &Point,
) -> Biome {
    let tfc_edge = p.distance_to_edge as i32 - 1;
    let tfc_ocean = p.distance_to_ocean as i32 - 1;
    if p.island {
        pick(rng_seed, area_seed, ISLAND_BIOMES)
    } else if tfc_edge < 3 && p.divergence > 0.0 && p.is_land() {
        // Rift valleys come before mountains, so they cut through ranges.
        if tfc_ocean > 2 {
            pick(rng_seed, area_seed, RIFT_VALLEY_BIOMES)
        } else {
            RiftValley
        }
    } else if p.river && tfc_edge > 4 && p.temperature > -16.0 + 0.006 * p.rainfall {
        // Wide rivers cut valleys, but not through ranges near plate edges, rifts, or ice sheets.
        RiverValley
    } else if p.mountain {
        mountain_biome(generator, gx, gz, p)
    } else if p.is_land() {
        land_biome(rng_seed, area_seed, p)
    } else {
        sea_biome(rng_seed, area_seed, p)
    }
}

/// Whether the top layer of rock at a point is one that water dissolves (TFC's
/// `KarstSurfaceRocks` task, which keeps the answer as `isSurfaceRockKarst`). The rock map
/// smooths the points' edges later, so it's an estimate near them, as in TFC.
///
/// * `p`: The point, with its rock chosen.
fn has_karst_surface(p: &Point) -> bool {
    let rock = RockPoint {
        kind: p.rock_type,
        seed: p.rock_seed,
    };
    sample_at_layer(rock, 0).is_karst()
}

/// The karst biome a biome becomes on rock that dissolves.
///
/// * `biome`: The biome it would be. Ones with no karst kind (seas, deserts, ice) are kept.
/// * `temperature`: The point's average temperature, °C.
/// * `rain`: Its rainfall, mm: over 250.
fn karst_biome(biome: Biome, temperature: f32, rain: f32) -> Biome {
    if rain <= 375.0 {
        if temperature > 5.0 {
            cenote_biome(biome)
        } else {
            doline_biome(biome)
        }
    } else if rain > 425.0 && rain + 10.0 * temperature > 500.0 {
        tower_karst_biome(biome)
    } else if temperature > 9.0 {
        shilin_biome(biome)
    } else if temperature < 0.0 {
        burren_biome(biome)
    } else {
        doline_biome(biome)
    }
}

/// Tower karst (TFC's `getTowerKarstBiome`).
fn tower_karst_biome(biome: Biome) -> Biome {
    match biome {
        SaltMarsh => TowerKarstBay,
        Lowlands => TowerKarstLake,
        Plains | LowCanyons => TowerKarstPlains,
        Canyons => TowerKarstCanyons,
        Hills | RollingHills | Badlands => TowerKarstHills,
        Highlands => TowerKarstHighlands,
        Plateau | PlateauWide => ExtremeDolinePlateau,
        OldMountains | Mountains | OceanicMountains => ExtremeDolineMountains,
        other => other,
    }
}

/// Stone forests (TFC's `getShilinBiome`). Hills have none, unlike rolling hills (kept).
fn shilin_biome(biome: Biome) -> Biome {
    match biome {
        Plains => ShilinPlains,
        Canyons => ShilinCanyons,
        RollingHills | Badlands => ShilinHills,
        Plateau | PlateauWide => ShilinPlateau,
        Highlands => ShilinHighlands,
        other => other,
    }
}

/// Bare limestone pavements (TFC's `getBurrenBiome`).
fn burren_biome(biome: Biome) -> Biome {
    match biome {
        Plains | Canyons => BurrenPlains,
        Badlands | Hills | RollingHills => BurrenBadlands,
        Drumlins => BurrenRocheMoutonee,
        Highlands => BurrenBadlandsTall,
        Plateau | PlateauWide => BurrenPlateau,
        other => other,
    }
}

/// Bowl-shaped sinkholes (TFC's `getDolineBiome`).
fn doline_biome(biome: Biome) -> Biome {
    match biome {
        Canyons => DolineCanyons,
        Plains | LowCanyons => DolinePlains,
        Hills => DolineHills,
        RollingHills => DolineRollingHills,
        Highlands => DolineHighlands,
        Plateau | PlateauWide => DolinePlateau,
        other => other,
    }
}

/// Deep, steep sinkholes (TFC's `getCenoteBiome`).
fn cenote_biome(biome: Biome) -> Biome {
    match biome {
        Canyons => CenoteCanyons,
        Plains | LowCanyons => CenotePlains,
        Hills => CenoteHills,
        RollingHills => CenoteRollingHills,
        Highlands => CenoteHighlands,
        Plateau | PlateauWide => CenotePlateau,
        other => other,
    }
}

/// The finished biome for one point: base biome, then the overrides.
pub fn choose_biome(
    generator: &RegionGenerator,
    rng_seed: u64,
    climate_seed: u64,
    gx: i32,
    gz: i32,
    p: &Point,
) -> Biome {
    let area_seed = generator.biome_blobs().cell(gx as f64, gz as f64).hash;
    let mut biome = base_biome(generator, rng_seed, area_seed, gx, gz, p);

    // Hotspot volcanoes, by age. Ancient ones under open water become sunken volcanoes.
    if let Some(age) = p.hotspot {
        biome = match age {
            HotspotAge::Ancient
                if matches!(biome, Ocean | DeepOcean | OceanReef | DeepOceanTrench) =>
            {
                SunkenShieldVolcano
            }
            HotspotAge::Ancient => AncientShieldVolcano,
            HotspotAge::Extinct => ExtinctShieldVolcano,
            HotspotAge::Dormant => DormantShieldVolcano,
            HotspotAge::Active => ActiveShieldVolcano,
        };
    }

    let (rain, t) = (p.rainfall, p.temperature);
    // A per-blob wobble so climate cut-offs aren't sharp lines.
    let wobble = ((area_seed as u64 ^ climate_seed) % 40) as f32;

    // Very dry: low, wet-looking biomes become salt flats and dunes. (TFC also checks
    // `rain < 90 + wobble`, which is always true when rain <= 55.)
    if rain <= 55.0 {
        biome = match biome {
            Lowlands | LowCanyons => SaltFlats,
            Hills | RollingHills | Plateau => DuneSea,
            other => other,
        };
    }
    if rain < 145.0 && matches!(biome, PatternedGround | InvertedPatternedGround) {
        biome = StoneCircles;
    }
    // Badlands need it to be dry.
    if rain > 420.0 + wobble && biome == Badlands {
        biome = Highlands;
    }

    // Volcanoes in the cold get glaciers.
    let max_ice = -14.0 + 0.006 * rain;
    let shield = matches!(
        biome,
        ActiveShieldVolcano | DormantShieldVolcano | ExtinctShieldVolcano
    );
    if p.is_land() && t < max_ice {
        if shield {
            biome = IceSheetShieldVolcano;
        }
    } else if t < max_ice + 4.0 && shield {
        biome = GlaciatedShieldVolcano;
    }

    if rain > 250.0 && has_karst_surface(p) {
        biome = karst_biome(biome, t, rain);
    }

    // Hot, wet, low coasts: mangrove-style salt marsh. (TFC distance to ocean <= 2, ours <= 3.)
    if p.distance_to_ocean <= 3 && biome == Lowlands && rain > 220.0 && t > 18.0 {
        biome = SaltMarsh;
    }

    if p.lake && biome.can_have_lake() {
        biome = biome.lake();
    }

    biome
}

/// Sets `biome` on every point.
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    let mut rng = generator.rng(region, Task::ChooseBiomes);
    let (rng_seed, climate_seed) = (rng.next_u64(), rng.next_u64());
    let positions: Vec<(i32, i32)> = region.iter().map(|(x, z, _)| (x, z)).collect();
    for (gx, gz) in positions {
        let biome = choose_biome(
            generator,
            rng_seed,
            climate_seed,
            gx,
            gz,
            region.at(gx, gz).unwrap(),
        );
        region.at_mut(gx, gz).unwrap().biome = Some(biome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshots() -> Vec<Region> {
        let generator = RegionGenerator::new(1337);
        (0..10)
            .map(|i| {
                generator.snapshot(
                    generator.sample_cell(i * 60 - 300, i * 110 - 550),
                    Task::ChooseBiomes,
                )
            })
            .collect()
    }

    #[test]
    fn every_point_gets_a_sensible_biome() {
        let mut seen = std::collections::HashSet::new();
        for region in snapshots() {
            for (gx, gz, p) in region.iter() {
                let biome = p
                    .biome
                    .unwrap_or_else(|| panic!("no biome at ({gx}, {gz})"));
                seen.insert(biome);
                if biome.is_ocean() {
                    assert!(
                        !p.is_land() || p.hotspot.is_some(),
                        "{biome:?} on land at ({gx}, {gz})"
                    );
                }
                // Rift valleys, lakes and river valleys cut into mountains, so a
                // mountain point can be any of them and still be right.
                let carved =
                    matches!(biome, RiftValley | RiftLake | RiverValley) || biome.is_lake();
                if p.mountain && p.hotspot.is_none() && !carved && !p.island {
                    let name = format!("{biome:?}");
                    assert!(name.contains("Mountains"), "mountain point got {biome:?}");
                }
            }
        }
        assert!(
            seen.len() >= 15,
            "only {} different biomes: {seen:?}",
            seen.len()
        );
    }
    #[test]
    fn karst_goes_by_climate() {
        // Cool and middling wet, warm and middling wet, then wetter: frozen, cool, warm, hot.
        for (temperature, rain, expected) in [
            (0.0, 300.0, DolinePlains),
            (10.0, 300.0, CenotePlains),
            (-5.0, 400.0, BurrenPlains),
            (5.0, 400.0, DolinePlains),
            (12.0, 400.0, ShilinPlains),
            (12.0, 450.0, TowerKarstPlains),
            // Very wet, but not hot enough for towers.
            (-5.0, 450.0, BurrenPlains),
        ] {
            let biome = karst_biome(Plains, temperature, rain);
            assert_eq!(biome, expected, "{temperature} °C, {rain} mm");
        }
        assert_eq!(karst_biome(IceSheet, -20.0, 400.0), IceSheet);
    }

    #[test]
    fn karst_is_only_on_rock_that_dissolves() {
        let is_karst = |biome: Biome| {
            let name = format!("{biome:?}");
            ["Burren", "Shilin", "Doline", "Cenote", "TowerKarst"]
                .iter()
                .any(|kind| name.contains(kind))
        };
        let mut seen = 0;
        for region in snapshots() {
            for (gx, gz, p) in region.iter() {
                if p.biome.is_some_and(is_karst) {
                    assert!(has_karst_surface(p), "({gx}, {gz})");
                    assert!(p.rainfall > 250.0, "({gx}, {gz})");
                    seen += 1;
                }
            }
        }
        assert!(seen > 100, "{seen}");
    }

    #[test]
    fn same_region_same_biomes() {
        let generator = RegionGenerator::new(1337);
        let cell = generator.sample_cell(-150, 220);
        let (a, b) = (
            generator.snapshot(cell, Task::ChooseBiomes),
            generator.snapshot(cell, Task::ChooseBiomes),
        );
        for ((x, z, p), (_, _, q)) in a.iter().zip(b.iter()) {
            assert_eq!(p.biome, q.biome, "({x}, {z})");
        }
    }
}
