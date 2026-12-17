//! Vista de arreglo: regla, cuadrícula, cabeceras de pista, clips y cursor.

use aukin_daw::media::PEAKS_PER_SECOND;
use aukin_daw::model::{BUSES, Clip};
use eframe::egui::{self, Color32, CursorIcon, Painter, Rangef, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

use super::config::TimeDisplay;
use super::theme;
use super::{App, time_text};

const HEADER_WIDTH: f32 = 230.0;
const RULER_HEIGHT: f32 = 28.0;
const SCROLL_HEIGHT: f32 = 14.0;

/// Arrastre de un clip en curso.
pub(super) struct Drag {
    track: usize,
    clip: usize,
    origin: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Line {
    Major,
    Medium,
    Minor,
}

/// Qué parte del tiempo se ve y dónde.
#[derive(Clone, Copy)]
struct View {
    left: f32,
    width: f32,
    zoom: f32,
    scroll: f64,
}

impl View {
    fn x(&self, seconds: f64) -> f32 {
        self.left + (seconds - self.scroll) as f32 * self.zoom
    }

    fn seconds(&self, x: f32) -> f64 {
        (self.scroll + ((x - self.left) / self.zoom) as f64).max(0.0)
    }

    fn end(&self) -> f64 {
        self.scroll + (self.width / self.zoom) as f64
    }
}

struct Grid {
    lines: Vec<(f64, Line)>,
    /// (segundos, texto) para la regla.
    labels: Vec<(f64, String)>,
    /// Intervalos con fondo alterno.
    shaded: Vec<(f64, f64)>,
}

/// Menor `base * 2^n` que ocupa al menos `pixels`.
fn spaced(base: f64, zoom: f32, pixels: f32) -> u64 {
    let mut n = 1;
    while base * n as f64 * (zoom as f64) < pixels as f64 {
        n *= 2;
    }
    n
}

fn grid(view: View, display: TimeDisplay, bpm: f64, beats_per_bar: u32) -> Grid {
    let mut grid = Grid { lines: Vec::new(), labels: Vec::new(), shaded: Vec::new() };
    match display {
        TimeDisplay::Bars => {
            let beat = 60.0 / bpm;
            let bar = beat * beats_per_bar as f64;
            let label_every = spaced(bar, view.zoom, 46.0);
            // Cuántas subdivisiones por tiempo caben sin ensuciar.
            let parts: u64 = [4, 2, 1].into_iter().find(|p| (beat / *p as f64) as f32 * view.zoom >= 14.0).unwrap_or(0);
            let step = if parts > 0 { beat / parts as f64 } else { bar * spaced(bar, view.zoom, 14.0) as f64 };
            let mut i = (view.scroll / step) as u64;
            while i as f64 * step <= view.end() {
                let t = i as f64 * step;
                let bar_position = t / bar;
                let on_bar = (bar_position - bar_position.round()).abs() < 1e-6;
                let beat_position = t / beat;
                let on_beat = (beat_position - beat_position.round()).abs() < 1e-6;
                let number = bar_position.round() as u64;
                let kind = if on_bar && number % label_every == 0 {
                    Line::Major
                } else if on_bar || (on_beat && parts > 1) {
                    Line::Medium
                } else {
                    Line::Minor
                };
                grid.lines.push((t, kind));
                if on_bar && number % label_every == 0 {
                    grid.labels.push((t, (number + 1).to_string()));
                }
                i += 1;
            }
            let group = bar * label_every as f64;
            let mut i = (view.scroll / group) as u64;
            while i as f64 * group <= view.end() {
                if i % 2 == 1 {
                    grid.shaded.push((i as f64 * group, (i + 1) as f64 * group));
                }
                i += 1;
            }
        }
        TimeDisplay::Time => {
            let step = [0.1, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 120.0]
                .into_iter()
                .find(|s| *s as f32 * view.zoom >= 80.0)
                .unwrap_or(300.0);
            let minor = step / 5.0;
            let mut i = (view.scroll / minor) as u64;
            while i as f64 * minor <= view.end() {
                let t = i as f64 * minor;
                grid.lines.push((t, if i % 5 == 0 { Line::Major } else { Line::Minor }));
                if i % 5 == 0 {
                    grid.labels.push((t, time_text(t)));
                }
                i += 1;
            }
        }
    }
    grid
}

fn paint_grid(painter: &Painter, rect: Rect, view: View, grid: &Grid, strength: f32) {
    for (from, to) in &grid.shaded {
        let band = Rect::from_x_y_ranges(Rangef::new(view.x(*from), view.x(*to)), rect.y_range()).intersect(rect);
        if band.is_positive() {
            painter.rect_filled(band, 0.0, Color32::from_white_alpha((6.0 * strength) as u8));
        }
    }
    for (t, kind) in &grid.lines {
        let alpha = match kind {
            Line::Major => 60.0,
            Line::Medium => 34.0,
            Line::Minor => 15.0,
        };
        let x = view.x(*t);
        if rect.x_range().contains(x) {
            let color = Color32::from_white_alpha((alpha * strength).min(255.0) as u8);
            painter.vline(x, rect.y_range(), Stroke::new(1.0, color));
        }
    }
}

impl App {
    fn snap_time(&self, ui: &egui::Ui, seconds: f64) -> f64 {
        let step = self.settings.snap.step(self.current.song.bpm, self.current.song.beats_per_bar);
        match step {
            // Alt suelta el imán mientras se arrastra.
            Some(step) if !ui.input(|i| i.modifiers.alt) => (seconds / step).round() * step,
            _ => seconds,
        }
    }

    /// Ctrl+rueda acerca donde está el puntero; Mayús+rueda o botón central desplazan.
    fn navigate(&mut self, ui: &egui::Ui, area: Rect, lanes_left: f32) {
        let Some(pointer) = ui.input(|i| i.pointer.hover_pos()).filter(|p| area.contains(*p)) else { return };
        if !ui.ui_contains_pointer() {
            return;
        }
        let (zoom, pan, middle) = ui.input(|i| {
            let middle = i.pointer.middle_down().then(|| i.pointer.delta().x).unwrap_or(0.0);
            (i.zoom_delta(), i.smooth_scroll_delta.x, middle)
        });
        if zoom != 1.0 {
            let offset = (pointer.x - lanes_left).max(0.0);
            let under = self.scroll_seconds + (offset / self.zoom) as f64;
            self.zoom = (self.zoom * zoom).clamp(2.0, 400.0);
            self.scroll_seconds = under - (offset / self.zoom) as f64;
        }
        self.scroll_seconds = (self.scroll_seconds - ((pan + middle) / self.zoom) as f64).max(0.0);
    }

    pub(super) fn timeline(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let lanes_left = area.left() + HEADER_WIDTH;
        self.navigate(ui, area, lanes_left);

        let length = self.engine.end_seconds();
        let width = (area.right() - lanes_left).max(50.0);
        let visible = (width / self.zoom) as f64;
        if self.settings.follow_playhead && self.engine.playing() {
            let position = self.engine.position();
            if position < self.scroll_seconds || position > self.scroll_seconds + visible * 0.95 {
                self.scroll_seconds = (position - visible * 0.05).max(0.0);
            }
        }
        let view = View { left: lanes_left, width, zoom: self.zoom, scroll: self.scroll_seconds };
        let grid = grid(view, self.settings.time_display, self.current.song.bpm, self.current.song.beats_per_bar);

        // Regla: clic o arrastre mueve el cursor de reproducción.
        let (ruler_row, _) = ui.allocate_exact_size(vec2(area.width(), RULER_HEIGHT), Sense::hover());
        let ruler = Rect::from_min_max(pos2(lanes_left, ruler_row.top()), ruler_row.max);
        let painter = ui.painter_at(ruler_row);
        painter.rect_filled(ruler_row, 0.0, theme::HEADER);
        for (t, kind) in &grid.lines {
            let x = view.x(*t);
            if ruler.x_range().contains(x) {
                let height = if *kind == Line::Major { 12.0 } else { 5.0 };
                painter.vline(x, ruler.bottom() - height..=ruler.bottom(), (1.0, Color32::from_gray(140)));
            }
        }
        for (t, label) in &grid.labels {
            let x = view.x(*t);
            if x >= ruler.left() - 1.0 {
                painter.text(
                    pos2(x + 4.0, ruler.top() + 10.0),
                    egui::Align2::LEFT_CENTER,
                    label,
                    egui::FontId::monospace(11.0),
                    Color32::from_gray(225),
                );
            }
        }
        let response = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click_and_drag());
        if let Some(pointer) = response.interact_pointer_pos() {
            let time = self.snap_time(ui, view.seconds(pointer.x));
            self.engine.seek(time);
        }

        let mut lanes: Vec<Rangef> = Vec::new();
        let tracks_height = (area.height() - RULER_HEIGHT - SCROLL_HEIGHT).max(0.0);
        let (tracks_rect, _) = ui.allocate_exact_size(vec2(area.width(), tracks_height), Sense::hover());
        let mut content = ui.new_child(egui::UiBuilder::new().max_rect(tracks_rect));
        content.set_clip_rect(tracks_rect);
        egui::ScrollArea::vertical().auto_shrink(false).show(&mut content, |ui| {
            self.tracks(ui, view, &grid, &mut lanes);
        });

        self.drop_clip(ui, &lanes);
        #[cfg(test)]
        {
            self.layout = (lanes_left, lanes);
        }
        self.scrollbar(ui, area, lanes_left, length, visible);

        let x = view.x(self.engine.position());
        if x >= lanes_left && x <= area.right() {
            let painter = ui.painter_at(area);
            painter.vline(x, ruler.top()..=tracks_rect.bottom(), (1.5, theme::ACCENT));
            painter.add(egui::Shape::convex_polygon(
                vec![pos2(x - 5.0, ruler.top()), pos2(x + 5.0, ruler.top()), pos2(x, ruler.top() + 7.0)],
                theme::ACCENT,
                Stroke::NONE,
            ));
        }
    }

    fn tracks(&mut self, ui: &mut egui::Ui, view: View, grid: &Grid, lanes: &mut Vec<Rangef>) {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let height = self.settings.lane_height;
        let width = ui.available_width();
        let mut delete = None;
        let count = self.current.song.tracks.len();

        for index in 0..count {
            let (row, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            let header = Rect::from_min_size(row.min, vec2(HEADER_WIDTH, height));
            let lane = Rect::from_min_max(pos2(header.right(), row.top()), row.max);
            lanes.push(lane.y_range());
            self.track_header(ui, header, index, &mut delete);
            self.lane(ui, lane, view, grid, index);
        }

        // Espacio libre bajo las pistas, con la cuadrícula continuada.
        let rest = vec2(width, (ui.available_height()).max(80.0));
        let (row, response) = ui.allocate_exact_size(rest, Sense::click());
        let lane = Rect::from_min_max(pos2(view.left, row.top()), row.max);
        paint_grid(&ui.painter_at(lane), lane, view, grid, self.settings.grid_strength);
        if response.clicked() {
            self.selected_clip = None;
        }
        if count == 0 {
            ui.painter().text(
                lane.center_top() + vec2(0.0, 40.0),
                egui::Align2::CENTER_CENTER,
                "Importa audio (Ctrl+I) para crear las pistas",
                egui::FontId::proportional(16.0),
                Color32::from_gray(170),
            );
        }

        if let Some(index) = delete {
            self.current.song.tracks.remove(index);
            self.selected_clip = None;
            self.drag = None;
            self.remix = true;
        }
    }

    fn track_header(&mut self, ui: &mut egui::Ui, rect: Rect, index: usize, delete: &mut Option<usize>) {
        let color = theme::track_color(index);
        ui.painter().rect_filled(rect.shrink2(vec2(0.0, 0.5)), 0.0, theme::HEADER);
        ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(5.0, rect.height())), 0.0, color);
        let meter = Rect::from_min_max(pos2(rect.right() - 9.0, rect.top() + 4.0), rect.max - vec2(3.0, 4.0));
        theme::meter(ui.painter(), meter, self.track_levels.get(index).copied().unwrap_or(0.0));

        let inner = Rect::from_min_max(rect.min + vec2(11.0, 6.0), rect.max - vec2(14.0, 3.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt(("header", index)));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        let ui = &mut child;
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        let track = &mut self.current.song.tracks[index];
        let mut changed = false;

        ui.horizontal(|ui| {
            let name = egui::TextEdit::singleline(&mut track.name).desired_width(125.0);
            changed |= ui.add(name).changed();
            changed |= theme::letter_toggle(ui, &mut track.mute, "M", theme::MUTE, "Silenciar");
            changed |= theme::letter_toggle(ui, &mut track.solo, "S", theme::SOLO, "Solo");
            if ui.small_button("x").on_hover_text("Eliminar pista (se puede deshacer)").clicked() {
                *delete = Some(index);
            }
        });
        ui.horizontal(|ui| {
            ui.weak("Salida");
            egui::ComboBox::from_id_salt(("bus", index)).width(110.0).selected_text(&track.bus).show_ui(ui, |ui| {
                for bus in BUSES {
                    changed |= ui.selectable_value(&mut track.bus, bus.to_string(), bus).changed();
                }
            });
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = 100.0;
            let volume = egui::Slider::new(&mut track.gain, 0.0..=2.0).show_value(false);
            let response = ui.add(volume).on_hover_text("Volumen (doble clic: 0 dB)");
            if response.double_clicked() {
                track.gain = 1.0;
                changed = true;
            }
            changed |= response.changed();
            ui.weak(if track.gain > 0.001 {
                format!("{:+.1} dB", theme::to_db(track.gain))
            } else {
                "-inf".into()
            });
        });
        if changed {
            self.remix = true;
        }
    }

    fn lane(&mut self, ui: &mut egui::Ui, lane: Rect, view: View, grid: &Grid, index: usize) {
        let painter = ui.painter_at(lane);
        painter.rect_filled(lane, 0.0, if index % 2 == 0 { theme::LANE } else { theme::LANE_ALT });
        paint_grid(&painter, lane, view, grid, self.settings.grid_strength);
        painter.hline(lane.x_range(), lane.bottom() - 0.5, (1.0, Color32::from_black_alpha(160)));

        let background = ui.interact(lane, ui.scope_id().with(("lane", index)), Sense::click());
        if background.clicked() {
            self.selected_clip = None;
            if let Some(pointer) = background.interact_pointer_pos() {
                let time = self.snap_time(ui, view.seconds(pointer.x));
                self.engine.seek(time);
            }
        }

        let muted = self.current.song.tracks[index].mute;
        let color = if muted { Color32::from_gray(110) } else { theme::track_color(index) };
        for clip_index in 0..self.current.song.tracks[index].clips.len() {
            let Some(clip) = self.current.song.tracks[index].clips.get(clip_index).copied() else { continue };
            let Some(asset) = self.current.assets.get(&clip.asset).cloned() else { continue };
            let rect = Rect::from_min_size(
                pos2(view.x(clip.start), lane.top() + 2.0),
                vec2(asset.seconds() as f32 * view.zoom, lane.height() - 5.0),
            );
            let visible = rect.intersect(lane);
            if !visible.is_positive() {
                continue;
            }

            let id = ui.scope_id().with(("clip", index, clip_index));
            let response = ui.interact(visible, id, Sense::click_and_drag()).on_hover_cursor(CursorIcon::Grab);
            if response.clicked() || response.drag_started() {
                self.selected_clip = Some((index, clip_index));
            }
            if response.drag_started_by(egui::PointerButton::Primary) {
                self.drag = Some(Drag { track: index, clip: clip_index, origin: clip.start });
            }
            if response.dragged_by(egui::PointerButton::Primary) {
                let delta = ui.input(|i| Some(i.pointer.interact_pos()?.x - i.pointer.press_origin()?.x));
                if let (Some(delta), Some(drag)) = (delta, &self.drag) {
                    let time = self.snap_time(ui, drag.origin + (delta / view.zoom) as f64).max(0.0);
                    if let Some(clip) = self.current.song.tracks[drag.track].clips.get_mut(drag.clip) {
                        if clip.start != time {
                            clip.start = time;
                            self.remix = true;
                        }
                    }
                }
                ui.set_cursor_icon(CursorIcon::Grabbing);
            }
            response.context_menu(|ui| {
                self.selected_clip = Some((index, clip_index));
                if ui.button("Duplicar").clicked() {
                    self.duplicate_clip();
                    ui.close();
                }
                if ui.button("Borrar").clicked() {
                    self.delete_clip();
                    ui.close();
                }
                if ui.button("Mover al inicio").clicked() {
                    if let Some(clip) = self.current.song.tracks[index].clips.get_mut(clip_index) {
                        clip.start = 0.0;
                        self.remix = true;
                    }
                    ui.close();
                }
            });

            let name = self.current.song.assets.iter().find(|a| a.id == clip.asset).map_or("", |a| &a.file_name);
            let selected = self.selected_clip == Some((index, clip_index));
            paint_clip(&painter, rect, visible, &asset.peaks, name, color, selected, view.zoom);
        }
    }

    /// Soltar un clip sobre otra pista lo cambia de pista.
    fn drop_clip(&mut self, ui: &egui::Ui, lanes: &[Rangef]) {
        let (released, pointer) = ui.input(|i| (i.pointer.primary_released(), i.pointer.interact_pos()));
        if !released {
            return;
        }
        let (Some(drag), Some(pointer)) = (self.drag.take(), pointer) else { return };
        let Some(to) = lanes.iter().position(|l| l.contains(pointer.y)) else { return };
        if to != drag.track && drag.clip < self.current.song.tracks[drag.track].clips.len() {
            let clip: Clip = self.current.song.tracks[drag.track].clips.remove(drag.clip);
            self.current.song.tracks[to].clips.push(clip);
            self.selected_clip = Some((to, self.current.song.tracks[to].clips.len() - 1));
            self.remix = true;
        }
    }

    fn scrollbar(&mut self, ui: &mut egui::Ui, area: Rect, lanes_left: f32, length: f64, visible: f64) {
        let (row, _) = ui.allocate_exact_size(vec2(area.width(), SCROLL_HEIGHT), Sense::hover());
        ui.painter().rect_filled(row, 0.0, theme::HEADER);
        let bar = Rect::from_min_max(pos2(lanes_left, row.top() + 2.0), row.max - vec2(2.0, 2.0));
        ui.painter().rect_filled(bar, 4.0, theme::LCD);
        let total = (length + visible * 0.5).max(self.scroll_seconds + visible);
        let per_second = bar.width() / total as f32;
        let thumb = Rect::from_min_size(
            pos2(bar.left() + self.scroll_seconds as f32 * per_second, bar.top()),
            vec2((visible as f32 * per_second).max(24.0), bar.height()),
        );
        let response = ui.interact(bar, ui.scope_id().with("scrollbar"), Sense::click_and_drag());
        if response.dragged() {
            self.scroll_seconds += (response.drag_delta().x / per_second) as f64;
        } else if response.clicked() {
            if let Some(pointer) = response.interact_pointer_pos() {
                self.scroll_seconds = ((pointer.x - bar.left()) / per_second) as f64 - visible / 2.0;
            }
        }
        self.scroll_seconds = self.scroll_seconds.clamp(0.0, (total - visible).max(0.0));
        ui.painter().rect_filled(thumb.intersect(bar), 4.0, Color32::from_gray(110));
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_clip(
    painter: &Painter,
    rect: Rect,
    visible: Rect,
    peaks: &[f32],
    name: &str,
    color: Color32,
    selected: bool,
    zoom: f32,
) {
    const TITLE: f32 = 15.0;
    painter.rect_filled(rect, 4.0, color.gamma_multiply(0.45));
    let title = Rect::from_min_size(rect.min, vec2(rect.width(), TITLE));
    painter.rect_filled(title, 4.0, color);
    painter.with_clip_rect(title.intersect(visible)).text(
        pos2(visible.left().max(rect.left()) + 5.0, title.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(11.5),
        Color32::BLACK,
    );

    let wave = Rect::from_min_max(pos2(rect.left(), title.bottom()), rect.max);
    let mut x = visible.left();
    while x < visible.right() {
        let from = ((x - rect.left()) / zoom * PEAKS_PER_SECOND as f32) as usize;
        let to = ((x + 1.0 - rect.left()) / zoom * PEAKS_PER_SECOND as f32) as usize;
        let to = to.max(from + 1).min(peaks.len());
        let value = peaks.get(from..to).map_or(0.0, |s| s.iter().copied().fold(0.0, f32::max));
        let half = (value.min(1.0) * wave.height() * 0.48).max(0.5);
        painter.vline(x, wave.center().y - half..=wave.center().y + half, (1.0, color.gamma_multiply(1.25)));
        x += 1.0;
    }
    let outline = if selected { Stroke::new(2.0, Color32::WHITE) } else { Stroke::new(1.0, Color32::from_black_alpha(160)) };
    painter.rect_stroke(rect, 4.0, outline, StrokeKind::Inside);
}
