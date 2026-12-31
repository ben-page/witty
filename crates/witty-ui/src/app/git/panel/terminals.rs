//! In-repository `Terminals` view: top filter header bar, two-panel split layout
//! (structured session rows in `list`, full session inspector in `detail`),
//! color-coded status markers and pills, agent adapter icons, and overflow actions.

use egui::{Align, Color32, Frame, Layout, Margin, Panel, RichText, Stroke, Ui, vec2};
use witty_protocol::{
    BranchView, GitOpen, GitSnapshot, TabContentView, TabId, TerminalId, TerminalView, WirePath,
};

use super::super::hosting::widgets;
use super::super::icons::Icon;
use super::Action;
use crate::chrome::ChromeColors;
use crate::mirror::Mirror;

mod detail;
mod list;

/// Top-level filter pill inside the Git `Terminals` view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app::git) enum TerminalsTab {
    #[default]
    All,
    Agents,
    Active,
}

/// Window-local UI state for the Git tab's `Terminals` view.
#[derive(Default)]
pub(in crate::app::git) struct TerminalsState {
    pub(in crate::app::git) sub_tab: TerminalsTab,
    pub(in crate::app::git) query: String,
    pub(in crate::app::git) status_filter: Option<witty_protocol::StatusView>,
    pub(in crate::app::git) selected: Option<TerminalId>,
    pub(in crate::app::git) compact_detail: bool,
}

impl TerminalsState {
    pub(super) fn has_filters(&self) -> bool {
        !self.query.is_empty() || self.status_filter.is_some() || self.sub_tab != TerminalsTab::All
    }

    pub(super) fn reset_filters(&mut self) {
        self.query.clear();
        self.status_filter = None;
        self.sub_tab = TerminalsTab::All;
    }
}

/// One live terminal session associated with a listed checkout.
pub(super) struct TerminalEntry<'a> {
    pub(super) term: &'a TerminalView,
    pub(super) root: &'a WirePath,
    pub(super) title: &'a str,
    pub(super) tab_index: Option<usize>,
    pub(super) pane: Option<(usize, usize)>,
    pub(super) focused_in_tab: bool,
    pub(super) cwd: Option<&'a str>,
    pub(super) scratch_shown: Option<bool>,
    pub(super) is_source: bool,
    pub(super) busy: bool,
    pub(super) activity_count: usize,
}

impl TerminalEntry<'_> {
    pub(super) fn is_agent(&self) -> bool {
        self.term.agent.is_some()
    }

    pub(super) fn is_active(&self) -> bool {
        self.status() != witty_protocol::StatusView::Idle || self.busy
    }

    /// The status it is listed under and shows.
    pub(super) fn status(&self) -> witty_protocol::StatusView {
        crate::status::listed_status(self.term)
    }

    pub(super) fn needs_attention(&self) -> bool {
        matches!(
            self.status(),
            witty_protocol::StatusView::NeedsYou
                | witty_protocol::StatusView::Failed
                | witty_protocol::StatusView::GoneQuiet
        )
    }

    pub(super) fn branch_label(&self) -> Option<String> {
        let ctx = self.term.context.as_ref()?;
        match &ctx.branch {
            BranchView::Named(name) if !name.is_empty() => Some(name.as_str().to_owned()),
            BranchView::Detached(oid) if !oid.is_empty() => Some(format!("detached @ {oid}")),
            BranchView::Unknown | BranchView::Named(_) | BranchView::Detached(_) => None,
        }
    }

    pub(super) fn relative_cwd(&self, root: &str) -> Option<String> {
        let cwd = self.cwd?;
        let rel = std::path::Path::new(cwd).strip_prefix(root).ok()?;
        let s = rel.to_string_lossy();
        (!s.is_empty()).then(|| s.into_owned())
    }

    pub(super) fn location_badge(&self) -> String {
        if let Some(shown) = self.scratch_shown {
            if shown {
                "Scratch (visible)".to_owned()
            } else {
                "Scratch (hidden)".to_owned()
            }
        } else if let Some((index, total)) = self.pane {
            format!("Pane {index}/{total}")
        } else if let Some(tab) = self.tab_index {
            format!("Tab #{tab}")
        } else {
            "Terminal".to_owned()
        }
    }

    pub(super) fn matches(&self, state: &TerminalsState, root: &str, home: Option<&str>) -> bool {
        match state.sub_tab {
            TerminalsTab::Agents if !self.is_agent() => return false,
            TerminalsTab::Active if !self.is_active() => return false,
            TerminalsTab::All | TerminalsTab::Agents | TerminalsTab::Active => {}
        }
        if let Some(status) = state.status_filter
            && self.status() != status
        {
            return false;
        }
        let query = state.query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        let contains = |s: &str| s.to_lowercase().contains(&query);
        if contains(self.root)
            || contains(self.title)
            || contains(status_label(self.status(), self.busy))
            || self.term.status_msg.as_deref().is_some_and(contains)
            || self.term.profile.as_deref().is_some_and(contains)
            || self.term.held_command.as_deref().is_some_and(contains)
            || self.cwd.is_some_and(contains)
            || self
                .cwd
                .is_some_and(|c| contains(&crate::home_path::shorten(c, home)))
            || self.relative_cwd(root).as_deref().is_some_and(contains)
            || self.branch_label().as_deref().is_some_and(contains)
            || (self.is_source && contains("source"))
            || (self.scratch_shown.is_some() && contains("scratch"))
        {
            return true;
        }
        if let Some(agent) = &self.term.agent
            && (contains(agent.name.as_str())
                || contains(agent.adapter.as_str())
                || agent.title.as_deref().is_some_and(contains)
                || agent.session_id.as_deref().is_some_and(contains))
        {
            return true;
        }
        false
    }
}

