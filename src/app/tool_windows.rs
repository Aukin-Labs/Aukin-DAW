//! Menú «Herramientas»: efectos de pista, autotune y las herramientas externas.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

use aukin_daw::media::Asset;
use aukin_daw::model::{AssetInfo, Autotune, Effects, Scale};
use aukin_daw::tools::{self, Tool};
use eframe::egui::{self, Button, RichText, Slider};

use super::{App, Done, config::data_dir, detect};

const NOTES: [&str; 12] = [
    "Do", "Do#", "Re", "Re#", "Mi", "Fa", "Fa#", "Sol", "Sol#", "La", "La#", "Si",
];

/// La herramienta externa que se está configurando.
pub(super) struct PluginDialog {
    tool: Tool,
    values: HashMap<String, f64>,
}

fn tools_dir() -> std::path::PathBuf {
    data_dir().join("tools")
}

/// Un control de efecto con su nombre.
fn knob(ui: &mut egui::Ui, label: &str, value: &mut f32, range: RangeInclusive<f32>, unit: &str) {
    ui.label(label);
    let slider = Slider::new(value, range).suffix(unit).max_decimals(2);
    ui.add(slider);
    ui.end_row();
}

/// Casilla que enciende un efecto y, encendido, sus controles.
fn section(ui: &mut egui::Ui, title: &str, on: &mut bool, controls: impl FnOnce(&mut egui::Ui)) {
    ui.separator();
    ui.checkbox(on, RichText::new(title).strong());
    if *on {
        egui::Grid::new(title)
            .num_columns(2)
            .show(ui, |ui| controls(ui));
    }
}

fn effects_controls(ui: &mut egui::Ui, fx: &mut Effects) {
    let eq = &mut fx.eq;
    section(ui, "Ecualizador", &mut eq.on, |ui| {
        knob(
            ui,
            "Corte de graves",
            &mut eq.low_cut_hz,
            0.0..=400.0,
            " Hz",
        );
        knob(ui, "Graves", &mut eq.low_db, -15.0..=15.0, " dB");
        knob(ui, "en", &mut eq.low_hz, 40.0..=400.0, " Hz");
        knob(ui, "Medios", &mut eq.mid_db, -15.0..=15.0, " dB");
        knob(ui, "en", &mut eq.mid_hz, 200.0..=6000.0, " Hz");
        knob(ui, "ancho (Q)", &mut eq.mid_q, 0.3..=6.0, "");
        knob(ui, "Agudos", &mut eq.high_db, -15.0..=15.0, " dB");
        knob(ui, "en", &mut eq.high_hz, 2000.0..=12000.0, " Hz");
    });
    let c = &mut fx.compressor;
    section(ui, "Compresor", &mut c.on, |ui| {
        knob(ui, "Umbral", &mut c.threshold_db, -48.0..=0.0, " dB");
        knob(ui, "Relación", &mut c.ratio, 1.0..=20.0, " : 1");
        knob(ui, "Ataque", &mut c.attack_ms, 0.5..=100.0, " ms");
        knob(ui, "Relajación", &mut c.release_ms, 20.0..=1000.0, " ms");
        knob(ui, "Ganancia", &mut c.makeup_db, 0.0..=18.0, " dB");
    });
    let c = &mut fx.chorus;
    section(ui, "Chorus", &mut c.on, |ui| {
        knob(ui, "Velocidad", &mut c.rate_hz, 0.05..=5.0, " Hz");
        knob(ui, "Profundidad", &mut c.depth_ms, 0.0..=8.0, " ms");
        knob(ui, "Mezcla", &mut c.mix, 0.0..=1.0, "");
    });
    let d = &mut fx.delay;
    section(ui, "Delay", &mut d.on, |ui| {
        knob(ui, "Tiempo", &mut d.time_ms, 20.0..=2000.0, " ms");
        knob(ui, "Repeticiones", &mut d.feedback, 0.0..=0.9, "");
        knob(ui, "Volumen del eco", &mut d.mix, 0.0..=1.0, "");
    });
    let r = &mut fx.reverb;
    section(ui, "Reverb", &mut r.on, |ui| {
        knob(ui, "Tamaño", &mut r.size, 0.0..=1.0, "");
        knob(ui, "Apagado de agudos", &mut r.damping, 0.0..=1.0, "");
        knob(ui, "Mezcla", &mut r.mix, 0.0..=1.0, "");
    });
}

