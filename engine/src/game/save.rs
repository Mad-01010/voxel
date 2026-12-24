//! What's saved of a game besides its blocks: where the player is and what time it is, in
//! `world.json` in the save's folder. (The blocks: [`crate::world::save`].)

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    game::items::{GameMode, Hotbar, dropped::DroppedItem},
    world::{calendar::Calendar, save::read_or_put_aside},
};

/// The file's name.
pub const FILE: &str = "world.json";

/// The contents of `world.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedGame {
    /// The world seed.
    pub seed: u32,
    /// The date and time.
    pub calendar: Calendar,
    /// The camera's position, in world blocks.
    pub eye: [f32; 3],
    /// The camera's yaw, in radians.
    pub yaw: f32,
    /// The camera's pitch, in radians.
    pub pitch: f32,
    /// The hotbar slot selected, 0 to 8.
    pub selected: usize,
    /// Survival or creative. Games saved before there were items have none of these three.
    #[serde(default)]
    pub mode: GameMode,
    /// Whether the player was flying.
    #[serde(default)]
    pub flying: bool,
    /// What the player carries.
    #[serde(default)]
    pub hotbar: Hotbar,
    /// The items lying about.
    #[serde(default)]
    pub items: Vec<DroppedItem>,
}

impl SavedGame {
    /// Reads a folder's saved game.
    ///
    /// * `folder`: The save's folder.
    ///
    /// Returns `None` if there isn't one, or if it can't be read (which is reported).
    pub fn read(folder: &Path) -> Option<SavedGame> {
        let decode = |bytes: &[u8]| serde_json::from_slice(bytes).map_err(|e| e.to_string());
        read_or_put_aside(&folder.join(FILE), decode).ok().flatten()
    }

    /// The file's bytes: readable JSON, a field a line.
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("a saved game is plain data")
    }
}

/// Where the game keeps its world: `voxel/world` in the user's data folder (on Linux
/// `$XDG_DATA_HOME`, or `~/.local/share`; on Windows `%APPDATA%`).
///
/// Returns `None` if there's no telling where that is: then nothing is saved.
pub fn default_folder() -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let data = set("XDG_DATA_HOME")
        .or_else(|| set("APPDATA"))
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(set("HOME")?).join(".local/share")))?;
    Some(data.join("voxel").join("world"))
}
