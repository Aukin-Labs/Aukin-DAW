//! Estado de la aplicación y acciones. Cada vista vive en su módulo.

mod backup;
mod config;
mod detect;
mod edit_api;
#[cfg(test)]
mod interaction_tests;
mod key_model;
mod live;
mod mixer;
mod notices;
mod parent;
mod prefs;
mod remote;
mod song_info;
mod theme;
mod timeline;
mod tool_windows;
mod toolbar;
mod update;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use aukin_daw::control::{self, Action, Api, Call, MidiLink, Trigger};
use aukin_daw::engine::{self, Engine, METERS, Mix, Output};
use aukin_daw::media::Asset;
use aukin_daw::model::{AssetInfo, Clip, Song, Track};
use aukin_daw::pitch;
use aukin_daw::storage;
use config::{Settings, data_dir};
use eframe::egui::{self, Color32, Key, Modifiers};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult};

const UNDO_LIMIT: usize = 200;

#[derive(Clone)]
struct Loaded {
    song: Song,
    assets: HashMap<u32, Asset>,
}

impl Loaded {
    fn empty() -> Self {
        Self {
            song: Song::default(),
            assets: HashMap::new(),
        }
    }
}

/// Carga un archivo elegido por el usuario. Un `.mogg` da varios audios, uno por pista.
fn load_audio(path: &Path, rate: u32) -> Vec<Result<(String, Asset), String>> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let load = |bytes: Vec<u8>, name: String| {
        Asset::load(Arc::new(bytes), &name, rate)
            .map(|asset| (name, asset))
            .map_err(|e| format!("{e:#}"))
    };
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => return vec![Err(format!("{name}: {e}"))],
    };
    let mogg = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mogg"));
    if !mogg {
        return vec![load(bytes, name)];
    }
    match aukin_daw::media::split_mogg(&bytes) {
        Ok(parts) => {
            let title = storage::song_title(path);
            parts
                .into_iter()
                .map(|(label, wav)| load(wav, format!("{title} {label}.wav")))
                .collect()
        }
        Err(e) => vec![Err(format!("{name}: {e:#}"))],
    }
}

/// Trabajo lento hecho fuera del hilo de la interfaz.
#[allow(clippy::large_enum_variant)] // se envían muy pocos mensajes
enum Done {
    Song(PathBuf, u32, Result<Loaded, String>),
    Audio(u32, Vec<Result<(String, Asset), String>>),
    Beats(
        detect::Arrangement,
        String,
        Result<aukin_daw::beats::Detection, String>,
    ),
    /// Si la pidió el usuario, y la versión nueva si la hay.
    Release(bool, Result<Option<update::Release>, String>),
    /// Instalador descargado.
    Setup(Result<PathBuf, String>),
    /// Tonalidad y afinación, y de qué arreglo se partió.
    Key(
        detect::Arrangement,
        Option<aukin_daw::tonality::Analysis>,
        Option<Result<aukin_daw::keymodel::Key, String>>,
    ),
    /// La descarga del modelo de tonalidad.
    KeyModel(Result<(), String>),
    /// Audios con otro tono o afinados.
    Processed(Vec<pitch::Processed>),
    /// Una herramienta externa: de qué arreglo partió, a qué frecuencia y su resultado
    /// (pista, audio reemplazado, nombre y audio nuevo).
    Tool(
        detect::Arrangement,
        u32,
        Box<Result<(usize, u32, String, Asset), String>>,
    ),
}

pub struct App {
    settings: Settings,
    engine: Engine,
    devices: Vec<String>,
    current: Loaded,
    path: Option<PathBuf>,

    /// Canción tal como está en disco, para saber si hay cambios.
    saved: Song,
    /// Último estado ya anotado en el historial.
    committed: Song,
    undo: Vec<Song>,
    redo: Vec<Song>,

    live: bool,
    selected_song: Option<usize>,
    /// Siguiente canción de la playlist, ya en memoria para cambiar al instante.
    preload: Option<(PathBuf, Loaded)>,
    loading: Vec<PathBuf>,
    wanted: Option<PathBuf>,
    importing: bool,
    detecting: bool,
    detecting_key: bool,
    downloading_model: bool,
    info_window: bool,
    /// Título que tiene la ventana.
    window_title: String,
    processing: bool,
    /// Pista cuyos efectos o autotune se están viendo.
    fx_window: Option<usize>,
    tune_window: Option<usize>,
    plugin: Option<tool_windows::PluginDialog>,
    tools: Vec<aukin_daw::tools::Tool>,
    running_tool: Option<String>,
    updates: notices::Updates,
    sender: Sender<Done>,
    receiver: Receiver<Done>,

