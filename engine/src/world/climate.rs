//! The weather: how warm it is and whether it rains, now and at a place. A port of TFC's
//! `OverworldClimateModel`, with the sun's height from its `SolarCalculator`.
//!
//! Worldgen gives each column a year's averages ([`ColumnClimate`]). This works out how far from
//! them a moment is:
//!
//! - **Temperature** swings over the year (up to 18 °C either way at the poles, not at all at
//!   the equators), over the day (about 1 °C), and at random from day to day (up to 3 °C). It's
//!   colder higher up, and underground the swings die away.
//! - **Rain** comes once in every 66 000 ticks (under 3 days) for 12 000 to 24 000, at the same
//!   time everywhere. Whether it reaches a place, and how hard, depends on how wet the place is
//!   at that time of year: in a desert hardly any of it falls.
//!
//! Nothing is kept between calls, and nothing is saved: the weather at a moment is worked out
//! from the world's seed and the calendar alone.
//!
//! Wind is TFC's `getWind` without its prevailing winds over the sea (which only biomes
//! tagged for them get: the weather doesn't know about biomes).
//!
//! Not ported: thunder and morning fog. (Snow lying and water freezing are
//! `super::weathering`.) Plants and leaves don't turn the seasons round in the
//! southern hemisphere, though the temperature here does.
//!
//! Pure: must not depend on chunks, meshing or rendering. Heights are TFC's y, as in worldgen.

use std::f32::consts::{FRAC_PI_2, TAU};

use worldgen::{rng::Xoroshiro, soil_surface::temperature_at, surface::ColumnClimate};

use crate::world::calendar::{Calendar, TICKS_IN_DAY};

/// How far the poles are from the equators, in blocks (TFC's `temperature_scale`).
const TEMPERATURE_SCALE: f32 = 20_000.0;
/// Sea level (TFC's y).
const SEA_LEVEL: f32 = 63.0;
/// The most a month is warmer or colder than the year's average, °C: at the poles.
const SEASONAL_SWING: f32 = 18.0;
/// Rainfall at which all the rain there is falls, mm (TFC's `MAX_AVERAGE_RAINFALL`).
const MAX_RAINFALL: f32 = 500.0;

/// How long each stretch of time with one spell of rain in it is, in calendar ticks.
const RAIN_SEGMENT: i64 = 66_000;
/// The shortest and longest spells of rain, in calendar ticks.
const RAIN_LENGTH: (u32, u32) = (12_000, 24_000);
/// TFC's salts: what keeps its random numbers for different things apart.
const RAIN_LENGTH_SALT: u64 = 8_917_234_598_231_321;
const RAIN_INTENSITY_SALT: u64 = 9_797_234_798_136_713;
const WIND_SALT: u64 = 129_341_623_413;
const DAILY_TEMPERATURE_SALT: u64 = 1_986_239_412_341;
const CLIMATE_SALT: u64 = 719_283_741_234;

/// What's falling from the sky.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precipitation {
    /// Nothing.
    None,
    /// Rain: it's over 0 °C.
    Rain,
    /// Snow.
    Snow,
}

/// The weather of one world.
#[derive(Clone, Copy, Debug)]
pub struct Weather {
    /// TFC's `climateSeed`.
    seed: u64,
}

/// Minecraft's `LinearCongruentialGenerator.next`: mixes a number into a seed.
fn mix(seed: u64, with: u64) -> u64 {
    seed.wrapping_mul(
        seed.wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407),
    )
    .wrapping_add(with)
}

/// TFC's `Helpers.triangle`: a wave with straight sides.
///
/// * `amplitude`: How far it goes either side of `midpoint`.
/// * `midpoint`: Its middle, where it is at 0 (going up).
/// * `turns`: How many waves along it is.
fn triangle(amplitude: f32, midpoint: f32, turns: f32) -> f32 {
    midpoint + amplitude * ((4.0 * turns + 1.0 - 4.0 * (turns + 0.75).floor()).abs() - 1.0)
}

/// Minecraft's `Mth.sin`: looked up in a table of 65 536 steps round the circle.
fn table_sin(angle: f32) -> f32 {
    let step = (angle * 10430.378) as i32 & 0xffff;
    (f64::from(step) * std::f64::consts::TAU / 65536.0).sin() as f32
}

