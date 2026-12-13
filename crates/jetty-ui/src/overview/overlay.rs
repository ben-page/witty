//! The overlay's state, [`OverviewState`]: the list (its rows and
//! selection, [`ListState`] in `list_state`), the preview, which follows the
//! selection ([`PreviewState`] in `preview_state`), the row menu
//! ([`RowMenu`] in `menu_state`), the keyboard's part and toolbar item, the
//! paste pin, and what the window must do ([`Effect`]s and an
//! [`OverviewDialog`]). Its keys are in `keys` and what the pointer did, and
//! how it is applied, in `feedback`. Every field is private: those files and
//! the drawing (`frame`, `toolbar`, `rows`, `row_menu`) go through methods.
//!
//! Logic only, tested without a window: the window feeds it views, keys
//! and screen updates, draws it (`frame::draw`), applies what the pointer
//! did (`apply`, after the draw) and carries out its effects.

use std::time::{Duration, Instant};

use egui::{Event, Key, Pos2};
use jetty_config::{Action, Chord, RowLayout};
use jetty_core::OverviewLayout;
use jetty_protocol::{
    AttachTo, ClientMsg, MAX_SEARCH_PATTERN, OverviewRequest, OverviewView, SessionId, SessionView,
    StatusView, TermUpdate, TerminalId, WorkspaceId, WorkspaceSummary,
};
use jetty_render::GridView;

use super::actions::{Outcome, RowAction, outcome, quit_all_text};
use super::dialogs::OverviewDialog;
use super::feedback::{ListFeedback, MenuFeedback, OverviewFacts};
use super::list_state::ListState;
use super::menu_state::{MenuStep, RowMenu};
#[cfg(test)]
use super::model::Collapsed;
use super::model::{GroupBy, ListOptions, Row, StateFilter, select_next};
use super::paste_pin::{PasteFor, PastePin};
use super::preview_state::PreviewState;
use crate::key_tags::KeyTagger;
use crate::key_units::KeyUnit;
use crate::line_field::LineField;
use crate::term_view::TermView;
use crate::window_target::WindowTarget;

/// Where the overlay's keys go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum KeyboardAt {
    /// The rows: arrows select, Enter opens.
    #[default]
    List,
    /// The toolbar: search, grouping and (in the workspace view) Show.
    Toolbar,
    /// The preview: keys are typed into the previewed terminal.
    Preview,
}

impl KeyboardAt {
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

/// The Overview overlay of one window.
pub(crate) struct OverviewState {
    /// The rows, their selection, and what they are built from.
    list: ListState,
    /// Where the keys go.
    keyboard: KeyboardAt,
    /// The toolbar's item the keys go to while the toolbar has them.
    toolbar: ToolbarItem,
    /// The previewed terminal, its screen, and the keys typed into it.
    preview: PreviewState,
    /// A dialog for the window to show.
    dialog: Option<OverviewDialog>,
    /// A Quit and End Everything list waits for the view.
    quit_all: bool,
    /// The search box's text. The only writer of the list's query: the two
    /// are equal after every key.
    field: LineField,
    /// What a requested paste is for (the preview when asked there), while
    /// its answer may arrive.
    paste_for: PastePin,
    /// The configured chords the preview does not type: the Overview's and
    /// Paste's, kept from the bindings. The Overview's closes it from any
    /// part.
    exempt: Vec<(Chord, Action)>,
    /// The open row menu.
    menu: Option<RowMenu>,
    /// What the window must do, in order.
    effects: Vec<Effect>,
    /// The window's workspace list (which repository each workspace is for).
    homes: Vec<WorkspaceSummary>,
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
        // A remembered query shows in the box and Backspace edits it.
        let field = LineField::with_text(MAX_SEARCH_PATTERN, &list.query);
        let mut s = Self {
            list: ListState::new(list, focus),
            field,
            keyboard: KeyboardAt::List,
            toolbar: ToolbarItem::Search,
            preview: PreviewState::new(focus),
            dialog: None,
            quit_all: request == OverviewRequest::ConfirmQuitAll,
            paste_for: PastePin::default(),
            exempt: Vec::new(),
            menu: None,
            effects: vec![Effect::Send(ClientMsg::SubscribeOverview { on: true })],
            homes: Vec::new(),
        };
        if focus.is_some() {
            s.effects
                .push(Effect::Send(ClientMsg::Preview { term: focus }));
        }
        s.set_bindings(bindings);
        s.sync_query();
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
        self.preview
            .term()
            .filter(|_| self.keyboard == KeyboardAt::Preview)
    }

