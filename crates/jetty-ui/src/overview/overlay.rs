//! The overlay's state: the list (its rows and selection, see
//! [`ListState`]), keyboard focus, the previewed terminal, which follows the
//! selection, the row menu, and what the window must do ([`Effect`]s and an
//! [`OverviewDialog`]).
//!
//! Logic only, tested without a window: the window feeds it views, events
//! and screen updates, draws it (`draw`), applies what the pointer did
//! (`apply`, after the draw) and carries out its effects.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::Pos2;
use jetty_config::{Action, Chord, RowLayout, WindowMode};
use jetty_core::OverviewLayout;
use jetty_protocol::{
    AttachTo, ClientMsg, OverviewRequest, OverviewView, SessionId, SessionView, StatusView,
    TermUpdate, TerminalId, WorkspaceId, WorkspaceSummary,
};
use jetty_render::GridView;

use super::actions::{Outcome, RowAction, outcome, quit_all_text, row_actions};
use super::dialogs::OverviewDialog;
use super::list_state::ListState;
#[cfg(test)]
use super::model::Collapsed;
use super::model::{GroupBy, ListOptions, Row, StateFilter, select_next};
use super::preview::PreviewGrid;
use super::row_text;
use crate::input_router::KeyRouter;
use crate::status::seen_to_send;
use crate::term_view::TermView;
use crate::window_target::WindowTarget;

/// Where the overlay's keys go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Focus {
    /// The rows: arrows select, Enter opens.
    #[default]
    List,
    /// The toolbar: search, grouping and (in the workspace view) Show.
    Toolbar,
    /// The preview: keys are typed into the previewed terminal.
    Preview,
}

impl Focus {
    /// The next one in Ctrl+Tab order: List, Toolbar, Preview, List.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::List => Self::Toolbar,
            Self::Toolbar => Self::Preview,
            Self::Preview => Self::List,
        }
    }

    /// The previous one (Ctrl+Shift+Tab).
    #[must_use]
    pub fn prev(self) -> Self {
        match self {
            Self::List => Self::Preview,
            Self::Toolbar => Self::List,
            Self::Preview => Self::Toolbar,
        }
    }
}

/// The toolbar's item the keyboard is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum ToolbarItem {
    /// The search box: typing edits the query.
    #[default]
    Search,
    /// Group by Status or Workspace: Left, Right or Space toggles.
    GroupBy,
    /// The status filter (the workspace view only): Left and Right pick.
    Show,
}

impl ToolbarItem {
    /// The next one in Tab order under grouping `group`: Search, Group by,
    /// then Show in the workspace view, back to Search.
    #[must_use]
    pub(crate) fn next(self, group: GroupBy) -> Self {
        match (self, group) {
            (Self::Search, _) => Self::GroupBy,
            (Self::GroupBy, GroupBy::Workspace) => Self::Show,
            (Self::GroupBy | Self::Show, _) => Self::Search,
        }
    }

    /// The previous one (Shift+Tab).
    #[must_use]
    pub(crate) fn prev(self, group: GroupBy) -> Self {
        match (self, group) {
            (Self::Search, GroupBy::Workspace) => Self::Show,
            (Self::Search, GroupBy::Status) | (Self::Show, _) => Self::GroupBy,
            (Self::GroupBy, _) => Self::Search,
        }
    }
}

/// The Show menu's choices (the workspace view's filter), in order.
pub(super) const SHOW_FILTERS: [StateFilter; 7] = [
    StateFilter::All,
    StateFilter::Only(StatusView::NeedsYou),
    StateFilter::Only(StatusView::Failed),
    StateFilter::Only(StatusView::Done),
    StateFilter::Only(StatusView::Working),
    StateFilter::Only(StatusView::GoneQuiet),
    StateFilter::Only(StatusView::NewOutput),
];

/// How long a preview is on screen in a focused window before it counts as
/// seen.
pub(crate) const SEEN_DWELL: Duration = Duration::from_secs(1);

