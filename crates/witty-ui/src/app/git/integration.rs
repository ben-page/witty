//! Ongoing operations and worktree-local resolver. `picker` orders commits,
//! `editor` labels the three stages, `blocks` finds editable conflicts and
//! `page` bounds text layout. `tests` exercises recovery and both layouts.

use super::write::{Context, Intent};
use egui::{Modal, ScrollArea, Ui};
use witty_protocol::review::{Oid, PathKey};
use witty_protocol::write::integration::{Action, Details, Kind, Request, Resolution};

mod blocks;
mod editor;
mod page;
mod picker;
#[cfg(test)]
mod tests;
use editor::Editor;
use picker::Picker;

fn short(id: &Oid) -> &str {
    id.get(..10).unwrap_or(id)
}

struct Saved {
    label: String,
    text: String,
}

#[derive(Default)]
pub(super) struct State {
    open: bool,
    editor: Option<Editor>,
    picker: Option<Picker>,
    draft: Option<Saved>,
    discard: bool,
}

impl State {
    pub(super) fn pick(&mut self, mode: witty_protocol::write::integration::Mode, at: &Oid) {
        self.picker = Some(Picker::new(mode, Some(at)));
        self.open = true;
    }

    pub(super) fn cherry_pick(&mut self, targets: Vec<Oid>) {
        let mut picker = Picker::new(witty_protocol::write::integration::Mode::CherryPick, None);
        picker.targets = targets;
        self.picker = Some(picker);
        self.open = true;
    }

    pub(super) fn operation(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        if cx.data.bare {
            return None;
        }
        if self.dirty() {
            if ui.button("Resume edited result…").clicked() {
                self.open = true;
            }
            return None;
        }
        let state = cx.data.ongoing.as_ref()?;
        let mut result = None;
        ui.horizontal_wrapped(|ui| {
            let count = cx.data.files.iter().filter(|f| f.conflict).count();
            if count > 0 {
                ui.colored_label(
                    cx.c.warn_text,
                    format!(
                        "{count} {}",
                        if count == 1 { "conflict" } else { "conflicts" }
                    ),
                );
            }
            if let Some(id) = &state.target {
                ui.monospace(short(id)).on_hover_text(id.as_str());
            }
            if state.kind == Kind::Stash {
                ui.label("These changes match a saved stash.");
            }
            let selected = match cx.selected {
                Some(witty_protocol::GitQuery::File { row, .. })
                    if cx.data.files.get(row as usize).is_some_and(|f| f.conflict) =>
                {
                    Some(row)
                }
                _ => None,
            };
            if let Some(row) = selected.or_else(|| {
                cx.data
                    .files
                    .iter()
                    .position(|f| f.conflict)
                    .and_then(|i| u32::try_from(i).ok())
            }) {
                result = self.conflict(ui, cx, row);
            }
            if state.kind == Kind::Squash
                && !state.unresolved
                && ui.button("Commit staged changes…").clicked()
            {
                result = Some(Intent::Compose);
            }
            for (action, name) in [
                (Action::Continue, "Continue…"),
                (Action::Skip, "Skip…"),
                (Action::Abort, "Abort…"),
            ] {
                if state.permits(action) && ui.button(name).clicked() {
                    result = Some(Intent::Integration(Request::Transition(action)));
                }
            }
        });
        result
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        if !self.open {
            return None;
        }
        let area = ui.ctx().content_rect();
        let max = if self.editor.is_some() { 1100.0 } else { 680.0 };
        let mut close = false;
        let response =
            Modal::new(ui.scope_id().with(("git-integrate", cx.tab))).show(ui.ctx(), |ui| {
                ui.set_max_height((area.height() - 56.0).max(70.0));
                ui.set_width((area.width() - 48.0).clamp(100.0, max));
                ui.horizontal_wrapped(|ui| {
                    let label = if self.dirty() {
                        "Close and keep edits"
                    } else {
                        "Close"
                    };
                    if ui.button(label).clicked() {
                        close = true;
                    }
                    if self.dirty() && ui.button("Discard edits…").clicked() {
                        self.discard = true;
                    }
                });
                if self.discard {
                    ui.colored_label(cx.c.warn_text, "Permanently discard this unsaved result?");
                    ui.horizontal(|ui| {
                        if ui.button("Discard unsaved result").clicked() {
                            self.draft = None;
                            self.editor = None;
                            close = true;
                        }
                        if ui.button("Keep editing").clicked() {
                            self.discard = false;
                        }
                    });
                    return None;
                }
                ScrollArea::vertical()
                    .max_height((area.height() - 110.0).max(60.0))
                    .auto_shrink([false, true])
                    .show(ui, |ui| self.content(ui, cx))
                    .inner
            });
        if close || response.should_close() {
            self.reset();
            ui.ctx().request_repaint();
            return None;
        }
        response.inner.map(Intent::Integration)
    }

