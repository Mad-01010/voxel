//! What's open under a column's ground: the one place everything that hollows the terrain out
//! in 3D is added up (TFC's `ChunkNoiseFiller.calculateNoiseAtHeight`). Must not depend on
//! chunks or blocks: it only says which cells are open.
//!
//! The terrain is a height: solid up to it, open above. On top of that, four things say how open
//! each cell *under* the height is, 0 being solid rock:
//!
//! 1. **The biomes**: cenotes ([`crate::cenotes`]) and underground lakes
//!    ([`crate::underground_lakes`]), by each biome's weight ([`Opened`]).
//! 2. **The shores**, which replace that with their own: sea stacks, overhanging cliffs, the
//!    notches waves cut ([`crate::shore::ShoreCarving`]).
//! 3. **The volcanoes**, which close everything near their surface.
//! 4. **The rivers**: tunnels through mountains and undercut canyon walls
//!    ([`crate::river_carve::RiverCarving`]).
//!
//! [`Openness`] adds them up, and [`Hollow`] is the result for one column. The aquifers then say
//! what's in the open cells ([`crate::aquifer`]).

use crate::{
    biome_noise::clamped_map, cenotes::CenoteColumn, river_carve::RiverCarving,
    shore::ShoreCarving, underground_lakes::LakeColumn,
};

/// How open a cell must be to have no rock in it (TFC's `AIR_THRESHOLD`).
const OPEN: f64 = 0.4;

/// What one biome opens in one column: a cenote or an underground lake's cave.
pub enum Opened<'a> {
    Cenotes(CenoteColumn<'a>),
    Lake(LakeColumn),
}

impl Opened<'_> {
    /// How open the column is at a height: 0 for solid rock.
    ///
    /// * `y`: The height (TFC y).
    fn noise(&self, y: i32) -> f64 {
        match self {
            Opened::Cenotes(column) => column.noise(y),
            Opened::Lake(column) => column.noise(y),
        }
    }

    /// A y it's all solid under.
    fn lowest(&self) -> i32 {
        match self {
            Opened::Cenotes(column) => column.lowest(),
            Opened::Lake(column) => column.lowest(),
        }
    }
}

