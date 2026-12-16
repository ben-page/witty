//! The rows of the lists the window has: each list item's submenu, its rows
//! built from the window's facts (profiles, tabs, workspaces, closed tabs).

use jetty_config::Action;
use jetty_protocol::TabView;

use super::List;
use crate::chords::{chord_label, profile_chord_label};
use crate::command::{Command, SwitcherEntry, WindowFacts, WorkspaceChoice};
use crate::elide::{Short, short_name};
use crate::menus::closed_label;
use crate::menus::tree::{Entry, list_key, list_key_without};
use crate::uncut::Uncut;
use crate::workspaces::entry_label;

/// The submenu of a list, its rows from the window's facts.
pub(super) fn list_entry(list: List, cx: &WindowFacts<'_>) -> Entry {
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
fn tab_label(t: &TabView) -> Short<'_> {
    if t.title.is_empty() {
        Short::whole("(untitled)")
    } else {
        short_name(&t.title)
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
            let label = tab_label(t);
            let row = if cx.has_workspace {
                Entry::radio(
                    label.text,
                    Command::SelectTab(t.id),
                    cx.active_tab == Some(t.id),
                )
            } else {
                Entry::command(label.text, None)
            };
            row.letter(list_key(i))
                .shortcut(go_to_action(i).and_then(|a| chord_label(cx.bindings, a)))
                .uncut(label.cut.then_some(Uncut::Tab(t.id)))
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
            let label = closed_label(s);
            Entry::command(label.text, Command::ReopenClosed(s.id))
                .letter(list_key(i))
                .uncut(label.cut.then_some(Uncut::Closed(s.id)))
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
            let label = entry_label(e);
            Entry::radio(label.text, Command::OpenWorkspace(e.id), e.here)
                .letter(list_key(i))
                .uncut(label.cut.then_some(Uncut::Workspace(e.id)))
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
            let label = entry_label(e);
            Entry::command(label.text, make(WorkspaceChoice::Existing(e.id)))
                // New Workspace below holds `n`.
                .letter(list_key_without(i, Some('n')))
                .uncut(label.cut.then_some(Uncut::Workspace(e.id)))
        })
        .collect();
    if !v.is_empty() {
        v.push(Entry::separator());
    }
    v.push(Entry::command("New Workspace", make(WorkspaceChoice::New)).letter('n'));
    v
}