/// Count matching workspace terminals for the sidebar navigation badge.
pub(super) fn count(mirror: &Mirror, data: &GitSnapshot) -> usize {
    collect(mirror, data).len()
}

fn listed(data: &GitSnapshot, root: &WirePath) -> bool {
    data.root == *root
        || data
            .worktrees
            .iter()
            .any(|w| !w.prunable && w.path == *root)
}

/// Group the current checkout first and preserve tab order within each group.
pub(super) fn collect<'a>(mirror: &'a Mirror, data: &'a GitSnapshot) -> Vec<TerminalEntry<'a>> {
    let Some(ws) = mirror.workspace() else {
        return Vec::new();
    };
    let source = ws
        .tabs
        .get(ws.active_tab as usize)
        .and_then(|tab| match tab.content {
            TabContentView::Git { source, .. } => source,
            TabContentView::Terminals { .. } => None,
        });
    let mut out = Vec::new();
    for (tab_pos, tab) in ws.tabs.iter().enumerate() {
        let leaf_count = crate::command::tab_terms(tab).count();
        let focused = tab.focused();
        for (index, id) in crate::command::tab_terms(tab).enumerate() {
            let Some(term) = mirror.statuses().get(&id) else {
                continue;
            };
            let Some(ctx) = term.context.as_ref() else {
                continue;
            };
            let root = ctx.worktree.as_ref().unwrap_or(&ctx.repo);
            if !listed(data, root) {
                continue;
            }
            let focused_in_tab = focused == Some(id);
            let title = if tab.title.is_empty() {
                "Terminal"
            } else {
                tab.title.as_str()
            };
            out.push(TerminalEntry {
                term,
                title,
                tab_index: Some(tab_pos + 1),
                pane: (leaf_count > 1).then_some((index + 1, leaf_count)),
                focused_in_tab,
                root,
                cwd: focused_in_tab.then_some(term.cwd.as_deref()).flatten(),
                scratch_shown: None,
                is_source: Some(id) == source,
                busy: mirror.is_busy(id),
                activity_count: mirror
                    .activity_panels()
                    .get(&id)
                    .map_or(0, |p| p.entries().len()),
            });
        }
    }
    if let Some(scratch) = &ws.scratch
        && let Some(term) = mirror.statuses().get(&scratch.term)
        && let Some(ctx) = term.context.as_ref()
        && listed(data, ctx.worktree.as_ref().unwrap_or(&ctx.repo))
    {
        out.push(TerminalEntry {
            term,
            title: "Scratch Terminal",
            tab_index: None,
            pane: None,
            focused_in_tab: scratch.shown,
            cwd: None,
            root: ctx.worktree.as_ref().unwrap_or(&ctx.repo),
            scratch_shown: Some(scratch.shown),
            is_source: Some(scratch.term) == source,
            busy: mirror.is_busy(scratch.term),
            activity_count: mirror
                .activity_panels()
                .get(&scratch.term)
                .map_or(0, |p| p.entries().len()),
        });
    }
    out.sort_by_key(|e| (e.root != &data.root, e.root.as_str()));
    out
}

