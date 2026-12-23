//! Edición de la canción abierta a través de la API: lo que pide una IA se ve al instante en pantalla.
//!
//! Reglas: nunca se edita en modo En vivo ni mientras el usuario arrastra algo, todo cambio
//! entra al historial (Ctrl+Z lo deshace) y la barra de estado dice qué hizo la IA.

use std::path::PathBuf;

use aukin_daw::control::Request;
use aukin_daw::model::{BUSES, Clip, Marker};
use aukin_daw::pitch;
use eframe::egui;
use serde_json::{Value, json};

use super::App;

/// Un clip no puede ser más corto que esto.
const MIN_CLIP: f64 = 0.05;

fn done(summary: impl Into<String>) -> Result<String, String> {
    Ok(summary.into())
}

impl App {
    /// Rechaza las ediciones cuando no corresponden.
    fn edit_guard(&self) -> Result<(), String> {
        if self.live {
            return Err("Modo En vivo: no se edita la canción (cambia a EDITAR)".into());
        }
        if self.drag.is_some() || self.marker_drag.is_some() {
            return Err("El usuario está arrastrando algo; reintenta en un momento".into());
        }
        Ok(())
    }

    fn check_track(&self, track: usize) -> Result<(), String> {
        let count = self.current.song.tracks.len();
        if track >= count {
            return Err(format!("La pista {track} no existe (hay {count}, desde 0)"));
        }
        Ok(())
    }

    fn check_clip(&self, track: usize, clip: usize) -> Result<(), String> {
        self.check_track(track)?;
        let count = self.current.song.tracks[track].clips.len();
        if clip >= count {
            return Err(format!(
                "La pista {track} tiene {count} clips; el {clip} no existe (desde 0)"
            ));
        }
        Ok(())
    }

    /// Posición real de un marcador dado su número en el orden por tiempo.
    fn marker_slot(&self, index: usize) -> Result<usize, String> {
        let markers = self.sorted_markers();
        markers.get(index).map(|(slot, _)| *slot).ok_or_else(|| {
            format!(
                "El marcador {index} no existe (hay {}, desde 0)",
                markers.len()
            )
        })
    }

    /// Duración del audio de un clip.
    fn asset_seconds(&self, clip: &Clip) -> Result<f64, String> {
        self.current
            .assets
            .get(&clip.asset)
            .map(|a| a.seconds())
            .ok_or_else(|| "El audio del clip no está cargado".to_string())
    }

    /// Cierra el paso de historial pendiente, para que cada cambio de la IA se deshaga por separado
    /// y no se mezcle con lo último que hizo el usuario.
    fn commit_pending(&mut self) {
        if self.current.song != self.committed {
            self.undo.push(std::mem::replace(
                &mut self.committed,
                self.current.song.clone(),
            ));
            self.redo.clear();
        }
    }

    pub(super) fn apply_edit(&mut self, request: Request, ctx: &egui::Context) -> Value {
        let result = self.edit_guard().and_then(|_| {
            self.commit_pending();
            self.edit(request, ctx)
        });
        match result {
            Ok(summary) => {
                self.status = format!("IA: {summary}");
                self.remix = true;
                json!({"ok": true, "did": summary})
            }
            Err(error) => json!({"ok": false, "error": error}),
        }
    }

