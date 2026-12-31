//! The window's mirror of the server's model, and the layout: the workspace
//! view and what derives from it (the focused pane, the active tab's core
//! layout, the tab decorations), each terminal's screen and what the window
//! keeps per terminal beside it (busy flags, statuses and seen marks,
//! activity panels, the sizes sent, scrollbar fades), Recently closed, the
//! needs-you count, the window's ratio overrides, the terminals the Overview
//! stopped previewing, and the pane geometry laid out from all of that.
//!
//! [`Mirror`] is the one writer of all of it. A workspace view goes through
//! [`Mirror::set_workspace`], which prunes every per-terminal map and
//! derives the rest: nothing derived is refreshed from outside. A reconnect
//! replaces the whole mirror ([`Mirror::reset`]). The window (`app`) acts on
//! what a view changed ([`ViewChange`]) and asks the rest through methods.
//!
//! `git_labels` keeps recent checkout summaries across workspace switches.
//! The module `layout` lays out the pane geometry from the workspace view,
//! `statuses` holds the methods for the busy flags and statuses, `panels` those
//! for the activity panels, `route` where a screen update goes, and
//! `test_views` builds workspace views and screens for the tests of this
//! module and the window's.

use std::collections::HashMap;

use witty_config::Settings;
use witty_protocol::{
    LayoutNode, ScratchView, SessionView, TabId, TabView, TerminalId, TerminalView, WorkspaceView,
};
use witty_render::ViewKey;

use crate::activity::{ActivityPanel, PanelOpen};
use crate::command::tab_terms;
use crate::context::TabDeco;
use crate::messages::PanelPage;
use crate::panes::{RatioOverrides, Separator};
use crate::scratch::scratch_keyboard_after;
use crate::scrollbar::Fade;
use crate::term_view::{ResizeTracker, TermView};

mod git_labels;
mod layout;
mod panels;
mod route;
mod statuses;

use layout::Geometry;
pub(crate) use layout::{LayoutInput, PaneRect};
pub(crate) use route::UpdateRoute;

/// What a workspace view changed that the window acts on.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ViewChange {
    /// The terminals whose screens the view dropped (no tab shows them and
    /// they are not the scratch terminal): their renderer state goes.
    pub gone: Vec<TerminalId>,
    /// The view is of another workspace than the last one (or the first).
    pub workspace_changed: bool,
    /// The scratch terminal turned shown: it was hidden, absent or another
    /// terminal.
    pub scratch_shown: bool,
}

/// The window's copy of the terminals' statuses.
#[derive(Default)]
struct StatusState {
    /// Each terminal's status, as the server last sent it.
    terminals: HashMap<TerminalId, TerminalView>,
    /// The status each terminal was last marked seen at (see
    /// [`crate::status::seen_to_send`]).
    seen_sent: HashMap<TerminalId, witty_protocol::StatusView>,
    /// Scratch list of the terminals in view, reused every frame.
    visible: Vec<TerminalId>,
}

/// The window's activity panels: each terminal's entries, which panels
/// are open and on which page (this window's process only, ADR-0014).
#[derive(Default)]
struct ActivityState {
    /// Each terminal's panel model, created by its first `Activity`.
    panels: HashMap<TerminalId, ActivityPanel>,
    /// Which panels are open.
    open: PanelOpen,
    /// The page of each agent's panel, once chosen or shown.
    pages: HashMap<TerminalId, KeptPage>,
}

/// The page kept for a terminal's panel.
#[derive(Clone, Copy)]
struct KeptPage {
    page: PanelPage,
    /// The user picked it: it outlasts the panel's closing.
    picked: bool,
}

/// The window's copy of the server's model, and the layout.
#[derive(Default)]
pub(crate) struct Mirror {
    ws: Option<WorkspaceView>,
    /// What each tab draws of its focused terminal's git context; recomputed
    /// when a workspace view or the colour scheme arrives.
    tab_decos: Vec<TabDeco>,
    /// Last accepted summary for each Git tab in this workspace.
    pub(crate) git_labels: HashMap<TabId, crate::tabs::GitDetails>,
    previous_git: git_labels::Previous,
    /// The active tab's layout as a core layout (ratio overrides applied).
    active_layout: Option<witty_core::Layout>,
    focused: Option<TerminalId>,
    /// Temporary projection in this window. The complete tab remains authoritative.
    zoomed: Option<TerminalId>,
    terms: HashMap<TerminalId, TermView>,
    closed: Vec<SessionView>,
    /// How many terminals need the user across every workspace (0 until the
    /// server says).
    needs_you: u32,
    busy: HashMap<TerminalId, bool>,
    statuses: StatusState,
    activity: ActivityState,
    ratios: RatioOverrides,
    geom: Geometry,
    resizes: ResizeTracker,
    /// Each terminal's scrollbar fade and the `viewport_offset` it last saw (a
    /// change counts as scrolling).
    scroll_fades: HashMap<TerminalId, (Fade, u32)>,
    /// Terminals the Overview stopped previewing since the last workspace
    /// view: their late updates are dropped (see [`Mirror::update_route`]).
    stopped_previews: Vec<TerminalId>,
}

