//! Menu mode's state machine: the menu bar driven from the keyboard.
//!
//! Pure: it reads egui's input types but draws nothing. A menu chord (Ctrl
//! or Alt, as `[menus] chord_modifiers` sets, plus a top menu's letter)
//! opens that menu; a lone Alt tap enters menu mode at the bar, and so does
//! the `menu_mode` action when it is bound (it ships unbound). Then a top
//! menu's letter opens it, an entry's plain letter (Shift ignored) runs it
//! or opens its submenu, and Esc backs out one level. While menu mode is on,
//! every key (with its text) and every `Text` event belongs to it, so
//! nothing reaches a terminal, except a key pressed with Ctrl or Alt: it
//! ends menu mode and goes on to the shortcuts and the terminal, never
//! opening a menu.
//!
//! The module `events` holds the raw events that enter or leave the mode: the
//! lone Alt tap, the menu chords, a Ctrl or Alt key, and the pointer and
//! focus events.

use egui::{Key, Modifiers};

use crate::command::Command;
use crate::menus::tree::{Entry, EntryKind, TopMenu};

mod events;

#[cfg(test)]
pub use events::menu_chord;
pub use events::{AltTap, ChordKeys, MenuInput};
pub(crate) use events::{is_kept, menu_event};

/// Where menu mode is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MenuBarMode {
    /// Menu mode is off: keys go to the terminal.
    #[default]
    Off,
    /// The bar shows its letters; no menu is open.
    Bar,
    /// A menu is open: the path of indexes, the top menu first, then the
    /// entry index of each open submenu.
    Open(Vec<usize>),
}

/// Menu mode's state: where it is, the highlighted entry, and what the
/// Alt key and the last key that ended the mode left behind.
#[derive(Debug, Default)]
pub struct MenuNav {
    /// Where menu mode is.
    pub mode: MenuBarMode,
    /// The highlighted entry of the deepest open level (`Open`), or the
    /// highlighted top menu (`Bar`); moved by the arrows.
    pub highlight: Option<usize>,
    tap: AltTap,
    /// A key just ended menu mode: its repeats (each with its text) are
    /// dropped until the next fresh key press. Its own text went with its
    /// press.
    drop_repeats: bool,
}

/// Menu mode while it is on: where it is (`Bar` or `Open`) and the
/// highlighted entry. The window keeps it in its keyboard mode
/// ([`crate::key_mode::KeyMode::Menu`]) and joins it with [`MenuKeys`] into a
/// [`MenuNav`] for each event; while that event is routed, the value left
/// behind in the keyboard mode is the default (`Off`), and the routed state
/// is put back (or the mode ends) before anything else reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuOn {
    /// Where menu mode is: `Bar` or `Open` (`Off` only while an event is
    /// routed; see above).
    pub mode: MenuBarMode,
    /// The highlighted entry (see [`MenuNav::highlight`]).
    pub highlight: Option<usize>,
}

impl MenuOn {
    /// Menu mode entered at the bar.
    #[must_use]
    pub fn bar() -> Self {
        Self {
            mode: MenuBarMode::Bar,
            highlight: None,
        }
    }

    /// Opens the submenu at entry `index` of the open level at `depth` (see
    /// [`MenuNav::open_child`]).
    pub fn open_child(&mut self, depth: usize, index: usize) {
        open_child(&mut self.mode, &mut self.highlight, depth, index);
    }
}

/// What menu mode keeps while it is off, and across the times it is on: an
/// Alt press in progress, and the repeats to drop of a key that ended the
/// mode.
#[derive(Debug, Default)]
pub struct MenuKeys {
    tap: AltTap,
    drop_repeats: bool,
}

impl MenuKeys {
    /// Forgets an Alt press in progress (focus lost, a dialog opened).
    pub fn reset_tap(&mut self) {
        self.tap.reset();
    }
}

