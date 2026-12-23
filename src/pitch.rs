//! Cambio de tono sin cambiar la velocidad (Signalsmith Stretch). Se calcula de una vez
//! para todo el audio, fuera del hilo de audio: en el escenario no agrega retraso.

use std::collections::HashMap;

use ssstretch::Stretch;

use crate::media::{Asset, Frames};
use crate::model::Song;

/// Semitonos que se pueden subir o bajar.
pub const RANGE: i32 = 6;

/// El mismo audio `semitones` más agudo (o más grave si es negativo), igual de largo.
pub fn shift(frames: &Frames, rate: u32, semitones: i32) -> Frames {
    let mut stretch = Stretch::new();
    stretch.preset_default(2, rate as f32);
    // Sobre los 8 kHz no se transpone igual: los brillos suenan menos artificiales.
    stretch.set_transpose_semitones(semitones as f32, Some(8000.0 / rate as f32));
    let latency = (stretch.input_latency() + stretch.output_latency()) as usize;
    let total = frames.len() + latency;
    let input: Vec<Vec<f32>> = (0..2)
        .map(|c| {
            let mut channel: Vec<f32> = frames.iter().map(|f| f[c]).collect();
            channel.resize(total, 0.0);
            channel
        })
        .collect();
    let mut output = vec![vec![0.0f32; total]; 2];
    let samples = i32::try_from(total).expect("audio demasiado largo");
    stretch.process_vec(&input, samples, &mut output, samples);
    std::sync::Arc::new(
        output[0][latency..]
            .iter()
            .zip(&output[1][latency..])
            .map(|(&l, &r)| [l, r])
            .collect(),
    )
}

/// Los audios que la canción necesita transponer y aún no lo están en su tono.
pub fn pending(song: &Song, assets: &HashMap<u32, Asset>) -> Vec<(u32, Frames)> {
    if song.transpose == 0 {
        return Vec::new();
    }
    let mut ids: Vec<u32> = song
        .tracks
        .iter()
        .filter(|t| t.changes_pitch())
        .flat_map(|t| t.clips.iter().map(|c| c.asset))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter()
        .filter_map(|id| {
            let asset = assets.get(&id)?;
            let ready = matches!(&asset.shifted, Some((s, _)) if *s == song.transpose);
            (!ready).then(|| (id, asset.frames.clone()))
        })
        .collect()
}

/// Transpone varios audios a la vez, uno por hilo.
pub fn shift_all(
    pieces: Vec<(u32, Frames)>,
    rate: u32,
    semitones: i32,
) -> Vec<(u32, Frames, Frames)> {
    std::thread::scope(|scope| {
        let threads: Vec<_> = pieces
            .into_iter()
            .map(|(id, frames)| {
                scope.spawn(move || {
                    let shifted = shift(&frames, rate, semitones);
                    (id, frames, shifted)
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().expect("falló el cambio de tono"))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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
            let out = shift(&frames, RATE, semitones);
            assert_eq!(out.len(), frames.len());
            let expected = 440.0 * 2f64.powf(f64::from(semitones) / 12.0);
            let found = frequency(&out[RATE as usize..RATE as usize * 3]);
            assert!((found - expected).abs() < expected * 0.01, "{found} Hz");
            // Empieza donde empezaba.
            let start = out.iter().position(|f| f[0].abs() > 0.1).unwrap() as f64 / f64::from(RATE);
            assert!((start - 1.0).abs() < 0.08, "empieza en {start}");
        }
    }
}