    fn edit(&mut self, request: Request, ctx: &egui::Context) -> Result<String, String> {
        match request {
            Request::SetTempo { bpm, beats_per_bar } => {
                if bpm.is_none() && beats_per_bar.is_none() {
                    return Err("Da bpm, beats_per_bar o los dos".into());
                }
                if let Some(bpm) = bpm
                    && !(20.0..=400.0).contains(&bpm)
                {
                    return Err("bpm debe estar entre 20 y 400".into());
                }
                if let Some(beats) = beats_per_bar
                    && !(1..=16).contains(&beats)
                {
                    return Err("beats_per_bar debe estar entre 1 y 16".into());
                }
                let song = &mut self.current.song;
                song.bpm = bpm.unwrap_or(song.bpm);
                song.beats_per_bar = beats_per_bar.unwrap_or(song.beats_per_bar);
                done(format!(
                    "tempo {} bpm, {} tiempos por compás",
                    song.bpm, song.beats_per_bar
                ))
            }
            Request::SetFirstBeat { time } => {
                let time = time.unwrap_or_else(|| self.engine.position());
                if !time.is_finite() || time < 0.0 {
                    return Err("time debe ser 0 o más".into());
                }
                self.current.song.first_beat = time;
                done(format!("compás 1 en {time:.3} s"))
            }
            Request::SetBeats { beats } => {
                let valid = beats.len() != 1
                    && beats.len() <= 20_000
                    && beats.iter().all(|b| b.is_finite() && *b >= 0.0)
                    && beats.windows(2).all(|w| w[1] - w[0] >= 0.05);
                if !valid {
                    return Err(
                        "beats: de 2 a 20000 segundos crecientes, separados 0.05 s o más, o vacía"
                            .into(),
                    );
                }
                let count = beats.len();
                self.set_beats(beats);
                done(format!("mapa de {count} pulsos"))
            }
            Request::DetectBeats { track } => self.detect_beats(track, ctx),
            Request::DetectKey => self.detect_key(ctx),
            Request::SetInfo {
                artist,
                album,
                author,
                year,
                song_key,
                tuning_hz,
                instrument_tuning,
                capo,
                lyrics,
                notes,
            } => {
                if tuning_hz.is_some_and(|hz| hz != 0.0 && !(400.0..=480.0).contains(&hz)) {
                    return Err("tuning_hz va de 400 a 480 (0 lo borra)".into());
                }
                if capo.is_some_and(|c| c > 12) {
                    return Err("capo va de 0 a 12".into());
                }
                let info = &mut self.current.song.info;
                let texts = [
                    (&mut info.artist, artist),
                    (&mut info.album, album),
                    (&mut info.author, author),
                    (&mut info.key, song_key),
                    (&mut info.instrument_tuning, instrument_tuning),
                    (&mut info.lyrics, lyrics),
                    (&mut info.notes, notes),
                ];
                for (field, value) in texts {
                    if let Some(value) = value {
                        *field = value;
                    }
                }
                info.year = year.unwrap_or(info.year);
                info.capo = capo.unwrap_or(info.capo);
                info.tuning_hz = tuning_hz.unwrap_or(info.tuning_hz);
                done("datos de la canción actualizados")
            }
            Request::SetTranspose { semitones } => {
                if !(-pitch::RANGE..=pitch::RANGE).contains(&semitones) {
                    return Err(format!(
                        "semitones debe estar entre -{0} y {0}",
                        pitch::RANGE
                    ));
                }
                self.current.song.transpose = semitones;
                done(format!("tono {semitones:+} semitonos"))
            }
            Request::SetClick { on, count_in } => {
                if on.is_none() && count_in.is_none() {
                    return Err("Da on, count_in o los dos".into());
                }
                if count_in.is_some_and(|bars| bars > 4) {
                    return Err("count_in debe estar entre 0 y 4".into());
                }
                let song = &mut self.current.song;
                song.click = on.unwrap_or(song.click);
                song.count_in = count_in.unwrap_or(song.count_in);
                done(format!(
                    "click {}, cuenta de {} compases",
                    if song.click { "encendido" } else { "apagado" },
                    song.count_in
                ))
            }
            Request::AddMarker { time, name } => {
                let time = time.unwrap_or_else(|| self.engine.position());
                if !time.is_finite() || time < 0.0 {
                    return Err("time debe ser 0 o más".into());
                }
                self.add_marker(time);
                let marker = self
                    .current
                    .song
                    .markers
                    .last_mut()
                    .expect("recién agregado");
                if let Some(name) = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
                    marker.name = name;
                }
                done(format!("marcador «{}» en {time:.2} s", marker.name))
            }
            Request::RenameMarker { index, name } => {
                let slot = self.marker_slot(index)?;
                let name = name.trim().to_string();
                if name.is_empty() {
                    return Err("name no puede estar vacío".into());
                }
                self.current.song.markers[slot].name = name.clone();
                done(format!("marcador {index} ahora se llama «{name}»"))
            }
            Request::MoveMarker { index, time } => {
                let slot = self.marker_slot(index)?;
                if !time.is_finite() || time < 0.0 {
                    return Err("time debe ser 0 o más".into());
                }
                self.current.song.markers[slot].time = time;
                done(format!(
                    "marcador «{}» movido a {time:.2} s",
                    self.current.song.markers[slot].name
                ))
            }
            Request::DeleteMarker { index } => {
                let slot = self.marker_slot(index)?;
                let Marker { name, .. } = self.current.song.markers.remove(slot);
                done(format!("marcador «{name}» borrado"))
            }
            Request::SetLoop { start, end } => {
                if !start.is_finite() || !end.is_finite() || start < 0.0 || end - start < MIN_CLIP {
                    return Err("start debe ser 0 o más y end mayor que start".into());
                }
                self.current.song.loop_region = Some((start, end));
                done(format!("bucle de {start:.2} s a {end:.2} s"))
            }
            Request::ClearLoop => {
                self.current.song.loop_region = None;
                self.loop_on = false;
                done("bucle quitado")
            }
            Request::SetTrack {
                track,
                name,
                bus,
                pan,
                changes_pitch,
            } => {
                self.check_track(track)?;
                if name.is_none() && bus.is_none() && pan.is_none() && changes_pitch.is_none() {
                    return Err("Da name, bus, pan, changes_pitch o varios".into());
                }
                let bus = match bus {
                    Some(bus) => Some(
                        BUSES
                            .iter()
                            .find(|b| b.eq_ignore_ascii_case(&bus))
                            .ok_or_else(|| format!("bus debe ser uno de {BUSES:?}"))?
                            .to_string(),
                    ),
                    None => None,
                };
                if pan.is_some_and(|p| !(-1.0..=1.0).contains(&p)) {
                    return Err("pan debe estar entre -1 y 1".into());
                }
                let name = name.map(|n| n.trim().to_string());
                if name.as_ref().is_some_and(|n| n.is_empty()) {
                    return Err("name no puede estar vacío".into());
                }
                let t = &mut self.current.song.tracks[track];
                if let Some(name) = name {
                    t.name = name;
                }
                if let Some(bus) = bus {
                    t.bus = bus;
                }
                if let Some(pan) = pan {
                    t.pan = pan;
                }
                if let Some(follows) = changes_pitch {
                    t.keep_pitch = Some(!follows);
                }
                done(format!(
                    "pista {track} «{}»: salida {}, paneo {:.2}",
                    t.name, t.bus, t.pan
                ))
            }
            Request::DeleteTrack { track } => {
                self.check_track(track)?;
                let removed = self.current.song.tracks.remove(track);
                self.selected_clip = None;
                done(format!("pista «{}» borrada", removed.name))
            }
            Request::SetClip {
                track,
                clip,
                start,
                offset,
                length,
                to_track,
            } => {
                self.check_clip(track, clip)?;
                if start.is_none() && offset.is_none() && length.is_none() && to_track.is_none() {
                    return Err("Da start, offset, length, to_track o varios".into());
                }
                if let Some(to) = to_track {
                    self.check_track(to)?;
                }
                let mut new = self.current.song.tracks[track].clips[clip];
                let seconds = self.asset_seconds(&new)?;
                if let Some(start) = start {
                    if !start.is_finite() || start < 0.0 {
                        return Err("start debe ser 0 o más".into());
                    }
                    new.start = start;
                }
                if let Some(offset) = offset {
                    if !offset.is_finite() || offset < 0.0 || offset > seconds - MIN_CLIP {
                        return Err(format!(
                            "offset debe estar entre 0 y {:.2} (lo que dura el audio)",
                            seconds - MIN_CLIP
                        ));
                    }
                    new.offset = offset;
                }
                if let Some(length) = length {
                    if !length.is_finite() || length < MIN_CLIP {
                        return Err(format!("length debe ser al menos {MIN_CLIP} s"));
                    }
                    new.length = Some(length);
                }
                if new.offset > seconds - MIN_CLIP {
                    return Err("El recorte deja el clip sin audio".into());
                }
                let target = to_track.unwrap_or(track);
                if target == track {
                    self.current.song.tracks[track].clips[clip] = new;
                    self.selected_clip = Some((track, clip));
                } else {
                    self.current.song.tracks[track].clips.remove(clip);
                    self.current.song.tracks[target].clips.push(new);
                    self.selected_clip =
                        Some((target, self.current.song.tracks[target].clips.len() - 1));
                }
                done(format!(
                    "clip de la pista {track} en {:.2} s, dura {:.2} s",
                    new.start,
                    new.duration(seconds)
                ))
            }
            Request::SplitClip { track, clip, time } => {
                self.check_clip(track, clip)?;
                let old = self.current.song.tracks[track].clips[clip];
                let end = old.start + old.duration(self.asset_seconds(&old)?);
                if !time.is_finite() || time <= old.start + MIN_CLIP || time >= end - MIN_CLIP {
                    return Err(format!(
                        "time debe caer dentro del clip ({:.2} a {end:.2} s)",
                        old.start
                    ));
                }
                let head = time - old.start;
                let clips = &mut self.current.song.tracks[track].clips;
                clips[clip] = Clip {
                    length: Some(head),
                    ..old
                };
                clips.push(Clip {
                    start: time,
                    offset: old.offset + head,
                    length: old.length.map(|l| l - head),
                    ..old
                });
                self.selected_clip = Some((track, clips.len() - 1));
                done(format!("clip dividido en {time:.2} s"))
            }
            Request::DuplicateClip { track, clip } => {
                self.check_clip(track, clip)?;
                let old = self.current.song.tracks[track].clips[clip];
                let seconds = self.asset_seconds(&old)?;
                let clips = &mut self.current.song.tracks[track].clips;
                clips.push(Clip {
                    start: old.start + old.duration(seconds),
                    ..old
                });
                self.selected_clip = Some((track, clips.len() - 1));
                done("clip duplicado a continuación")
            }
            Request::DeleteClip { track, clip } => {
                self.check_clip(track, clip)?;
                self.current.song.tracks[track].clips.remove(clip);
                self.selected_clip = None;
                done(format!("clip {clip} de la pista {track} borrado"))
            }
            Request::AddAudio { path } => {
                let path = PathBuf::from(path);
                let audio = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    ["wav", "mp3", "flac", "ogg", "mogg"]
                        .iter()
                        .any(|ok| e.eq_ignore_ascii_case(ok))
                });
                if !audio || !path.is_file() {
                    return Err(
                        "path debe ser un archivo wav, mp3, flac, ogg o mogg existente".into(),
                    );
                }
                if self.importing {
                    return Err("Ya se está importando audio; reintenta en un momento".into());
                }
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.import_files(vec![path], ctx);
                done(format!(
                    "importando «{name}»; aparecerá como pista nueva (un .mogg da varias)"
                ))
            }
            Request::Undo => {
                if self.undo.is_empty() {
                    return Err("No hay nada que deshacer".into());
                }
                self.step_history(true);
                done("cambio deshecho")
            }
            Request::Redo => {
                if self.redo.is_empty() {
                    return Err("No hay nada que rehacer".into());
                }
                self.step_history(false);
                done("cambio rehecho")
            }
            Request::Select { track, clip } => match (track, clip) {
                (None, None) => {
                    self.selected_clip = None;
                    done("selección quitada")
                }
                (Some(track), Some(clip)) => {
                    self.check_clip(track, clip)?;
                    self.selected_clip = Some((track, clip));
                    done(format!("clip {clip} de la pista {track} seleccionado"))
                }
                _ => Err("Da track y clip juntos, o ninguno".into()),
            },
            Request::View { zoom, scroll, fit } => {
                if zoom.is_none() && scroll.is_none() && fit.is_none() {
                    return Err("Da zoom, scroll o fit".into());
                }
                if fit == Some(true) {
                    self.zoom_to_fit();
                }
                if let Some(zoom) = zoom {
                    if !zoom.is_finite() || !Self::ZOOM_RANGE.contains(&zoom) {
                        return Err(format!(
                            "zoom debe estar entre {} y {}",
                            Self::ZOOM_RANGE.start(),
                            Self::ZOOM_RANGE.end()
                        ));
                    }
                    self.zoom = zoom;
                }
                if let Some(scroll) = scroll {
                    if !scroll.is_finite() || scroll < 0.0 {
                        return Err("scroll debe ser 0 o más".into());
                    }
                    self.scroll_seconds = scroll;
                }
                done("vista cambiada")
            }
            Request::SetEffects {
                track,
                eq,
                compressor,
                chorus,
                delay,
                reverb,
            } => {
                self.check_track(track)?;
                let changes = [
                    ("eq", eq),
                    ("compressor", compressor),
                    ("chorus", chorus),
                    ("delay", delay),
                    ("reverb", reverb),
                ];
                if changes.iter().all(|(_, c)| c.is_none()) {
                    return Err("Da al menos un efecto".into());
                }
                let target = &mut self.current.song.tracks[track];
                let mut all = serde_json::to_value(target.effects).map_err(|e| e.to_string())?;
                for (name, change) in changes {
                    let Some(change) = change else { continue };
                    let Value::Object(fields) = change else {
                        return Err(format!("{name} debe ser un objeto"));
                    };
                    for (field, value) in fields {
                        all[name][&field] = value;
                    }
                }
                target.effects =
                    serde_json::from_value(all).map_err(|e| format!("Efecto no válido: {e}"))?;
                done(format!("efectos de «{}»", target.name))
            }
            Request::SetAutotune {
                track,
                on,
                key,
                scale,
                amount,
                speed_ms,
            } => {
                self.check_track(track)?;
                if key.is_some_and(|k| k > 11) {
                    return Err("key va de 0 (Do) a 11 (Si)".into());
                }
                if amount.is_some_and(|a| !(0.0..=1.0).contains(&a)) {
                    return Err("amount va de 0 a 1".into());
                }
                if speed_ms.is_some_and(|s| !(0.0..=500.0).contains(&s)) {
                    return Err("speed_ms va de 0 a 500".into());
                }
                let target = &mut self.current.song.tracks[track];
                let tune = &mut target.autotune;
                tune.on = on.unwrap_or(tune.on);
                tune.key = key.unwrap_or(tune.key);
                tune.scale = scale.unwrap_or(tune.scale);
                tune.amount = amount.unwrap_or(tune.amount);
                tune.speed_ms = speed_ms.unwrap_or(tune.speed_ms);
                let state = if tune.on { "puesto" } else { "quitado" };
                done(format!("autotune {state} en «{}»", target.name))
            }
            _ => Err("Comando no reconocido como edición".into()),
        }
    }
}