/// Something the window does for the overlay.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Effect {
    /// Send this message.
    Send(ClientMsg),
    /// Close the overlay.
    Close,
    /// Run this shortcut action (the Overview's own binding: one owner).
    RunAction(Action),
    /// Ask for the clipboard; its text arrives as a paste for the preview.
    RequestPaste,
    /// Paste this text into the terminal: the window checks it against the
    /// terminal's paste mode and may ask first.
    Paste { term: TerminalId, text: String },
    /// Show this notice.
    Notice(String),
    /// Raise the window showing this terminal (with an activation token).
    Reveal(TerminalId),
    /// Raise the window showing this workspace as it is, with an activation
    /// token.
    RaiseWorkspace(WorkspaceId),
    /// Attach this window, which has no workspace, to this one.
    AttachHere(AttachTo),
    /// Open a window for this target.
    Launch(WindowTarget),
    /// Close this window, which has no workspace.
    CloseWindow,
    /// The server stops streaming this terminal: updates for it still in
    /// flight are dropped (see `Mirror::update_route`).
    StreamStopped(TerminalId),
}

/// What identifies a selectable row across rebuilds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowKey {
    Terminal(TerminalId),
    Workspace(WorkspaceId),
    Closed(SessionId),
    ClosedHeader,
    QuietHeader,
}

pub(super) fn key_of(r: &Row) -> Option<RowKey> {
    match r {
        Row::Terminal { id, .. } => Some(RowKey::Terminal(*id)),
        Row::Workspace { id, .. } => Some(RowKey::Workspace(*id)),
        Row::Closed { session, .. } => Some(RowKey::Closed(*session)),
        Row::ClosedHeader { .. } => Some(RowKey::ClosedHeader),
        Row::QuietHeader { .. } => Some(RowKey::QuietHeader),
        Row::Notice { .. } | Row::Group { .. } | Row::StatusHeader { .. } => None,
    }
}

/// The open row menu.
pub(super) struct RowMenu {
    /// The row it is for.
    key: RowKey,
    /// Its entries, in order, with their labels.
    pub(super) actions: Vec<RowAction>,
    pub(super) labels: Vec<String>,
    /// The entry the keyboard is on.
    pub(super) highlight: usize,
    /// Where it was asked for with the mouse; `None`: beside the row.
    pub(super) at: Option<Pos2>,
    /// Not drawn yet: the click that opened it is not a click elsewhere.
    pub(super) fresh: bool,
}

/// The Overview overlay of one window.
pub(crate) struct OverviewState {
    /// The rows, their selection, and what they are built from.
    pub(super) list: ListState,
    /// Where the keys go.
    pub(crate) focus: Focus,
    /// The toolbar's item the keys go to while the toolbar has them.
    pub(crate) toolbar: ToolbarItem,
    /// The terminal the preview shows (the selected terminal row's).
    pub(crate) preview: Option<TerminalId>,
    /// The previewed terminal's screen as the server streams it, for a
    /// terminal outside this window's workspace.
    pub(crate) preview_view: Option<TermView>,
    /// A dialog for the window to show.
    pub(crate) dialog: Option<OverviewDialog>,
    /// The part of the previewed grid the window draws.
    pub(crate) shown: PreviewGrid,

    /// The preview's heading, rebuilt when the preview or rows change.
    pub(super) title: String,
    /// The terminal the server streams as the preview: the previewed one
    /// unless it is this window's own (whose screen the window has).
    streamed: Option<TerminalId>,
    /// A Quit and End Everything list waits for the view.
    quit_all: bool,
    /// The terminal a requested paste is for (the preview when asked).
    pub(super) paste_for: Option<TerminalId>,
    /// The configured chords the preview does not type: the Overview's and
    /// Paste's, kept from the bindings.
    pub(super) exempt: Vec<(Chord, Action)>,
    pub(super) menu: Option<RowMenu>,
    pub(super) keys: KeyRouter,
    seen_sent: HashMap<TerminalId, StatusView>,
    /// The previewed terminal and since when it has been on screen in the
    /// focused window (see [`SEEN_DWELL`]).
    dwell: Option<(TerminalId, Instant)>,
    /// The previewed terminal was typed or pasted into: it is seen at once.
    pub(super) typed: Option<TerminalId>,
    pub(super) effects: Vec<Effect>,
    /// The window's workspace list (which repository each workspace is for).
    homes: Vec<WorkspaceSummary>,
    /// The window mode: single window mode offers no Move to New Window.
    window_mode: WindowMode,
}

