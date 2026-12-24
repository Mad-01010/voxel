//! The F3 debug screen's text: turns a [`DebugInfo`] (plain numbers the game gathers
//! each frame) into the lines the renderer draws.
//!
//! Pure formatting: no world, no wgpu. Must not depend on the renderer, which only
//! ever sees the finished strings.

use crate::{blocks::name::block_name, game::items::GameMode};
use std::f32::consts::{FRAC_PI_2, TAU};

use worldgen::{surface::ColumnClimate, trees::forest::ForestType};

use crate::{
    blocks::BlockId,
    game::weather::Now,
    platform::frame_stats::FrameSummary,
    world::calendar::Date,
    world::climate::Precipitation,
    world::{WorldStats, snapshot::GpuStats, split_world_pos},
};

/// How far engine y is above TFC's y: engine y 0 is TFC y -64.
const TFC_Y_OFFSET: i32 = 64;

/// Everything the debug screen shows, gathered by the game for one frame.
pub struct DebugInfo {
    /// The camera's position, in world blocks.
    pub eye: [f32; 3],
    /// The camera's yaw, in radians: 0 looks along -z, and it turns towards +x.
    pub yaw: f32,
    /// The camera's pitch, in radians: positive looks up.
    pub pitch: f32,
    /// The last second's frame timing, or `None` before a second has passed.
    pub frame: Option<FrameSummary>,
    /// How much work the world has on.
    pub world: WorldStats,
    /// What the renderer holds.
    pub gpu: GpuStats,
    /// How many sections with something to draw are inside the view frustum.
    pub visible_sections: usize,
    /// The climate of the camera's column, or `None` if it isn't loaded.
    pub climate: Option<ColumnClimate>,
    /// The weather where the camera is, or `None` if it isn't loaded.
    pub weather: Option<Now>,
    /// The forest type of the camera's chunk.
    pub forest: ForestType,
    /// The date and time.
    pub date: Date,
    /// The targeted block, if any: what it is, where, and the face looked at (the
    /// unit step out of it towards the camera).
    pub target: Option<Target>,
    /// Survival or creative.
    pub mode: GameMode,
}

/// The block the player is looking at, for the debug screen.
pub struct Target {
    /// What the block is.
    pub block: BlockId,
    /// Where it is, in world blocks.
    pub pos: [i32; 3],
    /// The face looked at, as a unit step out of the block.
    pub normal: [i32; 3],
}

/// The compass direction a yaw faces, and the axis that is.
///
/// Follows Minecraft's compass: -z is north, +x is east. Each direction covers the 90°
/// around it, so a yaw of 44° still faces north.
///
/// * `yaw`: The camera's yaw, in radians, any size.
///
/// Returns the direction's name and its axis, such as `("north", "-Z")`.
pub fn facing(yaw: f32) -> (&'static str, &'static str) {
    const DIRECTIONS: [(&str, &str); 4] = [
        ("north", "-Z"),
        ("east", "+X"),
        ("south", "+Z"),
        ("west", "-X"),
    ];
    // `rem_euclid` wraps into 0..TAU even for negative yaws, unlike `%`.
    let quarter = (yaw.rem_euclid(TAU) / FRAC_PI_2).round() as usize % 4;
    DIRECTIONS[quarter]
}

/// The date and time as the debug screen shows it, as in TFC's calendar tooltip: a
/// 24-hour clock, the day, month and year, then the season and how far through the
/// year it is.
///
/// * `date`: The date.
///
/// Returns e.g. `06:00, 1 June 1000 (summer, year 0.42)`.
pub fn date_text(date: &Date) -> String {
    format!(
        "{:02}:{:02}, {} {} {} ({}, year {:.2})",
        date.hour,
        date.minute,
        date.day,
        date.month.name(),
        date.year,
        date.month.season().name(),
        date.fraction_of_year
    )
}

/// The name of the face a unit step points out of, such as `+Y` for the top.
///
/// * `normal`: A unit step along one axis.
fn face_name(normal: [i32; 3]) -> &'static str {
    match normal {
        [1, 0, 0] => "+X",
        [-1, 0, 0] => "-X",
        [0, 1, 0] => "+Y",
        [0, -1, 0] => "-Y",
        [0, 0, 1] => "+Z",
        [0, 0, -1] => "-Z",
        _ => "?",
    }
}

