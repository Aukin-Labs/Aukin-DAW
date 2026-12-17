//! Preferencias de este equipo. No viajan con las canciones.

use std::collections::HashMap;
use std::path::PathBuf;

use aukin_daw::engine::Output;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum TimeDisplay {
    #[default]
    Bars,
    Time,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Snap {
    Off,
    Bar,
    #[default]
    Beat,
    Half,
    Quarter,
}

impl Snap {
    pub const ALL: [Snap; 5] = [Snap::Off, Snap::Bar, Snap::Beat, Snap::Half, Snap::Quarter];

    pub fn label(self) -> &'static str {
        match self {
            Snap::Off => "Libre",
            Snap::Bar => "Compás",
            Snap::Beat => "Tiempo",
            Snap::Half => "1/2 tiempo",
            Snap::Quarter => "1/4 de tiempo",
        }
    }

    /// Paso en segundos; `None` si no hay imán.
    pub fn step(self, bpm: f64, beats_per_bar: u32) -> Option<f64> {
        let beat = 60.0 / bpm;
        match self {
            Snap::Off => None,
            Snap::Bar => Some(beat * beats_per_bar as f64),
            Snap::Beat => Some(beat),
            Snap::Half => Some(beat / 2.0),
            Snap::Quarter => Some(beat / 4.0),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub device: Option<String>,
    pub buffer: Option<u32>,
    /// Salida lógica -> canales físicos, por dispositivo.
    pub routes: HashMap<String, HashMap<String, Output>>,
    pub setlist: Vec<PathBuf>,

    pub ui_scale: f32,
    pub lane_height: f32,
    pub grid_strength: f32,
    pub time_display: TimeDisplay,
    pub snap: Snap,
    pub follow_playhead: bool,
    pub show_mixer: bool,

    /// Al terminar una canción, dejar lista la siguiente (sin reproducirla).
    pub live_auto_next: bool,
    pub live_fullscreen: bool,

    pub songs_folder: Option<PathBuf>,
    pub reopen_last: bool,
    pub last_song: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            device: None,
            buffer: None,
            routes: HashMap::new(),
            setlist: Vec::new(),
            ui_scale: 1.0,
            lane_height: 90.0,
            grid_strength: 1.0,
            time_display: TimeDisplay::default(),
            snap: Snap::default(),
            follow_playhead: true,
            show_mixer: true,
            live_auto_next: true,
            live_fullscreen: false,
            songs_folder: None,
            reopen_last: true,
            last_song: None,
        }
    }
}

pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("AUKIN_DATA_DIR") {
        return dir.into();
    }
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Aukin DAW")
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read(data_dir().join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(data_dir())?;
        std::fs::write(data_dir().join("settings.json"), serde_json::to_vec_pretty(self)?)
    }
}
