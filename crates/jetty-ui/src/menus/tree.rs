//! The menu bar as data: the top menus by noun, each menu's entries,
//! and the chord letters that pick them from the keyboard.
//!
//! Pure: no egui types. `menus` builds the entries from the window's state
//! and draws them; menu mode walks the same tree with letters.
//!
//! Letters are auto-derived and stable: an explicit `key` wins, then the
//! first free word-start letter of the label, then any free letter, then a
//! free digit. A snapshot test in `menus` pins every built-in letter.

use std::ops::Range;

use crate::command::Command;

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
    /// An explicit letter, which wins over the derived one unless an
    /// earlier entry already claimed it.
    pub key: Option<char>,
    /// The letter that picks the entry, filled by [`assign_letters`].
    pub letter: Option<char>,
    /// The direct shortcut, as "Ctrl+Shift+T".
    pub shortcut: Option<String>,
    /// What the entry is.
    pub kind: EntryKind,
    /// Whether this submenu lists what the window has (tabs, workspaces,
    /// closed sessions, profiles), so its rows have no fixed count: drawn,
    /// it scrolls when taller than the window. Fixed submenus never do.
    pub list: bool,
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
            key: None,
            letter: None,
            shortcut: None,
            kind,
            list: false,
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

    /// Sets an explicit letter (`None` leaves it derived).
    #[must_use]
    pub fn key(mut self, key: impl Into<Option<char>>) -> Self {
        self.key = key.into();
        self
    }

    /// Sets the direct shortcut text, if there is one.
    #[must_use]
    pub fn shortcut(mut self, shortcut: Option<String>) -> Self {
        self.shortcut = shortcut;
        self
    }

    /// Whether the entry can carry a letter (not a separator or a note).
    fn takes_letter(&self) -> bool {
        !matches!(self.kind, EntryKind::Separator | EntryKind::Note)
    }
}

/// Fills `letter` for every entry, recursively: explicit `key`s first (a
/// repeated explicit key falls back to auto), then for each entry in order
/// the first free character among its words' first letters, then any letter
/// of the label, then digits 1–9, 0. Letters are lowercase ASCII;
/// separators and notes get none. Past 36 entries a level can run out, and
/// the rest get none.
pub fn assign_letters(entries: &mut [Entry]) {
    let mut taken: Vec<char> = Vec::with_capacity(entries.len());
    for e in entries.iter_mut() {
        e.letter = None;
        if !e.takes_letter() {
            continue;
        }
        let key = e
            .key
            .map(|k| k.to_ascii_lowercase())
            .filter(|k| k.is_ascii_lowercase() || k.is_ascii_digit());
        if let Some(k) = key.filter(|k| !taken.contains(k)) {
            e.letter = Some(k);
            taken.push(k);
        }
    }
    for e in entries.iter_mut() {
        if let EntryKind::Submenu(sub) = &mut e.kind {
            assign_letters(sub);
        }
        if e.letter.is_some() || !e.takes_letter() {
            continue;
        }
        let word_starts = e.label.split_whitespace().filter_map(|w| w.chars().next());
        let letters = e.label.chars();
        let digits = "1234567890".chars();
        e.letter = word_starts
            .chain(letters)
            .filter(char::is_ascii_alphabetic)
            .map(|c| c.to_ascii_lowercase())
            .chain(digits)
            .find(|c| !taken.contains(c));
        if let Some(c) = e.letter {
            taken.push(c);
        }
    }
}

/// Keys for a dynamic list: 1..9, 0, then a..z; `None` past 36.
#[must_use]
pub fn list_key(index: usize) -> Option<char> {
    const KEYS: &[u8; 36] = b"1234567890abcdefghijklmnopqrstuvwxyz";
    KEYS.get(index).map(|&b| char::from(b))
}

/// Where `letter` sits in `label`, to underline it: the first word start
/// that matches (ignoring case), else the first match anywhere. `None` when
/// the label lacks it (a list key such as `1`).
#[must_use]
pub fn letter_span(label: &str, letter: char) -> Option<Range<usize>> {
    let matches = |c: char| c.to_ascii_lowercase() == letter;
    let mut word_start = true;
    let mut first = None;
    for (i, c) in label.char_indices() {
        if matches(c) {
            let span = i..i + c.len_utf8();
            if word_start {
                return Some(span);
            }
            first.get_or_insert(span);
        }
        word_start = c.is_whitespace();
    }
    first
}

#[cfg(test)]
mod tests;
