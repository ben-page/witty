//! Tab details are laid out only while the pointer rests on the tab.
use super::TabInput;
use crate::home_path::shorten;
use egui::Ui;
use witty_protocol::{BranchView, GitOperationView, GitSnapshot, LayoutNode, TabContentView};

/// A small snapshot for Git tabs whose full working copy and graph have been released.
#[derive(Clone, Debug)]
pub struct GitDetails {
    pub(crate) branch: String,
    pub(crate) slot: usize,
    root: String,
    repo: String,
    head: Option<String>,
    upstream: Option<String>,
    status: String,
    bare: bool,
}

impl From<&GitSnapshot> for GitDetails {
    fn from(data: &GitSnapshot) -> Self {
        let mut status = match (data.bare, data.files.len(), data.incomplete) {
            (true, _, _) => "Bare repository".into(),
            (_, 0, true) => "Incomplete snapshot".into(),
            (_, 0, _) => "Working tree clean".into(),
            (_, 1, false) => "1 changed file".into(),
            (_, n, true) => format!("{n}+ changed files"),
            (_, n, _) => format!("{n} changed files"),
        };
        if let Some(name) = &data.gone {
            use std::fmt::Write as _;
            let _ = write!(status, " · Upstream gone ({name})");
        }
        if let Some(operation) = data.operation {
            status.push_str(match operation {
                GitOperationView::Merge => " · Merge in progress",
                GitOperationView::Rebase => " · Rebase in progress",
                GitOperationView::CherryPick => " · Cherry-pick in progress",
                GitOperationView::Revert => " · Revert in progress",
            });
        }
        Self {
            branch: data.branch.to_string(),
            slot: crate::context::tint_slot(&data.repo),
            root: data.root.to_string(),
            repo: data.repo.to_string(),
            head: data.head.as_deref().map(str::to_owned),
            upstream: data
                .upstream
                .as_ref()
                .map(|(name, ahead, behind)| format!("{name} · {ahead} ahead · {behind} behind")),
            status,
            bare: data.bare,
        }
    }
}

fn detail(ui: &mut Ui, field: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    ui.horizontal_top(|ui| {
        ui.allocate_ui(egui::vec2(86., 0.), |ui| {
            ui.set_min_width(86.);
            ui.weak(field);
        });
        ui.add(egui::Label::new(value).wrap());
    });
}

pub(super) fn show(ui: &mut Ui, tab: &TabInput<'_>) {
    let title = tab.view.title.as_str();
    ui.strong(if title.is_empty() {
        tab.face.title
    } else {
        title
    });
    ui.separator();
    detail(ui, "Workspace", tab.workspace);
    match &tab.view.content {
        TabContentView::Terminals { focused, .. } => {
            terminal(ui, tab, *focused);
        }
        TabContentView::Git { folder, .. } => {
            let path = folder.as_deref();
            if let Some(git) = tab.git.get(&tab.view.id) {
                detail(ui, "Last status", &git.status);
                if let Some(dir) = path.filter(|p| *p != git.root) {
                    detail(ui, "Directory", &shorten(dir, tab.home));
                }
                detail(
                    ui,
                    if git.bare { "Repository" } else { "Worktree" },
                    &shorten(&git.root, tab.home),
                );
                if !git.bare && git.repo != git.root {
                    detail(ui, "Git directory", &shorten(&git.repo, tab.home));
                }
                detail(ui, "Branch", &git.branch);
                if let Some(name) = &git.upstream {
                    detail(ui, "Upstream", name);
                }
                if let Some(id) = &git.head {
                    detail(ui, "HEAD", id);
                }
            } else if let Some(ctx) = tab
                .terminals
                .values()
                .filter_map(|term| term.context.as_ref())
                .find(|ctx| Some(ctx.worktree.as_deref().unwrap_or(&ctx.repo)) == path)
            {
                detail(ui, "Repository", &ctx.repo_name);
                if let Some(root) = &ctx.worktree {
                    detail(ui, "Worktree", &shorten(root, tab.home));
                }
                detail(ui, "Git directory", &shorten(&ctx.repo, tab.home));
                branch_detail(ui, Some(&ctx.branch), tab);
            } else if let Some(dir) = path {
                detail(ui, "Directory", &shorten(dir, tab.home));
                if let Some(branch) = &tab.face.deco.branch {
                    detail(ui, "Branch", branch);
                }
            } else {
                detail(ui, "Status", "Choose a repository");
            }
        }
    }
}

fn terminal(ui: &mut Ui, tab: &TabInput<'_>, focused: witty_protocol::TerminalId) {
    let term = tab.terminals.get(&focused);
    let deco = tab.face.deco;
    let status = tab.face.marker.map_or("Idle", |m| m.label);
    detail(ui, "Status", status);
    if let Some(message) = tab.message {
        detail(ui, "Message", message);
    }
    let mut panes = 0;
    let mut current = 0;
    for node in tab.view.nodes() {
        if let LayoutNode::Leaf(id) = node {
            panes += 1;
            if *id == focused {
                current = panes;
            }
        }
    }
    if panes > 1 && current > 0 {
        detail(ui, "Focus", &format!("Pane {current} of {panes}"));
    }
    let context = term.and_then(|t| t.context.as_ref());
    let worktree = context.map_or(deco.repo_path.as_deref(), |ctx| ctx.worktree.as_deref());
    if let Some(dir) = tab.view.cwd.as_deref().filter(|dir| Some(*dir) != worktree) {
        detail(ui, "Directory", &shorten(dir, tab.home));
    }
    if let Some(name) = deco.repo_label.as_ref().or(deco.repo_name.as_ref()) {
        detail(ui, "Repository", name);
    }
    if let Some(root) = worktree {
        detail(ui, "Worktree", &shorten(root, tab.home));
    } else if let Some(ctx) = context {
        detail(ui, "Git directory", &shorten(&ctx.repo, tab.home));
    }
    branch_detail(ui, context.map(|ctx| &ctx.branch), tab);
    if let Some(profile) = term.and_then(|t| t.profile.as_deref()) {
        detail(ui, "Profile", profile);
    }
    if let Some(agent) = term.and_then(|t| t.agent.as_ref()) {
        detail(ui, "Agent", &agent.name);
        if let Some(session) = agent
            .title
            .as_deref()
            .filter(|name| *name != tab.view.title.as_str())
        {
            detail(ui, "Session", session);
        }
    }
}

fn branch_detail(ui: &mut Ui, branch: Option<&BranchView>, tab: &TabInput<'_>) {
    match branch {
        Some(BranchView::Named(branch)) => detail(ui, "Branch", branch),
        Some(BranchView::Detached(id)) => detail(ui, "Detached", id),
        _ => {
            if let Some(label) = &tab.face.deco.branch {
                detail(ui, "Branch", label);
            }
        }
    }
}