/// The debug screen's text, one string per line, top to bottom.
///
/// * `info`: What to show.
pub fn lines(info: &DebugInfo) -> Vec<String> {
    let [x, y, z] = info.eye;
    let block = [x.floor() as i32, y.floor() as i32, z.floor() as i32];
    let (chunk, local) = split_world_pos(block);
    let (direction, axis) = facing(info.yaw);
    let w = &info.world;

    let mut lines = vec![
        "voxel (F3 to hide)".to_string(),
        match info.frame {
            Some(f) => format!(
                "{:.0} fps  avg {:.1} ms  worst {:.1} ms  (vsync {}, F4)",
                f.fps,
                f.avg_ms,
                f.worst_ms,
                if info.gpu.unlocked { "off" } else { "on" }
            ),
            None => "fps: measuring...".to_string(),
        },
        String::new(),
        format!("XYZ: {x:.3} / {y:.3} / {z:.3}"),
        format!(
            "Block: {} {} {}  (TFC y {})",
            block[0],
            block[1],
            block[2],
            block[1] - TFC_Y_OFFSET
        ),
        format!(
            "Chunk: {} {}  in chunk: {} {} {}",
            chunk[0], chunk[2], local[0], local[1], local[2]
        ),
        format!(
            "Facing: {direction} ({axis})  yaw {:.1}°  pitch {:.1}°",
            info.yaw.to_degrees().rem_euclid(360.0),
            info.pitch.to_degrees()
        ),
        String::new(),
        format!(
            "Chunks: {} loaded  Sections: {} drawn, {} visible",
            w.loaded, w.drawn_sections, info.visible_sections
        ),
        format!(
            "Meshes: {:.1} MiB on the GPU",
            info.gpu.mesh_bytes as f64 / (1024.0 * 1024.0)
        ),
        format!(
            "Jobs: {} generating, {} lighting, {} meshing, {} waiting to mesh, {} flowing",
            w.generating, w.lighting, w.meshing, w.waiting_to_mesh, w.flowing
        ),
        String::new(),
        match info.climate {
            Some(c) => format!(
                "Climate: {:.1} °C  {:.0} mm rain  {:.0} mm groundwater  variance {:.2}",
                c.temperature,
                c.rainfall,
                c.groundwater(),
                c.rain_variance
            ),
            None => "Climate: not loaded".to_string(),
        },
        weather_text(info.weather),
        format!("Forest: {:?}", info.forest),
        format!("Time: {}", date_text(&info.date)),
    ];

    lines.push(String::new());
    lines.push(match &info.target {
        Some(t) => format!(
            "Looking at: {} at {} {} {} (face {})",
            block_name(t.block),
            t.pos[0],
            t.pos[1],
            t.pos[2],
            face_name(t.normal)
        ),
        None => "Looking at: nothing in reach".to_string(),
    });
    lines.push(format!("Mode: {:?} (G)", info.mode));
    lines
}

