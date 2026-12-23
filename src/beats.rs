//! Detección de pulsos en una grabación con el modelo Beat This! (pequeño, incrustado en el
//! programa; ver `assets/models`), afinada contra los golpes del audio.

use std::collections::HashMap;

use anyhow::{Result, anyhow, bail};
use beat_this::{BeatThis, Model, Tensor};
use rten::{Model as Graph, NodeId, ValueOrView, ValueView};
use rten_tensor::Layout;
use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

const MEL_MODEL: &[u8] = include_bytes!("../assets/models/mel_spectrogram.onnx");
const BEAT_MODEL: &[u8] = include_bytes!("../assets/models/beat_this_small.onnx");

/// Lo que se encontró en la grabación.
pub struct Detection {
    /// Segundos de cada pulso.
    pub beats: Vec<f64>,
    pub meter: Option<Meter>,
}

/// Compás más frecuente.
#[derive(Debug, PartialEq)]
pub struct Meter {
    pub beats_per_bar: u32,
    /// Segundo de un primer tiempo: desde él se cuentan los compases.
    pub first_beat: f64,
    /// Parte de los primeros tiempos oídos que caen donde dice este compás (0 a 1).
    pub agreement: f64,
}

pub fn detect(mono: &[f32], rate: u32) -> Result<Detection> {
    if (mono.len() as f64) < rate as f64 * 8.0 {
        bail!("se necesitan al menos 8 segundos de audio");
    }
    let peak = mono.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak <= 0.0 {
        bail!("no se oyen golpes en esta pista");
    }
    let level: Vec<f32> = mono.iter().map(|s| s * 0.7 / peak).collect();

    let mut model = BeatThis::from_models(Embedded::load(MEL_MODEL)?, Embedded::load(BEAT_MODEL)?);
    let analysis = model.analyze_audio(&level, rate)?;
    let seconds = |times: &[f32]| times.iter().map(|&t| f64::from(t)).collect::<Vec<_>>();
    // En el silencio del principio y del final no hay pulsos, aunque el modelo los suponga.
    let loud = |s: &f32| s.abs() > 0.014;
    let first = level.iter().position(loud).unwrap_or(0) as f64 / f64::from(rate);
    let last = level.iter().rposition(loud).unwrap_or(0) as f64 / f64::from(rate);
    let mut heard = seconds(&analysis.beats);
    heard.retain(|&t| t >= first - 0.07 && t <= last);
    let mut beats = regularize(&heard);
    let downbeats = seconds(&analysis.downbeats);
    if beats.len() < 8 {
        bail!("no se encontró un pulso regular");
    }
    // Compases de 2 y pulso lento: es un rock a medio tiempo, se cuenta al doble.
    let halved = half_bars(&beats, &downbeats)
        && (beats[beats.len() - 1] - beats[0]) / (beats.len() - 1) as f64 > 60.0 / 90.0;
    if halved {
        beats = doubled(&beats);
    }
    // El compás se cuenta antes de afinar: los índices no cambian al mover los pulsos.
    let meter = meter(&beats, &downbeats);
    let beats = smooth(&align(&beats, &level, rate)?);
    let meter = meter.map(|(beats_per_bar, first, agreement)| Meter {
        beats_per_bar,
        first_beat: first_bar(&beats, first, beats_per_bar),
        agreement,
    });
    Ok(Detection { beats, meter })
}

/// Iguala el pulso al de la mayoría: rellena los huecos (pasajes a la mitad o sin golpes) y
/// quita los pulsos de más (pasajes al doble).
fn regularize(beats: &[f64]) -> Vec<f64> {
    let mut gaps: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    if gaps.is_empty() {
        return beats.to_vec();
    }
    gaps.sort_by(f64::total_cmp);
    let usual = gaps[gaps.len() / 2];
    let mut even = vec![beats[0]];
    for &beat in &beats[1..] {
        let last = even[even.len() - 1];
        let gap = beat - last;
        if gap < 0.65 * usual {
            continue;
        }
        if gap > 1.6 * usual {
            let parts = (gap / usual).round() as usize;
            even.extend((1..parts).map(|i| last + gap * i as f64 / parts as f64));
        }
        even.push(beat);
    }
    even
}

