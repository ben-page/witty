//! The global workspace manager. `rows` joins the saved folders to the server's current
//! workspace list. Only an explicit add or rescan asks the background worker to walk a tree.

mod rows;
#[cfg(test)]
mod tests;

use crossbeam_channel::{Receiver, TryRecvError, bounded};
use egui::{Button, Context, ScrollArea, Ui};
use std::sync::Arc;
use witty_core::{CatalogPort, CatalogRequest, WorkspaceCatalog};
use witty_preview::FileReader;
use witty_protocol::{WirePath, WorkspaceId, WorkspaceSummary};

use super::dialog_frame;
use super::name_dialog::FolderPicker;
use super::{ClientApp, Dialog};
use crate::chrome::ChromeColors;
use crate::command::Command;

#[derive(Clone, Copy)]
enum Add {
    Folder,
    Root,
}

enum Pick {
    Stay,
    Close,
    Add(Add),
    Edit(CatalogRequest),
    Open(String),
    Create(WirePath),
    Switch(WorkspaceId),
}

#[derive(Default)]
pub(super) struct Manager {
    snapshot: WorkspaceCatalog,
    rows: rows::Rows,
    adding: Option<Add>,
    picker: FolderPicker,
    pending: Option<Receiver<Result<WorkspaceCatalog, String>>>,
    message: Option<String>,
}

impl Manager {
    pub(super) fn refresh(&mut self, live: &[WorkspaceSummary]) {
        self.rows.refresh(live, &self.snapshot);
    }

    fn busy(&self) -> bool {
        self.pending.is_some() || self.picker.busy()
    }

    fn request(&mut self, ctx: &Context, port: &CatalogPort, request: CatalogRequest) {
        let (tx, rx) = bounded(1);
        let port = Arc::clone(port);
        let wake = ctx.clone();
        self.message = None;
        let started = std::thread::Builder::new()
            .name("witty-workspaces".into())
            .spawn(move || {
                let _ = tx.send(port(request).map_err(|error| error.to_string()));
                wake.request_repaint();
            });
        ctx.request_repaint();
        match started {
            Ok(_) => self.pending = Some(rx),
            Err(error) => self.message = Some(error.to_string()),
        }
    }

    fn poll(&mut self, live: &[WorkspaceSummary]) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.message = Some("Workspace manager stopped.".into());
            }
            Ok(Err(error)) => self.message = Some(error),
            Ok(Ok(mut snapshot)) => {
                self.message = snapshot.warning.take();
                self.snapshot = snapshot;
                self.adding = None;
                self.picker = FolderPicker::default();
                self.refresh(live);
            }
        }
        self.pending = None;
    }

    fn show(
        &mut self,
        ctx: &Context,
        chrome: &ChromeColors,
        files: &Arc<dyn FileReader>,
        home: Option<&str>,
        current: Option<WorkspaceId>,
    ) -> Pick {
        let escape = dialog_frame::escape_pressed(ctx) && !egui::Popup::is_any_open(ctx);
        if !escape && let Some(path) = self.picker.poll() {
            return match self.adding {
                Some(Add::Folder) => Pick::Edit(CatalogRequest::AddFolder(path.into_string())),
                Some(Add::Root) => Pick::Edit(CatalogRequest::AddRoot(path.into_string())),
                None => Pick::Create(path),
            };
        }
        let mut pick = Pick::Stay;
        let busy = self.busy();
        let mut enter = false;
        let body = |ui: &mut Ui| {
            ui.set_min_width(ui.available_width());
            ui.heading("Workspace Manager");
            ui.add_space(6.);
            ui.add_enabled_ui(!busy, |ui| {
                if let Some(kind) = self.adding {
                    ui.label(match kind {
                        Add::Folder => "Choose any folder to save as a workspace.",
                        Add::Root => "Scan this folder and its subfolders for Git workspaces once.",
                    });
                    enter = self
                        .picker
                        .input(ui, chrome, files, home, "Absolute directory path");
                } else {
                    ui.horizontal_wrapped(|ui| {
                        if dialog_frame::primary_button(ui, "Add workspace…", chrome).clicked() {
                            pick = Pick::Add(Add::Folder);
                        }
                        if ui.button("Add scan root…").clicked() {
                            pick = Pick::Add(Add::Root);
                        }
                    });
                    ui.add_space(8.);
                    self.rows.show(ui, chrome, current, &mut pick);
                    ui.add_space(14.);
                    roots(ui, &self.snapshot.roots, &mut pick);
                }
            });
            if busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Updating workspaces…");
                });
            }
            if let Some(problem) = self.picker.problem().or(self.message.as_deref()) {
                ui.colored_label(chrome.error_text, problem);
            }
        };
        let adding = self.adding;
        let editing = adding.is_some();
        let (close, submit) = dialog_frame::dialog(ctx, 760., body, |ui| {
            let close = ui.button(if editing { "Back" } else { "Close" }).clicked();
            let submit = adding.is_some_and(|kind| {
                let label = match kind {
                    Add::Folder => "Add",
                    Add::Root => "Add and scan",
                };
                ui.add_enabled_ui(!busy, |ui| dialog_frame::primary_button(ui, label, chrome))
                    .inner
                    .clicked()
            });
            (close, submit)
        });
        if close || escape {
            if editing {
                self.adding = None;
                self.picker = FolderPicker::default();
                self.message = None;
                return Pick::Stay;
            }
            return Pick::Close;
        }
        if (submit || enter) && !self.busy() {
            self.picker.check(ctx, files, None);
        }
        pick
    }
}