/// Minecraft's `Mth.clampedMap`.
fn clamped_map(value: f32, from: (f32, f32), to: (f32, f32)) -> f32 {
    let t = ((value - from.0) / (from.1 - from.0)).clamp(0.0, 1.0);
    to.0 + t * (to.1 - to.0)
}

/// How far round the world a row of blocks is, from -1 (the south pole) to 1 (the north): 0 at
/// the equators. Going south from z = 0 you cross an equator, the south pole, and so on back
/// round.
///
/// * `z`: The row, in world blocks.
fn northness(z: i32) -> f32 {
    let turns = (z as f32 - TEMPERATURE_SCALE / 2.0) / (4.0 * TEMPERATURE_SCALE);
    -triangle(1.0, 0.0, turns)
}

/// The angle between the sun and straight up, in radians (TFC's `getSunPosition`).
///
/// * `z`: The row of blocks it's seen from.
/// * `year`, `day`: How far through the year and the day it is, 0 to 1.
fn sun_zenith(z: i32, year: f32, day: f32) -> f32 {
    let latitude = f64::from(FRAC_PI_2 * northness(z));
    // How far north the sun is overhead: 23.44° in June.
    let declination = f64::from(23.44f32.to_radians() * table_sin(TAU * (284.0 / 365.0 + year)));
    let hour = f64::from(TAU * (0.5 - day));
    let cosine =
        latitude.sin() * declination.sin() + latitude.cos() * declination.cos() * hour.cos();
    cosine.clamp(-1.0, 1.0).acos() as f32
}

/// How warm the time of day makes it, from -1 at midnight to 1 at noon, by how high the sun is
/// (TFC's `getSunBasedDayTime` and what `calculateDailyTemperature` does with it).
///
/// * `z`, `year`, `day`: As [`sun_zenith`]'s.
fn warmth_of_day(z: i32, year: f32, day: f32) -> f32 {
    let zenith = sun_zenith(z, year, day);
    let at = |day| sun_zenith(z, year, day);
    // Minecraft's time of day, in ticks: 0 is sunrise, 6000 noon, 18 000 midnight.
    let ticks = if day < 0.5 {
        if zenith > FRAC_PI_2 {
            clamped_map(zenith, (at(0.0), FRAC_PI_2), (18_000.0, 24_000.0))
        } else {
            clamped_map(zenith, (FRAC_PI_2, at(0.5)), (0.0, 6_000.0))
        }
    } else if zenith < FRAC_PI_2 {
        clamped_map(zenith, (at(0.5), FRAC_PI_2), (6_000.0, 12_000.0))
    } else {
        clamped_map(zenith, (FRAC_PI_2, at(1.0)), (12_000.0, 18_000.0))
    };
    // TFC takes 0 for midnight here, where Minecraft's 0 is sunrise: so its days are warmest at
    // sunset. Kept.
    let fraction = ticks.trunc() / 24_000.0;
    if fraction < 0.5 {
        4.0 * fraction - 1.0
    } else {
        3.0 - 4.0 * fraction
    }
}

impl Weather {
    /// The weather of a world.
    ///
    /// * `world_seed`: The world's seed.
    pub fn new(world_seed: u32) -> Self {
        Self {
            seed: mix(u64::from(world_seed), CLIMATE_SALT),
        }
    }

    /// TFC's `seededRandom`.
    ///
    /// * `number`: Which day or stretch of time it's for.
    /// * `salt`: What it's for.
    fn random(&self, number: i64, salt: u64) -> Xoroshiro {
        Xoroshiro::from_state(mix(number as u64, self.seed), salt)
    }

    /// The wind at a place: which way it blows along x and z, as long as it is strong
    /// (1 is 115 km/h, the most there can be). A new one each day, stronger on a rainy one
    /// and the higher up it's felt; still air well below the sea (TFC's `getWind`).
    ///
    /// * `column`: The place's climate.
    /// * `y`: Its height (TFC's y).
    /// * `calendar`: The time.
    pub fn wind(&self, column: &ColumnClimate, y: i32, calendar: &Calendar) -> [f32; 2] {
        if (y as f32) < SEA_LEVEL - 6.0 {
            return [0.0, 0.0];
        }
        let mut random = self.random(calendar.total_days() as i64, WIND_SALT);
        let raining = self.rain_intensity(column, calendar) > 0.0;
        let mut intensity = gaussian(&mut random) * 0.3 + 0.45;
        intensity *= if raining { 0.35 } else { 0.25 };
        // A fat tail: past a gentle breeze, any strength at all.
        if intensity > 0.23 {
            intensity = random.next_f32() * 0.75 + 0.25;
        }
        intensity += clamped_map(y as f32, (SEA_LEVEL, SEA_LEVEL + 128.0), (0.0, 0.25));
        let intensity = intensity.clamp(0.0, 1.0);
        let angle = random.next_f32() * std::f32::consts::TAU;
        [angle.cos() * intensity, angle.sin() * intensity]
    }

