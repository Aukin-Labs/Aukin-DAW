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
    /// Secciones de la canción (intro, coro...). Sin ordenar.
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// Zona de repetición, en segundos.
    #[serde(default)]
    pub loop_region: Option<(f64, f64)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub name: String,
    pub time: f64,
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
    /// Desde dónde se usa el audio, en segundos desde su inicio.
    #[serde(default)]
    pub offset: f64,
    /// Duración usada; `None` = hasta el final del audio.
    #[serde(default)]
    pub length: Option<f64>,
}

impl Clip {
    pub fn new(asset: u32, start: f64) -> Self {
        Self {
            asset,
            start,
            offset: 0.0,
            length: None,
        }
    }

    /// Duración real en la línea de tiempo, dada la del audio completo.
    pub fn duration(&self, asset_seconds: f64) -> f64 {
        let available = (asset_seconds - self.offset).max(0.0);
        self.length.map_or(available, |l| l.min(available))
    }
}

fn default_bpm() -> f64 {
    120.0
}

fn default_beats() -> u32 {
    4
}

impl Default for Song {
    fn default() -> Self {
        Self {
            version: FORMAT_VERSION,
            name: "Sin título".into(),
            bpm: default_bpm(),
            beats_per_bar: default_beats(),
            assets: Vec::new(),
            tracks: Vec::new(),
            markers: Vec::new(),
            loop_region: None,
        }
    }
}

impl Track {
    pub fn new(name: String) -> Self {
        Self {
            name,
            bus: DEFAULT_BUS.into(),
            gain: 1.0,
            pan: 0.0,
            mute: false,
            solo: false,
            clips: Vec::new(),
        }
    }
}

impl Song {
    pub fn next_asset_id(&self) -> u32 {
        self.assets.iter().map(|a| a.id + 1).max().unwrap_or(0)
    }
}
