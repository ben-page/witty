//! Optional directory input. Only the worker reads the filesystem. Dropping the dialog drops its reply.

use std::path::Path;
use std::sync::{Arc, mpsc};

use egui::{Context, Key, TextEdit, Ui};
use witty_preview::FileReader;
use witty_protocol::WirePath;

use super::{ChromeColors, NARROW, dialog_frame, text_field};

enum Answer {
    Listed(Vec<String>),
    Ready(WirePath),
    Error(String),
}

#[derive(Default)]
pub(in crate::app) struct FolderPicker {
    path: String,
    focused: bool,
    pending: Option<mpsc::Receiver<Answer>>,
    children: Option<Vec<String>>,
    problem: Option<String>,
}

impl FolderPicker {
    fn request(&mut self, ctx: &Context, files: &Arc<dyn FileReader>, browse: bool) {
        self.problem = None;
        self.children = None;
        if !Path::new(&self.path).is_absolute() || self.path.contains('\0') {
            self.problem = Some("Enter an absolute directory path.".into());
            return;
        }
        let Some(directory) = WirePath::new(&self.path[..]) else {
            self.problem = Some("The directory path is too long.".into());
            return;
        };
        let (tx, rx) = mpsc::channel();
        let files = Arc::clone(files);
        let wake = ctx.clone();
        let started = std::thread::Builder::new()
            .name("witty-folders".into())
            .spawn(move || {
                let path = Path::new(directory.as_str());
                let result = if browse {
                    files.folders(path).map(Answer::Listed)
                } else {
                    files.is_folder(path).map(|valid| {
                        if valid {
                            Answer::Ready(directory)
                        } else {
                            Answer::Error("Choose an existing directory.".into())
                        }
                    })
                };
                let _ = tx.send(result.unwrap_or_else(|err| Answer::Error(err.to_string())));
                wake.request_repaint();
            });
        match started {
            Ok(_) => self.pending = Some(rx),
            Err(err) => self.problem = Some(err.to_string()),
        }
    }

    fn browse(&mut self, ui: &mut Ui, files: &Arc<dyn FileReader>) {
        let Some(children) = &self.children else {
            return;
        };
        let path = Path::new(&self.path);
        let mut next = None;
        if let Some(parent) = path.parent()
            && ui.button("↑ Parent directory").clicked()
        {
            next = Some(parent.to_owned());
        }
        let height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical()
            .id_salt(path)
            .max_height(150.)
            .show_rows(ui, height, children.len(), |ui, rows| {
                for name in &children[rows] {
                    if ui.selectable_label(false, name).clicked() {
                        next = Some(path.join(name));
                    }
                }
            });
        if let Some(child) = next {
            self.path = child.to_string_lossy().into_owned();
            self.request(ui.ctx(), files, true);
        }
    }

    /// A confirmed directory (or a blank field). A pending check keeps the form open.
    pub(super) fn show(
        &mut self,
        ctx: &Context,
        chrome: &ChromeColors,
        text: &mut String,
        close: &mut bool,
        files: &Arc<dyn FileReader>,
        home: Option<&str>,
    ) -> Option<super::Named> {
        if dialog_frame::escape_pressed(ctx) {
            *close = true;
            return None;
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Answer::Ready(path)) => {
                    *close = true;
                    return Some(super::Named::CreateWorkspace(
                        crate::workspaces::new_workspace_name(text),
                        Some(path),
                    ));
                }
                Ok(Answer::Error(message)) => {
                    self.problem = Some(message);
                    self.pending = None;
                }
                Ok(Answer::Listed(names)) => {
                    self.children = Some(names);
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.problem = Some("Could not read this directory.".into());
                }
            }
        }
        let mut enter = false;
        let busy = self.pending.is_some();
        let body = |ui: &mut Ui| {
            ui.add_enabled_ui(!busy, |ui| {
                ui.label("Workspace name (optional)");
                let name = text_field(
                    ui,
                    chrome,
                    TextEdit::singleline(text).hint_text("Generate a name"),
                );
                if !self.focused {
                    name.request_focus();
                    self.focused = true;
                }
                ui.label("Directory (optional)");
                ui.horizontal(|ui| {
                    let path = text_field(
                        ui,
                        chrome,
                        TextEdit::singleline(&mut self.path).hint_text("Use the default folder"),
                    );
                    if path.changed() {
                        self.problem = None;
                        self.children = None;
                    }
                    enter = (name.lost_focus() || path.lost_focus())
                        && ui.input(|i| i.key_pressed(Key::Enter));
                    if ui.button("Browse…").clicked() {
                        if self.path.is_empty() {
                            home.unwrap_or("/").clone_into(&mut self.path);
                        }
                        self.request(ctx, files, true);
                    }
                });
                self.browse(ui, files);
                ui.label("Choosing a Git repository includes all its worktrees.");
            });
            if let Some(message) = &self.problem {
                ui.colored_label(chrome.error_text, message);
            }
            if busy {
                ui.spinner();
            }
        };
        let (create, cancel) = dialog_frame::dialog(ctx, NARROW, body, |ui| {
            let create = ui
                .add_enabled_ui(!busy, |ui| {
                    dialog_frame::primary_button(ui, "Create", chrome).clicked()
                })
                .inner;
            (create, ui.button("Cancel").clicked())
        });
        *close |= cancel || dialog_frame::escape_pressed(ctx);
        if !*close && self.pending.is_none() && (create || enter) {
            if self.path.is_empty() {
                *close = true;
                return Some(super::Named::CreateWorkspace(
                    crate::workspaces::new_workspace_name(text),
                    None,
                ));
            }
            self.request(ctx, files, false);
        }
        None
    }
}