/// Agrega un pulso entre cada dos.
fn doubled(beats: &[f64]) -> Vec<f64> {
    let mut all: Vec<f64> = beats
        .windows(2)
        .flat_map(|w| [w[0], (w[0] + w[1]) / 2.0])
        .collect();
    all.extend(beats.last());
    all
}

/// Lleva el compás 1 al principio de la canción, también cuando los pulsos empiezan tarde:
/// antes del primero el mapa sigue a la misma velocidad.
fn first_bar(beats: &[f64], first: usize, beats_per_bar: u32) -> f64 {
    let span = (beats.len() - 1).min(8);
    let bar = f64::from(beats_per_bar) * (beats[span] - beats[0]) / span as f64;
    beats[first] - (beats[first] / bar).floor() * bar
}

/// Si los primeros tiempos llegan casi siempre cada 2 pulsos.
fn half_bars(beats: &[f64], downbeats: &[f64]) -> bool {
    let marks: Vec<usize> = downbeats.iter().map(|&d| nearest(beats, d)).collect();
    common(marks.windows(2).map(|w| w[1] - w[0])) == Some(2)
}

/// Pulsos por compás, índice del primer pulso que abre compás y parte de acuerdo.
fn meter(beats: &[f64], downbeats: &[f64]) -> Option<(u32, usize, f64)> {
    let usual = (beats[beats.len() - 1] - beats[0]) / (beats.len() - 1) as f64;
    let marks: Vec<usize> = downbeats
        .iter()
        .filter_map(|&d| {
            let i = nearest(beats, d);
            ((beats[i] - d).abs() < usual / 2.0).then_some(i)
        })
        .collect();
    let bar = common(marks.windows(2).map(|w| w[1] - w[0]))?;
    if !(2..=12).contains(&bar) {
        return None;
    }
    let phase = common(marks.iter().map(|i| i % bar))?;
    let agree = marks.iter().filter(|&&i| i % bar == phase).count();
    let agreement = agree as f64 / marks.len() as f64;
    // Las marcas cada 2 pulsos son medios compases de 4: manda la primera que se oye.
    if bar == 2 {
        let first = marks.iter().find(|&&i| i % 2 == phase)?;
        return Some((4, first % 4, agreement));
    }
    Some((bar as u32, phase, agreement))
}

fn common(values: impl Iterator<Item = usize>) -> Option<usize> {
    let mut count = HashMap::new();
    for value in values {
        *count.entry(value).or_insert(0usize) += 1;
    }
    count
        .into_iter()
        .max_by_key(|&(value, n)| (n, std::cmp::Reverse(value)))
        .map(|(value, _)| value)
}

fn nearest(times: &[f64], time: f64) -> usize {
    let after = times.partition_point(|&t| t < time).min(times.len() - 1);
    let before = after.saturating_sub(1);
    if time - times[before] <= times[after] - time {
        before
    } else {
        after
    }
}

/// El modelo marca en cuadros de 20 ms y suele ir algo tarde: corre todos los pulsos lo que
/// en la mediana los separa del golpe y luego ajusta cada uno al golpe que tenga al lado.
fn align(beats: &[f64], mono: &[f32], rate: u32) -> Result<Vec<f64>> {
    let attacks = attacks(mono, rate)?;
    if attacks.is_empty() {
        return Ok(beats.to_vec());
    }
    let mut offsets: Vec<f64> = beats
        .iter()
        .filter_map(|&beat| {
            let from = attacks.partition_point(|a| a.0 < beat - 0.07);
            attacks[from..]
                .iter()
                .take_while(|a| a.0 <= beat + 0.04)
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|a| a.0 - beat)
        })
        .collect();
    let shift = if offsets.len() * 4 >= beats.len() {
        offsets.sort_by(f64::total_cmp);
        offsets[offsets.len() / 2]
    } else {
        0.0
    };
    let times: Vec<f64> = attacks.iter().map(|a| a.0).collect();
    Ok(beats
        .iter()
        .map(|&beat| {
            let moved = beat + shift;
            let attack = times[nearest(&times, moved)];
            if (attack - moved).abs() <= 0.025 {
                attack
            } else {
                moved
            }
        })
        .collect())
}

