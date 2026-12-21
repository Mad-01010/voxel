//! The shapes of stratovolcanoes (TFC's `VolcanoVariants`): Fuji's plain cone, Crater
//! Lake's flooded caldera with its island, Tahoma's ridged cone with a crater, a
//! batholith's granite dome and Kelimutu's cluster of cratered cones. Each gives the
//! height of the land (and of a crater lake's water) at a column of a stratovolcano's
//! cell, from how far the column is from the cell's centre, how much room the cell has
//! and the cell's hash.
//!
//! It also plans each column's surface ([`VolcanoShapes::surface`], the part of TFC's
//! `buildSurface` that depends on the shape): bare strata or soil over them, from which
//! height to which, and the crater lake. [`crate::volcanic_surface`] turns the plan into
//! blocks. Like the rest of [`crate::volcano`], this must not depend on chunks or blocks.
//!
//! Java's arithmetic is kept: `Mth.sqrt` of a float for the radius, float literals
//! widened to double, `(int)` casts truncating, and `Math.max`/`Math.min`, which keep a
//! NaN where Rust's `f64::max`/`min` would drop it.

use super::{
    VolcanoVariant,
    cells::{Cell, diamond_angle, hash_double},
    clamp, clamped_map, jf, lerp, map,
};
use crate::{
    biome_noise::{SEA_LEVEL, simplex},
    noise::{Noise2D, OpenSimplex2D},
};

/// TFC's `SEA_LEVEL_Y`.
const SEA_LEVEL_Y: f64 = SEA_LEVEL;

/// The fraction of the cell's room a cone's flanks reach (TFC's `maxRadiusScale`).
const MAX_RADIUS_SCALE: f64 = 0.45;

/// One column of a stratovolcano's cell, and the cell's settings: what every variant's
/// height is worked out from (the arguments of TFC's `getHeight`).
#[derive(Clone, Copy, Debug)]
pub struct VolcanoColumn<'a> {
    /// The terrain's height before the volcano.
    pub height_in: f64,
    /// The column's x, in blocks.
    pub x: i32,
    /// The column's z, in blocks.
    pub z: i32,
    /// How much room the cell has, 0 to 1 ([`super::Stratovolcanoes::max_diameter`]).
    pub max_diameter: f64,
    /// The biome's scale height: how far a shape of 1 rises.
    pub scale_height: f64,
    /// The biome's base height: blocks above sea level a shape of 0 stands at.
    pub base_height: f64,
    /// The column's cell.
    pub cell: &'a Cell,
}

impl VolcanoColumn<'_> {
    /// The column's distance from the centre, 0 there and 1 at the edge of the cone's
    /// reach, from the cell's squared distance (`Mth.sqrt` of a float, as TFC).
    fn radius(&self) -> f64 {
        map(
            f64::from((self.cell.f1 as f32).sqrt()),
            0.0,
            self.max_diameter * MAX_RADIUS_SCALE,
            0.0,
            1.0,
        )
    }

    /// A shape (0 at the base, 1 a full scale height up) as a height (TFC's
    /// `scaleShape`).
    fn scale(&self, shape: f64) -> f64 {
        scale_shape(shape, self.base_height, self.scale_height)
    }

    /// Simplex noise at the column.
    fn at(&self, noise: &impl Noise2D) -> f64 {
        noise.get(f64::from(self.x), f64::from(self.z))
    }
}

/// What a stratovolcano's slope is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceKind {
    /// Bare layers of volcanic rock: craters (TFC's `buildStrataSurfaceOnly`).
    BareStrata,
    /// Soil over layers of volcanic rock (`buildNormalSurfaceWithStrata`).
    Strata,
    /// Soil over the dome's one rock: granite, or else diorite
    /// (`buildNormalBatholithSurface`).
    Batholith { granite: bool },
}

/// How a column of a stratovolcano is surfaced (what TFC's `VolcanoVariant.buildSurface`
/// works out before it places blocks).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfacePlan {
    /// What it's made of.
    pub kind: SurfaceKind,
    /// The highest block the surface starts from (TFC's `landHeight`); it may be a block
    /// above the ground.
    pub start: i32,
    /// The lowest block of it: the ground before the volcano, or near it (`baseY`).
    pub base: i32,
    /// The height of the plain cone here, before craters and valleys were cut into it:
    /// the strata run parallel to it (`unerodedY`).
    pub uneroded: i32,
    /// The top block of the crater lake, if it's over `start`; 0 for none
    /// (`waterHeight`).
    pub water: i32,
    /// Whether the lake is hot spring water rather than fresh.
    pub spring: bool,
}

/// Every variant's noises for a world, and the heights they give.
pub struct VolcanoShapes {
    fuji: Fuji,
    crater_lake: CraterLake,
    tahoma: Tahoma,
    batholith: Batholith,
    kelimutu: Kelimutu,
}

impl VolcanoShapes {
    /// The shapes' noises.
    ///
    /// * `seed`: The world seed.
    ///
    /// Returns them.
    pub fn new(seed: u64) -> Self {
        Self {
            fuji: Fuji::new(seed),
            crater_lake: CraterLake::new(seed),
            tahoma: Tahoma::new(seed),
            batholith: Batholith::new(seed),
            kelimutu: Kelimutu::new(seed),
        }
    }

    /// The terrain's height at a column with the volcano on it: the land, or the crater
    /// lake's water where that's higher (TFC's `getHeight`).
    ///
    /// * `variant`: The cell's shape.
    /// * `column`: The column.
    ///
    /// Returns the height.
    pub fn height(&self, variant: VolcanoVariant, column: &VolcanoColumn) -> f64 {
        match variant {
            VolcanoVariant::CraterLake | VolcanoVariant::Kelimutu => java_max(
                self.land_height(variant, column),
                self.fluid_height(variant, column),
            ),
            _ => self.land_height(variant, column),
        }
    }

    /// The height of the solid ground at a column with the volcano on it, without any
    /// water the surface builders add (TFC's `getLandHeight`).
    ///
    /// * `variant`: The cell's shape.
    /// * `column`: The column.
    ///
    /// Returns the height.
    pub fn land_height(&self, variant: VolcanoVariant, column: &VolcanoColumn) -> f64 {
        match variant {
            VolcanoVariant::Fuji => self.fuji.land_height(column),
            VolcanoVariant::CraterLake => self.crater_lake.land_height(column),
            VolcanoVariant::Tahoma => self.tahoma.land_height(column),
            VolcanoVariant::Batholith => self.batholith.land_height(column),
            VolcanoVariant::Kelimutu => self.kelimutu.land_height(column),
        }
    }