fn autotune_controls(ui: &mut egui::Ui, tune: &mut Autotune) {
    ui.checkbox(&mut tune.on, RichText::new("Autotune").strong());
    ui.weak("Para voces o instrumentos de una sola nota a la vez.");
    if !tune.on {
        return;
    }
    egui::Grid::new("autotune").num_columns(2).show(ui, |ui| {
        ui.label("Tonalidad");
        ui.horizontal(|ui| {
            let chromatic = tune.scale == Scale::Chromatic;
            ui.add_enabled_ui(!chromatic, |ui| {
                egui::ComboBox::from_id_salt("tonica")
                    .width(48.0)
                    .selected_text(NOTES[usize::from(tune.key % 12)])
                    .show_ui(ui, |ui| {
                        for (key, name) in (0u8..).zip(NOTES) {
                            ui.selectable_value(&mut tune.key, key, name);
                        }
                    });
            });
            let name = |scale| match scale {
                Scale::Chromatic => "Todas las notas",
                Scale::Major => "Mayor",
                Scale::Minor => "Menor",
            };
            egui::ComboBox::from_id_salt("escala")
                .selected_text(name(tune.scale))
                .show_ui(ui, |ui| {
                    for scale in [Scale::Chromatic, Scale::Major, Scale::Minor] {
                        ui.selectable_value(&mut tune.scale, scale, name(scale));
                    }
                });
        });
        ui.end_row();
        knob(ui, "Corrección", &mut tune.amount, 0.0..=1.0, "");
        knob(ui, "Lo que tarda", &mut tune.speed_ms, 0.0..=300.0, " ms");
    });
    ui.weak("0 ms suena robótico; entre 40 y 120 ms pasa más inadvertido.");
}

impl App {
    /// La pista del clip seleccionado; si no, la que parece la voz; si no, la primera.
    pub(super) fn likely_track(&self) -> usize {
        let tracks = &self.current.song.tracks;
        self.selected_clip
            .map(|(track, _)| track)
            .filter(|t| *t < tracks.len())
            .or_else(|| {
                tracks.iter().position(|t| {
                    let name = t.name.to_lowercase();
                    name.contains("voz") || name.contains("vocal")
                })
            })
            .unwrap_or(0)
    }

    pub(super) fn reload_tools(&mut self) {
        let (found, errors) = tools::discover(&tools_dir());
        self.tools = found;
        if let Some(error) = errors.first() {
            self.status = format!("Herramienta no válida: {error}");
        }
    }

    pub(super) fn close_tool_windows(&mut self) {
        self.fx_window = None;
        self.tune_window = None;
        self.plugin = None;
    }

    pub(super) fn tools_menu(&mut self, ui: &mut egui::Ui) {
        let edit = !self.live;
        let tracks = edit && !self.current.song.tracks.is_empty();
        let menu = ui.menu_button("Herramientas", |ui| {
            let item = |ui: &mut egui::Ui, enabled: bool, text: &str| {
                let clicked = ui.add_enabled(enabled, Button::new(text)).clicked();
                if clicked {
                    ui.close();
                }
                clicked
            };
            if item(ui, tracks, "Efectos de pista…") {
                self.fx_window = Some(self.likely_track());
            }
            if item(ui, tracks, "Autotune…") {
                self.tune_window = Some(self.likely_track());
            }
            if item(ui, edit, "Datos de la canción…") {
                self.info_window = true;
            }
            if item(ui, edit && !self.detecting, "Detectar pulsos") {
                let track = self.selected_clip.map(|(track, _)| track);
                if let Err(e) = self.detect_beats(track, ui.ctx()) {
                    self.status = e;
                }
            }
            ui.separator();
            for tool in self.tools.clone() {
                let ready = tracks && self.running_tool.is_none();
                let response =
                    ui.add_enabled(ready, Button::new(format!("{}…", tool.manifest.name)));
                if response.on_hover_text(&tool.manifest.description).clicked() {
                    ui.close();
                    let values = tool
                        .manifest
                        .params
                        .iter()
                        .map(|p| (p.id.clone(), p.default))
                        .collect();
                    self.plugin = Some(PluginDialog { tool, values });
                }
            }
            if item(ui, true, "Abrir la carpeta de herramientas") {
                let folder = tools_dir();
                if let Err(e) = std::fs::create_dir_all(&folder) {
                    self.status = format!("No se pudo crear la carpeta: {e}");
                } else {
                    super::update::open_page(&folder.to_string_lossy());
                }
            }
        });
        // Se vuelve a mirar la carpeta cada vez que se abre el menú.
        if menu.response.clicked() {
            self.reload_tools();
        }
    }

    /// Selector de pista de las ventanas de herramientas.
    fn track_picker(&self, ui: &mut egui::Ui, track: &mut usize) {
        let tracks = &self.current.song.tracks;
        ui.horizontal(|ui| {
            ui.label("Pista");
            egui::ComboBox::from_id_salt("pista")
                .selected_text(&tracks[*track].name)
                .show_ui(ui, |ui| {
                    for (index, t) in tracks.iter().enumerate() {
                        ui.selectable_value(track, index, &t.name);
                    }
                });
        });
    }

