//! Mezcla y salida de audio. El hilo de audio no toma locks ni lee disco:
//! recibe una foto inmutable del arreglo (`Mix`) y se controla con atómicos.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};

use anyhow::{Context, Result, bail};
use arc_swap::ArcSwap;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use serde::{Deserialize, Serialize};

use crate::media::{Asset, Frames};
use crate::model::Song;

/// Destino físico de una salida lógica. `first` empieza en 0.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Output {
    pub first: usize,
    pub stereo: bool,
    /// Retraso extra de esta salida, para alinearla con las demás.
    #[serde(default)]
    pub delay_ms: f32,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            first: 0,
            stereo: true,
            delay_ms: 0.0,
        }
    }
}

impl Output {
    pub fn fits(&self, channels: usize) -> bool {
        self.first + if self.stereo { 2 } else { 1 } <= channels
    }

    pub fn label(&self) -> String {
        if self.stereo {
            format!("{}-{} (estéreo)", self.first + 1, self.first + 2)
        } else {
            format!("{} (mono)", self.first + 1)
        }
    }
}

/// Medidores disponibles para pistas y para canales de salida.
pub const METERS: usize = 64;

/// Tramo de un audio colocado en la línea de tiempo.
struct MixClip {
    start: u64,
    frames: Frames,
    from: usize,
    to: usize,
}

struct MixTrack {
    /// Posición de la pista en la canción, para su medidor.
    index: usize,
    left: f32,
    right: f32,
    output: Output,
    clips: Vec<MixClip>,
}

#[derive(Default)]
pub struct Mix {
    tracks: Vec<MixTrack>,
    pub end: u64,
}

impl Mix {
    pub fn build(
        song: &Song,
        assets: &HashMap<u32, Asset>,
        routes: &HashMap<String, Output>,
        rate: u32,
        channels: usize,
    ) -> Self {
        let any_solo = song.tracks.iter().any(|t| t.solo);
        let mut mix = Mix::default();
        for (index, track) in song.tracks.iter().enumerate() {
            let output = routes.get(&track.bus).copied().unwrap_or_default();
            let delay = (output.delay_ms.max(0.0) as f64 / 1000.0 * rate as f64) as u64;
            let clips: Vec<MixClip> = track
                .clips
                .iter()
                .filter_map(|c| {
                    let asset = assets.get(&c.asset)?;
                    let from = ((c.offset * rate as f64) as usize).min(asset.frames.len());
                    let to = (from + (c.duration(asset.seconds()) * rate as f64) as usize)
                        .min(asset.frames.len());
                    let start = (c.start.max(0.0) * rate as f64).round() as u64 + delay;
                    Some(MixClip {
                        start,
                        frames: asset.frames.clone(),
                        from,
                        to,
                    })
                })
                .collect();
            for clip in &clips {
                mix.end = mix.end.max(clip.start + (clip.to - clip.from) as u64);
            }
            // Si la salida asignada no existe en este equipo se silencia: mandar
            // el click a las principales sería peor que no oírlo.
            let audible = !track.mute && (!any_solo || track.solo) && output.fits(channels);
            if audible {
                mix.tracks.push(MixTrack {
                    index,
                    left: track.gain * (1.0 - track.pan).min(1.0),
                    right: track.gain * (1.0 + track.pan).min(1.0),
                    output,
                    clips,
                });
            }
        }
        mix
    }

    /// Suma en `out` (intercalado, `channels` por cuadro) desde el cuadro `pos`.
    pub fn render(&self, pos: u64, channels: usize, out: &mut [f32], meters: &[AtomicU32]) {
        let frames = (out.len() / channels) as u64;
        for track in &self.tracks {
            let mut peak = 0.0f32;
            if !track.output.fits(channels) {
                continue;
            }
            for clip in &track.clips {
                let start = clip.start;
                let from = pos.max(start);
                let to = (pos + frames).min(start + (clip.to - clip.from) as u64);
                if from >= to {
                    continue;
                }
                let base = clip.from + (from - start) as usize;
                let source = &clip.frames[base..base + (to - from) as usize];
                let target = &mut out[(from - pos) as usize * channels..];
                for (frame, sample) in target.chunks_exact_mut(channels).zip(source) {
                    let (l, r) = (sample[0] * track.left, sample[1] * track.right);
                    peak = peak.max(l.abs()).max(r.abs());
                    if track.output.stereo {
                        frame[track.output.first] += l;
                        frame[track.output.first + 1] += r;
                    } else {
                        frame[track.output.first] += 0.5 * (l + r);
                    }
                }
            }
            if let Some(meter) = meters.get(track.index) {
                raise(meter, peak);
            }
        }
    }
}