    /// The height of the water a variant's surface builder adds at a column: Crater
    /// Lake's lake inside its rim, 0 anywhere else and for the other variants (TFC's
    /// `getFluidHeight`).
    ///
    /// * `variant`: The cell's shape.
    /// * `column`: The column.
    ///
    /// Returns the height.
    pub fn fluid_height(&self, variant: VolcanoVariant, column: &VolcanoColumn) -> f64 {
        match variant {
            VolcanoVariant::CraterLake => self.crater_lake.fluid_height(column),
            _ => 0.0,
        }
    }
}

/// Surface plans: TFC's `buildSurface` up to its block loops, and `getUnerodedHeight`.
impl VolcanoShapes {
    /// How a column of a volcano is surfaced (TFC's `VolcanoVariant.buildSurface`).
    ///
    /// * `variant`: The cell's shape.
    /// * `column`: The column, its `height_in` the ground before the volcano cut to a
    ///   whole block, as TFC gives it.
    /// * `top`: The ground's top block if it's under the sea, else the block above it
    ///   (TFC's `oceanFloorHeight`).
    ///
    /// Returns the plan, or `None` where the volcano doesn't change the surface (too far
    /// out, or not raising the ground by more than about 2).
    pub fn surface(
        &self,
        variant: VolcanoVariant,
        column: &VolcanoColumn,
        top: i32,
    ) -> Option<SurfacePlan> {
        let noise = column.cell.noise;
        let before = column.height_in as i32;
        let raised = top > before + 2;
        // Every variant but the crater lakes: nothing without a rise.
        let plan = |bare: bool, base: i32, shape: f64| SurfacePlan {
            kind: if bare {
                SurfaceKind::BareStrata
            } else {
                SurfaceKind::Strata
            },
            start: top,
            base,
            uneroded: column.scale(shape) as i32,
            water: 0,
            spring: false,
        };
        match variant {
            VolcanoVariant::Fuji => {
                let r = distort_oceanic_footprint(
                    column.radius(),
                    column,
                    &self.fuji.footprint,
                    0.58,
                    0.94,
                );
                if !raised || r > 1.2 {
                    return None;
                }
                let crater = 0.04 + 0.1 * hash_double(noise, 10);
                let bare = r <= crater || (hash_double(noise, 3199) < 0.6 && r <= 2.0 * crater);
                let shape = column.max_diameter * cone(column.radius(), crater);
                Some(plan(bare, before, shape))
            }
            VolcanoVariant::Tahoma => {
                let r = distort_oceanic_footprint(
                    column.radius(),
                    column,
                    &self.tahoma.footprint,
                    0.60,
                    0.95,
                );
                if !raised || r > 1.2 {
                    return None;
                }
                let crater = 0.20 + 0.25 * hash_double(noise, 1013);
                let shape = column.max_diameter * cone(column.radius(), crater);
                Some(plan(r <= 0.7 * crater, before, shape))
            }
            VolcanoVariant::Batholith => raised.then(|| SurfacePlan {
                kind: SurfaceKind::Batholith {
                    granite: noise > 0.0,
                },
                ..plan(false, before, 0.0)
            }),
            VolcanoVariant::CraterLake => self.crater_lake_surface(column, top),
            VolcanoVariant::Kelimutu => {
                let r = column.radius();
                let surface_r =
                    distort_oceanic_footprint(r, column, &self.kelimutu.footprint, 0.60, 0.92);
                if surface_r > 1.2 {
                    return None;
                }
                let (inside, base) = Kelimutu::craters(column, top);
                if top <= base + 2 {
                    return None;
                }
                let crater = 0.06 + 0.06 * hash_double(noise, 67);
                Some(plan(inside, base, Kelimutu::RIM_HEIGHT * cone(r, crater)))
            }
        }
    }

    /// Crater Lake's plan: soil over strata, a lake inside the rim, and bare rock at the
    /// top of Wizard Island.
    fn crater_lake_surface(&self, c: &VolcanoColumn, top: i32) -> Option<SurfacePlan> {
        let noise = c.cell.noise;
        let mut base = c.height_in as i32;
        let land = java_round(self.crater_lake.land_height(c));
        let water = java_round(self.crater_lake.fluid_height(c));
        let r = c.radius();
        let crater = self.crater_lake.crater(c);
        if r > 1.2 * crater && top <= base + 2 {
            return None;
        }
        let mut on_the_peak = false;
        if r < 1.2 * crater {
            base = clamped_map(r, crater + 0.1, crater, f64::from(base), SEA_LEVEL_Y + 10.0) as i32;
            if r < crater {
                let (dx, dz) = (
                    f64::from(c.x) - (c.cell.x + (-45.0 + 90.0 * hash_double(noise, 6))),
                    f64::from(c.z) - (c.cell.z + (-45.0 + 90.0 * hash_double(noise, 7))),
                );
                on_the_peak = dx * dx + dz * dz < 81.0;
            }
        }
        let uneroded = c.scale(CraterLake::RIM_HEIGHT * cone(r, 0.5)) as i32;
        Some(if on_the_peak {
            SurfacePlan {
                kind: SurfaceKind::BareStrata,
                start: top,
                base,
                uneroded,
                water: 0,
                spring: false,
            }
        } else {
            SurfacePlan {
                kind: SurfaceKind::Strata,
                start: land.max(top.min(SEA_LEVEL_Y as i32)),
                base,
                uneroded,
                water,
                // Like Kawah Ijen's acid lake, one time in six.
                spring: hash_double(noise, 3199) >= 0.83,
            }
        })
    }
}

/// Fuji's ridge warp, shared with Crater Lake and Kelimutu (TFC's `seed + 23`
/// `ridgeWarpNoise`, the same in all three).
fn ridge_warp(seed: u64) -> OpenSimplex2D {
    simplex(seed, 23)
        .octaves(2)
        .scaled(jf(-0.4), jf(0.4))
        .spread(jf(0.09))
}

/// The bumps on a cone's lower slopes (TFC's `seed + 2982` `skirtTextureNoise`).
///
/// * `seed`: The world seed.
/// * `amplitude`: How far they reach either way, as a fraction of the scale height.
fn skirt_texture(seed: u64, amplitude: f64) -> OpenSimplex2D {
    simplex(seed, 2982)
        .octaves(3)
        .spread(0.09)
        .scaled(-amplitude, amplitude)
}

/// A simple cone: Mount Fuji (TFC's `fuji`).
struct Fuji {
    ridge_warp: OpenSimplex2D,
    skirt_texture: OpenSimplex2D,
    footprint: OpenSimplex2D,
}

