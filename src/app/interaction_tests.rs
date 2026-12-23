//! Maneja la interfaz sin ventana, con eventos de ratón y teclado simulados.

use std::sync::{Arc, Once};

use eframe::App as _;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};

use aukin_daw::control::{Action, Binding, MidiKind, Request};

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
            events: std::iter::once(Event::ModifiersChanged(modifiers))
                .chain(events)
                .collect(),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut output = self
            .ctx
            .run_ui(input, |ui| app.ui(ui, &mut eframe::Frame::_new_kittest()));
        // Aquí no hay GPU que reciba las texturas.
        output.textures_delta.clear();
    }

    fn idle(&mut self) {
        for _ in 0..30 {
            self.frame(Vec::new(), Modifiers::NONE);
        }
    }

    fn drag(&mut self, from: Pos2, to: Pos2, modifiers: Modifiers) {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        };
        self.frame(vec![Event::PointerMoved(from)], modifiers);
        self.frame(vec![button(from, true)], modifiers);
        self.frame(vec![Event::PointerMoved(from.lerp(to, 0.5))], modifiers);
        self.frame(vec![Event::PointerMoved(to)], modifiers);
        self.frame(vec![button(to, false)], modifiers);
        self.idle();
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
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
        self.app
            .current
            .song
            .tracks
            .iter()
            .map(|t| t.clips.iter().map(|c| c.start).collect())
            .collect()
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

static DATA: Once = Once::new();

/// Un editor con dos pistas; la primera tiene un clip de 4 s al inicio.
fn harness() -> Harness {
    DATA.call_once(|| {
        // Los ajustes reales del usuario no se tocan: todas las pruebas comparten esta carpeta.
        let dir = std::env::temp_dir().join(format!("aukin-ui-test-{}", std::process::id()));
        unsafe { std::env::set_var("AUKIN_DATA_DIR", dir) };
    });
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
    let mut h = Harness {
        ctx,
        app,
        time: 0.0,
    };
    h.idle();
    h
}

const CONTROL: Modifiers = Modifiers {
    alt: false,
    ctrl: true,
    shift: false,
    mac_cmd: false,
    command: true,
};

#[test]
fn editing_with_mouse_and_keyboard() {
    let mut h = harness();

    // 53 px son 1,325 s; el imán a 120 BPM lo deja en 1,5 s. Es un solo paso de historial.
    h.drag(
        h.at(0, 1.0),
        h.at(0, 1.0) + vec2(53.0, 0.0),
        Modifiers::NONE,
    );
    assert_eq!(h.clips(), [vec![1.5], vec![]]);
    assert_eq!(h.app.undo.len(), 1);

    h.press(Key::Z, CONTROL);
    assert_eq!(h.clips(), [vec![0.0], vec![]]);
    h.press(Key::Y, CONTROL);
    assert_eq!(h.clips(), [vec![1.5], vec![]]);

    // Con Alt el imán no actúa.
    let alt = Modifiers {
        alt: true,
        ..Default::default()
    };
    h.drag(h.at(0, 2.0), h.at(0, 2.0) + vec2(10.0, 0.0), alt);
    assert!((h.clips()[0][0] - 1.75).abs() < 1e-3, "{:?}", h.clips());

    // Soltar sobre otra pista cambia el clip de pista.
    let from = h.at(0, 3.0);
    h.drag(from, pos2(from.x, h.at(1, 0.0).y), Modifiers::NONE);
    assert!(
        h.clips()[0].is_empty() && h.clips()[1].len() == 1,
        "{:?}",
        h.clips()
    );

    h.press(Key::D, CONTROL);
    assert_eq!(h.clips()[1].len(), 2);
    h.press(Key::Delete, Modifiers::NONE);
    assert_eq!(h.clips()[1].len(), 1);
    h.press(Key::Z, CONTROL);
    assert_eq!(h.clips()[1].len(), 2);
}

