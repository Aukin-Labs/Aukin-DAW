//! Acciones que no vienen del ratón: pedales MIDI y la API local.

use aukin_daw::control::{self, Action, Api, Binding, MidiLink, Request};
use aukin_daw::model::Marker;
use aukin_daw::storage;
use eframe::egui;
use serde_json::{Value, json};

use super::App;

fn done() -> Value {
    json!({"ok": true})
}

fn fail(message: impl Into<String>) -> Value {
    json!({"ok": false, "error": message.into()})
}

impl App {
    pub(super) fn connect_midi(&mut self, ctx: &egui::Context) {
        self.midi = None;
        let Some(name) = self.settings.midi_input.clone() else {
            return;
        };
        let ctx = ctx.clone();
        match MidiLink::open(&name, self.midi_tx.clone(), move || ctx.request_repaint()) {
            Ok(link) => self.midi = Some(link),
            Err(e) => self.status = format!("MIDI: {e:#}"),
        }
    }

    pub(super) fn start_api(&mut self, ctx: &egui::Context) {
        self.api = None;
        if !self.settings.api_enabled && self.cli_api.is_none() {
            return;
        }
        let port = self.cli_api.unwrap_or(self.settings.api_port);
        let ctx = ctx.clone();
        match Api::start(port, move || ctx.request_repaint()) {
            Ok(api) => self.api = Some(api),
            Err(e) => self.status = format!("API: {e:#}"),
        }
    }

    pub(super) fn poll_midi(&mut self, ctx: &egui::Context) {
        while let Ok(trigger) = self.midi_rx.try_recv() {
            self.last_midi = Some((trigger, std::time::Instant::now()));
            if let Some(action) = self.learning.take() {
                // Un mensaje sirve para una sola acción, y una acción tiene un solo mensaje.
                self.settings
                    .midi_map
                    .retain(|b| b.action != action && b.trigger != trigger);
                self.settings.midi_map.push(Binding { trigger, action });
                self.save_settings();
            } else if let Some(binding) = self
                .settings
                .midi_map
                .iter()
                .find(|b| b.trigger == trigger)
                .copied()
            {
                self.run_action(binding.action, ctx);
            }
        }
    }

    pub(super) fn run_action(&mut self, action: Action, ctx: &egui::Context) {
        let result = match action {
            Action::TogglePlay => {
                self.toggle_play();
                Ok(())
            }
            Action::Stop => {
                self.engine.stop();
                Ok(())
            }
            Action::Start => {
                self.go_to(0.0);
                Ok(())
            }
            Action::NextSong => self.step_song(1, ctx),
            Action::PreviousSong => self.step_song(-1, ctx),
            Action::NextMarker => self.jump_marker(true),
            Action::PreviousMarker => self.jump_marker(false),
            Action::ToggleLoop => {
                self.toggle_loop();
                Ok(())
            }
        };
        if let Err(message) = result {
            self.status = message;
        }
    }

    pub(super) fn go_to(&mut self, seconds: f64) {
        self.engine.seek(seconds);
        if seconds < self.scroll_seconds {
            self.scroll_seconds = seconds;
        }
    }

    /// Cambia de canción solo si está detenida y sin cambios pendientes, para que un
    /// pedal pulsado de más no corte la música ni abra un diálogo en pleno show.
    pub(super) fn step_song(&mut self, delta: isize, ctx: &egui::Context) -> Result<(), String> {
        let target = self
            .selected_song
            .map_or(if delta > 0 { 0 } else { -1 }, |i| i as isize + delta);
        if target < 0 || target as usize >= self.settings.setlist.len() {
            return Err("No hay más canciones en esa dirección".into());
        }
        self.change_song(target as usize, ctx)
    }

    pub(super) fn change_song(&mut self, index: usize, ctx: &egui::Context) -> Result<(), String> {
        if self.engine.playing() {
            return Err("Detén la canción antes de cambiar".into());
        }
        if self.dirty() {
            return Err("Hay cambios sin guardar en la canción actual".into());
        }
        self.select_song(index, ctx);
        Ok(())
    }