/// Human-readable label for a terminal's current status.
pub(super) fn status_label(status: witty_protocol::StatusView, busy: bool) -> &'static str {
    if status == witty_protocol::StatusView::Idle && busy {
        return "Running";
    }
    crate::status::marker(status).map_or("Idle", |m| m.label)
}

/// Perceptual chrome colors for a terminal status pill (ADR 0058 guarded pairs).
pub(super) fn status_badge_style(
    status: witty_protocol::StatusView,
    busy: bool,
    c: &ChromeColors,
) -> (&'static str, Color32, Color32, Color32) {
    use witty_protocol::StatusView;
    match status {
        StatusView::NeedsYou => ("Needs you", c.scope_fill, c.divider, c.scope_text),
        StatusView::Failed => ("Failed", c.card, c.card_edge, c.status_text.failed),
        StatusView::Done => ("Done", c.card, c.card_edge, c.status_text.done),
        StatusView::GoneQuiet => ("Gone quiet", c.card, c.card_edge, c.status_text.gone_quiet),
        StatusView::Working => ("Working", c.card, c.card_edge, c.status_text.working),
        StatusView::NewOutput => ("New output", c.card, c.card_edge, c.status_text.new_output),
        StatusView::Idle if busy => ("Running", c.card, c.card_edge, c.status_text.working),
        StatusView::Idle => ("Idle", c.well, c.divider, c.dim),
    }
}

/// Launch directory for "New Terminal Here" scoped to a terminal entry when valid.
pub(super) fn launch_dir(entry: &TerminalEntry<'_>) -> WirePath {
    entry
        .cwd
        .and_then(WirePath::new)
        .unwrap_or_else(|| entry.root.clone())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    ui: &mut Ui,
    tab: TabId,
    state: &mut TerminalsState,
    mirror: &Mirror,
    data: &GitSnapshot,
    c: &ChromeColors,
    compact: bool,
    home: Option<&str>,
) -> Option<Action> {
    let all = collect(mirror, data);
    let filtered: Vec<&TerminalEntry<'_>> = all
        .iter()
        .filter(|e| e.matches(state, e.root.as_str(), home))
        .collect();

    // Keep the selection valid; default to the source terminal or first visible row.
    let selected_visible = state
        .selected
        .is_some_and(|id| filtered.iter().any(|e| e.term.id == id));
    if !selected_visible {
        state.selected = filtered
            .iter()
            .find(|e| e.is_source)
            .or_else(|| filtered.first())
            .map(|e| e.term.id);
        state.compact_detail = false;
    }

    let mut action = Panel::top(("git-terminals-header", tab))
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE)
        .show(ui, |ui| draw_top_header(ui, state, &all, data, c, home))
        .inner;
    if all.is_empty() {
        return egui::CentralPanel::default()
            .frame(Frame::new().fill(c.field))
            .show(ui, |ui| draw_empty_worktree(ui, data, c))
            .inner
            .or(action);
    }

    let selected_entry = state
        .selected
        .and_then(|id| filtered.iter().copied().find(|e| e.term.id == id));

    if compact {
        let body_action = if state.compact_detail {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(c.field))
                .show(ui, |ui| {
                    detail::draw(ui, tab, state, selected_entry, mirror, c, true, home)
                })
                .inner
        } else {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(c.git_panel))
                .show(ui, |ui| {
                    list::draw(ui, tab, state, &all, &filtered, data, c, true, home)
                })
                .inner
        };
        return body_action.or(action);
    }

    let width = ui.available_width();
    let list_action = Panel::left(("git-terminals-list-panel", tab))
        .resizable(true)
        .default_size((width * 0.42).clamp(270.0, 400.0))
        .size_range(240.0..=(width * 0.54).max(240.0))
        .frame(Frame::new().fill(c.git_panel))
        .show(ui, |ui| {
            list::draw(ui, tab, state, &all, &filtered, data, c, false, home)
        })
        .inner;
    let detail_action = egui::CentralPanel::default()
        .frame(Frame::new().fill(c.field))
        .show(ui, |ui| {
            detail::draw(ui, tab, state, selected_entry, mirror, c, false, home)
        })
        .inner;
    action = detail_action.or(list_action).or(action);
    action
}

