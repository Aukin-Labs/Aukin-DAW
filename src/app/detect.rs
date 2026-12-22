//! «Detectar pulsos»: arma el audio de las pistas elegidas y calcula su mapa de tempo.

use aukin_daw::beats;
use aukin_daw::media::Frames;
use aukin_daw::model::{AssetInfo, Clip, Song};
use eframe::egui;

use super::{App, Done};

/// Lo que determina dónde caen los pulsos: si cambia mientras se calcula, no sirven.
pub(super) type Arrangement = (Vec<AssetInfo>, Vec<Vec<Clip>>);

pub(super) fn arrangement(song: &Song) -> Arrangement {
    (
        song.assets.clone(),
        song.tracks.iter().map(|t| t.clips.clone()).collect(),
    )
}

impl App {
    /// La pista pedida; si no, las que parecen batería; si no hay, todo lo que suena.
    fn beat_sources(&self, chosen: Option<usize>) -> Vec<usize> {
        if let Some(track) = chosen {
            return vec![track];
        }
        let tracks = &self.current.song.tracks;
        let drums: Vec<usize> = (0..tracks.len())
            .filter(|&i| {
                let name = tracks[i].name.to_lowercase();
                [
                    "drum", "bater", "kick", "bombo", "snare", "caja", "tom", "cymbal",
                ]
                .iter()
                .any(|word| name.contains(word))
            })
            .collect();
        if !drums.is_empty() {
            return drums;
        }
        (0..tracks.len())
            .filter(|&i| !tracks[i].mute && !["Click", "Guía"].contains(&tracks[i].bus.as_str()))
            .collect()
    }

    pub(super) fn detect_beats(
        &mut self,
        chosen: Option<usize>,
        ctx: &egui::Context,
    ) -> Result<String, String> {
        if self.detecting {
            return Err("Ya se están detectando los pulsos".into());
        }
        if self.importing || self.wanted.is_some() {
            return Err("Espera a que termine de cargar el audio".into());
        }
        let sources = self.beat_sources(chosen);
        let rate = self.engine.rate;
        let mut pieces: Vec<(usize, Frames, usize, usize)> = Vec::new();
        let mut names = Vec::new();
        for track in sources {
            let Some(track) = self.current.song.tracks.get(track) else {
                return Err("No existe esa pista".into());
            };
            names.push(track.name.clone());
            for clip in &track.clips {
                let Some(asset) = self.current.assets.get(&clip.asset) else {
                    continue;
                };
                let samples = |s: f64| (s.max(0.0) * f64::from(rate)) as usize;
                let from = samples(clip.offset).min(asset.frames.len());
                let to = (from + samples(clip.duration(asset.seconds()))).min(asset.frames.len());
                pieces.push((samples(clip.start), asset.frames.clone(), from, to));
            }
        }
        if pieces.is_empty() {
            return Err("No hay audio en el que buscar pulsos".into());
        }

        self.detecting = true;
        let names = names.join(", ");
        self.status = format!("Detectando pulsos en {names}…");
        let (sender, ctx) = (self.sender.clone(), ctx.clone());
        let before = arrangement(&self.current.song);
        let hint = self.current.song.bpm;
        std::thread::spawn(move || {
            let length = pieces
                .iter()
                .map(|(start, _, from, to)| start + to - from)
                .max()
                .unwrap_or(0);
            let mut mono = vec![0.0f32; length];
            for (start, frames, from, to) in pieces {
                for (out, frame) in mono[start..].iter_mut().zip(&frames[from..to]) {
                    *out += (frame[0] + frame[1]) * 0.5;
                }
            }
            let result = beats::detect(&mono, rate, hint).map_err(|e| e.to_string());
            let _ = sender.send(Done::Beats(before, names.clone(), result));
            ctx.request_repaint();
        });
        Ok("detectando los pulsos; aparecerán en la cuadrícula".into())
    }

    /// Guarda el mapa y deja `bpm` en el tempo medio. Lista vacía = tempo fijo.
    pub(super) fn set_beats(&mut self, beats: Vec<f64>) {
        let song = &mut self.current.song;
        if let (Some(first), Some(last)) = (beats.first(), beats.last()) {
            let bpm = 60.0 * (beats.len() - 1) as f64 / (last - first);
            song.bpm = (bpm * 10.0).round() / 10.0;
        }
        song.beats = beats;
    }
}
