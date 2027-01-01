//! The menu bar as data: the top menus by noun, each menu's entries,
//! and the chord letters that pick them from the keyboard.
//!
//! Pure: no egui types. `menus` builds the entries from the window's state
//! and draws them; menu mode walks the same tree with letters.
//!
//! Every letter is set explicitly where the entry is built (a command's
//! spec, a submenu's or list's layout row) and never depends on the window;
//! a snapshot test in `menus` pins every built-in letter. Letters are menu
//! chords (Ctrl+T, then N), so users learn them: changing a built-in one is
//! the owner's call. Choosing one for a new entry: a word start of its label
//! where one is free in its menu, else a key users already know (`0` for
//! Font Reset, as Ctrl+0; `h` and `l` to move a tab left and right); the
//! same verb takes the same letter in every menu (`c` Close, `n` New, `r`
//! Rename, `w` with Profile). `c`, `d` and `z` are never a top menu's letter
//! (`witty_config::REFUSED_TOP_LETTERS`): Ctrl+C, Ctrl+D and Ctrl+Z always
//! reach the program.

use crate::command::Command;
use crate::uncut::Uncut;

/// Which menu of the bar a [`TopMenu`] is, so building its entries is an
/// exhaustive match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuId {
    /// A new window, the palette, settings, closing the window and quitting.
    File,
    /// Copy, paste, find, select mode and the font size.
    Edit,
    /// The focused pane: split, resize, move, activity panel, close.
    Pane,
    /// Tabs: new, rename, close, move, reopen, the tab bar's look.
    Tab,
    /// The workspace: switching, the Overview, moving tabs, the scratch
    /// terminal.
    Workspace,
    /// Keyboard shortcuts, the user guides, About.
    Help,
}

/// A menu in the bar: its title and the letter that opens it in menu mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TopMenu {
    /// Which menu this is.
    pub id: MenuId,
    /// The title shown in the bar.
    pub title: &'static str,
    /// The lowercase letter that opens it.
    pub letter: char,
}

/// The bar, in order: File `f`, Edit `e`, Pane `p`, Tab `t`,
/// Workspace `w`, Help `h`.
pub const TOP_MENUS: &[TopMenu] = &[
    TopMenu {
        id: MenuId::File,
        title: "File",
        letter: 'f',
    },
    TopMenu {
        id: MenuId::Edit,
        title: "Edit",
        letter: 'e',
    },
    TopMenu {
        id: MenuId::Pane,
        title: "Pane",
        letter: 'p',
    },
    TopMenu {
        id: MenuId::Tab,
        title: "Tab",
        letter: 't',
    },
    TopMenu {
        id: MenuId::Workspace,
        title: "Workspace",
        letter: 'w',
    },
    TopMenu {
        id: MenuId::Help,
        title: "Help",
        letter: 'h',
    },
];

/// One line of a menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// What the entry says.
    pub label: String,
    /// The lowercase letter or digit that picks the entry; separators and
    /// notes have none.
    pub letter: Option<char>,
    /// The direct shortcut, as "Ctrl+Shift+T".
    pub shortcut: Option<String>,
    /// What the entry is.
    pub kind: EntryKind,
    /// Whether this submenu lists what the window has (tabs, workspaces,
    /// closed sessions, profiles), so its rows have no fixed count: drawn,
    /// it scrolls when taller than the window. Fixed submenus never do.
    pub list: bool,
    /// What the label names, when it shows that name cut: hovering the entry
    /// shows it whole.
    pub uncut: Option<Uncut>,
}

/// What a menu entry is.
#[derive(Clone, Debug, PartialEq)]
pub enum EntryKind {
    /// Runs a command.
    Command {
        /// The command; `None` when it cannot run now (the entry is shown
        /// greyed out, and there is nothing for a pick to run).
        command: Option<Command>,
    },
    /// One choice of several, with a mark on the current one.
    Radio {
        /// The command that makes this the choice.
        command: Command,
        /// Whether this is the current choice.
        selected: bool,
    },
    /// Turns something on or off, with a check mark while it is on.
    Check {
        /// The command that flips it; `None` when it cannot run now (shown
        /// greyed out).
        command: Option<Command>,
        /// Whether it is on.
        checked: bool,
    },
    /// Opens a submenu.
    Submenu(Vec<Entry>),
    /// A line between groups.
    Separator,
    /// Greyed-out text that does nothing ("Nothing closed yet").
    Note,
}

