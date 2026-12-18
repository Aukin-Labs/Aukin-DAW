//! Decodificación de audio a estéreo f32 en memoria, ya a la frecuencia de la salida.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

pub type Frames = Arc<Vec<[f32; 2]>>;

/// Resolución de la forma de onda dibujada.
pub const PEAKS_PER_SECOND: usize = 100;

#[derive(Clone)]
pub struct Asset {
    /// Archivo original, tal como se guarda dentro del `.aukin`.
    pub bytes: Arc<Vec<u8>>,
    pub frames: Frames,
    pub rate: u32,
    pub peaks: Arc<Vec<f32>>,
}

impl Asset {
    pub fn load(bytes: Arc<Vec<u8>>, file_name: &str, target_rate: u32) -> Result<Self> {
        let (frames, source_rate) = decode(bytes.clone(), file_name)
            .with_context(|| format!("No se pudo leer {file_name}"))?;
        let frames = resample(frames, source_rate, target_rate);
        let per_peak = (target_rate as usize / PEAKS_PER_SECOND).max(1);
        let peaks = frames
            .chunks(per_peak)
            .map(|c| {
                c.iter()
                    .fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()))
            })
            .collect();
        Ok(Self {
            bytes,
            frames: Arc::new(frames),
            rate: target_rate,
            peaks: Arc::new(peaks),
        })
    }

    pub fn seconds(&self) -> f64 {
        self.frames.len() as f64 / self.rate as f64
    }
}

struct SharedBytes(Arc<Vec<u8>>);

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

fn decode(bytes: Arc<Vec<u8>>, file_name: &str) -> Result<(Vec<[f32; 2]>, u32)> {
    let source = MediaSourceStream::new(
        Box::new(Cursor::new(SharedBytes(bytes))),
        Default::default(),
    );
    let mut hint = Hint::new();
    if let Some(ext) = Path::new(file_name).extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe().probe(
        &hint,
        source,
        FormatOptions::default(),
        MetadataOptions::default(),
    )?;
    let track = format
        .default_track(TrackType::Audio)
        .context("sin pista de audio")?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .context("códec desconocido")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())?;
    let track_id = track.id;

    let mut frames = Vec::new();
    let mut rate = 0;
    let mut interleaved: Vec<f32> = Vec::new();
    while let Some(packet) = format.next_packet()? {
        if packet.track_id != track_id {
            continue;
        }
        let buffer = match decoder.decode(&packet) {
            Ok(buffer) => buffer,
            // Un paquete dañado no debe impedir cargar el resto.
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.into()),
        };
        rate = buffer.spec().rate();
        let channels = buffer.spec().channels().count();
        buffer.copy_to_vec_interleaved(&mut interleaved);
        frames.extend(
            interleaved
                .chunks_exact(channels)
                .map(|f| [f[0], if channels > 1 { f[1] } else { f[0] }]),
        );
    }
    if frames.is_empty() || rate == 0 {
        bail!("el archivo no contiene audio");
    }
    Ok((frames, rate))
}

/// Interpolación cúbica (Catmull-Rom). Suficiente para 44,1 <-> 48 kHz.
fn resample(input: Vec<[f32; 2]>, from: u32, to: u32) -> Vec<[f32; 2]> {
    if from == to {
        return input;
    }
    let step = from as f64 / to as f64;
    let len = (input.len() as f64 / step).round() as usize;
    let last = input.len() as isize - 1;
    let at = |i: isize| input[i.clamp(0, last) as usize];
    (0..len)
        .map(|n| {
            let pos = n as f64 * step;
            let i = pos as isize;
            let t = (pos - i as f64) as f32;
            let (a, b, c, d) = (at(i - 1), at(i), at(i + 1), at(i + 2));
            std::array::from_fn(|ch| {
                let (a, b, c, d) = (a[ch], b[ch], c[ch], d[ch]);
                b + 0.5
                    * t
                    * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
            })
        })
        .collect()
}
