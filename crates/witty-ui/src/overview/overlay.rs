//! The overlay's state, [`OverviewState`]: the list (its rows and selection,
//! [`ListState`] in `list_state`), the preview, which follows the selection
//! ([`PreviewState`] in `preview_state`), the row menu ([`RowMenu`] in
//! `menu_state`), the keyboard's part and toolbar item, the paste pin, and
//! what the window must do ([`Effect`]s and an [`OverviewDialog`]). Its keys
//! are in `keys` and what the pointer did, and how it is applied, in
//! `feedback`. Every field is private: those files and the drawing (`frame`,
//! `toolbar`, `rows`, `row_menu`) go through methods.
//!
//! Its list (selection, clicks, filter, grouping, folds) is the child
//! `listing`, its row menu (opening it, its keys, choosing a row action) the
//! child `menu`, the previewed terminal (its keys, screen, stream and dwell)
//! the child `previewed`.
//!
//! Logic only, tested without a window: the window feeds it views, keys and
//! screen updates, draws it (`frame::draw`), applies what the pointer did
//! (`apply`, after the draw) and carries out its effects.

mod listing;
mod menu;
mod previewed;

use witty_config::{Action, Chord};
use witty_protocol::{
    ClientMsg, MAX_SEARCH_PATTERN, OverviewRequest, OverviewView, SessionView, TerminalId,
    WorkspaceId, WorkspaceSummary,
};

