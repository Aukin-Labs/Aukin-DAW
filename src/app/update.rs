//! Versiones nuevas: se consultan en GitHub, se descarga el instalador, se comprueba su suma
//! y se ejecuta al cerrar la app. Nunca se instala con la app abierta.

use std::io::Read;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::config;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://api.github.com/repos/Aukin-Labs/Aukin-DAW/releases/latest";
/// Solo se descarga y se ejecuta lo que venga de los releases de este repositorio.
const DOWNLOADS: &str = "https://github.com/Aukin-Labs/Aukin-DAW/releases/download/";
const PAGE: &str = "https://github.com/Aukin-Labs/Aukin-DAW/releases/tag/";
const MAX_BYTES: u64 = 300 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// Página con las novedades.
    pub page: String,
    /// Instalador y su SHA-256; `None` si el release no los trae (solo se avisa).
    pub setup: Option<(String, String)>,
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.trim_start_matches('v').split('.');
    let out = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    parts.next().is_none().then_some(out)
}

/// El release de la respuesta de GitHub, si es más nuevo que `current`.
pub fn newer(answer: &Value, current: &str) -> Option<Release> {
    let tag = answer["tag_name"].as_str()?;
    if numbers(tag)? <= numbers(current)? {
        return None;
    }
    let version = tag.trim_start_matches('v').to_string();
    let name = format!("Aukin-DAW-{version}-setup.exe");
    let setup = answer["assets"].as_array().and_then(|assets| {
        let asset = assets.iter().find(|a| a["name"] == name.as_str())?;
        let url = asset["browser_download_url"].as_str()?;
        let sum = asset["digest"].as_str()?.strip_prefix("sha256:")?;
        (url.starts_with(DOWNLOADS) && sum.len() == 64).then(|| (url.into(), sum.to_lowercase()))
    });
    Some(Release {
        page: format!("{PAGE}{tag}"),
        version,
        setup,
    })
}

pub(super) fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        // El TLS de Windows, con los certificados del sistema.
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_connect(Some(std::time::Duration::from_secs(10)))
        .timeout_global(Some(std::time::Duration::from_secs(600)))
        .user_agent("Aukin-DAW")
        .build()
        .into()
}

pub fn check() -> Result<Option<Release>> {
    let mut answer = agent()
        .get(LATEST)
        .call()
        .context("sin respuesta de GitHub")?;
    let text = answer.body_mut().read_to_string()?;
    Ok(newer(&serde_json::from_str(&text)?, CURRENT))
}

pub fn download(release: &Release) -> Result<PathBuf> {
    let (url, sum) = release
        .setup
        .as_ref()
        .context("ese release no trae instalador")?;
    let folder = config::data_dir().join("updates");
    // Los instaladores anteriores ya no sirven.
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder)?;
    let mut answer = agent().get(url).call()?;
    let mut bytes = Vec::new();
    answer
        .body_mut()
        .as_reader()
        .take(MAX_BYTES)
        .read_to_end(&mut bytes)?;
    if !matches(&bytes, sum) {
        bail!("la descarga no coincide con la suma publicada");
    }
    let path = folder.join(format!("Aukin-DAW-{}-setup.exe", release.version));
    std::fs::write(&path, bytes)?;
    Ok(path)
}

fn matches(bytes: &[u8], sum: &str) -> bool {
    let found: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    found == sum
}

/// Si esta copia la puso el instalador; la portátil y las de desarrollo solo avisan.
pub fn installed() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("unins000.exe").exists()))
        .unwrap_or(false)
}

/// Otra ventana de Aukin podría tener cambios sin guardar: no se instala encima.
fn other_instances() -> bool {
    let Ok(out) = hidden("tasklist")
        .args(["/FI", "IMAGENAME eq aukin-daw.exe", "/FO", "CSV", "/NH"])
        .output()
    else {
        return true;
    };
    let me = format!("\"{}\"", std::process::id());
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .any(|line| line.starts_with("\"aukin-daw.exe\"") && !line.contains(&me))
}

fn hidden(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Lanza el instalador sin preguntas. Se llama cuando la ventana ya se cerró.
pub fn install(setup: &std::path::Path, relaunch: bool) {
    if other_instances() {
        return;
    }
    let mut command = std::process::Command::new(setup);
    command.args([
        "/SILENT",
        "/SP-",
        "/SUPPRESSMSGBOXES",
        "/NORESTART",
        "/CLOSEAPPLICATIONS",
    ]);
    if relaunch {
        command.arg("/RELAUNCH=1");
    }
    let _ = command.spawn();
}

pub fn open_page(url: &str) {
    let _ = std::process::Command::new("explorer").arg(url).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(tag: &str, url: &str) -> Value {
        let version = tag.trim_start_matches('v');
        json!({"tag_name": tag, "assets": [{
            "name": format!("Aukin-DAW-{version}-setup.exe"),
            "browser_download_url": url,
            "digest": format!("sha256:{}", "a".repeat(64)),
        }]})
    }

    #[test]
    fn only_newer_versions_are_offered() {
        let url = format!("{DOWNLOADS}v0.10.0/Aukin-DAW-0.10.0-setup.exe");
        let found = newer(&answer("v0.10.0", &url), "0.9.3").unwrap();
        assert_eq!(found.version, "0.10.0");
        assert!(found.setup.is_some());
        assert!(newer(&answer("v0.3.0", &url), "0.3.0").is_none());
        assert!(newer(&answer("v0.2.0", &url), "0.3.0").is_none());
        assert!(newer(&json!({}), "0.3.0").is_none());
    }

    #[test]
    fn installers_from_elsewhere_are_not_downloaded() {
        let found = newer(&answer("v1.0.0", "https://example.com/setup.exe"), "0.3.0").unwrap();
        assert_eq!(found.setup, None);
    }

    #[test]
    fn a_changed_download_is_rejected() {
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(matches(b"abc", sum));
        assert!(!matches(b"abd", sum));
    }
}
