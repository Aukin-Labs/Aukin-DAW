//! Autotune: mide la nota que suena y calcula cuánto moverla para que caiga en la escala.
//! El cambio de altura lo hace `pitch`, en la misma pasada que el cambio de tono.

use crate::model::{Autotune, Scale};

/// Cada cuánto se mide la nota.
pub const HOP_SECONDS: f64 = 0.01;
/// Frecuencia aproximada a la que se analiza: de sobra para la voz y mucho más rápido.
const ANALYSIS_RATE: u32 = 12_000;
const LOWEST_HZ: f64 = 70.0;
const HIGHEST_HZ: f64 = 1000.0;
/// Muestras de análisis que se comparan en cada medición (~43 ms).
const WINDOW: usize = 512;

fn allowed(scale: Scale) -> &'static [i32] {
    match scale {
        Scale::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
        Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
    }
}

/// La nota de la escala más cercana a `note` (en números MIDI, con fracción).
fn snap(note: f64, key: u8, scale: Scale) -> f64 {
    let octave = ((note - f64::from(key)) / 12.0).floor() as i32;
    (octave - 1..=octave + 1)
        .flat_map(|o| {
            allowed(scale)
                .iter()
                .map(move |degree| f64::from(o * 12 + degree + i32::from(key)))
        })
        .min_by(|a, b| (a - note).abs().total_cmp(&(b - note).abs()))
        .unwrap_or(note)
}

/// Frecuencia fundamental con el método YIN; `None` si no hay una nota clara.
fn fundamental(x: &[f32], rate: f64) -> Option<f64> {
    let shortest = (rate / HIGHEST_HZ) as usize;
    let longest = (rate / LOWEST_HZ) as usize + 1;
    let window = &x[..WINDOW];
    if window.iter().map(|s| s * s).sum::<f32>() / (WINDOW as f32) < 1e-5 {
        return None;
    }
    let mut difference = vec![1.0f64; longest + 1];
    let mut total = 0.0;
    for (tau, value) in difference.iter_mut().enumerate().skip(1) {
        let d: f32 = window
            .iter()
            .zip(&x[tau..tau + WINDOW])
            .map(|(a, b)| (a - b) * (a - b))
            .sum();
        total += f64::from(d);
        // Normalizada por el promedio de las anteriores, para que no gane el periodo cero.
        *value = f64::from(d) * tau as f64 / total.max(1e-12);
    }
    let mut tau = (shortest..longest).find(|&t| difference[t] < 0.15)?;
    while tau + 1 < longest && difference[tau + 1] < difference[tau] {
        tau += 1;
    }
    // Ajuste parabólico entre muestras.
    let (a, b, c) = (difference[tau - 1], difference[tau], difference[tau + 1]);
    let bend = a - 2.0 * b + c;
    let offset = if bend.abs() > 1e-12 {
        (0.5 * (a - c) / bend).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    Some(rate / (tau as f64 + offset))
}

/// Semitonos que hay que mover el audio en cada tramo de `HOP_SECONDS`.
pub fn corrections(frames: &[[f32; 2]], rate: u32, settings: &Autotune) -> Vec<f32> {
    let factor = (rate / ANALYSIS_RATE).max(1) as usize;
    let low_rate = f64::from(rate) / factor as f64;
    // Promediar antes de descartar muestras hace de filtro suficiente.
    let mono: Vec<f32> = frames
        .chunks(factor)
        .map(|c| c.iter().map(|f| f[0] + f[1]).sum::<f32>() / (2 * c.len()) as f32)
        .collect();
    let need = WINDOW + (low_rate / LOWEST_HZ) as usize + 2;
    let hops = (frames.len() as f64 / (HOP_SECONDS * f64::from(rate))).ceil() as usize;
    let smoothing = if settings.speed_ms > 0.0 {
        (-HOP_SECONDS * 1000.0 / f64::from(settings.speed_ms)).exp()
    } else {
        0.0
    };
    let amount = f64::from(settings.amount.clamp(0.0, 1.0));
    let mut current = 0.0;
    let mut block = vec![0.0f32; need];
    (0..hops)
        .map(|hop| {
            // Ventana centrada en el tramo.
            let center = (hop as f64 * HOP_SECONDS * low_rate) as isize;
            let start = center - need as isize / 2;
            for (i, sample) in block.iter_mut().enumerate() {
                let at = start + i as isize;
                *sample = usize::try_from(at)
                    .ok()
                    .and_then(|at| mono.get(at))
                    .copied()
                    .unwrap_or(0.0);
            }
            let target = fundamental(&block, low_rate).map_or(0.0, |hz| {
                let note = 69.0 + 12.0 * (hz / 440.0).log2();
                (snap(note, settings.key % 12, settings.scale) - note) * amount
            });
            current = target + (current - target) * smoothing;
            current as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_snap_to_the_scale() {
        // Fa# (66) no está en Do mayor: va a Fa o a Sol según de qué lado esté.
        assert_eq!(snap(65.9, 0, Scale::Major), 65.0);
        assert_eq!(snap(66.1, 0, Scale::Major), 67.0);
        assert_eq!(snap(66.1, 0, Scale::Chromatic), 66.0);
        assert_eq!(snap(59.8, 0, Scale::Major), 60.0);
        // En La menor, el Sol# no existe.
        assert_eq!(snap(68.2, 9, Scale::Minor), 69.0);
    }

    #[test]
    fn measures_how_far_a_note_is() {
        const RATE: u32 = 48_000;
        let frames: Vec<[f32; 2]> = (0..RATE)
            .map(|i| {
                let v =
                    0.5 * (std::f64::consts::TAU * 430.0 * f64::from(i) / f64::from(RATE)).sin();
                [v as f32; 2]
            })
            .collect();
        let settings = Autotune {
            on: true,
            speed_ms: 0.0,
            ..Autotune::default()
        };
        let found = corrections(&frames, RATE, &settings);
        assert_eq!(found.len(), 100);
        // De 430 a 440 Hz hay 0,398 semitonos.
        assert!((found[50] - 0.398).abs() < 0.03, "{}", found[50]);
        let silence = vec![[0.0f32; 2]; RATE as usize];
        assert!(
            corrections(&silence, RATE, &settings)
                .iter()
                .all(|c| *c == 0.0)
        );
    }
}
