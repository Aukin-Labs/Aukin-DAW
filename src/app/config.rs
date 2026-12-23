//! Preferencias de este equipo. No viajan con las canciones.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use aukin_daw::control::{Binding, DEFAULT_PORT};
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

    /// Paso en pulsos; `None` si no hay imán.
    pub fn step(self, beats_per_bar: u32) -> Option<f64> {
        match self {
            Snap::Off => None,
            Snap::Bar => Some(beats_per_bar as f64),
            Snap::Beat => Some(1.0),
            Snap::Half => Some(0.5),
            Snap::Quarter => Some(0.25),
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
    /// Preguntar a GitHub al abrir si hay una versión nueva.
    pub update_check: bool,
    /// Descargarla sola e instalarla al cerrar (solo en la copia instalada).
    pub auto_update: bool,
    pub last_song: Option<PathBuf>,
    /// Minutos entre copias automáticas; 0 = apagado.
    pub autosave_minutes: u32,

    pub midi_input: Option<String>,
    pub midi_map: Vec<Binding>,
    pub api_enabled: bool,
    pub api_port: u16,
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
            update_check: true,
            auto_update: true,
            last_song: None,
            autosave_minutes: 5,
            midi_input: None,
            midi_map: Vec::new(),
            api_enabled: false,
            api_port: DEFAULT_PORT,
        }
    }
}

pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("AUKIN_DATA_DIR") {
        return dir.into();
    }
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Aukin DAW")
}

pub fn backup_dir() -> PathBuf {
    data_dir().join("backups")
}

/// Lo que está dentro de la carpeta de datos se guarda con ruta relativa, para que
/// la playlist siga funcionando si esa carpeta cambia de lugar.
fn relative(path: &Path) -> PathBuf {
    relative_to(&data_dir(), path)
}

fn absolute(path: PathBuf) -> PathBuf {
    absolute_in(&data_dir(), path)
}

fn relative_to(base: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(base)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| path.to_path_buf())
}

fn absolute_in(base: &Path, path: PathBuf) -> PathBuf {
    if path.is_relative() {
        base.join(path)
    } else {
        path
    }
}

impl Settings {
    pub fn load() -> Self {
        let mut settings: Settings = std::fs::read(data_dir().join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        settings.setlist = settings.setlist.into_iter().map(absolute).collect();
        settings.last_song = settings.last_song.map(absolute);
        settings
    }

    pub fn save(&self) -> std::io::Result<()> {
        let mut stored = serde_json::to_value(self)?;
        stored["setlist"] =
            serde_json::to_value(self.setlist.iter().map(|p| relative(p)).collect::<Vec<_>>())?;
        stored["last_song"] = serde_json::to_value(self.last_song.as_deref().map(relative))?;
        std::fs::create_dir_all(data_dir())?;
        let path = data_dir().join("settings.json");
        // Se escribe aparte y se renombra para no dejar el archivo a medias.
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, serde_json::to_vec_pretty(&stored)?)?;
        std::fs::rename(temp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_inside_the_data_folder_are_stored_relative() {
        // La base es explícita: otras pruebas cambian AUKIN_DATA_DIR a la vez.
        let base = PathBuf::from(if cfg!(windows) {
            "C:\\Datos\\Aukin"
        } else {
            "/datos/aukin"
        });
        let inside = base.join("playlists").join("show").join("01 uno.aukin");
        assert_eq!(
            relative_to(&base, &inside),
            Path::new("playlists").join("show").join("01 uno.aukin")
        );
        assert_eq!(absolute_in(&base, relative_to(&base, &inside)), inside);
        let outside = PathBuf::from(if cfg!(windows) {
            "C:\\Musica\\a.aukin"
        } else {
            "/musica/a.aukin"
        });
        assert_eq!(relative_to(&base, &outside), outside);
        assert_eq!(absolute_in(&base, outside.clone()), outside);
    }
}