impl OverviewState {
    /// The overlay as it opens for `request`, with `focus` (the window's
    /// focused terminal) to select once the rows arrive, the configured
    /// `bindings` and the `list` options it had when last closed. Its first
    /// effect subscribes to the Overview; the next previews `focus`, so the
    /// server counts the focused pane as looked at from the start (the
    /// first selection sends a preview only if it differs).
    pub(crate) fn new(
        request: OverviewRequest,
        focus: Option<TerminalId>,
        bindings: &[(Chord, Action)],
        list: ListOptions,
    ) -> Self {
        let mut s = Self {
            list: ListState::new(list, focus),
            focus: Focus::List,
            toolbar: ToolbarItem::Search,
            preview: focus,
            preview_view: None,
            dialog: None,
            shown: PreviewGrid::default(),
            title: String::new(),
            streamed: None,
            quit_all: request == OverviewRequest::ConfirmQuitAll,
            paste_for: None,
            exempt: Vec::new(),
            menu: None,
            keys: KeyRouter::default(),
            seen_sent: HashMap::new(),
            dwell: None,
            typed: None,
            effects: vec![Effect::Send(ClientMsg::SubscribeOverview { on: true })],
            homes: Vec::new(),
            window_mode: WindowMode::default(),
        };
        if focus.is_some() {
            s.effects
                .push(Effect::Send(ClientMsg::Preview { term: focus }));
        }
        s.set_bindings(bindings);
        s
    }

    /// Keeps the chords the preview does not type (the Overview's and
    /// Paste's) from the configured `bindings`; on open and on reload.
    pub(crate) fn set_bindings(&mut self, bindings: &[(Chord, Action)]) {
        self.exempt.clear();
        self.exempt.extend(
            bindings
                .iter()
                .filter(|(_, a)| matches!(a, Action::OpenOverview | Action::Paste))
                .cloned(),
        );
    }

    /// The terminal the keyboard types into: the previewed one while the
    /// keys are in the preview, else none (the list and filter take them).
    #[must_use]
    pub(crate) fn typing_target(&self) -> Option<TerminalId> {
        self.preview.filter(|_| self.focus == Focus::Preview)
    }

    /// The previewed terminal's screen: `own`, the window's copy when the
    /// terminal is in its workspace, else the streamed one. A window copy of
    /// a terminal outside the workspace is never passed (it would be stale).
    pub(crate) fn screen<'a>(&'a self, own: Option<&'a TermView>) -> Option<&'a TermView> {
        Self::pick(own, self.preview_view.as_ref())
    }

    /// The one choice of the preview's screen, for paint ([`screen`](Self::screen))
    /// and prepare ([`sync_shown`](Self::sync_shown)): `own` if there is
    /// one, else the `streamed` screen.
    fn pick<'a>(own: Option<&'a TermView>, streamed: Option<&'a TermView>) -> Option<&'a TermView> {
        own.or(streamed)
    }

    /// Copies the part of [`screen`](Self::screen)`(own)` that fits `fit`
    /// `(cols, rows)` into the preview's grid, and returns it to prepare;
    /// `None` with nothing previewed or no screen for it.
    pub(crate) fn sync_shown(
        &mut self,
        own: Option<&TermView>,
        fit: (u16, u16),
    ) -> Option<&mut GridView> {
        let term = self.preview?;
        let src = Self::pick(own, self.preview_view.as_ref())?;
        self.shown.sync(term, &src.grid, fit);
        Some(&mut self.shown.grid)
    }

    /// Opened again while open: a Quit and End Everything request raises
    /// its list (once the view is in).
    pub(crate) fn request(&mut self, request: OverviewRequest) {
        if request == OverviewRequest::ConfirmQuitAll {
            self.quit_all = true;
            self.offer_quit_all();
        }
    }

    /// What closing sends: the subscription and the preview stop (the
    /// server keeps a window subscribed until it says so).
    pub(crate) fn closing() -> [ClientMsg; 2] {
        [
            ClientMsg::SubscribeOverview { on: false },
            ClientMsg::Preview { term: None },
        ]
    }

    /// What the overlay asks of a link that just became live: the window
    /// drops messages while it is not, so a subscribe (and preview) sent
    /// while connecting never reached the server.
    pub(crate) fn resubscribe(&self) -> Vec<ClientMsg> {
        let mut out = vec![ClientMsg::SubscribeOverview { on: true }];
        if let Some(term) = self.preview {
            out.push(ClientMsg::Preview { term: Some(term) });
        }
        out
    }

    /// Takes the window's workspace list, for the repository's workspace.
    pub(crate) fn set_homes(&mut self, homes: &[WorkspaceSummary]) {
        self.homes = homes.to_vec();
    }

    /// Takes the window mode (single window mode offers no Move to New
    /// Window, and Shift+Enter does nothing).
    pub(crate) fn set_window_mode(&mut self, mode: WindowMode) {
        self.window_mode = mode;
    }

