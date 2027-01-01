//! The `commit` module draws named submenus and quick edits for one history row.
//! The `replay` module handles a selected pair of revisions.
//! Commands follow the row under the pointer, independent of the current preview.
//! The `refs` module handles named references and `sidebar` handles folders and checkouts.
use super::{
    Action, graph,
    manage::Page,
    recovery,
    review::Intent as Review,
    write::{Context, Intent, State},
};
use crate::menus::opens_at_top;
use egui::{Key, Modifiers, Ui};
use witty_protocol::{
    GitCommit, GitRefKind,
    review::{Comparison, Oid, history},
    write::{
        integration::{Mode, Request as Integration},
        manage::Request,
    },
};

mod commit;
pub(super) use commit::commit;
mod replay;
#[cfg(test)]
pub(super) use replay::sequence;
pub(super) use replay::{copy_commits, pair};
mod refs;
mod sidebar;
#[cfg(test)]
mod tests;
pub(super) use sidebar::{Group, folder, peer, submodule, worktree};

/// Long Git command lists need room to scroll in short windows. Each opens at its top.
pub(super) fn popup(
    response: &egui::Response,
    c: &crate::chrome::ChromeColors,
    contents: impl FnOnce(&mut Ui),
) {
    crate::menus::show_context_menu(response, c, |ui, _| {
        scroll(ui, contents);
    });
}

fn scroll(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    let bounds = ui.ctx().content_rect();
    ui.set_max_width((bounds.width() - 40.).clamp(120., 288.));
    let height = (bounds.height() - 44.).max(100.);
    ui.set_max_height(height);
    let area = egui::ScrollArea::vertical().max_height(height);
    opens_at_top(ui, area).show(ui, contents);
}

fn submenu(ui: &mut Ui, cx: &Context<'_>, label: &str, contents: impl FnOnce(&mut Ui)) {
    let styles = crate::chrome::menu_styles(ui.ctx(), cx.c);
    let mut button = egui::containers::menu::SubMenuButton::new(label).config(styles.config());
    button.button = button.button.truncate();
    button.ui(ui, |ui| scroll(ui, contents));
}

fn clicked(ui: &mut Ui, title: &str) -> bool {
    if ui.button(title).clicked() {
        ui.close();
        return true;
    }
    false
}

pub(super) fn copy_key(ui: &Ui) -> Option<bool> {
    use egui::{Event, Key, Modifiers};
    ui.input_mut(|i| {
        if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::C) {
            Some(true)
        } else if i.events.contains(&Event::Copy) || i.consume_key(Modifiers::COMMAND, Key::C) {
            Some(i.modifiers.shift)
        } else {
            None
        }
    })
}

pub(super) fn copy_button(ui: &mut Ui, title: &str, full: bool) -> bool {
    let mods = if full {
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT
    } else {
        egui::Modifiers::COMMAND
    };
    let shortcut = ui
        .ctx()
        .format_shortcut(&egui::KeyboardShortcut::new(mods, egui::Key::C));
    if ui
        .add(egui::Button::new(title).shortcut_text(shortcut))
        .clicked()
    {
        ui.close();
        return true;
    }
    false
}

fn shortcut(ui: &mut Ui, title: &str, mods: Modifiers, key: Key) -> bool {
    let shortcut = egui::KeyboardShortcut::new(mods, key);
    let hint = ui.ctx().format_shortcut(&shortcut);
    if ui
        .add(egui::Button::new(title).shortcut_text(hint))
        .clicked()
        || ui.input_mut(|i| i.consume_shortcut(&shortcut))
    {
        ui.close();
        return true;
    }
    false
}

fn copy(ui: &mut Ui, title: &str, value: &str) {
    if clicked(ui, title) {
        ui.ctx().copy_text(value.to_owned());
    }
}

struct Menu<'a, 'b> {
    state: &'a mut State,
    cx: &'a Context<'b>,
    action: Option<Action>,
}

impl Menu<'_, '_> {
    fn send(&mut self, i: Intent) {
        self.action = Some(i.into());
    }

    fn manage(&mut self, ui: &mut Ui, title: &str, page: Page, row: Option<u32>) {
        if clicked(ui, title) {
            self.state.manage.open(self.cx, page, row);
        }
    }

    fn integrate(&mut self, ui: &mut Ui, title: &str, mode: Mode, at: &Oid, pick: bool) {
        if clicked(ui, title) {
            if pick {
                self.state.integration.pick(mode, at);
            } else {
                self.send(Intent::Integration(Integration::Start {
                    mode,
                    targets: [at.clone()].into(),
                    mainline: None,
                }));
            }
        }
    }