#[test]
fn split_trim_and_markers() {
    let mut h = harness();
    let clip = |h: &Harness, i: usize| h.app.current.song.tracks[0].clips[i];

    // Dividir en 2,0 s con el clip seleccionado.
    h.app.selected_clip = Some((0, 0));
    h.app.engine.seek(2.0);
    h.press(Key::S, Modifiers::NONE);
    assert_eq!(h.app.current.song.tracks[0].clips.len(), 2);
    assert_eq!((clip(&h, 0).start, clip(&h, 0).length), (0.0, Some(2.0)));
    assert_eq!((clip(&h, 1).start, clip(&h, 1).offset), (2.0, 2.0));
    assert_eq!(
        h.app.selected_clip,
        Some((0, 1)),
        "queda seleccionada la segunda mitad"
    );

    // Arrastrar el borde derecho de la primera mitad 20 px (0,5 s) a la izquierda.
    let edge = h.at(0, 2.0) - vec2(3.0, 0.0);
    h.drag(edge, edge - vec2(20.0, 0.0), Modifiers::NONE);
    assert_eq!(clip(&h, 0).length, Some(1.5));
    assert_eq!(clip(&h, 0).start, 0.0);

    // Arrastrar el borde izquierdo de la segunda mitad 40 px (1 s) a la derecha: empieza en 3,0
    // y usa el audio desde 3,0.
    let edge = h.at(0, 2.0) + vec2(3.0, 0.0);
    h.drag(edge, edge + vec2(40.0, 0.0), Modifiers::NONE);
    assert_eq!(
        (clip(&h, 1).start, clip(&h, 1).offset, clip(&h, 1).length),
        (3.0, 3.0, Some(1.0))
    );

    // Marcadores: K agrega en el cursor, y la acción de pedal salta al siguiente.
    h.app.engine.seek(2.5);
    h.press(Key::K, Modifiers::NONE);
    h.app.engine.seek(0.0);
    h.app.run_action(Action::NextMarker, &h.ctx);
    assert_eq!(h.app.engine.position(), 2.5);
    h.app.run_action(Action::NextMarker, &h.ctx);
    assert!(h.app.status.contains("No hay más marcadores"));
    assert_eq!(h.app.engine.position(), 2.5);
    h.app.run_action(Action::PreviousMarker, &h.ctx);
    assert_eq!(h.app.engine.position(), 2.5, "no hay marcador antes de 2,5");

    // Todo lo anterior se puede deshacer paso a paso.
    let steps = h.app.undo.len();
    for _ in 0..steps {
        h.press(Key::Z, CONTROL);
    }
    assert_eq!(h.app.current.song.tracks[0].clips.len(), 1);
    assert!(h.app.current.song.markers.is_empty());
}

#[test]
fn midi_pedal_learning_and_playback_controls() {
    let mut h = harness();
    let note = |number| aukin_daw::control::Trigger {
        kind: MidiKind::Note,
        channel: 0,
        number,
    };

    // Aprender: el siguiente mensaje queda asignado a la acción elegida.
    h.app.learning = Some(Action::Start);
    h.app.midi_tx.send(note(60)).unwrap();
    h.idle();
    assert_eq!(
        h.app.settings.midi_map,
        [Binding {
            trigger: note(60),
            action: Action::Start
        }]
    );
    assert_eq!(h.app.learning, None);

    // Reasignar el mismo mensaje a otra acción reemplaza la anterior.
    h.app.learning = Some(Action::ToggleLoop);
    h.app.midi_tx.send(note(60)).unwrap();
    h.idle();
    assert_eq!(h.app.settings.midi_map.len(), 1);
    assert_eq!(h.app.settings.midi_map[0].action, Action::ToggleLoop);

    // Un mensaje asignado ejecuta la acción; uno desconocido no hace nada.
    h.app.settings.midi_map = vec![Binding {
        trigger: note(61),
        action: Action::Start,
    }];
    h.app.engine.seek(3.0);
    h.app.midi_tx.send(note(99)).unwrap();
    h.idle();
    assert_eq!(h.app.engine.position(), 3.0);
    h.app.midi_tx.send(note(61)).unwrap();
    h.idle();
    assert_eq!(h.app.engine.position(), 0.0);
}