use super::actions::quit_all_text;
use super::dialogs::OverviewDialog;
use super::list_state::ListState;
use super::menu_state::RowMenu;
pub(crate) use super::overlay_types::Effect;
pub use super::overlay_types::KeyboardAt;
use super::overlay_types::ToolbarItem;
use super::paste_pin::{PasteFor, PastePin};
use super::preview_state::PreviewState;
use super::row_types::ListOptions;
#[cfg(test)]
use super::row_types::{Collapsed, Row};
use crate::line_field::LineField;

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
    /// The configured chords of the Overview, Manage, Paste and the Witty mode
    /// toggle, kept from the bindings: the toggle's toggles from every part,
    /// and outside the preview the Overview's closes it and Paste's pastes
    /// into the search box, whether Witty mode is on or off (the Overview
    /// owns the keyboard there).
    exempt: Vec<(Chord, Action)>,
    /// The configured chords the preview does not type: the Overview's, and
    /// Manage and Paste while Witty mode is on (off, that key would reach a terminal,
    /// so the program gets it).
    preview_exempt: Vec<(Chord, Action)>,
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
    /// `bindings` with whether Witty mode is on (see [`Self::set_bindings`]),
    /// and the `list` options it had when last closed. Its first effect
    /// subscribes to the Overview; the next previews `focus`, so the server
    /// counts the focused pane as looked at from the start (the first
    /// selection sends a preview only if it differs).
    pub(crate) fn new(
        request: OverviewRequest,
        focus: Option<TerminalId>,
        bindings: &[(Chord, Action)],
        witty_mode: bool,
        list: ListOptions,
    ) -> Self {
        // A remembered query shows in the box and Backspace edits it. It
        // fits, so a search that was cut opens as not cut (`sync_query`).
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
            preview_exempt: Vec::new(),
            menu: None,
            effects: vec![Effect::Send(ClientMsg::SubscribeOverview { on: true })],
            homes: Vec::new(),
        };
        if focus.is_some() {
            s.effects
                .push(Effect::Send(ClientMsg::Preview { term: focus }));
        }
        s.set_bindings(bindings, witty_mode);
        s.sync_query();
        s
    }

    /// Keeps the Overview, Manage, Paste and Witty mode chords from
    /// the configured `bindings`, and the ones the preview does not type: the
    /// Overview's always, Manage and Paste only while `witty_mode` is on (the toggle's
    /// is taken before the preview sees a key). On open, on reload and when
    /// Witty mode changes.
    pub(crate) fn set_bindings(&mut self, bindings: &[(Chord, Action)], witty_mode: bool) {
        self.exempt.clear();
        self.exempt.extend(
            bindings
                .iter()
                .filter(|(_, a)| {
                    matches!(
                        a,
                        Action::OpenOverview
                            | Action::WorkspaceManager
                            | Action::AgentMessages
                            | Action::Paste
                            | Action::ToggleWittyMode
                    )
                })
                .cloned(),
        );
        self.preview_exempt.clear();
        self.preview_exempt.extend(
            self.exempt
                .iter()
                .filter(|(_, a)| witty_mode || *a == Action::OpenOverview)
                .cloned(),
        );
    }

    /// Where the keys go.
    pub(crate) fn keyboard(&self) -> KeyboardAt {
        self.keyboard
    }

    /// Moves the keys to `to`, for a key handler or a row action that hands them over (Tab, Arrow Down, a row's
    /// action). The toolbar keeps its item; to put them on a toolbar item use `keyboard_to_toolbar`. It does not
    /// follow the list's selection or close a menu.
    pub(super) fn move_keyboard(&mut self, to: KeyboardAt) {
        self.keyboard = to;
    }

    /// Moves the keys to the next part in Ctrl+Tab's order, or the previous one
    /// with `back`, past a preview that is not drawn.
    pub(super) fn cycle_keyboard(&mut self, back: bool) {
        let step = |at: KeyboardAt| if back { at.prev() } else { at.next() };
        let to = step(self.keyboard);
        self.move_keyboard(if to == KeyboardAt::Preview && !self.preview.drawn() {
            step(to)
        } else {
            to
        });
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

    /// Closes the row menu, if open: for a handler that moves the keys off it (Tab) or runs one of its actions, and
    /// for the window losing focus. It sends nothing; the menu's own keys and clicks go through the menu.
    pub(crate) fn close_menu(&mut self) {
        self.menu = None;
    }

    /// Takes the dialog waiting for the window to show it.
    pub(crate) fn take_dialog(&mut self) -> Option<OverviewDialog> {
        self.dialog.take()
    }

    /// Queues `effect` for the window, which takes the queue with `take_effects` once a frame, in order. For a
    /// handler that needs something outside the state (a message to the server, closing the Overview); the state
    /// itself changes through its own methods.
    pub(super) fn push_effect(&mut self, effect: Effect) {
        self.effects.push(effect);
    }

    /// The Overview, Manage, Paste and Witty mode chords, which the
    /// list and the search box keep whether Witty mode is on or off.
    pub(super) fn exempt(&self) -> &[(Chord, Action)] {
        &self.exempt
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

    /// What the overlay asks of a connection that just became live: the window
    /// drops messages while it is not, so a subscribe (and preview) sent
    /// while connecting never reached the server. A preview that is not drawn is
    /// not asked for.
    pub(crate) fn resubscribe(&self) -> Vec<ClientMsg> {
        let mut out = vec![ClientMsg::SubscribeOverview { on: true }];
        if let Some(term) = self.preview.looked_at() {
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

    /// The server's latest view, and a number that is another one for each view.
    pub(crate) fn view(&self) -> Option<(&OverviewView, u64)> {
        self.list.view().map(|view| (view, self.list.views()))
    }

    /// Asks for Manage or Messages, whose `action` a click or a shortcut ran: the keyboard goes there from the tabs.
    pub(super) fn leave_for(&mut self, action: Action) {
        if self.keyboard_on_tabs() {
            self.move_keyboard(KeyboardAt::List);
        }
        self.push_effect(Effect::RunAction(action));
    }

    /// Whether the keyboard is on the tabs.
    pub(crate) fn keyboard_on_tabs(&self) -> bool {
        self.keyboard == KeyboardAt::Toolbar && self.toolbar == ToolbarItem::GroupBy
    }

    /// Whether the view says that a window shows `term`'s workspace.
    pub(crate) fn shown(&self, term: TerminalId) -> bool {
        let workspaces = self.list.view().map(|v| v.workspaces.as_slice());
        workspaces.unwrap_or_default().iter().any(|ws| {
            let tabs = ws.tabs.iter().flat_map(|t| t.terminals.iter());
            ws.window.is_some() && tabs.chain(&ws.scratch_terminal).any(|t| t.view.id == term)
        })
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

    /// Searches for `q` (blank: everything), as typed into the box.
    #[cfg(test)]
    pub(crate) fn set_query(&mut self, q: &str) {
        self.field = LineField::with_text(MAX_SEARCH_PATTERN, q);
        self.sync_query();
    }

    /// Edits the search box with `edit`, which returns whether the text changed; when it did, or when only whether
    /// the box was cut changed (a full box drops a character), the list takes both. The only way to change the box,
    /// so the two never differ. Returns what `edit` did.
    pub(super) fn edit_query(&mut self, edit: impl FnOnce(&mut LineField) -> bool) -> bool {
        let was_cut = self.field.was_cut();
        let changed = edit(&mut self.field);
        if changed || self.field.was_cut() != was_cut {
            self.sync_query();
        }
        changed
    }

    /// Pins the next paste to the search box.
    pub(super) fn pin_paste_to_search(&mut self) {
        self.paste_for.ask(PasteFor::Search);
    }

    /// Whether the next paste was asked for in the search box.
    pub(super) fn paste_is_for_search(&self) -> bool {
        self.paste_for.to() == Some(PasteFor::Search)
    }

    /// Makes the list's query the box's text, and gives it whether that was cut.
    fn sync_query(&mut self) {
        let query = self.field.text().to_owned();
        self.list.set_query(query, self.field.was_cut());
    }

    /// The effects waiting for the window.
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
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

    /// The list's scroll offset, as egui reported it at the last draw.
    pub(crate) fn list_offset(&self) -> f32 {
        self.list.offset()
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
