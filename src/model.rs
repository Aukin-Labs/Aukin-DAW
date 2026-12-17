//! Datos de una canción. Es lo que se guarda como `song.json` dentro de un `.aukin`.

use serde::{Deserialize, Serialize};

pub const FORMAT_VERSION: u32 = 1;
pub const DEFAULT_BUS: &str = "Música";
/// Salidas lógicas. Cada equipo las asigna a sus canales físicos.
pub const BUSES: [&str; 4] = [DEFAULT_BUS, "Click", "Guía", "Aux"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Song {
    pub version: u32,
    pub name: String,
    #[serde(default = "default_bpm")]
    pub bpm: f64,
    #[serde(default = "default_beats")]
    pub beats_per_bar: u32,
    pub assets: Vec<AssetInfo>,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssetInfo {
    pub id: u32,
    /// Nombre original del archivo, con extensión.
    pub file_name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub name: String,
    pub bus: String,
    /// Ganancia lineal, 0.0 a 1.5.
    pub gain: f32,
    /// -1.0 izquierda, 1.0 derecha.
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub clips: Vec<Clip>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub asset: u32,
    /// Posición en la línea de tiempo, en segundos.
    pub start: f64,
}

fn default_bpm() -> f64 {
    120.0
}

fn default_beats() -> u32 {
    4
}

impl Default for Song {
    fn default() -> Self {
        Self { version: FORMAT_VERSION, name: "Sin título".into(), bpm: default_bpm(), beats_per_bar: default_beats(), assets: Vec::new(), tracks: Vec::new() }
    }
}

impl Track {
    pub fn new(name: String) -> Self {
        Self { name, bus: DEFAULT_BUS.into(), gain: 1.0, pan: 0.0, mute: false, solo: false, clips: Vec::new() }
    }
}

impl Song {
    pub fn next_asset_id(&self) -> u32 {
        self.assets.iter().map(|a| a.id + 1).max().unwrap_or(0)
    }
}