    /// Píxeles por segundo.
    zoom: f32,
    /// Ancho en píxeles de la zona de pistas, para acercar y ajustar.
    view_width: f32,
    scroll_seconds: f64,
    selected_clip: Option<(usize, usize)>,
    drag: Option<timeline::Drag>,
    /// Marcador que se está arrastrando: (posición, tiempo original).
    marker_drag: Option<(usize, f64)>,
    /// Bucle encendido en esta sesión (no se guarda con la canción).
    loop_on: bool,
    track_levels: [f32; METERS],
    output_levels: [f32; METERS],

    midi: Option<MidiLink>,
    midi_tx: Sender<Trigger>,
    midi_rx: Receiver<Trigger>,
    midi_ports: Vec<String>,
    learning: Option<Action>,
    last_midi: Option<(Trigger, Instant)>,
    api: Option<(Api, Receiver<Call>)>,
    /// Puerto pedido con `--control`; manda sobre los ajustes.
    cli_api: Option<u16>,
    backed_up: Song,
    last_backup: Instant,
    /// Canciones de la playlist cuyo archivo no está, y cuándo se revisó.
    missing_songs: Vec<bool>,
    missing_checked: Instant,

    preferences: Option<prefs::Tab>,
    /// Ventana principal, dueña de los diálogos del sistema.
    parent: Option<parent::Parent>,
    status: String,
    remix: bool,
    /// Dónde quedaron las pistas en pantalla, para simular el ratón.
    #[cfg(test)]
    layout: (f32, Vec<egui::Rangef>),
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        let settings = Settings::load();
        cc.egui_ctx.set_zoom_factor(settings.ui_scale);
        let (sender, receiver) = channel();
        let (midi_tx, midi_rx) = channel();
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        let cli_api = args.iter().find_map(|a| {
            let a = a.to_string_lossy();
            (a == "--control")
                .then_some(control::DEFAULT_PORT)
                .or_else(|| a.strip_prefix("--control=")?.parse().ok())
        });
        let mut app = Self {
            engine: Engine::silent(),
            settings,
            devices: Vec::new(),
            current: Loaded::empty(),
            path: None,
            saved: Song::default(),
            committed: Song::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            live: false,
            selected_song: None,
            preload: None,
            loading: Vec::new(),
            wanted: None,
            importing: false,
            detecting: false,
            detecting_key: false,
            downloading_model: false,
            info_window: false,
            window_title: String::new(),
            processing: false,
            fx_window: None,
            tune_window: None,
            plugin: None,
            tools: Vec::new(),
            running_tool: None,
            updates: Default::default(),
            sender,
            receiver,
            zoom: 24.0,
            view_width: 800.0,
            scroll_seconds: 0.0,
            selected_clip: None,
            drag: None,
            marker_drag: None,
            loop_on: false,
            track_levels: [0.0; METERS],
            output_levels: [0.0; METERS],
            midi: None,
            midi_tx,
            midi_rx,
            midi_ports: Vec::new(),
            learning: None,
            last_midi: None,
            api: None,
            cli_api,
            backed_up: Song::default(),
            last_backup: Instant::now(),
            missing_songs: Vec::new(),
            parent: None,
            missing_checked: Instant::now(),
            preferences: None,
            status: String::new(),
            remix: true,
            #[cfg(test)]
            layout: Default::default(),
        };
        app.connect_audio();