/// The weather's line: "Now: 12.3 °C  180 mm rain  raining".
///
/// * `weather`: The weather where the camera is, if it's loaded.
fn weather_text(weather: Option<Now>) -> String {
    let Some(now) = weather else {
        return "Now: not loaded".to_string();
    };
    let falling = match now.falling {
        Precipitation::None => "dry",
        Precipitation::Rain => "raining",
        Precipitation::Snow => "snowing",
    };
    format!(
        "Now: {:.1} °C  {:.0} mm rain  {falling}",
        now.temperature, now.rainfall
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::calendar::Calendar;
    use std::f32::consts::PI;

    fn info() -> DebugInfo {
        DebugInfo {
            eye: [12.5, 130.25, -4.75],
            yaw: 0.0,
            pitch: 0.0,
            frame: None,
            world: WorldStats::default(),
            gpu: GpuStats::default(),
            visible_sections: 0,
            climate: None,
            weather: None,
            forest: ForestType::Grassland,
            date: Calendar::new(60).date(),
            target: None,
            mode: GameMode::Survival,
        }
    }

    /// The line starting with `prefix`.
    fn line(lines: &[String], prefix: &str) -> String {
        lines
            .iter()
            .find(|l| l.starts_with(prefix))
            .unwrap_or_else(|| panic!("no line starting {prefix:?} in {lines:#?}"))
            .clone()
    }

    #[test]
    fn facing_follows_the_compass_and_wraps() {
        assert_eq!(facing(0.0), ("north", "-Z"));
        assert_eq!(facing(FRAC_PI_2), ("east", "+X"));
        assert_eq!(facing(PI), ("south", "+Z"));
        assert_eq!(facing(-FRAC_PI_2), ("west", "-X"), "negative yaws wrap");
        assert_eq!(facing(TAU * 3.0 + 0.1), ("north", "-Z"), "whole turns wrap");
        assert_eq!(facing(0.7), ("north", "-Z"), "40° is still north");
        assert_eq!(facing(0.9), ("east", "+X"), "52° is east");
    }

    #[test]
    fn the_time_line_shows_the_date_and_season() {
        let lines = lines(&info());
        assert_eq!(
            line(&lines, "Time:"),
            "Time: 06:00, 1 June 1000 (summer, year 0.42)"
        );
    }

    #[test]
    fn position_lines_floor_to_the_block_and_split_into_chunk_and_local() {
        let lines = lines(&info());
        assert_eq!(line(&lines, "Block:"), "Block: 12 130 -5  (TFC y 66)");
        // x 12 is chunk 0; z -5 is chunk -1, cell 11 (floored, not truncated).
        assert_eq!(line(&lines, "Chunk:"), "Chunk: 0 -1  in chunk: 12 130 11");
    }

    #[test]
    fn mesh_memory_is_shown_in_mebibytes() {
        let mut info = info();
        info.gpu.mesh_bytes = 3 * 1024 * 1024 + 512 * 1024;
        assert_eq!(line(&lines(&info), "Meshes:"), "Meshes: 3.5 MiB on the GPU");
    }

    #[test]
    fn climate_shows_rainfall_and_the_groundwater_rivers_add_to_it() {
        let mut info = info();
        info.climate = Some(ColumnClimate {
            temperature: 12.34,
            rainfall: 180.0,
            rain_variance: -0.5,
            base_groundwater: 120.4,
        });
        assert_eq!(
            line(&lines(&info), "Climate:"),
            "Climate: 12.3 °C  180 mm rain  300 mm groundwater  variance -0.50"
        );
    }

    #[test]
    fn the_weather_right_now_is_shown() {
        let mut info = info();
        info.weather = Some(Now {
            temperature: -3.21,
            rainfall: 212.4,
            falling: Precipitation::Snow,
        });
        assert_eq!(
            line(&lines(&info), "Now:"),
            "Now: -3.2 °C  212 mm rain  snowing"
        );
    }

    #[test]
    fn missing_values_say_so_instead_of_showing_zeros() {
        let lines = lines(&info());
        assert_eq!(line(&lines, "fps"), "fps: measuring...");
        assert_eq!(line(&lines, "Climate:"), "Climate: not loaded");
        assert_eq!(line(&lines, "Now:"), "Now: not loaded");
        assert_eq!(line(&lines, "Looking at:"), "Looking at: nothing in reach");
    }

    #[test]
    fn frame_timing_and_target_are_shown_when_known() {
        let mut i = info();
        i.frame = Some(FrameSummary {
            fps: 59.6,
            avg_ms: 16.78,
            worst_ms: 40.0,
        });
        i.target = Some(Target {
            block: BlockId::Stone,
            pos: [1, 2, 3],
            normal: [0, 1, 0],
        });
        let lines = lines(&i);
        assert_eq!(
            line(&lines, "60 fps"),
            "60 fps  avg 16.8 ms  worst 40.0 ms  (vsync on, F4)"
        );
        assert_eq!(
            line(&lines, "Looking at:"),
            "Looking at: Stone at 1 2 3 (face +Y)"
        );
    }
}