fn draw_top_header(
    ui: &mut Ui,
    state: &mut TerminalsState,
    all: &[TerminalEntry<'_>],
    data: &GitSnapshot,
    c: &ChromeColors,
    home: Option<&str>,
) -> Option<Action> {
    let mut action = None;
    let total = all.len();
    let agents = all.iter().filter(|e| e.is_agent()).count();
    let active = all.iter().filter(|e| e.is_active()).count();
    let source_id = all.iter().find(|e| e.is_source).map(|e| e.term.id);

    widgets::bar_bottom_divider(ui, c.well, Margin::symmetric(12, 8), c, |ui| {
        if ui.available_width() >= 680.0 {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                draw_subtab_pills(ui, state, total, agents, active, c);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    action = draw_header_actions(ui, source_id, data, c, home).or(action.take());
                });
            });
        } else {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                draw_subtab_pills(ui, state, total, agents, active, c);
            });
            ui.with_layout(
                Layout::right_to_left(Align::Center).with_main_wrap(true),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    action = draw_header_actions(ui, source_id, data, c, home).or(action.take());
                },
            );
        }
    });
    action
}

fn draw_subtab_pills(
    ui: &mut Ui,
    state: &mut TerminalsState,
    total: usize,
    agents: usize,
    active: usize,
    c: &ChromeColors,
) {
    for (tab, label, count) in [
        (TerminalsTab::All, "All", total),
        (TerminalsTab::Agents, "Agents", agents),
        (TerminalsTab::Active, "Active", active),
    ] {
        if widgets::pill_tab(ui, c, label, Some(count), state.sub_tab == tab).clicked()
            && state.sub_tab != tab
        {
            state.sub_tab = tab;
            state.compact_detail = false;
        }
    }
}

fn draw_header_actions(
    ui: &mut Ui,
    source_id: Option<TerminalId>,
    data: &GitSnapshot,
    c: &ChromeColors,
    home: Option<&str>,
) -> Option<Action> {
    let mut action = None;

    widgets::overflow_menu(ui, "More terminal actions", c, |ui| {
        ui.set_min_width(190.0);
        if let Some(id) = source_id
            && ui.button("Go to Source Terminal").clicked()
        {
            action = Some(Action::Focus(id));
            ui.close();
        }
        if ui.button("Copy Worktree Path").clicked() {
            ui.ctx().copy_text(data.root.to_string());
            ui.close();
        }
        if ui.button("Open Folder…").clicked() {
            action = Some(Action::Open(GitOpen::Picker, false));
            ui.close();
        }
    });

    if widgets::accent_button(ui, "New Terminal Here", c).clicked() {
        action = Some(Action::Shell(data.root.clone()));
    }

    let short_root = crate::home_path::shorten(&data.root, home);
    let pill = format!("{}  ·  {short_root}", data.branch);
    let tip = format!("Branch: {}\nWorktree: {}", data.branch, data.root);
    widgets::context_pill(ui, &pill, &tip, c);
    action
}

fn draw_empty_worktree(ui: &mut Ui, data: &GitSnapshot, c: &ChromeColors) -> Option<Action> {
    let mut action = None;
    ui.centered_and_justified(|ui| {
        Frame::new()
            .fill(c.card)
            .stroke(Stroke::new(1.0, c.card_edge))
            .corner_radius(8.0)
            .inner_margin(Margin::same(20))
            .show(ui, |ui| {
                ui.set_max_width(440.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.horizontal(|ui| {
                    let (badge, _) = ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::hover());
                    ui.painter().rect_filled(badge, 7.0, c.card_header);
                    Icon::Terminal.paint(ui, badge.center(), c.strong);
                    ui.label(
                        RichText::new("No terminals in this repository")
                            .font(crate::chrome::medium(15.0))
                            .color(c.strong),
                    );
                });
                ui.label(
                    RichText::new(
                        "Open a terminal in this worktree to run commands or launch an agent session here.",
                    )
                    .color(c.text),
                );
                if widgets::accent_button(ui, "New Terminal Here", c).clicked() {
                    action = Some(Action::Shell(data.root.clone()));
                }
            });
    });
    action
}
