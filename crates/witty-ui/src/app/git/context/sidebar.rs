//! Context menus for sidebar groups, remote names, worktrees and submodules.
use super::super::remote::Page as Remote;
use super::{Action, Context, Intent, Menu, Page, Request, State, clicked, copy};
use crate::hover::Hover as _;
use egui::Ui;
use witty_protocol::{
    GitOpen, GitRefKind,
    write::{
        extensions::{Module, Request as Extension},
        manage::Tree,
        remote,
    },
};

#[derive(Clone, Copy)]
pub(in crate::app::git) enum Group {
    Worktrees,
    Branches,
    Remotes,
    Tags,
    Stashes,
    Submodules,
}

pub(in crate::app::git) fn folder(
    ui: &mut Ui,
    state: &mut State,
    cx: &Context<'_>,
    group: Group,
) -> Option<Action> {
    let mut menu = Menu {
        cx,
        state,
        action: None,
    };
    match group {
        Group::Worktrees => {
            menu.manage(ui, "New worktree…", Page::Add, None);
            if clicked(ui, "Prune worktrees…") {
                menu.send(Intent::Manage(Request::Prune));
            }
            menu.manage(ui, "Manage worktrees…", Page::Worktrees, None);
        }
        Group::Branches => {
            menu.manage(ui, "New branch…", Page::Create, None);
            menu.manage(ui, "Manage branches…", Page::Branches, None);
        }
        Group::Tags => {
            menu.manage(ui, "New tag…", Page::NewTag, None);
            menu.manage(ui, "Manage tags…", Page::Tags, None);
        }
        Group::Stashes => {
            if !cx.data.bare {
                menu.manage(ui, "Stash changes…", Page::Save, None);
            }
            menu.manage(ui, "Manage stashes…", Page::Stashes, None);
        }
        Group::Remotes => {
            if clicked(ui, "Manage remotes…") {
                menu.action = Some(menu.state.remote.show(cx, Remote::Peers, None).into());
            }
            menu.manage(ui, "Tracking branches…", Page::Remotes, None);
            if !cx.data.bare && clicked(ui, "Incoming and outgoing…") {
                menu.action = Some(menu.state.remote.show(cx, Remote::Changes, None).into());
            }
        }
        Group::Submodules => {
            if clicked(ui, "Manage submodules…") {
                menu.state.extensions.modules_dialog(cx);
            }
        }
    }
    menu.action
}

pub(in crate::app::git) fn peer(
    ui: &mut Ui,
    state: &mut State,
    cx: &Context<'_>,
    label: &str,
) -> Option<Action> {
    let remote = cx
        .data
        .references
        .iter()
        .find(|r| r.kind == GitRefKind::Remote && r.name == label)?;
    let name = &remote.name;
    if !state.active() {
        for (title, prune) in [("Fetch…", false), ("Fetch and prune…", true)] {
            if clicked(ui, title) {
                return Some(
                    Intent::Remote(remote::Request::Fetch {
                        name: name.clone(),
                        prune,
                    })
                    .into(),
                );
            }
        }
        if clicked(ui, "Fetch preferences…") {
            return Some(state.remote.show(cx, Remote::Fetch, Some(name)).into());
        }
        ui.separator();
        for (title, page) in [
            ("Pull…", Remote::Pull),
            ("Push…", Remote::Push),
            ("Edit remote…", Remote::Peers),
        ] {
            if (page != Remote::Pull || !cx.data.bare) && clicked(ui, title) {
                return Some(state.remote.show(cx, page, Some(name)).into());
            }
        }
        if clicked(ui, "Remove remote…") {
            return Some(Intent::Remote(remote::Request::Remove { name: name.clone() }).into());
        }
    }
    copy(ui, "Copy remote name", name);
    None
}

pub(in crate::app::git) fn worktree(
    ui: &mut Ui,
    state: &mut State,
    cx: &Context<'_>,
    row: u32,
) -> Option<Action> {
    let w = cx.data.worktrees.get(row as usize)?;
    let here = w.path == cx.data.root;
    let mut menu = Menu {
        cx,
        state,
        action: None,
    };
    if !w.prunable {
        for (label, another) in [("Open in This Tab", false), ("Open in Next Tab", true)] {
            if (another || !here) && clicked(ui, label) {
                return Some(Action::Open(
                    GitOpen::Worktree {
                        tab: cx.tab,
                        path: w.path.clone(),
                    },
                    another,
                ));
            }
        }
        if !(row == 0 && cx.data.bare) && clicked(ui, "New Terminal Here") {
            return Some(Action::Shell(w.path.clone()));
        }
    }
    copy(ui, "Copy path", &w.path);
    if menu.state.active() {
        return None;
    }
    ui.separator();
    let reason = if row == 0 {
        Some("Git keeps the main worktree.")
    } else if w.prunable {
        Some("Use Prune worktrees to remove a missing checkout.")
    } else if w.locked {
        Some("Unlock this worktree before removing it.")
    } else if here {
        Some("Switch to another worktree first, then right-click this one to remove it.")
    } else {
        None
    };
    if let Some(reason) = reason {
        ui.add_enabled(false, egui::Button::new("Remove worktree…"))
            .disabled_hover_text(reason);
        if here && row != 0 && !w.locked && clicked(ui, "Switch to main worktree") {
            return Some(Action::Open(
                GitOpen::Worktree {
                    tab: cx.tab,
                    path: cx.data.worktrees.first()?.path.clone(),
                },
                false,
            ));
        }
    }
    if w.prunable {
        if clicked(ui, "Prune worktrees…") {
            menu.send(Intent::Manage(Request::Prune));
        }
    } else if row != 0 {
        let tree = |action| Intent::Manage(Request::Tree { row, action });
        if w.locked {
            if clicked(ui, "Unlock worktree…") {
                menu.send(tree(Tree::Unlock));
            }
        } else {
            if clicked(ui, "Lock worktree…") {
                menu.state
                    .manage
                    .focus(cx, Page::Worktrees, row, "Lock worktree");
            }
            if !here {
                if clicked(ui, "Move worktree…") {
                    menu.state
                        .manage
                        .focus(cx, Page::Worktrees, row, "Move worktree");
                }
                if clicked(ui, "Remove worktree…") {
                    menu.send(tree(Tree::Remove));
                }
            }
        }
    }
    menu.manage(ui, "New worktree…", Page::Add, None);
    menu.action
}

pub(in crate::app::git) fn submodule(
    ui: &mut Ui,
    state: &State,
    cx: &Context<'_>,
    row: u32,
) -> Option<Action> {
    let path = cx.data.submodules.get(row as usize)?;
    for (title, next) in [("Open in This Tab", false), ("Open in Next Tab", true)] {
        if clicked(ui, title) {
            return Some(Action::Open(GitOpen::Folder(path.clone()), next));
        }
    }
    copy(ui, "Copy path", path);
    if !state.active() && !cx.data.bare {
        ui.separator();
        for (label, module) in [
            ("Initialize submodule…", Module::Init),
            ("Update submodule…", Module::Update),
            ("Sync submodule…", Module::Sync),
        ] {
            if clicked(ui, label) {
                return Some(Intent::Extensions(Extension::Submodule(row, module)).into());
            }
        }
    }
    None
}
