//! The neighbourhood rules that fix up biome borders: TFC's `RegionEdgeBiomeLayer`,
//! `ShoreAndRiverLayer`, `MoreShoresLayer` and `IceSheetEdgeLayer`. Each is a rule for
//! an [`AdjacentLayer`](super::AdjacentLayer): it sees a cell and its four neighbours
//! and returns the cell's new biome. None of them use randomness.

use super::Neighbours;
use crate::{biome::Biome, rng::Rng};
use Biome::*;

/// Smooths awkward borders between region biomes, at the 128-block grid scale.
///
/// Mostly it stops big height jumps: mountains or plateaus next to lowlands get a
/// step of hills between them, and low land between ocean and mountains becomes
/// oceanic mountains. Also keeps flats away from the sea and trenches away from land.
pub fn region_edge(_: &mut Rng, n: Neighbours) -> Biome {
    let c = n.center;

    if c.is_low() {
        if n.any(Biome::is_ocean_proper) && n.any(Biome::is_mountains) {
            return OceanicMountains;
        } else if n.any(Biome::is_ocean_proper) && n.any(|b| b == Lowlands) {
            return SaltMarsh;
        }
    }

    // No mud or salt flats near oceans.
    if c.is_flats() && n.any(Biome::is_ocean_proper) && n.any(Biome::is_flats) {
        return Canyons;
    }

    match c {
        Plateau | Badlands => {
            if n.any(|b| b == LowCanyons || b == Lowlands) {
                return Hills;
            } else if n.any(|b| b == Plains || b == Hills) {
                return RollingHills;
            }
        }
        _ if c.is_mountains() => {
            if n.any(Biome::is_low) {
                return RollingHills;
            }
        }
        // The inverses of the conditions above.
        Lowlands | LowCanyons | Plains | Hills => {
            if n.any(|b| b == Plateau || b == Badlands) {
                return Hills;
            } else if n.any(Biome::is_mountains) {
                return RollingHills;
            }
        }
        DeepOceanTrench => {
            if n.any(|b| !b.is_ocean_proper()) {
                return Ocean;
            }
        }
        _ => {}
    }
    c
}

/// Puts a shore between land and sea, and narrows river valleys where they cut through
/// mountains or reach the coast. Runs at the 64-block scale.
pub fn shore_and_river(_: &mut Rng, n: Neighbours) -> Biome {
    let c = n.center;
    if c.has_shore() {
        if n.any(Biome::is_ocean_proper) {
            return c.shore();
        }
    } else if c == RiverValley {
        // Unreachable, as in TFC: river valleys have shores, so the branch above
        // always takes them. Kept so the port matches.
        if n.any(Biome::is_mountains) {
            return PlateauWide;
        } else if n.any(Biome::is_ocean_proper) {
            return SaltMarsh;
        }
    }
    c
}

/// Widens some shores along the coast by one more cell. Runs at the 64-block scale,
/// straight after [`shore_and_river`].
pub fn more_shores(_: &mut Rng, n: Neighbours) -> Biome {
    if n.any(Biome::is_ocean_proper) {
        // In TFC's order: the first shore type found next door wins.
        let spreads = [
            (TerraceLower, TerraceUpper),
            (SeaStacks, SeaStacks),
            (TidalFlats, Shore),
            (CoastalDunes, CoastalDunes),
            (SetbackCliffs, SetbackCliffs),
            (RockyShores, RockyShores),
            (Embayments, Embayments),
        ];
        for (neighbour, becomes) in spreads {
            if n.any(|b| b == neighbour) {
                return becomes;
            }
        }
    }
    n.center
}