    /// Where the keys go.
    pub(crate) fn keyboard(&self) -> KeyboardAt {
        self.keyboard
    }

    /// Moves the keys to `to` (the toolbar keeps its item).
    pub(super) fn move_keyboard(&mut self, to: KeyboardAt) {
        self.keyboard = to;
    }

    /// The toolbar's item the keys go to while the toolbar has them.
    pub(super) fn toolbar_item(&self) -> ToolbarItem {
        self.toolbar
    }

    /// Moves the keys to the toolbar's `item`.
    pub(super) fn keyboard_to_toolbar(&mut self, item: ToolbarItem) {
        self.keyboard = KeyboardAt::Toolbar;
        self.toolbar = item;
    }

    /// The list: its rows, selection, options and last drawn metrics.
    pub(super) fn list(&self) -> &ListState {
        &self.list
    }

    /// The open row menu.
    pub(crate) fn menu(&self) -> Option<&RowMenu> {
        self.menu.as_ref()
    }

    /// The open row menu, to place it.
    pub(super) fn menu_mut(&mut self) -> Option<&mut RowMenu> {
        self.menu.as_mut()
    }

    /// Closes the row menu, if open.
    pub(super) fn close_menu(&mut self) {
        self.menu = None;
    }

    /// Takes the dialog waiting for the window to show it.
    pub(crate) fn take_dialog(&mut self) -> Option<OverviewDialog> {
        self.dialog.take()
    }

    /// Asks the window for `effect`.
    pub(super) fn push_effect(&mut self, effect: Effect) {
        self.effects.push(effect);
    }

    /// The configured chords the preview does not type (the Overview's and
    /// Paste's).
    pub(super) fn exempt(&self) -> &[(Chord, Action)] {
        &self.exempt
    }

    /// Sends the release owed to the preview for `ev`, whatever the keyboard
    /// is at (see [`PreviewState::owed_release`]).
    pub(super) fn owed_release(&mut self, ev: &Event, tagger: &mut KeyTagger) {
        self.preview
            .owed_release(ev, tagger, &mut self.paste_for, &mut self.effects);
    }

    /// Types `unit` into the previewed terminal (see
    /// [`PreviewState::route`]).
    pub(super) fn type_into_preview(&mut self, unit: &KeyUnit<'_>, tagger: &mut KeyTagger) {
        self.preview.route(
            unit,
            tagger,
            &self.exempt,
            &mut self.paste_for,
            &mut self.effects,
        );
    }

    /// Types an input method's commit into the previewed terminal (see
    /// [`PreviewState::type_text`]).
    pub(crate) fn type_text_into_preview(&mut self, text: String) {
        self.preview.type_text(text, &mut self.effects);
    }

    /// The streamed screen of `term`, to draw a preedit into (see
    /// [`PreviewState::streamed_screen_mut`]).
    pub(crate) fn streamed_screen_mut(&mut self, term: TerminalId) -> Option<&mut TermView> {
        self.preview.streamed_screen_mut(term)
    }

    /// A paste asked for in the preview arrived after the keyboard left it:
    /// dropped, and the pin with it.
    pub(super) fn drop_paste(&mut self) {
        self.paste_for.clear();
    }

    /// A drawn frame's keys begin, egui's frame `frame`: a paste pin lasts
    /// only until the frame that can carry its answer (see
    /// [`PastePin::new_frame`]). The window calls it in every drawn pass,
    /// whoever has the keys.
    pub(crate) fn begin_keys(&mut self, frame: u64) {
        self.paste_for.new_frame(frame);
    }

    /// Ends the frame for the preview: the releases of its Keypad `*`
    /// presses.
    pub(crate) fn finish_keys(&mut self, tagger: &mut KeyTagger) {
        self.preview
            .finish_frame(tagger, &mut self.paste_for, &mut self.effects);
    }

    /// The preview: the previewed terminal, its stream and its heading.
    pub(crate) fn preview(&self) -> &PreviewState {
        &self.preview
    }

    /// The previewed terminal's screen (see [`PreviewState::source`]): `own`
    /// is the window's copy, passed only for a terminal in its workspace.
    pub(crate) fn screen<'a>(&'a self, own: Option<&'a TermView>) -> Option<&'a TermView> {
        self.preview.source(own)
    }

