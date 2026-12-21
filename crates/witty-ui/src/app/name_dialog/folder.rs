//! Optional directory input. Only the worker reads the filesystem. Dropping the dialog drops its reply.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use egui::{Context, Key, TextEdit, Ui};
use witty_preview::FileReader;
use witty_protocol::WirePath;

use super::{ChromeColors, NARROW, dialog_frame, text_field};
use crate::home_path::{expand, shorten};

enum Answer {
    Listed(PathBuf, Vec<String>),
    Ready(WirePath),
    Error(String),
}

#[derive(Default)]
pub(in crate::app) struct FolderPicker {
    path: String,
    focused: bool,
    pending: Option<mpsc::Receiver<Answer>>,
    children: Option<(PathBuf, Vec<String>)>,
    problem: Option<String>,
}

impl FolderPicker {
    fn request(
        &mut self,
        ctx: &Context,
        files: &Arc<dyn FileReader>,
        browse: bool,
        home: Option<&str>,
    ) {
        self.problem = None;
        let path = expand(&self.path, home);
        if !Path::new(path.as_ref()).is_absolute() || path.contains('\0') {
            self.problem = Some("Enter an absolute directory path.".into());
            return;
        }
        let Some(directory) = WirePath::new(path) else {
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
                    files
                        .folders(path)
                        .map(|names| Answer::Listed(path.to_owned(), names))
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

    fn browse(&mut self, ui: &mut Ui, files: &Arc<dyn FileReader>, home: Option<&str>) {
        let Some((path, children)) = &self.children else {
            return;
        };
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
            self.list(ui.ctx(), files, &child, false, home);
        }
    }

    pub(in crate::app) fn poll(&mut self) -> Option<WirePath> {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Answer::Ready(path)) => {
                    self.pending = None;
                    return Some(path);
                }
                Ok(Answer::Error(message)) => {
                    self.problem = Some(message);
                    self.pending = None;
                }
                Ok(Answer::Listed(path, names)) => {
                    self.children = Some((path, names));
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.problem = Some("Could not read this directory.".into());
                }
            }
        }
        None
    }

    pub(in crate::app) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(in crate::app) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub(in crate::app) fn check(
        &mut self,
        ctx: &Context,
        files: &Arc<dyn FileReader>,
        saved: Option<String>,
        home: Option<&str>,
    ) {
        if let Some(path) = saved {
            self.path = path;
        }
        self.request(ctx, files, false, home);
    }

    /// List one level for the manager. Leave the initial field blank so opening
    /// a picker never makes the home directory the default scan target.
    pub(in crate::app) fn list(
        &mut self,
        ctx: &Context,
        files: &Arc<dyn FileReader>,
        path: &Path,
        initial: bool,
        home: Option<&str>,
    ) {
        self.path = shorten(&path.to_string_lossy(), home).into_owned();
        self.request(ctx, files, true, home);
        if initial {
            self.path.clear();
        }
    }

    pub(in crate::app) fn listing(&self) -> Option<(&Path, &[String])> {
        self.children
            .as_ref()
            .map(|(path, names)| (path.as_path(), names.as_slice()))
    }

    pub(in crate::app) fn empty(&self) -> bool {
        self.path.is_empty()
    }

    /// Browse or type a path. Return the text field response.
    pub(in crate::app) fn path_field(
        &mut self,
        ui: &mut Ui,
        chrome: &ChromeColors,
        files: &Arc<dyn FileReader>,
        home: Option<&str>,
        hint: &str,
    ) -> egui::Response {
        ui.horizontal(|ui| {
            let path = text_field(
                ui,
                chrome,
                TextEdit::singleline(&mut self.path)
                    .hint_text(hint)
                    .desired_width((ui.available_width() - 100.).max(60.)),
            );
            if !self.focused && ui.is_enabled() {
                path.request_focus();
                self.focused = true;
            }
            if path.changed() {
                self.problem = None;
            }
            if ui.button("Browse…").clicked() {
                if self.path.is_empty() {
                    self.path = shorten(home.unwrap_or("/"), home).into_owned();
                }
                self.request(ui.ctx(), files, true, home);
            }
            path
        })
        .inner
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
        if let Some(path) = self.poll() {
            *close = true;
            return Some(super::Named::CreateWorkspace(
                crate::workspaces::new_workspace_name(text),
                Some(path),
            ));
        }
        let mut enter = false;
        let busy = self.pending.is_some();
        let body = |ui: &mut Ui| {
            ui.add_enabled_ui(!busy, |ui| {
                ui.heading("New workspace");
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
                let path = self.path_field(ui, chrome, files, home, "Use the default folder");
                if path.changed() {
                    self.children = None;
                }
                self.browse(ui, files, home);
                enter = (path.lost_focus() || name.lost_focus())
                    && ui.input(|i| i.key_pressed(Key::Enter));
                ui.weak("Choosing a Git repository includes all its worktrees.");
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
            self.request(ctx, files, false, home);
        }
        None
    }
}
