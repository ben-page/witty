//! Stash selection and viewing, including a third parent for untracked files.
//! The normal Git diff worker prepares rows away from the rendering thread.

use super::super::write::Footer;
use super::super::{diff, prepare};
use super::{Context, GitSnapshot, Intent, Oid, Page, Request, State, field, short_name};
use egui::{ScrollArea, Ui, vec2};
use std::collections::BTreeSet;
use witty_protocol::{
    WireVec,
    write::manage::{Message, Stash},
};

#[derive(Default)]
pub(super) struct Save {
    pub message: String,
    include: bool,
    exact: bool,
    rows: BTreeSet<u32>,
}

impl Save {
    pub fn exact(&mut self, rows: &[u32]) {
        self.exact = true;
        self.rows = rows.iter().copied().collect();
    }

    pub fn select(&mut self, data: &GitSnapshot) {
        self.include = false;
        self.rows = (0u32..)
            .zip(&data.files)
            .filter(|(_, f)| f.xy != *b"??" && !f.conflict)
            .map(|(i, _)| i)
            .collect();
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        footer: &mut Footer<'_>,
    ) -> Option<Intent> {
        if cx.data.files.is_empty() {
            ui.weak("No changes to stash.");
            return None;
        }
        field(ui, cx, &mut self.message, "Optional stash name");
        if self.exact {
            ui.label("Include staged and unstaged changes to these files only.");
            ui.weak("Selected untracked files are saved in the stash and removed from disk.");
            ScrollArea::vertical().max_height(240.).show(ui, |ui| {
                for &row in &self.rows {
                    ui.label(cx.data.files[row as usize].path.as_str());
                }
            });
            let message = Message::try_new(&self.message).ok();
            footer.review(
                "Review stash",
                message.and_then(|message| {
                    Some(Intent::Manage(Request::SelectedStash {
                        message,
                        files: WireVec::try_new(self.rows.iter().copied().collect()).ok()?,
                    }))
                }),
            );
            return None;
        }
        if ui
            .checkbox(&mut self.include, "Include untracked files")
            .changed()
        {
            for (i, f) in (0u32..).zip(&cx.data.files) {
                if f.xy == *b"??" {
                    if self.include {
                        self.rows.insert(i);
                    } else {
                        self.rows.remove(&i);
                    }
                }
            }
        }
        ui.weak("Git includes all staged changes. Unstage a file to leave it out.");
        let list = ScrollArea::vertical()
            .id_salt("stash-files")
            .max_height(240.0);
        list.show_rows(ui, 24.0, cx.data.files.len(), |ui, visible| {
            for row in visible {
                let item = &cx.data.files[row];
                let i = u32::try_from(row).unwrap_or_default();
                let mut selected = self.rows.contains(&i);
                let enabled = item.xy[0] == b'.' || (item.xy == *b"??" && self.include);
                let text = format!(
                    "{}{}   {}",
                    char::from(item.xy[0]),
                    char::from(item.xy[1]),
                    item.path
                );
                ui.add_enabled_ui(enabled && !item.conflict, |ui| {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut selected, "").changed() {
                            if selected {
                                self.rows.insert(i);
                            } else {
                                self.rows.remove(&i);
                            }
                        }
                        ui.add(egui::Label::new(&text).truncate())
                            .on_hover_text(text);
                    });
                });
            }
        });
        let name = Message::try_new(&self.message).ok();
        ui.label(format!("{} selected", self.rows.len()));
        if cx.data.ongoing.is_some() {
            ui.weak("Finish the current Git operation first.");
            return None;
        }
        footer.review(
            "Review stash",
            name.filter(|_| !self.rows.is_empty()).and_then(|message| {
                Some(Intent::Manage(Request::Save {
                    message,
                    untracked: self.include,
                    files: WireVec::try_new(self.rows.iter().copied().collect()).ok()?,
                }))
            }),
        );
        None
    }
}

#[derive(Default)]
pub(super) struct Inspection {
    pub at: Option<Oid>,
    queue: prepare::Queue,
    work: Option<prepare::Work>,
    patch: Option<diff::Patch>,
    viewer: diff::Viewer,
}

impl Inspection {
    pub fn received(&mut self, at: &Oid, text: &str, truncated: bool) {
        if self.at.as_ref() != Some(at) {
            self.viewer.reset_target();
        }
        self.at = Some(at.clone());
        self.work = Some(prepare::Work::Waiting(text.to_owned(), truncated));
        self.patch = None;
    }

    fn draw(&mut self, ui: &mut Ui, cx: &Context<'_>, row: u32) -> Option<Intent> {
        let at = self.at.as_ref()?;
        if self.work.is_some() {
            match self.queue.poll(ui.ctx(), &mut self.work) {
                Ok(Some(patch)) => self.patch = Some(patch),
                Ok(None) => {
                    ui.weak("Preparing stash diff…");
                    return None;
                }
                Err(()) => {
                    ui.label("Select Inspect stash to retry.");
                    return None;
                }
            }
        }
        let patch = self.patch.as_ref()?;
        let size = vec2(
            ui.available_width(),
            (ui.ctx().content_rect().height() * 0.42).clamp(160.0, 480.0),
        );
        let refresh = ui
            .allocate_ui(size, |ui| {
                self.viewer.draw(ui, patch, ("stash", cx.tab, at), cx.c)
            })
            .inner;
        refresh.then(|| action(row, Stash::Inspect(self.viewer.options().into())))
    }
}

fn action(row: u32, action: Stash) -> Intent {
    Intent::Manage(Request::Stash { row, action })
}

impl State {
    pub(super) fn stashes(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        if !cx.data.bare && ui.button("Stash changes…").clicked() {
            self.open(cx, Page::Save, None);
            return None;
        }
        let row = self.picker.draw(ui, cx, Page::Stashes)?;
        let stash = cx.data.references.get(row as usize)?;
        let at = stash.oid.as_ref()?;
        ui.strong(stash.name.as_str());
        ui.monospace(at.as_str());
        if self.inspection.at.as_ref().is_some_and(|id| id != at) {
            self.inspection = Inspection::default();
        }
        let mut intent = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("Inspect stash").clicked() {
                intent = Some(action(
                    row,
                    Stash::Inspect(self.inspection.viewer.options().into()),
                ));
            }
            if ui.button("Drop…").clicked() {
                intent = Some(action(row, Stash::Drop));
            }
        });
        if !cx.data.bare {
            if let Some(answer) = self.blocker(ui, cx) {
                return Some(answer);
            }
            if can_restore(cx) {
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.index, "Restore staged state");
                    if ui.button("Apply…").clicked() {
                        intent = Some(action(row, Stash::Apply(self.index)));
                    }
                    if ui.button("Pop…").clicked() {
                        intent = Some(action(row, Stash::Pop(self.index)));
                    }
                });
                self.section("Branch from stash").show(ui, |ui| {
                    field(ui, cx, &mut self.name, "New branch name");
                    if let Some(name) = short_name(ui, &self.name)
                        && ui.button("Create branch from stash…").clicked()
                    {
                        intent = Some(action(row, Stash::Branch(name)));
                    }
                });
            }
        }
        self.inspection.draw(ui, cx, row).or(intent)
    }
}

pub(super) fn can_restore(cx: &Context<'_>) -> bool {
    !cx.data.bare && cx.data.files.is_empty() && cx.data.ongoing.is_none()
}
