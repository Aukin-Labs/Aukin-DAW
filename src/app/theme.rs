//! Colores, estilo y controles dibujados a mano (no dependen de la fuente).

use eframe::egui::{
    self, Color32, CornerRadius, Painter, Rect, Response, Sense, Stroke, Ui, pos2, vec2,
};

pub const BACKGROUND: Color32 = Color32::from_rgb(30, 31, 34);
pub const PANEL: Color32 = Color32::from_rgb(44, 46, 50);
pub const HEADER: Color32 = Color32::from_rgb(54, 56, 61);
pub const LANE: Color32 = Color32::from_rgb(36, 37, 41);
pub const LANE_ALT: Color32 = Color32::from_rgb(32, 33, 37);
pub const LCD: Color32 = Color32::from_rgb(18, 20, 22);
pub const LCD_TEXT: Color32 = Color32::from_rgb(130, 225, 200);
pub const ACCENT: Color32 = Color32::from_rgb(255, 170, 50);
pub const PLAY: Color32 = Color32::from_rgb(90, 200, 110);
pub const MUTE: Color32 = Color32::from_rgb(235, 190, 60);
pub const SOLO: Color32 = Color32::from_rgb(70, 160, 240);

pub const TRACK_COLORS: [Color32; 8] = [
    Color32::from_rgb(232, 120, 90),
    Color32::from_rgb(90, 170, 220),
    Color32::from_rgb(130, 195, 100),
    Color32::from_rgb(190, 130, 215),
    Color32::from_rgb(235, 185, 75),
    Color32::from_rgb(80, 195, 180),
    Color32::from_rgb(230, 115, 155),
    Color32::from_rgb(150, 155, 235),
];

pub fn track_color(index: usize) -> Color32 {
    TRACK_COLORS[index % TRACK_COLORS.len()]
}

pub fn apply(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = LCD;
    visuals.selection.bg_fill = Color32::from_rgb(165, 105, 30);
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = CornerRadius::same(3);
    }
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(68, 71, 77);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(68, 71, 77);
    ctx.set_visuals(visuals);
    // El tamaño de la interfaz se cambia desde Preferencias.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
}

#[derive(Clone, Copy)]
pub enum Icon {
    Play,
    Pause,
    Stop,
    Previous,
    Next,
}

fn triangle(painter: &Painter, center: egui::Pos2, size: f32, direction: f32, color: Color32) {
    painter.add(egui::Shape::convex_polygon(
        vec![
            center + vec2(size * direction, 0.0),
            center + vec2(-size * 0.7 * direction, size * 0.9),
            center + vec2(-size * 0.7 * direction, -size * 0.9),
        ],
        color,
        Stroke::NONE,
    ));
}

fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let s = rect.height().min(rect.width()) * 0.24;
    let bar = |x: f32, w: f32| {
        painter.rect_filled(
            Rect::from_center_size(c + vec2(x, 0.0), vec2(w, s * 1.8)),
            1.0,
            color,
        );
    };
    match icon {
        Icon::Play => triangle(painter, c, s, 1.0, color),
        Icon::Pause => {
            bar(-s * 0.5, s * 0.6);
            bar(s * 0.5, s * 0.6);
        }
        Icon::Stop => bar(0.0, s * 1.6),
        Icon::Previous => {
            bar(-s * 0.9, s * 0.35);
            triangle(painter, c + vec2(s * 0.3, 0.0), s, -1.0, color);
        }
        Icon::Next => {
            bar(s * 0.9, s * 0.35);
            triangle(painter, c - vec2(s * 0.3, 0.0), s, 1.0, color);
        }
    }
}

pub fn icon_button(
    ui: &mut Ui,
    icon: Icon,
    size: egui::Vec2,
    color: Color32,
    enabled: bool,
    hint: &str,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let visuals = ui.style().interact(&response);
    ui.painter().rect_filled(rect, 4.0, visuals.weak_bg_fill);
    paint_icon(
        ui.painter(),
        rect,
        icon,
        if enabled {
            color
        } else {
            Color32::from_gray(100)
        },
    );
    response.on_hover_text(hint)
}

/// Botón cuadrado tipo M / S de una consola.
pub fn letter_toggle(ui: &mut Ui, on: &mut bool, letter: &str, color: Color32, hint: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 20.0), Sense::click());
    let fill = if *on {
        color
    } else {
        ui.style().interact(&response).weak_bg_fill
    };
    ui.painter().rect_filled(rect, 3.0, fill);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        letter,
        egui::FontId::proportional(13.0),
        if *on {
            Color32::BLACK
        } else {
            Color32::from_gray(210)
        },
    );
    let clicked = response.on_hover_text(hint).clicked();
    if clicked {
        *on = !*on;
    }
    clicked
}

pub fn to_db(gain: f32) -> f32 {
    20.0 * gain.max(1e-6).log10()
}

/// 0.0 = -54 dB, 1.0 = 0 dB.
fn meter_fraction(level: f32) -> f32 {
    ((to_db(level) + 54.0) / 54.0).clamp(0.0, 1.0)
}

pub fn meter(painter: &Painter, rect: Rect, level: f32) {
    painter.rect_filled(rect, 1.0, LCD);
    let fraction = meter_fraction(level);
    if fraction <= 0.0 {
        return;
    }
    let color = if level >= 0.99 {
        Color32::from_rgb(240, 80, 70)
    } else if level > 0.5 {
        MUTE
    } else {
        PLAY
    };
    let top = rect.bottom() - rect.height() * fraction;
    painter.rect_filled(
        Rect::from_min_max(pos2(rect.left(), top), rect.max),
        1.0,
        color,
    );
}