/// Whether some tab of `ws` shows terminal `t`.
pub(crate) fn shows_in_tab(ws: &WorkspaceView, t: TerminalId) -> bool {
    ws.tabs.iter().any(|tab| tab_terms(tab).any(|x| x == t))
}

/// Whether `t` is in `ws`: a tab shows it, or it is the scratch terminal
/// (hidden or not).
fn in_view(ws: &WorkspaceView, t: TerminalId) -> bool {
    ws.scratch.as_ref().is_some_and(|s| s.term == t) || shows_in_tab(ws, t)
}

/// `ws`'s active tab.
fn active_tab(ws: &WorkspaceView) -> Option<&TabView> {
    usize::try_from(ws.active_tab)
        .ok()
        .and_then(|i| ws.tabs.get(i))
}

impl Mirror {
    /// Takes a workspace view: applies the window's ratio overrides (and
    /// forgets those the server caught up with or whose split is gone),
    /// forgets every terminal the view no longer has in every map (a hidden
    /// scratch terminal is kept), follows the server's focus, derives the
    /// active layout and the tab decorations, and lays the
    /// panes out again before they are next used. Stopped previews are
    /// forgotten: their late updates have arrived by now, or the next view
    /// prunes them.
    pub(crate) fn set_workspace(
        &mut self,
        mut ws: WorkspaceView,
        settings: &Settings,
    ) -> ViewChange {
        self.ratios
            .reconcile(ws.tabs.iter().filter_map(TabView::layout));
        for tab in &mut ws.tabs {
            if let Some(layout) = tab.layout_mut() {
                self.ratios.apply(layout);
            }
        }
        let live = |t: TerminalId| in_view(&ws, t);
        let gone: Vec<TerminalId> = self.terms.keys().copied().filter(|t| !live(*t)).collect();
        for t in &gone {
            self.terms.remove(t);
        }
        self.busy.retain(|t, _| live(*t));
        self.statuses.terminals = ws
            .terminals
            .iter()
            .filter(|v| live(v.id))
            .map(|v| (v.id, v.clone()))
            .collect();
        self.statuses.seen_sent.retain(|t, _| live(*t));
        self.activity.panels.retain(|t, _| live(*t));
        self.activity.open.retain(live);
        self.activity.pages.retain(|t, _| live(*t));
        self.resizes.retain(live);
        for &term in &ws.resize_after_return {
            self.resizes.forget(term);
        }
        self.scroll_fades.retain(|t, _| live(*t));
        let prev = self.ws.as_ref();
        let change = ViewChange {
            gone,
            workspace_changed: prev.map(|w| w.id) != Some(ws.id),
            scratch_shown: scratch_keyboard_after(
                prev.and_then(|w| w.scratch.as_ref()),
                ws.scratch.as_ref(),
                false,
            ),
        };
        let tab = active_tab(&ws);
        self.focused = tab.and_then(TabView::focused);
        if self.zoomed.is_some()
            && (change.workspace_changed
                || self.zoomed != self.focused
                || prev.and_then(active_tab).map(|t| (t.id, t.layout()))
                    != tab.map(|t| (t.id, t.layout())))
        {
            self.zoomed = None;
        }
        self.active_layout = tab.and_then(|t| match witty_core::Layout::try_from(t.layout()?) {
            Ok(l) => Some(l),
            Err(e) => {
                tracing::warn!(error = %e, "server sent an invalid layout");
                None
            }
        });
        self.previous_git.reconcile(&mut self.git_labels, prev, &ws);
        self.ws = Some(ws);
        self.refresh_tab_decos(settings);
        self.stopped_previews.clear();
        self.invalidate_layout();
        change
    }

