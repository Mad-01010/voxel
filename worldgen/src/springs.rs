//! Springs: one block of water or lava in a rock face, that runs out over whatever is below
//! (TFC's `SpringFeature`): underground, on cliffs, and out of glaciers.
//!
//! A spring goes in air or rock, with rock above and below, and of the six blocks round it
//! exactly four rock and one air. That leaves one that's neither. Minecraft's own springs, whose
//! defaults (`rock_count` 4, `hole_count` 1) the configs keep, look at five blocks and not the
//! one above; TFC looks at all six, so its springs only come out beside soil, gravel, ore or
//! water. Kept as it is. The block above is hardened, so it won't fall in.
//!
//! [`UNDERGROUND`] is the ones every biome has (in TFC's `underground_decoration`, after the cave
//! spikes). Glaciers have more ([`GLACIAL_SPRING`] and [`GLACIAL_OCEANIC_SPRING`]), and volcanoes
//! their lava ([`LAVA_SURFACE_SPRING`]).
//!
//! What's here is only the spring's own block. Running is the engine's to do.
//!
//! Departures from TFC: packed ice and blue ice are both plain ice here, so glaciers' springs and
//! ice sheets' come out of either; and past the chunk's edge only the terrain's shape is known:
//! solid ground there counts as the spring's rock.
//!
//! Must not depend on the engine.

use crate::{
    biome::Biome,
    direction::{Direction, Directions},
    features::{Condition, Ground, Placement, Placements, Step},
    fill::TerrainBlock,
    fluid::Fluid,
    placement::{Context, FeatureClimate, Modifier, feature_rng, place},
    rock::RockForm,
};

const WATER: TerrainBlock = TerrainBlock::Water(Fluid::Fresh);

/// What a spring comes out of (the configs' `valid_blocks`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// Raw rock, of all 21 kinds.
    Rock,
    /// Ice.
    Ice,
}

impl Source {
    /// Whether a block is one it comes out of.
    ///
    /// * `block`: The block.
    fn takes(self, block: TerrainBlock) -> bool {
        match self {
            Source::Rock => matches!(
                block,
                TerrainBlock::Rock(_, RockForm::Raw) | TerrainBlock::Stone
            ),
            Source::Ice => block == TerrainBlock::Ice,
        }
    }
}

/// A kind of spring: one of TFC's placed features.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    /// TFC's name for it.
    pub name: &'static str,
    /// What comes out.
    pub fluid: TerrainBlock,
    /// What it comes out of.
    pub source: Source,
    /// Where it's tried.
    pub modifiers: &'static [Modifier],
    /// The step it's in.
    pub step: Step,
}

/// The climate of the springs on land: not frozen, and wet enough.
const fn wet(groundwater: f32) -> Modifier {
    Modifier::Climate(FeatureClimate {
        temperature: (-16.0, f32::INFINITY),
        groundwater: (groundwater, f32::INFINITY),
        ..FeatureClimate::ANY
    })
}

/// An underground spring of a fluid.
const fn underground(
    name: &'static str,
    fluid: TerrainBlock,
    modifiers: &'static [Modifier],
) -> Spring {
    Spring {
        name,
        fluid,
        source: Source::Rock,
        modifiers,
        step: Step::UndergroundDecoration,
    }
}

/// A spring in a glacier.
const fn glacial(name: &'static str, modifiers: &'static [Modifier], step: Step) -> Spring {
    Spring {
        name,
        fluid: WATER,
        source: Source::Ice,
        modifiers,
        step,
    }
}

const GLACIAL: &[Modifier] = &[
    Modifier::Count(200),
    Modifier::InSquare,
    Modifier::HeightRange(110, 122),
];

/// The springs in TFC's `underground_decoration`, in order, which every biome has.
pub const UNDERGROUND: [Spring; 6] = [
    underground(
        "water_spring",
        WATER,
        &[
            Modifier::Count(110),
            Modifier::InSquare,
            Modifier::HeightRange(-64, 63),
        ],
    ),
    underground(
        "lava_spring",
        TerrainBlock::Lava,
        &[
            Modifier::Count(50),
            Modifier::InSquare,
            Modifier::HeightRange(-64, 63),
        ],
    ),
    underground(
        "water_surface_spring",
        WATER,
        &[
            Modifier::Count(60),
            Modifier::InSquare,
            Modifier::LowHeightRange(64, 180),
            wet(65.0),
        ],
    ),
    underground(
        "extra_water_surface_spring",
        WATER,
        &[
            Modifier::Count(30),
            Modifier::InSquare,
            Modifier::HeightRange(64, 180),
            wet(390.0),
        ],
    ),
    glacial("glacial_spring", GLACIAL, Step::UndergroundDecoration),
    glacial(
        "ice_sheet_spring",
        &[
            Modifier::Count(50),
            Modifier::InSquare,
            Modifier::HeightRange(64, 96),
        ],
        Step::UndergroundDecoration,
    ),
];