/// How open a column's cells are once everything in it has had its say (TFC's
/// `calculateNoiseAtHeight`).
pub struct Openness<'a> {
    /// What each biome in the column's blend opens, with the biome's weight.
    pub opened: Vec<(f64, Opened<'a>)>,
    /// The share of the column's biomes that let that through: the ones with no shore of their
    /// own, or one that doesn't carve (see [`crate::shore::ShoreBlend::carves`]).
    pub inland: f64,
    /// What each kind of shore in the column opens instead, with its weight.
    pub shores: Vec<(f64, ShoreCarving<'a>)>,
    /// How deep under the ground nothing but a river is open: see
    /// [`crate::shore::Column::surface_integrity_depth`].
    pub solid_depth: i32,
    /// What each kind of river valley in the column opens, with its weight. Empty where no
    /// river is near.
    pub rivers: Vec<(f64, RiverCarving<'a>)>,
}

impl Openness<'_> {
    /// How open one cell is.
    ///
    /// **TFC's bug, kept**: it means the rivers to replace what came before them, as the shores
    /// do, but never sets the sum back to 0, so the rivers' is added to it. Where there's no
    /// river, that counts everything twice: cells open at half of [`OPEN`].
    ///
    /// * `y`: Its height (TFC y).
    /// * `ground`: The column's height: its top block before anything is opened.
    fn noise(&self, y: i32, ground: i32) -> f64 {
        let biomes: f64 = self.opened.iter().map(|(w, o)| w * o.noise(y)).sum();
        let shores: f64 = self.shores.iter().map(|(w, s)| w * s.noise(y)).sum();
        let mut noise = biomes * self.inland + shores;
        if self.solid_depth > 0 {
            let below = f64::from(ground - self.solid_depth);
            noise = clamped_map(f64::from(y), below - 10.0, below, noise, 0.0);
        }
        let rivers = if self.rivers.is_empty() {
            noise
        } else {
            self.rivers.iter().map(|(w, r)| w * r.noise(y, noise)).sum()
        };
        noise + rivers
    }

    /// A y everything is solid under, or `None` if nothing here opens anything at all.
    fn lowest(&self) -> Option<i32> {
        let biomes = self.opened.iter().map(|(_, o)| o.lowest());
        let shores = self.shores.iter().map(|_| ShoreCarving::LOWEST);
        let rivers = self.rivers.iter().filter_map(|(_, r)| r.lowest());
        biomes.chain(shores).chain(rivers).min()
    }

    /// Which of the column's cells are open.
    ///
    /// * `ground`: The column's height: its top block before anything is opened.
    ///
    /// Returns them, or `None` if they're all solid.
    pub fn hollow(&self, ground: i32) -> Option<Hollow> {
        let densities: Vec<f64> = (self.lowest()?..=ground)
            .rev()
            .map(|y| (OPEN - self.noise(y, ground)).clamp(-1.0, 1.0))
            .collect();
        densities.iter().any(|&d| d <= 0.0).then_some(Hollow {
            top: ground,
            densities,
        })
    }
}

/// The open cells under one column's ground.
#[derive(Clone, Debug, PartialEq)]
pub struct Hollow {
    /// The column's top block before anything was opened.
    top: i32,
    /// How solid each cell from there down is: open at 0 or less, as caves are.
    densities: Vec<f64>,
}

impl Hollow {
    /// Whether a cell is open.
    ///
    /// * `y`: Its height (TFC y): anything over the old ground isn't this hollow's to say, and
    ///   counts as solid.
    pub fn is_open(&self, y: i32) -> bool {
        self.density(y) <= 0.0
    }

    /// How solid a cell is, from 1 to -1 for the most open: 0 or less is open.
    ///
    /// * `y`: Its height (TFC y). Solid where [`Hollow::is_open`] knows nothing of it.
    pub fn density(&self, y: i32) -> f64 {
        let down = usize::try_from(self.top - y).ok();
        down.and_then(|i| self.densities.get(i)).map_or(1.0, |&d| d)
    }

    /// The column's new top block: the old one, or the floor of the hole if it opens to the
    /// sky.
    pub fn ground(&self) -> i32 {
        self.top - self.densities.iter().take_while(|&&d| d <= 0.0).count() as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        biome::Biome,
        blend::BiomeWeights,
        cenotes::Cenotes,
        flow::Flow,
        river_carve::{RiverInfo, RiverNoises},
        shore::{ShoreNoises, sample_column},
    };

    #[test]
    fn a_hole_to_the_sky_lowers_the_ground_and_a_cave_does_not() {
        let hole = Hollow {
            top: 70,
            densities: vec![-0.1, 0.0, 0.5, -1.0, 1.0],
        };
        assert_eq!(hole.ground(), 68);
        assert!(hole.is_open(70) && hole.is_open(69) && hole.is_open(67));
        assert!(!hole.is_open(71) && !hole.is_open(68) && !hole.is_open(66));
        assert!(!hole.is_open(0), "below everything it knows of");
        let cave = Hollow {
            top: 70,
            densities: vec![0.2, -0.2],
        };
        assert_eq!(cave.ground(), 70);
    }

    /// The openness of one biome's cenotes with nothing else near.
    fn alone(column: CenoteColumn<'_>) -> Openness<'_> {
        Openness {
            opened: vec![(1.0, Opened::Cenotes(column))],
            inland: 1.0,
            shores: Vec::new(),
            solid_depth: 0,
            rivers: Vec::new(),
        }
    }

    #[test]
    fn a_chamber_is_a_deep_hole_with_a_floor() {
        let cenotes = Cenotes::new(42);
        let hollow = alone(cenotes.a_chamber()).hollow(90).unwrap();
        let depth = 90 - hollow.ground();
        assert!((15..=56).contains(&depth), "{depth}");
        assert!(!hollow.is_open(90 - 56));
    }

    #[test]
    fn openings_count_twice_away_from_rivers() {
        // TFC's: so what's open at half the threshold is open.
        let cenotes = Cenotes::new(42);
        let openness = alone(cenotes.a_chamber());
        let y = 70;
        let noise = cenotes.a_chamber().noise(y);
        assert!(noise > 0.0);
        assert_eq!(openness.noise(y, 90), 2.0 * noise);
    }

    #[test]
    fn shores_and_volcanoes_close_cenotes() {
        let cenotes = Cenotes::new(42);
        let mut shore = alone(cenotes.a_chamber());
        shore.inland = 0.0;
        assert_eq!(shore.hollow(90), None);

        // A cone of 5 blocks keeps 15 solid.
        let mut cone = alone(cenotes.a_chamber());
        cone.solid_depth = 15;
        let hollow = cone.hollow(90).unwrap();
        assert_eq!(hollow.ground(), 90);
        assert!((75..=90).all(|y| !hollow.is_open(y)));
    }

    /// Columns of TFC's own `ShoreNoise` and `RiverNoise` samplers put together as its
    /// `ChunkHeightFiller` and `ChunkNoiseFiller` do, compiled and run for seed 42 (the rivers'
    /// with the seeds ours use): of the 1.9 million cells of 53 000 random columns, none
    /// differed. Each has its biomes (weight, height), the river near it (squared distance and
    /// width), how far a volcano raised it, its height then, and which cells are open.
    #[test]
    fn shores_and_rivers_match_tfcs() {
        use Biome::*;
        type Case<'a> = (
            [i32; 2],
            &'a [(Biome, f64, f64)],
            Option<[f64; 2]>,
            f64,
            f64,
            [i32; 2],
        );
        let cases: &[Case] = &[
            (
                [-13742, -4041],
                &[
                    (SeaStacks, 0.836, 83.3),
                    (RockyShores, 0.051, 85.5),
                    (Lowlands, 0.113, 83.3),
                ],
                None,
                0.0,
                82.213,
                [63, 68],
            ),
            (
                [10928, 2857],
                &[(TerraceUpper, 0.668, 84.5), (Plains, 0.332, 83.0)],
                None,
                1.7,
                89.078,
                [72, 85],
            ),
            (
                [8923, 11017],
                &[(Ocean, 0.219, 45.4), (TerraceLower, 0.781, 75.3)],
                None,
                0.0,
                70.547,
                [60, 67],
            ),
            (
                [10568, 12097],
                &[
                    (Ocean, 0.229, 54.5),
                    (RockyShores, 0.574, 68.8),
                    (Mesas, 0.197, 94.0),
                ],
                None,
                0.0,
                64.188,
                [60, 64],
            ),
            (
                [-9879, 5180],
                &[(Embayments, 0.607, 80.2), (IceSheetShore, 0.393, 75.2)],
                None,
                0.0,
                69.346,
                [62, 68],
            ),
            (
                [-2446, 14304],
                &[(Ocean, 0.201, 48.1), (Mountains, 0.799, 102.9)],
                Some([15.6, 168.4]),
                0.0,
                91.885,
                [54, 76],
            ),
            (
                [5048, 16354],
                &[
                    (RockyShores, 0.103, 85.1),
                    (Mesas, 0.261, 70.3),
                    (Plateau, 0.636, 107.1),
                ],
                Some([103.9, 281.1]),
                0.0,
                75.829,
                [63, 71],
            ),
            (
                [-10447, 566],
                &[(Plains, 0.403, 119.8), (Lowlands, 0.597, 71.5)],
                Some([4.5, 69.5]),
                16.9,
                74.683,
                [58, 70],
            ),
        ];
        let (shores, rivers) = (ShoreNoises::new(42), RiverNoises::new(42));
        for &([x, z], biomes, river, raised, height, [low, high]) in cases {
            let mut weights = BiomeWeights::default();
            for &(biome, weight, _) in biomes {
                weights.add(biome, weight);
            }
            let own_height = |b: Biome| biomes.iter().find(|c| c.0 == b).unwrap().2;
            let mut column = sample_column(&weights, own_height, &shores, x, z);
            let river = river.map(|[dist_sq, width_sq]| RiverInfo {
                dist_sq,
                width_sq,
                flow: Flow::None,
            });
            if let Some(info) = &river {
                column.height = rivers.blend(&weights, info, x, z, column.height);
            }
            column.pre_volcanic_height = column.height;
            column.height += raised;
            assert!((column.height - height).abs() < 1e-3, "{x}, {z}: height");
            let ground = column.height as i32;
            let hollow = Openness {
                opened: Vec::new(),
                inland: 1.0,
                shores: column
                    .shore
                    .as_ref()
                    .map_or_else(Vec::new, |shore| shores.carvings(&weights, shore)),
                solid_depth: column.surface_integrity_depth(),
                rivers: river.as_ref().map_or_else(Vec::new, |info| {
                    rivers.carvings(&weights, info, x, z, column.pre_river_height)
                }),
            }
            .hollow(ground)
            .unwrap();
            let open: Vec<i32> = (30..=ground).filter(|&y| hollow.is_open(y)).collect();
            assert_eq!(open, (low..=high).collect::<Vec<_>>(), "{x}, {z}");
        }
    }

    #[test]
    fn a_river_runs_on_under_a_volcano() {
        // A valley with its bed at 58, under a cone 100 high.
        let buried = Openness {
            opened: Vec::new(),
            inland: 1.0,
            shores: Vec::new(),
            solid_depth: 90,
            rivers: vec![(
                1.0,
                RiverCarving::Valley {
                    bed: 58.0,
                    clear_under: 63.0,
                },
            )],
        };
        let hollow = buried.hollow(100).unwrap();
        assert_eq!(hollow.ground(), 100);
        let open: Vec<i32> = (30..=100).filter(|&y| hollow.is_open(y)).collect();
        // As far over the water, and a boat's height, as the bed is under it.
        assert_eq!(open, (59..70).collect::<Vec<_>>());
    }

    #[test]
    fn nothing_near_is_all_solid() {
        let nothing = Openness {
            opened: Vec::new(),
            inland: 1.0,
            shores: Vec::new(),
            solid_depth: 0,
            rivers: vec![(1.0, RiverCarving::None)],
        };
        assert_eq!(nothing.hollow(90), None);
    }
}