    /// How hard it's raining, where all the rain falls: 0 to 1, or -1 when there's none
    /// anywhere (TFC's `getRain`). It builds up to the middle of a spell and dies away again.
    ///
    /// * `calendar`: The time.
    fn rain(&self, calendar: &Calendar) -> f32 {
        let now = calendar.ticks() as i64;
        let segment = now.div_euclid(RAIN_SEGMENT);
        // How long a stretch's spell of rain is, and how far along one it starts if it has `room`.
        let spell = |segment: i64| {
            let mut random = self.random(segment, RAIN_LENGTH_SALT);
            let (least, most) = RAIN_LENGTH;
            let length = i64::from(least + random.below(most - least + 1));
            let along = random.next_f32();
            (length, move |room: i64| (along * room as f32) as i64)
        };
        // TFC means to keep 12 000 ticks between one spell and the next.
        let (next_length, next_start) = spell(segment + 1);
        let next_start = next_start(RAIN_SEGMENT - 12_000 - next_length);
        let boundary = (12_000 - next_start).min(0);
        let (length, start) = spell(segment);
        let start = segment * RAIN_SEGMENT + start(RAIN_SEGMENT - boundary - next_length);
        if now < start || now > start + length {
            return -1.0;
        }
        let intensity = self.random(segment, RAIN_INTENSITY_SALT).next_f32();
        let half = length / 2;
        let from_middle = (start + half - now).abs() as f32 / half as f32;
        0.5 * (intensity + (1.0 - from_middle))
    }

    /// How hard rain or snow is falling at a place, up to 1: none if it isn't over 0 (TFC's
    /// `WeatherHelpers.calculateRealRainIntensity`).
    ///
    /// * `column`: The place's climate.
    /// * `calendar`: The time.
    pub fn rain_intensity(&self, column: &ColumnClimate, calendar: &Calendar) -> f32 {
        let dryness = clamped_map(rainfall(column, calendar), (0.0, MAX_RAINFALL), (1.0, 0.0));
        self.rain(calendar) - dryness
    }

    /// The temperature at a place, °C (TFC's `getInstantTemperature`).
    ///
    /// * `column`: The place's climate.
    /// * `y`: Its height (TFC's y).
    /// * `z`: Its row, in world blocks.
    /// * `calendar`: The time.
    pub fn temperature(&self, column: &ColumnClimate, y: i32, z: i32, calendar: &Calendar) -> f32 {
        let average = temperature_at(y, column.temperature);
        if y <= 0 {
            return average; // the year doesn't reach this deep
        }
        let month = calendar.warmth_of_year() * SEASONAL_SWING * northness(z);
        let mut random = self.random(calendar.total_days() as i64, DAILY_TEMPERATURE_SALT);
        let chance = random.next_f32() - random.next_f32();
        let warmth = warmth_of_day(z, calendar.fraction_of_year(), calendar.fraction_of_day());
        let day = (chance + 0.3 * warmth) * 3.0;
        // Underground the day's swing goes first, then the year's. (TFC's average doesn't go up
        // below the sea: `temperature_at` leaves it alone there too.)
        let near = (y as f32 / SEA_LEVEL).min(1.0);
        average + near * month + (near * 3.0 - 2.0).clamp(0.0, 1.0) * day
    }

    /// What's falling at a place.
    ///
    /// * `column`, `y`, `z`, `calendar`: As [`Weather::temperature`]'s.
    pub fn precipitation(
        &self,
        column: &ColumnClimate,
        y: i32,
        z: i32,
        calendar: &Calendar,
    ) -> Precipitation {
        if self.rain_intensity(column, calendar) <= 0.0 {
            Precipitation::None
        } else if self.temperature(column, y, z, calendar) > 0.0 {
            Precipitation::Rain
        } else {
            Precipitation::Snow
        }
    }
}

