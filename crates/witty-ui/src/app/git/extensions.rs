//! User-initiated repository tools. Keep the displayed row and generation together.
//! The `tests` drive the narrow-window controls and parent navigation.

use super::write::{self, Context, Intent};
use crate::chrome;
use egui::{Button, ComboBox, TextEdit, Ui};
use witty_core::git::{MAX_PATH, extensions::valid_path, manage::valid_name};
use witty_protocol::{
    GitRefKind,
    write::{
        extensions::{Details, Flow, Lfs, Module, Path, Request},
        manage::Name,
    },
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Modules,
    Signature,
    Lfs,
    Flow,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Modules => "Submodules",
            Self::Signature => "Verify signature",
            Self::Lfs => "Git LFS",
            Self::Flow => "Git-flow",
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    page: Option<Page>,
    generation: u64,
    commit: Option<witty_protocol::review::Oid>,
    selected: usize,
    // Reference indices only. Labels in the snapshot are display text.
    rows: Vec<u32>,
    details: Option<Details>,
    name: String,
    pattern: String,
    file: String,
    flow: Option<Flow>,
}

impl State {
    fn open(&mut self, page: Page, cx: &Context<'_>) {
        self.reset();
        self.generation = cx.generation;
        self.commit = cx.commit.cloned();
        self.page = Some(page);
        let kind = match page {
            Page::Signature => GitRefKind::Tag,
            Page::Lfs => GitRefKind::Remote,
            Page::Modules | Page::Flow => return,
        };
        self.rows = (0u32..)
            .zip(&cx.data.references)
            .filter_map(|(i, r)| (r.kind == kind).then_some(i))
            .collect();
        if page == Page::Lfs {
            self.selected = self
                .rows
                .iter()
                .position(|&i| cx.data.references[i as usize].name.as_str() == "origin")
                .unwrap_or_default();
        }
    }

    pub(super) fn verify(&mut self, cx: &Context<'_>, tag: Option<u32>) -> Option<Intent> {
        self.open(Page::Signature, cx);
        Some(Intent::Extensions(if let Some(row) = tag {
            self.selected = self.rows.iter().position(|&i| i == row)?;
            Request::Tag(row)
        } else {
            Request::Commit(cx.commit?.clone())
        }))
    }

    pub(super) fn modules_dialog(&mut self, cx: &Context<'_>) {
        self.open(Page::Modules, cx);
    }
    pub(super) fn button(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        ui.separator();
        for page in [Page::Lfs, Page::Flow] {
            if cx.data.bare {
                continue;
            }
            if ui.button(format!("{}…", page.title())).clicked() {
                self.open(page, cx);
                ui.close();
            }
        }
        None
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        let page = self.page?;
        let (intent, dismiss) = ui
            .push_id(("extensions", cx.tab), |ui| {
                write::modal(
                    ui,
                    "extensions",
                    cx.c,
                    if page == Page::Signature { 500. } else { 720. },
                    |ui, _footer| {
                        cx.heading(ui, page.title());
                        cx.show_root(ui);
                        ui.add_space(8.);
                        if self.generation != cx.generation {
                            ui.colored_label(cx.c.warn_text, "Snapshot changed");
                            ui.label("Reopen this tool to review the current entries.");
                            return None;
                        }
                        if cx.data.incomplete {
                            ui.colored_label(
                                cx.c.warn_text,
                                "Some repository entries were omitted.",
                            );
                        }
                        match page {
                            Page::Modules => self.modules(ui, cx),
                            Page::Signature => self.signature(ui, cx),
                            Page::Lfs => self.lfs(ui, cx),
                            Page::Flow => self.flow(ui, cx),
                        }
                    },
                )
            })
            .inner;
        if dismiss || matches!(intent, Some(Intent::Open(_) | Intent::Parent(_))) {
            self.reset();
        }
        intent
    }