    /// Whether this window offers Move to New Window.
    pub(super) fn opens_windows(&self) -> bool {
        crate::command::opens_windows(self.window_mode)
    }

    /// Takes a new view from the server.
    pub(crate) fn set_view(&mut self, view: OverviewView) {
        self.list.set_view(view);
        self.offer_quit_all();
    }

    fn offer_quit_all(&mut self) {
        if self.quit_all
            && let Some(v) = self.list.view()
        {
            self.quit_all = false;
            self.dialog = Some(OverviewDialog::QuitAll {
                text: quit_all_text(v),
            });
        }
    }

    /// Something the rows depend on outside the view changed (Recently
    /// closed, the window's workspace): rebuild at the next refresh.
    pub(crate) fn invalidate(&mut self) {
        self.list.invalidate();
    }

    /// Rebuilds the rows if anything they depend on changed (see
    /// [`ListState::refresh`]): `closed` is Recently closed, `mine` the
    /// workspace this window shows. The preview follows the selection, and
    /// a row menu whose row is no longer selected closes. Returns whether
    /// it rebuilt.
    pub(crate) fn refresh(&mut self, closed: &[SessionView], mine: Option<WorkspaceId>) -> bool {
        if !self.list.refresh(closed, mine) {
            return false;
        }
        // Before the first view there are no rows: the preview stays on the
        // window's focused terminal.
        if self.list.view().is_some() {
            self.follow_list();
        }
        true
    }

    /// Ends a click sequence's hold: the next refresh rebuilds what waited
    /// (a press elsewhere, a fold, a key, the window hidden).
    pub(crate) fn release_rows(&mut self) {
        self.list.release_rows();
    }

    /// Ends the hold once a press at `now` (egui seconds) could no longer
    /// continue its click sequence, and returns how long a rebuild that
    /// waits for it still waits.
    pub(crate) fn rows_held(&mut self, now: f64) -> Option<Duration> {
        self.list.rows_held(now)
    }

    /// The rows as drawn (a copy).
    #[cfg(test)]
    pub(crate) fn rows(&self) -> Vec<Row> {
        self.list.rows().cloned().collect()
    }

    /// Each row's top in the list, then the list's height.
    #[cfg(test)]
    pub(crate) fn row_tops(&self) -> Vec<f32> {
        let tops = self.list.entries().iter().map(|e| e.top);
        tops.chain([self.list.height()]).collect()
    }

    /// How many times the rows were rebuilt.
    #[cfg(test)]
    pub(crate) fn rebuilds(&self) -> u64 {
        self.list.rebuilds()
    }

    /// What the user folded.
    #[cfg(test)]
    pub(crate) fn folds(&self) -> &Collapsed {
        self.list.folds()
    }

    /// The selected row.
    pub(crate) fn selected_row(&self) -> Option<&Row> {
        self.list.selected_row()
    }

    /// Selects row `i` if it can be selected (terminals, workspaces, closed
    /// sessions): the preview follows.
    pub(crate) fn select(&mut self, i: usize) {
        if self.list.select(i) {
            self.follow_list();
        }
    }

    pub(super) fn move_selection(&mut self, delta: isize) {
        if let Some(i) = select_next(self.list.rows(), self.list.selected(), delta) {
            self.select(i);
        }
    }

    /// Follows the list's selection: a row menu whose row is no longer
    /// selected closes, and the preview points at the selected terminal.
    fn follow_list(&mut self) {
        let key = self.list.selected_row().and_then(key_of);
        if self.menu.as_ref().is_some_and(|m| Some(m.key) != key) {
            self.menu = None;
        }
        self.follow_selection();
    }

    /// Points the preview at the selected terminal row and tells the server
    /// which terminal it is, own or not: the server counts only the preview
    /// as looked at while the Overview covers the panes, and streams it
    /// unless one of this window's visible panes shows it. Updates of an own
    /// terminal go to the window's copy, which is the screen the preview
    /// reads for it (so an own terminal in a background tab shows live);
    /// [`streamed`](Self::streamed) tracks only other workspaces' terminals.
    fn follow_selection(&mut self) {
        let (preview, own) = match self.list.selected_row() {
            Some(Row::Terminal { id, here, .. }) => (Some(*id), *here),
            _ => (None, false),
        };
        let changed = preview != self.preview;
        if changed {
            self.preview = preview;
            self.typed = None;
            // A release owed to the old preview must not reach the new one.
            self.keys.forget();
            self.shown.mark_stale();
        }
        self.title = self
            .list
            .selected()
            .and_then(|i| self.list.entries().get(i))
            .filter(|_| preview.is_some())
            .map_or_else(String::new, |e| e.text.heading.clone());
        let stream = preview.filter(|_| !own);
        let restream = stream != self.streamed;
        if restream {
            if let Some(old) = self.streamed {
                self.effects.push(Effect::StreamStopped(old));
            }
            self.streamed = stream;
            self.preview_view = None;
        }
        if changed || restream {
            self.effects
                .push(Effect::Send(ClientMsg::Preview { term: preview }));
        }
    }