/// The same `glacial_spring` again, in glaciated mountains' own list.
pub const GLACIAL_SPRING: Spring = glacial("more_glacial_spring", GLACIAL, Step::LargeFeatures);

/// A glacier by the sea's springs, lower down (`glacial_oceanic_spring`).
pub const GLACIAL_OCEANIC_SPRING: Spring = glacial(
    "glacial_oceanic_spring",
    &[
        Modifier::Count(200),
        Modifier::InSquare,
        Modifier::HeightRange(80, 92),
    ],
    Step::LargeFeatures,
);

/// The lava springs of volcanic biomes (`lava_surface_spring`).
pub const LAVA_SURFACE_SPRING: Spring = Spring {
    step: Step::LargeFeatures,
    ..underground(
        "lava_surface_spring",
        TerrainBlock::Lava,
        &[
            Modifier::Count(70),
            Modifier::InSquare,
            Modifier::HeightRange(64, 220),
        ],
    )
};

/// Whether a biome has [`GLACIAL_SPRING`] in its own list.
///
/// * `biome`: The biome.
pub fn has_glacial_springs(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        GlaciatedMountains
            | GlaciatedShieldVolcano
            | GlaciatedVolcanicMountains
            | IceSheetMountainsEdge
    )
}

/// Whether a biome has [`GLACIAL_OCEANIC_SPRING`].
///
/// * `biome`: The biome.
pub fn has_glacial_oceanic_springs(biome: Biome) -> bool {
    use Biome::*;
    matches!(
        biome,
        GlaciatedOceanicMountains
            | GlaciatedVolcanicOceanicMountains
            | IceSheetOceanicMountainsEdge
    )
}

/// A block beside a spring, as the spring sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beside {
    /// What the spring comes out of.
    Rock,
    /// Air.
    Air,
    /// Anything else: soil, gravel, ore, water.
    Other,
}

impl Beside {
    /// What a block is to a spring.
    ///
    /// * `block`: The block.
    /// * `source`: What the spring comes out of.
    pub fn of(block: TerrainBlock, source: Source) -> Beside {
        match block {
            TerrainBlock::Air => Beside::Air,
            block if source.takes(block) => Beside::Rock,
            _ => Beside::Other,
        }
    }
}

/// Whether a spring wells out here (see the module docs).
///
/// * `there`: What's in its place.
/// * `beside`: What's next to it, in each direction.
pub fn spring_fits(there: Beside, beside: impl Fn(Direction) -> Beside) -> bool {
    let count = |kind| {
        Direction::ALL
            .into_iter()
            .filter(|&d| beside(d) == kind)
            .count()
    };
    there != Beside::Other
        && beside(Direction::Up) == Beside::Rock
        && beside(Direction::Down) == Beside::Rock
        && count(Beside::Rock) == 4
        && count(Beside::Air) == 1
}

