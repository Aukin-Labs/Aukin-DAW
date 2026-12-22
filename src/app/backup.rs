//! Copias de respaldo: automáticas, y la versión anterior de cada guardado.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use aukin_daw::storage;
use eframe::egui;

use super::App;
use super::config::backup_dir;

/// Cuántas copias se conservan en total.
const KEEP: usize = 30;

fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

fn file_name(title: &str, suffix: &str) -> PathBuf {
    let safe: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect();
    backup_dir().join(format!("{safe} {} {suffix}.aukin", seconds_now()))
}

/// Borra las copias más viejas.
fn prune() {
    let Ok(entries) = std::fs::read_dir(backup_dir()) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "aukin"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort();
    let excess = files.len().saturating_sub(KEEP);
    for (_, path) in files.into_iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

/// Guarda aparte lo que está a punto de sobrescribirse.
pub(super) fn before_overwrite(path: &Path) {
    if !path.is_file() || std::fs::create_dir_all(backup_dir()).is_err() {
        return;
    }
    let target = file_name(&storage::song_title(path), "(anterior)");
    if std::fs::copy(path, target).is_ok() {
        prune();
    }
}

/// Fecha de la copia automática más reciente.
fn latest_auto() -> Option<SystemTime> {
    std::fs::read_dir(backup_dir())
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with("(auto).aukin"))
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .max()
}

impl App {
    /// Copia automática en segundo plano, solo si hay cambios sin guardar.
    pub(super) fn autosave(&mut self) {
        let every = Duration::from_secs(self.settings.autosave_minutes as u64 * 60);
        if self.settings.autosave_minutes == 0
            || self.last_backup.elapsed() < every
            || self.importing
            || self.current.song.tracks.is_empty()
            || self.current.song == self.backed_up
            || self.current.song == self.saved
        {
            return;
        }
        self.last_backup = Instant::now();
        self.backed_up = self.current.song.clone();
        let (song, assets) = (self.current.song.clone(), self.current.assets.clone());
        std::thread::spawn(move || {
            if std::fs::create_dir_all(backup_dir()).is_ok()
                && storage::save_song(&file_name(&song.name, "(auto)"), &song, &assets).is_ok()
            {
                prune();
            }
        });
    }

    /// Avisa si una copia automática es más nueva que la última canción guardada.
    pub(super) fn check_recovery(&mut self) {
        let Some(backup) = latest_auto() else { return };
        let saved = self
            .settings
            .last_song
            .as_ref()
            .and_then(|p| p.metadata().ok()?.modified().ok());
        if saved.is_none_or(|saved| backup > saved) {
            self.status =
                "Hay una copia de respaldo reciente: Archivo → Abrir copia de respaldo".into();
        }
    }

    pub(super) fn open_backup(&mut self, ctx: &egui::Context) {
        if !self.may_discard() {
            return;
        }
        let dialog = self
            .file_dialog()
            .add_filter("Canción Aukin", &["aukin"])
            .set_directory(backup_dir());
        if let Some(path) = dialog.pick_file() {
            self.saved = self.current.song.clone();
            self.selected_song = None;
            self.open_song(path, ctx);
        }
    }

    /// Revisa de vez en cuando si siguen existiendo los archivos de la playlist.
    pub(super) fn refresh_missing(&mut self) {
        if self.missing_checked.elapsed() < Duration::from_secs(2)
            && self.missing_songs.len() == self.settings.setlist.len()
        {
            return;
        }
        self.missing_checked = Instant::now();
        self.missing_songs = self.settings.setlist.iter().map(|p| !p.is_file()).collect();
    }
}