    /// Shows only the terminals `filter` matches.
    pub(crate) fn set_filter(&mut self, filter: StateFilter) {
        self.list.set_filter(filter);
    }

    /// The grouping, filter and search, for the window to keep while the
    /// overlay is closed.
    pub(crate) fn list_options(&self) -> ListOptions {
        self.list.options().clone()
    }

    /// The layout every window opens with: the grouping and the Quiet and
    /// Recently closed folds (the Show filter and the search stay with this
    /// window, see [`OverviewLayout`]).
    pub(crate) fn layout(&self) -> OverviewLayout {
        self.list.layout()
    }

    /// Takes the remembered `layout`, as it opens.
    pub(crate) fn set_layout(&mut self, layout: OverviewLayout) {
        self.set_group(layout.group.into());
        self.list.set_folds(layout);
    }

    /// Groups the list by `g`. The filter is kept for the workspace view;
    /// the status view has no Show, so the keyboard leaves it.
    pub(crate) fn set_group(&mut self, g: GroupBy) {
        self.list.set_group(g);
        if g == GroupBy::Status && self.toolbar == ToolbarItem::Show {
            self.toolbar = ToolbarItem::GroupBy;
        }
    }

    /// Searches for `q` (blank: everything).
    pub(crate) fn set_query(&mut self, q: String) {
        self.list.set_query(q);
    }

    /// Whether Clear all has something to clear: some terminal in any
    /// workspace is Done, Failed or New output.
    pub(crate) fn clearable(&self) -> bool {
        self.list.clearable()
    }

    /// Clear all: every terminal's Done, Failed and New output is marked
    /// seen (the server's `MarkAllSeen`); nothing when there is none.
    pub(crate) fn clear_all(&mut self) {
        if self.list.clearable() {
            self.effects.push(Effect::Send(ClientMsg::MarkAllSeen));
        }
    }

    /// Sets the user's home folder, which rows show as `~`.
    pub(crate) fn set_home(&mut self, home: Option<String>) {
        self.list.set_home(home);
    }

    /// Which rows take two lines, as the `[overview] rows` setting `layout`
    /// and the list's width `list_w` say (see `row_text::lines`): the row tops
    /// follow when it changes. Set before each draw.
    pub(crate) fn set_lines(&mut self, layout: RowLayout, list_w: f32) {
        self.list.set_lines(layout, list_w);
    }

    /// Folds or opens a workspace section.
    pub(crate) fn toggle_workspace(&mut self, id: WorkspaceId) {
        self.list.toggle_workspace(id);
    }

    /// Folds or opens Recently closed.
    pub(crate) fn toggle_closed(&mut self) {
        self.list.toggle_closed();
    }

    /// Folds or opens Quiet.
    pub(crate) fn toggle_quiet(&mut self) {
        self.list.toggle_quiet();
    }

    /// The effects waiting for the window.
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// Whether the server streams `term` to this overlay as its preview.
    #[cfg(test)]
    pub(crate) fn streams(&self, term: TerminalId) -> bool {
        self.streamed == Some(term)
    }

    /// The terminal the server streams as the preview.
    pub(crate) fn streamed(&self) -> Option<TerminalId> {
        self.streamed
    }

    /// Applies a streamed update to the preview's screen.
    pub(crate) fn apply_preview(&mut self, u: &TermUpdate) {
        self.preview_view
            .get_or_insert_with(TermView::default)
            .apply(u);
        self.shown.mark_stale();
    }

    /// `term`'s screen changed in the window: copy it again if previewed.
    pub(crate) fn screen_changed(&mut self, term: TerminalId) {
        if self.preview == Some(term) {
            self.shown.mark_stale();
        }
    }

