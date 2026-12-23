//! Mezcla y salida de audio. El hilo de audio no toma locks ni lee disco:
//! recibe una foto inmutable del arreglo (`Mix`) y se controla con atómicos.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use arc_swap::ArcSwap;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use serde::{Deserialize, Serialize};

use crate::effects;
use crate::media::{Asset, Frames};
use crate::model::{Effects, Song, TempoMap};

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
    effects: Option<Rack>,
}

/// Cuadros que se procesan de una vez en los efectos.
const BLOCK: usize = 512;

/// Efectos de una pista. El estado pasa de una mezcla a la siguiente para que las colas no
/// se corten al mover un control; solo lo toca el hilo de audio.
struct Rack {
    settings: Effects,
    state: Option<Arc<Mutex<effects::State>>>,
}

impl MixTrack {
    /// Suma en `target` (estéreo o lo que se le pida) los clips que suenan desde `pos`.
    fn read(&self, pos: u64, frames: u64, mut write: impl FnMut(usize, [f32; 2])) {
        for clip in &self.clips {
            let start = clip.start;
            let from = pos.max(start);
            let to = (pos + frames).min(start + (clip.to - clip.from) as u64);
            if from >= to {
                continue;
            }
            let base = clip.from + (from - start) as usize;
            let source = &clip.frames[base..base + (to - from) as usize];
            for (at, sample) in ((from - pos) as usize..).zip(source) {
                write(at, *sample);
            }
        }
    }
}

/// Click generado sobre el mapa de pulsos, por la salida «Click».
struct Click {
    map: TempoMap,
    beats_per_bar: i64,
    rate: f64,
    output: Output,
    delay: u64,
}

const CLICK_SECONDS: f64 = 0.03;

/// Onda del click `seconds` después de su pulso.
fn blip(seconds: f64, accent: bool) -> f32 {
    if !(0.0..CLICK_SECONDS).contains(&seconds) {
        return 0.0;
    }
    let pitch = if accent { 1600.0 } else { 1000.0 };
    let wave = (seconds * pitch * std::f64::consts::TAU).cos();
    (0.5 * wave * (1.0 - seconds / CLICK_SECONDS)) as f32
}

impl Click {
    /// Muestra del click en el segundo `time` de la canción. El primero de cada compás
    /// suena más agudo.
    fn sample(&self, time: f64) -> f32 {
        // El margen evita saltarse un pulso por redondeo.
        let beat = (self.map.beat_at(time) + 1e-6).floor();
        let accent = (beat as i64).rem_euclid(self.beats_per_bar) == 0;
        blip((time - self.map.time_at(beat)).max(0.0), accent)
    }

    /// Cuadros que dura un pulso de la cuenta previa a partir del cuadro `position`.
    fn count_period(&self, position: u64) -> f64 {
        let beat = self.map.beat_at(position as f64 / self.rate).floor();
        (self.map.time_at(beat + 4.0) - self.map.time_at(beat)) / 4.0 * self.rate
    }

    fn add(&self, frame: &mut [f32], sample: f32) {
        frame[self.output.first] += sample;
        if self.output.stereo {
            frame[self.output.first + 1] += sample;
        }
    }
}

