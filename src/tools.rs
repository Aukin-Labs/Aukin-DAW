//! Herramientas externas («plugins»): una carpeta con un `tool.json` que dice qué programa
//! ejecutar sobre un audio. Corren en un proceso aparte: si fallan, Aukin sigue en pie.
//!
//! Solo se leen de la carpeta de herramientas del usuario, nunca de una canción ni de una playlist:
//! una herramienta es un programa con los permisos de quien la instaló.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::media::wav_float;

/// Más que esto se da por colgada.
const TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Programa y argumentos. `{input}`, `{output}` y `{id de un parámetro}` se sustituyen.
    pub command: Vec<String>,
    #[serde(default)]
    pub params: Vec<Param>,
}

/// Un control que la app muestra antes de ejecutar.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Param {
    pub id: String,
    pub label: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub folder: PathBuf,
    pub manifest: Manifest,
}

fn load(folder: &Path) -> Result<Tool> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(folder.join("tool.json"))?)?;
    if manifest.command.is_empty() {
        bail!("«command» está vacío");
    }
    if !manifest.command.iter().any(|a| a.contains("{output}")) {
        bail!("«command» no usa {{output}}");
    }
    let bad = |p: &Param| !(p.min <= p.default && p.default <= p.max);
    if let Some(param) = manifest.params.iter().find(|p| bad(p)) {
        bail!("el parámetro «{}» tiene un rango imposible", param.id);
    }
    Ok(Tool {
        folder: folder.to_path_buf(),
        manifest,
    })
}

/// Las herramientas de `folder`, por nombre, y los errores de las que no se pudieron leer.
pub fn discover(folder: &Path) -> (Vec<Tool>, Vec<String>) {
    let mut tools = Vec::new();
    let mut errors = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if !path.join("tool.json").is_file() {
            continue;
        }
        match load(&path) {
            Ok(tool) => tools.push(tool),
            Err(e) => errors.push(format!("{}: {e:#}", path.display())),
        }
    }
    tools.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
    (tools, errors)
}

/// Sustituye los huecos de un argumento en una sola pasada.
fn fill(argument: &str, values: &HashMap<&str, String>) -> String {
    let mut out = String::new();
    let mut rest = argument;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let found = rest
            .find('}')
            .and_then(|end| Some((end, values.get(&rest[1..end])?)));
        match found {
            Some((end, value)) => {
                out.push_str(value);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Ejecuta la herramienta sobre el audio y devuelve el WAV que escribió.
pub fn run(
    tool: &Tool,
    frames: &[[f32; 2]],
    rate: u32,
    params: &HashMap<String, f64>,
) -> Result<Vec<u8>> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let work = std::env::temp_dir().join(format!("aukin-tool-{}-{stamp}", std::process::id()));
    fs::create_dir(&work).context("no se pudo crear la carpeta temporal")?;
    let result = run_in(tool, &work, frames, rate, params);
    let _ = fs::remove_dir_all(&work);
    result
}

fn run_in(
    tool: &Tool,
    work: &Path,
    frames: &[[f32; 2]],
    rate: u32,
    params: &HashMap<String, f64>,
) -> Result<Vec<u8>> {
    let (input, output, log) = (
        work.join("input.wav"),
        work.join("output.wav"),
        work.join("error.txt"),
    );
    fs::write(&input, wav_float(frames, rate))?;
    let mut values: HashMap<&str, String> = tool
        .manifest
        .params
        .iter()
        .map(|p| {
            let value = params.get(&p.id).copied().unwrap_or(p.default);
            (p.id.as_str(), value.clamp(p.min, p.max).to_string())
        })
        .collect();
    values.insert("input", input.to_string_lossy().into_owned());
    values.insert("output", output.to_string_lossy().into_owned());

    let program = &tool.manifest.command[0];
    // Un programa que viene en la carpeta de la herramienta gana al del sistema.
    let local = tool.folder.join(program);
    let mut command = if local.is_file() {
        Command::new(local)
    } else {
        Command::new(program)
    };
    command
        .args(tool.manifest.command[1..].iter().map(|a| fill(a, &values)))
        .current_dir(&tool.folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log)?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("no se pudo ejecutar «{program}»; ¿está instalado?"))?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            bail!("tardó más de {} minutos", TIMEOUT.as_secs() / 60);
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !status.success() {
        let text = fs::read(&log).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        let last = text.lines().rev().find(|l| !l.trim().is_empty());
        bail!(
            "terminó con error: {}",
            last.unwrap_or("sin mensaje").trim()
        );
    }
    fs::read(&output).context("no escribió el archivo de salida")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_replaced_once() {
        let values = HashMap::from([("input", "a {output}.wav".to_string()), ("n", "2".into())]);
        assert_eq!(fill("-i={input}", &values), "-i=a {output}.wav");
        assert_eq!(fill("{n}{n} {otro} {", &values), "22 {otro} {");
    }

    #[cfg(windows)]
    #[test]
    fn runs_a_tool_from_its_folder() {
        let root = std::env::temp_dir().join(format!("aukin-tools-test-{}", std::process::id()));
        let folder = root.join("copiar");
        fs::create_dir_all(&folder).unwrap();
        let manifest = r#"{"name":"Copiar","command":["cmd","/C","copy","{input}","{output}"]}"#;
        fs::write(folder.join("tool.json"), manifest).unwrap();
        fs::create_dir_all(root.join("rota")).unwrap();
        fs::write(
            root.join("rota/tool.json"),
            r#"{"name":"Rota","command":[]}"#,
        )
        .unwrap();

        let (found, errors) = discover(&root);
        assert_eq!((found.len(), errors.len()), (1, 1));
        let frames = [[0.5f32, -0.25]; 100];
        let out = run(&found[0], &frames, 48_000, &HashMap::new()).unwrap();
        assert_eq!(out, wav_float(&frames, 48_000));
        fs::remove_dir_all(root).unwrap();
    }
}