    /// Copies the part of [`screen`](Self::screen)`(own)` that fits `fit`
    /// `(cols, rows)` into the preview's grid, and returns it to prepare
    /// (see [`PreviewState::sync_shown`]).
    pub(crate) fn sync_shown(
        &mut self,
        own: Option<&TermView>,
        fit: (u16, u16),
    ) -> Option<&mut GridView> {
        let has_keyboard = self.keyboard == KeyboardAt::Preview;
        self.preview.sync_shown(own, fit, has_keyboard)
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
        if let Some(term) = self.preview.term() {
            out.push(ClientMsg::Preview { term: Some(term) });
        }
        out
    }

    /// Takes the window's workspace list, for the repository's workspace.
    pub(crate) fn set_homes(&mut self, homes: &[WorkspaceSummary]) {
        self.homes = homes.to_vec();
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

    /// Takes the list's part of what the pointer did (see
    /// [`ListState::press`]): its metrics, a press anywhere but on a row
    /// ending a row's count, as a press elsewhere in a pane does, and a
    /// press on a row. Returns whether the click ended the second press of
    /// a double click on its row.
    pub(super) fn count_clicks(&mut self, l: &ListFeedback) -> bool {
        self.list.keep_metrics(l);
        if l.pressed_elsewhere {
            self.list.end_row_count();
        }
        if let Some((i, now)) = l.press {
            self.list.press(i, now);
        }
        l.clicked.is_some_and(|i| self.list.double_clicked(i))
    }

    pub(super) fn move_selection(&mut self, delta: isize) {
        if let Some(i) = select_next(self.list.rows(), self.list.selected(), delta) {
            self.select(i);
        }
    }

    /// Moves the selection a page, `forward` or back (see
    /// [`ListState::page_target`]).
    pub(super) fn page_selection(&mut self, forward: bool) {
        if let Some(i) = self.list.page_target(forward) {
            self.select(i);
        }
    }

    /// Follows the list's selection: a row menu whose row is no longer
    /// selected closes, and the preview points at the selected terminal.
    fn follow_list(&mut self) {
        let key = self.list.selected_row().and_then(key_of);
        if self.menu.as_ref().is_some_and(|m| Some(m.row()) != key) {
            self.menu = None;
        }
        self.follow_selection();
    }

    /// Points the preview at the selected terminal row, with the row's
    /// heading (see [`PreviewState::follow`]).
    fn follow_selection(&mut self) {
        let term = match self.list.selected_row() {
            Some(Row::Terminal { id, .. }) => Some(*id),
            _ => None,
        };
        let heading = self
            .list
            .selected()
            .and_then(|i| self.list.entries().get(i))
            .map_or("", |e| e.text.heading.as_str());
        self.preview.follow(term, heading, &mut self.effects);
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

    /// Searches for `q` (blank: everything), as typed into the box.
    #[cfg(test)]
    pub(crate) fn set_query(&mut self, q: &str) {
        self.field = LineField::with_text(MAX_SEARCH_PATTERN, q);
        self.sync_query();
    }

    /// Mutable, for the keys; call [`sync_query`](Self::sync_query) after.
    pub(super) fn field_mut(&mut self) -> &mut LineField {
        &mut self.field
    }

    /// Pins the next paste to the search box.
    pub(super) fn pin_paste_to_search(&mut self) {
        self.paste_for.ask(PasteFor::Search);
    }

    /// Whether the next paste was asked for in the search box.
    pub(super) fn paste_is_for_search(&self) -> bool {
        self.paste_for.to() == Some(PasteFor::Search)
    }

    /// Makes the list's query the box's text.
    pub(super) fn sync_query(&mut self) {
        self.list.set_query(self.field.text().to_owned());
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

    /// The terminal the server streams as the preview.
    pub(crate) fn streamed(&self) -> Option<TerminalId> {
        self.preview.streamed()
    }

    /// Applies a streamed update to the preview's screen (see
    /// [`PreviewState::apply_update`]).
    pub(crate) fn apply_preview(&mut self, u: &TermUpdate) {
        self.preview.apply_update(u);
    }

    /// Takes this window's own terminals (see [`PreviewState::set_own`]).
    pub(crate) fn set_own(&mut self, terms: impl IntoIterator<Item = TerminalId>) {
        self.preview.set_own(terms, &mut self.effects);
    }

    /// Takes the streamed terminal's screen: it joined the window's
    /// workspace, whose copy it becomes.
    pub(crate) fn take_streamed_screen(&mut self) -> Option<TermView> {
        self.preview.take_screen()
    }

    /// `term`'s screen changed in the window: copy it again if previewed.
    pub(crate) fn screen_changed(&mut self, term: TerminalId) {
        self.preview.screen_changed(term);
    }

    /// `MarkSeen` for the previewed terminal once it has been looked at
    /// (see [`PreviewState::seen`]). `now` is injected.
    pub(crate) fn seen(&mut self, window_focused: bool, now: Instant) -> Vec<ClientMsg> {
        self.preview
            .seen(window_focused, now, self.list.terminals())
    }

    /// How long until the preview's dwell is over, while one runs (the
    /// window repaints then, so [`seen`](Self::seen) runs without input).
    pub(crate) fn dwell_left(&self, now: Instant) -> Option<Duration> {
        self.preview.dwell_left(now)
    }

    /// Opens the selected row's menu (at `at` when asked with the mouse),
    /// in place of any open one; nothing when the row offers nothing.
    pub(super) fn open_menu(&mut self, at: Option<Pos2>, facts: OverviewFacts) {
        let (Some(row), Some(view)) = (self.list.selected_row(), self.list.view()) else {
            return;
        };
        if let Some(menu) = RowMenu::new(row, view, &self.homes, facts.window_mode, at) {
            self.menu = Some(menu);
            if at.is_none() {
                // Beside the row: the list scrolls it into view first.
                self.list.show_selected();
            }
        }
    }

    /// A key while the row menu is open (see [`RowMenu::key`]).
    pub(super) fn menu_key(&mut self, key: Key, facts: OverviewFacts) {
        if let Some(m) = &mut self.menu {
            let step = m.key(key);
            self.take_menu_step(step, facts);
        }
    }

    /// What the pointer did to the row menu the frame drew (see
    /// [`RowMenu::apply`]). Returns whether it changed anything shown.
    pub(super) fn apply_menu(&mut self, f: MenuFeedback, facts: OverviewFacts) -> bool {
        // Closed earlier in the frame (the backdrop click on the preview, or
        // a click that selected another row): that change is already
        // reported.
        let Some(m) = &mut self.menu else {
            return false;
        };
        let step = m.apply(f);
        self.take_menu_step(step, facts)
    }

    /// Carries out what the row menu reported: it closes, and an entry it
    /// ran is chosen on the selected row. Returns whether it closed.
    fn take_menu_step(&mut self, step: MenuStep, facts: OverviewFacts) -> bool {
        match step {
            MenuStep::Stays => false,
            MenuStep::Closes => {
                self.menu = None;
                true
            }
            MenuStep::Runs(action) => {
                self.menu = None;
                self.choose(action, facts);
                true
            }
        }
    }

    /// Carries out `action` on the selected row. `facts.has_workspace` is false
    /// in a window that shows only the Overview.
    pub(crate) fn choose(&mut self, action: RowAction, facts: OverviewFacts) {
        let (Some(row), Some(view)) = (self.list.selected_row(), self.list.view()) else {
            return;
        };
        if let (RowAction::Restore | RowAction::Open, Row::Closed { session, .. }) = (action, row) {
            // The window's own reopen: it resolves the session's profile and
            // asks before running its last command again.
            self.dialog = Some(OverviewDialog::Reopen(*session));
            return;
        }
        for o in outcome(action, row, view, facts.has_workspace, facts.window_mode) {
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

/// Test-only readers: what the user sees, without a window.
#[cfg(test)]
impl OverviewState {
    /// The rows as drawn (a copy).
    pub(crate) fn rows(&self) -> Vec<Row> {
        self.list.rows().cloned().collect()
    }

    /// Each row's top in the list, then the list's height.
    pub(crate) fn row_tops(&self) -> Vec<f32> {
        let tops = self.list.entries().iter().map(|e| e.top);
        tops.chain([self.list.height()]).collect()
    }

    /// How many times the rows were rebuilt.
    pub(crate) fn rebuilds(&self) -> u64 {
        self.list.rebuilds()
    }

    /// What the user folded.
    pub(crate) fn folds(&self) -> &Collapsed {
        self.list.folds()
    }

    /// Whether the server streams `term` to this overlay as its preview.
    pub(crate) fn streams(&self, term: TerminalId) -> bool {
        self.preview.streamed() == Some(term)
    }
}