impl Entry {
    fn new(label: impl Into<String>, kind: EntryKind) -> Self {
        Self {
            label: label.into(),
            letter: None,
            shortcut: None,
            kind,
            list: false,
            uncut: None,
        }
    }

    /// An entry that runs `command`; disabled when there is none.
    #[must_use]
    pub fn command(label: impl Into<String>, command: impl Into<Option<Command>>) -> Self {
        Self::new(
            label,
            EntryKind::Command {
                command: command.into(),
            },
        )
    }

    /// A radio choice that runs `command`.
    #[must_use]
    pub fn radio(label: impl Into<String>, command: Command, selected: bool) -> Self {
        Self::new(label, EntryKind::Radio { command, selected })
    }

    /// An on/off entry that runs `command`; disabled when there is none.
    #[must_use]
    pub fn check(
        label: impl Into<String>,
        command: impl Into<Option<Command>>,
        checked: bool,
    ) -> Self {
        Self::new(
            label,
            EntryKind::Check {
                command: command.into(),
                checked,
            },
        )
    }

    /// An entry that opens a submenu of `entries`.
    #[must_use]
    pub fn submenu(label: impl Into<String>, entries: Vec<Entry>) -> Self {
        Self::new(label, EntryKind::Submenu(entries))
    }

    /// A submenu listing what the window has: its `rows` scroll when they
    /// are taller than the window.
    #[must_use]
    pub fn list(label: impl Into<String>, rows: Vec<Entry>) -> Self {
        Self {
            list: true,
            ..Self::submenu(label, rows)
        }
    }

    /// A line between groups.
    #[must_use]
    pub fn separator() -> Self {
        Self::new(String::new(), EntryKind::Separator)
    }

    /// Greyed-out text that does nothing.
    #[must_use]
    pub fn note(label: impl Into<String>) -> Self {
        Self::new(label, EntryKind::Note)
    }

    /// Sets the letter that picks the entry.
    #[must_use]
    pub fn letter(mut self, letter: impl Into<Option<char>>) -> Self {
        self.letter = letter.into();
        self
    }

    /// The command a pick runs: `None` for a disabled entry, a submenu, a
    /// separator or a note.
    #[must_use]
    pub fn runs(&self) -> Option<Command> {
        match self.kind {
            EntryKind::Command { command } | EntryKind::Check { command, .. } => command,
            EntryKind::Radio { command, .. } => Some(command),
            EntryKind::Submenu(_) | EntryKind::Separator | EntryKind::Note => None,
        }
    }

    /// Whether the entry takes a pick: one that runs a command, or a submenu.
    #[must_use]
    pub fn enabled(&self) -> bool {
        matches!(self.kind, EntryKind::Submenu(_)) || self.runs().is_some()
    }

    /// Whether the entry is the chosen one of a radio group, as the current
    /// tab in Go to Tab.
    #[must_use]
    pub fn chosen(&self) -> bool {
        matches!(self.kind, EntryKind::Radio { selected: true, .. })
    }

    /// Sets the direct shortcut text, if there is one.
    #[must_use]
    pub fn shortcut(mut self, shortcut: Option<String>) -> Self {
        self.shortcut = shortcut;
        self
    }

    /// Sets what the label names, if it shows that name cut.
    #[must_use]
    pub fn uncut(mut self, uncut: Option<Uncut>) -> Self {
        self.uncut = uncut;
        self
    }
}

/// Keys for a dynamic list: 1..9, 0, then a..z; `None` past 36.
#[must_use]
pub fn list_key(index: usize) -> Option<char> {
    list_key_without(index, None)
}

/// [`list_key`] with `skip` left out of the run, for a level that also
/// holds a row with that fixed letter; `None` past the keys left.
#[must_use]
pub fn list_key_without(index: usize, skip: Option<char>) -> Option<char> {
    const KEYS: &[u8; 36] = b"1234567890abcdefghijklmnopqrstuvwxyz";
    KEYS.iter()
        .map(|&b| char::from(b))
        .filter(|&c| Some(c) != skip)
        .nth(index)
}

#[cfg(test)]
mod tests;
