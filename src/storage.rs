//! Formatos compartibles. Ambos son ZIP:
//! - `.aukin`: `song.json` + los audios originales en `audio/<id>`.
//! - `.aukinset`: `set.json` + las canciones en `songs/<n>.aukin`.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::media::Asset;
use crate::model::{FORMAT_VERSION, Song};

#[derive(Serialize, Deserialize)]
struct SetManifest {
    version: u32,
    /// Nombres visibles, en orden. La canción i está en `songs/<i>.aukin`.
    songs: Vec<String>,
}

fn options() -> SimpleFileOptions {
    // Sin comprimir: MP3 no se reduce y así abrir es casi instantáneo.
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .large_file(true)
}

/// Escribe en un temporal y renombra, para no dejar un archivo a medias.
fn write_atomically(
    path: &Path,
    write: impl FnOnce(&mut ZipWriter<File>) -> Result<()>,
) -> Result<()> {
    let temp = path.with_extension("tmp");
    let result = (|| {
        let mut zip = ZipWriter::new(File::create(&temp)?);
        write(&mut zip)?;
        zip.finish()?.sync_all()?;
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn read_entry<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> Result<Vec<u8>> {
    let mut entry = zip
        .by_name(name)
        .with_context(|| format!("falta {name} en el archivo"))?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub fn save_song(path: &Path, song: &Song, assets: &HashMap<u32, Asset>) -> Result<()> {
    write_atomically(path, |zip| {
        // Solo se guardan los audios que algún clip usa.
        let mut song = song.clone();
        let used: Vec<u32> = song
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| c.asset))
            .collect();
        song.assets.retain(|a| used.contains(&a.id));

        zip.start_file("song.json", options())?;
        zip.write_all(&serde_json::to_vec_pretty(&song)?)?;
        for info in &song.assets {
            let asset = assets
                .get(&info.id)
                .with_context(|| format!("falta el audio {}", info.file_name))?;
            zip.start_file(format!("audio/{}", info.id), options())?;
            zip.write_all(&asset.bytes)?;
        }
        Ok(())
    })
}

pub fn load_song(path: &Path, rate: u32) -> Result<(Song, HashMap<u32, Asset>)> {
    let mut zip = ZipArchive::new(
        File::open(path).with_context(|| format!("No se pudo abrir {}", path.display()))?,
    )?;
    let song: Song = serde_json::from_slice(&read_entry(&mut zip, "song.json")?)?;
    if song.version > FORMAT_VERSION {
        bail!("La canción se creó con una versión más nueva de Aukin DAW");
    }
    let mut assets = HashMap::new();
    for info in &song.assets {
        let bytes = Arc::new(read_entry(&mut zip, &format!("audio/{}", info.id))?);
        assets.insert(info.id, Asset::load(bytes, &info.file_name, rate)?);
    }
    Ok((song, assets))
}

pub fn export_set(path: &Path, songs: &[PathBuf]) -> Result<()> {
    write_atomically(path, |zip| {
        let manifest = SetManifest {
            version: FORMAT_VERSION,
            songs: songs.iter().map(|p| song_title(p)).collect(),
        };
        zip.start_file("set.json", options())?;
        zip.write_all(&serde_json::to_vec_pretty(&manifest)?)?;
        for (i, song) in songs.iter().enumerate() {
            zip.start_file(format!("songs/{i}.aukin"), options())?;
            let mut file =
                File::open(song).with_context(|| format!("No se encontró {}", song.display()))?;
            std::io::copy(&mut file, zip)?;
        }
        Ok(())
    })
}

/// Extrae las canciones a `folder` y devuelve sus rutas en orden.
pub fn import_set(path: &Path, folder: &Path) -> Result<Vec<PathBuf>> {
    let mut zip = ZipArchive::new(File::open(path)?)?;
    let manifest: SetManifest = serde_json::from_slice(&read_entry(&mut zip, "set.json")?)?;
    if manifest.version > FORMAT_VERSION {
        bail!("La playlist se creó con una versión más nueva de Aukin DAW");
    }
    fs::create_dir_all(folder)?;
    let mut paths = Vec::new();
    for (i, title) in manifest.songs.iter().enumerate() {
        // El nombre viene de un archivo ajeno: se limpia antes de usarlo como ruta.
        let safe: String = title
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || " -_()".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .take(80)
            .collect();
        let target = folder.join(format!("{:02} {safe}.aukin", i + 1));
        let mut entry = zip.by_name(&format!("songs/{i}.aukin"))?;
        std::io::copy(&mut entry, &mut File::create(&target)?)?;
        paths.push(target);
    }
    Ok(paths)
}

pub fn song_title(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}