        // `aukin-daw cancion.aukin` abre esa canción; si no, la última usada.
        let argument = args
            .iter()
            .find(|a| !a.to_string_lossy().starts_with("--"))
            .map(PathBuf::from);
        let last = app
            .settings
            .last_song
            .clone()
            .filter(|p| app.settings.reopen_last && p.exists());
        if let Some(path) = argument.or(last) {
            app.selected_song = app.settings.setlist.iter().position(|s| *s == path);
            app.open_song(path, &cc.egui_ctx);
        }
        app.midi_ports = control::midi_ports();
        app.connect_midi(&cc.egui_ctx);
        app.start_api(&cc.egui_ctx);
        app.check_recovery();
        app.reload_tools();
        if app.settings.update_check && !cfg!(test) {
            app.check_updates(false, &cc.egui_ctx);
        }
        // Atajos para revisar las vistas sin usar el ratón (solo en desarrollo).
        if cfg!(debug_assertions) {
            match std::env::var("AUKIN_VIEW").as_deref() {
                Ok("live") => app.live = true,
                Ok("prefs") => app.preferences = Some(prefs::Tab::Routing),
                Ok("fx") => app.fx_window = Some(0),
                Ok("tune") => app.tune_window = Some(0),
                _ => {}
            }
        }
        app
    }

    // ---- Audio ----

    fn connect_audio(&mut self) {
        self.devices = engine::device_names();
        let old_rate = self.engine.rate;
        // Suelta el dispositivo anterior antes de abrir el nuevo.
        self.engine = Engine::silent();
        match Engine::open(self.settings.device.as_deref(), self.settings.buffer) {
            Ok(engine) => self.engine = engine,
            Err(e) => self.status = format!("Audio: {e:#}"),
        }
        if self.engine.rate != old_rate {
            self.preload = None;
            let rate = self.engine.rate;
            let names: HashMap<u32, String> = self
                .current
                .song
                .assets
                .iter()
                .map(|a| (a.id, a.file_name.clone()))
                .collect();
            for (id, asset) in &mut self.current.assets {
                let name = names.get(id).map(String::as_str).unwrap_or("");
                match Asset::load(asset.bytes.clone(), name, rate) {
                    Ok(new) => *asset = new,
                    Err(e) => self.status = format!("{e:#}"),
                }
            }
        }
        self.remix = true;
    }

    fn routes(&self) -> HashMap<String, Output> {
        self.settings
            .routes
            .get(&self.engine.device_name)
            .cloned()
            .unwrap_or_default()
    }

    fn missing_outputs(&self) -> Vec<String> {
        let routes = self.routes();
        let mut missing: Vec<String> = self
            .current
            .song
            .tracks
            .iter()
            .filter(|t| {
                !routes
                    .get(&t.bus)
                    .copied()
                    .unwrap_or_default()
                    .fits(self.engine.channels)
            })
            .map(|t| t.bus.clone())
            .collect();
        missing.sort();
        missing.dedup();
        missing
    }

    fn update_levels(&mut self, dt: f32) {
        let decay = 0.05f32.powf(dt);
        for i in 0..METERS {
            self.track_levels[i] = (self.track_levels[i] * decay).max(self.engine.track_peak(i));
            self.output_levels[i] = (self.output_levels[i] * decay).max(self.engine.output_peak(i));
        }
    }

    fn toggle_play(&mut self) {
        if self.engine.playing() {
            self.engine.pause();
        } else if self.pitch_pending() {
            self.status = "Espera: se está procesando el audio…".into();
        } else if self.wanted.is_none() {
            self.engine.play();
        }
    }

    fn pitch_pending(&self) -> bool {
        !pitch::pending(&self.current.song, &self.current.assets).is_empty()
    }

    /// Procesa en segundo plano lo que falte de tono o autotune: al elegirlo, al deshacer,
    /// al importar audio o al cambiar qué pistas lo siguen.
    fn sync_pitch(&mut self, ctx: &egui::Context) {
        let wanted = pitch::wanted(&self.current.song);
        for (id, asset) in &mut self.current.assets {
            if !wanted.contains_key(id) {
                asset.processed = None;
            }
        }
        // Mientras se arrastra un control no vale la pena calcular los valores intermedios.
        if self.processing || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let pieces = pitch::pending(&self.current.song, &self.current.assets);
        if pieces.is_empty() {
            return;
        }
        self.processing = true;
        self.status = "Procesando audio…".into();
        let (sender, ctx, rate) = (self.sender.clone(), ctx.clone(), self.engine.rate);
        std::thread::spawn(move || {
            let processed = pitch::render_all(pieces, rate);
            let _ = sender.send(Done::Processed(processed));
            ctx.request_repaint();
        });
    }

    // ---- Ajustes e historial ----

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.status = format!("No se pudieron guardar los ajustes: {e}");
        }
    }

    fn report<T>(&mut self, result: anyhow::Result<T>, ok: &str) -> Option<T> {
        match result {
            Ok(value) => {
                self.status = ok.into();
                Some(value)
            }
            Err(e) => {
                self.status = format!("Error: {e:#}");
                None
            }
        }
    }

    fn dirty(&self) -> bool {
        self.current.song != self.saved
    }

    /// Anota un paso cuando el gesto termina, para que un arrastre sea uno solo.
    fn record_history(&mut self, ctx: &egui::Context) {
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if !busy && self.current.song != self.committed {
            self.undo.push(std::mem::replace(
                &mut self.committed,
                self.current.song.clone(),
            ));
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.redo.clear();
            // Los controles de la barra cambian la canción sin pedir la mezcla: sin esto
            // el click, la cuenta y el tempo no se oyen hasta tocar otra cosa.
            self.remix = true;
        }
    }

    fn step_history(&mut self, back: bool) {
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        if let Some(song) = from.pop() {
            to.push(std::mem::replace(&mut self.current.song, song));
            self.committed = self.current.song.clone();
            self.selected_clip = None;
            self.drag = None;
            self.remix = true;
        }
    }

    // ---- Edición ----

    fn delete_clip(&mut self) {
        if let Some((track, clip)) = self.selected_clip.take()
            && let Some(track) = self.current.song.tracks.get_mut(track)
            && clip < track.clips.len()
        {
            track.clips.remove(clip);
            self.remix = true;
        }
    }

    fn duplicate_clip(&mut self) {
        let Some((t, c)) = self.selected_clip else {
            return;
        };
        let Some(track) = self.current.song.tracks.get_mut(t) else {
            return;
        };
        let Some(clip) = track.clips.get(c).copied() else {
            return;
        };
        let Some(asset) = self.current.assets.get(&clip.asset) else {
            return;
        };
        track.clips.push(Clip {
            start: clip.start + clip.duration(asset.seconds()),
            ..clip
        });
        self.selected_clip = Some((t, track.clips.len() - 1));
        self.remix = true;
    }

    // ---- Canciones ----

    /// Antes de dejar la canción: ofrece guardarla. `false` = quedarse en ella.
    fn may_discard(&mut self) -> bool {
        if !self.dirty() {
            return true;
        }
        let answer = self
            .message_dialog()
            .set_title("Cambios sin guardar")
            .set_description(format!(
                "¿Guardar los cambios de «{}» antes de continuar?",
                self.current.song.name
            ))
            .set_buttons(MessageButtons::YesNoCancel)
            .show();
        match answer {
            // Si no se llega a guardar, no se pierde nada: se cancela.
            MessageDialogResult::Yes => self.save(false),
            MessageDialogResult::No => true,
            _ => false,
        }
    }

    fn set_song(&mut self, loaded: Loaded, path: Option<PathBuf>) {
        // Una copia de respaldo no se sobrescribe: al guardar se pide un nombre.
        let path = path.filter(|p| !p.starts_with(config::backup_dir()));
        self.engine.stop();
        self.saved = loaded.song.clone();
        self.committed = loaded.song.clone();
        self.current = loaded;
        self.undo.clear();
        self.redo.clear();
        self.selected_clip = None;
        self.drag = None;
        self.marker_drag = None;
        self.loop_on = false;
        self.plugin = None;
        self.backed_up = self.saved.clone();
        self.scroll_seconds = 0.0;
        self.remix = true;
        if path.is_some() && self.settings.last_song != path {
            self.settings.last_song = path.clone();
            self.save_settings();
        }
        self.path = path;
    }

    fn new_song(&mut self) {
        if self.may_discard() {
            self.wanted = None;
            self.selected_song = None;
            self.set_song(Loaded::empty(), None);
        }
    }

    /// Sin dueña, un diálogo puede quedar detrás de la ventana y dejar la app trabada.
    fn file_dialog(&self) -> FileDialog {
        match &self.parent {
            Some(parent) => FileDialog::new().set_parent(parent),
            None => FileDialog::new(),
        }
    }

    fn message_dialog(&self) -> MessageDialog {
        match &self.parent {
            Some(parent) => MessageDialog::new().set_parent(parent),
            None => MessageDialog::new(),
        }
    }

    fn dialog(&self, name: &str, extension: &str) -> FileDialog {
        let dialog = self.file_dialog().add_filter(name, &[extension]);
        match &self.settings.songs_folder {
            Some(folder) => dialog.set_directory(folder),
            None => dialog,
        }
    }

    fn open_dialog(&mut self, ctx: &egui::Context) {
        if !self.may_discard() {
            return;
        }
        if let Some(path) = self.dialog("Canción Aukin", "aukin").pick_file() {
            self.saved = self.current.song.clone();
            self.selected_song = None;
            self.open_song(path, ctx);
        }
    }

    fn load_in_background(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.loading.contains(&path) {
            return;
        }
        self.loading.push(path.clone());
        let (sender, rate, ctx) = (self.sender.clone(), self.engine.rate, ctx.clone());
        std::thread::spawn(move || {
            let result = storage::load_song(&path, rate)
                .map(|(song, mut assets)| {
                    // La canción llega ya en su tono y afinada, también la precargada.
                    let pieces = pitch::pending(&song, &assets);
                    for done in pitch::render_all(pieces, rate) {
                        if let Some(asset) = assets.get_mut(&done.id) {
                            asset.processed = Some((done.render, done.frames));
                        }
                    }
                    Loaded { song, assets }
                })
                .map_err(|e| format!("{e:#}"));
            let _ = sender.send(Done::Song(path, rate, result));
            ctx.request_repaint();
        });
    }

    fn open_song(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.engine.stop();
        match self.preload.take() {
            Some((ready, loaded)) if ready == path => {
                self.wanted = None;
                self.set_song(loaded, Some(path));
                self.preload_next(ctx);
            }
            _ => {
                self.wanted = Some(path.clone());
                self.load_in_background(path, ctx);
            }
        }
    }

    fn preload_next(&mut self, ctx: &egui::Context) {
        let next = self
            .selected_song
            .and_then(|i| self.settings.setlist.get(i + 1))
            .cloned();
        if let Some(path) = next
            && self.preload.as_ref().is_none_or(|(p, _)| *p != path)
        {
            self.load_in_background(path, ctx);
        }
    }

    fn select_song(&mut self, index: usize, ctx: &egui::Context) {
        if let Some(path) = self.settings.setlist.get(index).cloned()
            && self.may_discard()
        {
            self.saved = self.current.song.clone();
            self.selected_song = Some(index);
            self.open_song(path, ctx);
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(done) = self.receiver.try_recv() {
            match done {
                Done::Song(path, rate, result) => {
                    self.loading.retain(|p| *p != path);
                    let wanted = self.wanted.as_ref() == Some(&path);
                    if rate != self.engine.rate {
                        if wanted {
                            self.load_in_background(path, ctx);
                        }
                        continue;
                    }
                    match result {
                        Ok(loaded) if wanted => {
                            self.wanted = None;
                            self.status.clear();
                            self.set_song(loaded, Some(path));
                            self.preload_next(ctx);
                        }
                        Ok(loaded) => self.preload = Some((path, loaded)),
                        Err(e) => {
                            if wanted {
                                // No dejar la canción anterior como si fuera la elegida.
                                self.wanted = None;
                                self.set_song(Loaded::empty(), None);
                            }
                            self.status = format!("Error: {e}");
                        }
                    }
                }
                Done::Release(asked, result) => self.found_release(asked, result, ctx),
                Done::Setup(result) => self.downloaded(result, ctx),
                Done::Processed(processed) => {
                    self.processing = false;
                    for done in processed {
                        // Solo si sigue siendo el mismo audio (no otra canción ni otra salida).
                        if let Some(asset) = self.current.assets.get_mut(&done.id)
                            && Arc::ptr_eq(&asset.frames, &done.source)
                        {
                            asset.processed = Some((done.render, done.frames));
                        }
                    }
                    self.status.clear();
                    self.remix = true;
                }
                Done::Beats(before, names, result) => {
                    self.detecting = false;
                    match result {
                        Ok(_) if before != detect::arrangement(&self.current.song) => {
                            self.status =
                                "La canción cambió mientras se detectaba; vuelve a intentarlo"
                                    .into();
                        }
                        Ok(found) => {
                            self.status =
                                format!("Mapa de {} pulsos desde {names}", found.beats.len());
                            self.set_beats(found.beats);
                            if let Some(meter) = found.meter {
                                self.current.song.beats_per_bar = meter.beats_per_bar;
                                self.current.song.first_beat = meter.first_beat;
                                self.status
                                    .push_str(&format!(", compás de {}", meter.beats_per_bar));
                                if meter.agreement < 0.8 {
                                    self.status.push_str(" (dudoso: revisa «1 aquí»)");
                                }
                            }
                        }
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                }
                Done::Key(before, found, model) => self.found_key(before, found, model),
                Done::KeyModel(result) => self.got_key_model(result),
                Done::Tool(before, rate, result) => {
                    self.running_tool = None;
                    match *result {
                        Ok(_)
                            if rate != self.engine.rate
                                || before != detect::arrangement(&self.current.song) =>
                        {
                            self.status =
                                "La canción cambió mientras tanto; vuelve a aplicar la herramienta"
                                    .into();
                        }
                        Ok((track, old, name, audio)) => self.apply_tool(track, old, name, audio),
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                }
                Done::Audio(rate, files) => {
                    self.importing = false;
                    if rate != self.engine.rate {
                        self.status = "Cambió la salida de audio; vuelve a importar".into();
                        continue;
                    }
                    self.status.clear();
                    for file in files {
                        match file {
                            Ok((file_name, asset)) => self.add_track(file_name, asset),
                            Err(e) => self.status = format!("Error: {e}"),
                        }
                    }
                }
            }
        }
    }

    fn add_track(&mut self, file_name: String, asset: Asset) {
        // Los audios de pasos deshechos siguen en memoria: su número no se reutiliza.
        let in_memory = self
            .current
            .assets
            .keys()
            .map(|id| id + 1)
            .max()
            .unwrap_or(0);
        let id = self.current.song.next_asset_id().max(in_memory);
        let mut track = Track::new(storage::song_title(Path::new(&file_name)));
        let lower = track.name.to_lowercase();
        if lower.contains("click") || lower.contains("metr") {
            track.bus = "Click".into();
        } else if lower.contains("guia") || lower.contains("guía") || lower.contains("guide") {
            track.bus = "Guía".into();
        }
        track.clips.push(Clip::new(id, 0.0));
        self.current.song.assets.push(AssetInfo { id, file_name });
        self.current.song.tracks.push(track);
        self.current.assets.insert(id, asset);
        self.remix = true;
    }

    fn import_audio(&mut self, ctx: &egui::Context) {
        if self.importing {
            return;
        }
        let Some(files) = self
            .file_dialog()
            .add_filter("Audio", &["wav", "mp3", "flac", "ogg", "mogg"])
            .pick_files()
        else {
            return;
        };
        self.import_files(files, ctx);
    }

    fn import_files(&mut self, files: Vec<PathBuf>, ctx: &egui::Context) {
        self.importing = true;
        self.status = "Importando audio…".into();
        let (sender, rate, ctx) = (self.sender.clone(), self.engine.rate, ctx.clone());
        std::thread::spawn(move || {
            let results = files
                .iter()
                .flat_map(|path| load_audio(path, rate))
                .collect();
            let _ = sender.send(Done::Audio(rate, results));
            ctx.request_repaint();
        });
    }

    /// `true` si quedó guardada.
    fn save(&mut self, ask: bool) -> bool {
        let path = match &self.path {
            Some(path) if !ask => path.clone(),
            _ => {
                let Some(path) = self
                    .dialog("Canción Aukin", "aukin")
                    .set_file_name(format!("{}.aukin", self.current.song.name))
                    .save_file()
                else {
                    return false;
                };
                self.current.song.name = storage::song_title(&path);
                path
            }
        };
        backup::before_overwrite(&path);
        let result = storage::save_song(&path, &self.current.song, &self.current.assets);
        if self.report(result, "Canción guardada").is_some() {
            if self.preload.as_ref().is_some_and(|(p, _)| *p == path) {
                self.preload = None;
            }
            self.saved = self.current.song.clone();
            self.backed_up = self.saved.clone();
            self.settings.last_song = Some(path.clone());
            self.path = Some(path);
            self.save_settings();
            return true;
        }
        false
    }

    // ---- Playlist ----

    fn add_to_setlist(&mut self) {
        if let Some(files) = self.dialog("Canción Aukin", "aukin").pick_files() {
            self.settings.setlist.extend(files);
            self.save_settings();
        }
    }

    fn export_setlist(&mut self) {
        let Some(path) = self
            .dialog("Playlist Aukin", "aukinset")
            .set_file_name("Playlist.aukinset")
            .save_file()
        else {
            return;
        };
        let result = storage::export_set(&path, &self.settings.setlist);
        self.report(result, "Playlist exportada");
    }

    fn import_setlist(&mut self) {
        let Some(path) = self.dialog("Playlist Aukin", "aukinset").pick_file() else {
            return;
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        let folder = data_dir()
            .join("playlists")
            .join(format!("{} {stamp}", storage::song_title(&path)));
        let result = storage::import_set(&path, &folder);
        if let Some(songs) = self.report(result, "Playlist importada") {
            self.settings.setlist = songs;
            self.selected_song = None;
            self.preload = None;
            self.save_settings();
        }
    }

    // ---- Modo y atajos ----

    fn set_live(&mut self, ctx: &egui::Context, live: bool) {
        self.live = live;
        self.engine.set_test_channel(0);
        self.preferences = None;
        self.drag = None;
        if self.settings.live_fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(live));
        }
    }

    pub const ZOOM_RANGE: std::ops::RangeInclusive<f32> = 2.0..=400.0;
    pub const UI_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.6..=2.0;

    /// Acerca o aleja la línea de tiempo manteniendo quieto el cursor
    /// (o el centro de la vista si el cursor no se ve).
    fn zoom_by(&mut self, factor: f32) {
        let width = self.view_width.max(50.0);
        let position = self.engine.position();
        let visible = (width / self.zoom) as f64;
        let anchor = if position >= self.scroll_seconds && position <= self.scroll_seconds + visible
        {
            position
        } else {
            self.scroll_seconds + visible / 2.0
        };
        let offset = (anchor - self.scroll_seconds) as f32 * self.zoom;
        self.zoom = (self.zoom * factor).clamp(*Self::ZOOM_RANGE.start(), *Self::ZOOM_RANGE.end());
        self.scroll_seconds = (anchor - (offset / self.zoom) as f64).max(0.0);
    }

    /// Muestra toda la canción en la ventana.
    fn zoom_to_fit(&mut self) {
        let length = self.engine.end_seconds().max(1.0);
        let fit = self.view_width.max(50.0) / (length * 1.04) as f32;
        self.zoom = fit.clamp(*Self::ZOOM_RANGE.start(), *Self::ZOOM_RANGE.end());
        self.scroll_seconds = 0.0;
    }

    /// Tamaño de la interfaz: se redondea a pasos de 5 % y se guarda.
    fn set_ui_scale(&mut self, ctx: &egui::Context, scale: f32) {
        let scale = ((scale * 20.0).round() / 20.0)
            .clamp(*Self::UI_SCALE_RANGE.start(), *Self::UI_SCALE_RANGE.end());
        self.settings.ui_scale = scale;
        ctx.set_zoom_factor(scale);
        self.save_settings();
    }

    fn step_ui_scale(&mut self, ctx: &egui::Context, direction: i32) {
        let next = self.settings.ui_scale + 0.1 * direction as f32;
        self.set_ui_scale(ctx, next);
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let key = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        if key(Modifiers::NONE, Key::Space) {
            self.toggle_play();
        }
        if key(Modifiers::NONE, Key::F11) {
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }
        // El tamaño de la interfaz también se cambia en vivo (escenario, tablet).
        let ui_keys = [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT];
        for modifiers in ui_keys {
            if key(modifiers, Key::Plus) || key(modifiers, Key::Equals) {
                self.step_ui_scale(ctx, 1);
            }
            if key(modifiers, Key::Minus) {
                self.step_ui_scale(ctx, -1);
            }
        }
        if key(Modifiers::COMMAND, Key::Num0) {
            self.set_ui_scale(ctx, 1.0);
        }
        // En vivo no hay atajos que modifiquen la canción.
        if self.live {
            return;
        }
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        // Las combinaciones con Mayús van primero: Ctrl+Z también las reconocería.
        if key(shift, Key::Z) || key(Modifiers::COMMAND, Key::Y) {
            self.step_history(false);
        }
        if key(Modifiers::COMMAND, Key::Z) {
            self.step_history(true);
        }
        if key(shift, Key::S) {
            self.save(true);
        }
        if key(Modifiers::COMMAND, Key::S) {
            self.save(false);
        }
        if key(Modifiers::COMMAND, Key::N) {
            self.new_song();
        }
        if key(Modifiers::COMMAND, Key::O) {
            self.open_dialog(ctx);
        }
        if key(Modifiers::COMMAND, Key::I) {
            self.import_audio(ctx);
        }
        if key(Modifiers::COMMAND, Key::D) {
            self.duplicate_clip();
        }
        if key(Modifiers::COMMAND, Key::Comma) {
            self.preferences = Some(prefs::Tab::Audio);
        }
        if key(Modifiers::NONE, Key::Delete) || key(Modifiers::NONE, Key::Backspace) {
            self.delete_clip();
        }
        if key(Modifiers::NONE, Key::Home) {
            self.engine.seek(0.0);
            self.scroll_seconds = 0.0;
        }
        if key(Modifiers::NONE, Key::Plus) || key(Modifiers::NONE, Key::Equals) {
            self.zoom_by(1.25);
        }
        if key(Modifiers::NONE, Key::Minus) {
            self.zoom_by(0.8);
        }
        if key(Modifiers::NONE, Key::F) {
            self.zoom_to_fit();
        }
        if key(Modifiers::NONE, Key::S) {
            self.split_at_cursor();
        }
        if key(Modifiers::NONE, Key::K) {
            self.add_marker(self.engine.position());
        }
        if key(Modifiers::NONE, Key::L) {
            self.toggle_loop();
        }
        if key(Modifiers::NONE, Key::M) {
            self.settings.show_mixer = !self.settings.show_mixer;
            self.save_settings();
        }
        if key(Modifiers::NONE, Key::G) {
            self.settings.snap = if self.settings.snap == config::Snap::Off {
                config::Snap::Beat
            } else {
                config::Snap::Off
            };
            self.save_settings();
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if self.engine.failed() || !self.engine.has_device() {
                ui.colored_label(Color32::LIGHT_RED, "Sin salida de audio");
                if ui.button("Reconectar").clicked() {
                    self.connect_audio();
                }
            } else {
                let buffer = self
                    .engine
                    .buffer
                    .map_or("búfer automático".into(), |n| format!("búfer {n}"));
                let latency = self.engine.latency_ms();
                let latency = if latency > 0.0 {
                    format!("  |  latencia ~{latency:.0} ms")
                } else {
                    String::new()
                };
                ui.weak(format!(
                    "{}  |  {} canales  |  {} Hz  |  {buffer}{latency}",
                    self.engine.device_name, self.engine.channels, self.engine.rate
                ));
                if let Some((api, _)) = &self.api {
                    ui.weak(format!("  |  API :{}", api.port));
                }
            }
            let missing = self.missing_outputs();
            if !missing.is_empty() {
                ui.separator();
                ui.colored_label(
                    Color32::LIGHT_RED,
                    format!(
                        "Silenciado: {} usa canales que esta salida no tiene",
                        missing.join(", ")
                    ),
                );
            }
            if !self.status.is_empty() {
                ui.separator();
                ui.label(&self.status);
            }
        });
    }
}

