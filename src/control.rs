//! Control externo: pedales y teclados MIDI, y una API local por TCP (JSON por línea).

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use crate::model::Scale;
use anyhow::{Context, Result};
use midir::{MidiInput, MidiInputConnection};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const DEFAULT_PORT: u16 = 8731;

// ---- Acciones y MIDI ----

/// Cosas que un pedal puede hacer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    TogglePlay,
    Stop,
    Start,
    NextSong,
    PreviousSong,
    NextMarker,
    PreviousMarker,
    ToggleLoop,
}

impl Action {
    pub const ALL: [Action; 8] = [
        Action::TogglePlay,
        Action::Stop,
        Action::Start,
        Action::NextSong,
        Action::PreviousSong,
        Action::NextMarker,
        Action::PreviousMarker,
        Action::ToggleLoop,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Action::TogglePlay => "Reproducir / pausar",
            Action::Stop => "Detener",
            Action::Start => "Volver al inicio",
            Action::NextSong => "Canción siguiente",
            Action::PreviousSong => "Canción anterior",
            Action::NextMarker => "Marcador siguiente",
            Action::PreviousMarker => "Marcador anterior",
            Action::ToggleLoop => "Activar o quitar el bucle",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MidiKind {
    Note,
    Controller,
    Program,
}

/// Mensaje MIDI que dispara una acción.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    pub kind: MidiKind,
    /// 0 a 15.
    pub channel: u8,
    pub number: u8,
}

impl Trigger {
    pub fn label(&self) -> String {
        let kind = match self.kind {
            MidiKind::Note => "Nota",
            MidiKind::Controller => "Control",
            MidiKind::Program => "Programa",
        };
        format!("{kind} {} (canal {})", self.number, self.channel + 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub trigger: Trigger,
    pub action: Action,
}

/// Interpreta un mensaje MIDI. Solo cuentan las pulsaciones: soltar una nota o un
/// pedal (valor bajo) se ignora, para que un toque no dispare dos veces.
pub fn parse_midi(message: &[u8]) -> Option<Trigger> {
    let (&status, data) = message.split_first()?;
    let channel = status & 0x0F;
    let trigger = |kind, number| {
        Some(Trigger {
            kind,
            channel,
            number,
        })
    };
    match (status & 0xF0, data) {
        (0x90, [note, velocity, ..]) if *velocity > 0 => trigger(MidiKind::Note, *note),
        (0xB0, [controller, value, ..]) if *value >= 64 => {
            trigger(MidiKind::Controller, *controller)
        }
        (0xC0, [program, ..]) => trigger(MidiKind::Program, *program),
        _ => None,
    }
}

pub fn midi_ports() -> Vec<String> {
    let Ok(input) = MidiInput::new("Aukin DAW") else {
        return Vec::new();
    };
    input
        .ports()
        .iter()
        .filter_map(|p| input.port_name(p).ok())
        .collect()
}

/// Conexión abierta a una entrada MIDI; se cierra al soltarla.
pub struct MidiLink {
    _connection: MidiInputConnection<()>,
}

impl MidiLink {
    /// Cada mensaje útil se envía por `sender`, y `wake` despierta la interfaz.
    pub fn open(
        port_name: &str,
        sender: Sender<Trigger>,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        let input = MidiInput::new("Aukin DAW")?;
        let port = input
            .ports()
            .into_iter()
            .find(|p| input.port_name(p).is_ok_and(|n| n == port_name))
            .with_context(|| format!("No se encontró la entrada MIDI «{port_name}»"))?;
        let connection = input
            .connect(
                &port,
                "Aukin DAW",
                move |_, message, _| {
                    if let Some(trigger) = parse_midi(message) {
                        let _ = sender.send(trigger);
                        wake();
                    }
                },
                (),
            )
            .map_err(|e| anyhow::anyhow!("No se pudo abrir la entrada MIDI: {e}"))?;
        Ok(Self {
            _connection: connection,
        })
    }
}

// ---- API local ----

/// Pedidos que acepta la API. Un comando o un campo desconocido es un error.
#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    List,
    Status,
    Play,
    Pause,
    Toggle,
    Stop,
    Seek {
        seconds: f64,
    },
    /// Salta a un marcador por número (desde 0) o por nombre; da uno de los dos.
    Marker {
        index: Option<usize>,
        name: Option<String>,
    },
    NextSong,
    PreviousSong,
    Song {
        index: usize,
    },
    /// Sin `on`, alterna.
    Loop {
        on: Option<bool>,
    },
    Mute {
        track: usize,
        on: bool,
    },
    Solo {
        track: usize,
        on: bool,
    },
    Volume {
        track: usize,
        db: f32,
    },
    Open {
        path: String,
    },

    // ---- Edición: cambia la canción que el usuario tiene abierta. Todo se puede deshacer con Ctrl+Z. ----
    SetTempo {
        bpm: Option<f64>,
        beats_per_bar: Option<u32>,
    },
    /// Sin `time`, en el cursor. Sin `name`, «Sección N».
    /// Sin `time`, en el cursor.
    SetFirstBeat {
        time: Option<f64>,
    },
    /// Lista vacía = volver al tempo fijo.
    SetBeats {
        beats: Vec<f64>,
    },
    /// Sin `track`, desde la batería.
    DetectBeats {
        track: Option<usize>,
    },
    SetTranspose {
        semitones: i32,
    },
    /// Cada efecto que venga cambia solo los campos que trae.
    SetEffects {
        track: usize,
        eq: Option<Value>,
        compressor: Option<Value>,
        chorus: Option<Value>,
        delay: Option<Value>,
        reverb: Option<Value>,
    },
    /// Cambia solo los datos que vengan.
    SetInfo {
        artist: Option<String>,
        album: Option<String>,
        author: Option<String>,
        year: Option<u16>,
        song_key: Option<String>,
        tuning_hz: Option<f32>,
        instrument_tuning: Option<String>,
        capo: Option<u8>,
        lyrics: Option<String>,
        notes: Option<String>,
    },
    DetectKey,
    SetAutotune {
        track: usize,
        on: Option<bool>,
        key: Option<u8>,
        scale: Option<Scale>,
        amount: Option<f32>,
        speed_ms: Option<f32>,
    },
    SetClick {
        on: Option<bool>,
        count_in: Option<u32>,
    },
    AddMarker {
        time: Option<f64>,
        name: Option<String>,
    },
    RenameMarker {
        index: usize,
        name: String,
    },
    MoveMarker {
        index: usize,
        time: f64,
    },
    DeleteMarker {
        index: usize,
    },
    SetLoop {
        start: f64,
        end: f64,
    },
    ClearLoop,
    SetTrack {
        track: usize,
        name: Option<String>,
        bus: Option<String>,
        pan: Option<f32>,
        changes_pitch: Option<bool>,
    },
    DeleteTrack {
        track: usize,
    },
    /// `length` grande = hasta el final del audio.
    SetClip {
        track: usize,
        clip: usize,
        start: Option<f64>,
        offset: Option<f64>,
        length: Option<f64>,
        to_track: Option<usize>,
    },
    SplitClip {
        track: usize,
        clip: usize,
        time: f64,
    },
    DuplicateClip {
        track: usize,
        clip: usize,
    },
    DeleteClip {
        track: usize,
        clip: usize,
    },
    /// Importa un archivo de audio como pista nueva.
    AddAudio {
        path: String,
    },
    Undo,
    Redo,
    /// Resalta un clip en pantalla; sin `clip`, quita la selección.
    Select {
        track: Option<usize>,
        clip: Option<usize>,
    },
    /// Zoom en píxeles por segundo, desplazamiento en segundos, o `fit` para ver todo.
    View {
        zoom: Option<f32>,
        scroll: Option<f64>,
        fit: Option<bool>,
    },
}

/// Texto de `list`: los comandos con sus campos.
pub fn describe() -> Value {
    json!([
        {"cmd": "list", "args": {}, "info": "Muestra esta lista"},
        {"cmd": "set_info", "args": {"artist": "texto, opcional", "album": "texto, opcional", "author": "compositor, opcional", "year": "número, opcional", "song_key": "tonalidad, p. ej. Mi menor, opcional", "tuning_hz": "frecuencia del La, opcional", "instrument_tuning": "texto, p. ej. Drop D, opcional", "capo": "traste, opcional", "lyrics": "letra, opcional", "notes": "texto, opcional"}, "info": "Cambia los datos de la canción; texto vacío o 0 borra"},
        {"cmd": "detect_key", "args": {}, "info": "Detecta la tonalidad y la afinación y las anota en los datos de la canción (tarda unos segundos; míralo con status)"},
        {"cmd": "status", "args": {}, "info": "Estado, canción, marcadores y pistas"},
        {"cmd": "play", "args": {}, "info": "Reproduce"},
        {"cmd": "pause", "args": {}, "info": "Pausa"},
        {"cmd": "toggle", "args": {}, "info": "Alterna reproducir y pausa"},
        {"cmd": "stop", "args": {}, "info": "Detiene y vuelve al inicio"},
        {"cmd": "seek", "args": {"seconds": "número"}, "info": "Salta a un tiempo"},
        {"cmd": "marker", "args": {"index": "número desde 0, o", "name": "texto"}, "info": "Salta a un marcador"},
        {"cmd": "next_song", "args": {}, "info": "Canción siguiente (solo detenido)"},
        {"cmd": "previous_song", "args": {}, "info": "Canción anterior (solo detenido)"},
        {"cmd": "song", "args": {"index": "número desde 0"}, "info": "Elige una canción de la playlist"},
        {"cmd": "loop", "args": {"on": "true/false, opcional"}, "info": "Activa, quita o alterna el bucle"},
        {"cmd": "mute", "args": {"track": "número desde 0", "on": "true/false"}, "info": "Silencia una pista"},
        {"cmd": "solo", "args": {"track": "número desde 0", "on": "true/false"}, "info": "Solo en una pista"},
        {"cmd": "volume", "args": {"track": "número desde 0", "db": "-60 a 6"}, "info": "Volumen de una pista"},
        {"cmd": "open", "args": {"path": "ruta de un .aukin"}, "info": "Abre una canción"},
        {"cmd": "set_tempo", "args": {"bpm": "20 a 400, opcional", "beats_per_bar": "1 a 16, opcional"}, "info": "Cambia el tempo o el compás"},
        {"cmd": "set_first_beat", "args": {"time": "segundos, opcional (por defecto el cursor)"}, "info": "Fija dónde empieza el compás 1"},
        {"cmd": "set_beats", "args": {"beats": "lista de segundos en orden creciente; vacía = tempo fijo"}, "info": "Mapa de pulsos que siguen el click y la cuadrícula"},
        {"cmd": "detect_beats", "args": {"track": "número desde 0, opcional (por defecto todo lo que suena)"}, "info": "Calcula el mapa de pulsos, el compás y dónde empieza, desde el audio"},
        {"cmd": "set_click", "args": {"on": "true/false, opcional", "count_in": "compases de cuenta de 0 a 4, opcional"}, "info": "Click generado y cuenta de entrada"},
        {"cmd": "set_transpose", "args": {"semitones": "de -6 a 6; 0 = tono original"}, "info": "Sube o baja el tono sin cambiar la velocidad; batería y click no cambian"},
        {"cmd": "set_effects", "args": {"track": "número desde 0", "eq": "opcional: {on, low_cut_hz, low_hz, low_db, mid_hz, mid_db, mid_q, high_hz, high_db}", "compressor": "opcional: {on, threshold_db, ratio, attack_ms, release_ms, makeup_db}", "chorus": "opcional: {on, rate_hz, depth_ms, mix}", "delay": "opcional: {on, time_ms, feedback, mix}", "reverb": "opcional: {on, size, damping, mix}"}, "info": "Efectos de una pista; solo cambia lo que se manda"},
        {"cmd": "set_autotune", "args": {"track": "número desde 0", "on": "true/false, opcional", "key": "tónica de 0 (Do) a 11 (Si), opcional", "scale": "chromatic, major o minor, opcional", "amount": "corrección de 0 a 1, opcional", "speed_ms": "de 0 (robótico) a 500, opcional"}, "info": "Autotune de una pista de voz"},
        {"cmd": "add_marker", "args": {"time": "segundos, opcional (por defecto el cursor)", "name": "texto, opcional"}, "info": "Agrega un marcador"},
        {"cmd": "rename_marker", "args": {"index": "número desde 0 (orden por tiempo)", "name": "texto"}, "info": "Renombra un marcador"},
        {"cmd": "move_marker", "args": {"index": "número desde 0", "time": "segundos"}, "info": "Mueve un marcador"},
        {"cmd": "delete_marker", "args": {"index": "número desde 0"}, "info": "Borra un marcador"},
        {"cmd": "set_loop", "args": {"start": "segundos", "end": "segundos"}, "info": "Define la zona de bucle"},
        {"cmd": "clear_loop", "args": {}, "info": "Quita la zona de bucle"},
        {"cmd": "set_track", "args": {"track": "número desde 0", "name": "texto, opcional", "bus": "Música, Click, Guía o Aux, opcional", "pan": "-1 a 1, opcional", "changes_pitch": "true/false, opcional: si sigue el cambio de tono"}, "info": "Cambia nombre, salida, paneo o tono de una pista"},
        {"cmd": "delete_track", "args": {"track": "número desde 0"}, "info": "Borra una pista"},
        {"cmd": "set_clip", "args": {"track": "número desde 0", "clip": "número desde 0", "start": "segundos, opcional", "offset": "segundos del audio, opcional", "length": "segundos, opcional (grande = hasta el final)", "to_track": "pista destino, opcional"}, "info": "Mueve o recorta un clip"},
        {"cmd": "split_clip", "args": {"track": "número desde 0", "clip": "número desde 0", "time": "segundos en la línea de tiempo"}, "info": "Divide un clip"},
        {"cmd": "duplicate_clip", "args": {"track": "número desde 0", "clip": "número desde 0"}, "info": "Duplica un clip a continuación"},
        {"cmd": "delete_clip", "args": {"track": "número desde 0", "clip": "número desde 0"}, "info": "Borra un clip"},
        {"cmd": "add_audio", "args": {"path": "ruta de un wav, mp3, flac, ogg o mogg"}, "info": "Importa un audio como pista nueva"},
        {"cmd": "undo", "args": {}, "info": "Deshace el último cambio"},
        {"cmd": "redo", "args": {}, "info": "Rehace"},
        {"cmd": "select", "args": {"track": "número, opcional", "clip": "número, opcional"}, "info": "Resalta un clip en pantalla"},
        {"cmd": "view", "args": {"zoom": "píxeles por segundo, opcional", "scroll": "segundos, opcional", "fit": "true para ver toda la canción, opcional"}, "info": "Zoom y desplazamiento de la línea de tiempo"}
    ])
}

/// Interpreta una línea de la API. Rechaza comandos y campos que no estén en `describe()`:
/// serde por sí solo deja pasar campos de más en los comandos sin parámetros.
pub fn parse_request(text: &str) -> Result<Request, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let request: Request = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    let command = value["cmd"].as_str().unwrap_or_default();
    let list = describe();
    let allowed: Vec<&str> = list
        .as_array()
        .and_then(|all| all.iter().find(|c| c["cmd"] == command))
        .and_then(|c| c["args"].as_object())
        .map(|args| args.keys().map(String::as_str).collect())
        .unwrap_or_default();
    for key in value.as_object().into_iter().flat_map(|o| o.keys()) {
        if key != "cmd" && !allowed.contains(&key.as_str()) {
            return Err(format!(
                "Campo desconocido «{key}» en «{command}»; acepta: {allowed:?}"
            ));
        }
    }
    Ok(request)
}

/// Pedido junto con el canal donde la app deja la respuesta.
pub struct Call {
    pub request: Request,
    pub reply: Sender<Value>,
}

pub struct Api {
    stop: Arc<AtomicBool>,
    pub port: u16,
}

impl Drop for Api {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl Api {
    /// Escucha solo en `127.0.0.1`. `wake` despierta la interfaz al llegar un pedido.
    pub fn start(
        port: u16,
        wake: impl Fn() + Send + Clone + 'static,
    ) -> Result<(Self, Receiver<Call>)> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
            .with_context(|| format!("No se pudo abrir el puerto {port} (¿ya está en uso?)"))?;
        listener.set_nonblocking(true)?;
        let listener_port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = channel();
        let flag = stop.clone();
        std::thread::spawn(move || {
            while !flag.load(Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let (sender, wake, flag) = (sender.clone(), wake.clone(), flag.clone());
                        std::thread::spawn(move || serve(stream, sender, wake, flag));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        });
        Ok((
            Self {
                stop,
                port: listener_port,
            },
            receiver,
        ))
    }
}

fn serve(stream: TcpStream, sender: Sender<Call>, wake: impl Fn(), stop: Arc<AtomicBool>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let mut first = true;
    while !stop.load(Relaxed) {
        let read = reader.read_line(&mut line);
        match read {
            Ok(0) => return,
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => return,
        }
        let text = std::mem::take(&mut line);
        if text.trim().is_empty() {
            continue;
        }
        let response = match parse_request(text.trim()) {
            Ok(request) => {
                let (reply, wait) = channel();
                if sender.send(Call { request, reply }).is_err() {
                    return;
                }
                wake();
                wait.recv_timeout(Duration::from_secs(3)).unwrap_or_else(
                    |_| json!({"ok": false, "error": "La ventana no respondió a tiempo"}),
                )
            }
            // Un cliente nuestro empieza con «{». Si la primera línea es otra cosa (por
            // ejemplo la petición HTTP de un navegador) se corta sin ejecutar nada.
            Err(_) if first && !text.trim_start().starts_with('{') => return,
            Err(e) => json!({"ok": false, "error": e}),
        };
        first = false;
        if writeln!(writer, "{response}").is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_presses_trigger() {
        assert_eq!(parse_midi(&[0x90, 60, 100]).unwrap().number, 60);
        assert!(
            parse_midi(&[0x90, 60, 0]).is_none(),
            "nota con velocidad 0 es soltar"
        );
        assert!(parse_midi(&[0x80, 60, 64]).is_none());
        assert!(
            parse_midi(&[0xB1, 64, 127])
                .is_some_and(|t| t.channel == 1 && t.kind == MidiKind::Controller)
        );
        assert!(parse_midi(&[0xB1, 64, 0]).is_none(), "pedal suelto");
        assert!(parse_midi(&[0xC0, 5]).is_some_and(|t| t.kind == MidiKind::Program));
        assert!(parse_midi(&[]).is_none());
    }

    #[test]
    fn unknown_commands_and_fields_are_rejected() {
        assert!(parse_request(r#"{"cmd":"play"}"#).is_ok());
        assert!(parse_request(r#"{"cmd":"mute","track":1,"on":true}"#).is_ok());
        assert!(parse_request(r#"{"cmd":"borrar_todo"}"#).is_err());
        assert!(parse_request(r#"{"cmd":"play","extra":1}"#).is_err());
        assert!(parse_request(r#"{"cmd":"mute","track":"?","on":true}"#).is_err());
    }

    #[test]
    fn serves_requests_over_tcp_and_drops_foreign_clients() {
        let (api, calls) = Api::start(0, || {}).unwrap();
        let port = api.port;
        let handle = std::thread::spawn(move || {
            let call = calls.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(matches!(call.request, Request::Play));
            call.reply.send(json!({"ok": true})).unwrap();
        });

        let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        writeln!(client, r#"{{"cmd":"play"}}"#).unwrap();
        let mut reply = String::new();
        BufReader::new(client.try_clone().unwrap())
            .read_line(&mut reply)
            .unwrap();
        assert_eq!(reply.trim(), r#"{"ok":true}"#);
        handle.join().unwrap();

        // Un JSON mal formado recibe una explicación, aunque sea la primera línea.
        let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        writeln!(client, r#"{{"cmd":"mute","track":"?","on":true}}"#).unwrap();
        let mut reply = String::new();
        BufReader::new(client).read_line(&mut reply).unwrap();
        assert!(
            reply.contains(r#""ok":false"#) && reply.contains("invalid type"),
            "{reply}"
        );

        // Una petición HTTP de un navegador se corta sin ejecutar nada.
        let mut web = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(
            web,
            "POST / HTTP/1.1\r\nHost: x\r\n\r\n{{\"cmd\":\"stop\"}}\n"
        )
        .unwrap();
        let mut answer = String::new();
        let read = BufReader::new(web).read_line(&mut answer).unwrap();
        assert_eq!(read, 0);
    }
}
