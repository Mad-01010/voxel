//! Task 14: temperature, rainfall, and seasonal rainfall swing.
//!
//! No searches this time: every point is computed on its own from noise and values earlier
//! tasks left on it. The ingredients:
//!
//! - **Bands.** Base temperature is a triangle wave along z (cold and hot "poles" every 20 km);
//!   base rainfall is one along x. Noise on top breaks up the straight lines. See
//!   [`ClimateNoise`](super::ClimateNoise).
//! - **The ocean's influence.** Near the sea, temperature is pulled towards a mild 5 °C and
//!   rainfall is pushed up; inland keeps its band values. How hard the coast is pulled varies
//!   with a slow noise, so some coasts are unusually hot or cold (like warm or cold currents).
//! - **Continentality.** `distance_to_west_coast` (plus noise) becomes rainfall variance: wet
//!   winters on western coasts, wet summers deep inland. It fades to 0 near plate edges, where
//!   the west-coast value can't be trusted.
//!
//! From TFC's `AnnotateClimate`. Unit conversions: TFC's distance to edge and (on land)
//! distance to ocean are ours minus 1.

use super::{Region, RegionGenerator};
use crate::maths::{clamped_map, lerp};
use crate::noise::Noise2D;

use super::Point;

/// One point's climate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Climate {
    pub temperature: f32,
    pub rainfall: f32,
    pub rainfall_variance: f32,
}

/// Computes the climate at grid position `(gx, gz)`. A straight port of TFC; do it all in `f32`
/// (cast the noise results with `as f32`), with `noise = generator.climate()`.
///
/// ```text
/// temperature = noise.temperature(gx, gz)
/// rainfall    = noise.rainfall(gx, gz)
///
/// // How "inland" the point is, 0..=1. Ocean: 0.
/// bias = if land:
///            min(clamped_map(tfc_edge,  2, 6, 0, 1),
///                clamped_map(tfc_ocean, 2, 6, 0, 1))
///        else 0
///     where tfc_edge = distance_to_edge - 1, tfc_ocean = distance_to_ocean - 1
///
/// variance = clamped_map(distance_to_west_coast + noise.rainfall_variance(gx, gz), 0, 80, -1, 1)
///
/// // Where the coast would pull each value: inland (bias 1) keeps it, the coast (bias 0) gets
/// // 5 degrees and +350 rain (capped at 500).
/// target_temperature = lerp(bias, 5, temperature)
/// target_rainfall    = lerp(bias, min(rainfall + 350, 500), rainfall)
///
/// // How far to actually move towards the target, from a slow noise.
/// temp_delta = clamped_map(noise.oceanic_influence(gx, gz), -0.8, 0.9, -0.07, 0.23)
/// old_temperature = temperature
/// temperature = lerp(temp_delta, old_temperature, target_temperature)
///
/// // Rain moves more where the temperature rose more.
/// rain_delta = clamped_map(temperature - old_temperature, -2, 2, 0, 0.25)
/// rainfall = clamp(lerp(rain_delta, rainfall, target_rainfall), 0, 500)
///
/// // Fade variance out near plate edges.
/// edge_scale = clamped_map(tfc_edge, 0, 12, 1, 0)
/// variance = clamp(lerp(edge_scale, variance, 0), -1, 1)
/// ```
///
/// Note `temp_delta` can be slightly negative: those coasts get pushed *away* from mild,
/// which is how TFC gets the occasional unusually harsh coastline.
pub fn climate_at(generator: &RegionGenerator, gx: i32, gz: i32, point: &Point) -> Climate {
    let noise = generator.climate();
    let (x, z) = (gx as f64, gz as f64);

    let mut temperature = noise.temperature.get(x, z) as f32;
    let mut rainfall = noise.rainfall.get(x, z) as f32;

    let tfc_edge = point.distance_to_edge as f32 - 1.0;
    let tfc_ocean = point.distance_to_ocean as f32 - 1.0;

    let bias = if point.is_land() {
        clamped_map(tfc_edge, 2.0, 6.0, 0.0, 1.0).min(clamped_map(tfc_ocean, 2.0, 6.0, 0.0, 1.0))
    } else {
        0.0
    };

    let mut variance = clamped_map(
        point.distance_to_west_coast as f32 + noise.rainfall_variance.get(x, z) as f32,
        0.0,
        80.0,
        -1.0,
        1.0,
    );

    let target_temperature = lerp(bias, 5.0, temperature);
    let target_rainfall = lerp(bias, (rainfall + 350.0).min(500.0), rainfall);

    let temp_delta = clamped_map(
        noise.oceanic_influence.get(x, z) as f32,
        -0.8,
        0.9,
        -0.07,
        0.23,
    );
    let old_temperature = temperature;
    temperature = lerp(temp_delta, old_temperature, target_temperature);

    let rain_delta = clamped_map(temperature - old_temperature, -2.0, 2.0, 0.0, 0.25);
    rainfall = lerp(rain_delta, rainfall, target_rainfall).clamp(0.0, 500.0);

    let edge_scale = clamped_map(tfc_edge, 0.0, 12.0, 1.0, 0.0);
    variance = lerp(edge_scale, variance, 0.0).clamp(-1.0, 1.0);

    Climate {
        temperature,
        rainfall,
        rainfall_variance: variance,
    }
}