/// What one key press did in menu mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuKey {
    /// Used by menu mode (or ignored); menu mode stays on.
    Consumed,
    /// Run this command; menu mode has ended.
    Run(Command),
    /// Menu mode ended by this key.
    Left,
}
/// The lowercase letter or digit `key` types, if it is one.
pub(super) fn key_char(key: Key) -> Option<char> {
    let mut name = key.name().chars();
    match (name.next(), name.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

/// The letter a key press picks with: a letter or digit, with or without
/// Shift, and no other modifier.
fn pick_char(key: Key, mods: Modifiers) -> Option<char> {
    if mods.alt || mods.ctrl || mods.mac_cmd {
        return None;
    }
    key_char(key)
}

/// Whether an entry can be highlighted (not a separator or a note).
fn selectable(e: &Entry) -> bool {
    !matches!(e.kind, EntryKind::Separator | EntryKind::Note)
}

/// The next selectable index after `from` (before it with `back`),
/// wrapping; from `None`, the first (or last).
fn step(entries: &[Entry], from: Option<usize>, back: bool) -> Option<usize> {
    let n = entries.len();
    if n == 0 {
        return None;
    }
    let mut i = from;
    for _ in 0..n {
        let next = wrap(i, n, back);
        if entries.get(next).is_some_and(selectable) {
            return Some(next);
        }
        i = Some(next);
    }
    None
}

/// One key press in menu mode (`mode != Off`; with it off nothing
/// changes and the key is `Consumed`).
///
/// Letters and digits, with or without Shift and with no other modifier,
/// pick the entry with that letter in the open level (the top menus in
/// `Bar`): a submenu opens, a command returns `Run` and ends the mode, a
/// disabled entry is `Consumed`. Esc goes back one level (`Open([i])` →
/// `Bar`, `Bar` → `Off` = `Left`). Up/Down move `highlight` and Enter
/// activates it; Left/Right switch top menus, or close/open a submenu.
/// Every other key is `Consumed`. The `menu_mode` chord, the Alt tap, a Ctrl
/// or Alt key and key repeats (only the arrows' act) are [`menu_event`]'s.
///
/// `open_entries(path)` gives the entries of the level `path` opens.
pub fn menu_key(
    nav: &mut MenuNav,
    tops: &[TopMenu],
    open_entries: &dyn Fn(&[usize]) -> Vec<Entry>,
    key: Key,
    mods: Modifiers,
) -> MenuKey {
    match std::mem::take(&mut nav.mode) {
        MenuBarMode::Off => MenuKey::Consumed,
        MenuBarMode::Bar => {
            nav.mode = MenuBarMode::Bar;
            bar_key(nav, tops, key, mods)
        }
        MenuBarMode::Open(mut path) => {
            let out = open_key(nav, &mut path, tops.len(), open_entries, key, mods);
            if out == MenuKey::Consumed && nav.mode == MenuBarMode::Off {
                nav.mode = MenuBarMode::Open(path);
            }
            out
        }
    }
}

/// [`menu_key`] in `Bar`: letters and arrows over the top menus.
fn bar_key(nav: &mut MenuNav, tops: &[TopMenu], key: Key, mods: Modifiers) -> MenuKey {
    let n = tops.len();
    match key {
        Key::Escape => {
            nav.leave();
            return MenuKey::Left;
        }
        Key::ArrowLeft | Key::ArrowRight if n > 0 => {
            nav.highlight = Some(wrap(nav.highlight, n, key == Key::ArrowLeft));
        }
        Key::ArrowDown | Key::Enter if n > 0 => {
            nav.open(nav.highlight.filter(|&i| i < n).unwrap_or(0));
        }
        _ => {
            if let Some(i) =
                pick_char(key, mods).and_then(|c| tops.iter().position(|t| t.letter == c))
            {
                nav.open(i);
            }
        }
    }
    MenuKey::Consumed
}

/// [`menu_key`] in `Open(path)`. `nav.mode` is `Off` on entry; it is left
/// `Off` when the caller should store `path` back as the open path, and
/// set (to `Bar`, or `Off` by a run) otherwise.
fn open_key(
    nav: &mut MenuNav,
    path: &mut Vec<usize>,
    n_tops: usize,
    open_entries: &dyn Fn(&[usize]) -> Vec<Entry>,
    key: Key,
    mods: Modifiers,
) -> MenuKey {
    let entries = open_entries(path);
    let h = nav.highlight;
    let top = path.first().copied().filter(|_| n_tops > 0);
    match key {
        Key::Escape | Key::ArrowLeft if path.len() > 1 => nav.highlight = path.pop(),
        Key::Escape => {
            nav.mode = MenuBarMode::Bar;
            nav.highlight = top;
        }
        Key::ArrowDown | Key::ArrowUp => {
            nav.highlight = step(&entries, h, key == Key::ArrowUp).or(h);
        }
        Key::ArrowRight => {
            let sub = h.filter(|&i| {
                entries
                    .get(i)
                    .is_some_and(|e| matches!(e.kind, EntryKind::Submenu(_)))
            });
            if let Some(i) = sub {
                path.push(i);
                nav.highlight = None;
            } else if let Some(top) = top {
                *path = vec![wrap(Some(top), n_tops, false)];
                nav.highlight = None;
            }
        }
        Key::ArrowLeft => {
            if let Some(top) = top {
                *path = vec![wrap(Some(top), n_tops, true)];
                nav.highlight = None;
            }
        }
        Key::Enter => {
            if let Some(i) = h {
                return activate(nav, path, &entries, i);
            }
        }
        _ => {
            let hit =
                pick_char(key, mods).and_then(|c| entries.iter().position(|e| e.letter == Some(c)));
            if let Some(i) = hit {
                return activate(nav, path, &entries, i);
            }
        }
    }
    MenuKey::Consumed
}

/// Opens the submenu at entry `index` of the open level at `depth` in `mode`
/// (see [`MenuNav::open_child`]).
fn open_child(mode: &mut MenuBarMode, highlight: &mut Option<usize>, depth: usize, index: usize) {
    if let MenuBarMode::Open(path) = mode
        && depth < path.len()
    {
        path.truncate(depth + 1);
        path.push(index);
        *highlight = None;
    }
}

/// The index after `from` (before it with `back`) among `n`, wrapping;
/// from `None`, the first (or last). `n` must not be 0.
fn wrap(from: Option<usize>, n: usize, back: bool) -> usize {
    match (from, back) {
        (None, false) => 0,
        (None, true) => n - 1,
        (Some(i), false) => (i + 1) % n,
        (Some(i), true) => (i + n - 1) % n,
    }
}

/// Picks entry `i` of the open level: a submenu opens (onto `path`), a
/// command, check or radio choice runs and ends the mode, anything else (a
/// disabled entry, which carries no command) is `Consumed`.
fn activate(nav: &mut MenuNav, path: &mut Vec<usize>, entries: &[Entry], i: usize) -> MenuKey {
    match entries.get(i).map(|e| &e.kind) {
        Some(EntryKind::Submenu(_)) => {
            path.push(i);
            nav.highlight = None;
            MenuKey::Consumed
        }
        Some(
            EntryKind::Command {
                command: Some(command),
            }
            | EntryKind::Check {
                command: Some(command),
                ..
            }
            | EntryKind::Radio { command, .. },
        ) => {
            nav.leave();
            MenuKey::Run(*command)
        }
        _ => MenuKey::Consumed,
    }
}

impl MenuNav {
    /// Whether menu mode is on.
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.mode != MenuBarMode::Off
    }

    /// Enters menu mode at the bar.
    pub fn enter(&mut self) {
        self.mode = MenuBarMode::Bar;
        self.highlight = None;
    }

    /// Opens the top menu at `index`.
    pub fn open(&mut self, index: usize) {
        self.mode = MenuBarMode::Open(vec![index]);
        self.highlight = None;
    }

    /// Opens the submenu at entry `index` of the open level at `depth` (0:
    /// the top menu), closing any deeper level, as a click on that entry
    /// does. The highlight starts over. Nothing happens unless that level
    /// is open.
    #[cfg(test)]
    pub fn open_child(&mut self, depth: usize, index: usize) {
        open_child(&mut self.mode, &mut self.highlight, depth, index);
    }

    /// Menu mode's state from its two halves: `on` while it is on (`None`:
    /// off), and what it keeps while off.
    #[must_use]
    pub fn join(on: Option<MenuOn>, keys: MenuKeys) -> Self {
        let on = on.unwrap_or_default();
        Self {
            mode: on.mode,
            highlight: on.highlight,
            tap: keys.tap,
            drop_repeats: keys.drop_repeats,
        }
    }

    /// The two halves [`Self::join`] takes: `Some` while menu mode is on.
    #[must_use]
    pub fn split(self) -> (Option<MenuOn>, MenuKeys) {
        let keys = MenuKeys {
            tap: self.tap,
            drop_repeats: self.drop_repeats,
        };
        let on = (self.mode != MenuBarMode::Off).then_some(MenuOn {
            mode: self.mode,
            highlight: self.highlight,
        });
        (on, keys)
    }

    /// Leaves menu mode.
    pub fn leave(&mut self) {
        self.mode = MenuBarMode::Off;
        self.highlight = None;
    }
}

#[cfg(test)]
mod tests;