/// A chunk's springs of a kind, as [`Condition::Spring`] placements, checked when the chunk is
/// finished.
///
/// * `out`: Where the placements go.
/// * `spring`: The kind.
/// * `ctx`: The chunk and what's around it.
/// * `seed`: The world seed.
pub fn place_springs<G: Ground>(
    out: &mut Placements,
    spring: &Spring,
    ctx: &Context<G>,
    seed: u64,
) {
    let (chunk_x, chunk_z) = ctx.chunk;
    let rng = &mut feature_rng(seed, spring.name, chunk_x, chunk_z);
    let ground = ctx.ground;
    let source = spring.source;
    place(spring.modifiers, ctx, rng, &mut |pos, _| {
        // Most tries are in the open, or deep in rock: no need to carry those to the end.
        let look = |side: Direction| {
            let [x, y, z] = side.step(pos);
            ground.block(x, y, z).map(|block| Beside::of(block, source))
        };
        if look(Direction::Up) != Some(Beside::Rock) || look(Direction::Down) != Some(Beside::Rock)
        {
            return;
        }
        if Direction::ALL
            .into_iter()
            .all(|side| look(side) == Some(Beside::Rock))
        {
            return;
        }
        let outside = |solid: bool| -> Directions {
            Direction::HORIZONTAL
                .into_iter()
                .filter(|side| {
                    let [x, y, z] = side.step(pos);
                    ground.block(x, y, z).is_none()
                        && ground.solid(x, y, z) == solid
                        && !ground.water(x, y, z)
                })
                .collect()
        };
        out.push(
            spring.step,
            Placement {
                pos,
                block: spring.fluid,
                condition: Condition::Spring {
                    source,
                    outside_rock: outside(true),
                    outside_air: outside(false),
                },
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        features::apply,
        fill::{ChunkGenerator, MIN_Y, TerrainChunk},
        rock::Rock,
    };

    #[test]
    fn a_spring_needs_four_rocks_one_air_and_something_else() {
        use Beside::{Air, Other, Rock};
        let fits = |sides: [Beside; 6]| spring_fits(Rock, |d| sides[d as usize]);
        // Down, up, north, south, west, east.
        assert!(fits([Rock, Rock, Rock, Rock, Air, Other]));
        assert!(!fits([Rock, Rock, Rock, Rock, Air, Rock]), "TFC's miscount");
        assert!(!fits([Rock, Rock, Rock, Rock, Air, Air]));
        assert!(!fits([Rock, Other, Rock, Rock, Air, Rock]), "no roof");
        assert!(!fits([Other, Rock, Rock, Rock, Air, Rock]), "no floor");
        assert!(!spring_fits(Other, |d| {
            [Rock, Rock, Rock, Rock, Air, Other][d as usize]
        }));
    }

    #[test]
    fn rock_springs_come_out_of_raw_rock_and_glaciers_out_of_ice() {
        let raw = TerrainBlock::Rock(Rock::Chalk, RockForm::Raw);
        assert_eq!(Beside::of(raw, Source::Rock), Beside::Rock);
        assert_eq!(Beside::of(raw, Source::Ice), Beside::Other);
        assert_eq!(Beside::of(TerrainBlock::Ice, Source::Ice), Beside::Rock);
        assert_eq!(Beside::of(TerrainBlock::Ice, Source::Rock), Beside::Other);
        assert_eq!(Beside::of(TerrainBlock::Air, Source::Ice), Beside::Air);
        assert_eq!(Beside::of(WATER, Source::Rock), Beside::Other);
    }

    #[test]
    fn a_spring_replaces_its_rock_and_hardens_the_roof() {
        let raw = TerrainBlock::Rock(Rock::Basalt, RockForm::Raw);
        let mut chunk = TerrainChunk::new();
        for i in 0..16 * 16 * 20 {
            chunk.set(i % 16, i / 256, i / 16 % 16, raw);
        }
        chunk.set(7, 10, 8, TerrainBlock::Air);
        chunk.set(9, 10, 8, TerrainBlock::DIRT);
        let mut out = Placements::new(0, 0);
        let placement = |x| Placement {
            pos: [x, 10 + MIN_Y, 8],
            block: WATER,
            condition: Condition::Spring {
                source: Source::Rock,
                outside_rock: Directions::NONE,
                outside_air: Directions::NONE,
            },
        };
        out.push(Step::UndergroundDecoration, placement(8));
        out.push(Step::UndergroundDecoration, placement(3));
        assert_eq!(apply(&mut chunk, 0, 0, &[&out]), 1);
        assert_eq!(chunk.get(8, 10, 8), WATER);
        assert_eq!(
            chunk.get(8, 11, 8),
            TerrainBlock::Rock(Rock::Basalt, RockForm::Hardened)
        );
        assert_eq!(chunk.get(3, 10, 8), raw, "deep in the rock");
    }

    #[test]
    fn there_are_springs_underground() {
        let generator = ChunkGenerator::new(42);
        let mut springs = 0;
        for chunk_x in 0..24 {
            let proto = generator.generate_proto(chunk_x, 3);
            let placements = generator.features(&proto, chunk_x, 3);
            let mut chunk = proto.clone();
            let mut only = Placements::new(chunk_x, 3);
            for &p in placements.step(Step::UndergroundDecoration) {
                only.push(Step::UndergroundDecoration, p);
            }
            springs += apply(&mut chunk, chunk_x, 3, &[&only]);
        }
        assert!((3..100).contains(&springs), "{springs} in 24 chunks");
    }
}
