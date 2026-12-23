//! Cambio de tono sin cambiar la velocidad (Signalsmith Stretch) y autotune. Se calcula de una
//! vez para todo el audio, fuera del hilo de audio: en el escenario no agrega retraso.

use std::collections::HashMap;

use ssstretch::Stretch;

use crate::autotune;
use crate::media::{Asset, Frames};
use crate::model::{Render, Song};

/// Semitonos que se pueden subir o bajar.
pub const RANGE: i32 = 6;

/// Cuadros por bloque cuando la transposición va cambiando (autotune).
const BLOCK: usize = 512;

/// El mismo audio con otro tono y, si se pide, afinado. Igual de largo.
pub fn render(frames: &Frames, rate: u32, settings: Render) -> Frames {
    let mut stretch = Stretch::new();
    stretch.preset_default(2, rate as f32);
    // Sobre los 8 kHz no se transpone igual: los brillos suenan menos artificiales.
    let tonality = Some(8000.0 / rate as f32);
    stretch.set_transpose_semitones(settings.semitones as f32, tonality);
    let corrections = settings
        .tune
        .map(|tune| autotune::corrections(frames, rate, &tune));
    let latency = (stretch.input_latency() + stretch.output_latency()) as usize;
    let total = frames.len() + latency;
    let input: Vec<Vec<f32>> = (0..2)
        .map(|c| {
            let mut channel: Vec<f32> = frames.iter().map(|f| f[c]).collect();
            channel.resize(total, 0.0);
            channel
        })
        .collect();
    let output = match corrections {
        None => {
            let mut output = vec![vec![0.0f32; total]; 2];
            let samples = i32::try_from(total).expect("audio demasiado largo");
            stretch.process_vec(&input, samples, &mut output, samples);
            output
        }
        Some(corrections) => {
            let hop = autotune::HOP_SECONDS * f64::from(rate);
            let delay = stretch.input_latency() as usize;
            let mut output: Vec<_> = (0..2).map(|_| Vec::with_capacity(total)).collect();
            let mut piece = vec![Vec::new(); 2];
            for start in (0..total).step_by(BLOCK) {
                let length = BLOCK.min(total - start);
                // Lo que sale ahora corresponde a lo que entró `delay` cuadros antes.
                let heard = (start + length / 2).saturating_sub(delay);
                let index =
                    ((heard as f64 / hop) as usize).min(corrections.len().saturating_sub(1));
                let tune = corrections.get(index).copied().unwrap_or(0.0);
                stretch.set_transpose_semitones(settings.semitones as f32 + tune, tonality);
                let block: Vec<Vec<f32>> = input
                    .iter()
                    .map(|c| c[start..start + length].to_vec())
                    .collect();
                stretch.process_vec(&block, length as i32, &mut piece, length as i32);
                for (out, piece) in output.iter_mut().zip(&piece) {
                    out.extend_from_slice(piece);
                }
            }
            output
        }
    };
    std::sync::Arc::new(
        output[0][latency..]
            .iter()
            .zip(&output[1][latency..])
            .map(|(&l, &r)| [l, r])
            .collect(),
    )
}

/// Qué hay que calcular para cada audio de la canción (manda la primera pista que lo usa).
pub fn wanted(song: &Song) -> HashMap<u32, Render> {
    let mut wanted = HashMap::new();
    for track in &song.tracks {
        if let Some(render) = song.render_for(track) {
            for clip in &track.clips {
                wanted.entry(clip.asset).or_insert(render);
            }
        }
    }
    wanted
}

/// Los audios que la canción necesita procesar y aún no lo están con sus ajustes.
pub fn pending(song: &Song, assets: &HashMap<u32, Asset>) -> Vec<(u32, Frames, Render)> {
    let mut pieces: Vec<_> = wanted(song)
        .into_iter()
        .filter_map(|(id, render)| {
            let asset = assets.get(&id)?;
            let ready = matches!(&asset.processed, Some((done, _)) if *done == render);
            (!ready).then(|| (id, asset.frames.clone(), render))
        })
        .collect();
    pieces.sort_by_key(|(id, _, _)| *id);
    pieces
}

/// Un audio procesado: su número, el original del que se partió, los ajustes y el resultado.
pub struct Processed {
    pub id: u32,
    pub source: Frames,
    pub render: Render,
    pub frames: Frames,
}

/// Procesa varios audios a la vez, uno por hilo.
pub fn render_all(pieces: Vec<(u32, Frames, Render)>, rate: u32) -> Vec<Processed> {
    std::thread::scope(|scope| {
        let threads: Vec<_> = pieces
            .into_iter()
            .map(|(id, source, settings)| {
                scope.spawn(move || {
                    let frames = render(&source, rate, settings);
                    Processed {
                        id,
                        source,
                        render: settings,
                        frames,
                    }
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().expect("falló el procesado de audio"))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Autotune;
    use std::sync::Arc;

    const RATE: u32 = 48_000;

    /// Cruces por cero hacia arriba por segundo, en el tramo central.
    fn frequency(frames: &[[f32; 2]]) -> f64 {
        let middle = &frames[frames.len() / 4..frames.len() * 3 / 4];
        let ups = middle
            .windows(2)
            .filter(|w| w[0][0] < 0.0 && w[1][0] >= 0.0)
            .count();
        ups as f64 * f64::from(RATE) / middle.len() as f64
    }

    #[test]
    fn a_tone_moves_and_keeps_its_length_and_place() {
        // Un La de 440 Hz entre el segundo 1 y el 3.
        let frames: Frames = Arc::new(
            (0..RATE * 4)
                .map(|i| {
                    let t = f64::from(i) / f64::from(RATE);
                    let v = if (1.0..3.0).contains(&t) {
                        (t * 440.0 * std::f64::consts::TAU).sin() as f32 * 0.5
                    } else {
                        0.0
                    };
                    [v, v]
                })
                .collect(),
        );
        for semitones in [-3, 2] {
            let settings = Render {
                semitones,
                tune: None,
            };
            let out = render(&frames, RATE, settings);
            assert_eq!(out.len(), frames.len());
            let expected = 440.0 * 2f64.powf(f64::from(semitones) / 12.0);
            let found = frequency(&out[RATE as usize..RATE as usize * 3]);
            assert!((found - expected).abs() < expected * 0.01, "{found} Hz");
            // Empieza donde empezaba.
            let start = out.iter().position(|f| f[0].abs() > 0.1).unwrap() as f64 / f64::from(RATE);
            assert!((start - 1.0).abs() < 0.08, "empieza en {start}");
        }
    }

    #[test]
    fn autotune_brings_a_flat_note_to_pitch() {
        let frames: Frames = Arc::new(
            (0..RATE * 4)
                .map(|i| {
                    let t = f64::from(i) / f64::from(RATE);
                    let v = (t * 430.0 * std::f64::consts::TAU).sin() as f32 * 0.5;
                    [v, v]
                })
                .collect(),
        );
        let tune = Some(Autotune {
            on: true,
            ..Autotune::default()
        });
        for (semitones, expected) in [(0, 440.0), (2, 493.88)] {
            let out = render(&frames, RATE, Render { semitones, tune });
            assert_eq!(out.len(), frames.len());
            let found = frequency(&out);
            assert!((found - expected).abs() < expected * 0.006, "{found} Hz");
        }
    }
}
