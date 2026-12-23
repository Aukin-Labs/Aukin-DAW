//! Decodificación de audio a estéreo f32 en memoria, ya a la frecuencia de la salida.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use lewton::inside_ogg::OggStreamReader;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use crate::model::Render;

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
    /// El audio con otro tono o afinado, y con qué ajustes se calculó; ver `pitch`.
    pub processed: Option<(Render, Frames)>,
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
            processed: None,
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

/// Primer y segundo canal de un archivo; los mono se duplican.
fn decode(bytes: Arc<Vec<u8>>, file_name: &str) -> Result<(Vec<[f32; 2]>, u32)> {
    let (interleaved, channels, rate) = decode_interleaved(bytes, file_name)?;
    let frames = interleaved
        .chunks_exact(channels)
        .map(|f| [f[0], if channels > 1 { f[1] } else { f[0] }])
        .collect();
    Ok((frames, rate))
}

/// Separa un `.mogg` (multitrack de Rock Band: cabecera + Ogg Vorbis de varios canales)
/// en archivos WAV mono o estéreo, con la etiqueta de los canales que usa cada uno.
pub fn split_mogg(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    let (planes, rate) =
        decode_vorbis(mogg_audio(bytes)?).context("no se pudo decodificar el .mogg")?;
    Ok(group_channels(&planes)
        .into_iter()
        .map(|group| {
            let label = match group[..] {
                [a, b] => format!("canales {}-{}", a + 1, b + 1),
                _ => format!("canal {}", group[0] + 1),
            };
            let used: Vec<&[f32]> = group.iter().map(|&c| planes[c].as_slice()).collect();
            (label, wav16(&used, rate))
        })
        .collect())
}

/// Un plano por canal. Se usa `lewton` porque Symphonia no decodifica Vorbis de más
/// de 8 canales, y estos multitracks suelen traer 12 o más.
fn decode_vorbis(ogg: &[u8]) -> Result<(Vec<Vec<f32>>, u32)> {
    let mut reader = OggStreamReader::new(Cursor::new(ogg))?;
    let rate = reader.ident_hdr.audio_sample_rate;
    let mut planes = vec![Vec::new(); usize::from(reader.ident_hdr.audio_channels)];
    while let Some(packet) = reader.read_dec_packet_generic::<Vec<Vec<f32>>>()? {
        for (plane, samples) in planes.iter_mut().zip(packet) {
            plane.extend(samples);
        }
    }
    if planes.first().is_none_or(Vec::is_empty) {
        bail!("el archivo no contiene audio");
    }
    Ok((planes, rate))
}

/// La parte Ogg de un `.mogg`. Solo se admiten los que no están cifrados.
fn mogg_audio(bytes: &[u8]) -> Result<&[u8]> {
    let word = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let (Some(version), Some(offset)) = (word(0), word(4)) else {
        bail!("el archivo .mogg está incompleto");
    };
    if version != 0x0A {
        bail!("el .mogg está cifrado (versión {version}); solo se abren los no cifrados");
    }
    bytes
        .get(offset as usize..)
        .filter(|ogg| ogg.starts_with(b"OggS"))
        .context("el .mogg no contiene audio Ogg donde indica su cabecera")
}

/// El `.mogg` no dice qué hay en cada canal. Dos canales vecinos muy parecidos se toman
/// como un par estéreo; el resto queda mono. Los canales en silencio se descartan.
fn group_channels(planes: &[Vec<f32>]) -> Vec<Vec<usize>> {
    let energy =
        |a: &[f32], b: &[f32]| -> f64 { a.iter().zip(b).map(|(&x, &y)| x as f64 * y as f64).sum() };
    let alike = |a: &[f32], b: &[f32]| energy(a, b) > 0.5 * (energy(a, a) * energy(b, b)).sqrt();
    let silent = |p: &[f32]| p.iter().all(|s| s.abs() < 0.001);
    let mut groups = Vec::new();
    let mut i = 0;
    while i < planes.len() {
        if silent(&planes[i]) {
            i += 1;
        } else if i + 1 < planes.len() && alike(&planes[i], &planes[i + 1]) {
            groups.push(vec![i, i + 1]);
            i += 2;
        } else {
            groups.push(vec![i]);
            i += 1;
        }
    }
    groups
}

/// WAV PCM de 16 bits con un plano por canal.
fn wav16(planes: &[&[f32]], rate: u32) -> Vec<u8> {
    let channels = planes.len() as u16;
    let frames = planes.first().map_or(0, |p| p.len());
    let data = (frames * planes.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for i in 0..frames {
        for plane in planes {
            let sample = (plane[i].clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
            out.extend_from_slice(&sample.to_le_bytes());
        }
    }
    out
}

/// WAV estéreo de 32 bits en coma flotante: lo que reciben las herramientas externas.
pub fn wav_float(frames: &[[f32; 2]], rate: u32) -> Vec<u8> {
    let data = (frames.len() * 8) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&3u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 8).to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in frames.iter().flatten() {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

/// Todas las muestras intercaladas, con la cantidad de canales y la frecuencia.
fn decode_interleaved(bytes: Arc<Vec<u8>>, file_name: &str) -> Result<(Vec<f32>, usize, u32)> {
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

    let mut samples = Vec::new();
    let mut channels = 0;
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
        channels = buffer.spec().channels().count();
        buffer.copy_to_vec_interleaved(&mut interleaved);
        samples.extend_from_slice(&interleaved);
    }
    if samples.is_empty() || channels == 0 || rate == 0 {
        bail!("el archivo no contiene audio");
    }
    Ok((samples, channels, rate))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unencrypted_mogg_is_accepted() {
        let mut file = vec![0x0A, 0, 0, 0, 8, 0, 0, 0];
        file.extend_from_slice(b"OggS");
        assert_eq!(mogg_audio(&file).unwrap(), b"OggS");
        file[0] = 0x0B;
        assert!(
            mogg_audio(&file)
                .unwrap_err()
                .to_string()
                .contains("cifrado")
        );
        assert!(mogg_audio(&[0x0A, 0, 0]).is_err());
        assert!(mogg_audio(&[0x0A, 0, 0, 0, 200, 0, 0, 0]).is_err());
    }

    #[test]
    fn similar_neighbours_become_stereo() {
        let a = vec![0.5, -0.5, 0.5, -0.5];
        let b = vec![0.5, 0.5, -0.5, -0.5];
        let silence = vec![0.0; 4];
        let planes = [a.clone(), b.clone(), b, silence, a];
        assert_eq!(group_channels(&planes), [vec![0], vec![1, 2], vec![4]]);
    }

    #[test]
    fn written_wav_is_read_back() {
        let (left, right) = ([0.5f32, -0.5], [0.25f32, 2.0]);
        let wav = wav16(&[&left, &right], 44_100);
        let (samples, channels, rate) = decode_interleaved(Arc::new(wav), "a.wav").unwrap();
        assert_eq!((channels, rate, samples.len()), (2, 44_100, 4));
        assert!((samples[1] - 0.25).abs() < 0.001 && samples[3] > 0.999);
    }
}