    fn revision(&mut self, ui: &mut Ui, at: &Oid, commit: Option<&GitCommit>) {
        let data = self.cx.data;
        let cx = Context {
            commit: Some(at),
            selected: None,
            ..self.cx.clone()
        };
        let branch = if data.branch.is_empty() {
            "HEAD"
        } else {
            data.branch.as_str()
        };
        let idle = !data.bare && data.ongoing.is_none() && !self.state.integration.dirty();
        let current = data.head.as_ref() == Some(at);
        for (label, page, key) in [
            ("New branch…", Page::Create, Key::B),
            ("New tag…", Page::NewTag, Key::G),
        ] {
            if shortcut(
                ui,
                label,
                Modifiers::COMMAND | Modifiers::SHIFT | Modifiers::ALT,
                key,
            ) {
                self.state.manage.open(&cx, page, None);
            }
        }
        ui.separator();
        if idle && data.head.is_some() {
            if !self.state.rewrite.dirty() {
                self.rebase(ui, &cx, branch, at, commit);
                ui.separator();
            }
            if !current {
                self.integrate(ui, &format!("Merge into {branch}…"), Mode::Merge, at, false);
                self.integrate(
                    ui,
                    &format!("Rebase {branch} onto this…"),
                    Mode::Rebase,
                    at,
                    false,
                );
            }
            if !current && clicked(ui, &format!("Reset {branch} to here…")) {
                self.state.recovery.open(&cx, recovery::Page::Reset);
            }
            if clicked(ui, "Check out detached…") {
                if data.files.is_empty() {
                    self.send(Intent::Manage(Request::Detach(at.clone())));
                } else {
                    self.state.manage.open(&cx, Page::Detach, None);
                }
            }
            if let Some(c) = commit {
                if !current {
                    self.integrate(
                        ui,
                        "Cherry-pick…",
                        Mode::CherryPick,
                        at,
                        c.parents.len() > 1,
                    );
                }
                self.integrate(ui, "Revert commit…", Mode::Revert, at, c.parents.len() > 1);
            }
            ui.separator();
        }
        submenu(ui, self.cx, "More actions", |ui| {
            if idle {
                if data.head.is_some() {
                    if !current {
                        self.integrate(ui, "Fast-forward…", Mode::FastForward, at, false);
                        self.integrate(ui, "Squash merge…", Mode::Squash, at, false);
                    }
                    self.integrate(ui, "Cherry-pick sequence…", Mode::CherryPick, at, true);
                    self.integrate(ui, "Revert sequence…", Mode::Revert, at, true);
                    if !current && clicked(ui, "Bisect from known good…") {
                        self.state.recovery.open(&cx, recovery::Page::Bisect);
                        self.action = recovery::Page::Bisect.lookup().map(Action::from);
                    }
                }
                ui.separator();
            }
            if clicked(ui, "Verify commit signature…") {
                self.action = self.state.extensions.verify(&cx, None).map(Action::from);
            }
            if !data.bare && clicked(ui, "Export patch…") {
                self.state.recovery.open(&cx, recovery::Page::Export);
            }
            if !self.state.local.dirty() && clicked(ui, "Export ZIP…") {
                self.state.local.archive(at);
            }
        });
    }

    fn browse(&mut self, ui: &mut Ui, id: &Oid, marked: Option<&str>) {
        if clicked(ui, "History from here") {
            self.send(Intent::Review(Review::History(history::Request::branch(
                id.clone(),
            ))));
        }
        if clicked(ui, "Browse tree") {
            self.send(Intent::Review(Review::Tree {
                at: id.clone(),
                folder: None,
            }));
        }
        submenu(ui, self.cx, "Compare", |ui| {
            if let Some(head) = self.cx.data.head.as_ref().filter(|h| *h != id)
                && clicked(ui, "Compare with HEAD")
            {
                self.send(Intent::Review(Review::Range(Comparison {
                    from: Some(head.clone()),
                    to: id.clone(),
                    merge_base: false,
                })));
            }
            if clicked(
                ui,
                if marked == Some(id.as_str()) {
                    "Clear comparison start"
                } else {
                    "Mark for comparison"
                },
            ) {
                self.send(Intent::Review(Review::Mark(id.clone())));
            }
            if marked.is_some_and(|m| m != id.as_str()) {
                for (title, merge_base) in [
                    ("Compare with marked", false),
                    ("Compare from merge base", true),
                ] {
                    if clicked(ui, title) {
                        self.send(Intent::Review(Review::Compare {
                            to: id.clone(),
                            merge_base,
                        }));
                    }
                }
            }
        });
    }
}

pub(super) fn reference(
    ui: &mut Ui,
    state: &mut State,
    cx: &Context<'_>,
    row: u32,
    marked: Option<&Oid>,
) -> Option<Action> {
    let item = cx.data.references.get(row as usize)?;
    let mut menu = Menu {
        cx,
        state,
        action: None,
    };
    if copy_key(ui) == Some(false) {
        ui.ctx().copy_text(item.name.to_string());
        ui.close();
    }
    let active = menu.state.active();
    if !active {
        menu.named(ui, row, false);
        ui.separator();
        if let Some(id) = &item.oid
            && item.kind != GitRefKind::Stash
        {
            menu.revision(ui, id, None);
            ui.separator();
        }
    }
    if let Some(id) = &item.oid {
        menu.browse(ui, id, marked.map(Oid::as_str));
        copy(ui, "Copy commit ID", id);
    }
    if active || item.kind == GitRefKind::Stash {
        refs::copy_name(ui, item);
    }
    menu.action
}
