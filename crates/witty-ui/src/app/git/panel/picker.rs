//! Choosing and explicitly trusting the local repository root.

use std::collections::HashSet;

use egui::{Button, RichText, ScrollArea, TextEdit, Ui};
use witty_core::git::valid_folder;
use witty_protocol::{GitOpen, GitQuery, TabId, WirePath, WorkspaceView};

use super::{Action, ChromeColors, View};
use crate::home_path::{expand, shorten};
use crate::hover::Hover as _;

pub(super) fn draw(
    ui: &mut Ui,
    ws: &WorkspaceView,
    tab: TabId,
    view: &mut View,
    c: &ChromeColors,
    state: &mut super::write::State,
    home: Option<&str>,
) -> Option<Action> {
    let mut action = None;
    let inset = ((ui.available_width() - 550.0) * 0.5).max(12.0);
    let width = (ui.available_width() - inset * 2.0).max(32.0);
    ScrollArea::vertical().show(ui, |ui| {
        ui.add_space((ui.available_height() * 0.12).min(56.0));
        ui.horizontal_top(|ui| {
            ui.add_space(inset);
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 10.0;
                let label = RichText::new("GIT   /   LOCAL REPOSITORY")
                    .small()
                    .color(c.link_text)
                    .strong();
                ui.label(label);
                let approved = approval(ui, view, c);
                if let Some(message) = &view.error {
                    ui.colored_label(c.error_text, message);
                }
                if let Some(path) = view.previous()
                    && ui
                        .button("Back to Previous Worktree")
                        .hover_text(path.as_str())
                        .clicked()
                {
                    action = Some(Action::Open(GitOpen::Worktree { tab, path }, false));
                    return;
                }
                if !view.repositories.is_empty() {
                    ui.strong("Recent repositories");
                    for path in &view.repositories {
                        if ui
                            .add(egui::Button::new(shorten(path, home).as_ref()).truncate())
                            .hover_text(path.as_str())
                            .clicked()
                        {
                            action = Some(Action::Open(GitOpen::Folder(path.clone()), false));
                            return;
                        }
                    }
                }
                let selected = worktrees(ui, ws, view, home);
                action = entry(ui, &mut view.path, c, home).or(selected).or(approved);
                if !state.running && !state.show_details {
                    action = state
                        .remote
                        .picker(ui, tab, c, home)
                        .map(Action::from)
                        .or(action.take());
                }
                if !state.running && !state.show_details {
                    action = super::super::hosting::picker::draw(ui, &mut view.hosting, c, home)
                        .or(action.take());
                }
                action = state.status(ui).or(action.take());
            });
        });
    });
    action
}

fn approval(ui: &mut Ui, view: &View, c: &ChromeColors) -> Option<Action> {
    let Some(folder) = &view.folder else {
        ui.heading(if view.page() == witty_protocol::GitPageView::Browser {
            "File Browser"
        } else {
            "Git Client"
        });
        ui.label("Choose a worktree in this workspace or enter a repository root.");
        return None;
    };
    ui.heading("Open this repository?");
    if !valid_folder(folder) {
        ui.colored_label(
            c.error_text,
            "Choose a local root with a clear, absolute path.",
        );
        return None;
    }
    // Trust applies to this exact absolute path (ADR 0063).
    let path = RichText::new(folder.as_str()).monospace().strong();
    ui.add(egui::Label::new(path).wrap().selectable(true));
    ui.label("Only open folders you trust. Git can run programs configured by a repository, even when reading changes.");
    ui.label("By default, Witty fetches from configured remotes and prunes deleted remote-tracking branches. Change this in Fetch.");
    ui.label(
        RichText::new(
            "Witty remembers this repository and its verified worktrees on this computer. You can forget it in More.",
        )
        .small()
        .color(c.dim),
    );
    let clicked = ui
        .horizontal_wrapped(|ui| {
            let button =
                Button::new(RichText::new("Trust and Open").color(c.accent_text)).fill(c.accent);
            let open = ui.add_enabled(view.pending.is_none(), button).clicked();
            if view.pending.is_some() {
                ui.spinner();
                ui.label("Reading repository…");
            }
            open
        })
        .inner;
    ui.separator();
    clicked.then(|| Action::Read(GitQuery::Approve(folder.clone())))
}

fn worktrees(ui: &mut Ui, ws: &WorkspaceView, view: &View, home: Option<&str>) -> Option<Action> {
    let mut seen = HashSet::new();
    let mut action = None;
    for term in &ws.terminals {
        let Some(ctx) = &term.context else { continue };
        let path = ctx.worktree.as_ref().unwrap_or(&ctx.repo);
        if Some(path) == view.folder.as_ref() || !valid_folder(path) || !seen.insert(path) {
            continue;
        }
        let button =
            Button::new(format!("{}   ·   {}", ctx.repo_name, shorten(path, home))).truncate();
        if ui
            .add_sized([ui.available_width(), 28.0], button)
            .hover_text(path.as_str())
            .clicked()
        {
            action = Some(Action::Open(GitOpen::Terminal(term.id), false));
        }
    }
    action
}

fn entry(ui: &mut Ui, path: &mut String, c: &ChromeColors, home: Option<&str>) -> Option<Action> {
    ui.strong("Open Folder");
    // Keep one character beyond the cap so a pasted path cannot silently select its prefix.
    let edit = TextEdit::singleline(path)
        .hint_text(if home.is_some() {
            "~/projects/repo"
        } else {
            "/projects/repo"
        })
        .char_limit(witty_protocol::MAX_ARG + 1);
    let entry = ui.add_sized([ui.available_width(), 28.0], edit);
    let enter = entry.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let path = expand(path, home);
    let valid = valid_folder(&path);
    if !valid && !path.is_empty() {
        ui.colored_label(
            c.warn_text,
            "Enter a path to a local worktree or bare repository.",
        );
    }
    let open = ui.add_enabled(valid, Button::new("Open Folder")).clicked();
    if valid && (open || enter) {
        return Some(Action::Open(GitOpen::Folder(WirePath::new(path)?), false));
    }
    None
}
