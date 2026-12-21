//! Every biome TFC knows about. The region sim picks one per grid point; later, block-level
//! terrain will give each one its own height function and surface.
//!
//! Many of these aren't placed by the region sim yet: shores, lakes and rivers come from later
//! steps, and the karst biomes need rock data. They're all here so the list matches TFC.
//!
//! Names and order from TFC's `TFCLayers` / `TFCBiomes`.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Biome {
    // Ocean
    Ocean,
    OceanAtolls,
    OceanReef,
    DeepOcean,
    DeepOceanAtolls,
    DeepOceanTrench,
    OceanicVolcanicArc,
    OceanRidge,
    // Plate boundaries
    RiftValley,
    RiftLake,
    CollisionalMountains,
    // Common land
    Plains,
    Hills,
    Lowlands,
    SaltMarsh,
    LowCanyons,
    RiverValley,
    RollingHills,
    Highlands,
    Badlands,
    Plateau,
    PlateauWide,
    OldMountains,
    Mountains,
    VolcanicMountains,
    OceanicMountains,
    VolcanicOceanicMountains,
    Canyons,
    // Islands
    GuanoIsland,
    VolcanicIsland,
    VolcanicMountainIslands,
    // Shores (placed later, at block scale)
    Shore,
    TidalFlats,
    SeaStacks,
    TerraceUpper,
    TerraceLower,
    SetbackCliffs,
    CoastalDunes,
    RockyShores,
    Embayments,
    // Fresh water (placed with rivers and lakes)
    Lake,
    River,
    MountainLake,
    VolcanicMountainLake,
    OldMountainLake,
    OceanicMountainLake,
    VolcanicOceanicMountainLake,
    PlateauLake,
    // Dry
    MudFlats,
    SaltFlats,
    DuneSea,
    GrassyDunes,
    WhorledCanyons,
    StairStepCanyons,
    Mesas,
    Buttes,
    Hoodoos,
    RockyPlateau,
    // Karst (needs rock data; not placed yet)
    TowerKarstPlains,
    TowerKarstCanyons,
    TowerKarstHills,
    TowerKarstHighlands,
    TowerKarstLake,
    TowerKarstBay,
    BurrenPlateau,
    BurrenBadlands,
    BurrenBadlandsTall,
    BurrenRocheMoutonee,
    BurrenPlains,
    ShilinPlains,
    ShilinCanyons,
    ShilinHills,
    ShilinHighlands,
    ShilinPlateau,
    DolinePlains,
    DolineHills,
    DolineRollingHills,
    DolineHighlands,
    DolinePlateau,
    DolineCanyons,
    CenotePlains,
    CenoteHills,
    CenoteRollingHills,
    CenoteCanyons,
    CenoteHighlands,
    CenotePlateau,
    ExtremeDolinePlateau,
    ExtremeDolineMountains,
    // Hotspots
    ActiveShieldVolcano,
    DormantShieldVolcano,
    ExtinctShieldVolcano,
    AncientShieldVolcano,
    SunkenShieldVolcano,
    ShieldVolcanoShore,
    OldShieldVolcanoShore,
    // Ice
    IceSheet,
    IceSheetMountains,
    IceSheetOceanicMountains,
    IceSheetVolcanicMountains,
    IceSheetVolcanicOceanicMountains,
    IceSheetShieldVolcano,
    IceSheetTuyas,
    SubglacialLake,
    IceSheetEdge,
    IceSheetTuyasEdge,
    IceSheetOceanic,
    IceSheetOceanicMountainsEdge,
    IceSheetMountainsEdge,
    GlaciatedMountains,
    GlaciatedOceanicMountains,
    GlaciatedVolcanicMountains,
    GlaciatedVolcanicOceanicMountains,
    MeltwaterLake,
    GlaciatedShieldVolcano,
    IceSheetShore,
    GlaciallyCarvedMountains,
    GlaciallyCarvedOceanicMountains,
    GlaciallyCarvedVolcanicMountains,
    GlaciallyCarvedVolcanicOceanicMountains,
    // Post-glacial
    Drumlins,
    Tuyas,
    KnobAndKettle,
    PatternedGround,
    InvertedPatternedGround,
    StoneCircles,
}

impl Biome {
    /// The flat parts of an ice sheet (TFC's `isFlatIceSheet`).
    pub fn is_flat_ice_sheet(self) -> bool {
        matches!(
            self,
            Biome::IceSheet | Biome::IceSheetTuyas | Biome::SubglacialLake
        )
    }

    /// Any kind of open water, salt or deep (not lakes or rivers).
    pub fn is_ocean(self) -> bool {
        use Biome::*;
        matches!(
            self,
            Ocean
                | OceanAtolls
                | OceanReef
                | DeepOcean
                | DeepOceanAtolls
                | DeepOceanTrench
                | OceanicVolcanicArc
                | OceanRidge
                | SunkenShieldVolcano
        )
    }

