//! Servidor MCP de Aukin DAW: deja que una IA vea y edite la canción que el usuario tiene abierta.
//!
//! Habla MCP por entrada y salida estándar y traduce cada herramienta a un comando de la API
//! local (`aukin-daw --control`). Las herramientas salen de `control::describe()`, la misma lista
//! que usa `aukinctl list`. No expone `open` (abrir archivos por ruta) ni `list`.
//!
//! Registro, por ejemplo en Claude Code:
//!   claude mcp add aukin -- aukin-mcp
//! Otro puerto: `aukin-mcp --port 9000` o la variable AUKIN_PORT.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::time::Duration;

use aukin_daw::control::{DEFAULT_PORT, describe};
use serde_json::{Map, Value, json};

const INSTRUCTIONS: &str = "Aukin DAW es un DAW para tocar en vivo. Estas herramientas editan la canción que el usuario \
tiene abierta y lo que haces se ve al instante en su pantalla. Empieza con `status`: da el tempo, los marcadores, las \
pistas con sus clips y la vista. Todos los números de pista, clip y marcador empiezan en 0; los marcadores van en orden \
de tiempo. Las posiciones están en segundos. Cada cambio se puede deshacer (herramienta `undo` o Ctrl+Z del usuario) y la \
barra de estado le muestra qué hiciste. En modo En vivo solo funciona el transporte (reproducir, saltar, bucle, volumen); \
las ediciones se rechazan. Si el usuario está arrastrando algo, la edición se rechaza: reintenta en un momento. \
No cambies de canción ni detengas la reproducción sin que te lo pidan: puede haber un show en curso.";

/// Comandos de la API que no se ofrecen a la IA.
const HIDDEN: [&str; 2] = ["list", "open"];

fn field_schema(name: &str, info: &str) -> Value {
    let kind = match name {
        "track" | "clip" | "index" | "to_track" | "beats_per_bar" | "count_in" | "year"
        | "capo" => "integer",
        "on" | "fit" => "boolean",
        "name" | "bus" | "path" | "scale" | "artist" | "album" | "author" | "song_key"
        | "instrument_tuning" | "lyrics" | "notes" => "string",
        "key" => "integer",
        "eq" | "compressor" | "chorus" | "delay" | "reverb" => "object",
        _ => "number",
    };
    if name == "beats" {
        return json!({"type": "array", "items": {"type": "number"}, "description": info});
    }
    json!({"type": kind, "description": info})
}

fn tools() -> Vec<Value> {
    describe()
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| !HIDDEN.contains(&c["cmd"].as_str().unwrap_or_default()))
        .map(|c| {
            let args = c["args"].as_object().cloned().unwrap_or_default();
            let properties: Map<String, Value> =
                args.iter().map(|(k, v)| (k.clone(), field_schema(k, v.as_str().unwrap_or_default()))).collect();
            let required: Vec<&String> =
                args.iter().filter(|(_, v)| !v.as_str().unwrap_or_default().contains("opcional")).map(|(k, _)| k).collect();
            json!({
                "name": c["cmd"],
                "description": c["info"],
                "inputSchema": {"type": "object", "properties": properties, "required": required, "additionalProperties": false},
            })
        })
        .collect()
}

/// Un pedido a la API local; devuelve la respuesta JSON o un texto de error.
fn ask_app(port: u16, request: &Value) -> Result<Value, String> {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(|_| {
        format!("No hay un Aukin DAW escuchando en 127.0.0.1:{port}. Pídele al usuario que lo abra con `aukin-daw --control` o que active «Control» en Preferencias.")
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(8)));
    writeln!(stream, "{request}").map_err(|e| format!("No se pudo enviar el comando: {e}"))?;
    let mut reply = String::new();
    match BufReader::new(stream).read_line(&mut reply) {
        Ok(n) if n > 0 => {
            serde_json::from_str(&reply).map_err(|e| format!("Respuesta ilegible: {e}"))
        }
        _ => Err("Aukin DAW no respondió a tiempo".into()),
    }
}

fn call_tool(port: u16, params: &Value) -> Value {
    let name = params["name"].as_str().unwrap_or_default();
    if HIDDEN.contains(&name) || !tools().iter().any(|t| t["name"] == name) {
        return tool_result(format!("La herramienta «{name}» no existe"), true);
    }
    let mut request = params["arguments"].as_object().cloned().unwrap_or_default();
    request.insert("cmd".into(), json!(name));
    match ask_app(port, &Value::Object(request)) {
        Ok(reply) => {
            let ok = reply["ok"].as_bool().unwrap_or(false);
            tool_result(
                serde_json::to_string_pretty(&reply).unwrap_or_default(),
                !ok,
            )
        }
        Err(message) => tool_result(message, true),
    }
}

fn tool_result(text: String, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

/// Respuesta a un pedido; `None` si era una notificación.
fn handle(port: u16, message: &Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    let params = &message["params"];
    let result: Result<Value, (i64, String)> = match message["method"].as_str().unwrap_or_default()
    {
        "initialize" => Ok(json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-03-26"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "aukin-daw", "version": env!("CARGO_PKG_VERSION")},
            "instructions": INSTRUCTIONS,
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => Ok(call_tool(port, params)),
        other => Err((-32601, format!("Método no soportado: {other}"))),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err((code, message)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
        }
    })
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut port = std::env::var("AUKIN_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT);
    while let Some(arg) = args.next() {
        if arg == "--port" {
            match args.next().and_then(|n| n.parse().ok()) {
                Some(number) => port = number,
                None => {
                    eprintln!("--port necesita un número");
                    std::process::exit(2);
                }
            }
        }
    }
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => handle(port, &message),
            Err(e) => Some(
                json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}}),
            ),
        };
        if let Some(reply) = reply {
            let mut out = stdout.lock();
            let _ = writeln!(out, "{reply}");
            let _ = out.flush();
        }
    }
}