/// Sets `temperature`, `rainfall` and `rainfall_variance` on every point from [`climate_at`].
pub fn apply(generator: &RegionGenerator, region: &mut Region) {
    let positions: Vec<(i32, i32)> = region.iter().map(|(x, z, _)| (x, z)).collect();
    for (gx, gz) in positions {
        let climate = climate_at(generator, gx, gz, region.at(gx, gz).unwrap());
        let p = region.at_mut(gx, gz).unwrap();
        p.temperature = climate.temperature;
        p.rainfall = climate.rainfall;
        p.rainfall_variance = climate.rainfall_variance;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::maths::triangle;
    use crate::region::{Task, Terrain, units};

    fn snapshots() -> (RegionGenerator, Vec<Region>) {
        let generator = RegionGenerator::new(1337);
        // Spread out along z, so we cross both hot and cold bands.
        let regions = (0..8)
            .map(|i| {
                generator.snapshot(
                    generator.sample_cell(i * 37, i * 120 - 480),
                    Task::AnnotateClimate,
                )
            })
            .collect();
        (generator, regions)
    }

    #[test]
    fn apply_matches_climate_at() {
        let (generator, regions) = snapshots();
        for region in regions.iter().take(2) {
            for (gx, gz, p) in region.iter() {
                let c = climate_at(&generator, gx, gz, p);
                assert_eq!(
                    (p.temperature, p.rainfall, p.rainfall_variance),
                    (c.temperature, c.rainfall, c.rainfall_variance),
                    "({gx}, {gz})"
                );
            }
        }
    }

    #[test]
    fn values_stay_in_range() {
        let (_, regions) = snapshots();
        for region in regions {
            for (gx, gz, p) in region.iter() {
                assert!(
                    (0.0..=500.0).contains(&p.rainfall),
                    "rain {} at ({gx}, {gz})",
                    p.rainfall
                );
                assert!((-1.0..=1.0).contains(&p.rainfall_variance));
                assert!(
                    (-35.0..=45.0).contains(&p.temperature),
                    "temp {} at ({gx}, {gz})",
                    p.temperature
                );
            }
        }
    }

    #[test]
    fn temperature_follows_the_bands() {
        // Within ~10 degrees of the plain band value everywhere (noise is +/-3, and the ocean
        // pulls at most 23% of the way towards 5 degrees, or pushes 7% away).
        let frequency =
            units::GRID_WIDTH_IN_BLOCKS as f64 / (2.0 * units::TEMPERATURE_SCALE_IN_BLOCKS);
        let (_, regions) = snapshots();
        let (mut cold, mut hot) = (false, false);
        for region in regions {
            for (_, gz, p) in region.iter() {
                let band = 5.0 + 25.0 * triangle(frequency, gz as f64) as f32;
                assert!(
                    (p.temperature - band).abs() < 10.0,
                    "{} vs band {band}",
                    p.temperature
                );
                cold |= p.temperature < -5.0;
                hot |= p.temperature > 20.0;
            }
        }
        assert!(cold && hot, "expected both cold and hot regions");
    }

    #[test]
    fn variance_vanishes_at_plate_edges() {
        let (_, regions) = snapshots();
        for region in regions {
            for (_, _, p) in region.iter().filter(|(_, _, p)| p.distance_to_edge == 1) {
                assert_eq!(p.rainfall_variance, 0.0);
            }
        }
    }

    #[test]
    fn coasts_are_wetter_than_the_band_alone() {
        // On land right at the coast, rain can only be pulled up towards rainfall + 350, never down
        // below the band value... unless the temperature dropped (rain_delta is 0 then).
        let (generator, regions) = snapshots();
        for region in regions {
            for (gx, gz, p) in region
                .iter()
                .filter(|(_, _, p)| p.terrain == Terrain::Land && p.distance_to_ocean <= 3)
            {
                let band = (generator.climate().rainfall.get(gx as f64, gz as f64) as f32)
                    .clamp(0.0, 500.0);
                assert!(
                    p.rainfall >= band - 1e-3,
                    "coast at ({gx}, {gz}) got drier: {} < {band}",
                    p.rainfall
                );
            }
        }
    }
}