/// Los bits de un f32 positivo crecen con su valor, así que sirve `fetch_max`.
fn raise(meter: &AtomicU32, peak: f32) {
    meter.fetch_max(peak.to_bits(), Relaxed);
}

fn take(meter: &AtomicU32) -> f32 {
    f32::from_bits(meter.swap(0, Relaxed))
}

const NO_SEEK: u64 = u64::MAX;

struct Shared {
    mix: ArcSwap<Mix>,
    playing: AtomicBool,
    position: AtomicU64,
    seek: AtomicU64,
    /// Canal (desde 1) en el que suena el tono de prueba; 0 = apagado.
    test_channel: AtomicUsize,
    failed: AtomicBool,
    /// La canción llegó sola al final.
    finished: AtomicBool,
    /// Zona de repetición en cuadros; vacía si `loop_end <= loop_start`.
    loop_start: AtomicU64,
    loop_end: AtomicU64,
    /// Latencia estimada de la salida, en microsegundos.
    latency_us: AtomicU32,
    track_peaks: [AtomicU32; METERS],
    output_peaks: [AtomicU32; METERS],
}

pub struct Engine {
    shared: Arc<Shared>,
    /// Fotos anteriores: se liberan aquí y no en el hilo de audio.
    retired: Vec<Arc<Mix>>,
    _stream: Option<cpal::Stream>,
    pub device_name: String,
    pub rate: u32,
    pub channels: usize,
    /// Tamaño de búfer en cuadros; `None` si lo elige el sistema.
    pub buffer: Option<u32>,
}

pub fn device_names() -> Vec<String> {
    let Ok(devices) = cpal::default_host().output_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| Some(d.description().ok()?.name().to_string()))
        .collect()
}

/// (nombre, canales, frecuencia) de cada salida, para diagnóstico.
pub fn describe_devices() -> Vec<(String, u16, u32)> {
    let Ok(devices) = cpal::default_host().output_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| {
            let config = d.default_output_config().ok()?;
            Some((
                d.description().ok()?.name().to_string(),
                config.channels(),
                config.sample_rate(),
            ))
        })
        .collect()
}

impl Engine {
    /// Motor sin dispositivo, para que la app funcione aunque no haya audio.
    pub fn silent() -> Self {
        Self {
            shared: Arc::new(Shared {
                mix: ArcSwap::from_pointee(Mix::default()),
                playing: AtomicBool::new(false),
                position: AtomicU64::new(0),
                seek: AtomicU64::new(NO_SEEK),
                test_channel: AtomicUsize::new(0),
                failed: AtomicBool::new(false),
                finished: AtomicBool::new(false),
                loop_start: AtomicU64::new(0),
                loop_end: AtomicU64::new(0),
                latency_us: AtomicU32::new(0),
                track_peaks: std::array::from_fn(|_| AtomicU32::new(0)),
                output_peaks: std::array::from_fn(|_| AtomicU32::new(0)),
            }),
            retired: Vec::new(),
            _stream: None,
            device_name: "Sin audio".into(),
            rate: 48_000,
            channels: 2,
            buffer: None,
        }
    }