impl Fuji {
    fn new(seed: u64) -> Self {
        Self {
            ridge_warp: ridge_warp(seed),
            skirt_texture: skirt_texture(seed, 0.05),
            footprint: simplex(seed, 6143)
                .octaves(2)
                .spread(0.0028)
                .scaled(-0.06, 0.06),
        }
    }

    fn land_height(&self, c: &VolcanoColumn) -> f64 {
        let cell = c.cell;
        let noise = cell.noise;
        let r = distort_oceanic_footprint(c.radius(), c, &self.footprint, 0.58, 0.94);
        let crater = 0.04 + 0.1 * hash_double(noise, 10);
        let mut shape =
            c.max_diameter * radial_shape_with_skirt(r, crater, 0.9, cell.f1, cell.f2, 2.0);
        shape *= 1.0
            - 0.1
                * circumferential_erosion(
                    cell,
                    [crater, 0.2, 0.9, 1.0],
                    r,
                    3,
                    (c.max_diameter * 16.0) as i32,
                    c.at(&self.ridge_warp),
                );
        if r > 0.65 {
            // Some texture on the volcano's skirt.
            shape += c.at(&self.skirt_texture) * clamped_map(r, 0.65, 1.2, 0.0, 1.0);
        }
        java_max(c.scale(shape), c.height_in)
    }
}

/// A large crater holding a lake round an island cone: Crater Lake, Oregon (TFC's
/// `craterLake`).
struct CraterLake {
    ridge_warp: OpenSimplex2D,
    rim_warp: OpenSimplex2D,
    texture: OpenSimplex2D,
    skirt_texture: OpenSimplex2D,
    footprint: OpenSimplex2D,
}

impl CraterLake {
    /// How high the rim stands, as a fraction of the scale height.
    const RIM_HEIGHT: f64 = 0.42;

    fn new(seed: u64) -> Self {
        Self {
            ridge_warp: ridge_warp(seed),
            rim_warp: simplex(seed, 1431)
                .octaves(2)
                .scaled(jf(-0.08), jf(0.08))
                .spread(jf(0.03)),
            texture: simplex(seed, 24482)
                .octaves(3)
                .spread(0.06)
                .scaled(0.85, 1.08),
            skirt_texture: skirt_texture(seed, 0.09),
            footprint: simplex(seed, 26143)
                .octaves(2)
                .spread(0.0028)
                .scaled(-0.05, 0.05),
        }
    }

    /// The crater's radius at the column: wavy, from the rim warp.
    fn crater(&self, c: &VolcanoColumn) -> f64 {
        0.5 + c.at(&self.rim_warp)
    }

    fn land_height(&self, c: &VolcanoColumn) -> f64 {
        let cell = c.cell;
        let r = distort_oceanic_footprint(c.radius(), c, &self.footprint, 0.68, 0.97);
        let crater = self.crater(c);
        let warp = c.at(&self.ridge_warp);
        let ridges = (c.max_diameter * 32.0) as i32;
        let mut shape =
            Self::RIM_HEIGHT * radial_shape_with_skirt(r, crater, 2.0, cell.f1, cell.f2, 5.0);
        shape *= 1.0
            - 0.12
                * circumferential_erosion(
                    cell,
                    [crater, crater + 0.06, 0.95, 1.0],
                    r,
                    24,
                    ridges,
                    warp,
                );
        shape *= 1.0
            - 0.08
                * circumferential_erosion(
                    cell,
                    [crater * 0.4, crater * 0.8, crater * 0.8, crater],
                    r,
                    24,
                    ridges,
                    warp,
                );

        let mut height_in = c.height_in;
        if r < crater {
            // "Wizard Island": a cone of random height, off the centre.
            let noise = cell.noise;
            let apex = Self::RIM_HEIGHT * (0.65 + 0.45 * hash_double(noise, 8));
            shape = self.add_offset_cone(
                shape,
                wizard_island(cell),
                c,
                apex,
                apex * c.max_diameter * 300.0,
            );
            // The ground under the lake.
            height_in = SEA_LEVEL_Y + 10.0 + c.base_height;
        } else if r > 1.0 {
            // Some texture on the volcano's skirt.
            shape += c.at(&self.skirt_texture) * clamped_map(r, 1.0, 1.2, 0.0, 1.0);
        }
        shape *= c.at(&self.texture);
        let shape = c.scale(shape);
        if r > crater && height_in > shape {
            height_in = clamped_map(r, crater + 0.1, crater, height_in, shape);
        }
        java_max(shape, height_in)
    }

    /// Raises `shape_in` to a small cone centred on a point within the cell rather than
    /// the cell's centre (TFC's `addOffsetCone`, with a base of 0).
    ///
    /// * `shape_in`: The shape so far.
    /// * `centre`: The cone's centre, in blocks.
    /// * `c`: The column.
    /// * `apex`: The cone's height, as a shape.
    /// * `max_radius`: How far its flanks reach, in blocks.
    ///
    /// Returns the higher of the two shapes.
    fn add_offset_cone(
        &self,
        shape_in: f64,
        [x_centre, z_centre]: [f64; 2],
        c: &VolcanoColumn,
        apex: f64,
        max_radius: f64,
    ) -> f64 {
        let noise = c.cell.noise;
        let (dx, dz) = (f64::from(c.x) - x_centre, f64::from(c.z) - z_centre);
        let r = map((dx * dx + dz * dz).sqrt(), 0.0, max_radius, 0.0, 1.0);
        let a = diamond_angle(dx, dz) + hash_double(noise, 3213);
        let crater = 0.03 + 0.03 * hash_double(noise, 10);
        let mut shape = radial_shape_no_skirt(r, crater, 1.1);
        let ridges = (3.0 + hash_double(noise, 1313) * apex * 12.0) as i32;
        shape *= 0.9
            + 0.1
                * offset_circumferential_erosion(
                    [crater, 0.2, 0.9, 1.0],
                    r,
                    a,
                    ridges,
                    c.at(&self.ridge_warp),
                    noise,
                );
        java_max(map(shape, 0.0, 1.0, 0.0, apex), shape_in)
    }

    fn fluid_height(&self, c: &VolcanoColumn) -> f64 {
        // The plain radius: the lake isn't bent with the footprint.
        if c.radius() < self.crater(c) {
            c.scale(0.2)
        } else {
            0.0
        }
    }
}

/// A ridged cone with a large crater and a cone inside it: Mount Rainier (TFC's
/// `tahoma`).
struct Tahoma {
    ridge_warp: OpenSimplex2D,
    skirt_texture: OpenSimplex2D,
    footprint: OpenSimplex2D,
    texture: OpenSimplex2D,
}