/// Segundo y fuerza de cada golpe: los cambios bruscos del espectro.
fn attacks(mono: &[f32], rate: u32) -> Result<Vec<(f64, f64)>> {
    // Unos 172 cuadros por segundo, con ventanas de 23 ms.
    let hop = (rate as usize / 172).max(1);
    let window = (hop * 4).next_power_of_two();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(window);
    let shape: Vec<f32> = (0..window)
        .map(|i| 0.5 - 0.5 * (i as f32 / window as f32 * std::f32::consts::TAU).cos())
        .collect();
    let mut buffer = vec![Complex::new(0.0, 0.0); window];
    let mut previous = vec![0.0f32; window / 2];
    let mut flux = Vec::new();
    for start in (0..mono.len().saturating_sub(window)).step_by(hop) {
        for ((out, sample), w) in buffer.iter_mut().zip(&mono[start..]).zip(&shape) {
            *out = Complex::new(sample * w, 0.0);
        }
        fft.process(&mut buffer);
        let mut rise = 0.0f64;
        for (before, value) in previous.iter_mut().zip(&buffer) {
            let level = (100.0 * value.norm()).ln_1p();
            rise += f64::from((level - *before).max(0.0));
            *before = level;
        }
        flux.push(if start == 0 { 0.0 } else { rise });
    }
    let n = flux.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    let mean = flux.iter().sum::<f64>() / n as f64;
    let deviation = (flux.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n as f64).sqrt();
    // El golpe entra por el borde de la ventana: cae después de su centro.
    let time = |f: usize| (f * hop + window * 3 / 4) as f64 / rate as f64;
    Ok((0..n)
        .filter(|&i| {
            let near = &flux[i.saturating_sub(8)..(i + 9).min(n)];
            flux[i] > mean + 1.5 * deviation && near.iter().all(|&v| v <= flux[i])
        })
        .map(|i| (time(i), flux[i]))
        .collect())
}

/// Quita el temblor del detector sin borrar los cambios de tempo.
fn smooth(times: &[f64]) -> Vec<f64> {
    let last = times.len() - 1;
    let at = |i: isize| {
        if i < 0 {
            2.0 * times[0] - times[(-i) as usize]
        } else if i as usize > last {
            2.0 * times[last] - times[2 * last - i as usize]
        } else {
            times[i as usize]
        }
    };
    (0..times.len() as isize)
        .map(|i| {
            0.1 * at(i - 2) + 0.2 * at(i - 1) + 0.4 * at(i) + 0.2 * at(i + 1) + 0.1 * at(i + 2)
        })
        .collect()
}

/// Un modelo ONNX cargado desde la memoria; `beat_this` solo sabe cargarlos desde archivo.
struct Embedded(Graph);

impl Embedded {
    fn load(bytes: &'static [u8]) -> Result<Self> {
        Ok(Self(Graph::load_static_slice(bytes)?))
    }
}

