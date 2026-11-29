//! Colours for drawing worldgen data as images. Shared by the map binaries.

use crate::biome::Biome;

/// A colour per biome, grouped by family so the map reads at a glance.
pub fn biome_colour(biome: Biome) -> [u8; 3] {
    use Biome::*;
    match biome {
        // Water
        DeepOcean | DeepOceanTrench => [20, 40, 110],
        DeepOceanAtolls => [30, 70, 140],
        Ocean => [50, 100, 180],
        OceanAtolls => [60, 140, 200],
        OceanRidge => [70, 120, 190],
        OceanReef => [90, 210, 200],
        OceanicVolcanicArc => [150, 90, 140],
        Lake
        | River
        | MountainLake
        | VolcanicMountainLake
        | OldMountainLake
        | OceanicMountainLake
        | VolcanicOceanicMountainLake
        | PlateauLake
        | RiftLake
        | MeltwaterLake
        | SubglacialLake
        | TowerKarstLake
        | TowerKarstBay => [70, 150, 220],
        // Ice and post-glacial
        IceSheet | IceSheetTuyas | IceSheetOceanic | IceSheetShore | IceSheetEdge
        | IceSheetTuyasEdge => [240, 245, 250],
        IceSheetMountains
        | IceSheetOceanicMountains
        | IceSheetVolcanicMountains
        | IceSheetVolcanicOceanicMountains
        | IceSheetShieldVolcano
        | IceSheetOceanicMountainsEdge
        | IceSheetMountainsEdge => [205, 215, 230],
        GlaciatedMountains
        | GlaciatedOceanicMountains
        | GlaciatedVolcanicMountains
        | GlaciatedVolcanicOceanicMountains
        | GlaciatedShieldVolcano => [170, 180, 200],
        GlaciallyCarvedMountains
        | GlaciallyCarvedOceanicMountains
        | GlaciallyCarvedVolcanicMountains
        | GlaciallyCarvedVolcanicOceanicMountains => [140, 145, 160],
        Drumlins | Tuyas | KnobAndKettle => [150, 175, 140],
        PatternedGround | InvertedPatternedGround | StoneCircles => [175, 180, 165],
        // Mountains
        Mountains | CollisionalMountains | OldMountains => [110, 95, 80],
        OceanicMountains => [125, 120, 95],
        VolcanicMountains | VolcanicOceanicMountains | VolcanicMountainIslands | VolcanicIsland => {
            [140, 60, 45]
        }
        ActiveShieldVolcano => [230, 50, 20],
        DormantShieldVolcano => [200, 90, 40],
        ExtinctShieldVolcano | AncientShieldVolcano => [150, 100, 70],
        SunkenShieldVolcano | ShieldVolcanoShore | OldShieldVolcanoShore => [120, 110, 170],
        // Dry
        DuneSea | GrassyDunes | CoastalDunes => [235, 210, 140],
        SaltFlats | MudFlats => [230, 225, 205],
        Mesas | Buttes | Hoodoos | Badlands => [200, 120, 70],
        WhorledCanyons | StairStepCanyons | RockyPlateau => [180, 140, 90],
        // Temperate land
        Plains => [130, 185, 90],
        Lowlands | SaltMarsh | TidalFlats | RiverValley => [90, 160, 110],
        Hills | RollingHills => [105, 160, 70],
        Highlands => [150, 160, 90],
        Plateau | PlateauWide => [170, 160, 110],
        Canyons | LowCanyons => [165, 130, 95],
        RiftValley => [110, 140, 60],
        GuanoIsland => [220, 220, 180],
        // Shores: sandy ones pale yellow, rocky ones grey, cliffs darker.
        Shore => [240, 225, 160],
        Embayments => [215, 200, 150],
        SeaStacks | TerraceUpper | TerraceLower => [150, 145, 135],
        SetbackCliffs => [175, 165, 140],
        RockyShores => [130, 130, 125],
        // Karst (not placed yet)
        _ => [255, 0, 255],
    }
}