impl Tahoma {
    fn new(seed: u64) -> Self {
        Self {
            ridge_warp: simplex(seed, 23)
                .octaves(2)
                .scaled(jf(-0.5), jf(0.5))
                .spread(jf(0.03)),
            skirt_texture: skirt_texture(seed, 0.05),
            footprint: simplex(seed, 16143)
                .octaves(2)
                .spread(0.0035)
                .scaled(-0.06, 0.06),
            texture: simplex(seed, 248582)
                .octaves(3)
                .spread(0.06)
                .scaled(0.94, 1.06),
        }
    }

    fn land_height(&self, c: &VolcanoColumn) -> f64 {
        let cell = c.cell;
        let noise = cell.noise;
        let crater = 0.1 + 0.15 * hash_double(noise, 1013);

        // Where the inner ridges give way to the outer ones.
        let transition_length = 0.15;
        let transition_centre = crater + 2.0 * transition_length;
        let inner_transition = transition_centre - transition_length;
        let outer_transition = transition_centre + transition_length;

        let r = distort_oceanic_footprint(c.radius(), c, &self.footprint, 0.60, 0.95);
        let mut shape =
            c.max_diameter * radial_shape_with_skirt(r, crater, 0.9, cell.f1, cell.f2, 2.0);

        let warp = c.at(&self.ridge_warp);
        let ridges = (c.max_diameter * 8.0) as i32;
        let inner_erosion = if r > outer_transition {
            0.0
        } else {
            circumferential_erosion(
                cell,
                [
                    crater,
                    crater + transition_length,
                    inner_transition,
                    outer_transition,
                ],
                r,
                3,
                ridges,
                warp,
            )
        };
        let outer_erosion = if r < inner_transition {
            0.0
        } else {
            circumferential_erosion(
                cell,
                [
                    inner_transition,
                    outer_transition,
                    1.0 - transition_length,
                    1.0,
                ],
                r,
                6,
                2 * ridges,
                warp,
            )
        };
        shape -= clamped_map(r, crater, transition_centre, 0.0, 0.12)
            * (1.6 + inner_erosion + outer_erosion);

        if r < 0.65 {
            // A large crater's rim.
            let peaks = (1.0 + hash_double(noise, 978) * 3.0) as i32;
            shape *= 1.0
                - 0.52
                    * crater
                    * self.variable_crater_rim(
                        cell,
                        [0.5 * crater, crater, 2.0 * crater],
                        r,
                        peaks,
                        c,
                    );
            // A cone inside it.
            if r < crater {
                let inner_cone_scale = 1.1 * (0.65 + 0.35 * hash_double(noise, 8973)) * crater;
                let crater_base_height = c.max_diameter * (1.0 - 0.9 * crater);
                let inner_cone = crater_base_height
                    + inner_cone_scale
                        * radial_shape_no_skirt(
                            clamped_map(r, 0.0, 0.9 * crater, 0.0, 1.0),
                            crater,
                            1.0,
                        );
                shape = java_max(shape, inner_cone);
            }
        } else {
            // Some texture on the volcano's skirt.
            shape += c.at(&self.skirt_texture) * clamped_map(r, 0.65, 1.2, 0.0, 1.0);
        }
        java_max(c.scale(shape), c.height_in)
    }

    /// Peaks and notches round the crater's rim, fading in from `r_inner` to the rim at
    /// `r_crater` and out again by `r_outer` (TFC's `calculateVariableCraterRim`).
    fn variable_crater_rim(
        &self,
        cell: &Cell,
        [r_inner, r_crater, r_outer]: [f64; 3],
        r: f64,
        peak_count: i32,
        c: &VolcanoColumn,
    ) -> f64 {
        let noise = hash_double(cell.noise, 43);
        let a = wrap_angle(cell.angle + noise);
        let peak_shape = ((a * 0.5 * f64::from(peak_count) % 2.0) - 1.0).abs();
        if r < r_inner || r > r_outer {
            return 0.0;
        }
        let easing = if r <= r_crater {
            map(r, r_inner, r_crater, 0.0, 1.0)
        } else {
            map(r, r_crater, r_outer, 1.0, 0.0)
        };
        peak_shape * easing * c.at(&self.texture)
    }
}

/// A granite dome: the worn core of an old volcano (TFC's `batholith`).
struct Batholith {
    texture: OpenSimplex2D,
    radial_warp: OpenSimplex2D,
}

impl Batholith {
    fn new(seed: u64) -> Self {
        Self {
            texture: simplex(seed, 24852).octaves(4).spread(0.2).scaled(0.8, 1.2),
            radial_warp: simplex(seed, 133)
                .octaves(2)
                .scaled(0.0, jf(0.006))
                .spread(jf(0.05)),
        }
    }

    fn land_height(&self, c: &VolcanoColumn) -> f64 {
        let cell = c.cell;
        // Domes of different sizes, some worn unevenly.
        let max_r = c.max_diameter * 0.5 - 0.08 * hash_double(cell.noise, 1398);
        let erosion_warp = if hash_double(cell.noise, 1348) > 0.6 {
            c.at(&self.radial_warp)
        } else {
            0.0
        };
        // A dome: no square root, as the shape goes by the radius squared anyway.
        let r2 = map(cell.f1 + erosion_warp, 0.0, max_r * max_r, 0.0, 1.0);
        let vertical_scale = c.max_diameter * (0.8 + 0.4 * hash_double(cell.noise, 83));
        let shape = vertical_scale * (1.0 - r2) * c.at(&self.texture);
        java_max(c.scale(shape), c.height_in)
    }
}

/// The middle of a crater lake's Wizard Island, the cone standing off its centre, in blocks.
///
/// * `cell`: The volcano's cell.
pub fn wizard_island(cell: &Cell) -> [f64; 2] {
    [
        cell.x + (-45.0 + 90.0 * hash_double(cell.noise, 6)),
        cell.z + (-45.0 + 90.0 * hash_double(cell.noise, 7)),
    ]
}

/// The middles of Kelimutu's craters, in blocks: the main cone's, the second's, and seven
/// times in ten a third's.
///
/// * `cell`: The volcano's cell.
pub fn kelimutu_craters(cell: &Cell) -> impl Iterator<Item = [f64; 2]> {
    std::iter::once([cell.x, cell.z]).chain(Kelimutu::offset_cones(cell).map(|c| c.centre))
}