    /// Marcadores ordenados por tiempo, con su posición original.
    pub(super) fn sorted_markers(&self) -> Vec<(usize, Marker)> {
        let mut markers: Vec<_> = self
            .current
            .song
            .markers
            .iter()
            .cloned()
            .enumerate()
            .collect();
        markers.sort_by(|a, b| a.1.time.total_cmp(&b.1.time));
        markers
    }

    pub(super) fn jump_marker(&mut self, forward: bool) -> Result<(), String> {
        let position = self.engine.position();
        let markers = self.sorted_markers();
        let target = if forward {
            markers.iter().find(|(_, m)| m.time > position + 0.05)
        } else {
            markers.iter().rev().find(|(_, m)| m.time < position - 0.3)
        };
        match target {
            Some((_, marker)) => {
                self.go_to(marker.time);
                Ok(())
            }
            None => Err("No hay más marcadores en esa dirección".into()),
        }
    }

    pub(super) fn toggle_loop(&mut self) {
        if self.current.song.loop_region.is_none() {
            self.status = "Define el bucle arrastrando con el botón derecho sobre la regla".into();
        } else {
            self.loop_on = !self.loop_on;
        }
    }

    pub(super) fn serve_api(&mut self, ctx: &egui::Context) {
        let calls: Vec<_> = match &self.api {
            Some((_, receiver)) => receiver.try_iter().collect(),
            None => return,
        };
        for call in calls {
            let response = self.handle_request(call.request, ctx);
            let _ = call.reply.send(response);
        }
    }

    pub(super) fn handle_request(&mut self, request: Request, ctx: &egui::Context) -> Value {
        let track_error = |count: usize, track: usize| {
            (track >= count)
                .then(|| fail(format!("La pista {track} no existe (hay {count}, desde 0)")))
        };
        let tracks = self.current.song.tracks.len();
        match request {
            Request::List => json!({"ok": true, "commands": control::describe()}),
            Request::Status => self.status_json(),
            Request::Play if self.wanted.is_some() => fail("Todavía se está cargando la canción"),
            Request::Play if self.pitch_pending() => fail("Todavía se está procesando el audio"),
            Request::Play => {
                self.engine.play();
                done()
            }
            Request::Pause => {
                self.engine.pause();
                done()
            }
            Request::Toggle => {
                self.toggle_play();
                done()
            }
            Request::Stop => {
                self.engine.stop();
                done()
            }
            Request::Seek { seconds } if !seconds.is_finite() || seconds < 0.0 => {
                fail("seconds debe ser 0 o más")
            }
            Request::Seek { seconds } => {
                self.go_to(seconds);
                done()
            }
            Request::Marker { index, name } => {
                let markers = self.sorted_markers();
                let found = match (index, name) {
                    (Some(i), None) => markers.get(i).map(|(_, m)| m.time).ok_or_else(|| {
                        format!("El marcador {i} no existe (hay {}, desde 0)", markers.len())
                    }),
                    (None, Some(name)) => markers
                        .iter()
                        .find(|(_, m)| m.name.eq_ignore_ascii_case(&name))
                        .map(|(_, m)| m.time)
                        .ok_or_else(|| format!("No hay un marcador llamado «{name}»")),
                    _ => Err("Da index o name, pero no los dos ni ninguno".into()),
                };
                match found {
                    Ok(time) => {
                        self.go_to(time);
                        done()
                    }
                    Err(message) => fail(message),
                }
            }
            Request::NextSong => self.step_song(1, ctx).map_or_else(fail, |_| done()),
            Request::PreviousSong => self.step_song(-1, ctx).map_or_else(fail, |_| done()),
            Request::Song { index } if index >= self.settings.setlist.len() => fail(format!(
                "La playlist tiene {} canciones (desde 0)",
                self.settings.setlist.len()
            )),
            Request::Song { index } => self.change_song(index, ctx).map_or_else(fail, |_| done()),
            Request::Loop { on } => {
                if self.current.song.loop_region.is_none() {
                    return fail("Esta canción no tiene zona de bucle");
                }
                self.loop_on = on.unwrap_or(!self.loop_on);
                done()
            }
            Request::Mute { track, on } => match track_error(tracks, track) {
                Some(error) => error,
                None => {
                    self.current.song.tracks[track].mute = on;
                    self.remix = true;
                    done()
                }
            },
            Request::Solo { track, on } => match track_error(tracks, track) {
                Some(error) => error,
                None => {
                    self.current.song.tracks[track].solo = on;
                    self.remix = true;
                    done()
                }
            },
            Request::Volume { track, db } => match track_error(tracks, track) {
                Some(error) => error,
                None if !(-60.0..=6.0).contains(&db) => fail("db debe estar entre -60 y 6"),
                None => {
                    self.current.song.tracks[track].gain = if db <= -60.0 {
                        0.0
                    } else {
                        10f32.powf(db / 20.0)
                    };
                    self.remix = true;
                    done()
                }
            },
            Request::Open { path } => {
                let path = std::path::PathBuf::from(path);
                if path
                    .extension()
                    .is_none_or(|e| !e.eq_ignore_ascii_case("aukin"))
                    || !path.is_file()
                {
                    return fail("path debe ser un archivo .aukin existente");
                }
                if self.engine.playing() {
                    return fail("Detén la canción antes de abrir otra");
                }
                if self.dirty() {
                    return fail("Hay cambios sin guardar en la canción actual");
                }
                self.selected_song = self.settings.setlist.iter().position(|s| *s == path);
                self.open_song(path, ctx);
                done()
            }
            edit => self.apply_edit(edit, ctx),
        }
    }

