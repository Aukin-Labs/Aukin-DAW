//! Cliente de línea de comandos de la API local de Aukin DAW.
//!
//!   aukinctl play
//!   aukinctl seek seconds=12.5
//!   aukinctl mute track=1 on=true
//!   aukinctl '{"cmd":"status"}'
//!   aukinctl --port 9000 list

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::process::ExitCode;
use std::time::Duration;

use aukin_daw::control::DEFAULT_PORT;
use serde_json::{Map, Value, json};

/// `clave=valor`: números y booleanos se envían como tales, lo demás como texto.
fn value(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| json!(text))
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut port = DEFAULT_PORT;
    if let Some(i) = args.iter().position(|a| a == "--port") {
        let Some(number) = args.get(i + 1).and_then(|n| n.parse().ok()) else {
            eprintln!("--port necesita un número");
            return ExitCode::from(2);
        };
        port = number;
        args.drain(i..=i + 1);
    }
    let Some(first) = args.first() else {
        eprintln!(
            "Uso: aukinctl [--port N] <comando> [clave=valor ...]   (aukinctl list muestra los comandos)"
        );
        return ExitCode::from(2);
    };
    let request = if first.trim_start().starts_with('{') {
        first.clone()
    } else {
        let mut object = Map::new();
        object.insert("cmd".into(), json!(first));
        for pair in &args[1..] {
            let Some((key, text)) = pair.split_once('=') else {
                eprintln!("Argumento «{pair}»: usa clave=valor");
                return ExitCode::from(2);
            };
            object.insert(key.into(), value(text));
        }
        Value::Object(object).to_string()
    };

    let Ok(mut stream) = TcpStream::connect((Ipv4Addr::LOCALHOST, port)) else {
        eprintln!("No hay un Aukin DAW escuchando en 127.0.0.1:{port}.");
        eprintln!("Arráncalo con:  aukin-daw --control   (o activa «Control» en Preferencias)");
        return ExitCode::FAILURE;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    if writeln!(stream, "{request}").is_err() {
        eprintln!("No se pudo enviar el comando");
        return ExitCode::FAILURE;
    }
    let mut reply = String::new();
    match BufReader::new(stream).read_line(&mut reply) {
        Ok(n) if n > 0 => {
            print!("{reply}");
            let ok = serde_json::from_str::<Value>(&reply)
                .ok()
                .and_then(|v| v["ok"].as_bool())
                .unwrap_or(false);
            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        _ => {
            eprintln!("Sin respuesta: la conexión se cerró o tardó demasiado");
            ExitCode::FAILURE
        }
    }
}