    fn modules(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        if ui.button("Find parent").clicked() {
            return Some(Intent::Extensions(Request::Parent));
        }
        if let Some(Details::Parent(parent)) = &self.details {
            if let Some(path) = parent {
                ui.label(crate::home_path::shorten(path, cx.home).as_ref());
                if ui.button("Return to parent").clicked() {
                    return Some(Intent::Parent(path.clone()));
                }
            } else {
                ui.weak("This checkout has no enclosing superproject.");
            }
        }
        ui.add_space(8.);
        let entries = &cx.data.submodules;
        if entries.is_empty() {
            ui.weak("No submodules in the index.");
            return None;
        }
        ComboBox::from_id_salt("module")
            .width(ui.available_width())
            .show_index(ui, &mut self.selected, entries.len(), |i| {
                let path = entries[i].as_str();
                path.strip_prefix(cx.data.root.as_str())
                    .unwrap_or(path)
                    .trim_start_matches('/')
                    .to_owned()
            });
        let row = u32::try_from(self.selected).ok()?;
        let selected = entries.get(self.selected)?;
        ui.label(crate::home_path::shorten(selected, cx.home).as_ref());
        ui.weak("Initialize registers the URL. Update checks out the recorded commit. Sync copies a changed URL from .gitmodules.");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open").clicked() {
                return Some(Intent::Open(selected.clone()));
            }
            for (title, op) in [
                ("Initialize", Module::Init),
                ("Update", Module::Update),
                ("Sync", Module::Sync),
            ] {
                if ui.button(title).clicked() {
                    return Some(Intent::Extensions(Request::Submodule(row, op)));
                }
            }
            None
        })
        .inner
    }

    fn reference(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<u32> {
        if self.rows.is_empty() {
            return None;
        }
        if ComboBox::from_id_salt("reference")
            .width(ui.available_width())
            .show_index(ui, &mut self.selected, self.rows.len(), |i| {
                cx.data.references[self.rows[i] as usize].name.to_string()
            })
            .changed()
        {
            self.details = None;
        }
        self.rows.get(self.selected).copied()
    }

    fn signature(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        if let Some(commit) = self.commit.as_ref().or(cx.data.head.as_ref()) {
            ui.label(if self.commit.is_some() {
                "Selected commit"
            } else {
                "Current commit"
            });
            ui.monospace(commit.as_str());
            if ui.button("Verify commit").clicked() {
                return Some(Intent::Extensions(Request::Commit(commit.clone())));
            }
        }
        ui.add_space(8.);
        if let Some(row) = self.reference(ui, cx) {
            if ui.button("Verify tag").clicked() {
                return Some(Intent::Extensions(Request::Tag(row)));
            }
        } else {
            ui.weak("No tags in the snapshot.");
        }
        if let Some(Details::Signature { at, status }) = &self.details {
            ui.add_space(8.);
            ui.monospace(at.as_str());
            ui.label(status.as_str());
        }
        None
    }

    fn lfs(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        field(ui, cx, &mut self.pattern, "Tracking pattern, e.g. *.psd");
        let track = valid_path(&self.pattern) && !self.pattern.starts_with(['!', '#']);
        if ui
            .add_enabled(track, Button::new("Track pattern"))
            .clicked()
        {
            return Some(Intent::Extensions(Request::Track(
                Path::try_new(self.pattern.as_str()).ok()?,
            )));
        }
        ui.add_space(8.);
        ui.label("Remote");
        let Some(row) = self.reference(ui, cx) else {
            ui.weak("Add a remote to fetch, pull or manage locks.");
            return None;
        };
        let peer = Name::try_new(cx.data.references[row as usize].name.as_str()).ok()?;
        let send = |action| Some(Intent::Extensions(Request::Lfs(peer.clone(), action)));
        let mut intent = ui
            .horizontal_wrapped(|ui| {
                for (title, op) in [
                    ("Fetch", Lfs::Fetch),
                    ("Pull", Lfs::Pull),
                    ("List locks", Lfs::Locks),
                ] {
                    if ui.button(title).clicked() {
                        return send(op);
                    }
                }
                None
            })
            .inner;
        ui.add_space(8.);
        field(
            ui,
            cx,
            &mut self.file,
            "File path relative to this checkout",
        );
        ui.horizontal_wrapped(|ui| {
            for (title, lock) in [("Lock file", true), ("Unlock file", false)] {
                if ui
                    .add_enabled(valid_path(&self.file), Button::new(title))
                    .clicked()
                    && let Ok(path) = Path::try_new(self.file.as_str())
                {
                    intent = send(if lock {
                        Lfs::Lock(path)
                    } else {
                        Lfs::Unlock(path)
                    });
                }
            }
        });
        intent
    }

    fn flow(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        ui.label(format!("Current branch  {}", cx.data.branch));
        if ui.button("Initialize Git-flow").clicked() {
            return Some(Intent::Extensions(Request::InitFlow));
        }
        ui.add_space(8.);
        let kind = self.flow.get_or_insert(Flow::Feature);
        ui.horizontal_wrapped(|ui| {
            for (title, choice) in [
                ("Feature", Flow::Feature),
                ("Release", Flow::Release),
                ("Hotfix", Flow::Hotfix),
            ] {
                write::mode(ui, kind, choice, title);
            }
        });
        field(
            ui,
            cx,
            &mut self.name,
            "Name or version without branch prefix",
        );
        ui.weak("Finish the checked-out branch locally and keep it. Release and hotfix finishes also create a tag.");
        ui.horizontal_wrapped(|ui| {
            for (title, start) in [("Start", true), ("Finish", false)] {
                if ui
                    .add_enabled(valid_name(&self.name), Button::new(title))
                    .clicked()
                {
                    let name = Name::try_new(self.name.as_str()).ok()?;
                    return Some(Intent::Extensions(if start {
                        Request::Start(*kind, name)
                    } else {
                        Request::Finish(*kind, name)
                    }));
                }
            }
            None
        })
        .inner
    }

    pub(super) fn active(&self) -> bool {
        self.page.is_some()
    }
    pub(super) fn dirty(&self) -> bool {
        !self.pattern.is_empty() || !self.file.is_empty() || !self.name.is_empty()
    }
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
    pub(super) fn details(&mut self, _: u64, result: &Details) {
        if matches!(
            (self.page, result),
            (Some(Page::Signature), Details::Signature { .. })
                | (Some(Page::Modules), Details::Parent(_))
        ) {
            self.details = Some(result.clone());
        }
    }
    pub(super) fn finished(&mut self, _: &Request, success: bool) {
        if success {
            self.reset();
        }
    }
}

fn field(ui: &mut Ui, cx: &Context<'_>, value: &mut String, hint: &str) {
    ui.label(hint);
    let edit = TextEdit::singleline(value)
        .margin(egui::Margin::symmetric(9, 7))
        .char_limit(MAX_PATH + 1)
        .desired_width(ui.available_width());
    chrome::text_field(ui, cx.c, edit);
}
