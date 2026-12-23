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
    /// Ficha de la canción. No cambia cómo suena.
    #[serde(default, skip_serializing_if = "SongInfo::is_empty")]
    pub info: SongInfo,
}

/// Datos de la canción. Los textos vacíos y los ceros significan «sin dato».
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SongInfo {
    pub artist: String,
    pub album: String,
    /// Quién la compuso.
    pub author: String,
    pub year: u16,
    /// Tonalidad original, p. ej. «Mi menor».
    pub key: String,
    /// Frecuencia del La.
    pub tuning_hz: f32,
    /// Cómo afinar los instrumentos, p. ej. «Drop D» o «medio tono abajo».
    pub instrument_tuning: String,
    pub capo: u8,
    pub lyrics: String,
    pub notes: String,
}

impl SongInfo {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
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
    #[serde(default, skip_serializing_if = "Effects::is_default")]
    pub effects: Effects,
    #[serde(default, skip_serializing_if = "Autotune::is_default")]
    pub autotune: Autotune,
    pub clips: Vec<Clip>,
}

/// Efectos de una pista, en el orden en que se aplican. Antes del volumen y el paneo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Effects {
    pub eq: Eq3,
    pub compressor: Compressor,
    pub chorus: Chorus,
    pub delay: Delay,
    pub reverb: Reverb,
}

impl Effects {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn any(&self) -> bool {
        self.eq.on || self.compressor.on || self.chorus.on || self.delay.on || self.reverb.on
    }

    /// Segundos que sigue sonando después de que termina el audio.
    pub fn tail(&self) -> f64 {
        let delay = if self.delay.on {
            let feedback = f64::from(self.delay.feedback.clamp(0.0, 0.9)).max(0.01);
            // Repeticiones hasta bajar 40 dB.
            let repeats = (0.01f64.ln() / feedback.ln()).ceil().max(1.0);
            (f64::from(self.delay.time_ms) / 1000.0 * repeats).clamp(0.0, 8.0)
        } else {
            0.0
        };
        let reverb = if self.reverb.on {
            1.0 + 3.0 * f64::from(self.reverb.size.clamp(0.0, 1.0))
        } else {
            0.0
        };
        delay + reverb
    }
}

/// Ecualizador: corte de graves, graves, medios y agudos. Ganancias en dB.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Eq3 {
    pub on: bool,
    /// Quita lo que hay bajo esta frecuencia; 0 = sin corte.
    pub low_cut_hz: f32,
    pub low_hz: f32,
    pub low_db: f32,
    pub mid_hz: f32,
    pub mid_db: f32,
    pub mid_q: f32,
    pub high_hz: f32,
    pub high_db: f32,
}

impl Default for Eq3 {
    fn default() -> Self {
        Self {
            on: false,
            low_cut_hz: 0.0,
            low_hz: 120.0,
            low_db: 0.0,
            mid_hz: 1000.0,
            mid_db: 0.0,
            mid_q: 1.0,
            high_hz: 6000.0,
            high_db: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Compressor {
    pub on: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    /// Ganancia para recuperar el volumen perdido.
    pub makeup_db: f32,
}

impl Default for Compressor {
    fn default() -> Self {
        Self {
            on: false,
            threshold_db: -18.0,
            ratio: 3.0,
            attack_ms: 10.0,
            release_ms: 120.0,
            makeup_db: 3.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Chorus {
    pub on: bool,
    pub rate_hz: f32,
    pub depth_ms: f32,
    /// 0 = solo original, 1 = solo efecto.
    pub mix: f32,
}

impl Default for Chorus {
    fn default() -> Self {
        Self {
            on: false,
            rate_hz: 0.8,
            depth_ms: 3.0,
            mix: 0.4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Delay {
    pub on: bool,
    pub time_ms: f32,
    pub feedback: f32,
    pub mix: f32,
}

impl Default for Delay {
    fn default() -> Self {
        Self {
            on: false,
            time_ms: 350.0,
            feedback: 0.3,
            mix: 0.25,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Reverb {
    pub on: bool,
    pub size: f32,
    pub damping: f32,
    pub mix: f32,
}

impl Default for Reverb {
    fn default() -> Self {
        Self {
            on: false,
            size: 0.6,
            damping: 0.5,
            mix: 0.25,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    #[default]
    Chromatic,
    Major,
    Minor,
}

/// Corrección de afinación de una voz (o cualquier instrumento de una sola nota).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Autotune {
    pub on: bool,
    /// Tónica: 0 = Do, 1 = Do#, ... 11 = Si.
    pub key: u8,
    pub scale: Scale,
    /// Cuánto se corrige, de 0 a 1.
    pub amount: f32,
    /// Lo que tarda en llegar a la nota; 0 = salto inmediato (efecto robótico).
    pub speed_ms: f32,
}

impl Default for Autotune {
    fn default() -> Self {
        Self {
            on: false,
            key: 0,
            scale: Scale::Chromatic,
            amount: 1.0,
            speed_ms: 60.0,
        }
    }
}

impl Autotune {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Cómo hay que procesar el audio de una pista antes de mezclarlo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Render {
    pub semitones: i32,
    pub tune: Option<Autotune>,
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
            info: SongInfo::default(),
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
            effects: Effects::default(),
            autotune: Autotune::default(),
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

impl Song {
    /// Lo que hay que calcular para que la pista suene como debe; `None` = tal cual.
    pub fn render_for(&self, track: &Track) -> Option<Render> {
        let semitones = if track.changes_pitch() {
            self.transpose
        } else {
            0
        };
        let tune = (track.autotune.on && track.autotune.amount > 0.0).then_some(track.autotune);
        (semitones != 0 || tune.is_some()).then_some(Render { semitones, tune })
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