    fn content(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Request> {
        if let Some(picker) = &mut self.picker {
            return picker.show(ui, cx);
        }
        ui.heading("Resolve conflict");
        if let Some(saved) = &self.draft {
            ui.colored_label(
                cx.c.warn_text,
                "An unsaved result is retained. Review the latest file before reusing it.",
            );
            ui.strong(&saved.label);
            if ui.button("Copy my edits").clicked() {
                ui.ctx().copy_text(saved.text.clone());
            }
            if let Some(editor) = &mut self.editor {
                if editor.data.label.as_str() == saved.label
                    && matches!(
                        editor.data.working,
                        witty_protocol::write::integration::Body::Text(_)
                    )
                    && ui.button("Use my previous edits").clicked()
                    && let Some(saved) = self.draft.take()
                {
                    editor.restore(saved.text);
                }
            } else if let Some(row) = cx
                .data
                .files
                .iter()
                .position(|f| f.conflict && f.path.as_str() == saved.label)
                && let Ok(row) = u32::try_from(row)
                && ui.button("Review current file").clicked()
            {
                return Some(Request::Open(PathKey::status(cx.generation, row, false)));
            }
        }
        let editor = self.editor.as_mut()?;
        let enabled = self.draft.is_none();
        ui.push_id((cx.tab, editor.ticket), |ui| {
            ui.add_enabled_ui(enabled, |ui| editor.show(ui, cx.c)).inner
        })
        .inner
    }

    pub(super) fn active(&self) -> bool {
        self.open
    }
    pub(super) fn dirty(&self) -> bool {
        self.draft.is_some() || self.editor.as_ref().is_some_and(|e| e.changed)
    }

    pub(super) fn reset(&mut self) {
        if let Some(editor) = self.editor.take()
            && editor.changed
        {
            self.draft = Some(Saved {
                label: editor.data.label.to_string(),
                text: editor.text,
            });
        }
        self.open = false;
        self.picker = None;
        self.discard = false;
    }

    pub(super) fn details(&mut self, id: u64, answer: &Details) {
        self.reset();
        self.editor = Some(Editor::new(id, answer));
        self.open = true;
    }

    pub(super) fn finished(&mut self, request: &Request, success: bool) {
        if !success {
            return;
        }
        match request {
            Request::Resolve { ticket, resolution } => {
                let Some(editor) = self.editor.as_mut().filter(|e| e.ticket == *ticket) else {
                    return;
                };
                editor.changed = false;
                match resolution {
                    Resolution::Mark | Resolution::MarkLink(_) => self.reset(),
                    Resolution::Save(_) | Resolution::Take(_) | Resolution::Tool => {
                        editor.saved = true;
                    }
                }
            }
            Request::Start { .. } | Request::Transition(_) => self.reset(),
            Request::Open(_) | Request::Reload(_) => {}
        }
    }

    pub(super) fn conflict(&mut self, ui: &mut Ui, cx: &Context<'_>, row: u32) -> Option<Intent> {
        if !cx.data.files.get(row as usize).is_some_and(|f| f.conflict) {
            return None;
        }
        if ui.button("Resolve…").clicked() {
            if self.dirty() {
                self.open = true;
            } else {
                return Some(Intent::Integration(Request::Open(PathKey::status(
                    cx.generation,
                    row,
                    false,
                ))));
            }
        }
        None
    }
}
