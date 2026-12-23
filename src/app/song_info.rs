//! Datos de la canción y detección de su tonalidad y afinación.

use aukin_daw::keymodel::Key;
use aukin_daw::tonality::{self, Analysis};
use eframe::egui::{self, Button, DragValue, TextEdit};

use super::{App, Done, detect, key_model};

fn text_row(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    ui.label(label);
    ui.add(
        TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(260.0),
    );
    ui.end_row();
}

impl App {
    /// Analiza en segundo plano las pistas con notas; si no hay ninguna, todas.
    pub(super) fn detect_key(&mut self, ctx: &egui::Context) -> Result<String, String> {
        if self.detecting_key {
            return Err("Ya se está detectando la tonalidad".into());
        }
        if self.importing || self.wanted.is_some() {
            return Err("Espera a que termine de cargar el audio".into());
        }
        let tracks = &self.current.song.tracks;
        let stable = tracks.iter().any(|t| tonality::has_stable_notes(&t.name));
        let audio_of = |wanted: &dyn Fn(&str) -> bool| {
            let mut ids: Vec<u32> = tracks
                .iter()
                .filter(|t| wanted(&t.name))
                .flat_map(|t| t.clips.iter().map(|c| c.asset))
                .collect();
            ids.sort_unstable();
            ids.dedup();
            ids.iter()
                .filter_map(|id| self.current.assets.get(id))
                .map(|asset| asset.frames.clone())
                .collect::<Vec<_>>()
        };
        let sources = audio_of(&|name| !stable || tonality::has_stable_notes(name));
        let guitars = audio_of(&tonality::is_guitar);
        // El modelo quiere la canción entera, como sonaría sin mezclar.
        let mix = key_model::installed().then(|| key_model::pieces(self));
        if sources.is_empty() {
            return Err("No hay audio que analizar".into());
        }
        self.detecting_key = true;
        self.status = "Detectando la tonalidad…".into();
        let before = detect::arrangement(&self.current.song);
        let (sender, ctx, rate) = (self.sender.clone(), ctx.clone(), self.engine.rate);
        std::thread::spawn(move || {
            let sources: Vec<&[[f32; 2]]> = sources.iter().map(|s| s.as_slice()).collect();
            let guitars: Vec<&[[f32; 2]]> = guitars.iter().map(|s| s.as_slice()).collect();
            let found = tonality::analyze(&sources, &guitars, rate);
            let model = mix.map(|pieces| key_model::detect(pieces, rate));
            let _ = sender.send(Done::Key(before, found, model));
            ctx.request_repaint();
        });
        Ok("detectando la tonalidad; aparecerá en los datos de la canción".into())
    }

    pub(super) fn found_key(
        &mut self,
        before: detect::Arrangement,
        found: Option<Analysis>,
        model: Option<Result<Key, String>>,
    ) {
        self.detecting_key = false;
        if before != detect::arrangement(&self.current.song) {
            self.status = "La canción cambió mientras tanto; vuelve a detectar la tonalidad".into();
            return;
        }
        let Some(mut found) = found else {
            self.status = "No se oyen notas con las que calcular la tonalidad".into();
            return;
        };
        // Si está el modelo, la tonalidad es la suya; la afinación sigue siendo la medida.
        let mut failed = None;
        match model {
            Some(Ok(key)) => {
                found.doubtful = key.probability < 2.0 * key.alternative_probability;
                found.key = key.name;
                found.alternative = key.alternative;
            }
            Some(Err(e)) => failed = Some(e),
            None => {}
        }
        self.status = format!(
            "Tonalidad {}, La = {} Hz ({:+.0} cents)",
            found.key, found.tuning_hz, found.cents
        );
        if found.doubtful {
            self.status.push_str(&format!(
                ". Dudosa: también podría ser {}",
                found.alternative
            ));
        }
        // La afinación es una suposición: no pisa la que ya esté anotada.
        if let Some(strings) = found.strings {
            self.status
                .push_str(&format!(". Guitarra: {}", strings.to_lowercase()));
            if self.current.song.info.instrument_tuning.is_empty() {
                self.current.song.info.instrument_tuning = strings.into();
            }
        }
        if let Some(e) = failed {
            self.status
                .push_str(&format!(". El modelo falló ({e}); es la estimación simple"));
        }
        self.current.song.info.key = found.key;
        self.current.song.info.tuning_hz = found.tuning_hz;
    }

    pub(super) fn info_window(&mut self, ctx: &egui::Context) {
        if self.live {
            self.info_window = false;
        }
        if !self.info_window {
            return;
        }
        let mut open = true;
        let mut detect_now = false;
        let mut info = self.current.song.info.clone();
        egui::Window::new("Datos de la canción")
            .open(&mut open)
            .resizable(false)
            .default_pos([380.0, 100.0])
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height((ui.ctx().content_rect().height() - 200.0).max(200.0))
                    .show(ui, |ui| {
                        egui::Grid::new("datos").num_columns(2).show(ui, |ui| {
                            text_row(ui, "Artista", &mut info.artist, "");
                            text_row(ui, "Álbum", &mut info.album, "");
                            text_row(ui, "Autor", &mut info.author, "quién la compuso");
                            ui.label("Año");
                            ui.add(DragValue::new(&mut info.year).range(0..=2100));
                            ui.end_row();
                            text_row(ui, "Tonalidad", &mut info.key, "p. ej. Mi menor");
                            ui.label("La (Hz)");
                            ui.add(
                                DragValue::new(&mut info.tuning_hz)
                                    .range(0.0..=480.0)
                                    .speed(0.1),
                            );
                            ui.end_row();
                            text_row(
                                ui,
                                "Afinación",
                                &mut info.instrument_tuning,
                                "p. ej. estándar, Drop D",
                            );
                            ui.label("Capo");
                            ui.add(DragValue::new(&mut info.capo).range(0..=12));
                            ui.end_row();
                        });
                        let ready = !self.detecting_key && !self.current.song.tracks.is_empty();
                        detect_now = ui
                            .add_enabled(ready, Button::new("Detectar tonalidad y afinación"))
                            .clicked();
                        self.key_model_controls(ui);
                        ui.separator();
                        ui.label("Notas");
                        ui.add(TextEdit::multiline(&mut info.notes).desired_rows(2));
                        ui.label("Letra");
                        ui.add(TextEdit::multiline(&mut info.lyrics).desired_rows(8));
                    });
            });
        self.current.song.info = info;
        self.info_window = open;
        if detect_now && let Err(e) = self.detect_key(ctx) {
            self.status = e;
        }
    }
}
