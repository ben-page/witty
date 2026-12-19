//! Historical trees and comparisons. Source navigation lives in `content`.
//! Shared list rendering is in `rows`, blame actions in `origin` and headless interactions in `tests`.

use witty_protocol::review::PathKey;

use egui::{Color32, Label, RichText, Ui};
use witty_core::git::explore::{DIRECTORY, GITLINK, SYMLINK};
use witty_protocol::review::explore::{Change, Files, Page, Request, Tree};
use witty_protocol::review::{NamedPath, Oid};

use super::{review::Intent, row};
use crate::{chrome::ChromeColors, line_text};

mod content;
mod origin;
mod rows;
use rows::{list, listing, pager};
#[cfg(test)]
mod tests;

pub(super) fn draw(
    ui: &mut Ui,
    page: &Page,
    c: &ChromeColors,
    bare: bool,
    paths: &mut super::panel::Tree,
    id: u64,
    selected: Option<PathKey>,
) -> Option<Intent> {
    match page {
        Page::Tree(t) => tree(ui, t, c, bare, selected),
        Page::Files(f) => files(ui, f, c, bare, paths, id, selected),
        Page::Content(file) => content::draw(ui, file, c, bare),
    }
}

fn short(at: &Oid) -> &str {
    at.get(..8).unwrap_or(at)
}

fn kind(mode: u32) -> &'static str {
    match mode {
        DIRECTORY => "Folder",
        GITLINK => "Submodule",
        SYMLINK => "Symlink",
        0o100_755 => "Executable",
        _ => "File",
    }
}

fn title(ui: &mut Ui, at: &Oid, text: &str, c: &ChromeColors) {
    ui.colored_label(c.link_text, RichText::new(short(at)).monospace())
        .on_hover_text(at.as_str());
    ui.add(Label::new(RichText::new(text).strong()).truncate())
        .on_hover_text(text);
}

fn tree(
    ui: &mut Ui,
    t: &Tree,
    c: &ChromeColors,
    bare: bool,
    selected: Option<PathKey>,
) -> Option<Intent> {
    let mut action = None;
    let current = t.folder.as_ref().map_or("/", |p| p.label.as_str());
    ui.horizontal(|ui| {
        if let Some(folder) = &t.folder {
            if ui.button("Up").clicked() {
                action = Some(Intent::Tree {
                    at: t.at.clone(),
                    folder: t.parent.clone(),
                });
            }
            if ui.button("Folder history").clicked() {
                action = Some(Intent::Trace {
                    at: t.at.clone(),
                    path: folder.clone(),
                    follow: false,
                });
            }
        } else {
            ui.strong("Tree");
        }
        title(ui, &t.at, current, c);
    });
    if let Some(page) = pager(ui, t.page, t.more) {
        action = Some(Intent::Explore(Request::Tree {
            at: t.at.clone(),
            folder: t.folder.as_ref().map(|p| p.key),
            page,
        }));
    }
    if t.incomplete {
        ui.colored_label(c.warn_text, "Partial directory listing");
    } else if t.entries.is_empty() {
        ui.label("Empty directory");
    }
    list(
        ui,
        ("tree", &t.at, current, t.page),
        t.entries.len(),
        |ui, i| {
            let e = &t.entries[i];
            let item = Item {
                at: &t.at,
                path: &e.path,
                mode: e.mode,
            };
            let name = e.path.label.rsplit('/').next().unwrap_or_default();
            let detail = e
                .size
                .map_or_else(|| short(&e.oid).to_owned(), |n| format!("{n} bytes"));
            let ink = if e.mode == DIRECTORY {
                c.link_text
            } else {
                c.dim
            };
            let r = listing(
                ui,
                e.mode == DIRECTORY,
                name,
                ink,
                selected == Some(e.path.key),
                c,
            );
            if r.clicked() {
                action = Some(item.open());
            }
            r.clone().on_hover_ui(|ui| {
                ui.label(e.path.label.as_str());
                ui.label(detail);
                ui.monospace(format!("{:06o}  {}", e.mode, e.oid));
            });
            r.context_menu(|ui| {
                super::context::popup(ui, |ui| {
                    if let Some(a) = item.menu(ui, bare) {
                        action = Some(a);
                    }
                    if ui.button("Copy object ID").clicked() {
                        ui.ctx().copy_text(e.oid.to_string());
                        ui.close();
                    }
                });
            });
        },
    );
    action
}

fn comparison_header(ui: &mut Ui, f: &Files, c: &ChromeColors) -> Option<Intent> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!("Changed files   {}", f.changes.len()));
    });
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(
            c.dim,
            if f.range.merge_base {
                "Merge base"
            } else if f.range.from.is_none() && f.base.is_some() {
                "First parent"
            } else {
                "Base"
            },
        );
        if let Some(base) = &f.base {
            if ui.link(short(base)).on_hover_text(base.as_str()).clicked() {
                action = Some(Intent::Inspect(base.clone()));
            }
        } else {
            ui.label("Empty tree");
        }
        if f.range.from.is_some() {
            ui.label("to");
            if ui
                .link(short(&f.range.to))
                .on_hover_text(f.range.to.as_str())
                .clicked()
            {
                action = Some(Intent::Inspect(f.range.to.clone()));
            }
        }
        if f.range.from.is_some()
            && ui
                .button(if f.range.merge_base {
                    "Direct comparison"
                } else {
                    "From merge base"
                })
                .clicked()
        {
            let mut range = f.range.clone();
            range.merge_base = !range.merge_base;
            action = Some(Intent::Files(range));
        }
    });
    if let Some(page) = pager(ui, f.page, f.more) {
        action = Some(Intent::Explore(Request::Files {
            range: f.range.clone(),
            page,
        }));
    }
    if f.incomplete {
        ui.colored_label(c.warn_text, "Partial list of changes");
    } else if f.changes.is_empty() {
        ui.label("No changed paths");
    }
    action
}