/// Two or three medium cones with craters, side by side: Kelimutu, Indonesia (TFC's
/// `kelimutu`).
struct Kelimutu {
    ridge_warp: OpenSimplex2D,
    texture: OpenSimplex2D,
    skirt_texture: OpenSimplex2D,
    footprint: OpenSimplex2D,
}

/// One of Kelimutu's cones off the centre: where it is and how it's shaped.
struct OffsetCone {
    /// Its centre, in blocks.
    centre: [f64; 2],
    /// Its crater's radius, as a fraction of its reach.
    crater: f64,
    /// The random number its rim height and crater depth come from.
    rim_random: f64,
    /// Its rim's height, as a shape.
    rim_height: f64,
}

impl Kelimutu {
    /// How high the main cone's rim stands, as a fraction of the scale height.
    const RIM_HEIGHT: f64 = 0.65;

    fn new(seed: u64) -> Self {
        Self {
            ridge_warp: ridge_warp(seed),
            texture: simplex(seed, 24482)
                .octaves(3)
                .spread(0.06)
                .scaled(0.85, 1.08),
            skirt_texture: skirt_texture(seed, 0.05),
            footprint: simplex(seed, 36143)
                .octaves(2)
                .spread(0.003)
                .scaled(-0.06, 0.06),
        }
    }

    /// A cone off the centre, from the cell's hash: `indices` pick its x and z offsets
    /// and its rim height, `negative_scales` how far a negative offset goes (TFC uses 70
    /// for the second cone, 73 and 74 for the third), and its rim is the main rim's
    /// height times `least` plus up to `spread` more (TFC's 0.8 and 0.2, or 0.7 and 0.3).
    fn offset_cone(
        cell: &Cell,
        [x_index, z_index, rim_index]: [i32; 3],
        [negative_x, negative_z]: [f64; 2],
        [least, spread]: [f64; 2],
    ) -> OffsetCone {
        let noise = cell.noise;
        let random_x = 2.0 * (0.5 - hash_double(noise, x_index));
        let random_z = 2.0 * (0.5 - hash_double(noise, z_index));
        let offset = |random: f64, negative: f64| {
            if random > 0.0 {
                20.0 + random * 70.0
            } else {
                -20.0 + random * negative
            }
        };
        // The further from the centre, the larger its crater.
        let crater = 0.06 + 0.08 * (random_x.abs() + random_z.abs());
        let rim_random = hash_double(noise, rim_index);
        OffsetCone {
            centre: [
                cell.x + offset(random_x, negative_x),
                cell.z + offset(random_z, negative_z),
            ],
            crater,
            rim_random,
            rim_height: Self::RIM_HEIGHT * (least + spread * rim_random),
        }
    }

    /// The cones off the centre: the second, and seven times in ten a third.
    fn offset_cones(cell: &Cell) -> impl Iterator<Item = OffsetCone> {
        let second = Self::offset_cone(cell, [68, 69, 70], [70.0, 70.0], [0.8, 0.2]);
        let third = (hash_double(cell.noise, 1066) > 0.3)
            .then(|| Self::offset_cone(cell, [71, 72, 73], [73.0, 74.0], [0.7, 0.3]));
        std::iter::once(second).chain(third)
    }

    /// Whether a column is inside one of the craters, and how far down its surface goes:
    /// to the ground before the volcano, but at least 1 to 15 blocks near a crater, in
    /// case the ground was higher than the crater (TFC's "shenanigans").
    ///
    /// * `c`: The column.
    /// * `top`: As in [`VolcanoShapes::surface`].
    ///
    /// Returns both.
    fn craters(c: &VolcanoColumn, top: i32) -> (bool, i32) {
        let top = f64::from(top);
        let mut base = c.height_in as i32;
        let mut lower = |r: f64, crater: f64, rim: f64| {
            let floor = clamped_map(r, 2.0 * crater, 1.6 * crater, rim, top - 15.0);
            base = base.min(floor as i32);
        };
        let r = c.radius();
        let crater = 0.06 + 0.06 * hash_double(c.cell.noise, 67);
        if r < 2.0 * crater {
            lower(r, crater, top - 1.0);
        }
        let mut inside = r < crater;
        for (i, cone) in Self::offset_cones(c.cell).enumerate() {
            if inside {
                break;
            }
            let [x_centre, z_centre] = cone.centre;
            let (dx, dz) = (f64::from(c.x) - x_centre, f64::from(c.z) - z_centre);
            let reach = cone.rim_height * c.max_diameter * 300.0;
            let r = map((dx * dx + dz * dz).sqrt(), 0.0, reach, 0.0, 1.0);
            inside = r < cone.crater;
            // TFC treats the third a little differently.
            let (within, rim) = if i == 0 { (2.0, top - 1.0) } else { (4.0, top) };
            if r < within * cone.crater {
                lower(r, cone.crater, rim);
            }
        }
        (inside, base)
    }

    fn land_height(&self, c: &VolcanoColumn) -> f64 {
        let cell = c.cell;
        let noise = cell.noise;
        let warp = c.at(&self.ridge_warp);

        // The main cone.
        let r = distort_oceanic_footprint(c.radius(), c, &self.footprint, 0.60, 0.92);
        let crater0 = 0.06 + 0.06 * hash_double(noise, 67);
        let mut shape = Self::RIM_HEIGHT * truncated_cone(r, crater0);
        shape *= 1.0
            - 0.12
                * circumferential_erosion(
                    cell,
                    [crater0, crater0 + 0.06, 0.95, 1.0],
                    r,
                    6,
                    (c.max_diameter * 12.0) as i32,
                    warp,
                );
        let mut crater_shape =
            Self::RIM_HEIGHT * crater_shape_at(r / crater0, crater0, 0.6 + hash_double(noise, 74));

        // A second cone, and, seven times in ten, a third; each with its crater.
        for cone in Self::offset_cones(cell) {
            let reach = cone.rim_height * c.max_diameter * 300.0;
            let ridges = 3 + (cone.rim_height * 8.0 + hash_double(noise, 101) * 4.0) as i32;
            shape = self.add_offset_truncated_cone(shape, &cone, c, reach, ridges, warp);
            crater_shape = add_offset_crater(crater_shape, &cone, c, reach);
        }

        let shape = java_min(shape, crater_shape);
        let cratered_height_in = java_min(c.height_in, c.scale(crater_shape));
        let mut shape = shape * c.at(&self.texture);
        if r > 0.7 {
            // Some texture on the volcano's skirt.
            shape += c.at(&self.skirt_texture) * clamped_map(r, 0.7, 1.0, 0.0, 1.0);
            // A simple fall-off at the cell's edge.
            shape -= clamped_map(cell.f2 - cell.f1, 0.0, 0.3, 0.2, 0.0);
        }
        java_max(c.scale(shape), cratered_height_in)
    }

