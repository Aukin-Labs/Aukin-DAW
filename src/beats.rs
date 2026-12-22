//! Detección de pulsos en una grabación: golpes (cambios bruscos del espectro) y la
//! secuencia regular que mejor los explica, dejando que el tempo cambie de a poco.

use anyhow::{Result, bail};
use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

/// Devuelve los segundos de cada pulso. `hint` es el tempo esperado: solo sirve para
/// preferirlo frente a su mitad o su doble.
pub fn detect(mono: &[f32], rate: u32, hint: f64) -> Result<Vec<f64>> {
    // Unos 86 cuadros por segundo, con ventanas de unas cuatro veces ese paso.
    let hop = (rate as usize / 86).max(1);
    let window = (hop * 4).next_power_of_two();
    let fps = rate as f64 / hop as f64;
    if (mono.len() as f64) < rate as f64 * 8.0 {
        bail!("se necesitan al menos 8 segundos de audio");
    }
    let onsets = onsets(mono, hop, window)?;
    let period = fps * 60.0 / tempo(&onsets, fps, hint);
    let frames = track(&onsets, period);
    let times: Vec<f64> = frames
        .iter()
        .map(|&f| (f * hop + window / 2) as f64 / rate as f64)
        .collect();

    // El silencio del principio y del final no tiene pulsos que seguir.
    let peak = mono.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let loud = |s: &f32| s.abs() > peak * 0.02;
    let first = mono.iter().position(loud).unwrap_or(0) as f64 / rate as f64;
    let last = mono.iter().rposition(loud).unwrap_or(0) as f64 / rate as f64;
    let times: Vec<f64> = times
        .into_iter()
        .filter(|&t| t >= first - 0.07 && t <= last)
        .collect();
    if times.len() < 8 {
        bail!("no se encontró un pulso regular");
    }
    Ok(smooth(&times))
}

/// Cuánto aparece de golpe en cada cuadro, sin el nivel de fondo y en desviaciones típicas.
fn onsets(mono: &[f32], hop: usize, window: usize) -> Result<Vec<f64>> {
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
    let mut sum = vec![0.0; n + 1];
    for (i, value) in flux.iter().enumerate() {
        sum[i + 1] = sum[i] + value;
    }
    let peaks: Vec<f64> = (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(20), (i + 20).min(n));
            (flux[i] - (sum[b] - sum[a]) / (b - a) as f64).max(0.0)
        })
        .collect();
    let kernel: Vec<f64> = (-4..=4)
        .map(|k| (-0.5 * (f64::from(k) / 1.5).powi(2)).exp())
        .collect();
    let mut soft: Vec<f64> = (0..n)
        .map(|i| {
            kernel
                .iter()
                .enumerate()
                .filter_map(|(k, w)| Some(w * peaks.get((i + k).checked_sub(4)?)?))
                .sum()
        })
        .collect();
    let mean = soft.iter().sum::<f64>() / n as f64;
    let deviation = (soft.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n as f64).sqrt();
    if deviation <= 1e-9 {
        bail!("no se oyen golpes en esta pista");
    }
    soft.iter_mut().for_each(|v| *v /= deviation);
    Ok(soft)
}

/// Tempo medio, en pulsos por minuto, por la periodicidad de los golpes.
fn tempo(onsets: &[f64], fps: f64, hint: f64) -> f64 {
    let mut best = (hint, f64::MIN);
    let mut bpm = 60.0;
    while bpm <= 220.0 {
        let step = Complex::from_polar(1.0, -std::f64::consts::TAU * bpm / 60.0 / fps);
        let mut turn = Complex::new(1.0, 0.0);
        let mut total = Complex::new(0.0, 0.0);
        for value in onsets {
            total += turn * *value;
            turn *= step;
        }
        let octaves: f64 = (bpm / hint).log2() / 0.9;
        let score = total.norm() * (-0.5 * octaves * octaves).exp();
        if score > best.1 {
            best = (bpm, score);
        }
        bpm += 0.05;
    }
    best.0
}

/// Seguimiento por programación dinámica (Ellis, 2007): cada pulso suma la fuerza de su
/// golpe y resta lo que se aleja del periodo.
fn track(onsets: &[f64], period: f64) -> Vec<usize> {
    let n = onsets.len();
    let (low, high) = ((0.85 * period) as usize, (1.18 * period) as usize + 1);
    let mut score = onsets.to_vec();
    let mut back = vec![None; n];
    for t in high..n {
        let best = (low.max(1)..high)
            .map(|gap| {
                let stretch = (gap as f64 / period).ln();
                (score[t - gap] - 600.0 * stretch * stretch, t - gap)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((value, from)) = best {
            score[t] += value;
            back[t] = Some(from);
        }
    }
    let tail = n.saturating_sub((2.0 * period) as usize);
    let mut next = (tail..n).max_by(|&a, &b| score[a].total_cmp(&score[b]));
    let mut beats = Vec::new();
    while let Some(t) = next {
        beats.push(t);
        next = back[t];
    }
    beats.reverse();
    beats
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_hits_whose_tempo_drifts() {
        let rate = 22_050;
        let mut expected = vec![1.0];
        for i in 0..60 {
            // De 150 a 162 pulsos por minuto.
            let bpm = 150.0 + 0.2 * f64::from(i);
            expected.push(expected[expected.len() - 1] + 60.0 / bpm);
        }
        let mut audio = vec![0.0f32; (expected[60] + 1.0) as usize * rate as usize];
        for beat in &expected {
            let start = (beat * f64::from(rate)) as usize;
            for (i, sample) in audio[start..].iter_mut().take(600).enumerate() {
                *sample = (i as f32 * 1.7).sin() * (1.0 - i as f32 / 600.0);
            }
        }
        let found = detect(&audio, rate, 120.0).unwrap();
        assert!(found.len().abs_diff(expected.len()) <= 2, "{}", found.len());
        for beat in &found {
            let error = expected
                .iter()
                .map(|e| (e - beat).abs())
                .fold(f64::MAX, f64::min);
            assert!(error < 0.035, "pulso en {beat}: {error}");
        }
    }

    #[test]
    fn silence_and_short_audio_are_rejected() {
        assert!(detect(&[0.0; 100], 22_050, 120.0).is_err());
        assert!(detect(&vec![0.0; 22_050 * 10], 22_050, 120.0).is_err());
    }
}