fn time_text(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0) as u64;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

/// Compás y tiempo, contando desde 1.
fn bar_text(seconds: f64, song: &Song) -> String {
    let beats_per_bar = song.beats_per_bar;
    let beat = (song.tempo_map().beat_at(seconds.max(0.0)).max(0.0) + 1e-6) as u64;
    format!(
        "{}.{}",
        beat / beats_per_bar as u64 + 1,
        beat % beats_per_bar as u64 + 1
    )
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(setup) = &self.updates.setup
            && (self.updates.restart || self.settings.auto_update)
        {
            update::install(setup, self.updates.restart);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.parent = parent::Parent::of(frame);
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        self.poll_midi(&ctx);
        self.serve_api(&ctx);
        self.autosave();
        self.refresh_missing();
        self.engine.set_loop(
            self.loop_on
                .then_some(self.current.song.loop_region)
                .flatten(),
        );
        self.update_levels(ctx.input(|i| i.stable_dt).min(0.1));

        if self.engine.take_finished() && self.live && self.settings.live_auto_next {
            let next = self
                .selected_song
                .map(|i| i + 1)
                .filter(|i| *i < self.settings.setlist.len());
            if let Some(next) = next {
                self.select_song(next, &ctx);
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.may_discard() {
            self.updates.restart = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        self.shortcuts(&ctx);
        let title = format!(
            "{}{} - Aukin DAW",
            self.current.song.name,
            if self.dirty() { " *" } else { "" }
        );
        // Cada orden a la ventana pide redibujar: mandarla siempre tendría un núcleo ocupado.
        if title != self.window_title {
            self.window_title.clone_from(&title);
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }

        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        self.update_bar(ui);
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        if self.live {
            egui::Panel::left("setlist")
                .default_size(320.0)
                .show(ui, |ui| self.setlist_panel(ui));
            egui::CentralPanel::default().show(ui, |ui| self.live_view(ui));
        } else {
            egui::Panel::top("transport").show(ui, |ui| self.transport(ui));
            if self.settings.show_mixer {
                egui::Panel::bottom("mixer")
                    .exact_size(mixer::HEIGHT)
                    .show(ui, |ui| self.mixer(ui));
            }
            let frame = egui::Frame::new().fill(theme::BACKGROUND);
            egui::CentralPanel::default()
                .frame(frame)
                .show(ui, |ui| self.timeline(ui));
        }
        self.preferences_window(&ctx);
        self.tool_windows(&ctx);
        self.info_window(&ctx);
        self.busy_indicator(&ctx);
        self.record_history(&ctx);
        self.sync_pitch(&ctx);

        if std::mem::take(&mut self.remix) {
            let mix = Mix::build(
                &self.current.song,
                &self.current.assets,
                &self.routes(),
                self.engine.rate,
                self.engine.channels,
            );
            self.engine.set_mix(mix);
            ctx.request_repaint();
        }
        let metering = self
            .track_levels
            .iter()
            .chain(&self.output_levels)
            .any(|l| *l > 0.002);
        if self.engine.playing() || self.engine.test_channel() > 0 || metering {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else {
            // Para las copias automáticas y para revisar la playlist aunque no haya actividad.
            ctx.request_repaint_after(Duration::from_secs(5));
        }
    }
}
