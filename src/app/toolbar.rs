//! Barra de menús y barra de transporte.

use aukin_daw::pitch;
use eframe::egui::{self, Button, RichText, vec2};

use super::config::{Snap, TimeDisplay};
use super::theme::{self, Icon};
use super::{App, bar_text, prefs, time_text};

fn item(ui: &mut egui::Ui, enabled: bool, text: &str, shortcut: &str) -> bool {
    let clicked = ui
        .add_enabled(enabled, Button::new(text).shortcut_text(shortcut))
        .clicked();
    if clicked {
        ui.close();
    }
    clicked
}

impl App {
    pub(super) fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let edit = !self.live;
        let clip = edit && self.selected_clip.is_some();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("Archivo", |ui| {
                if item(ui, edit, "Nueva canción", "Ctrl+N") {
                    self.new_song();
                }
                if item(ui, edit, "Abrir…", "Ctrl+O") {
                    self.open_dialog(&ctx);
                }
                if item(ui, edit, "Guardar", "Ctrl+S") {
                    self.save(false);
                }
                if item(ui, edit, "Guardar como…", "Ctrl+Mayús+S") {
                    self.save(true);
                }
                ui.separator();
                if item(ui, edit, "Importar audio…", "Ctrl+I") {
                    self.import_audio(&ctx);
                }
                if item(ui, edit, "Abrir copia de respaldo…", "") {
                    self.open_backup(&ctx);
                }
                ui.separator();
                if item(ui, true, "Importar playlist…", "") {
                    self.import_setlist();
                }
                if item(
                    ui,
                    !self.settings.setlist.is_empty(),
                    "Exportar playlist…",
                    "",
                ) {
                    self.export_setlist();
                }
                ui.separator();
                if item(ui, true, "Salir", "") {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Editar", |ui| {
                if item(ui, edit && !self.undo.is_empty(), "Deshacer", "Ctrl+Z") {
                    self.step_history(true);
                }
                if item(ui, edit && !self.redo.is_empty(), "Rehacer", "Ctrl+Y") {
                    self.step_history(false);
                }
                ui.separator();
                if item(ui, edit, "Dividir en el cursor", "S") {
                    self.split_at_cursor();
                }
                if item(ui, edit, "Agregar marcador", "K") {
                    let position = self.engine.position();
                    self.add_marker(position);
                }
                if item(
                    ui,
                    edit && self.current.song.loop_region.is_some(),
                    "Quitar el bucle",
                    "",
                ) {
                    self.current.song.loop_region = None;
                    self.loop_on = false;
                }
                ui.separator();
                if item(ui, clip, "Duplicar clip", "Ctrl+D") {
                    self.duplicate_clip();
                }
                if item(ui, clip, "Borrar clip", "Supr") {
                    self.delete_clip();
                }
                ui.separator();
                if item(ui, edit, "Preferencias…", "Ctrl+,") {
                    self.preferences = Some(prefs::Tab::Audio);
                }
            });
            ui.menu_button("Ver", |ui| {
                let mut changed = ui
                    .checkbox(&mut self.settings.show_mixer, "Mezclador (M)")
                    .changed();
                changed |= ui
                    .checkbox(&mut self.settings.follow_playhead, "Seguir el cursor")
                    .changed();
                ui.separator();
                changed |= ui
                    .radio_value(
                        &mut self.settings.time_display,
                        TimeDisplay::Bars,
                        "Compases",
                    )
                    .changed();
                changed |= ui
                    .radio_value(
                        &mut self.settings.time_display,
                        TimeDisplay::Time,
                        "Minutos y segundos",
                    )
                    .changed();
                if changed {
                    self.save_settings();
                }
                ui.separator();
                if item(ui, edit, "Acercar la línea de tiempo", "+") {
                    self.zoom_by(1.25);
                }
                if item(ui, edit, "Alejar la línea de tiempo", "−") {
                    self.zoom_by(0.8);
                }
                if item(ui, edit, "Ver toda la canción", "F") {
                    self.zoom_to_fit();
                }
                ui.separator();
                if item(ui, true, "Interfaz más grande", "Ctrl +") {
                    self.step_ui_scale(&ctx, 1);
                }
                if item(ui, true, "Interfaz más pequeña", "Ctrl −") {
                    self.step_ui_scale(&ctx, -1);
                }
                if item(ui, true, "Tamaño normal de la interfaz", "Ctrl 0") {
                    self.set_ui_scale(&ctx, 1.0);
                }
                ui.separator();
                if item(ui, true, "Pantalla completa", "F11") {
                    let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
                }
            });
            self.tools_menu(ui);
            ui.menu_button("Ayuda", |ui| {
                if item(ui, edit, "Atajos de teclado", "") {
                    self.preferences = Some(prefs::Tab::Shortcuts);
                }
                ui.weak(concat!("Aukin DAW ", env!("CARGO_PKG_VERSION")));
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .selectable_label(self.live, RichText::new("  EN VIVO  ").strong())
                    .clicked()
                {
                    self.set_live(&ctx, true);
                }
                if ui
                    .selectable_label(!self.live, RichText::new("  EDITAR  ").strong())
                    .clicked()
                {
                    self.set_live(&ctx, false);
                }
            });
        });
    }

    pub(super) fn transport(&mut self, ui: &mut egui::Ui) {
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            let size = vec2(40.0, 30.0);
            let white = egui::Color32::from_gray(225);
            if theme::icon_button(
                ui,
                Icon::Previous,
                size,
                white,
                true,
                "Ir al inicio (Inicio)",
            )
            .clicked()
            {
                self.engine.seek(0.0);
                self.scroll_seconds = 0.0;
            }
            let (icon, color) = if self.engine.playing() {
                (Icon::Pause, theme::ACCENT)
            } else {
                (Icon::Play, theme::PLAY)
            };
            if theme::icon_button(ui, icon, size, color, true, "Reproducir o pausar (Espacio)")
                .clicked()
            {
                self.toggle_play();
            }
            if theme::icon_button(ui, Icon::Stop, size, white, true, "Detener").clicked() {
                self.engine.stop();
            }

            let has_loop = self.current.song.loop_region.is_some();
            let hint = if has_loop {
                "Repetir la zona (L)"
            } else {
                "Arrastra con el botón derecho sobre la regla para definirla"
            };
            if ui
                .add_enabled(has_loop, egui::Button::selectable(self.loop_on, "Bucle"))
                .on_hover_text(hint)
                .clicked()
            {
                self.toggle_loop();
            }

            ui.separator();
            let position = self.engine.position();
            let bar = bar_text(position, &self.current.song);
            egui::Frame::new()
                .fill(theme::LCD)
                .corner_radius(4.0)
                .inner_margin(vec2(10.0, 3.0))
                .show(ui, |ui| {
                    let lcd = |text: String| {
                        RichText::new(text)
                            .monospace()
                            .size(20.0)
                            .color(theme::LCD_TEXT)
                    };
                    ui.add_sized([74.0, 24.0], egui::Label::new(lcd(bar)));
                    ui.separator();
                    ui.add_sized([90.0, 24.0], egui::Label::new(lcd(time_text(position))));
                });

            ui.separator();
            ui.label("Tempo");
            let tempo = egui::DragValue::new(&mut self.current.song.bpm)
                .range(30.0..=300.0)
                .speed(0.25)
                .suffix(" BPM");
            let mapped = !self.current.song.beats.is_empty();
            ui.add_enabled(!mapped, tempo)
                .on_hover_text("Arrastra o haz doble clic para escribir")
                .on_disabled_hover_text("Promedio del mapa de pulsos");
            if mapped
                && ui
                    .button("Quitar mapa")
                    .on_hover_text("El tempo sigue un mapa de pulsos; volver a un tempo fijo")
                    .clicked()
            {
                self.current.song.beats.clear();
            }
            if ui
                .add_enabled(!self.detecting, egui::Button::new("Detectar pulsos"))
                .on_hover_text(
                    "Mapa de tempo y compás desde la pista del clip seleccionado; sin selección, desde todo lo que suena",
                )
                .clicked()
            {
                let track = self.selected_clip.map(|(track, _)| track);
                if let Err(e) = self.detect_beats(track, ui.ctx()) {
                    self.status = e;
                }
            }
            ui.label("Compás");
            ui.add(
                egui::DragValue::new(&mut self.current.song.beats_per_bar)
                    .range(1..=12)
                    .speed(0.05)
                    .suffix("/4"),
            );

            ui.label("Tono");
            egui::ComboBox::from_id_salt("tono")
                .width(48.0)
                .selected_text(format!("{:+}", self.current.song.transpose))
                .show_ui(ui, |ui| {
                    for semitones in (-pitch::RANGE..=pitch::RANGE).rev() {
                        ui.selectable_value(
                            &mut self.current.song.transpose,
                            semitones,
                            format!("{semitones:+}"),
                        );
                    }
                })
                .response
                .on_hover_text(
                    "Semitonos arriba o abajo, sin cambiar la velocidad. La batería y el click no cambian",
                );

            ui.separator();
            if ui
                .button("1 aquí")
                .on_hover_text("El compás 1 empieza donde está el cursor")
                .clicked()
            {
                self.current.song.first_beat = position;
            }
            ui.add(
                egui::DragValue::new(&mut self.current.song.first_beat)
                    .range(0.0..=3600.0)
                    .speed(0.005)
                    .fixed_decimals(3)
                    .suffix(" s"),
            )
            .on_hover_text("Inicio del compás 1: arrastra para afinarlo");
            ui.toggle_value(&mut self.current.song.click, "Click")
                .on_hover_text("Click generado, por la salida «Click»");
            ui.add(
                egui::DragValue::new(&mut self.current.song.count_in)
                    .range(0..=4)
                    .speed(0.05)
                    .prefix("Cuenta "),
            )
            .on_hover_text("Compases de cuenta antes de reproducir (0 = sin cuenta)");

            ui.separator();
            ui.label("Imán");
            let before = self.settings.snap;
            egui::ComboBox::from_id_salt("snap")
                .selected_text(self.settings.snap.label())
                .show_ui(ui, |ui| {
                    for snap in Snap::ALL {
                        ui.selectable_value(&mut self.settings.snap, snap, snap.label());
                    }
                });
            if self.settings.snap != before {
                self.save_settings();
            }

            ui.separator();
            ui.label("Zoom");
            if ui.small_button("−").on_hover_text("Alejar (−)").clicked() {
                self.zoom_by(0.8);
            }
            ui.add(
                egui::Slider::new(&mut self.zoom, Self::ZOOM_RANGE)
                    .logarithmic(true)
                    .show_value(false),
            )
            .on_hover_text("También con Ctrl + rueda");
            if ui.small_button("+").on_hover_text("Acercar (+)").clicked() {
                self.zoom_by(1.25);
            }
            if ui
                .small_button("Todo")
                .on_hover_text("Ver toda la canción (F)")
                .clicked()
            {
                self.zoom_to_fit();
            }

            ui.separator();
            if ui
                .add_enabled(!self.importing, Button::new("+ Audio"))
                .clicked()
            {
                let ctx = ui.ctx().clone();
                self.import_audio(&ctx);
            }
            if ui
                .selectable_label(self.settings.show_mixer, "Mezclador")
                .clicked()
            {
                self.settings.show_mixer = !self.settings.show_mixer;
                self.save_settings();
            }
            if ui.button("Preferencias").clicked() {
                self.preferences = Some(prefs::Tab::Audio);
            }
        });
        ui.add_space(3.0);
    }
}