    pub(super) fn tool_windows(&mut self, ctx: &egui::Context) {
        let count = self.current.song.tracks.len();
        if self.live {
            self.close_tool_windows();
            return;
        }
        // Sin pistas (o mientras carga la canción) no hay nada que mostrar.
        if count == 0 {
            return;
        }
        if let Some(mut track) = self.fx_window {
            let mut open = true;
            track = track.min(count - 1);
            let mut fx = None;
            egui::Window::new("Efectos")
                .open(&mut open)
                .resizable(false)
                .default_pos([420.0, 110.0])
                .show(ctx, |ui| {
                    self.track_picker(ui, &mut track);
                    let mut settings = self.current.song.tracks[track].effects;
                    egui::ScrollArea::vertical()
                        .max_height((ui.ctx().content_rect().height() - 220.0).max(200.0))
                        .show(ui, |ui| effects_controls(ui, &mut settings));
                    fx = Some(settings);
                });
            if let Some(fx) = fx
                && self.current.song.tracks[track].effects != fx
            {
                self.current.song.tracks[track].effects = fx;
                self.remix = true;
            }
            self.fx_window = open.then_some(track);
        }
        if let Some(mut track) = self.tune_window {
            let mut open = true;
            track = track.min(count - 1);
            let mut tune = None;
            egui::Window::new("Autotune")
                .open(&mut open)
                .resizable(false)
                .default_pos([420.0, 140.0])
                .show(ctx, |ui| {
                    self.track_picker(ui, &mut track);
                    let mut settings = self.current.song.tracks[track].autotune;
                    autotune_controls(ui, &mut settings);
                    tune = Some(settings);
                });
            if let Some(tune) = tune
                && self.current.song.tracks[track].autotune != tune
            {
                self.current.song.tracks[track].autotune = tune;
                self.remix = true;
            }
            self.tune_window = open.then_some(track);
        }
        self.plugin_window(ctx);
    }

    fn plugin_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.plugin.take() else {
            return;
        };
        let clip = self
            .selected_clip
            .and_then(|(t, c)| Some((t, *self.current.song.tracks.get(t)?.clips.get(c)?)));
        let mut open = true;
        let mut apply = false;
        egui::Window::new(&dialog.tool.manifest.name)
            .id(egui::Id::unique("herramienta"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_pos([420.0, 140.0])
            .show(ctx, |ui| {
                if !dialog.tool.manifest.description.is_empty() {
                    ui.label(&dialog.tool.manifest.description);
                }
                egui::Grid::new("parametros").num_columns(2).show(ui, |ui| {
                    for param in &dialog.tool.manifest.params {
                        ui.label(&param.label);
                        let value = dialog
                            .values
                            .entry(param.id.clone())
                            .or_insert(param.default);
                        ui.add(Slider::new(value, param.min..=param.max).max_decimals(2));
                        ui.end_row();
                    }
                });
                match clip {
                    Some((track, _)) => {
                        ui.weak(format!(
                            "Se aplica al audio del clip seleccionado, en «{}».",
                            self.current.song.tracks[track].name
                        ));
                    }
                    None => {
                        ui.weak("Selecciona un clip en la línea de tiempo.");
                    }
                }
                apply = ui
                    .add_enabled(clip.is_some(), Button::new("Aplicar"))
                    .clicked();
            });
        match clip {
            Some((track, clip)) if apply => self.run_tool(dialog, track, clip.asset, ctx),
            _ if open => self.plugin = Some(dialog),
            _ => {}
        }
    }

    fn run_tool(&mut self, dialog: PluginDialog, track: usize, asset: u32, ctx: &egui::Context) {
        let Some(source) = self.current.assets.get(&asset) else {
            self.status = "El audio del clip no está cargado".into();
            return;
        };
        let (frames, rate) = (source.frames.clone(), self.engine.rate);
        let PluginDialog { tool, values } = dialog;
        let name = tool.manifest.name.clone();
        let file = self
            .current
            .song
            .assets
            .iter()
            .find(|a| a.id == asset)
            .map_or_else(
                || "audio".into(),
                |a| aukin_daw::storage::song_title(std::path::Path::new(&a.file_name)),
            );
        let file = format!("{file} ({name}).wav");
        self.running_tool = Some(name.clone());
        self.status = format!("Ejecutando «{name}»…");
        let before = detect::arrangement(&self.current.song);
        let (sender, ctx) = (self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = tools::run(&tool, &frames, rate, &values)
                .and_then(|bytes| Asset::load(Arc::new(bytes), &file, rate))
                .map(|audio| (track, asset, file, audio))
                .map_err(|e| format!("{name}: {e:#}"));
            let _ = sender.send(Done::Tool(before, rate, Box::new(result)));
            ctx.request_repaint();
        });
    }

    /// Cambia el audio de los clips de la pista por el que devolvió la herramienta. Deshacer
    /// vuelve al anterior, que sigue en memoria.
    pub(super) fn apply_tool(&mut self, track: usize, old: u32, file_name: String, audio: Asset) {
        let in_memory = self
            .current
            .assets
            .keys()
            .map(|id| id + 1)
            .max()
            .unwrap_or(0);
        let id = self.current.song.next_asset_id().max(in_memory);
        self.current.song.assets.push(AssetInfo { id, file_name });
        self.current.assets.insert(id, audio);
        if let Some(track) = self.current.song.tracks.get_mut(track) {
            for clip in track.clips.iter_mut().filter(|c| c.asset == old) {
                clip.asset = id;
            }
        }
        self.remix = true;
        self.status = "Aplicado. Ctrl+Z para volver al audio anterior".into();
    }
}