fn files(
    ui: &mut Ui,
    f: &Files,
    c: &ChromeColors,
    bare: bool,
    paths: &mut super::panel::Tree,
    id: u64,
    selected: Option<PathKey>,
) -> Option<Intent> {
    let mut action = comparison_header(ui, f, c);
    let key = ("changes", &f.base, &f.range.to, f.page);
    let name = |i: usize| f.changes[i].path.label.as_str();
    paths.load(
        f.changes.iter().map(|ch| ch.path.label.as_str()),
        id,
        "",
        false,
    );
    if f.changes.is_empty() {
        return action;
    }
    paths.show(ui, key, c, name, |ui, i, rect, leaf| {
        let change = &f.changes[i];
        let label = change
            .original
            .as_ref()
            .map(|old| format!("{} to {}", old.label, change.path.label));
        let r = ui.interact(
            rect,
            ui.scope_id().with(("change", i)),
            egui::Sense::click(),
        );
        let (kind, color) = status(change.status, c);
        row::file(
            ui,
            &r,
            selected == Some(change.path.key),
            char::from(change.status),
            label.as_deref().unwrap_or(leaf),
            color,
            c,
        );
        let r = r.on_hover_ui(|ui| {
            ui.label(label.as_deref().unwrap_or(&change.path.label));
            ui.monospace(format!("{kind}  {}", mode_change(change)));
        });
        if r.clicked() {
            action = Some(Intent::Patch {
                range: f.range.clone(),
                path: change.path.clone(),
                original: change.original.clone(),
            });
        }
        r.context_menu(|ui| {
            super::context::popup(ui, |ui| {
                if let Some(a) = changed_menu(ui, f, change, bare) {
                    action = Some(a);
                }
            });
        });
    });
    action
}

fn status(code: u8, c: &ChromeColors) -> (&'static str, Color32) {
    match code {
        b'A' => ("Added", c.status_text.done),
        b'D' => ("Deleted", c.error_text),
        b'R' => ("Renamed", c.link_text),
        b'C' => ("Copied", c.link_text),
        b'T' => ("Type", c.warn_text),
        _ => ("Modified", c.text),
    }
}

fn mode_change(change: &Change) -> String {
    match (change.before, change.after) {
        (0, mode) | (mode, 0) => format!("{}  {mode:06o}", kind(mode)),
        (a, b) if a != b => format!("{a:06o} to {b:06o}"),
        (_, mode) => format!("{}  {mode:06o}", kind(mode)),
    }
}

struct Item<'a> {
    at: &'a Oid,
    path: &'a NamedPath,
    mode: u32,
}

impl Item<'_> {
    fn open(&self) -> Intent {
        let (at, path) = (self.at.clone(), self.path.clone());
        match self.mode {
            DIRECTORY => Intent::Tree {
                at,
                folder: Some(path),
            },
            GITLINK => Intent::Trace {
                at,
                path,
                follow: false,
            },
            _ => Intent::Blob { at, path },
        }
    }

    fn menu(&self, ui: &mut Ui, bare: bool) -> Option<Intent> {
        let file = !matches!(self.mode, DIRECTORY | GITLINK);
        let history = match self.mode {
            DIRECTORY => "Folder history",
            GITLINK => "Submodule history",
            _ => "File history",
        };
        if ui.button(history).clicked() {
            ui.close();
            return Some(Intent::Trace {
                at: self.at.clone(),
                path: self.path.clone(),
                follow: file,
            });
        }
        if file && ui.button("View file").clicked() {
            ui.close();
            return Some(self.open());
        }
        if file && ui.button("Blame").clicked() {
            ui.close();
            return Some(Intent::Blame {
                at: self.at.clone(),
                path: self.path.clone(),
            });
        }
        if file && self.mode != SYMLINK && !bare && ui.button("Edit working file").clicked() {
            ui.close();
            return Some(Intent::Editor {
                path: self.path.key,
                line: None,
            });
        }
        if ui.button("Copy path").clicked() {
            ui.ctx().copy_text(self.path.label.to_string());
            ui.close();
        }
        None
    }
}

fn changed_menu(ui: &mut Ui, f: &Files, change: &Change, bare: bool) -> Option<Intent> {
    let old = change.original.as_ref().unwrap_or(&change.path);
    if change.after == 0 {
        let item = Item {
            at: f.base.as_ref()?,
            path: old,
            mode: change.before,
        };
        return item.menu(ui, true);
    }
    let item = Item {
        at: &f.range.to,
        path: &change.path,
        mode: change.after,
    };
    let mut action = item.menu(ui, bare);
    if let Some(base) = &f.base
        && !matches!(change.before, 0 | GITLINK)
        && ui.button("View before change").clicked()
    {
        ui.close();
        action = Some(Intent::Blob {
            at: base.clone(),
            path: old.clone(),
        });
    }
    action
}