/// The rainfall at a place at this time of year, mm (TFC's `getInstantRainfall`): its average,
/// shifted towards summer or winter by how seasonal its rain is.
///
/// * `column`: The place's climate.
/// * `calendar`: The time.
pub fn rainfall(column: &ColumnClimate, calendar: &Calendar) -> f32 {
    if column.rain_variance == 0.0 {
        return column.rainfall;
    }
    let swing = column.rain_variance * column.rainfall;
    triangle(swing, column.rainfall, calendar.fraction_of_year() + 0.75)
}

const _: () = assert!(
    TICKS_IN_DAY == 24_000,
    "Minecraft's and TFC's days are as long"
);

/// A number from the normal distribution round 0 with a spread of 1, as Java's
/// `nextGaussian` draws it (Marsaglia's polar method).
///
/// * `random`: Where the numbers come from.
fn gaussian(random: &mut Xoroshiro) -> f32 {
    // Java's `nextDouble`: the top 53 bits.
    let mut next = || (random.next_long() >> 11) as f64 * (1.0 / (1u64 << 53) as f64);
    loop {
        let (x, y) = (2.0 * next() - 1.0, 2.0 * next() - 1.0);
        let square = x * x + y * y;
        if square < 1.0 && square != 0.0 {
            return (x * (-2.0 * square.ln() / square).sqrt()) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = TICKS_IN_DAY;

    fn column(temperature: f32, rainfall: f32, rain_variance: f32) -> ColumnClimate {
        ColumnClimate {
            temperature,
            rainfall,
            rain_variance,
            base_groundwater: 0.0,
        }
    }

    /// From TFC's own `OverworldClimateModel`, `SolarCalculator` and `WeatherHelpers`, compiled
    /// with Minecraft's classes, for seed 42. (20 000 were compared: all the same.)
    /// Ticks, y, z, average temperature, rain variance, average rainfall, then the temperature,
    /// rainfall and intensity of the rain.
    #[rustfmt::skip]
    #[allow(clippy::type_complexity)]
    const TFCS: &[(u64, i32, i32, f32, f32, f32, f32, f32, f32)] = &[
        (2017185, 187, -32643, 1.6131191, -0.7187264, 482.83435, -13.8850155, 657.0611, 0.6247678),
        (3127929, 61, 14782, -12.620108, 0.70912075, 20.961464, -15.161509, 27.3595, -0.6501217),
        (6563630, 175, 5352, 12.247295, 0.46447992, 433.28937, -8.744385, 353.7555, 0.226964),
        (4390567, 112, -54234, -1.3078423, 0.7985141, 48.729538, 4.5504456, 24.50684, -0.5385039),
        (1960867, 316, -11324, 29.78572, 0.8109925, 121.29682, 3.7231948, 81.527176, -0.21611214),
        (3055882, 85, -36986, 7.8338165, 0.8568622, 0.6943643, 0.4963343, 0.8760402, -0.5567789),
        (148601, 112, -14734, 10.298679, 0.06378436, 177.53563, -10.0209675, 169.13309, -0.13338536),
        (6534613, 19, -33445, 3.2060108, 0.645386, 296.78812, 3.6853342, 230.7414, -1.5385172),
        (639872, 45, 19520, -21.282364, 0.6199658, 88.01535, -22.309807, 94.06617, -0.26469707),
        (4948018, 11, -52388, -8.249403, -0.4541149, 165.95688, -6.6335654, 196.83261, 0.1186533),
        (5607880, -57, -4434, 30.116306, 0.03493154, 305.3685, 16.653347, 313.21838, -1.3735633),
    ];

    #[test]
    fn the_weather_matches_tfcs() {
        let weather = Weather::new(42);
        for &(ticks, y, z, average, variance, rain, temperature, rain_now, intensity) in TFCS {
            let calendar = Calendar::at(ticks);
            let column = column(average, rain, variance);
            let ours = weather.temperature(&column, y, z, &calendar);
            assert!(
                (ours - temperature).abs() < 2e-3,
                "{ticks}: {ours}, {temperature}"
            );
            let ours = rainfall(&column, &calendar);
            assert!(
                (ours - rain_now).abs() < 1e-3,
                "{ticks}: {ours}, {rain_now}"
            );
            let ours = weather.rain_intensity(&column, &calendar);
            assert!(
                (ours - intensity).abs() < 1e-5,
                "{ticks}: {ours}, {intensity}"
            );
        }
    }

    #[test]
    fn summer_is_warm_in_the_north_and_cold_in_the_south() {
        let weather = Weather::new(42);
        let mild = column(5.0, 250.0, 0.0);
        // The month's average at noon, over its 8 days.
        let month = |month: u64, z| {
            let days = (0..8).map(|day| Calendar::at((month * 8 + day) * DAY + DAY / 2));
            days.map(|c| weather.temperature(&mild, 64, z, &c))
                .sum::<f32>()
                / 8.0
        };
        assert!(month(6, -10_000) > 18.0, "July near the north pole");
        assert!(month(0, -10_000) < -8.0, "January near the north pole");
        assert!(month(6, 30_000) < -8.0, "July near the south pole");
        let equator = month(6, 10_000) - month(0, 10_000);
        assert!(equator.abs() < 3.0, "no seasons at the equator: {equator}");
    }

    #[test]
    fn deep_underground_the_seasons_do_not_reach() {
        let weather = Weather::new(42);
        let mild = column(5.0, 250.0, 0.0);
        let at = |y, ticks| weather.temperature(&mild, y, -10_000, &Calendar::at(ticks));
        assert_eq!(at(-20, 0), at(-20, 48 * DAY));
        assert_eq!(at(-64, 0), 15.0, "the lava's heat");
        assert!((at(63, 0) - at(63, 48 * DAY)).abs() > 25.0);
    }

    #[test]
    fn it_rains_more_where_it_is_wet_and_not_at_all_where_it_is_dry() {
        let weather = Weather::new(42);
        let share = |rain: f32| {
            let column = column(15.0, rain, 0.0);
            let raining = (0..2000).filter(|i| {
                let calendar = Calendar::at(i * 1000);
                weather.precipitation(&column, 70, 0, &calendar) == Precipitation::Rain
            });
            raining.count() as f32 / 2000.0
        };
        let shares = [0.0, 100.0, 250.0, 400.0, 500.0].map(share);
        assert_eq!(shares[0], 0.0);
        assert!(shares.is_sorted(), "{shares:?}");
        assert!((0.2..0.35).contains(&shares[4]), "{shares:?}");
    }

    #[test]
    fn what_falls_below_freezing_is_snow() {
        let weather = Weather::new(42);
        let raining = (0..)
            .map(|i| Calendar::at(i * 500))
            .find(|c| weather.rain(c) > 0.5)
            .unwrap();
        let fall = |temperature| {
            weather.precipitation(&column(temperature, 500.0, 0.0), 64, 10_000, &raining)
        };
        assert_eq!(fall(20.0), Precipitation::Rain);
        assert_eq!(fall(-20.0), Precipitation::Snow);
    }

    /// Compares with a file of TFC's answers (see `TFCS`).
    #[test]
    #[ignore = "needs a file made outside the repository"]
    fn many_moments_match_tfcs() {
        let file = std::fs::read_to_string(std::env::var("WEATHER").unwrap()).unwrap();
        let weather = Weather::new(42);
        let mut worst = [0.0f32; 4];
        for line in file.lines() {
            let n: Vec<f32> = line.split(' ').map(|n| n.parse().unwrap()).collect();
            let ticks = line.split(' ').next().unwrap().parse().unwrap();
            let calendar = Calendar::at(ticks);
            let column = column(n[3], n[5], n[4]);
            let ours = [
                weather.temperature(&column, n[1] as i32, n[2] as i32, &calendar),
                rainfall(&column, &calendar),
                weather.rain(&calendar),
                weather.rain_intensity(&column, &calendar),
            ];
            for i in 0..4 {
                let off = (ours[i] - n[6 + i]).abs();
                if off > worst[i] {
                    worst[i] = off;
                    println!("{i}: {} against {} in {line}", ours[i], n[6 + i]);
                }
            }
        }
        println!("worst: {worst:?}");
    }

    #[test]
    fn the_wind_is_new_each_day_and_stills_below_the_sea() {
        let weather = Weather::new(3);
        let mut calendar = Calendar::new(60);
        let mut days = Vec::new();
        for _ in 0..50 {
            let [x, z] = weather.wind(&ColumnClimate::MILD, 100, &calendar);
            assert!(x.hypot(z) <= 1.0001);
            assert_eq!(weather.wind(&ColumnClimate::MILD, 40, &calendar), [0.0; 2]);
            days.push([x, z]);
            calendar.skip_days(1);
        }
        assert!(days.windows(2).all(|pair| pair[0] != pair[1]));
    }
}
