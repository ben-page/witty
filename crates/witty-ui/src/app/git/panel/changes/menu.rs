//! Context commands take fresh status handles in snapshot order, including both panes.
use super::{Action, List, Ui, detail, stage, write};
use crate::hover::Hover as _;
use witty_core::git::MAX_FILES;
use witty_protocol::{
    WireVec,
    write::{
        local::{Ignore, Request},
        recovery::Source,
    },
};

type Rows = WireVec<u32, MAX_FILES>;

impl List<'_, '_> {
    pub(super) fn menu(&mut self, ui: &mut Ui, row: u32, staged: bool) -> Option<Action> {
        let cx = self.cx;
        let path = cx.data.files[row as usize].path.as_str();
        let multiple = self.selection.multiple(staged, path);
        if cx.data.files[row as usize].is_untracked_directory() {
            if !self.state.active()
                && let Some(intent) = self.state.file(ui, cx, row, staged)
            {
                return Some(intent.into());
            }
        } else if let Some(action) = self.file_commands(ui, row, staged, multiple) {
            return Some(action);
        }
        ui.separator();
        let labels = if multiple {
            ["Copy relative paths", "Copy full paths"]
        } else {
            ["Copy relative path", "Copy full path"]
        };
        for (full, label) in [false, true].into_iter().zip(labels) {
            if crate::app::git::context::copy_button(ui, label, full) {
                self.copy_paths(ui, path, staged, multiple, full);
            }
        }
        None
    }

    fn file_commands(
        &mut self,
        ui: &mut Ui,
        row: u32,
        staged: bool,
        multiple: bool,
    ) -> Option<Action> {
        let cx = self.cx;
        if !multiple && let Some(action) = detail::working(ui, cx.data, cx.generation, row, None) {
            return Some(action);
        }
        if !self.state.active()
            && ui
                .button("Show in file manager")
                .hover_text("Open the clicked file’s containing folder")
                .clicked()
        {
            return Some(write::Intent::Local(Request::Folder(row)).into());
        }
        ui.separator();
        if let Some(intent) = self.selection.file_actions(ui, self.state, cx, row, staged) {
            return Some(intent.into());
        }
        if !multiple && !self.state.active() && !cx.data.files[row as usize].conflict {
            ui.separator();
            if let Some(intent) = stage::State::bulk(ui, cx, staged) {
                return Some(intent.into());
            }
        }
        if !self.state.active()
            && !cx.data.files[row as usize].conflict
            && let Some(action) = self.tools(ui, row, staged, multiple)
        {
            return Some(action);
        }
        None
    }

    pub(super) fn copy_paths(&self, ui: &Ui, path: &str, staged: bool, multiple: bool, full: bool) {
        let cx = self.cx;
        let format_path = |p: &str| {
            if full {
                format!("{}/{}", cx.data.root.trim_end_matches('/'), p)
            } else {
                p.to_owned()
            }
        };
        let text = if multiple {
            self.order
                .iter()
                .map(|&r| cx.data.files[r as usize].path.as_str())
                .filter(|p| self.selection.includes(staged, p))
                .map(format_path)
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            format_path(path)
        };
        ui.ctx().copy_text(text);
    }

    fn selected_rows(&self, row: u32, staged: bool, multiple: bool) -> Option<Rows> {
        if !multiple {
            return Some([row].into());
        }
        let rows = (0u32..)
            .zip(&self.cx.data.files)
            .filter_map(|(i, f)| self.selection.includes(staged, &f.path).then_some(i))
            .collect::<Vec<_>>();
        WireVec::try_new(rows).ok()
    }

    fn tools(&mut self, ui: &mut Ui, row: u32, staged: bool, multiple: bool) -> Option<Action> {
        let cx = self.cx;
        let rows = self.selected_rows(row, staged, multiple)?;
        let count = rows.len();
        let noun = if count == 1 { "file" } else { "files" };
        let available = !self.state.local.dirty();
        if !staged {
            ui.separator();
            let mut kind = None;
            ui.add_enabled_ui(available, |ui| {
                ui.menu_button("Ignore", |ui| {
                    let paths = || {
                        rows.iter()
                            .map(|&i| std::path::Path::new(cx.data.files[i as usize].path.as_str()))
                    };
                    if ui.button("Exact paths…").clicked() {
                        kind = Some(Ignore::Paths);
                    }
                    if paths().all(|p| p.components().count() > 1)
                        && ui.button("Containing folders…").clicked()
                    {
                        kind = Some(Ignore::Folders);
                    }
                    if paths().all(|p| p.extension().is_some_and(|s| !s.is_empty()))
                        && ui.button("File extensions…").clicked()
                    {
                        kind = Some(Ignore::Extensions);
                    }
                })
            });
            if let Some(kind) = kind {
                return Some(write::Intent::Local(Request::Ignore { rows, kind }).into());
            }
        }
        ui.separator();
        if ui
            .add_enabled(
                cx.data.ongoing.is_none() && cx.data.head.is_some(),
                egui::Button::new(format!("Stash {count} {noun}…")),
            )
            .disabled_hover_text(
                "Finish the current operation and create a first commit before stashing.",
            )
            .clicked()
        {
            self.state.manage.stash_files(cx, &rows);
            ui.close();
        }
        if ui.button("Save as patch…").clicked() {
            self.state
                .recovery
                .export(cx, Source::Files { rows, staged });
            ui.close();
        }
        None
    }
}
