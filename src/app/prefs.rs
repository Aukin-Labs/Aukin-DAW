//! Ventana de preferencias.

use aukin_daw::engine::Output;
use aukin_daw::model::BUSES;
use eframe::egui::{self, vec2};
use rfd::FileDialog;

use super::config::{Settings, Snap, TimeDisplay, data_dir};
use super::{App, theme};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tab {
    Audio,
    Routing,
    Interface,
    Editing,
    Live,
    Files,
    Shortcuts,
}

const TABS: [(Tab, &str); 7] = [
    (Tab::Audio, "Audio"),
    (Tab::Routing, "Salidas"),
    (Tab::Interface, "Interfaz"),
    (Tab::Editing, "Edición"),
    (Tab::Live, "En vivo"),
    (Tab::Files, "Archivos"),
    (Tab::Shortcuts, "Atajos"),
];

const SHORTCUTS: [(&str, &str); 17] = [
    ("Espacio", "Reproducir o pausar"),
    ("Inicio", "Volver al principio"),
    ("Ctrl+N / Ctrl+O", "Nueva canción / abrir"),
    ("Ctrl+S / Ctrl+Mayús+S", "Guardar / guardar como"),
    ("Ctrl+I", "Importar audio"),
    ("Ctrl+Z / Ctrl+Y", "Deshacer / rehacer"),
    ("Ctrl+D", "Duplicar clip"),
    ("Supr", "Borrar clip"),
    ("G", "Activar o quitar el imán"),
    ("Alt al arrastrar", "Mover sin imán"),
    ("M", "Mostrar el mezclador"),
    ("Ctrl + rueda", "Zoom"),
    ("Mayús + rueda", "Desplazar en el tiempo"),
    ("Botón central", "Arrastrar la línea de tiempo"),
    ("Doble clic en un fader", "Volver a 0 dB o al centro"),
    ("Ctrl+,", "Preferencias"),
    ("F11", "Pantalla completa"),
];