    /// `MarkSeen` for the previewed terminal (see [`seen_to_send`]) once it
    /// has been on screen for [`SEEN_DWELL`] while the window has focus, or
    /// at once after a key or paste was typed into it. Selecting a row
    /// alone never clears its status, so walking the list (or a filter
    /// that the clearing would drain) marks nothing. `now` is injected.
    pub(crate) fn seen(&mut self, window_focused: bool, now: Instant) -> Vec<ClientMsg> {
        let looked_at = self.preview.filter(|_| window_focused);
        match looked_at {
            None => self.dwell = None,
            Some(t) if self.dwell.is_none_or(|(d, _)| d != t) => self.dwell = Some((t, now)),
            Some(_) => {}
        }
        let ready = looked_at.filter(|t| {
            self.typed == Some(*t)
                || self
                    .dwell
                    .is_some_and(|(_, since)| now.saturating_duration_since(since) >= SEEN_DWELL)
        });
        seen_to_send(
            window_focused,
            ready.as_slice(),
            self.list.terminals(),
            &mut self.seen_sent,
        )
    }

    /// How long until the preview's dwell is over, while one runs (the
    /// window repaints then, so [`seen`](Self::seen) runs without input).
    pub(crate) fn dwell_left(&self, now: Instant) -> Option<Duration> {
        let (_, since) = self.dwell?;
        SEEN_DWELL
            .checked_sub(now.saturating_duration_since(since))
            .filter(|d| !d.is_zero())
    }

    /// The open row menu's entries.
    #[cfg(test)]
    pub(crate) fn menu_actions(&self) -> Option<&[RowAction]> {
        self.menu.as_ref().map(|m| m.actions.as_slice())
    }

    /// Opens the selected row's menu (at `at` when asked with the mouse).
    pub(super) fn open_menu(&mut self, at: Option<Pos2>) {
        let (Some(row), Some(view)) = (self.list.selected_row(), self.list.view()) else {
            return;
        };
        let Some(key) = key_of(row) else { return };
        let actions = row_actions(row, view, &self.homes, self.window_mode);
        if actions.is_empty() {
            return;
        }
        let labels = actions
            .iter()
            .map(|a| row_text::action_label(*a, view))
            .collect();
        self.menu = Some(RowMenu {
            key,
            actions,
            labels,
            highlight: 0,
            at,
            fresh: true,
        });
    }

    /// Runs entry `i` of the open row menu, closing it.
    pub(super) fn run_menu_entry(&mut self, i: usize, has_workspace: bool) {
        if let Some(a) = self.menu.take().and_then(|m| m.actions.get(i).copied()) {
            self.choose(a, has_workspace);
        }
    }

    /// Carries out `action` on the selected row. `has_workspace` is false in
    /// a window that shows only the Overview.
    pub(crate) fn choose(&mut self, action: RowAction, has_workspace: bool) {
        let (Some(row), Some(view)) = (self.list.selected_row(), self.list.view()) else {
            return;
        };
        if let (RowAction::Restore | RowAction::Open, Row::Closed { session, .. }) = (action, row) {
            // The window's own reopen: it resolves the session's profile and
            // asks before running its last command again.
            self.dialog = Some(OverviewDialog::Reopen(*session));
            return;
        }
        for o in outcome(action, row, view, has_workspace, self.window_mode) {
            let effect = match o {
                Outcome::Send(m) => Effect::Send(m),
                Outcome::RevealWithToken(t) => Effect::Reveal(t),
                Outcome::RaiseWithToken(ws) => Effect::RaiseWorkspace(ws),
                Outcome::AttachHere(to) => Effect::AttachHere(to),
                Outcome::Launch(target) => Effect::Launch(target),
                Outcome::CloseOverlay => Effect::Close,
                Outcome::CloseWindow => Effect::CloseWindow,
                Outcome::Confirm { text, then } => {
                    self.dialog = Some(OverviewDialog::ConfirmEnd { text, then });
                    continue;
                }
                Outcome::RenameDialog(tab) => {
                    let title = view
                        .workspaces
                        .iter()
                        .flat_map(|w| &w.tabs)
                        .find(|t| t.id == tab)
                        .map_or_else(String::new, |t| t.title.to_string());
                    self.dialog = Some(OverviewDialog::Rename { tab, title });
                    continue;
                }
                Outcome::RerunDialog(session) => {
                    self.dialog = Some(OverviewDialog::Reopen(session));
                    continue;
                }
            };
            self.effects.push(effect);
        }
    }
}
