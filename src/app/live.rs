//! Modo en vivo: playlist y controles grandes, sin edición.

use aukin_daw::storage;
use eframe::egui::{self, Color32, RichText, vec2};

use super::theme::{self, Icon};
use super::{App, bar_text, time_text};

impl App {
    pub(super) fn setlist_panel(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let stopped = !self.engine.playing();
        ui.heading("Playlist");
        ui.add_enabled_ui(stopped, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Agregar").clicked() {
                    self.add_to_setlist();
                }
                if ui.button("Importar").clicked() {
                    self.import_setlist();
                }
                if ui
                    .add_enabled(
                        !self.settings.setlist.is_empty(),
                        egui::Button::new("Exportar"),
                    )
                    .clicked()
                {
                    self.export_setlist();
                }
            });
        });
        ui.separator();
        if self.settings.setlist.is_empty() {
            ui.weak("Agrega canciones .aukin para armar el show.");
        }
        let (mut chosen, mut swap, mut remove) = (None, None, None);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let count = self.settings.setlist.len();
                for (i, path) in self.settings.setlist.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let missing = self.missing_songs.get(i).copied().unwrap_or(false);
                        let title = storage::song_title(path);
                        let text = if missing {
                            RichText::new(format!("{:>2}   {title}  (no encontrada)", i + 1))
                                .size(21.0)
                                .color(Color32::LIGHT_RED)
                        } else {
                            RichText::new(format!("{:>2}   {title}", i + 1)).size(21.0)
                        };
                        let width = ui.available_width() - 40.0;
                        let button = egui::Button::selectable(self.selected_song == Some(i), text)
                            .min_size(vec2(width, 52.0))
                            .truncate();
                        // Mientras suena no se puede cambiar de canción por accidente.
                        if ui.add_enabled(stopped, button).clicked() {
                            chosen = Some(i);
                        }
                        if stopped {
                            ui.menu_button("...", |ui| {
                                if ui.add_enabled(i > 0, egui::Button::new("Subir")).clicked() {
                                    swap = Some((i, i - 1));
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(i + 1 < count, egui::Button::new("Bajar"))
                                    .clicked()
                                {
                                    swap = Some((i, i + 1));
                                    ui.close();
                                }
                                if ui.button("Quitar").clicked() {
                                    remove = Some(i);
                                    ui.close();
                                }
                            });
                        }
                    });
                }
            });
        if let Some(i) = chosen {
            self.select_song(i, &ctx);
        }
        if swap.is_some() || remove.is_some() {
            if let Some((a, b)) = swap {
                self.settings.setlist.swap(a, b);
            }
            if let Some(i) = remove {
                self.settings.setlist.remove(i);
            }
            self.selected_song = self
                .path
                .as_ref()
                .and_then(|p| self.settings.setlist.iter().position(|s| s == p));
            self.save_settings();
        }
    }

    pub(super) fn live_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let length = self.engine.end_seconds();
        let position = self.engine.position();
        let song = &self.current.song;
        let (bpm, beats) = (song.bpm, song.beats_per_bar);
        let tone = match song.transpose {
            0 => String::new(),
            semitones => format!("   Tono {semitones:+}"),
        };
        let current = self.selected_song;
        let count = self.settings.setlist.len();
        let next_index = current.map_or(0, |i| i + 1);
        let next_title = self
            .settings
            .setlist
            .get(next_index)
            .map(|p| storage::song_title(p));

        ui.vertical_centered(|ui| {
            ui.add_space(20.0);
            if self.wanted.is_some() {
                ui.spinner();
                ui.label(RichText::new("Cargando…").size(30.0));
            } else {
                ui.label(
                    RichText::new(&self.current.song.name)
                        .size(52.0)
                        .strong()
                        .color(Color32::WHITE),
                );
            }
            ui.label(
                RichText::new(format!("{bpm:.0} BPM   {beats}/4{tone}"))
                    .size(20.0)
                    .weak(),
            );
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(theme::LCD)
                .corner_radius(8.0)
                .inner_margin(vec2(28.0, 10.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{}   {}",
                            bar_text(position, &self.current.song),
                            time_text(position)
                        ))
                        .size(44.0)
                        .monospace()
                        .color(theme::LCD_TEXT),
                    );
                });
            ui.add_space(8.0);
            let progress = if length > 0.0 {
                (position / length) as f32
            } else {
                0.0
            };
            ui.add(
                egui::ProgressBar::new(progress)
                    .desired_height(16.0)
                    .fill(theme::ACCENT),
            );
            ui.weak(format!("Quedan {}", time_text(length - position)));
            ui.add_space(24.0);

            let stopped = !self.engine.playing();
            let previous = current.and_then(|i| i.checked_sub(1));
            let small = vec2(120.0, 110.0);
            let white = Color32::from_gray(230);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let total = small.x * 3.0 + 190.0 + 16.0 * 3.0;
                ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
                let can_previous = stopped && previous.is_some();
                if theme::icon_button(ui, Icon::Previous, small, white, can_previous, "Anterior")
                    .clicked()
                    && let Some(i) = previous
                {
                    self.select_song(i, &ctx);
                }
                if theme::icon_button(ui, Icon::Stop, small, white, true, "Detener").clicked() {
                    self.engine.stop();
                }
                let (icon, color) = if stopped {
                    (Icon::Play, theme::PLAY)
                } else {
                    (Icon::Pause, theme::ACCENT)
                };
                if theme::icon_button(
                    ui,
                    icon,
                    vec2(190.0, 110.0),
                    color,
                    true,
                    "Reproducir o pausar",
                )
                .clicked()
                {
                    self.toggle_play();
                }
                let can_next = stopped && next_index < count;
                if theme::icon_button(ui, Icon::Next, small, white, can_next, "Siguiente").clicked()
                {
                    self.select_song(next_index, &ctx);
                }
            });
            ui.add_space(16.0);
            // Saltar de sección y repetir una zona funciona también sonando.
            let markers = self.sorted_markers();
            let has_loop = self.current.song.loop_region.is_some();
            if !markers.is_empty() || has_loop {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                    for (_, marker) in &markers {
                        let text = RichText::new(&marker.name).size(22.0);
                        if ui
                            .add(egui::Button::new(text).min_size(vec2(130.0, 56.0)))
                            .clicked()
                        {
                            self.go_to(marker.time);
                        }
                    }
                    if has_loop {
                        let text = RichText::new("Bucle").size(22.0);
                        if ui
                            .add(
                                egui::Button::selectable(self.loop_on, text)
                                    .min_size(vec2(130.0, 56.0)),
                            )
                            .clicked()
                        {
                            self.toggle_loop();
                        }
                    }
                });
                ui.add_space(8.0);
            }
            if let Some(title) = next_title {
                ui.label(RichText::new(format!("Sigue: {title}")).size(22.0).weak());
            }
        });
    }
}