    /// TFC's `isOcean`: the eight ocean biomes (not sunken volcanoes).
    pub fn is_ocean_proper(self) -> bool {
        use Biome::*;
        matches!(
            self,
            Ocean
                | DeepOcean
                | DeepOceanTrench
                | OceanReef
                | OceanRidge
                | OceanicVolcanicArc
                | OceanAtolls
                | DeepOceanAtolls
        )
    }

    /// Low, flat land near sea level (TFC's `isLow`).
    pub fn is_low(self) -> bool {
        use Biome::*;
        matches!(
            self,
            Plains
                | Hills
                | LowCanyons
                | Lowlands
                | SaltMarsh
                | MudFlats
                | SaltFlats
                | DuneSea
                | RiftValley
        )
    }

    /// Any of the big mountain biomes (TFC's `isMountains`).
    pub fn is_mountains(self) -> bool {
        use Biome::*;
        matches!(
            self,
            Mountains
                | OceanicMountains
                | OldMountains
                | VolcanicMountains
                | VolcanicOceanicMountains
                | CollisionalMountains
        )
    }

    /// Mud or salt flats (TFC's `isFlats`).
    pub fn is_flats(self) -> bool {
        matches!(self, Biome::MudFlats | Biome::SaltFlats)
    }

    /// Any part of an ice sheet proper, flat or mountainous (the opposite of TFC's
    /// `IceSheetEdgeLayer.isNotIceSheet`).
    pub fn is_ice_sheet(self) -> bool {
        use Biome::*;
        matches!(
            self,
            IceSheet
                | IceSheetTuyas
                | SubglacialLake
                | IceSheetMountains
                | IceSheetOceanicMountains
                | IceSheetShieldVolcano
                | IceSheetVolcanicMountains
                | IceSheetVolcanicOceanicMountains
        )
    }

    /// An ice sheet, or mountains under glaciers (the opposite of TFC's
    /// `IceSheetEdgeLayer.isNotIceSheetOrGlaciated`).
    pub fn is_ice_sheet_or_glaciated(self) -> bool {
        use Biome::*;
        self.is_ice_sheet()
            || matches!(
                self,
                GlaciatedMountains
                    | GlaciatedOceanicMountains
                    | GlaciatedShieldVolcano
                    | GlaciatedVolcanicMountains
                    | GlaciatedVolcanicOceanicMountains
            )
    }

    /// Whether this biome's water is the sea's (TFC's `BiomeBuilder.salty()`): the
    /// oceans, shores, and the land biomes that are open to the sea (salt marshes,
    /// oceanic mountains and their lakes, islands, salt flats). See
    /// [`crate::fill::water_at`] for how a column's water is picked from it.
    pub fn is_salty(self) -> bool {
        use Biome::*;
        matches!(
            self,
            Ocean
                | OceanReef
                | DeepOcean
                | DeepOceanTrench
                | OceanicVolcanicArc
                | OceanAtolls
                | DeepOceanAtolls
                | OceanRidge
                | SaltMarsh
                | OceanicMountains
                | VolcanicOceanicMountains
                | VolcanicMountainIslands
                | GuanoIsland
                | VolcanicIsland
                | Shore
                | TidalFlats
                | SeaStacks
                | TerraceUpper
                | TerraceLower
                | SetbackCliffs
                | CoastalDunes
                | RockyShores
                | Embayments
                | OceanicMountainLake
                | VolcanicOceanicMountainLake
                | SaltFlats
                | TowerKarstBay
                | SunkenShieldVolcano
                | ShieldVolcanoShore
                | OldShieldVolcanoShore
                | IceSheetOceanicMountainsEdge
                | IceSheetOceanic
                | IceSheetShore
                | GlaciatedOceanicMountains
                | GlaciatedVolcanicOceanicMountains
                | GlaciallyCarvedOceanicMountains
                | GlaciallyCarvedVolcanicOceanicMountains
        )
    }

    /// Whether rivers run through this biome (TFC's `BiomeExtension.hasRivers`: every
    /// biome but those built with `noRivers()`, which are the oceans, the shores and the
    /// lakes).
    pub fn has_rivers(self) -> bool {
        use Biome::*;
        !matches!(
            self,
            Ocean
                | OceanReef
                | DeepOcean
                | DeepOceanTrench
                | OceanicVolcanicArc
                | OceanAtolls
                | DeepOceanAtolls
                | OceanRidge
                | RiftLake
                | Shore
                | TidalFlats
                | SeaStacks
                | TerraceUpper
                | TerraceLower
                | SetbackCliffs
                | CoastalDunes
                | RockyShores
                | Embayments
                | Lake
                | MountainLake
                | OldMountainLake
                | OceanicMountainLake
                | VolcanicMountainLake
                | VolcanicOceanicMountainLake
                | PlateauLake
                | SubglacialLake
                | MeltwaterLake
        )
    }