    /// Abre `preferred` o, si no está conectado, la salida por defecto.
    pub fn open(preferred: Option<&str>, buffer: Option<u32>) -> Result<Self> {
        let host = cpal::default_host();
        let named = preferred.and_then(|name| {
            host.output_devices()
                .ok()?
                .find(|d| d.description().is_ok_and(|desc| desc.name() == name))
        });
        let device = named
            .or_else(|| host.default_output_device())
            .context("No hay salida de audio")?;
        let supported = device.default_output_config()?;

        let mut engine = Self::silent();
        engine.device_name = device.description()?.name().to_string();
        engine.rate = supported.sample_rate();
        engine.channels = supported.channels() as usize;

        let open_with = |size: cpal::BufferSize| {
            let mut config: StreamConfig = supported.config();
            config.buffer_size = size;
            let shared = engine.shared.clone();
            match supported.sample_format() {
                SampleFormat::F32 => build::<f32>(&device, config, shared),
                SampleFormat::I16 => build::<i16>(&device, config, shared),
                SampleFormat::I32 => build::<i32>(&device, config, shared),
                SampleFormat::U16 => build::<u16>(&device, config, shared),
                other => bail!("Formato de salida no soportado: {other}"),
            }
        };
        // Si el dispositivo rechaza el tamaño pedido, se usa el del sistema.
        let fixed = buffer.and_then(|n| Some((n, open_with(cpal::BufferSize::Fixed(n)).ok()?)));
        let (used, stream) = match fixed {
            Some((n, stream)) => (Some(n), stream),
            None => (None, open_with(cpal::BufferSize::Default)?),
        };
        engine.buffer = used;
        stream.play()?;
        engine._stream = Some(stream);
        Ok(engine)
    }

    pub fn has_device(&self) -> bool {
        self._stream.is_some()
    }

    pub fn failed(&self) -> bool {
        self.shared.failed.load(Relaxed)
    }

    pub fn set_mix(&mut self, mix: Mix) {
        let old = self.shared.mix.swap(Arc::new(mix));
        self.retired.push(old);
        self.retired.retain(|m| Arc::strong_count(m) > 1);
    }

    pub fn end_seconds(&self) -> f64 {
        self.shared.mix.load().end as f64 / self.rate as f64
    }

    pub fn playing(&self) -> bool {
        self.shared.playing.load(Relaxed)
    }

    pub fn play(&self) {
        if self.has_device() && !self.failed() {
            self.shared.playing.store(true, Relaxed);
        }
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, Relaxed);
    }

    pub fn stop(&self) {
        self.pause();
        self.seek(0.0);
    }

    pub fn seek(&self, seconds: f64) {
        let frame = (seconds.max(0.0) * self.rate as f64) as u64;
        self.shared.position.store(frame, Relaxed);
        self.shared.seek.store(frame, Relaxed);
    }

    pub fn position(&self) -> f64 {
        self.shared.position.load(Relaxed) as f64 / self.rate as f64
    }

    /// Nivel máximo desde la última lectura.
    pub fn track_peak(&self, track: usize) -> f32 {
        self.shared.track_peaks.get(track).map_or(0.0, take)
    }

    pub fn output_peak(&self, channel: usize) -> f32 {
        self.shared.output_peaks.get(channel).map_or(0.0, take)
    }

    /// `true` una vez cuando la canción terminó sola.
    pub fn take_finished(&self) -> bool {
        self.shared.finished.swap(false, Relaxed)
    }

    /// `None` desactiva la repetición.
    pub fn set_loop(&self, region: Option<(f64, f64)>) {
        let (start, end) = region.map_or((0, 0), |(a, b)| {
            (
                (a.max(0.0) * self.rate as f64) as u64,
                (b.max(0.0) * self.rate as f64) as u64,
            )
        });
        self.shared.loop_start.store(start, Relaxed);
        self.shared.loop_end.store(end, Relaxed);
    }

    /// Latencia de salida que informa el dispositivo, en milisegundos (0 si no la da).
    pub fn latency_ms(&self) -> f32 {
        self.shared.latency_us.load(Relaxed) as f32 / 1000.0
    }

    pub fn test_channel(&self) -> usize {
        self.shared.test_channel.load(Relaxed)
    }

    pub fn set_test_channel(&self, channel: usize) {
        self.shared.test_channel.store(channel, Relaxed);
    }
}

