//! The weather round the player: how far the sky has clouded over, and where rain or snow is
//! falling near enough to see. Ports what TFC's `ClimateRenderCache` keeps and the choosing half
//! of its `LevelRendererExtension.renderSnowAndRain`; the drawing half is
//! [`crate::render::precipitation`].
//!
//! Must not depend on the renderer: it makes a [`WeatherSnapshot`].

use worldgen::surface::ColumnClimate;

use crate::world::{
    World,
    calendar::Calendar,
    climate::{Precipitation, Weather, rainfall},
    snapshot::{FallingColumn, WeatherSnapshot},
};

/// How far engine y is above TFC's y: engine y 0 is TFC y -64.
const TFC_Y_OFFSET: i32 = 64;
/// How much the sky clouds over or clears in a game tick (TFC's, so 5 seconds in all).
const CHANGE_PER_TICK: f32 = 0.01;
/// How far off rain is drawn, in blocks, at its lightest and its heaviest.
const RADIUS: (f32, f32) = (5.0, 15.0);

/// The weather where the player is.
pub struct LocalWeather {
    /// The world's weather.
    weather: Weather,
    /// How far it's clouded over, 0 to 1. `None` until it's first worked out: a game starts in
    /// whatever weather it's having, without waiting for it to build up.
    level: Option<f32>,
    /// How hard rain or snow is falling, 0 to 1.
    intensity: f32,
    /// The columns it's falling in.
    columns: Vec<FallingColumn>,
}

/// The weather at a spot right now, for the debug screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Now {
    /// The temperature, °C.
    pub temperature: f32,
    /// This time of year's rainfall, mm.
    pub rainfall: f32,
    /// What's falling.
    pub falling: Precipitation,
}

impl LocalWeather {
    /// The weather of a world, before anywhere's been looked at.
    ///
    /// * `seed`: The world's seed.
    pub fn new(seed: u32) -> Self {
        Self {
            weather: Weather::new(seed),
            level: None,
            intensity: 0.0,
            columns: Vec::new(),
        }
    }

    /// The world's weather.
    pub fn weather(&self) -> Weather {
        self.weather
    }

    /// Whether it's raining or snowing where the player is.
    pub fn raining(&self) -> bool {
        self.intensity > 0.0
    }

    /// The weather at a spot right now.
    ///
    /// * `climate`: The column's climate.
    /// * `y`, `z`: The spot, in world blocks.
    /// * `calendar`: The time.
    pub fn now(&self, climate: &ColumnClimate, y: i32, z: i32, calendar: &Calendar) -> Now {
        let y = y - TFC_Y_OFFSET;
        Now {
            temperature: self.weather.temperature(climate, y, z, calendar),
            rainfall: rainfall(climate, calendar),
            falling: self.weather.precipitation(climate, y, z, calendar),
        }
    }

    /// Moves the weather on by a game tick (a twentieth of a second).
    ///
    /// * `world`: The world.
    /// * `eye`: The camera's position, in blocks.
    /// * `calendar`: The time.
    pub fn tick(&mut self, world: &World, eye: [f32; 3], calendar: &Calendar) {
        let [x, y, z] = eye.map(|c| c.floor() as i32);
        let Some(climate) = world.climate_at(x, z) else {
            return; // not loaded yet: as it was
        };
        let intensity = self.weather.rain_intensity(&climate, calendar);
        let raining = intensity > 0.0;
        self.level = Some(match self.level {
            None => f32::from(raining),
            Some(level) if raining => (level + CHANGE_PER_TICK).min(1.0),
            Some(level) => (level - CHANGE_PER_TICK).max(0.0),
        });
        self.intensity = intensity.clamp(0.0, 1.0);
        self.columns.clear();
        if self.level == Some(0.0) {
            return;
        }

        let radius = (RADIUS.0 + self.intensity * (RADIUS.1 - RADIUS.0)) as i32;
        for z in z - radius..=z + radius {
            for x in x - radius..=x + radius {
                let Some(ground) = world.rain_lands_at(x, z) else {
                    continue;
                };
                let (bottom, top) = ((y - radius).max(ground), (y + radius).max(ground));
                if bottom == top {
                    continue; // under cover
                }
                let Some(climate) = world.climate_at(x, z) else {
                    continue;
                };
                let temperature =
                    self.weather
                        .temperature(&climate, bottom - TFC_Y_OFFSET, z, calendar);
                self.columns.push(FallingColumn {
                    x,
                    z,
                    bottom,
                    top,
                    snow: temperature <= 0.0,
                    block_light: world.block_light([x, ground.max(y), z]),
                });
            }
        }
    }

    /// What the renderer needs to show it.
    pub fn snapshot(&self) -> WeatherSnapshot {
        WeatherSnapshot {
            level: self.level.unwrap_or(0.0),
            intensity: self.intensity,
            columns: self.columns.clone(),
        }
    }
}

/// An sRGB value as linear light, and back: Minecraft's weather works on sRGB colours.
fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// [`to_linear`] backwards.
fn to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// A sky colour as rain greys it (written from how Minecraft's `ClientLevel.getSkyColor` works).
///
/// * `colour`: The clear sky's, linear RGB.
/// * `level`: How far it's clouded over, 0 to 1.
pub fn cloud_over(colour: [f32; 3], level: f32) -> [f32; 3] {
    let [r, g, b] = colour.map(to_srgb);
    let grey = (r * 0.3 + g * 0.59 + b * 0.11) * 0.6;
    let clear = 1.0 - level * 0.75;
    [r, g, b].map(|c| to_linear(c * clear + grey * (1.0 - clear)))
}