    /// Raises `shape_in` to a truncated cone off the centre (TFC's
    /// `addOffsetTruncatedCone`).
    fn add_offset_truncated_cone(
        &self,
        shape_in: f64,
        cone: &OffsetCone,
        c: &VolcanoColumn,
        max_radius: f64,
        ridge_count: i32,
        warp: f64,
    ) -> f64 {
        let noise = c.cell.noise;
        let [x_centre, z_centre] = cone.centre;
        let (dx, dz) = (f64::from(c.x) - x_centre, f64::from(c.z) - z_centre);
        let r = map((dx * dx + dz * dz).sqrt(), 0.0, max_radius, 0.0, 1.0);
        let a = diamond_angle(dx, dz) + hash_double(noise, 3213);
        let mut shape = cone.rim_height * truncated_cone(r, cone.crater);
        shape *= 1.0
            - 0.15
                * offset_circumferential_erosion(
                    [cone.crater, 0.2, 0.9, 1.0],
                    r,
                    a,
                    ridge_count,
                    warp,
                    noise,
                );
        java_max(shape, shape_in)
    }
}

/// Lowers `shape_in` to a crater centred off the cell's centre (TFC's
/// `addOffsetCrater`, with a base of 0 and a depth of `1.3` plus the cone's random).
fn add_offset_crater(shape_in: f64, cone: &OffsetCone, c: &VolcanoColumn, max_radius: f64) -> f64 {
    let [x_centre, z_centre] = cone.centre;
    let (dx, dz) = (f64::from(c.x) - x_centre, f64::from(c.z) - z_centre);
    let r = map(
        (dx * dx + dz * dz).sqrt(),
        0.0,
        cone.crater * max_radius,
        0.0,
        1.0,
    );
    let shape = cone.rim_height * crater_shape_at(r, cone.crater, 1.3 + cone.rim_random);
    java_min(map(shape, 0.0, 1.0, 0.0, cone.rim_height), shape_in)
}

/// Bends the lower slopes of a volcano that rises from the sea into lobes, so islands
/// aren't perfect circles (TFC's `distortOceanicFootprint`). Nothing changes on land.
///
/// * `r`: The column's radius.
/// * `c`: The column (its `height_in` says how far under water the ground is).
/// * `footprint`: Noise added to the lobes.
/// * `warp_start`, `warp_full`: The radii between which the bending fades in.
///
/// Returns the radius, bent.
fn distort_oceanic_footprint(
    r: f64,
    c: &VolcanoColumn,
    footprint: &OpenSimplex2D,
    warp_start: f64,
    warp_full: f64,
) -> f64 {
    let underwater = clamped_map(SEA_LEVEL_Y - c.height_in, 0.0, 18.0, 0.0, 1.0);
    if underwater <= 0.0 {
        return r;
    }
    let lower = clamped_map(r, warp_start, warp_full, 0.0, 1.0);
    let lower = lower * lower * (3.0 - 2.0 * lower);
    if lower <= 0.0 {
        return r;
    }
    let cell = c.cell;
    let angle = (f64::from(c.z) - cell.z).atan2(f64::from(c.x) - cell.x);
    let tau = 2.0 * std::f64::consts::PI;
    let phase2 = tau * hash_double(cell.noise, 6101);
    let phase3 = tau * hash_double(cell.noise, 6102);
    let phase5 = tau * hash_double(cell.noise, 6103);
    let elongation = 0.02 + 0.015 * hash_double(cell.noise, 6104);
    let three_lobes = 0.035 + 0.02 * hash_double(cell.noise, 6105);
    let five_lobes = 0.01 + 0.01 * hash_double(cell.noise, 6106);
    let radius_scale = 1.0
        + elongation * (2.0 * (angle - phase2)).cos()
        + three_lobes * (3.0 * (angle - phase3)).cos()
        + five_lobes * (5.0 * (angle - phase5)).cos()
        + c.at(footprint);
    let radius_scale = clamp(radius_scale, 0.86, 1.18);
    lerp(underwater * lower, r, r / radius_scale)
}

/// TFC's `Helpers.hyperbolicSection`: a hyperbola through `(0, y_intercept)` and
/// `(x_intercept, 0)`, steep at first and flattening out, like a volcano's flank.
fn hyperbolic_section(x: f64, x_intercept: f64, y_intercept: f64) -> f64 {
    y_intercept * ((2.0 / (x / x_intercept + 1.0)) - 1.0)
}

/// A cone with a crater, 0 to 1 (TFC's `calculateSimpleRadialShape`): hyperbolic
/// flanks down from the rim at `r_crater`, and a bowl inside it `crater_depth_scale *
/// r_crater` deep.
fn radial_shape(r: f64, r_crater: f64, crater_depth_scale: f64) -> f64 {
    if r > r_crater {
        hyperbolic_section(map(r, r_crater, 1.0, 0.0, 1.0), 1.0, 1.0)
    } else {
        let crater_base_height = 1.0 - crater_depth_scale * r_crater;
        hyperbolic_section(r_crater - r, r_crater, crater_depth_scale * r_crater)
            + crater_base_height
    }
}

/// [`radial_shape`], and past the cone's reach a skirt sloping on down below the base,
/// faster near the cell's edge (TFC's `calculateSimpleRadialShapeWithSkirt`).
fn radial_shape_with_skirt(
    r: f64,
    r_crater: f64,
    crater_depth_scale: f64,
    f1: f64,
    f2: f64,
    skirt_slope: f64,
) -> f64 {
    if r >= 1.0 {
        (1.0 - r) * clamped_map(f2 - f1, 0.0, 0.1, skirt_slope, 1.0)
    } else {
        radial_shape(r, r_crater, crater_depth_scale)
    }
}

/// [`radial_shape`], and 0 past the cone's reach (TFC's
/// `calculateSimpleRadialShapeNoSkirt`).
fn radial_shape_no_skirt(r: f64, r_crater: f64, crater_depth_scale: f64) -> f64 {
    if r >= 1.0 {
        0.0
    } else {
        radial_shape(r, r_crater, crater_depth_scale)
    }
}

/// A cone cut off flat at the rim (TFC's `calculateTruncatedCone`): 1 inside
/// `r_crater`, hyperbolic flanks out to the reach, then sloping on down.
fn truncated_cone(r: f64, r_crater: f64) -> f64 {
    if r > 1.0 {
        1.0 - r
    } else if r > r_crater {
        hyperbolic_section(map(r, r_crater, 1.0, 0.0, 1.0), 1.0, 1.0)
    } else {
        1.0
    }
}