/// Mezcla un bloque desde `position`, volviendo a `region.0` al llegar a `region.1`.
/// Devuelve la posición donde sigue la reproducción.
pub fn render_block(
    mix: &Mix,
    mut position: u64,
    region: Option<(u64, u64)>,
    channels: usize,
    buffer: &mut [f32],
    meters: &[AtomicU32],
) -> u64 {
    let total = buffer.len() / channels;
    let mut done = 0;
    while done < total {
        let mut chunk = total - done;
        // Solo se repite si el cursor está dentro de la zona: si ya la pasó, sigue de largo.
        let wrap = region.filter(|(_, end)| position < *end && (end - position) as usize <= chunk);
        if let Some((_, end)) = wrap {
            chunk = (end - position) as usize;
        }
        mix.render(
            position,
            channels,
            &mut buffer[done * channels..(done + chunk) * channels],
            meters,
        );
        done += chunk;
        position = wrap.map_or(position + chunk as u64, |(start, _)| start);
    }
    position
}

fn build<T>(
    device: &cpal::Device,
    config: StreamConfig,
    shared: Arc<Shared>,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let rate = config.sample_rate as f32;
    let mut buffer: Vec<f32> = Vec::with_capacity(channels * 16_384);
    let mut position = 0u64;
    // Rampa de ~5 ms al reproducir y pausar, para que no haya chasquidos.
    let mut level = 0.0f32;
    let ramp = 1.0 / (0.005 * rate);
    let mut phase = 0.0f32;
    let errors = shared.clone();

    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let timestamp = info.timestamp();
            let latency = timestamp.playback.duration_since(timestamp.callback);
            shared
                .latency_us
                .store(latency.as_micros().min(u32::MAX as u128) as u32, Relaxed);
            buffer.clear();
            buffer.resize(data.len(), 0.0);

            let seek = shared.seek.swap(NO_SEEK, Relaxed);
            if seek != NO_SEEK {
                position = seek;
                level = 0.0;
            }
            let playing = shared.playing.load(Relaxed);
            if playing || level > 0.0 {
                let mix = shared.mix.load();
                let (loop_start, loop_end) = (
                    shared.loop_start.load(Relaxed),
                    shared.loop_end.load(Relaxed),
                );
                let region = (playing && loop_end > loop_start).then_some((loop_start, loop_end));
                position = render_block(
                    &mix,
                    position,
                    region,
                    channels,
                    &mut buffer,
                    &shared.track_peaks,
                );
                for frame in buffer.chunks_exact_mut(channels) {
                    level = (level + if playing { ramp } else { -ramp }).clamp(0.0, 1.0);
                    frame.iter_mut().for_each(|s| *s *= level);
                }
                if playing && position >= mix.end {
                    shared.playing.store(false, Relaxed);
                    shared.finished.store(true, Relaxed);
                    position = 0;
                    level = 0.0;
                }
                // Si llegó un salto mientras se mezclaba, manda el salto.
                if shared.seek.load(Relaxed) == NO_SEEK {
                    shared.position.store(position, Relaxed);
                }
            }

            let test = shared.test_channel.load(Relaxed);
            if test > 0 && test <= channels {
                for frame in buffer.chunks_exact_mut(channels) {
                    phase = (phase + 440.0 / rate).fract();
                    frame[test - 1] += 0.2 * (phase * std::f32::consts::TAU).sin();
                }
            }

            for frame in buffer.chunks_exact(channels) {
                for (meter, sample) in shared.output_peaks.iter().zip(frame) {
                    raise(meter, sample.abs());
                }
            }

            for (out, sample) in data.iter_mut().zip(&buffer) {
                *out = T::from_sample(sample.clamp(-1.0, 1.0));
            }
        },
        move |error: cpal::Error| {
            if !matches!(
                error.kind(),
                cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied
            ) {
                errors.failed.store(true, Relaxed);
                errors.playing.store(false, Relaxed);
            }
            eprintln!("Audio: {error}");
        },
        None,
    )?;
    Ok(stream)
}
