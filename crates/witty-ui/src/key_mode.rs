//! The window's keyboard mode, and who owns the input.
//!
//! [`KeyMode`] holds what a mode needs while it is on; one value, so one
//! mode at a time is the type's. What outlives a mode stays outside it: the
//! search request ids ([`crate::search::SearchSlot`]) and menu mode's Alt-tap
//! state ([`crate::menus::mode::MenuKeys`]). [`InputOwner`] names who takes
//! the keys now; `ClientApp::input_owner` is the one place that orders them.

use witty_protocol::{TabId, TerminalId};

use crate::menus::mode::MenuOn;
use crate::search::SearchBar;
use crate::select_mode::SelectMode;

/// The window's keyboard mode. Which mode is on changes only through
/// `ClientApp::enter_mode` and `ClientApp::end_mode`, whose private
/// mutators live in `app/modes.rs`; the `_mut` getters change a mode's own
/// state, never which mode is on.
#[derive(Debug, Default)]
pub(crate) enum KeyMode {
    /// No mode: keys go to the terminal the keyboard drives.
    #[default]
    Normal,
    /// Menu mode: the menu bar driven from the keyboard, over the surface
    /// the window showed when it began. It belongs to the window, and ends
    /// when that surface changes (`ClientApp::end_stale_mode`).
    Menu(MenuOn, Over),
    /// Resize mode: the arrows move pane edges, in the tab it began in.
    Resize(TabId),
    /// The search bar, open on its terminal (it takes every event the
    /// input method does not: that types into it).
    Search(SearchBar),
    /// Select mode on its terminal (it takes every event).
    Select(SelectMode),
    /// Quick Select owns input until an item is chosen or the user cancels.
    Quick(crate::app::quick::Quick),
}

impl KeyMode {
    /// Whether a mode is on.
    pub(crate) fn is_on(&self) -> bool {
        !matches!(self, Self::Normal)
    }

    /// Whether the mode belongs to the window, not to a terminal or a tab of
    /// the server's: no mode, or menu mode.
    pub(crate) fn is_the_windows(&self) -> bool {
        matches!(self, Self::Normal | Self::Menu(..))
    }

    /// Menu mode, while on.
    pub(crate) fn menu(&self) -> Option<&MenuOn> {
        match self {
            Self::Menu(on, _) => Some(on),
            _ => None,
        }
    }

    /// Menu mode, while on, to change.
    pub(crate) fn menu_mut(&mut self) -> Option<&mut MenuOn> {
        match self {
            Self::Menu(on, _) => Some(on),
            _ => None,
        }
    }

    /// The tab resize mode began in, while on.
    pub(crate) fn resize(&self) -> Option<TabId> {
        match self {
            Self::Resize(tab) => Some(*tab),
            _ => None,
        }
    }

    /// The open search bar.
    pub(crate) fn search(&self) -> Option<&SearchBar> {
        match self {
            Self::Search(bar) => Some(bar),
            _ => None,
        }
    }

    /// The open search bar, to change.
    pub(crate) fn search_mut(&mut self) -> Option<&mut SearchBar> {
        match self {
            Self::Search(bar) => Some(bar),
            _ => None,
        }
    }

    /// Select mode, while on.
    pub(crate) fn select(&self) -> Option<&SelectMode> {
        match self {
            Self::Select(mode) => Some(mode),
            _ => None,
        }
    }

    /// Select mode, while on, to change.
    pub(crate) fn select_mut(&mut self) -> Option<&mut SelectMode> {
        match self {
            Self::Select(mode) => Some(mode),
            _ => None,
        }
    }
}

/// What the window shows besides its menu bar (above or below it): its
/// panes, or the Overview over them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Over {
    /// The panes (or, with no workspace, nothing).
    Panes,
    /// The Overview overlay.
    Overview,
}

/// Who takes the window's input now, highest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputOwner {
    /// A dialog (the palette included).
    Dialog,
    /// Menu mode, over what the window shows: the menu bar is drawn above
    /// the Overview too, so menu mode sees each event before it.
    Menu(Over),
    /// The Overview overlay.
    Overview,
    /// A keyboard mode ([`KeyMode`]) other than menu mode.
    Mode,
    /// The input method: a preedit shows, and this is the terminal the
    /// keyboard drives (`key_target`). A preedit that belonged to another
    /// terminal ends at the next input-method event or frame boundary.
    Ime(TerminalId),
    /// The terminal the keyboard drives: the focused pane, or the scratch
    /// terminal when it has the keyboard.
    Terminal(TerminalId),
    /// Nobody: no terminal has the keyboard (no workspace).
    Nobody,
}