#[test]
fn api_requests_are_validated_and_applied() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let call = |h: &mut Harness, request: Request| h.app.handle_request(request, &ctx);

    assert_eq!(call(&mut h, Request::Seek { seconds: 2.0 })["ok"], true);
    assert_eq!(h.app.engine.position(), 2.0);
    assert_eq!(call(&mut h, Request::Seek { seconds: -1.0 })["ok"], false);

    // Pistas fuera de rango o valores absurdos se rechazan sin cambiar nada.
    assert_eq!(
        call(&mut h, Request::Mute { track: 7, on: true })["ok"],
        false
    );
    assert_eq!(
        call(&mut h, Request::Volume { track: 0, db: 40.0 })["ok"],
        false
    );
    assert!(!h.app.current.song.tracks[0].mute);
    assert_eq!(
        call(&mut h, Request::Mute { track: 0, on: true })["ok"],
        true
    );
    assert!(h.app.current.song.tracks[0].mute);
    assert_eq!(
        call(&mut h, Request::Volume { track: 1, db: -6.0 })["ok"],
        true
    );
    assert!((h.app.current.song.tracks[1].gain - 0.501).abs() < 0.01);

    // Marcadores por nombre o número, nunca los dos.
    h.app.add_marker(3.0);
    h.app.current.song.markers[0].name = "Coro".into();
    assert_eq!(
        call(
            &mut h,
            Request::Marker {
                index: None,
                name: Some("coro".into())
            }
        )["ok"],
        true
    );
    assert_eq!(h.app.engine.position(), 3.0);
    assert_eq!(
        call(
            &mut h,
            Request::Marker {
                index: Some(0),
                name: Some("Coro".into())
            }
        )["ok"],
        false
    );
    assert_eq!(
        call(
            &mut h,
            Request::Marker {
                index: Some(5),
                name: None
            }
        )["ok"],
        false
    );

    // Sin zona de bucle no se puede activar.
    assert_eq!(call(&mut h, Request::Loop { on: Some(true) })["ok"], false);
    h.app.current.song.loop_region = Some((1.0, 2.0));
    assert_eq!(call(&mut h, Request::Loop { on: None })["ok"], true);
    assert!(h.app.loop_on);

    // Cambiar de canción exige que no haya cambios pendientes.
    h.app.settings.setlist = vec!["a.aukin".into(), "b.aukin".into()];
    assert_eq!(call(&mut h, Request::Song { index: 5 })["ok"], false);
    assert_eq!(
        call(&mut h, Request::Song { index: 1 })["ok"],
        false,
        "la canción tiene cambios sin guardar"
    );
    assert_eq!(
        call(
            &mut h,
            Request::Open {
                path: "x.txt".into()
            }
        )["ok"],
        false
    );

    let status = call(&mut h, Request::Status);
    assert_eq!(status["tracks"].as_array().unwrap().len(), 2);
    assert_eq!(status["markers"][0]["name"], "Coro");
    assert_eq!(status["loop"]["enabled"], true);
}