    fn status_json(&self) -> Value {
        let song = &self.current.song;
        let region = song
            .loop_region
            .map(|(start, end)| json!({"start": start, "end": end}));
        json!({
            "ok": true,
            "playing": self.engine.playing(),
            "loading": self.wanted.is_some(),
            "position": self.engine.position(),
            "length": self.engine.end_seconds(),
            "song": {"name": song.name, "index": self.selected_song, "bpm": song.bpm, "beats_per_bar": song.beats_per_bar, "first_beat": song.first_beat, "click": song.click, "count_in": song.count_in, "beats": song.beats.len(), "transpose": song.transpose, "info": song.info},
            "changing_pitch": self.pitch_pending(),
            "loop": {"enabled": self.loop_on, "region": region},
            "markers": self.sorted_markers().iter().enumerate()
                .map(|(i, (_, m))| json!({"index": i, "name": m.name, "time": m.time})).collect::<Vec<_>>(),
            "editable": !self.live,
            "view": {"zoom": self.zoom, "scroll": self.scroll_seconds, "selected": self.selected_clip.map(|(t, c)| json!({"track": t, "clip": c}))},
            "tracks": song.tracks.iter().enumerate().map(|(i, t)| json!({
                "index": i, "name": t.name, "effects": t.effects, "autotune": t.autotune, "bus": t.bus, "mute": t.mute, "solo": t.solo, "pan": t.pan, "changes_pitch": t.changes_pitch(),
                "db": if t.gain > 0.0 { Some(20.0 * t.gain.log10()) } else { None },
                "clips": t.clips.iter().enumerate().map(|(c, clip)| {
                    let file = song.assets.iter().find(|a| a.id == clip.asset).map(|a| a.file_name.as_str());
                    let seconds = self.current.assets.get(&clip.asset).map(|a| clip.duration(a.seconds()));
                    json!({"index": c, "file": file, "start": clip.start, "offset": clip.offset, "duration": seconds})
                }).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "setlist": self.settings.setlist.iter().map(|p| storage::song_title(p)).collect::<Vec<_>>(),
        })
    }
}