/// Gives ice sheets proper edges: glacial landforms at their borders, meltwater and
/// subglacial lakes, and carved mountains where glaciers meet lower land. Runs at the
/// 64-block scale.
pub fn ice_sheet_edge(_: &mut Rng, n: Neighbours) -> Biome {
    let c = n.center;
    let ice_mountains = |b: Biome| {
        matches!(
            b,
            IceSheetMountains | IceSheetMountainsEdge | IceSheetOceanicMountains | IceSheetOceanic
        )
    };

    if matches!(
        c,
        KnobAndKettle | PatternedGround | InvertedPatternedGround | StoneCircles
    ) {
        if n.any(|b| b == IceSheetTuyas) {
            return IceSheetTuyasEdge;
        } else if n.any(Biome::is_flat_ice_sheet) {
            return IceSheetEdge;
        }
    }

    // Ice sheet mountain edges.
    if matches!(
        c,
        IceSheetOceanicMountains | IceSheetVolcanicOceanicMountains
    ) && n.any(|b| !b.is_ice_sheet())
    {
        return IceSheetOceanicMountainsEdge;
    }
    if matches!(c, IceSheetMountains | IceSheetVolcanicMountains) && n.any(|b| !b.is_ice_sheet()) {
        return IceSheetMountainsEdge;
    }
    if c == IceSheetEdge && n.any(ice_mountains) {
        return KnobAndKettle;
    }

    // Lakes near the edges of ice sheets.
    if c == Lake && n.any(Biome::is_flat_ice_sheet) && !n.any(ice_mountains) {
        return SubglacialLake;
    }
    if c.is_flat_ice_sheet() && n.any(|b| b == MeltwaterLake) && n.any(|b| !b.is_ice_sheet()) {
        return SubglacialLake;
    }
    if c.is_flat_ice_sheet()
        && n.any(|b| {
            matches!(
                b,
                Ocean | OceanReef | DeepOcean | DeepOceanTrench | IceSheetShore
            )
        })
    {
        return IceSheetOceanic;
    }

    // Glaciated mountains get glacially carved edges, so cirque glaciers don't turn to
    // stone at borders with lower biomes.
    if !c.is_ice_sheet_or_glaciated() {
        if n.any(|b| b == GlaciatedMountains) {
            return GlaciallyCarvedMountains;
        } else if n.any(|b| b == GlaciatedOceanicMountains) {
            return GlaciallyCarvedOceanicMountains;
        }
    }

    // Avoid icy cliffs where tall biomes meet the edge of oceanic ice sheet mountains.
    let near_oceanic_edge = n.any(|b| b == IceSheetOceanicMountainsEdge);
    if near_oceanic_edge {
        match c {
            Plateau | Badlands | BurrenBadlands | BurrenBadlandsTall | GlaciatedShieldVolcano => {
                return GlaciatedOceanicMountains;
            }
            IceSheet | IceSheetTuyas | IceSheetShieldVolcano => return IceSheetOceanic,
            IceSheetMountains => return IceSheetOceanicMountains,
            _ => {}
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cell surrounded by `neighbour` on one side and `rest` on the other three.
    fn beside(center: Biome, neighbour: Biome, rest: Biome) -> Neighbours {
        Neighbours {
            north: neighbour,
            east: rest,
            south: rest,
            west: rest,
            center,
        }
    }

    fn rng() -> Rng {
        Rng::new(0)
    }

    #[test]
    fn mountains_next_to_lowland_step_down_through_rolling_hills() {
        assert_eq!(
            region_edge(&mut rng(), beside(Mountains, Plains, Mountains)),
            RollingHills
        );
        assert_eq!(
            region_edge(&mut rng(), beside(Plains, Mountains, Plains)),
            RollingHills
        );
    }

    #[test]
    fn plateaus_next_to_lowlands_step_down_through_hills() {
        assert_eq!(
            region_edge(&mut rng(), beside(Plateau, Lowlands, Plateau)),
            Hills
        );
        assert_eq!(
            region_edge(&mut rng(), beside(Lowlands, Badlands, Lowlands)),
            Hills
        );
    }

    #[test]
    fn low_land_between_sea_and_mountains_becomes_oceanic_mountains() {
        let n = Neighbours {
            north: Ocean,
            east: Mountains,
            south: Plains,
            west: Plains,
            center: Plains,
        };
        assert_eq!(region_edge(&mut rng(), n), OceanicMountains);
    }

    #[test]
    fn trenches_never_touch_land() {
        assert_eq!(
            region_edge(&mut rng(), beside(DeepOceanTrench, Plains, DeepOcean)),
            Ocean
        );
        assert_eq!(
            region_edge(&mut rng(), beside(DeepOceanTrench, DeepOcean, DeepOcean)),
            DeepOceanTrench
        );
    }

    #[test]
    fn a_cell_with_nothing_unusual_around_it_is_unchanged() {
        for rule in [region_edge, shore_and_river, more_shores, ice_sheet_edge] {
            assert_eq!(rule(&mut rng(), beside(Plains, Plains, Plains)), Plains);
        }
    }

    #[test]
    fn land_next_to_the_sea_gets_its_shore() {
        assert_eq!(
            shore_and_river(&mut rng(), beside(Plains, Ocean, Plains)),
            TidalFlats
        );
        assert_eq!(
            shore_and_river(&mut rng(), beside(Hills, Ocean, Hills)),
            CoastalDunes
        );
        assert_eq!(
            shore_and_river(&mut rng(), beside(Mountains, DeepOcean, Mountains)),
            OceanicMountains
        );
        assert_eq!(
            shore_and_river(&mut rng(), beside(Plains, Lake, Plains)),
            Plains,
            "lakes don't get sea shores"
        );
    }

    #[test]
    fn biomes_without_shores_meet_the_sea_directly() {
        assert_eq!(
            shore_and_river(&mut rng(), beside(LowCanyons, Ocean, LowCanyons)),
            LowCanyons
        );
        assert_eq!(
            shore_and_river(&mut rng(), beside(Ocean, Plains, Ocean)),
            Ocean
        );
    }

    #[test]
    fn river_valleys_get_a_shore_like_any_other_land() {
        // TFC's river valley branch never runs: river valleys have shores, so the
        // `has_shore` branch always catches them first. Kept as TFC has it.
        assert_eq!(
            shore_and_river(&mut rng(), beside(RiverValley, Ocean, Plains)),
            TidalFlats
        );
        assert_eq!(
            shore_and_river(&mut rng(), beside(RiverValley, Mountains, Plains)),
            RiverValley
        );
    }

    #[test]
    fn shores_spread_one_more_cell_along_the_coast() {
        // The cell has the sea on one side and a shore on another.
        let n = Neighbours {
            north: Ocean,
            east: TidalFlats,
            south: Plains,
            west: Plains,
            center: Plains,
        };
        assert_eq!(more_shores(&mut rng(), n), Shore);
        let n = Neighbours {
            north: Ocean,
            east: TerraceLower,
            south: Plains,
            west: Plains,
            center: Plains,
        };
        assert_eq!(more_shores(&mut rng(), n), TerraceUpper);
        // Inland, nothing spreads.
        assert_eq!(
            more_shores(&mut rng(), beside(Plains, TidalFlats, Plains)),
            Plains
        );
    }

    #[test]
    fn ice_sheets_get_edges_where_they_meet_open_ground() {
        assert_eq!(
            ice_sheet_edge(&mut rng(), beside(KnobAndKettle, IceSheet, KnobAndKettle)),
            IceSheetEdge
        );
        assert_eq!(
            ice_sheet_edge(
                &mut rng(),
                beside(KnobAndKettle, IceSheetTuyas, KnobAndKettle)
            ),
            IceSheetTuyasEdge
        );
        assert_eq!(
            ice_sheet_edge(
                &mut rng(),
                beside(IceSheetMountains, Plains, IceSheetMountains)
            ),
            IceSheetMountainsEdge
        );
        assert_eq!(
            ice_sheet_edge(&mut rng(), beside(IceSheet, Ocean, IceSheet)),
            IceSheetOceanic
        );
    }

    #[test]
    fn glaciated_mountains_carve_the_land_around_them() {
        assert_eq!(
            ice_sheet_edge(&mut rng(), beside(Hills, GlaciatedMountains, Hills)),
            GlaciallyCarvedMountains
        );
    }
}
