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
    /// Segundos donde cae el primer tiempo del compás 1.
    #[serde(default)]
    pub first_beat: f64,
    /// Click generado por la app mientras suena la canción.
    #[serde(default)]
    pub click: bool,
    /// Compases de cuenta antes de reproducir.
    #[serde(default)]
    pub count_in: u32,
    /// Mapa de pulsos: segundos de cada uno, en orden. Vacío = tempo fijo `bpm`.
    #[serde(default)]
    pub beats: Vec<f64>,
    /// Semitonos que se sube (o baja) lo que no es batería ni click.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub transpose: i32,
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
    /// Si el cambio de tono de la canción la deja igual; `None` = según su nombre y salida.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_pitch: Option<bool>,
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

fn is_zero(value: &i32) -> bool {
    *value == 0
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
            first_beat: 0.0,
            click: false,
            count_in: 0,
            beats: Vec::new(),
            transpose: 0,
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
            keep_pitch: None,
            clips: Vec::new(),
        }
    }

    /// Si sigue el cambio de tono: todo menos la batería, el click y la guía.
    pub fn changes_pitch(&self) -> bool {
        match self.keep_pitch {
            Some(keep) => !keep,
            None => {
                let name = self.name.to_lowercase();
                let drums = [
                    "drum", "bater", "kick", "bombo", "snare", "caja", "tom", "cymbal", "perc",
                    "overhead",
                ];
                !["Click", "Guía"].contains(&self.bus.as_str())
                    && !drums.iter().any(|word| name.contains(word))
            }
        }
    }
}

/// Convierte entre segundos y pulsos. El pulso 0 es el primer tiempo del compás 1.
#[derive(Clone, Debug)]
pub struct TempoMap {
    beats: Vec<f64>,
    /// Segundos por pulso antes del primero y después del último de la lista.
    before: f64,
    after: f64,
    /// Posición en la lista (puede caer fuera) del pulso 0.
    origin: f64,
}

impl TempoMap {
    fn index_at(&self, seconds: f64) -> f64 {
        let last = self.beats.len() - 1;
        let next = self.beats.partition_point(|&b| b <= seconds);
        if next == 0 {
            (seconds - self.beats[0]) / self.before
        } else if next > last {
            last as f64 + (seconds - self.beats[last]) / self.after
        } else {
            let (a, b) = (self.beats[next - 1], self.beats[next]);
            (next - 1) as f64 + (seconds - a) / (b - a)
        }
    }

    /// Pulso (con fracción) que cae en `seconds`.
    pub fn beat_at(&self, seconds: f64) -> f64 {
        self.index_at(seconds) - self.origin
    }

    /// Segundos en los que cae el pulso `beat`.
    pub fn time_at(&self, beat: f64) -> f64 {
        let index = beat + self.origin;
        let last = self.beats.len() - 1;
        if index <= 0.0 {
            self.beats[0] + index * self.before
        } else if index >= last as f64 {
            self.beats[last] + (index - last as f64) * self.after
        } else {
            let i = index as usize;
            self.beats[i] + (index - i as f64) * (self.beats[i + 1] - self.beats[i])
        }
    }
}

impl Song {
    /// Con mapa de pulsos, el compás 1 empieza en el pulso más cercano a `first_beat`.
    pub fn tempo_map(&self) -> TempoMap {
        if self.beats.len() < 2 {
            let period = 60.0 / self.bpm;
            return TempoMap {
                beats: vec![self.first_beat, self.first_beat + period],
                before: period,
                after: period,
                origin: 0.0,
            };
        }
        let n = self.beats.len();
        let span = (n - 1).min(8);
        let mut map = TempoMap {
            before: (self.beats[span] - self.beats[0]) / span as f64,
            after: (self.beats[n - 1] - self.beats[n - 1 - span]) / span as f64,
            beats: self.beats.clone(),
            origin: 0.0,
        };
        map.origin = map.index_at(self.first_beat).round();
        map
    }

    pub fn next_asset_id(&self) -> u32 {
        self.assets.iter().map(|a| a.id + 1).max().unwrap_or(0)
    }
}