impl App {
    pub(super) fn preferences_window(&mut self, ctx: &egui::Context) {
        let Some(mut tab) = self.preferences else { return };
        let mut open = true;
        let mut reconnect = false;
        let before = serde_json::to_vec(&self.settings).unwrap_or_default();

        egui::Window::new("Preferencias")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_width(660.0);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(100.0);
                        for (value, name) in TABS {
                            let button = egui::Button::selectable(tab == value, name).min_size(vec2(100.0, 30.0));
                            if ui.add(button).clicked() {
                                tab = value;
                            }
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.set_min_height(430.0);
                        ui.spacing_mut().item_spacing.y = 9.0;
                        match tab {
                            Tab::Audio => reconnect = self.audio_tab(ui),
                            Tab::Routing => self.routing_tab(ui),
                            Tab::Interface => self.interface_tab(ui),
                            Tab::Editing => self.editing_tab(ui),
                            Tab::Live => self.live_tab(ui),
                            Tab::Files => self.files_tab(ui),
                            Tab::Shortcuts => shortcuts_tab(ui),
                        }
                    });
                });
            });

        self.preferences = open.then_some(tab);
        if tab != Tab::Routing || !open {
            self.engine.set_test_channel(0);
        }
        if reconnect {
            self.connect_audio();
        }
        if serde_json::to_vec(&self.settings).unwrap_or_default() != before {
            self.remix = true;
            self.save_settings();
        }
    }

    /// Devuelve `true` si hay que reabrir la salida de audio.
    fn audio_tab(&mut self, ui: &mut egui::Ui) -> bool {
        let mut reconnect = false;
        ui.heading("Dispositivo de salida");
        egui::ComboBox::from_id_salt("device")
            .width(360.0)
            .selected_text(self.engine.device_name.clone())
            .show_ui(ui, |ui| {
                for name in &self.devices {
                    if ui.selectable_label(*name == self.engine.device_name, name).clicked() {
                        self.settings.device = Some(name.clone());
                        reconnect = true;
                    }
                }
            });
        let label = |size: Option<u32>| match size {
            Some(n) => {
                format!("{n} muestras ({:.1} ms)", n as f32 * 1000.0 / self.engine.rate as f32)
            }
            None => "Automático (recomendado)".into(),
        };
        ui.label("Tamaño de búfer");
        egui::ComboBox::from_id_salt("buffer").width(260.0).selected_text(label(self.settings.buffer)).show_ui(
            ui,
            |ui| {
                for size in [None, Some(128), Some(256), Some(512), Some(1024), Some(2048)] {
                    reconnect |= ui.selectable_value(&mut self.settings.buffer, size, label(size)).changed();
                }
            },
        );
        if self.settings.buffer.is_some() && self.engine.buffer.is_none() {
            ui.colored_label(theme::MUTE, "El dispositivo no aceptó ese tamaño; se usa el automático.");
        }
        ui.weak("Un búfer chico responde antes; uno grande evita cortes.");
        ui.label(format!("{} canales a {} Hz", self.engine.channels, self.engine.rate));
        ui.weak("La frecuencia se cambia en la configuración de sonido de Windows.");
        reconnect |= ui.button("Buscar dispositivos de nuevo").clicked();
        reconnect
    }

    fn routing_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Salidas");
        ui.weak(format!("Para «{}». Cada equipo guarda las suyas.", self.engine.device_name));
        let channels = self.engine.channels;
        let routes = self.settings.routes.entry(self.engine.device_name.clone()).or_default();
        egui::Grid::new("routes").num_columns(2).spacing(vec2(20.0, 10.0)).show(ui, |ui| {
            for bus in BUSES {
                ui.label(bus);
                let mut output = routes.get(bus).copied().unwrap_or_default();
                let previous = output;
                let text =
                    if output.fits(channels) { output.label() } else { format!("{} - no disponible", output.label()) };
                egui::ComboBox::from_id_salt(("route", bus)).width(200.0).selected_text(text).show_ui(ui, |ui| {
                    for stereo in [true, false] {
                        for first in (0..channels).step_by(if stereo { 2 } else { 1 }) {
                            let option = Output { first, stereo };
                            if option.fits(channels) {
                                ui.selectable_value(&mut output, option, option.label());
                            }
                        }
                    }
                });
                if output != previous {
                    routes.insert(bus.into(), output);
                }
                ui.end_row();
            }
        });
        ui.separator();
        ui.label("Probar canal con un tono");
        ui.horizontal_wrapped(|ui| {
            for channel in 1..=channels {
                let active = self.engine.test_channel() == channel;
                if ui.add(egui::Button::selectable(active, channel.to_string()).min_size(vec2(36.0, 30.0))).clicked() {
                    self.engine.set_test_channel(if active { 0 } else { channel });
                }
            }
        });
        ui.weak("Consejo: con una salida estéreo y un cable en Y, pon Click en mono 1 y Música en mono 2.");
    }

    fn interface_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Interfaz");
        ui.label("Tamaño de la interfaz");
        ui.horizontal(|ui| {
            for scale in [0.85, 1.0, 1.15, 1.3, 1.5] {
                let text = format!("{:.0} %", scale * 100.0);
                if ui.selectable_label((self.settings.ui_scale - scale).abs() < 0.01, text).clicked() {
                    self.settings.ui_scale = scale;
                    ui.ctx().set_zoom_factor(scale);
                }
            }
        });
        ui.label("Alto de las pistas");
        ui.add(egui::Slider::new(&mut self.settings.lane_height, 84.0..=200.0).suffix(" px"));
        ui.label("Intensidad de la cuadrícula");
        ui.add(egui::Slider::new(&mut self.settings.grid_strength, 0.3..=2.5));
        ui.checkbox(&mut self.settings.show_mixer, "Mostrar el mezclador");
    }

    fn editing_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Edición");
        ui.label("Regla y cuadrícula en");
        ui.radio_value(&mut self.settings.time_display, TimeDisplay::Bars, "Compases y tiempos");
        ui.radio_value(&mut self.settings.time_display, TimeDisplay::Time, "Minutos y segundos");
        ui.label("Imán");
        ui.horizontal(|ui| {
            for snap in Snap::ALL {
                ui.selectable_value(&mut self.settings.snap, snap, snap.label());
            }
        });
        ui.checkbox(&mut self.settings.follow_playhead, "La vista sigue al cursor al reproducir");
        ui.weak("El tempo y el compás son de cada canción: se cambian en la barra de transporte.");
    }

    fn live_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("En vivo");
        ui.checkbox(&mut self.settings.live_auto_next, "Al terminar una canción, cargar la siguiente");
        ui.weak("Queda lista, pero no empieza sola.");
        ui.checkbox(&mut self.settings.live_fullscreen, "Pantalla completa al entrar en vivo");
    }

    fn files_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Archivos");
        ui.checkbox(&mut self.settings.reopen_last, "Abrir la última canción al iniciar");
        ui.label("Carpeta de canciones");
        let folder = self.settings.songs_folder.as_ref().map(|p| p.display().to_string());
        ui.weak(folder.as_deref().unwrap_or("Sin definir"));
        ui.horizontal(|ui| {
            if ui.button("Elegir carpeta…").clicked() {
                if let Some(path) = FileDialog::new().pick_folder() {
                    self.settings.songs_folder = Some(path);
                }
            }
            if ui.add_enabled(folder.is_some(), egui::Button::new("Quitar")).clicked() {
                self.settings.songs_folder = None;
            }
        });
        ui.separator();
        ui.label("Ajustes y playlists importadas");
        ui.weak(data_dir().display().to_string());
        if ui.button("Restaurar ajustes de fábrica").on_hover_text("La playlist se conserva").clicked() {
            let setlist = std::mem::take(&mut self.settings.setlist);
            self.settings = Settings { setlist, ..Settings::default() };
            ui.ctx().set_zoom_factor(self.settings.ui_scale);
        }
    }
}

fn shortcuts_tab(ui: &mut egui::Ui) {
    ui.heading("Atajos");
    egui::Grid::new("shortcuts").num_columns(2).striped(true).spacing(vec2(30.0, 4.0)).show(ui, |ui| {
        for (keys, action) in SHORTCUTS {
            ui.monospace(keys);
            ui.label(action);
            ui.end_row();
        }
    });
}