    /// Whether this biome gets a shore where it meets the sea (TFC's `hasShore`). Some
    /// already meet the sea in their own way: canyons, oceanic mountains, islands.
    pub fn has_shore(self) -> bool {
        use Biome::*;
        !self.is_ocean_proper()
            && !matches!(
                self,
                LowCanyons
                    | Canyons
                    | OceanicMountains
                    | VolcanicOceanicMountains
                    | TowerKarstBay
                    | SunkenShieldVolcano
                    | GlaciallyCarvedOceanicMountains
                    | IceSheetOceanicMountainsEdge
                    | IceSheetShieldVolcano
                    | GlaciatedShieldVolcano
                    | GuanoIsland
                    | GlaciallyCarvedVolcanicOceanicMountains
                    | VolcanicMountainIslands
            )
    }

    /// The shore this biome gets where it meets the sea (TFC's `shoreFor`).
    pub fn shore(self) -> Biome {
        use Biome::*;
        match self {
            Lowlands | SaltMarsh => SaltMarsh,
            Mountains | CollisionalMountains => OceanicMountains,
            VolcanicMountains => VolcanicOceanicMountains,
            TowerKarstLake => TowerKarstBay,
            ActiveShieldVolcano => ShieldVolcanoShore,
            DormantShieldVolcano | ExtinctShieldVolcano | AncientShieldVolcano => {
                OldShieldVolcanoShore
            }
            b if b.is_flat_ice_sheet() => IceSheetShore,
            IceSheetEdge | IceSheetOceanic => IceSheetShore,
            IceSheetOceanicMountains | IceSheetVolcanicOceanicMountains => {
                IceSheetOceanicMountainsEdge
            }
            GlaciatedOceanicMountains | GlaciatedMountains | GlaciallyCarvedMountains => {
                GlaciallyCarvedOceanicMountains
            }
            GlaciatedVolcanicOceanicMountains
            | GlaciatedVolcanicMountains
            | GlaciallyCarvedVolcanicMountains => GlaciallyCarvedVolcanicOceanicMountains,
            OldMountains | ExtremeDolineMountains => TerraceLower,
            Plateau | ExtremeDolinePlateau | BurrenPlateau | ShilinPlateau => SeaStacks,
            PlateauWide | RockyPlateau | DolinePlateau => SetbackCliffs,
            Highlands | CenoteHighlands | DolineHighlands | ShilinHighlands
            | TowerKarstHighlands => RockyShores,
            RollingHills | DolineRollingHills | CenoteRollingHills => Embayments,
            Hills | CenoteHills | DolineHills | ShilinHills | TowerKarstHills | GrassyDunes
            | DuneSea => CoastalDunes,
            VolcanicIsland => Shore,
            _ => TidalFlats,
        }
    }
    /// Lakes of every kind.
    pub fn is_lake(self) -> bool {
        use Biome::*;
        matches!(
            self,
            Lake | MeltwaterLake
                | MountainLake
                | OceanicMountainLake
                | PlateauLake
                | OldMountainLake
                | SubglacialLake
                | RiftLake
                | TowerKarstLake
                | VolcanicOceanicMountainLake
                | VolcanicMountainLake
        )
    }

    /// Can a lake form in this biome? Not in the sea, not in another lake, and not in places
    /// too dry, too steep or too icy (TFC's `hasLake`).
    pub fn can_have_lake(self) -> bool {
        use Biome::*;
        !self.is_ocean_proper()
            && !self.is_lake()
            && !matches!(
                self,
                Badlands
                    | ActiveShieldVolcano
                    | DormantShieldVolcano
                    | ExtinctShieldVolcano
                    | AncientShieldVolcano
                    | IceSheetMountains
                    | IceSheetMountainsEdge
                    | IceSheetOceanicMountains
                    | IceSheetOceanicMountainsEdge
                    | IceSheetShieldVolcano
                    | IceSheetShore
                    | GlaciatedShieldVolcano
                    | GlaciatedMountains
                    | GlaciatedOceanicMountains
                    | GlaciallyCarvedMountains
                    | GlaciallyCarvedOceanicMountains
                    | SaltFlats
                    | MudFlats
            )
    }

    /// The lake biome that forms in this biome (TFC's `lakeFor`).
    pub fn lake(self) -> Biome {
        use Biome::*;
        match self {
            Mountains | CollisionalMountains => MountainLake,
            VolcanicMountains => VolcanicMountainLake,
            OldMountains | ExtremeDolineMountains => OldMountainLake,
            OceanicMountains => OceanicMountainLake,
            VolcanicOceanicMountains => VolcanicOceanicMountainLake,
            Plateau | PlateauWide | RockyPlateau | BurrenPlateau | ShilinPlateau
            | DolinePlateau | CenotePlateau | ExtremeDolinePlateau => PlateauLake,
            b if b.is_flat_ice_sheet() => SubglacialLake,
            IceSheetEdge => MeltwaterLake,
            TowerKarstCanyons | TowerKarstHighlands | TowerKarstHills | TowerKarstPlains => {
                TowerKarstLake
            }
            _ => Lake,
        }
    }
}
