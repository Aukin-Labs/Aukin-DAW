//! Mezclador: una tira por pista y los medidores de cada canal físico.

use aukin_daw::engine::METERS;
use eframe::egui::{self, Color32, RichText, Sense, vec2};

use super::{App, theme};

pub(super) const HEIGHT: f32 = 250.0;
const STRIP_WIDTH: f32 = 84.0;
const FADER_HEIGHT: f32 = 130.0;

impl App {
    pub(super) fn mixer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_top(|ui| {
            // Salidas físicas a la derecha, siempre visibles.
            let outputs = self.engine.channels.min(16);
            let outputs_width = (outputs as f32 * 18.0 + 20.0).max(70.0);
            let strips = (ui.available_width() - outputs_width).max(STRIP_WIDTH);
            ui.allocate_ui(vec2(strips, HEIGHT - 10.0), |ui| {
                egui::ScrollArea::horizontal()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            for index in 0..self.current.song.tracks.len() {
                                self.strip(ui, index);
                            }
                        });
                    });
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.weak("Salidas");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let levels = self.output_levels.iter().copied().take(outputs.min(METERS));
                    for (channel, level) in levels.enumerate() {
                        ui.vertical(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(14.0, 165.0), Sense::hover());
                            theme::meter(ui.painter(), rect, level);
                            ui.label(RichText::new((channel + 1).to_string()).small());
                        });
                    }
                });
            });
        });
    }

    fn strip(&mut self, ui: &mut egui::Ui, index: usize) {
        let color = theme::track_color(index);
        let level = self.track_levels.get(index).copied().unwrap_or(0.0);
        let frame = egui::Frame::new()
            .fill(theme::HEADER)
            .corner_radius(4.0)
            .inner_margin(4.0);
        let mut open_effects = false;
        let changed = frame
            .show(ui, |ui| {
                ui.set_width(STRIP_WIDTH - 8.0);
                let track = &mut self.current.song.tracks[index];
                let mut changed = false;
                let transposed = self.current.song.transpose != 0;
                ui.vertical_centered(|ui| {
                    let (bar, _) =
                        ui.allocate_exact_size(vec2(STRIP_WIDTH - 8.0, 4.0), Sense::hover());
                    ui.painter().rect_filled(bar, 2.0, color);
                    ui.add(
                        egui::Label::new(RichText::new(&track.name).color(Color32::WHITE))
                            .truncate(),
                    );
                    ui.add(egui::Label::new(RichText::new(&track.bus).small().weak()).truncate());

                    ui.spacing_mut().slider_width = 62.0;
                    let pan = ui
                        .add(egui::Slider::new(&mut track.pan, -1.0..=1.0).show_value(false))
                        .on_hover_text("Paneo (doble clic: centro)");
                    if pan.double_clicked() {
                        track.pan = 0.0;
                        changed = true;
                    }
                    changed |= pan.changed();

                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.spacing_mut().slider_width = FADER_HEIGHT - 20.0;
                        let fader = ui.add(
                            egui::Slider::new(&mut track.gain, 0.0..=2.0)
                                .vertical()
                                .show_value(false),
                        );
                        if fader.double_clicked() {
                            track.gain = 1.0;
                            changed = true;
                        }
                        changed |= fader.changed();
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(9.0, FADER_HEIGHT - 20.0), Sense::hover());
                        theme::meter(ui.painter(), rect, level);
                    });
                    let db = if track.gain > 0.001 {
                        format!("{:+.1}", theme::to_db(track.gain))
                    } else {
                        "-inf".into()
                    };
                    ui.label(RichText::new(db).small().monospace());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        changed |= theme::letter_toggle(
                            ui,
                            &mut track.mute,
                            "M",
                            theme::MUTE,
                            "Silenciar",
                        );
                        changed |=
                            theme::letter_toggle(ui, &mut track.solo, "S", theme::SOLO, "Solo");
                        let active = track.effects.any() || track.autotune.on;
                        open_effects = ui
                            .add(egui::Button::selectable(
                                active,
                                RichText::new("FX").small(),
                            ))
                            .on_hover_text("Efectos de la pista")
                            .clicked();
                    });
                    if transposed {
                        let mut follows = track.changes_pitch();
                        if ui
                            .checkbox(&mut follows, "Tono")
                            .on_hover_text("Esta pista sigue el cambio de tono de la canción")
                            .changed()
                        {
                            track.keep_pitch = Some(!follows);
                            changed = true;
                        }
                    }
                });
                changed
            })
            .inner;
        if changed {
            self.remix = true;
        }
        if open_effects {
            self.fx_window = Some(index);
        }
    }
}