fn roots(ui: &mut Ui, roots: &[String], pick: &mut Pick) {
    ui.horizontal_wrapped(|ui| {
        ui.strong("Scan roots");
        if !roots.is_empty() && ui.button("Rescan all").clicked() {
            *pick = Pick::Edit(CatalogRequest::Rescan(None));
        }
    });
    if roots.is_empty() {
        ui.weak("Add a scan root to find Git workspaces in its subfolders.");
        return;
    }
    ScrollArea::vertical()
        .id_salt("roots")
        .max_height(100.)
        .show(ui, |ui| {
            for path in roots {
                ui.push_id(path, |ui| {
                    ui.horizontal(|ui| {
                        let mut menu = |ui: &mut Ui| {
                            if ui.button("Rescan directory").clicked() {
                                *pick = Pick::Edit(CatalogRequest::Rescan(Some(path.clone())));
                                ui.close();
                            }
                            if ui
                                .button("Remove scan root")
                                .on_hover_text(
                                    "Forget this scan. Direct entries and other roots stay.",
                                )
                                .clicked()
                            {
                                *pick = Pick::Edit(CatalogRequest::RemoveRoot(path.clone()));
                                ui.close();
                            }
                        };
                        ui.menu_button("…", &mut menu);
                        let row = ui
                            .add(Button::selectable(false, path).truncate())
                            .on_hover_text(path);
                        row.context_menu(menu);
                    });
                });
            }
        });
}

impl ClientApp {
    pub(super) fn open_workspace_manager(&mut self) {
        if self.dialog.is_open() {
            return;
        }
        let mut manager = Manager::default();
        manager.refresh(&self.workspaces.list);
        manager.request(&self.ctx, &self.catalog, CatalogRequest::Load);
        self.open_dialog(Dialog::WorkspaceManager(Box::new(manager)));
    }

    pub(super) fn show_workspace_manager(&mut self) {
        let Some(Dialog::WorkspaceManager(manager)) = self.dialog.as_mut() else {
            return;
        };
        manager.poll(&self.workspaces.list);
        let current = self.mirror.workspace().map(|w| w.id);
        match manager.show(
            &self.ctx,
            &self.chrome,
            &self.files,
            self.profiles.home.as_deref(),
            current,
        ) {
            Pick::Stay => {}
            Pick::Close => self.close_dialog(),
            Pick::Add(kind) => {
                manager.adding = Some(kind);
                manager.picker = FolderPicker::default();
                manager.message = None;
            }
            Pick::Edit(request) => manager.request(&self.ctx, &self.catalog, request),
            Pick::Open(path) => manager.picker.check(&self.ctx, &self.files, Some(path)),
            Pick::Create(path) => {
                self.close_answered_dialog();
                self.close_overlay(true);
                if let Some(ws) = self
                    .workspaces
                    .list
                    .iter()
                    .find(|ws| ws.directory.as_ref() == Some(&path))
                {
                    self.open_managed_workspace(ws.id);
                } else {
                    self.create_in_folder(None, path);
                }
            }
            Pick::Switch(id) => {
                self.close_answered_dialog();
                self.close_overlay(true);
                self.open_managed_workspace(id);
            }
        }
    }

    fn open_managed_workspace(&mut self, id: WorkspaceId) {
        if !self.has_workspace()
            && self
                .workspaces
                .switcher
                .iter()
                .any(|ws| ws.id == id && !ws.elsewhere)
        {
            self.attach_here(witty_protocol::AttachTo::Workspace(id));
        } else {
            self.run(Command::OpenWorkspace(id));
        }
    }
}