    /// Forgets everything (a reconnect: the new server's ids mean nothing),
    /// in one assignment. Returns the renderer state the old screens held,
    /// for the renderer's removal queue.
    pub(crate) fn reset(&mut self) -> impl Iterator<Item = ViewKey> + use<> {
        std::mem::take(self)
            .terms
            .into_keys()
            .map(ViewKey::Terminal)
    }

    /// The workspace shown, once its first view arrived.
    pub(crate) fn workspace(&self) -> Option<&WorkspaceView> {
        self.ws.as_ref()
    }

    /// Whether a workspace view has arrived.
    pub(crate) fn has_workspace(&self) -> bool {
        self.ws.is_some()
    }

    /// Whether `term` is in this window's workspace: a tab shows it, or it
    /// is the scratch terminal (hidden or not).
    pub(crate) fn in_workspace(&self, term: TerminalId) -> bool {
        self.ws.as_ref().is_some_and(|ws| in_view(ws, term))
    }

    /// Every terminal in this window's workspace (see
    /// [`in_workspace`](Self::in_workspace)): the scratch terminal, then each
    /// tab's.
    pub(crate) fn workspace_terms(&self) -> impl Iterator<Item = TerminalId> + '_ {
        let ws = self.ws.as_ref();
        let scratch = ws.and_then(|ws| ws.scratch.as_ref()).map(|s| s.term);
        let tabs = ws
            .into_iter()
            .flat_map(|ws| ws.tabs.iter().flat_map(tab_terms));
        scratch.into_iter().chain(tabs)
    }

    /// The active tab.
    pub(crate) fn active_tab(&self) -> Option<&TabView> {
        self.ws.as_ref().and_then(active_tab)
    }

    /// The active tab's id.
    pub(crate) fn active_tab_id(&self) -> Option<TabId> {
        self.active_tab().map(|t| t.id)
    }

    /// The scratch terminal, if it is shown.
    pub(crate) fn shown_scratch(&self) -> Option<&ScratchView> {
        self.ws.as_ref()?.scratch.as_ref().filter(|s| s.shown)
    }

    /// The focused pane: the server's, or the one this window focused since.
    pub(crate) fn focused(&self) -> Option<TerminalId> {
        self.focused
    }

    /// Focuses pane `term` here; returns whether that changed anything (the
    /// caller tells the server).
    pub(crate) fn focus(&mut self, term: TerminalId) -> bool {
        let changed = self.focused != Some(term);
        if changed {
            self.restore_panes();
        }
        self.focused = Some(term);
        changed
    }

    pub(crate) fn zoomed(&self) -> Option<TerminalId> {
        self.zoomed
    }

    pub(crate) fn restore_panes(&mut self) {
        if self.zoomed.take().is_some() {
            self.invalidate_layout();
        }
    }

    pub(crate) fn zoom_focused(&mut self) {
        self.zoomed = self.focused;
        self.invalidate_layout();
    }

    /// The active tab's layout as a core layout, ratio overrides applied;
    /// `None` without a workspace or for an invalid layout.
    pub(crate) fn active_layout(&self) -> Option<&witty_core::Layout> {
        self.active_layout.as_ref()
    }

    /// What each tab draws of its focused terminal's git context.
    pub(crate) fn tab_decos(&self) -> &[TabDeco] {
        &self.tab_decos
    }

    /// Recomputes the tab decorations when the view, palette or branch visibility changes.
    pub(crate) fn refresh_tab_decos(&mut self, settings: &Settings) {
        if let Some(ws) = &self.ws {
            let palette = &settings.colors.palette;
            crate::context::tab_decos(
                ws,
                palette,
                settings.tabs.show_agent_branches,
                &mut self.tab_decos,
            );
            if !self.git_labels.is_empty() {
                for (tab, deco) in ws.tabs.iter().zip(&mut self.tab_decos) {
                    if let Some(info) = self.git_labels.get(&tab.id) {
                        deco.branch = Some(crate::context::short_branch(&info.branch));
                        deco.tint = Some(palette[info.slot]);
                    }
                }
            }
        }
    }

    /// Update only on a snapshot accepted by the current Git view. A new server session
    /// drops the summaries, including those for other workspaces.
    pub(crate) fn git_label(
        &mut self,
        id: TabId,
        snapshot: &witty_protocol::GitSnapshot,
        settings: &Settings,
    ) {
        let next = crate::tabs::GitDetails::from(snapshot);
        let changed = self
            .git_labels
            .get(&id)
            .is_none_or(|old| old.branch != next.branch || old.slot != next.slot);
        self.git_labels.insert(id, next);
        if changed {
            self.refresh_tab_decos(settings);
        }
    }

    /// `t`'s screen.
    pub(crate) fn term(&self, t: TerminalId) -> Option<&TermView> {
        self.terms.get(&t)
    }

    /// `t`'s screen, to change in place.
    pub(crate) fn term_mut(&mut self, t: TerminalId) -> Option<&mut TermView> {
        self.terms.get_mut(&t)
    }

    /// `t`'s screen, made empty if there is none yet (an update arrived: it
    /// is kept until a workspace view without `t` prunes it).
    pub(crate) fn term_or_new(&mut self, t: TerminalId) -> &mut TermView {
        self.terms.entry(t).or_default()
    }

    /// Takes `v` as `t`'s screen (the Overview's live preview of a terminal
    /// that joined this workspace wins over any copy made here).
    pub(crate) fn adopt_term(&mut self, t: TerminalId, v: TermView) {
        self.terms.insert(t, v);
    }

    /// Every screen, to change in place.
    pub(crate) fn terms_mut(&mut self) -> impl Iterator<Item = (TerminalId, &mut TermView)> {
        self.terms.iter_mut().map(|(t, v)| (*t, v))
    }

    /// Recently closed, as the server last sent it.
    pub(crate) fn closed(&self) -> &[SessionView] {
        &self.closed
    }

    /// Takes the server's Recently closed.
    pub(crate) fn set_closed(&mut self, list: Vec<SessionView>) {
        self.closed = list;
    }

    /// How many terminals need the user across every workspace.
    pub(crate) fn needs_you(&self) -> u32 {
        self.needs_you
    }

    /// Takes the server's needs-you count.
    pub(crate) fn set_needs_you(&mut self, count: u32) {
        self.needs_you = count;
    }

    /// Records a dragged or stepped ratio for `sep` and applies it to the
    /// active tab now; the override stays until the server's view carries
    /// it.
    pub(crate) fn set_ratio(&mut self, sep: &Separator, ratio: f32) {
        self.ratios.set(sep, ratio);
        let Some(ws) = &mut self.ws else { return };
        let active = usize::try_from(ws.active_tab).unwrap_or(usize::MAX);
        if let Some(tab) = ws.tabs.get_mut(active)
            && let Some(layout) = tab.layout_mut()
            && let Some(LayoutNode::Split { ratio: r, .. }) = layout.nodes.get_mut(sep.node)
        {
            *r = ratio;
        }
        self.active_layout =
            active_tab(ws).and_then(|t| witty_core::Layout::try_from(t.layout()?).ok());
        self.invalidate_layout();
    }

    /// The size `term`'s pane of `pane` cells sends now, if any; records it
    /// as sent. The terminal's current size is its screen's here.
    /// [`ResizeTracker::to_send`] has the rules.
    pub(crate) fn size_to_send(
        &mut self,
        term: TerminalId,
        pane: (u16, u16),
        in_use: bool,
        cell_px: Option<(u16, u16)>,
    ) -> Option<(u16, u16)> {
        let now = self
            .terms
            .get(&term)
            .map(|v| (v.grid.cols(), v.grid.rows()));
        self.resizes.measured(term, pane, now, in_use, cell_px)
    }

    /// The window started being in use: a terminal sized elsewhere is taken
    /// back again ([`ResizeTracker::in_use_again`]).
    pub(crate) fn in_use_again(&mut self) {
        self.resizes.in_use_again();
    }

    /// Whether something else sized `term` since its pane's size was last
    /// seen applied ([`ResizeTracker::sized_elsewhere`]).
    pub(crate) fn sized_elsewhere(&self, term: TerminalId) -> bool {
        self.resizes.sized_elsewhere(term)
    }

    /// The size last sent for `term`.
    #[cfg(test)]
    pub(crate) fn last_resize(&self, term: TerminalId) -> Option<(u16, u16)> {
        self.resizes.last(term)
    }

    /// `term`'s scrollbar fade and the offset it last saw (`offset` for a
    /// new one).
    pub(crate) fn scroll_fade(&mut self, term: TerminalId, offset: u32) -> &mut (Fade, u32) {
        self.scroll_fades
            .entry(term)
            .or_insert((Fade::default(), offset))
    }

    /// Brings every fade's last-seen offset up to its screen's, so a bar not
    /// drawn this frame is not taken for scrolled when it comes back.
    pub(crate) fn sync_fade_offsets(&mut self) {
        for (term, (_, seen)) in &mut self.scroll_fades {
            if let Some(v) = self.terms.get(term) {
                *seen = v.viewport_offset;
            }
        }
    }

    /// Terminals the Overview stopped previewing since the last workspace
    /// view.
    #[cfg(test)]
    pub(crate) fn stopped_previews(&self) -> &[TerminalId] {
        &self.stopped_previews
    }

    /// The Overview stopped previewing `term`: its late updates are dropped
    /// until the next workspace view.
    pub(crate) fn stop_preview(&mut self, term: TerminalId) {
        if !self.stopped_previews.contains(&term) {
            self.stopped_previews.push(term);
        }
    }
}