#[derive(Default)]
pub struct Mix {
    tracks: Vec<MixTrack>,
    /// `None` si la salida «Click» no existe en este equipo.
    click: Option<Click>,
    /// El click suena durante la canción (la cuenta suena aunque esté apagado).
    click_on: bool,
    /// Pulsos de la cuenta previa.
    count_beats: u32,
    pub end: u64,
    /// Cuadros que siguen sonando los efectos después del final.
    pub tail: u64,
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
        let output = routes.get("Click").copied().unwrap_or_default();
        if output.fits(channels) && song.bpm > 0.0 {
            let beats_per_bar = song.beats_per_bar.max(1);
            mix.click = Some(Click {
                map: song.tempo_map(),
                beats_per_bar: i64::from(beats_per_bar),
                rate: rate as f64,
                output,
                delay: (output.delay_ms.max(0.0) as f64 / 1000.0 * rate as f64) as u64,
            });
            mix.click_on = song.click;
            mix.count_beats = song.count_in * beats_per_bar;
        }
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
                    // Mientras se calcula un ajuste nuevo sigue sonando el anterior.
                    let frames = match &asset.processed {
                        Some((_, processed)) if song.render_for(track).is_some() => processed,
                        _ => &asset.frames,
                    };
                    Some(MixClip {
                        start,
                        frames: frames.clone(),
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
                if track.effects.any() {
                    let tail = (track.effects.tail() * rate as f64) as u64;
                    mix.tail = mix.tail.max(tail);
                }
                mix.tracks.push(MixTrack {
                    effects: track.effects.any().then_some(Rack {
                        settings: track.effects,
                        state: None,
                    }),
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

    /// Da estado a los efectos: el de la mezcla anterior si la pista ya los tenía.
    /// Pide memoria, así que se llama fuera del hilo de audio.
    pub fn attach_effects(&mut self, previous: Option<&Mix>, rate: u32) {
        for track in &mut self.tracks {
            let Some(rack) = &mut track.effects else {
                continue;
            };
            let kept = previous
                .and_then(|mix| mix.tracks.iter().find(|t| t.index == track.index))
                .and_then(|t| t.effects.as_ref()?.state.clone());
            rack.state =
                Some(kept.unwrap_or_else(|| Arc::new(Mutex::new(effects::State::new(rate)))));
        }
    }

    /// Borra las colas de los efectos, al saltar o al volver a reproducir.
    pub fn reset_effects(&self) {
        for state in self
            .tracks
            .iter()
            .filter_map(|t| t.effects.as_ref()?.state.as_ref())
        {
            if let Ok(mut state) = state.try_lock() {
                state.reset();
            }
        }
    }

    /// Suma en `out` (intercalado, `channels` por cuadro) desde el cuadro `pos`.
    pub fn render(&self, pos: u64, channels: usize, out: &mut [f32], meters: &[AtomicU32]) {
        let frames = (out.len() / channels) as u64;
        if let Some(click) = self.click.as_ref().filter(|_| self.click_on) {
            for (at, frame) in (pos..).zip(out.chunks_exact_mut(channels)) {
                if let Some(time) = at.checked_sub(click.delay) {
                    click.add(frame, click.sample(time as f64 / click.rate));
                }
            }
        }
        for track in &self.tracks {
            let mut peak = 0.0f32;
            if !track.output.fits(channels) {
                continue;
            }
            let mut put = |at: usize, sample: [f32; 2]| {
                let (l, r) = (sample[0] * track.left, sample[1] * track.right);
                peak = peak.max(l.abs()).max(r.abs());
                let frame = &mut out[at * channels..(at + 1) * channels];
                if track.output.stereo {
                    frame[track.output.first] += l;
                    frame[track.output.first + 1] += r;
                } else {
                    frame[track.output.first] += 0.5 * (l + r);
                }
            };
            let rack = track.effects.as_ref().and_then(|rack| {
                let state = rack.state.as_ref()?.try_lock().ok()?;
                Some((rack.settings, state))
            });
            match rack {
                None => track.read(pos, frames, put),
                // Con efectos se procesa todo el bloque, también sin audio: suenan las colas.
                Some((settings, mut state)) => {
                    let mut scratch = [[0.0f32; 2]; BLOCK];
                    for offset in (0..frames as usize).step_by(BLOCK) {
                        let length = BLOCK.min(frames as usize - offset);
                        let block = &mut scratch[..length];
                        block.fill([0.0; 2]);
                        track.read(pos + offset as u64, length as u64, |at, sample| {
                            block[at][0] += sample[0];
                            block[at][1] += sample[1];
                        });
                        state.process(&settings, block);
                        for (at, sample) in block.iter().enumerate() {
                            put(offset + at, *sample);
                        }
                    }
                }
            }
            if let Some(meter) = meters.get(track.index) {
                raise(meter, peak);
            }
        }
    }
}

impl Mix {
    /// Duración de la cuenta previa, en cuadros, si se reproduce desde `position`.
    pub fn count_in(&self, position: u64) -> u64 {
        self.click.as_ref().map_or(0, |click| {
            (click.count_period(position) * f64::from(self.count_beats)).round() as u64
        })
    }

    /// Escribe la cuenta previa a partir del cuadro `elapsed` de la cuenta y devuelve
    /// cuántos cuadros de `out` ocupó; el resto es para la canción.
    pub fn render_count_in(
        &self,
        position: u64,
        elapsed: u64,
        channels: usize,
        out: &mut [f32],
    ) -> usize {
        let Some(click) = &self.click else { return 0 };
        let left = self.count_in(position).saturating_sub(elapsed);
        let used = (out.len() / channels).min(usize::try_from(left).unwrap_or(usize::MAX));
        let period = click.count_period(position);
        for (at, frame) in (elapsed..).zip(out.chunks_exact_mut(channels).take(used)) {
            let beat = ((at as f64 + 0.5) / period).floor();
            let seconds = (at as f64 - beat * period).max(0.0) / click.rate;
            let accent = (beat as i64).rem_euclid(click.beats_per_bar) == 0;
            click.add(frame, blip(seconds, accent));
        }
        used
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

    pub fn set_mix(&mut self, mut mix: Mix) {
        mix.attach_effects(Some(&self.shared.mix.load()), self.rate);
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
    let mut was_playing = false;
    // Cuadros de cuenta previa ya tocados; `None` si no se está contando.
    let mut counting: Option<u64> = None;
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
            if seek != NO_SEEK || (playing && !was_playing) {
                shared.mix.load().reset_effects();
            }
            if playing && !was_playing {
                counting = Some(0);
            } else if !playing {
                counting = None;
            }
            was_playing = playing;
            if playing || level > 0.0 {
                let mix = shared.mix.load();
                let (loop_start, loop_end) = (
                    shared.loop_start.load(Relaxed),
                    shared.loop_end.load(Relaxed),
                );
                let region = (playing && loop_end > loop_start).then_some((loop_start, loop_end));
                let mut counted = 0;
                if let Some(elapsed) = counting {
                    counted = mix.render_count_in(position, elapsed, channels, &mut buffer);
                    let elapsed = elapsed + counted as u64;
                    counting = (elapsed < mix.count_in(position)).then_some(elapsed);
                }
                position = render_block(
                    &mix,
                    position,
                    region,
                    channels,
                    &mut buffer[counted * channels..],
                    &shared.track_peaks,
                );
                for frame in buffer.chunks_exact_mut(channels) {
                    level = (level + if playing { ramp } else { -ramp }).clamp(0.0, 1.0);
                    frame.iter_mut().for_each(|s| *s *= level);
                }
                if playing && position >= mix.end + mix.tail {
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
