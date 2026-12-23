//! El modelo opcional de tonalidad: descargarlo, quitarlo y pasarle la canción.

use std::io::Read;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use aukin_daw::keymodel::{self, Key, Model};
use aukin_daw::media::Frames;
use eframe::egui;

use super::{App, Done, config, update};

fn path() -> PathBuf {
    config::data_dir().join("models").join(keymodel::FILE_NAME)
}

pub(super) fn installed() -> bool {
    path().is_file()
}

/// Un trozo de audio de un clip: dónde empieza y qué parte se usa, en muestras.
pub(super) type Piece = (usize, Frames, usize, usize);

/// Todo lo que suena, menos el click y la guía.
pub(super) fn pieces(app: &App) -> Vec<Piece> {
    let rate = f64::from(app.engine.rate);
    let samples = |seconds: f64| (seconds.max(0.0) * rate) as usize;
    let mut pieces = Vec::new();
    for track in &app.current.song.tracks {
        let name = track.name.to_lowercase();
        if ["Click", "Guía"].contains(&track.bus.as_str()) || name.contains("click") {
            continue;
        }
        for clip in &track.clips {
            let Some(asset) = app.current.assets.get(&clip.asset) else {
                continue;
            };
            let from = samples(clip.offset).min(asset.frames.len());
            let to = (from + samples(clip.duration(asset.seconds()))).min(asset.frames.len());
            pieces.push((samples(clip.start), asset.frames.clone(), from, to));
        }
    }
    pieces
}

fn run(pieces: Vec<Piece>, rate: u32) -> Result<Key> {
    let model = Model::load(&std::fs::read(path())?)?;
    let length = pieces
        .iter()
        .map(|(start, _, from, to)| start + to - from)
        .max()
        .context("no hay audio que analizar")?;
    let mut mono = vec![0.0f32; length];
    for (start, frames, from, to) in pieces {
        for (out, frame) in mono[start..].iter_mut().zip(&frames[from..to]) {
            *out += (frame[0] + frame[1]) * 0.5;
        }
    }
    // Se entrenó con grabaciones, que no pasan de la escala completa.
    let peak = mono.iter().fold(1.0f32, |peak, s| peak.max(s.abs()));
    mono.iter_mut().for_each(|s| *s /= peak);
    model.detect(&mono, rate)
}

pub(super) fn detect(pieces: Vec<Piece>, rate: u32) -> Result<Key, String> {
    run(pieces, rate).map_err(|e| format!("{e:#}"))
}

/// Baja el modelo y lo deja solo si es exactamente el esperado.
fn download() -> Result<()> {
    let mut bytes = Vec::new();
    update::agent()
        .get(keymodel::URL)
        .call()
        .context("No se pudo descargar el modelo")?
        .body_mut()
        .as_reader()
        .take(keymodel::BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() != keymodel::BYTES {
        bail!("La descarga del modelo quedó incompleta");
    }
    Model::load(&bytes)?;
    let target = path();
    std::fs::create_dir_all(target.parent().context("sin carpeta")?)?;
    let partial = target.with_extension("parcial");
    std::fs::write(&partial, &bytes)?;
    std::fs::rename(partial, target)?;
    Ok(())
}

impl App {
    pub(super) fn key_model_controls(&mut self, ui: &mut egui::Ui) {
        if installed() {
            ui.horizontal(|ui| {
                ui.weak("Tonalidad con el modelo de madmom (CC BY-NC-SA 4.0).");
                if ui.small_button("Quitar").clicked()
                    && let Err(e) = std::fs::remove_file(path())
                {
                    self.status = format!("No se pudo quitar el modelo: {e}");
                }
            });
            return;
        }
        ui.weak("Hay un modelo que acierta más la tonalidad. Es de madmom (JKU Linz),");
        ui.horizontal(|ui| {
            ui.weak("con licencia sin uso comercial:");
            ui.hyperlink_to("CC BY-NC-SA 4.0", keymodel::LICENSE_URL);
        });
        let button = egui::Button::new("Aceptar y descargar (2,7 MB)");
        if ui.add_enabled(!self.downloading_model, button).clicked() {
            self.downloading_model = true;
            self.status = "Descargando el modelo de tonalidad…".into();
            let (sender, ctx) = (self.sender.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let result = download().map_err(|e| format!("{e:#}"));
                let _ = sender.send(Done::KeyModel(result));
                ctx.request_repaint();
            });
        }
    }

    pub(super) fn got_key_model(&mut self, result: Result<(), String>) {
        self.downloading_model = false;
        self.status = match result {
            Ok(()) => "Modelo instalado. Vuelve a detectar la tonalidad".into(),
            Err(e) => format!("Error: {e}"),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Usa la red: `cargo test downloads_the_key_model -- --ignored`, con `AUKIN_DATA_DIR`
    /// apuntando a una carpeta de pruebas.
    #[test]
    #[ignore]
    fn downloads_the_key_model() {
        assert!(std::env::var_os("AUKIN_DATA_DIR").is_some());
        download().unwrap();
        assert!(installed());
    }
}
