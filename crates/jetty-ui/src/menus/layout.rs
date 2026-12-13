//! The bar's menus: each is a list of table commands, separators, fixed
//! submenus and the lists the window has ([`layout`]), built into entries
//! from the command table and the window's facts ([`build`]).
//!
//! A table command's label, letter, shortcut and command come from its
//! spec. One the window does not offer (`available`: single window mode
//! leaves out New Window and Move Tab to New Window) is left out; one that
//! cannot act now (`resolve` gives nothing) is disabled and carries no
//! command. So every built-in entry a window offers is always present, and
//! its letter never depends on the window's state.

use std::borrow::Cow;

use jetty_config::{Action, TabPosition, TabStyle};
use jetty_protocol::TabView;

use super::{closed_label, context::panel_item_label};
use crate::chords::{chord_label, profile_chord_label};
use crate::command::{Command, CommandId, Offer, SwitcherEntry, WindowFacts, WorkspaceChoice};
use crate::menus::tree::{Entry, EntryKind, MenuId, list_key, list_key_without};
use crate::workspaces::entry_label;

// Short names for the layouts below.
use CommandId as C;
use Item::{Command as Id, Separator as Sep};

/// One line of a bar menu's layout.
#[derive(Clone, Copy)]
pub(super) enum Item {
    /// A table command.
    Command(CommandId),
    /// A table command that is one choice of several, marked when the
    /// window's facts say it is the current one.
    Radio(CommandId, fn(&WindowFacts<'_>) -> bool),
    /// A table command that is a switch, checked when the window's facts
    /// say it is on.
    Check(CommandId, fn(&WindowFacts<'_>) -> bool),
    /// The focused pane's activity panel: a table command shown checked
    /// while the panel is open.
    ActivityPanel,
    /// A line between groups (none at either end of a menu, none twice).
    Separator,
    /// A submenu of table commands: its title, its letter, its items.
    Submenu(&'static str, char, &'static [Item]),
    /// A submenu listing what the window has.
    List(List),
}

/// A submenu whose rows the window's facts list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum List {
    /// A row per profile: a new tab with it.
    NewTabWithProfile,
    /// A row per profile: split the focused pane with it.
    SplitWithProfile,
    /// Where the focused pane can move.
    MovePaneToWorkspace,
    /// A row per tab.
    GoToTab,
    /// A row per recently closed session.
    RecentlyClosed,
    /// A row per workspace, this window's marked.
    SwitchToWorkspace,
    /// Where the active tab can move.
    MoveTabToWorkspace,
}

#[cfg(test)]
impl Item {
    /// The table command this item places, if it places one (the placement
    /// test reads it).
    pub(super) fn id(self) -> Option<CommandId> {
        match self {
            Item::Command(id) | Item::Radio(id, _) | Item::Check(id, _) => Some(id),
            Item::ActivityPanel => Some(CommandId::ToggleActivityPanel),
            Item::Separator | Item::Submenu(..) | Item::List(_) => None,
        }
    }
}

/// New Window; the palette and settings; closing the window and quitting.
const FILE: &[Item] = &[
    Id(C::NewWindow),
    Sep,
    Id(C::CommandPalette),
    Id(C::OpenSettings),
    Sep,
    Id(C::CloseWindow),
    Id(C::QuitAll),
];

/// Copy, Paste, Paste Raw, Select All, Find, Select Mode; the font size.
const EDIT: &[Item] = &[
    Id(C::Copy),
    Id(C::Paste),
    Id(C::PasteRaw),
    Id(C::SelectAll),
    Sep,
    Id(C::Find),
    Id(C::SelectMode),
    Sep,
    Id(C::FontBigger),
    Id(C::FontSmaller),
    Id(C::FontReset),
    Id(C::SaveFontSize),
    Sep,
    Item::Check(C::ToggleJettyMode, |f| f.jetty_mode),
];

/// The focused pane: split, resize, promote to a tab, move to a workspace,
/// its activity panel, close.
const PANE: &[Item] = &[
    Id(C::SplitRight),
    Id(C::SplitDown),
    Item::List(List::SplitWithProfile),
    Id(C::ResizeMode),
    Sep,
    Id(C::PromotePane),
    Item::List(List::MovePaneToWorkspace),
    Item::ActivityPanel,
    Sep,
    Id(C::ClosePane),
];

/// New tabs; the active tab; moving and choosing tabs; reopening; the tab
/// bar's style and position.
const TAB: &[Item] = &[
    Id(C::NewTab),
    Item::List(List::NewTabWithProfile),
    Sep,
    Id(C::RenameTab),
    Id(C::CloseTab),
    Id(C::CloseOtherTabs),
    Sep,
    Id(C::MoveTabLeft),
    Id(C::MoveTabRight),
    Id(C::MoveTabToNewWindow),
    Sep,
    Item::List(List::GoToTab),
    Id(C::ReopenClosed),
    Item::List(List::RecentlyClosed),
    Sep,
    Item::Submenu(
        "Tab Style",
        's',
        &[
            Item::Radio(C::TabStyleWrap, |f| f.tab_style == TabStyle::Wrap),
            Item::Radio(C::TabStyleScroll, |f| f.tab_style == TabStyle::Scroll),
        ],
    ),
    Item::Submenu(
        "Tab Position",
        'p',
        &[
            Item::Radio(C::TabPositionTop, |f| f.tab_position == TabPosition::Top),
            Item::Radio(C::TabPositionBottom, |f| {
                f.tab_position == TabPosition::Bottom
            }),
        ],
    ),
];

/// New, rename and switch workspaces; the Overview; move the active tab to
/// another; the scratch terminal, which belongs to the workspace (ADR-0014).
const WORKSPACE: &[Item] = &[
    Id(C::NewWorkspace),
    Id(C::RenameWorkspace),
    Id(C::EndWorkspace),
    Item::List(List::SwitchToWorkspace),
    Id(C::OpenOverview),
    Sep,
    Item::List(List::MoveTabToWorkspace),
    Sep,
    Id(C::ToggleScratch),
    Id(C::PromoteScratch),
];

/// The shortcut list, the user guides, About.
const HELP: &[Item] = &[
    Id(C::ShowShortcuts),
    Id(C::OpenUserGuides),
    Id(C::ShowAbout),
];

/// The layout of one bar menu.
pub(super) fn layout(menu: MenuId) -> &'static [Item] {
    match menu {
        MenuId::File => FILE,
        MenuId::Edit => EDIT,
        MenuId::Pane => PANE,
        MenuId::Tab => TAB,
        MenuId::Workspace => WORKSPACE,
        MenuId::Help => HELP,
    }
}

/// Whether `e` is a separator.
fn is_separator(e: &Entry) -> bool {
    matches!(e.kind, EntryKind::Separator)
}

/// The entries of `items` for the window `cx` .
pub(super) fn build(items: &[Item], cx: &WindowFacts<'_>) -> Vec<Entry> {
    let mut v: Vec<Entry> = Vec::with_capacity(items.len());
    for item in items {
        match *item {
            Item::Command(id) => v.extend(from_spec(id, cx, Entry::command)),
            Item::Radio(id, selected) => {
                v.extend(from_spec(id, cx, |label, command| match command {
                    Some(command) => Entry::radio(label, command, selected(cx)),
                    // A choice that cannot be made now is disabled, like any
                    // entry.
                    None => Entry::command(label, None),
                }));
            }
            Item::Check(id, checked) => {
                v.extend(from_spec(id, cx, |label, command| {
                    Entry::check(label, command, checked(cx))
                }));
            }
            Item::ActivityPanel => {
                let panel = cx.activity_panel;
                v.extend(from_spec(C::ToggleActivityPanel, cx, |_, command| {
                    Entry::check(panel_item_label(panel), command, panel.open)
                }));
            }
            Item::Separator => {
                if v.last().is_some_and(|e| !is_separator(e)) {
                    v.push(Entry::separator());
                }
            }
            Item::Submenu(title, key, items) => {
                v.push(Entry::submenu(title, build(items, cx)).letter(key));
            }
            Item::List(list) => v.push(list_entry(list, cx)),
        }
    }
    if v.last().is_some_and(is_separator) {
        v.pop();
    }
    v
}

/// The entry `make` builds for `id` from its label and what it resolves to,
/// with its letter and shortcut; `None` when the window does not offer it.
fn from_spec(
    id: CommandId,
    cx: &WindowFacts<'_>,
    make: impl FnOnce(&'static str, Option<Command>) -> Entry,
) -> Option<Entry> {
    let Offer { spec, command } = id.offer(cx)?;
    let shortcut = chord_label(cx.bindings, spec.action);
    Some(
        make(spec.label, command)
            .letter(spec.key)
            .shortcut(shortcut),
    )
}

/// The submenu of a list, its rows from the window's facts.
fn list_entry(list: List, cx: &WindowFacts<'_>) -> Entry {
    let (title, key, rows) = match list {
        List::NewTabWithProfile => ("New Tab with Profile", 'w', new_tab_rows(cx)),
        List::SplitWithProfile => ("Split with Profile", 'w', split_rows(cx)),
        List::MovePaneToWorkspace => ("Move Pane to Workspace", 'm', move_pane_rows(cx)),
        List::GoToTab => ("Go to Tab", 'g', go_to_rows(cx)),
        List::RecentlyClosed => ("Recently Closed", 'y', closed_rows(cx)),
        List::SwitchToWorkspace => ("Switch to Workspace", 'w', switch_rows(cx)),
        List::MoveTabToWorkspace => ("Move Tab to Workspace", 'm', move_tab_rows(cx)),
    };
    Entry::list(title, rows).letter(key)
}

/// A new tab with each profile, with the profile's shortcut.
fn new_tab_rows(cx: &WindowFacts<'_>) -> Vec<Entry> {
    cx.profiles
        .iter()
        .enumerate()
        .map(|(i, p)| {
            Entry::command(crate::profiles::item_text(p), Command::NewTabWith(i))
                .letter(list_key(i))
                .shortcut(profile_chord_label(cx.profile_bindings, i))
        })
        .collect()
}

/// Split the focused pane with each profile (disabled with no focused pane
/// or no workspace).
fn split_rows(cx: &WindowFacts<'_>) -> Vec<Entry> {
    cx.profiles
        .iter()
        .enumerate()
        .map(|(i, p)| {
            Entry::command(crate::profiles::item_text(p), cx.split_with_profile(i))
                .letter(list_key(i))
        })
        .collect()
}

/// Where the focused pane can move; a note when it cannot.
fn move_pane_rows(cx: &WindowFacts<'_>) -> Vec<Entry> {
    match cx.movable_pane() {
        Some(t) => move_choices(cx.workspaces, |c| Command::MovePaneToWorkspace(t, c)),
        None => vec![Entry::note("The only terminal cannot move")],
    }
}

/// A tab's title for Go to Tab, cut to
/// [`NAME_COLUMNS`](crate::elide::NAME_COLUMNS); an untitled tab reads
/// "(untitled)".
fn tab_label(t: &TabView) -> Cow<'_, str> {
    if t.title.is_empty() {
        Cow::Borrowed("(untitled)")
    } else {
        crate::elide::short_name(&t.title)
    }
}

/// The action that goes to the tab at `index`, for the first eight tabs.
fn go_to_action(index: usize) -> Option<Action> {
    Some(match index {
        0 => Action::GoToTab1,
        1 => Action::GoToTab2,
        2 => Action::GoToTab3,
        3 => Action::GoToTab4,
        4 => Action::GoToTab5,
        5 => Action::GoToTab6,
        6 => Action::GoToTab7,
        7 => Action::GoToTab8,
        _ => return None,
    })
}

/// Each tab, with the shortcut of the first eight (disabled with no
/// workspace); a note when there are none.
fn go_to_rows(cx: &WindowFacts<'_>) -> Vec<Entry> {
    if cx.tabs.is_empty() {
        return vec![Entry::note("No tabs")];
    }
    cx.tabs
        .iter()
        .enumerate()
        .map(|(i, t)| {
            // The active tab carries the mark Switch to Workspace gives this
            // workspace; with no workspace every row is disabled and unmarked.
            let row = if cx.has_workspace {
                Entry::radio(
                    tab_label(t),
                    Command::SelectTab(t.id),
                    cx.active_tab == Some(t.id),
                )
            } else {
                Entry::command(tab_label(t), None)
            };
            row.letter(list_key(i))
                .shortcut(go_to_action(i).and_then(|a| chord_label(cx.bindings, a)))
        })
        .collect()
}

/// Each recently closed session (reopening needs no workspace: the server
/// opens it for this window either way); a note when there are none.
fn closed_rows(cx: &WindowFacts<'_>) -> Vec<Entry> {
    if cx.closed.is_empty() {
        return vec![Entry::note("Nothing closed yet")];
    }
    cx.closed
        .iter()
        .enumerate()
        .map(|(i, s)| {
            Entry::command(closed_label(s), Command::ReopenClosed(s.id)).letter(list_key(i))
        })
        .collect()
}

/// Every workspace, this window's selected; a note when there are none.
fn switch_rows(cx: &WindowFacts<'_>) -> Vec<Entry> {
    if cx.workspaces.is_empty() {
        return vec![Entry::note("No workspaces")];
    }
    cx.workspaces
        .iter()
        .enumerate()
        .map(|(i, e)| {
            Entry::radio(entry_label(e), Command::OpenWorkspace(e.id), e.here).letter(list_key(i))
        })
        .collect()
}

/// Where the active tab can move; a note when it is the window's only one.
fn move_tab_rows(cx: &WindowFacts<'_>) -> Vec<Entry> {
    match cx.movable_tab() {
        Some(tab) => move_choices(cx.workspaces, |c| Command::MoveTabToWorkspace(tab, c)),
        None => vec![Entry::note("The only tab cannot move")],
    }
}

/// The destinations of a move: every workspace but this window's, then New
/// Workspace.
fn move_choices(
    workspaces: &[SwitcherEntry],
    make: impl Fn(WorkspaceChoice) -> Command,
) -> Vec<Entry> {
    let mut v: Vec<Entry> = workspaces
        .iter()
        .filter(|e| !e.here)
        .enumerate()
        .map(|(i, e)| {
            Entry::command(
                entry_label(e).into_owned(),
                make(WorkspaceChoice::Existing(e.id)),
            )
            // New Workspace below holds `n`.
            .letter(list_key_without(i, Some('n')))
        })
        .collect();
    if !v.is_empty() {
        v.push(Entry::separator());
    }
    v.push(Entry::command("New Workspace", make(WorkspaceChoice::New)).letter('n'));
    v
}
