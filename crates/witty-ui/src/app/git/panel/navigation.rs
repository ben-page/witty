//! Worktree and terminal navigation, used both in the sidebar and the compact menu.

use egui::{RichText, ScrollArea, Ui};
use witty_protocol::{GitOpen, GitSnapshot, TerminalId, TerminalView, WorkspaceView};

use super::{Action, ChromeColors, row};

pub(super) fn matching<'a>(
    ws: &'a WorkspaceView,
    data: &'a GitSnapshot,
) -> impl Iterator<Item = &'a TerminalView> {
    ws.terminals.iter().filter(|t| {
        t.context
            .as_ref()
            .is_some_and(|ctx| ctx.worktree.as_ref().unwrap_or(&ctx.repo) == &data.root)
    })
}

pub(super) fn navigation(
    ui: &mut Ui,
    ws: &WorkspaceView,
    data: &GitSnapshot,
    source: Option<TerminalId>,
    c: &ChromeColors,
) -> Option<Action> {
    let mut action = None;
    ScrollArea::vertical().id_salt("git-tree").show(ui, |ui| {
        ui.strong("Worktrees");
        ui.add_space(4.0);
        for wt in &data.worktrees {
            let active = wt.path == data.root;
            let label = if wt.prunable {
                "Missing"
            } else if wt.locked {
                "Locked"
            } else {
                ""
            };
            let name = wt.path.rsplit('/').next().unwrap_or_default();
            let title = if label.is_empty() {
                name.to_owned()
            } else {
                format!("{name} · {label}")
            };
            if ui
                .add_enabled_ui(!wt.prunable, |ui| {
                    row::navigation(ui, &title, &wt.branch, active, c)
                })
                .inner
                .on_hover_text(format!("{}\n{}", wt.path, wt.branch))
                .clicked()
                && !active
            {
                action = Some(Action::Open(GitOpen::Folder(wt.path.clone()), false));
            }
        }
        ui.separator();
        ui.strong("Terminals");
        for t in matching(ws, data) {
            let name = t.agent.as_ref().map_or("Terminal", |a| a.name.as_str());
            let label = crate::status::marker(t.status).map_or("Idle", |m| m.label);
            let origin = if source == Some(t.id) {
                " · source"
            } else {
                ""
            };
            let title = format!("{name} {}{origin}", t.id.0);
            if row::navigation(ui, &title, label, false, c)
                .on_hover_text(&title)
                .clicked()
            {
                action = Some(Action::Focus(t.id));
            }
        }
        if ui.button("New Terminal Here").clicked() {
            action = Some(Action::Shell(data.root.clone()));
        }
        ui.add_space(14.0);
        ui.colored_label(c.dim, RichText::new("Local · read only").small());
    });
    action
}
