//! Afinación de referencia y tonalidad de una canción, a partir de sus pistas con notas.

use rustfft::{FftPlanner, num_complex::Complex};

const NOTES: [&str; 12] = [
    "Do", "Do#", "Re", "Re#", "Mi", "Fa", "Fa#", "Sol", "Sol#", "La", "La#", "Si",
];
/// Cuánto pesa cada grado en una tonalidad mayor y en una menor (perfiles de Krumhansl).
const MAJOR: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

const SIZE: usize = 16384;
const HOP: usize = 4096;

#[derive(Clone, Debug)]
pub struct Analysis {
    /// Frecuencia del La.
    pub tuning_hz: f32,
    /// Desviación respecto de 440 Hz, en centésimas de semitono.
    pub cents: f32,
    /// La tonalidad más probable, p. ej. «Mi mayor».
    pub key: String,
    /// La segunda, para cuando la primera es dudosa.
    pub alternative: String,
    pub doubtful: bool,
    /// Afinación de las cuerdas que sugiere la nota más grave de la guitarra.
    pub strings: Option<&'static str>,
}

/// Un parcial: su nota MIDI sin redondear y su fuerza.
type Peak = (f64, f64);

fn peaks(frames: &[[f32; 2]], rate: u32) -> Vec<Peak> {
    // Con unos 22 kHz sobra para las notas, y el análisis tarda la mitad.
    let factor = (rate / 22_050).max(1) as usize;
    let mono: Vec<f32> = frames
        .chunks_exact(factor)
        .map(|c| c.iter().map(|f| f[0] + f[1]).sum::<f32>() / (2 * factor) as f32)
        .collect();
    let rate = f64::from(rate) / factor as f64;
    let window: Vec<f32> = (0..SIZE)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / SIZE as f32).cos())
        .collect();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(SIZE);
    let bin = |hz: f64| (hz * SIZE as f64 / rate) as usize;
    let (low, high) = (bin(40.0).max(1), bin(2000.0).min(SIZE / 2 - 1));
    let mut buffer = vec![Complex::default(); SIZE];
    let mut found = Vec::new();
    for start in (0..mono.len().saturating_sub(SIZE)).step_by(HOP) {
        for ((out, x), w) in buffer.iter_mut().zip(&mono[start..]).zip(&window) {
            *out = Complex::new(x * w, 0.0);
        }
        fft.process(&mut buffer);
        let level: Vec<f32> = buffer[..=high + 1].iter().map(|c| c.norm()).collect();
        let loudest = level[low..=high].iter().copied().fold(0.0, f32::max);
        let threshold = (loudest * 0.1).max(2.0);
        for k in low..=high {
            if level[k] <= threshold || level[k] <= level[k - 1] || level[k] < level[k + 1] {
                continue;
            }
            // Una parábola sobre el pico da la frecuencia entre dos casillas.
            let [a, b, c] = [k - 1, k, k + 1].map(|i| f64::from(level[i] + 1e-12).ln());
            let shift = 0.5 * (a - c) / (a - 2.0 * b + c);
            let hz = (k as f64 + shift) * rate / SIZE as f64;
            found.push((69.0 + 12.0 * (hz / 440.0).log2(), f64::from(level[k])));
        }
    }
    found
}

fn correlation(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let mean = |v: &[f64; 12]| v.iter().sum::<f64>() / 12.0;
    let (ma, mb) = (mean(a), mean(b));
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma).powi(2);
        bb += (y - mb).powi(2);
    }
    ab / (aa * bb).sqrt().max(f64::MIN_POSITIVE)
}

/// Qué dice de la afinación la nota más grave que de verdad tocan las guitarras.
///
/// La distorsión inventa tonos una octava bajo las quintas, así que para afirmar que hay una
/// cuerda más grave que el Mi hace falta que la nota pese mucho; el Mi basta con que esté. Por
/// encima del Mi no dice nada: la canción puede no usar la sexta cuerda.
fn string_tuning(peaks: &[Peak], offset: f64) -> Option<&'static str> {
    let mut levels = [0.0; 53];
    for &(midi, level) in peaks {
        let note = (midi - offset).round();
        if (23.0..53.0).contains(&note) {
            levels[note as usize] += level;
        }
    }
    let total: f64 = levels.iter().sum();
    [
        (37, 0.10, "Drop D medio tono abajo, o más grave"),
        (38, 0.10, "Drop D o un tono abajo"),
        (39, 0.10, "Medio tono abajo"),
        (40, 0.04, "Estándar"),
    ]
    .into_iter()
    .find(|&(note, share, _)| levels[note] > total * share)
    .map(|(_, _, name)| name)
}

