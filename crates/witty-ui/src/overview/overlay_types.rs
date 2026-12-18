//! The overlay's plain types: where its keys go ([`KeyboardAt`]), the
//! toolbar's item the keyboard is on ([`ToolbarItem`]), the Show menu's
//! choices ([`SHOW_FILTERS`]) and what the window does for the overlay
//! ([`Effect`]). Data and their small orderings only; `overlay` holds the
//! state that uses them.

use witty_config::Action;
use witty_protocol::{AttachTo, ClientMsg, StatusView, TerminalId, WorkspaceId};

use super::row_types::{GroupBy, StateFilter};
use crate::command::CloseQuestion;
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
    /// Finish any held keys and reported focus before the next Preview message.
    FinishPreview(TerminalId, Vec<witty_protocol::KeyEvent>),
    /// Close this terminal unless a program is running in it; `question` is asked if one is.
    CloseTerminal {
        term: TerminalId,
        question: CloseQuestion,
    },
    /// Close the overlay.
    Close,
    /// Run this shortcut action (the Overview's own binding: one owner).
    RunAction(Action),
    /// Ask for the clipboard; its text arrives as a paste for the preview.
    RequestPaste,
    /// Paste this text into the terminal: the window checks it against the
    /// terminal's paste mode and may ask first.
    Paste { term: TerminalId, text: String },
    /// A key or text is typed into this terminal next, as typing in its
    /// pane: the window returns its own scrolled-back view of the terminal to
    /// the live screen and drops a selection in it.
    Typing(TerminalId),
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