impl Model for Embedded {
    fn run(&mut self, inputs: &[(&str, &Tensor)]) -> Result<HashMap<String, Tensor>> {
        let inputs = inputs
            .iter()
            .map(|(name, tensor)| {
                let view = ValueView::from_shape(tensor.shape.as_slice(), tensor.data.as_slice())
                    .map_err(|e| anyhow!("entrada {name}: {e}"))?;
                Ok((self.0.node_id(name)?, ValueOrView::from(view)))
            })
            .collect::<Result<Vec<(NodeId, ValueOrView)>>>()?;
        let ids = self.0.output_ids().to_vec();
        let outputs = self.0.run(inputs, &ids, None)?;
        ids.iter()
            .zip(outputs)
            .map(|(&id, value)| {
                let name = self
                    .0
                    .node_info(id)
                    .and_then(|info| info.name().map(str::to_string))
                    .ok_or_else(|| anyhow!("salida del modelo sin nombre"))?;
                let tensor = value
                    .into_tensor::<f32>()
                    .ok_or_else(|| anyhow!("la salida {name} no es f32"))?;
                let shape = tensor.shape().to_vec();
                let data = tensor.into_data();
                Ok((name, Tensor { shape, data }))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    /// Batería de juguete: bombo en 1 y 3, caja en 2 y 4, platillo en todos.
    fn drums(beats: &[f64]) -> Vec<f32> {
        let mut audio = vec![0.0f32; (beats[beats.len() - 1] + 1.0) as usize * RATE as usize];
        let mut noise = 1u32;
        for (n, &beat) in beats.iter().enumerate() {
            let start = (beat * f64::from(RATE)).round() as usize;
            for (i, sample) in audio[start..].iter_mut().take(8000).enumerate() {
                noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let white = (noise >> 16) as f32 / 32_768.0 - 1.0;
                let t = i as f32 / RATE as f32;
                let kick = (t * 60.0 * std::f32::consts::TAU).sin() * (-t * 25.0).exp();
                let hit = match n % 4 {
                    0 => kick * 1.0,
                    2 => kick * 0.7,
                    _ => white * (-t * 30.0).exp() * 0.6,
                };
                *sample += hit + white * (-t * 120.0).exp() * 0.2;
            }
        }
        audio
    }

    #[test]
    fn follows_drums_whose_tempo_drifts() {
        let mut expected = vec![1.0];
        for i in 0..64 {
            // De 120 a 130 pulsos por minuto.
            let bpm = 120.0 + 0.16 * f64::from(i);
            expected.push(expected[expected.len() - 1] + 60.0 / bpm);
        }
        let found = detect(&drums(&expected), RATE).unwrap();
        assert!(
            found.beats.len().abs_diff(expected.len()) <= 2,
            "{} pulsos",
            found.beats.len()
        );
        let errors: Vec<f64> = found
            .beats
            .iter()
            .map(|&beat| beat - expected[nearest(&expected, beat)])
            .collect();
        let worst = errors.iter().fold(0.0f64, |m, e| m.max(e.abs()));

        assert!(worst < 0.035, "error {worst}");
    }

    #[test]
    fn silence_and_short_audio_are_rejected() {
        assert!(detect(&[0.0; 100], RATE).is_err());
        assert!(detect(&vec![0.0; RATE as usize * 10], RATE).is_err());
    }

    #[test]
    fn half_and_double_time_passages_follow_the_usual_pulse() {
        let beats = [0.0, 1.0, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 9.0];
        let even = regularize(&beats);
        assert_eq!(even, [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]);
    }

    #[test]
    fn meter_ignores_a_stray_short_bar() {
        let beats: Vec<f64> = (0..24).map(f64::from).collect();
        let downbeats = [1.0, 5.0, 9.0, 11.0, 13.0, 17.0, 21.0];
        let (bar, first, agreement) = meter(&beats, &downbeats).unwrap();
        assert_eq!((bar, first), (4, 1));
        assert!(agreement > 0.8);
    }

    #[test]
    fn bar_one_is_taken_back_to_the_start() {
        let beats: Vec<f64> = (0..16).map(|i| 9.5 + 0.5 * f64::from(i)).collect();
        assert_eq!(first_bar(&beats, 1, 4), 0.0);
    }

    #[test]
    fn half_bars_are_counted_in_four() {
        let beats: Vec<f64> = (0..24).map(f64::from).collect();
        let downbeats = [2.0, 4.0, 6.0, 8.0, 10.0];
        assert!(half_bars(&beats, &downbeats));
        let (bar, first, _) = meter(&beats, &downbeats).unwrap();
        assert_eq!((bar, first), (4, 2));
    }
}