/// Cada fuente es el audio de una pista con notas; `guitars`, el de las que además sean
/// guitarras. `None` si no se oye ninguna.
pub fn analyze(sources: &[&[[f32; 2]]], guitars: &[&[[f32; 2]]], rate: u32) -> Option<Analysis> {
    let sources: Vec<Vec<Peak>> = sources.iter().map(|s| peaks(s, rate)).collect();
    // La desviación de cada parcial respecto de su nota es un ángulo: -50 y +50 son lo mismo.
    let (mut x, mut y) = (0.0, 0.0);
    for &(midi, level) in sources.iter().flatten() {
        let angle = (midi - midi.round()) * std::f64::consts::TAU;
        x += level * angle.cos();
        y += level * angle.sin();
    }
    if x == 0.0 && y == 0.0 {
        return None;
    }
    let offset = y.atan2(x) / std::f64::consts::TAU;
    // Cada pista pesa lo mismo, suene fuerte o suave.
    let mut chroma = [0.0; 12];
    for source in &sources {
        let mut own = [0.0; 12];
        for &(midi, level) in source {
            own[(midi - offset).round().rem_euclid(12.0) as usize] += level;
        }
        let total: f64 = own.iter().sum();
        if total > 0.0 {
            for (sum, value) in chroma.iter_mut().zip(own) {
                *sum += value / total;
            }
        }
    }
    let mut keys: Vec<(f64, String)> = Vec::with_capacity(24);
    for (tonic, note) in NOTES.iter().enumerate() {
        for (profile, mode) in [(MAJOR, "mayor"), (MINOR, "menor")] {
            let rotated = std::array::from_fn(|i| profile[(i + 12 - tonic) % 12]);
            keys.push((correlation(&rotated, &chroma), format!("{note} {mode}")));
        }
    }
    keys.sort_by(|a, b| b.0.total_cmp(&a.0));
    let strings: Vec<Peak> = guitars.iter().flat_map(|s| peaks(s, rate)).collect();
    Some(Analysis {
        strings: string_tuning(&strings, offset),
        tuning_hz: (440.0 * (offset / 12.0).exp2() * 10.0).round() as f32 / 10.0,
        cents: (offset * 100.0) as f32,
        doubtful: keys[0].0 - keys[1].0 < 0.1,
        key: keys.swap_remove(0).1,
        alternative: keys.swap_remove(0).1,
    })
}

/// Si el nombre de la pista es de guitarra (no de bajo).
pub fn is_guitar(name: &str) -> bool {
    let name = name.to_lowercase();
    ["guit", "gtr", "rhythm", "lead"]
        .iter()
        .any(|word| name.contains(word))
        && !name.contains("bass")
        && !name.contains("voc")
}

/// Si una pista tiene notas que sirvan para esto: ni percusión, ni voces (oscilan demasiado),
/// ni click.
pub fn has_stable_notes(name: &str) -> bool {
    let name = name.to_lowercase();
    ![
        "drum", "bater", "kick", "bombo", "snare", "caja", "tom", "cymbal", "perc", "overhead",
        "voz", "voc", "voice", "coro", "choir", "click", "guía", "guia",
    ]
    .iter()
    .any(|word| name.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(notes: &[f64], a: f64) -> Vec<[f32; 2]> {
        let rate = 48_000.0;
        (0..96_000)
            .map(|i| {
                let t = f64::from(i) / rate;
                let x: f64 = notes
                    .iter()
                    .map(|semitone| {
                        let hz = a * (semitone / 12.0).exp2();
                        (std::f64::consts::TAU * hz * t).sin() * 0.2
                    })
                    .sum();
                [x as f32; 2]
            })
            .collect()
    }

    #[test]
    fn finds_tuning_and_key() {
        // La mayor (La, Do#, Mi) con el La a 432 Hz.
        let audio = chord(&[0.0, 4.0, 7.0, -12.0], 432.0);
        let found = analyze(&[&audio], &[], 48_000).unwrap();
        assert!((found.tuning_hz - 432.0).abs() < 0.5, "{found:?}");
        assert_eq!(found.key, "La mayor");
    }

    #[test]
    fn lowest_string_suggests_the_tuning() {
        // Un Mib grave (y su octava) con el La a 440.
        let audio = chord(&[-30.0, -18.0], 440.0);
        let found = analyze(&[&audio], &[&audio], 48_000).unwrap();
        assert_eq!(found.strings, Some("Medio tono abajo"), "{found:?}");
    }

    #[test]
    fn silence_has_no_key() {
        assert!(analyze(&[&vec![[0.0; 2]; 96_000]], &[], 48_000).is_none());
    }
}