/// A plain cone, 1 at `r_crater` and 0 at the reach, going on in a straight line either
/// way (TFC's `calculateCone`).
fn cone(r: f64, r_crater: f64) -> f64 {
    map(r, 1.0, r_crater, 0.0, 1.0)
}

/// A bowl, 1 minus the crater's depth at the middle, rising with the radius squared
/// (TFC's `calculateCrater`).
fn crater_shape_at(r: f64, r_crater: f64, crater_depth_scale: f64) -> f64 {
    let crater_depth = r_crater * crater_depth_scale;
    (1.0 - crater_depth) + crater_depth * r * r
}

/// Wraps a diamond angle that has had a little added or taken into `[0, 4)`, once.
fn wrap_angle(a: f64) -> f64 {
    if a >= 4.0 {
        a - 4.0
    } else if a < 0.0 {
        a + 4.0
    } else {
        a
    }
}

/// The shared tail of the two erosion functions: valleys running down the flanks, from
/// the angle round the centre, faded in from `inner0` to `inner1` and out from `outer1`
/// to `outer0`.
fn erosion_from(
    [inner0, inner1, outer1, outer0]: [f64; 4],
    r: f64,
    a: f64,
    ridges: i32,
    noise: f64,
    ridge_scale: f64,
) -> f64 {
    let erosion = 2.0 - noise;
    let fluvial_shape = ((a * 0.5 * f64::from(ridges) % 2.0) - 1.0).abs();
    let easing = if r <= inner1 {
        clamped_map(r, inner0, inner1, 0.0, 1.0)
    } else {
        clamped_map(r, outer0, outer1, 0.0, 1.0)
    };
    (fluvial_shape - 1.0) * erosion * easing * ridge_scale
}

/// Valleys cut down a volcano's flanks, round the cell's centre, between 0 (none) and
/// about -3 (TFC's `calculateCircumferentialErosion`).
///
/// * `cell`: The cell (its angle and hash).
/// * `radii`: Where the valleys fade in and out: `[inner0, inner1, outer1, outer0]`.
/// * `r`: The column's radius.
/// * `min_ridge_count`, `added_ridge_count`: The cell has `min` plus up to `added`
///   ridges, by its hash.
/// * `ridge_warp_noise`: Bends the valleys.
///
/// Returns the erosion.
fn circumferential_erosion(
    cell: &Cell,
    radii: [f64; 4],
    r: f64,
    min_ridge_count: i32,
    added_ridge_count: i32,
    ridge_warp_noise: f64,
) -> f64 {
    let noise = hash_double(cell.noise, 213);
    let ridges = (noise * f64::from(added_ridge_count)) as i32 + min_ridge_count;
    let a = wrap_angle(cell.angle + ridge_warp_noise / f64::from(ridges));
    // Fewer ridges, larger ones.
    let ridge_scale = clamped_map(
        f64::from(ridges),
        f64::from(min_ridge_count),
        f64::from(min_ridge_count + added_ridge_count),
        1.5,
        0.5,
    );
    erosion_from(radii, r, a, ridges, noise, ridge_scale)
}

/// [`circumferential_erosion`] round a point other than the cell's centre, with the
/// angle and ridge count given (TFC's `calculateOffsetCircumferentialErosion`, the same
/// in Crater Lake and Kelimutu).
fn offset_circumferential_erosion(
    radii: [f64; 4],
    r: f64,
    a_in: f64,
    ridges: i32,
    ridge_warp_noise: f64,
    noise_in: f64,
) -> f64 {
    let noise = hash_double(noise_in, 213);
    let a = wrap_angle(a_in + ridge_warp_noise / f64::from(ridges));
    let ridge_scale = clamped_map(f64::from(ridges), 3.0, 10.0, 1.5, 0.5);
    erosion_from(radii, r, a, ridges, noise, ridge_scale)
}

/// A shape as a height: `base` above sea level, plus `shape` times `scale` (TFC's
/// `scaleShape`).
fn scale_shape(shape: f64, base: f64, scale: f64) -> f64 {
    SEA_LEVEL_Y + base + shape * scale
}

/// Java's `(int) Math.round`: to the nearest whole number, halves up.
fn java_round(a: f64) -> i32 {
    (a + 0.5).floor() as i32
}