/// How much daylight gets through the clouds (Minecraft's `getSkyDarken`: five sixteenths less
/// at most).
///
/// * `daylight`: The clear sky's, 0 to 1.
/// * `level`: How far it's clouded over, 0 to 1.
pub fn dim(daylight: f32, level: f32) -> f32 {
    daylight * (1.0 - level * 5.0 / 16.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        blocks::BlockId,
        world::{calendar::TICKS_IN_DAY, chunk::Chunk},
    };

    /// Wet flat ground at the origin, up to y 130, in a climate this warm.
    fn ground(temperature: f32) -> World {
        let mut chunk = Chunk::new();
        for (x, z) in (0..256).map(|i| (i % 16, i / 16)) {
            chunk.set(x, 130, z, BlockId::Stone);
            chunk.set_climate(
                x,
                z,
                ColumnClimate {
                    temperature,
                    rainfall: 500.0,
                    rain_variance: 0.0,
                    base_groundwater: 0.0,
                },
            );
        }
        World::with_chunks([([0, 0, 0], chunk)])
    }

    /// A moment in spring when it's raining hard, and one when it isn't raining at all.
    fn moments(local: &LocalWeather) -> [Calendar; 2] {
        let wet = ColumnClimate {
            rainfall: 500.0,
            ..ColumnClimate::MILD
        };
        [true, false].map(|rain| {
            (0..)
                .map(|i| Calendar::at(30 * TICKS_IN_DAY + i * 500))
                .find(|c| {
                    let intensity = local.weather.rain_intensity(&wet, c);
                    if rain {
                        intensity > 0.6
                    } else {
                        intensity < 0.0
                    }
                })
                .unwrap()
        })
    }

    const EYE: [f32; 3] = [8.5, 133.0, 8.5];

    #[test]
    fn rain_starts_at_once_in_a_new_game_and_fades_away_when_it_stops() {
        let world = ground(20.0);
        let mut local = LocalWeather::new(42);
        assert_eq!(local.snapshot().level, 0.0);
        let [wet, dry] = moments(&local);
        local.tick(&world, EYE, &wet);
        let snapshot = local.snapshot();
        assert_eq!(snapshot.level, 1.0);
        assert!(snapshot.intensity > 0.6);
        assert!(!snapshot.columns.is_empty());
        for _ in 0..50 {
            local.tick(&world, EYE, &dry);
        }
        assert!((local.snapshot().level - 0.5).abs() < 1e-4);
        for _ in 0..51 {
            local.tick(&world, EYE, &dry);
        }
        assert_eq!(local.snapshot().level, 0.0);
        assert!(local.snapshot().columns.is_empty());
    }

    #[test]
    fn rain_falls_to_the_ground_and_not_under_a_roof() {
        let mut world = ground(20.0);
        for block in [
            BlockId::Stone,
            BlockId::Water(worldgen::fluid::Fluid::Fresh),
        ] {
            world.set_block([10, 170, 8], block).unwrap();
            let mut local = LocalWeather::new(42);
            let [wet, _] = moments(&local);
            local.tick(&world, EYE, &wet);
            let at = |x, z| {
                let mut columns = local.columns.iter();
                columns.find(move |c| (c.x, c.z) == (x, z)).copied()
            };
            let open = at(9, 8).unwrap();
            assert_eq!(open.bottom, 131, "on top of the ground");
            assert!(open.top > 138 && !open.snow);
            assert_eq!(at(10, 8), None, "under cover");
            assert_eq!(at(-1, 8), None, "not loaded");
        }
        // A flower doesn't keep the rain off.
        world.set_block([10, 170, 8], BlockId::TallGrass).unwrap();
        assert_eq!(world.rain_lands_at(10, 8), Some(131));
    }

    #[test]
    fn it_snows_where_it_is_freezing() {
        let world = ground(-30.0);
        let mut local = LocalWeather::new(42);
        let [wet, _] = moments(&local);
        local.tick(&world, EYE, &wet);
        assert!(!local.columns.is_empty());
        assert!(local.columns.iter().all(|c| c.snow));
        let climate = world.climate_at(8, 8).unwrap();
        assert_eq!(
            local.now(&climate, 133, 8, &wet).falling,
            Precipitation::Snow
        );
    }

    #[test]
    fn clouds_grey_and_dim_the_sky_and_a_clear_one_is_left_alone() {
        let blue = [0.19, 0.39, 1.0];
        for (a, b) in cloud_over(blue, 0.0).into_iter().zip(blue) {
            assert!((a - b).abs() < 1e-5);
        }
        let [r, g, b] = cloud_over(blue, 1.0);
        assert!(b < 0.5 && b / r < 2.0 && g < 0.39, "{r} {g} {b}");
        assert_eq!(cloud_over([0.0; 3], 1.0), [0.0; 3], "night stays black");
        assert_eq!(dim(1.0, 1.0), 0.6875);
    }
}
