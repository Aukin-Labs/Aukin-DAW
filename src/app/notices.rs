//! Lo que se muestra encima del editor: tareas en curso y versiones nuevas.

use std::path::PathBuf;

use aukin_daw::storage;
use eframe::egui::{self, RichText, vec2};

use super::update::{self, Release};
use super::{App, Done, theme};

#[derive(Default)]
pub(super) struct Updates {
    pub release: Option<Release>,
    /// Instalador ya descargado y comprobado.
    pub setup: Option<PathBuf>,
    downloading: bool,
    /// El usuario pidió instalar ya: cerrar y volver a abrir.
    pub restart: bool,
    dismissed: bool,
}

impl App {
    /// Consulta en segundo plano; `asked` = lo pidió el usuario y quiere respuesta.
    pub(super) fn check_updates(&mut self, asked: bool, ctx: &egui::Context) {
        let (sender, ctx) = (self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = update::check().map_err(|e| format!("{e:#}"));
            let _ = sender.send(Done::Release(asked, result));
            ctx.request_repaint();
        });
    }

    pub(super) fn found_release(
        &mut self,
        asked: bool,
        result: Result<Option<Release>, String>,
        ctx: &egui::Context,
    ) {
        match result {
            Ok(Some(release)) => {
                let auto = self.settings.auto_update && update::installed();
                self.updates.release = Some(release);
                self.updates.dismissed = false;
                if auto {
                    self.download_update(ctx);
                }
            }
            Ok(None) if asked => {
                self.status = format!("Tienes la última versión ({})", update::CURRENT)
            }
            // Sin internet no se molesta a nadie.
            Err(e) if asked => self.status = format!("No se pudo consultar: {e}"),
            _ => {}
        }
    }

    fn download_update(&mut self, ctx: &egui::Context) {
        let Some(release) = self.updates.release.clone() else {
            return;
        };
        if self.updates.downloading || release.setup.is_none() || self.updates.setup.is_some() {
            return;
        }
        self.updates.downloading = true;
        let (sender, ctx) = (self.sender.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = update::download(&release).map_err(|e| format!("{e:#}"));
            let _ = sender.send(Done::Setup(result));
            ctx.request_repaint();
        });
    }

    pub(super) fn downloaded(&mut self, result: Result<PathBuf, String>, ctx: &egui::Context) {
        self.updates.downloading = false;
        match result {
            Ok(path) => {
                self.updates.setup = Some(path);
                if self.updates.restart {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Err(e) => {
                self.updates.restart = false;
                self.status = format!("No se pudo descargar la versión nueva: {e}");
            }
        }
    }

    /// Franja con la versión nueva. No aparece en vivo.
    pub(super) fn update_bar(&mut self, ui: &mut egui::Ui) {
        let Some(release) = self.updates.release.clone() else {
            return;
        };
        if self.live || self.updates.dismissed {
            return;
        }
        let installable = release.setup.is_some() && update::installed();
        egui::Panel::top("update").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Hay una versión nueva: {}", release.version))
                        .color(theme::ACCENT)
                        .strong(),
                );
                if self.updates.downloading {
                    ui.spinner();
                    ui.label("Descargando…");
                } else if self.updates.setup.is_some() && self.settings.auto_update {
                    ui.label("Se instalará al cerrar Aukin.");
                }
                if installable {
                    if ui
                        .add_enabled(
                            !self.updates.restart,
                            egui::Button::new("Instalar y reiniciar"),
                        )
                        .clicked()
                    {
                        self.updates.restart = true;
                        if self.updates.setup.is_some() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        } else {
                            self.download_update(ui.ctx());
                        }
                    }
                } else if ui.button("Descargar").clicked() {
                    update::open_page(&release.page);
                }
                if ui.button("Novedades").clicked() {
                    update::open_page(&release.page);
                }
                if ui.button("Más tarde").clicked() {
                    self.updates.dismissed = true;
                }
            });
        });
    }

    /// Indicador al centro mientras algo largo está en curso.
    pub(super) fn busy_indicator(&mut self, ctx: &egui::Context) {
        let text = match &self.wanted {
            // En vivo ya lo dice en grande.
            Some(_) if self.live => return,
            Some(path) => format!("Cargando «{}»…", storage::song_title(path)),
            None if self.importing => "Importando audio…".into(),
            None if self.processing => "Procesando audio…".into(),
            None if self.detecting => "Detectando pulsos…".into(),
            None if self.detecting_key => "Detectando la tonalidad…".into(),
            None => match &self.running_tool {
                Some(name) => format!("Ejecutando «{name}»…"),
                None => return,
            },
        };
        egui::Area::new(egui::Id::unique("busy"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(text).size(20.0));
                    });
                });
            });
    }
}