#[test]
fn saving_keeps_the_previous_version_as_a_backup() {
    let mut h = harness();
    let path = std::env::temp_dir().join(format!("aukin-backup-test-{}.aukin", std::process::id()));
    h.app.path = Some(path.clone());
    h.app.save(false);
    assert!(path.is_file());
    let before = std::fs::read_dir(super::config::backup_dir()).map_or(0, |d| d.count());
    h.app.current.song.bpm = 100.0;
    h.app.save(false);
    let after = std::fs::read_dir(super::config::backup_dir()).map_or(0, |d| d.count());
    assert_eq!(
        after,
        before + 1,
        "al sobrescribir se conserva la versión anterior"
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn timeline_zoom_and_interface_size_have_keyboard_controls() {
    let mut h = harness();
    let before = h.app.zoom;
    h.press(Key::Plus, Modifiers::NONE);
    assert!(h.app.zoom > before, "+ acerca");
    h.press(Key::Minus, Modifiers::NONE);
    h.press(Key::Minus, Modifiers::NONE);
    assert!(h.app.zoom < before, "− aleja");

    // «F» deja toda la canción dentro de la zona de pistas.
    h.press(Key::F, Modifiers::NONE);
    let end = h.app.engine.end_seconds() as f32;
    assert!(
        end * h.app.zoom <= h.app.view_width + 1.0,
        "toda la canción cabe"
    );
    assert_eq!(h.app.scroll_seconds, 0.0);

    // El zoom nunca sale de su rango.
    for _ in 0..60 {
        h.app.zoom_by(1.25);
    }
    assert_eq!(h.app.zoom, *App::ZOOM_RANGE.end());

    // Ctrl + y Ctrl − cambian el tamaño de la interfaz en pasos y se guarda; Ctrl 0 vuelve a 100 %.
    h.app.settings.ui_scale = 1.0;
    h.press(Key::Plus, CONTROL);
    assert!((h.app.settings.ui_scale - 1.1).abs() < 0.01);
    assert!((h.ctx.zoom_factor() - 1.1).abs() < 0.01);
    h.press(Key::Minus, CONTROL);
    h.press(Key::Minus, CONTROL);
    assert!((h.app.settings.ui_scale - 0.9).abs() < 0.01);
    h.press(Key::Num0, CONTROL);
    assert_eq!(h.app.settings.ui_scale, 1.0);
    for _ in 0..30 {
        h.press(Key::Minus, CONTROL);
    }
    assert_eq!(h.app.settings.ui_scale, *App::UI_SCALE_RANGE.start());
}

#[test]
fn api_edits_the_open_song_validates_and_can_be_undone() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let call = |h: &mut Harness, request: Request| {
        let reply = h.app.handle_request(request, &ctx);
        h.idle();
        reply
    };
    let original = h.app.current.song.clone();

    // Tempo y marcadores, con nombres propios.
    assert_eq!(
        call(
            &mut h,
            Request::SetTempo {
                bpm: Some(90.0),
                beats_per_bar: Some(3)
            }
        )["ok"],
        true
    );
    assert_eq!(h.app.current.song.bpm, 90.0);
    assert_eq!(
        call(
            &mut h,
            Request::SetTempo {
                bpm: Some(900.0),
                beats_per_bar: None
            }
        )["ok"],
        false
    );
    assert_eq!(
        call(
            &mut h,
            Request::AddMarker {
                time: Some(2.0),
                name: Some("Coro".into())
            }
        )["ok"],
        true
    );
    assert_eq!(
        call(
            &mut h,
            Request::AddMarker {
                time: Some(1.0),
                name: Some("Verso".into())
            }
        )["ok"],
        true
    );
    // El número de marcador sigue el orden por tiempo: 0 = Verso.
    assert_eq!(
        call(
            &mut h,
            Request::RenameMarker {
                index: 0,
                name: "Intro".into()
            }
        )["ok"],
        true
    );
    assert!(
        h.app
            .current
            .song
            .markers
            .iter()
            .any(|m| m.name == "Intro" && m.time == 1.0)
    );
    assert_eq!(
        call(
            &mut h,
            Request::MoveMarker {
                index: 9,
                time: 1.0
            }
        )["ok"],
        false
    );
    assert!(
        h.app.status.starts_with("IA: "),
        "la barra de estado dice qué hizo la IA"
    );

    // Pistas y clips.
    assert_eq!(
        call(
            &mut h,
            Request::SetTrack {
                track: 1,
                name: None,
                bus: Some("click".into()),
                pan: Some(-1.0),
                changes_pitch: None,
            }
        )["ok"],
        true
    );
    assert_eq!(h.app.current.song.tracks[1].bus, "Click");
    assert_eq!(
        call(
            &mut h,
            Request::SetTrack {
                track: 1,
                name: None,
                bus: Some("Altavoz".into()),
                pan: None,
                changes_pitch: None,
            }
        )["ok"],
        false
    );
    assert_eq!(
        call(
            &mut h,
            Request::SetTrack {
                track: 1,
                name: None,
                bus: None,
                pan: Some(3.0),
                changes_pitch: None,
            }
        )["ok"],
        false
    );
    assert_eq!(
        call(
            &mut h,
            Request::SplitClip {
                track: 0,
                clip: 0,
                time: 1.5
            }
        )["ok"],
        true
    );
    assert_eq!(h.app.current.song.tracks[0].clips.len(), 2);
    assert_eq!(
        call(
            &mut h,
            Request::SplitClip {
                track: 0,
                clip: 0,
                time: 3.0
            }
        )["ok"],
        false,
        "fuera del clip"
    );
    assert_eq!(
        call(
            &mut h,
            Request::SetClip {
                track: 0,
                clip: 1,
                start: Some(6.0),
                offset: None,
                length: None,
                to_track: Some(1)
            }
        )["ok"],
        true
    );
    assert_eq!(h.app.current.song.tracks[1].clips[0].start, 6.0);
    assert_eq!(h.app.current.song.tracks[0].clips.len(), 1);
    assert_eq!(
        call(
            &mut h,
            Request::SetClip {
                track: 0,
                clip: 0,
                start: Some(-1.0),
                offset: None,
                length: None,
                to_track: None
            }
        )["ok"],
        false
    );
    assert_eq!(
        call(&mut h, Request::DeleteClip { track: 4, clip: 0 })["ok"],
        false
    );

    // La pantalla refleja lo que pidió la IA: el clip queda seleccionado y se ve en el estado.
    assert_eq!(h.app.selected_clip, Some((1, 0)));
    let status = call(&mut h, Request::Status);
    assert_eq!(status["tracks"][1]["clips"][0]["start"], 6.0);
    assert_eq!(status["view"]["selected"]["track"], 1);
    assert_eq!(status["editable"], true);

    // Bucle y vista.
    assert_eq!(
        call(
            &mut h,
            Request::SetLoop {
                start: 3.0,
                end: 2.0
            }
        )["ok"],
        false
    );
    assert_eq!(
        call(
            &mut h,
            Request::SetLoop {
                start: 1.0,
                end: 3.0
            }
        )["ok"],
        true
    );
    assert_eq!(
        call(
            &mut h,
            Request::View {
                zoom: Some(80.0),
                scroll: Some(1.0),
                fit: None
            }
        )["ok"],
        true
    );
    assert_eq!((h.app.zoom, h.app.scroll_seconds), (80.0, 1.0));
    assert_eq!(
        call(
            &mut h,
            Request::View {
                zoom: Some(9999.0),
                scroll: None,
                fit: None
            }
        )["ok"],
        false
    );
    assert_eq!(
        call(
            &mut h,
            Request::AddAudio {
                path: "no-existe.wav".into()
            }
        )["ok"],
        false
    );
    assert_eq!(
        call(
            &mut h,
            Request::AddAudio {
                path: "Cargo.toml".into()
            }
        )["ok"],
        false,
        "solo audio"
    );

    // Cada cambio de la IA se deshace por separado, hasta volver al original.
    let steps = h.app.undo.len();
    assert_eq!(
        steps, 8,
        "un paso por cada cambio aceptado (los rechazados y la vista no cuentan)"
    );
    for _ in 0..steps {
        assert_eq!(call(&mut h, Request::Undo)["ok"], true);
    }
    assert_eq!(h.app.current.song, original);
    assert_eq!(
        call(&mut h, Request::Undo)["ok"],
        false,
        "no queda nada que deshacer"
    );
    assert_eq!(call(&mut h, Request::Redo)["ok"], true);
    assert_eq!(h.app.current.song.bpm, 90.0);

    // En vivo no se edita, pero el transporte sigue funcionando.
    h.app.live = true;
    assert_eq!(
        call(
            &mut h,
            Request::SetTempo {
                bpm: Some(100.0),
                beats_per_bar: None
            }
        )["ok"],
        false
    );
    assert_eq!(h.app.current.song.bpm, 90.0);
    assert_eq!(call(&mut h, Request::Seek { seconds: 1.0 })["ok"], true);
    assert_eq!(call(&mut h, Request::Status)["editable"], false);
}

#[test]
fn a_new_key_is_computed_in_the_background_and_holds_play_until_ready() {
    let mut h = harness();
    let changed = h
        .app
        .apply_edit(Request::SetTranspose { semitones: 2 }, &h.ctx.clone());
    assert_eq!(changed["ok"], true);
    assert!(h.app.pitch_pending());
    h.app.toggle_play();
    assert!(!h.app.engine.playing(), "no suena en el tono anterior");

    for _ in 0..500 {
        h.idle();
        if !h.app.pitch_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!h.app.pitch_pending());
    let shifted = |h: &Harness| h.app.current.assets.values().any(|a| a.processed.is_some());
    assert!(shifted(&h));

    h.app
        .apply_edit(Request::SetTranspose { semitones: 0 }, &h.ctx.clone());
    h.idle();
    assert!(!shifted(&h), "el tono original no guarda copias");
}

#[test]
fn track_effects_and_autotune_are_set_shown_and_undone() {
    let mut h = harness();
    let call = |h: &mut Harness, json: serde_json::Value| {
        let request: Request = serde_json::from_value(json).unwrap();
        let ctx = h.ctx.clone();
        let reply = h.app.handle_request(request, &ctx);
        h.idle();
        reply
    };
    let chorus = serde_json::json!({"cmd": "set_effects", "track": 0, "chorus": {"on": true}});
    assert_eq!(call(&mut h, chorus)["ok"], true);
    let mix = serde_json::json!({"cmd": "set_effects", "track": 0, "chorus": {"mix": 0.7}});
    assert_eq!(call(&mut h, mix)["ok"], true);
    let fx = h.app.current.song.tracks[0].effects;
    assert!(
        fx.chorus.on && fx.chorus.mix == 0.7,
        "solo cambia lo que se manda"
    );
    let wrong = serde_json::json!({"cmd": "set_effects", "track": 0, "reverb": {"tamano": 1}});
    assert_eq!(call(&mut h, wrong)["ok"], false);

    let tune = serde_json::json!({"cmd": "set_autotune", "track": 0, "on": true, "scale": "minor", "key": 9});
    assert_eq!(call(&mut h, tune)["ok"], true);
    for _ in 0..500 {
        h.idle();
        if !h.app.pitch_pending() && !h.app.processing {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(h.app.current.assets.values().any(|a| a.processed.is_some()));

    // Las ventanas se dibujan sin cambiar nada por su cuenta.
    let before = h.app.current.song.clone();
    h.app.fx_window = Some(0);
    h.app.tune_window = Some(0);
    h.idle();
    assert_eq!(h.app.current.song, before);

    h.press(Key::Z, CONTROL);
    assert!(!h.app.current.song.tracks[0].autotune.on);
    assert!(h.app.current.assets.values().all(|a| a.processed.is_none()));
    h.app.set_live(&h.ctx.clone(), true);
    h.idle();
    assert!(h.app.fx_window.is_none() && h.app.tune_window.is_none());
}

#[cfg(windows)]
#[test]
fn an_external_tool_replaces_the_clip_audio_and_can_be_undone() {
    let mut h = harness();
    let folder = super::config::data_dir().join("tools").join("copiar");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("tool.json"),
        r#"{"name":"Copiar","command":["cmd","/C","copy","{input}","{output}"]}"#,
    )
    .unwrap();
    h.app.reload_tools();
    assert_eq!(h.app.tools.len(), 1);

    let old = h.app.current.song.tracks[0].clips[0].asset;
    h.app.selected_clip = Some((0, 0));
    let audio = h.app.current.assets[&old].clone();
    let frames = audio.frames.len();
    let wav = aukin_daw::tools::run(
        &h.app.tools[0],
        &audio.frames,
        h.app.engine.rate,
        &Default::default(),
    )
    .unwrap();
    let result = Asset::load(Arc::new(wav), "a (Copiar).wav", h.app.engine.rate).unwrap();
    h.app.apply_tool(0, old, "a (Copiar).wav".into(), result);
    h.idle();
    let new = h.app.current.song.tracks[0].clips[0].asset;
    assert_ne!(new, old);
    assert_eq!(h.app.current.assets[&new].frames.len(), frames);
    h.press(Key::Z, CONTROL);
    assert_eq!(h.app.current.song.tracks[0].clips[0].asset, old);
}