/// What tests set up directly, where no server message says it.
#[cfg(test)]
impl Mirror {
    /// Drops `t`'s screen.
    pub(crate) fn remove_term(&mut self, t: TerminalId) {
        self.terms.remove(&t);
    }
}

#[cfg(test)]
pub(crate) mod test_views;

#[cfg(test)]
mod tests {
    use egui::{Rect, pos2};
    use witty_config::ActivityPanelSettings;
    use witty_protocol::{
        LayoutNode, ScratchView, SessionView, SplitDir, StatusView, TabView, TerminalId,
        TerminalView, WorkspaceView,
    };
    use witty_render::ViewKey;

    use super::test_views::{split, term, with_scratch};
    use super::*;

    /// The area every test lays out.
    const AREA: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1200.0, 800.0));

    /// `m` laid out in [`AREA`] at one pixel per point.
    fn lay_out(m: &mut Mirror) {
        let panel = ActivityPanelSettings::default();
        m.lay_out(
            AREA,
            &LayoutInput {
                panel: &panel,
                ppp: 1.0,
                cell_px: (8.0, 16.0),
                scratch_height: 0.4,
            },
        );
    }

    /// `t`'s status as the server sends it.
    fn status(t: TerminalId, s: StatusView) -> TerminalView {
        let mut v = TerminalView::default();
        v.id = t;
        v.status = s;
        v
    }

    /// A workspace of `tabs`, the first active, with `scratch` (its terminal
    /// and whether it is shown) and the server's `terminals`.
    fn workspace(
        tabs: Vec<TabView>,
        scratch: Option<(TerminalId, bool)>,
        terminals: &[TerminalId],
    ) -> WorkspaceView {
        let mut ws = WorkspaceView::default();
        ws.scratch = scratch.map(|(t, shown)| {
            let mut s = ScratchView::default();
            s.term = t;
            s.shown = shown;
            s
        });
        for tab in tabs {
            ws.tabs.try_push(tab).expect("within the cap");
        }
        for &t in terminals {
            ws.terminals
                .try_push(status(t, StatusView::Done))
                .expect("within the cap");
        }
        ws
    }

    /// One tab splitting `a` and `b`.
    fn split_tab(a: TerminalId, b: TerminalId) -> TabView {
        split(SplitDir::Right, a, b).tabs[0].clone()
    }

    /// One tab showing only `t`.
    fn single_tab(t: TerminalId) -> TabView {
        let mut tab = TabView::default();
        tab.content = witty_protocol::TabContentView::Terminals {
            layout: witty_protocol::LayoutView {
                nodes: [LayoutNode::Leaf(t)].into(),
            },
            focused: t,
        };
        tab
    }

    /// Gives `t` everything a terminal can hold here: a screen, a busy flag,
    /// an open activity panel, a pending resize and a scroll fade.
    fn fill(m: &mut Mirror, t: TerminalId) {
        m.term_or_new(t);
        m.set_busy(t, true);
        m.activity_panel_entry(t);
        // `None`: no agent (the panel opens for `t` alone), or the scratch
        // terminal (it has no panel to open).
        assert_eq!(
            m.toggle_activity_panel(t, &witty_config::ActivityPanelSettings::default()),
            None,
            "no agent, or the scratch terminal"
        );
        m.pick_panel_page(t, PanelPage::Messages);
        assert_eq!(m.size_to_send(t, (80, 24), false, None), Some((80, 24)));
        m.scroll_fade(t, 0);
    }

    /// Whether `t` still holds anything of [`fill`] and its status.
    fn held(m: &Mirror, t: TerminalId) -> [bool; 9] {
        [
            m.term(t).is_some(),
            m.is_busy(t),
            m.statuses().contains_key(&t),
            m.statuses.seen_sent.contains_key(&t),
            m.activity_panels().contains_key(&t),
            m.activity_panel_open(t, &witty_config::ActivityPanelSettings::default()),
            m.last_resize(t).is_some(),
            m.scroll_fades.contains_key(&t),
            m.activity.pages.contains_key(&t),
        ]
    }

    #[test]
    fn a_terminal_missing_from_the_new_view_is_forgotten_everywhere() {
        let mut m = Mirror::default();
        let all = [term(1), term(2), term(3), term(4), term(5)];
        // Tab A shows 1 and 2, tab B 4 and 5; 3 is the shown scratch terminal.
        let first = workspace(
            vec![split_tab(term(1), term(2)), split_tab(term(4), term(5))],
            Some((term(3), true)),
            &all,
        );
        m.set_workspace(first, &Settings::default());
        for t in all {
            fill(&mut m, t);
        }
        // The terminals in view (tab A and the scratch terminal) are marked seen.
        assert_eq!(m.seen_to_send(true).len(), 3);
        assert_eq!(held(&m, term(2)), [true; 9]);
        let scratch = [true, true, true, true, true, false, true, true, true];
        assert_eq!(
            held(&m, term(3)),
            scratch,
            "no panel for the scratch terminal"
        );
        assert!(!held(&m, term(4))[3], "tab B is not in view");

        // 2 closes; 4 moves into tab A; the scratch terminal is hidden. The
        // server's list still names 2: no tab shows it, so it is gone.
        let next = workspace(
            vec![split_tab(term(1), term(4)), single_tab(term(5))],
            Some((term(3), false)),
            &all,
        );
        let change = m.set_workspace(next, &Settings::default());
        assert_eq!(change.gone, [term(2)]);
        assert!(!change.workspace_changed);
        assert!(!change.scratch_shown);
        assert_eq!(held(&m, term(2)), [false; 9], "2 is forgotten everywhere");
        assert!(!m.in_workspace(term(2)));
        // A hidden scratch terminal is kept, and so is a terminal that moved tab.
        assert_eq!(held(&m, term(3)), scratch, "the hidden scratch terminal");
        assert!(m.in_workspace(term(3)));
        let moved = held(&m, term(4));
        assert_eq!(
            moved,
            [true, true, true, false, true, true, true, true, true]
        );
        assert!(m.in_workspace(term(4)));
        // Its terminals: the hidden scratch terminal, then each tab's.
        let terms: Vec<_> = m.workspace_terms().collect();
        assert_eq!(terms, [term(3), term(1), term(4), term(5)]);

        // The scratch terminal shown again turns shown; a new workspace is a change.
        let mut back = workspace(
            vec![split_tab(term(1), term(4))],
            Some((term(3), true)),
            &all,
        );
        assert!(
            m.set_workspace(back.clone(), &Settings::default())
                .scratch_shown
        );
        back.id = witty_protocol::WorkspaceId::from(9);
        let change = m.set_workspace(back, &Settings::default());
        assert!(change.workspace_changed);
        assert!(!change.scratch_shown, "it stayed shown");
    }

    #[test]
    fn a_view_with_an_invalid_layout_keeps_its_tabs_and_has_no_layout() {
        let mut m = Mirror::default();
        m.set_workspace(
            split(SplitDir::Right, term(1), term(2)),
            &Settings::default(),
        );
        lay_out(&mut m);
        assert!(m.active_layout().is_some());
        assert_eq!(m.panes().count(), 2);

        // A split with one child: no core layout can be built from it.
        let mut bad = split(SplitDir::Right, term(1), term(2));
        bad.tabs[0].layout_mut().expect("terminal tab").nodes = [
            LayoutNode::Split {
                dir: SplitDir::Right,
                ratio: 0.5,
            },
            LayoutNode::Leaf(term(1)),
        ]
        .into();
        m.set_workspace(bad, &Settings::default());
        assert_eq!(m.workspace().map(|w| w.tabs.len()), Some(1), "tabs kept");
        assert_eq!(m.focused(), Some(term(1)));
        assert!(m.active_layout().is_none(), "no stale layout");
        assert!(m.needs_layout(AREA), "laid out again before use");
        lay_out(&mut m);
        assert_eq!(m.panes().count(), 0);
        assert_eq!(m.separators(), []);
    }

    #[test]
    fn an_overlay_keeps_to_the_last_laid_out_area() {
        let window = Rect::from_min_max(pos2(0.0, 0.0), pos2(1400.0, 900.0));
        let mut m = Mirror::default();
        m.set_workspace(
            split(SplitDir::Right, term(1), term(2)),
            &Settings::default(),
        );
        // Never laid out: the window.
        assert_eq!(m.overlay_area(window), window);
        // Laid out in an area below a bar and off the window's origin.
        let area = Rect::from_min_max(pos2(0.0, 30.0), pos2(1200.0, 770.0));
        let panel = ActivityPanelSettings::default();
        m.lay_out(
            area,
            &LayoutInput {
                panel: &panel,
                ppp: 1.0,
                cell_px: (8.0, 16.0),
                scratch_height: 0.4,
            },
        );
        assert_eq!(m.overlay_area(window), area);
        // Stale: the layout does not hold, the last area still does.
        m.invalidate_layout();
        assert!(m.needs_layout(area));
        assert_eq!(m.overlay_area(window), area, "not the window");
    }

    /// The ratio of the active tab's first split.
    fn ratio(m: &Mirror) -> f32 {
        match m.workspace().map(|w| &w.tabs[0].nodes()[0]) {
            Some(LayoutNode::Split { ratio, .. }) => *ratio,
            other => panic!("not a split: {other:?}"),
        }
    }

    #[test]
    fn ratio_overrides_survive_a_view_and_die_with_their_split() {
        let mut m = Mirror::default();
        let view = || split(SplitDir::Right, term(1), term(2));
        m.set_workspace(view(), &Settings::default());
        lay_out(&mut m);
        let sep = m.separators()[0];
        m.set_ratio(&sep, 0.3);
        assert!((ratio(&m) - 0.3).abs() < 1e-6);
        assert!(m.needs_layout(AREA), "a ratio lays the panes out again");
        lay_out(&mut m);
        let left = m.pane(term(1)).expect("a pane").outer.width();
        assert!((left - 0.3 * AREA.width()).abs() < 2.0, "{left}");

        // The server has not caught up: its view still says 0.5.
        m.set_workspace(view(), &Settings::default());
        assert!((ratio(&m) - 0.3).abs() < 1e-6, "the override survives");
        // The split goes (2 closed), then comes back: the override died with it.
        let mut alone = view();
        alone.tabs[0] = single_tab(term(1));
        m.set_workspace(alone, &Settings::default());
        m.set_workspace(view(), &Settings::default());
        assert!((ratio(&m) - 0.5).abs() < 1e-6, "the server's ratio");
    }

    /// What a mirror answers, for comparing two.
    fn answers(m: &Mirror) -> String {
        format!(
            "{:?}",
            (
                (m.workspace().is_some(), m.has_workspace(), m.focused()),
                (m.needs_you(), m.closed().len(), m.is_busy(term(1))),
                (
                    m.stopped_previews(),
                    m.statuses().len(),
                    m.tab_decos().len()
                ),
                (
                    m.panes().count(),
                    m.separators().len(),
                    m.needs_layout(AREA)
                ),
                (m.active_layout().is_some(), m.last_resize(term(1))),
                (m.term(term(1)).is_some(), m.in_workspace(term(1))),
                (
                    m.activity_panel_open(term(1), &witty_config::ActivityPanelSettings::default()),
                    m.shown_scratch()
                ),
                (m.scroll_fades.len(), m.statuses.seen_sent.len()),
            )
        )
    }

    #[test]
    fn zoom_does_not_mark_a_hidden_pane_seen() {
        let mut m = Mirror::default();
        let ws = split(SplitDir::Right, term(1), term(2));
        let ws = workspace(ws.tabs.to_vec(), None, &[term(1), term(2)]);
        m.set_workspace(ws, &Settings::default());
        m.zoom_focused();
        assert_eq!(
            m.seen_to_send(true),
            [witty_protocol::ClientMsg::MarkSeen { term: term(1) }]
        );
        m.restore_panes();
        assert_eq!(
            m.seen_to_send(true),
            [witty_protocol::ClientMsg::MarkSeen { term: term(2) }]
        );
    }

    #[test]
    fn a_reset_session_answers_like_a_new_one() {
        let mut m = Mirror::default();
        let ws = with_scratch(split(SplitDir::Right, term(1), term(2)), term(3));
        let mut ws = workspace(ws.tabs.to_vec(), Some((term(3), true)), &[term(1)]);
        ws.terminals[0].status = StatusView::Done;
        m.set_workspace(ws, &Settings::default());
        lay_out(&mut m);
        for t in [term(1), term(2), term(3)] {
            fill(&mut m, t);
        }
        assert_eq!(m.seen_to_send(true).len(), 1);
        m.set_closed(vec![SessionView::default()]);
        m.set_needs_you(3);
        m.stop_preview(term(7));
        let sep = m.separators()[0];
        m.set_ratio(&sep, 0.3);
        assert!(m.focus(term(2)));
        assert_ne!(answers(&m), answers(&Mirror::default()));

        let mut keys: Vec<ViewKey> = m.reset().collect();
        keys.sort_by_key(|k| k.terminal().map(|t| t.0));
        assert_eq!(
            keys,
            [term(1), term(2), term(3)].map(ViewKey::Terminal),
            "every screen's renderer state goes"
        );
        assert_eq!(answers(&m), answers(&Mirror::default()));
        // The decision row: 0 until the new server says, not the old count.
        assert_eq!(m.needs_you(), 0);
        assert!(
            m.stopped_previews().is_empty(),
            "the new connection never subscribed"
        );
        // The old ratio does not come back with the same split.
        m.set_workspace(
            split(SplitDir::Right, term(1), term(2)),
            &Settings::default(),
        );
        assert!((ratio(&m) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn the_route_table_of_a_screen_update() {
        /// Term, in workspace, has workspace, streamed, stopped, the route.
        type Row<'a> = (
            TerminalId,
            bool,
            bool,
            Option<TerminalId>,
            &'a [TerminalId],
            UpdateRoute,
        );
        use UpdateRoute::{Drop, Preview, Window};
        let (a, b, other) = (term(3), term(4), term(9));
        let stopped = [a];
        // (term, in_workspace, has_workspace, streamed, stopped, route)
        let table: [Row; 9] = [
            // The streamed terminal's updates are the preview's.
            (a, false, true, Some(a), &[], Preview),
            // Another terminal's in-flight update after the stream moved on
            // is dropped (no copy is made); the new stream is the preview's.
            (a, false, true, Some(b), &stopped, Drop),
            (b, false, true, Some(b), &stopped, Preview),
            // A terminal whose workspace view has not arrived yet is the
            // window's.
            (other, false, true, Some(b), &stopped, Window),
            // In the workspace: always the window's.
            (a, true, true, Some(a), &stopped, Window),
            // A window with no workspace has no copy to protect: it keeps
            // the update (maybe the first full one of a terminal joining the
            // workspace it chose).
            (a, false, false, Some(b), &stopped, Window),
            // Back to the stopped one: streamed again, so the preview's even
            // if still listed as stopped.
            (a, false, true, Some(a), &stopped, Preview),
            // Nothing streamed, nothing stopped: the window's.
            (a, false, true, None, &[], Window),
            // An own terminal's stream feeds the window's copy (the overlay
            // reports no stream for it).
            (a, true, true, None, &[], Window),
        ];
        for (i, (t, inw, has, streamed, stopped, want)) in table.into_iter().enumerate() {
            assert_eq!(
                route::route(t, inw, has, streamed, stopped),
                want,
                "row {i}"
            );
        }
    }

    #[test]
    fn the_route_reads_the_mirror_s_workspace_and_stopped_previews() {
        let mut m = Mirror::default();
        // No workspace view yet: nothing is dropped.
        m.stop_preview(term(3));
        assert_eq!(m.update_route(term(3), None), UpdateRoute::Window);
        m.set_workspace(
            split(SplitDir::Right, term(1), term(2)),
            &Settings::default(),
        );
        // The view clears the stopped list: a terminal outside is the
        // streamed one's, else the window's.
        assert_eq!(m.update_route(term(3), Some(term(3))), UpdateRoute::Preview);
        assert_eq!(m.update_route(term(3), None), UpdateRoute::Window);
        m.stop_preview(term(3));
        assert_eq!(m.update_route(term(3), None), UpdateRoute::Drop);
        assert_eq!(m.update_route(term(3), Some(term(3))), UpdateRoute::Preview);
        // In the workspace: always the window's.
        assert_eq!(m.update_route(term(1), Some(term(1))), UpdateRoute::Window);
    }
}