/// Java's `Math.max`: NaN if either is.
fn java_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// Java's `Math.min`: NaN if either is.
fn java_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volcano::CentredSampler;

    #[test]
    fn a_hyperbolic_section_meets_both_axes() {
        assert!((hyperbolic_section(0.0, 1.0, 1.0) - 1.0).abs() < 1e-12);
        assert!(hyperbolic_section(1.0, 1.0, 1.0).abs() < 1e-12);
        assert!((hyperbolic_section(0.0, 0.3, 0.5) - 0.5).abs() < 1e-12);
        assert!(hyperbolic_section(0.3, 0.3, 0.5).abs() < 1e-12);
    }

    #[test]
    fn a_cone_peaks_at_its_rim_with_a_bowl_inside() {
        let rim = radial_shape(0.1, 0.1, 0.9);
        assert!((rim - 1.0).abs() < 1e-9, "{rim}");
        assert!(radial_shape(0.0, 0.1, 0.9) < rim, "no crater");
        assert!(radial_shape(0.5, 0.1, 0.9) < rim);
        assert!(radial_shape_no_skirt(1.0, 0.1, 0.9).abs() < 1e-12);
        // Past the reach the skirt keeps sloping down, faster near the cell's edge.
        assert!(radial_shape_with_skirt(1.2, 0.1, 0.9, 0.2, 0.25, 2.0) < 0.0);
        assert!(
            radial_shape_with_skirt(1.2, 0.1, 0.9, 0.2, 0.2, 2.0)
                < radial_shape_with_skirt(1.2, 0.1, 0.9, 0.2, 0.5, 2.0)
        );
    }

    #[test]
    fn a_truncated_cone_is_flat_on_top() {
        assert_eq!(truncated_cone(0.0, 0.1), 1.0);
        assert_eq!(truncated_cone(0.1, 0.1), 1.0);
        assert!(truncated_cone(0.5, 0.1) < 1.0);
        assert!((truncated_cone(1.5, 0.1) + 0.5).abs() < 1e-12);
    }

    #[test]
    fn angles_wrap_once_into_range() {
        assert_eq!(wrap_angle(4.5), 0.5);
        assert_eq!(wrap_angle(-0.5), 3.5);
        assert_eq!(wrap_angle(2.0), 2.0);
    }

    #[test]
    fn javas_max_and_min_keep_nan() {
        assert!(java_max(f64::NAN, 1.0).is_nan());
        assert!(java_min(1.0, f64::NAN).is_nan());
        assert_eq!(java_max(1.0, 2.0), 2.0);
        assert_eq!(java_min(1.0, 2.0), 1.0);
    }

    #[test]
    fn erosion_cuts_down_and_never_raises() {
        let cell = Cell {
            x: 0.0,
            z: 0.0,
            grid_x: 0,
            grid_z: 0,
            neighbour_x: 0.0,
            neighbour_z: 0.0,
            f1: 0.1,
            f2: 0.3,
            noise: 0.37,
            angle: 1.3,
        };
        for i in 0..100 {
            let r = i as f64 / 100.0;
            let e = circumferential_erosion(&cell, [0.1, 0.2, 0.9, 1.0], r, 3, 12, 0.2);
            assert!((-3.1..=0.0).contains(&e), "{e} at {r}");
        }
        // Faded out at the crater and the cone's reach.
        assert_eq!(
            circumferential_erosion(&cell, [0.1, 0.2, 0.9, 1.0], 0.05, 3, 12, 0.2),
            0.0
        );
    }

    /// Heights printed by TFC's own `VolcanoVariants` (compiled from its source, with the
    /// surface building cut out, against Minecraft 1.21.1's `Mth`) for seed 42, the
    /// stratovolcano cells of a volcanic mountains world (base 12, scale 200), on ground
    /// at 70 and, to bend the footprint, under the sea at 40. Every variant is picked as
    /// TFC picks it; heights agree to a hundred-thousandth of a block (the simplex noise
    /// differs from Java's FastNoiseLite in a float's last bit).
    #[test]
    fn heights_match_tfcs() {
        use super::super::Stratovolcanoes;
        use VolcanoVariant::*;
        let volcanoes = Stratovolcanoes::new(42);
        let shapes = VolcanoShapes::new(42);
        // (x, z, ground, variant, height, land, fluid)
        let cases = [
            (
                -15780,
                -15913,
                70.0,
                Fuji,
                208.8180497572481,
                208.8180497572481,
                0.0,
            ),
            (
                -15738,
                -15866,
                40.0,
                Fuji,
                147.37061305715997,
                147.37061305715997,
                0.0,
            ),
            (
                -15673,
                -15836,
                70.0,
                Fuji,
                78.61758169601438,
                78.61758169601438,
                0.0,
            ),
            (
                -15673,
                -15836,
                40.0,
                Fuji,
                82.79050140965808,
                82.79050140965808,
                0.0,
            ),
            (
                -16033,
                -15095,
                70.0,
                CraterLake,
                115.0,
                101.17402623806807,
                115.0,
            ),
            (
                -15991,
                -15048,
                40.0,
                CraterLake,
                124.57208489443832,
                124.57208489443832,
                115.0,
            ),
            (
                -15926,
                -15018,
                70.0,
                CraterLake,
                107.04769678273823,
                107.04769678273823,
                0.0,
            ),
            (
                -15926,
                -15018,
                40.0,
                CraterLake,
                107.04139230763437,
                107.04139230763437,
                0.0,
            ),
            (
                -16166,
                -4024,
                70.0,
                Tahoma,
                237.34499784210487,
                237.34499784210487,
                0.0,
            ),
            (
                -16124,
                -3977,
                40.0,
                Tahoma,
                164.96525903719814,
                164.96525903719814,
                0.0,
            ),
            (
                -16059,
                -3947,
                70.0,
                Tahoma,
                112.265364227618,
                112.265364227618,
                0.0,
            ),
            (
                -16059,
                -3947,
                40.0,
                Tahoma,
                113.57836311270638,
                113.57836311270638,
                0.0,
            ),
            (
                -15975,
                -14244,
                70.0,
                Batholith,
                105.80200205193673,
                105.80200205193673,
                0.0,
            ),
            (-15933, -14197, 40.0, Batholith, 40.0, 40.0, 0.0),
            (-16138, -14077, 70.0, Batholith, 70.0, 70.0, 0.0),
            (
                -16047,
                -13026,
                70.0,
                Kelimutu,
                191.19758162341992,
                191.19758162341992,
                0.0,
            ),
            (
                -16005,
                -12979,
                40.0,
                Kelimutu,
                162.70072252723338,
                162.70072252723338,
                0.0,
            ),
            (
                -15940,
                -12949,
                70.0,
                Kelimutu,
                119.71038810896913,
                119.71038810896913,
                0.0,
            ),
        ];
        for (x, z, ground, variant, height, land, fluid) in cases {
            let cell = volcanoes.cells().cell(f64::from(x), f64::from(z));
            assert_eq!(volcanoes.variant(&cell), Some(variant), "at ({x}, {z})");
            let column = VolcanoColumn {
                height_in: ground,
                x,
                z,
                max_diameter: volcanoes.max_diameter(&cell),
                scale_height: 200.0,
                base_height: 12.0,
                cell: &cell,
            };
            for (name, got, want) in [
                ("height", shapes.height(variant, &column), height),
                ("land", shapes.land_height(variant, &column), land),
                ("fluid", shapes.fluid_height(variant, &column), fluid),
            ] {
                assert!(
                    (got - want).abs() < 1e-5,
                    "{variant:?} {name} at ({x}, {z}) on {ground}: {got}, TFC {want}"
                );
            }
        }
    }

    #[test]
    fn a_crater_lakes_water_stands_above_its_floor() {
        // Inside the rim the land is the lake bed; the water is a fifth of the scale up.
        let volcanoes = super::super::Stratovolcanoes::new(42);
        let shapes = VolcanoShapes::new(42);
        let (x, z) = (-16033, -15095);
        let cell = volcanoes.cells().cell(f64::from(x), f64::from(z));
        let column = VolcanoColumn {
            height_in: 70.0,
            x,
            z,
            max_diameter: volcanoes.max_diameter(&cell),
            scale_height: 200.0,
            base_height: 12.0,
            cell: &cell,
        };
        let water = shapes.fluid_height(VolcanoVariant::CraterLake, &column);
        assert_eq!(water, SEA_LEVEL_Y + 12.0 + 0.2 * 200.0);
        assert!(shapes.land_height(VolcanoVariant::CraterLake, &column) < water);
        // Other variants hold no water.
        assert_eq!(shapes.fluid_height(VolcanoVariant::Fuji, &column), 0.0);
    }
}
