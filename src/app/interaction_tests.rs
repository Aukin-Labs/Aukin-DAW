//! Maneja la interfaz sin ventana, con eventos de ratón y teclado simulados.

use std::sync::Arc;

use eframe::App as _;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};

use super::config::Snap;
use super::*;

struct Harness {
    ctx: egui::Context,
    app: App,
    time: f64,
}

impl Harness {
    fn frame(&mut self, events: Vec<Event>, modifiers: Modifiers) {
        self.time += 1.0 / 60.0;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 760.0))),
            time: Some(self.time),
            events: std::iter::once(Event::ModifiersChanged(modifiers)).chain(events).collect(),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(input, |ui| app.ui(ui, &mut eframe::Frame::_new_kittest()));
        // Aquí no hay GPU que reciba las texturas.
        output.textures_delta.clear();
    }

    fn idle(&mut self) {
        for _ in 0..30 {
            self.frame(Vec::new(), Modifiers::NONE);
        }
    }

    fn drag(&mut self, from: Pos2, to: Pos2, modifiers: Modifiers) {
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        self.frame(vec![Event::PointerMoved(from)], modifiers);
        self.frame(vec![button(from, true)], modifiers);
        self.frame(vec![Event::PointerMoved(from.lerp(to, 0.5))], modifiers);
        self.frame(vec![Event::PointerMoved(to)], modifiers);
        self.frame(vec![button(to, false)], modifiers);
        self.idle();
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) {
        let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        self.frame(vec![event(true)], modifiers);
        self.frame(vec![event(false)], modifiers);
        self.idle();
    }

    /// Punto sobre la pista `lane`, a `seconds` del inicio.
    fn at(&self, lane: usize, seconds: f32) -> Pos2 {
        let (left, lanes) = &self.app.layout;
        pos2(left + seconds * self.app.zoom, lanes[lane].center())
    }

    /// Inicio de cada clip, por pista.
    fn clips(&self) -> Vec<Vec<f64>> {
        self.app.current.song.tracks.iter().map(|t| t.clips.iter().map(|c| c.start).collect()).collect()
    }
}

/// WAV mono de 16 bits en silencio, de 4 segundos.
fn silence() -> Vec<u8> {
    let (rate, data) = (48_000u32, 384_000u32);
    let mut out = b"RIFF".to_vec();
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    for value in [16u32, 0x0001_0001, rate, rate * 2, 0x0010_0002] {
        out.extend(value.to_le_bytes());
    }
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    out.resize(out.len() + data as usize, 0);
    out
}

#[test]
fn editing_with_mouse_and_keyboard() {
    let dir = std::env::temp_dir().join(format!("aukin-ui-test-{}", std::process::id()));
    // Los ajustes reales del usuario no se tocan. Es la única prueba de este binario.
    unsafe { std::env::set_var("AUKIN_DATA_DIR", &dir) };

    let ctx = egui::Context::default();
    let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    let asset = Asset::load(Arc::new(silence()), "a.wav", app.engine.rate).unwrap();
    app.wanted = None;
    app.set_song(Loaded::empty(), None);
    app.add_track("Base.wav".into(), asset.clone());
    app.add_track("Click.wav".into(), asset);
    app.current.song.tracks[1].clips.clear();
    app.committed = app.current.song.clone();
    app.zoom = 40.0;
    app.settings.snap = Snap::Beat;
    let mut h = Harness { ctx, app, time: 0.0 };
    h.idle();

    // 53 px son 1,325 s; el imán a 120 BPM lo deja en 1,5 s. Es un solo paso de historial.
    h.drag(h.at(0, 1.0), h.at(0, 1.0) + vec2(53.0, 0.0), Modifiers::NONE);
    assert_eq!(h.clips(), [vec![1.5], vec![]]);
    assert_eq!(h.app.undo.len(), 1);

    let control = Modifiers { ctrl: true, command: true, ..Default::default() };
    h.press(Key::Z, control);
    assert_eq!(h.clips(), [vec![0.0], vec![]]);
    h.press(Key::Y, control);
    assert_eq!(h.clips(), [vec![1.5], vec![]]);

    // Con Alt el imán no actúa.
    let alt = Modifiers { alt: true, ..Default::default() };
    h.drag(h.at(0, 2.0), h.at(0, 2.0) + vec2(10.0, 0.0), alt);
    assert!((h.clips()[0][0] - 1.75).abs() < 1e-3, "{:?}", h.clips());

    // Soltar sobre otra pista cambia el clip de pista.
    let from = h.at(0, 3.0);
    h.drag(from, pos2(from.x, h.at(1, 0.0).y), Modifiers::NONE);
    assert!(h.clips()[0].is_empty() && h.clips()[1].len() == 1, "{:?}", h.clips());

    h.press(Key::D, control);
    assert_eq!(h.clips()[1].len(), 2);
    h.press(Key::Delete, Modifiers::NONE);
    assert_eq!(h.clips()[1].len(), 1);
    h.press(Key::Z, control);
    assert_eq!(h.clips()[1].len(), 2);

    let _ = std::fs::remove_dir_all(dir);
}
