//! The tray menu: the terminals by workspace, then commands.
//!
//! Every menu item has a stable id, submenus and separators included, and one id never changes kind. A dbusmenu
//! click carries only the id, not the layout revision the host showed, so a host may report an id from the menu
//! before the last rebuild: the same id must still mean the same thing, or nothing. A host also keeps the
//! properties of an item it already holds, so an id that was a separator and is now a submenu would be drawn as a
//! separator. The id space ([`ids`]) is `1..=`[`ids::MAX`] (2^30 − 1, the tray item's menu cap), in four ranges
//! that cannot meet:
//!
//! - `1..`[`ids::FIRST_TERMINAL`]: the fixed entries, actions, the two submenus and the three separators;
//! - [`ids::FIRST_TERMINAL`]`..=`[`ids::LAST_TERMINAL`]: a terminal's entry, `FIRST_TERMINAL` plus its terminal id;
//! - [`ids::FIRST_WORKSPACE`]`..=`[`ids::LAST_WORKSPACE`]: a workspace's submenu, `FIRST_WORKSPACE` plus its
//!   workspace id;
//! - [`ids::FIRST_GIT_WORKSPACE`]`..=`[`ids::MAX`]: the entry of a workspace with Git tabs only, which has no submenu,
//!   `FIRST_GIT_WORKSPACE` plus its workspace id.
//!
//! A terminal or workspace whose id does not fit its range is left to the Overview. One that has gone leaves an id
//! that does nothing.

use std::collections::BTreeMap;

use crate::model::{MenuEntry, TrayModel};
use crate::policy::{clean, label};
use witty_protocol::{
    AttentionView, OverviewTerminal, OverviewView, StatusView, TerminalId, WorkspaceId,
};

/// The reserved menu ids.
pub mod ids {
    /// The disabled "N need you" header ("1 needs you"): not an action.
    pub const HEADER: u32 = 1;
    /// Open Overview.
    pub const OPEN_OVERVIEW: u32 = 2;
    /// New Window.
    pub const NEW_WINDOW: u32 = 3;
    /// Clear All Notifications.
    pub const CLEAR: u32 = 4;
    /// Pause Notifications → For 1 Hour.
    pub const PAUSE_HOUR: u32 = 5;
    /// Pause Notifications → Until Tomorrow.
    pub const PAUSE_UNTIL_TOMORROW: u32 = 6;
    /// Resume Notifications.
    pub const RESUME: u32 = 7;
    /// Hide Icon → Until Next Launch.
    pub const HIDE_UNTIL_RESTART: u32 = 8;
    /// Hide Icon → Permanently.
    pub const HIDE_PERMANENTLY: u32 = 9;
    /// Close All….
    pub const CLOSE_ALL: u32 = 10;
    /// More in the Overview….
    pub const MORE: u32 = 11;
    /// The Pause Notifications submenu (hidden while paused; [`RESUME`], after it, is hidden while not).
    pub const PAUSE_MENU: u32 = 12;
    /// The Hide Icon submenu.
    pub const HIDE_MENU: u32 = 13;
    /// The separator before Open Overview.
    pub const SEPARATOR_OPEN: u32 = 14;
    /// The separator before Clear All Notifications.
    pub const SEPARATOR_CLEAR: u32 = 15;
    /// The separator before Close All….
    pub const SEPARATOR_CLOSE: u32 = 16;
    /// A terminal's entry is this plus its terminal id: the first id of the terminal range (the fixed ids are
    /// below it).
    pub const FIRST_TERMINAL: u32 = 1000;
    /// The last id of the terminal range, so the largest terminal id listed is `LAST_TERMINAL - FIRST_TERMINAL`.
    pub const LAST_TERMINAL: u32 = FIRST_WORKSPACE - 1;
    /// A workspace's submenu is this plus its workspace id: the first id of the workspace range. It is 2^29, so the
    /// terminals have half the id space and the two workspace ranges a quarter each.
    pub const FIRST_WORKSPACE: u32 = 1 << 29;
    /// The last id of the workspace range.
    pub const LAST_WORKSPACE: u32 = FIRST_GIT_WORKSPACE - 1;
    /// The entry of a workspace with Git tabs only is this plus its workspace id: the first id of its range, which
    /// runs to [`MAX`]. It is an action and not a submenu, and an id never changes kind.
    pub const FIRST_GIT_WORKSPACE: u32 = FIRST_WORKSPACE + (1 << 28);
    /// The largest id: the tray item's cap on a menu entry's id (a test in `dbus.rs` keeps them equal).
    pub const MAX: u32 = (1 << 30) - 1;
}

// One workspace id has an id in both workspace ranges, or in neither.
const _: () = assert!(
    ids::LAST_WORKSPACE - ids::FIRST_WORKSPACE == ids::MAX - ids::FIRST_GIT_WORKSPACE,
    "the workspace ranges are equally long"
);

/// The most workspaces the menu lists.
const MAX_WORKSPACES: usize = 20;
/// The most terminals the menu lists, over all workspaces.
const MAX_TERMINALS: usize = 30;
/// The longest terminal title or workspace name in a label, in characters (the title is terminal output).
const MAX_LABEL: usize = 60;

/// What choosing a menu entry does.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrayAction {
    /// Raise the window showing the terminal and focus it.
    Reveal(TerminalId),
    /// Bring a Git-only workspace to the front.
    Workspace(WorkspaceId),
    /// Open the Overview.
    OpenOverview,
    /// Open a new window.
    NewWindow,
    /// Close every notification on screen.
    ClearNotifications,
    /// Pause notifications for an hour.
    PauseHour,
    /// Pause notifications until tomorrow morning.
    PauseUntilTomorrow,
    /// Resume notifications.
    Resume,
    /// Hide the tray icon until the helper next starts.
    HideUntilRestart,
    /// Hide the tray icon for good (`tray.enabled = false`).
    HidePermanently,
    /// Ask to close every window and quit the server.
    CloseAll,
}

/// What the menu needs besides the view.
#[derive(Debug, Clone, Default)]
pub struct MenuState {
    /// Notifications are paused.
    pub paused: bool,
}

fn terminals(view: &OverviewView) -> impl Iterator<Item = &OverviewTerminal> {
    view.workspaces.iter().flat_map(|w| {
        w.tabs
            .iter()
            .flat_map(|t| t.terminals.iter())
            .chain(w.scratch_terminal.iter())
    })
}

/// How many terminals need the user ([`TerminalView::needs_user`](witty_protocol::TerminalView::needs_user)) and are
/// not muted.
pub fn needs_you_count(view: &OverviewView) -> usize {
    terminals(view)
        .filter(|t| t.view.needs_user() && t.attention != AttentionView::Muted)
        .count()
}

/// What each menu id does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuActions(pub(crate) BTreeMap<u32, TrayAction>);

impl MenuActions {
    /// The action of the entry `id`; `None` for the header and for an id this menu does not have (such as a
    /// terminal that has gone).
    pub fn get(&self, id: u32) -> Option<&TrayAction> {
        self.0.get(&id)
    }

    /// The lowest id doing `action`.
    pub fn id_of(&self, action: &TrayAction) -> Option<u32> {
        self.0.iter().find(|(_, a)| *a == action).map(|(id, _)| *id)
    }

    /// An enabled entry `label` with the stable `id`, doing `action`.
    fn item(&mut self, id: u32, label: impl Into<String>, action: TrayAction) -> MenuEntry {
        self.0.insert(id, action);
        MenuEntry::Action {
            id,
            label: label.into(),
            enabled: true,
            visible: true,
        }
    }
}

/// The stable id of `term`'s entry, if its terminal id fits the terminal range.
fn terminal_id(term: TerminalId) -> Option<u32> {
    u64::from(ids::FIRST_TERMINAL)
        .checked_add(term.0)
        .and_then(|id| u32::try_from(id).ok())
        .filter(|&id| id <= ids::LAST_TERMINAL)
}

/// The stable ids of `workspace`'s submenu and of its entry while it has Git tabs only, if its workspace id fits
/// their ranges.
fn workspace_ids(workspace: WorkspaceId) -> Option<(u32, u32)> {
    let n = u32::try_from(workspace.0)
        .ok()
        .filter(|&n| n <= ids::LAST_WORKSPACE - ids::FIRST_WORKSPACE)?;
    Some((ids::FIRST_WORKSPACE + n, ids::FIRST_GIT_WORKSPACE + n))
}

fn terminal_label(t: &OverviewTerminal, scratch: bool) -> String {
    let title = clean(&t.view.title, MAX_LABEL);
    let name = if scratch {
        "Scratch"
    } else if title.is_empty() {
        "Terminal"
    } else {
        &title
    };
    // An agent's question to the user counts as that status everywhere, and shows as it.
    let status = if t.view.needs_user() {
        StatusView::NeedsYou
    } else {
        t.view.status
    };
    match label(status) {
        "" => name.to_owned(),
        l => format!("{name} — {l}"),
    }
}

/// Appends a submenu per workspace with its terminals (within the caps) to `menu`; whether some were left out.
fn terminal_entries(view: &OverviewView, a: &mut MenuActions, menu: &mut Vec<MenuEntry>) -> bool {
    let (mut listed, mut more) = (0, false);
    let mut workspaces = 0;
    for w in &view.workspaces {
        // A workspace without an id in range cannot be listed; the Overview has it.
        let Some((submenu_id, git_id)) = workspace_ids(w.id) else {
            more = true;
            continue;
        };
        let mut entries: Vec<(&OverviewTerminal, bool)> = w
            .tabs
            .iter()
            .flat_map(|t| t.terminals.iter())
            .map(|t| (t, false))
            .collect();
        entries.extend(w.scratch_terminal.iter().map(|t| (t, true)));
        // A terminal without an id in range cannot be listed; the Overview has it.
        let before = entries.len();
        entries.retain(|(t, _)| terminal_id(t.view.id).is_some());
        more |= entries.len() < before;
        let git_only = entries.is_empty() && w.tabs.iter().any(|t| t.terminals.is_empty());
        if entries.is_empty() && !git_only {
            continue;
        }
        if workspaces == MAX_WORKSPACES || listed == MAX_TERMINALS {
            more = true;
            break;
        }
        workspaces += 1;
        let name = match w.window {
            Some(id) => format!("{} — window {}", clean(&w.name, MAX_LABEL), id.0),
            None => format!("{} — detached", clean(&w.name, MAX_LABEL)),
        };
        if git_only {
            menu.push(a.item(git_id, format!("{name} — Git"), TrayAction::Workspace(w.id)));
            continue;
        }
        let room = MAX_TERMINALS - listed;
        more |= entries.len() > room;
        let items = entries
            .into_iter()
            .take(room)
            .filter_map(|(t, scratch)| {
                let id = terminal_id(t.view.id)?;
                Some(a.item(
                    id,
                    terminal_label(t, scratch),
                    TrayAction::Reveal(t.view.id),
                ))
            })
            .collect::<Vec<_>>();
        listed += items.len();
        menu.push(MenuEntry::Submenu {
            id: submenu_id,
            label: name,
            visible: true,
            items,
        });
    }
    more
}

/// Appends the fixed commands to `menu`.
fn commands(state: &MenuState, a: &mut MenuActions, menu: &mut Vec<MenuEntry>) {
    menu.push(MenuEntry::Separator {
        id: ids::SEPARATOR_OPEN,
    });
    menu.push(a.item(
        ids::OPEN_OVERVIEW,
        "Open Overview",
        TrayAction::OpenOverview,
    ));
    menu.push(a.item(ids::NEW_WINDOW, "New Window", TrayAction::NewWindow));
    menu.push(MenuEntry::Separator {
        id: ids::SEPARATOR_CLEAR,
    });
    menu.push(a.item(
        ids::CLEAR,
        "Clear All Notifications",
        TrayAction::ClearNotifications,
    ));
    // Both are always there, one of them hidden: when one entry took the other's place, GNOME's AppIndicator
    // extension (v66) moved the entries after it to wrong places (#866).
    menu.push(MenuEntry::Submenu {
        id: ids::PAUSE_MENU,
        label: "Pause Notifications".into(),
        visible: !state.paused,
        items: vec![
            a.item(ids::PAUSE_HOUR, "For 1 Hour", TrayAction::PauseHour),
            a.item(
                ids::PAUSE_UNTIL_TOMORROW,
                "Until Tomorrow",
                TrayAction::PauseUntilTomorrow,
            ),
        ],
    });
    a.0.insert(ids::RESUME, TrayAction::Resume);
    menu.push(MenuEntry::Action {
        id: ids::RESUME,
        label: "Resume Notifications".into(),
        enabled: true,
        visible: state.paused,
    });
    menu.push(MenuEntry::Submenu {
        id: ids::HIDE_MENU,
        label: "Hide Icon".into(),
        visible: true,
        items: vec![
            a.item(
                ids::HIDE_UNTIL_RESTART,
                "Until Next Launch",
                TrayAction::HideUntilRestart,
            ),
            a.item(
                ids::HIDE_PERMANENTLY,
                "Permanently",
                TrayAction::HidePermanently,
            ),
        ],
    });
    menu.push(MenuEntry::Separator {
        id: ids::SEPARATOR_CLOSE,
    });
    menu.push(a.item(ids::CLOSE_ALL, "Close All…", TrayAction::CloseAll));
}

/// The tray's refresh for `view`: the menu's actions, always (equal labels can stand for other terminals), and the
/// model to send when it differs from `shown`, which then holds it. The one step `TrayService` runs whenever the tray
/// may have changed, and `UpdateBench` times.
pub(crate) fn refresh_menu(
    view: &OverviewView,
    state: &MenuState,
    shown: &mut Option<TrayModel>,
) -> (MenuActions, Option<TrayModel>) {
    let (model, actions) = tray_model(view, state);
    if shown.as_ref() == Some(&model) {
        return (actions, None);
    }
    *shown = Some(model.clone());
    (actions, Some(model))
}

/// The tray item for `view` and what its menu ids do (stable across rebuilds; see the module docs).
pub fn tray_model(view: &OverviewView, state: &MenuState) -> (TrayModel, MenuActions) {
    let count = needs_you_count(view);
    let mut a = MenuActions::default();
    let mut menu = Vec::new();
    let header = match count {
        0 => "Nothing needs you".to_owned(),
        1 => "1 needs you".to_owned(),
        n => format!("{n} need you"),
    };
    let tooltip = if count == 0 {
        "Witty".to_owned()
    } else {
        format!("Witty — {header}")
    };
    menu.push(MenuEntry::Action {
        id: ids::HEADER,
        label: header,
        enabled: false,
        visible: true,
    });

    let more = terminal_entries(view, &mut a, &mut menu);
    if more {
        menu.push(a.item(ids::MORE, "More in the Overview…", TrayAction::OpenOverview));
    }
    commands(state, &mut a, &mut menu);

    let model = TrayModel {
        tooltip,
        attention: count > 0,
        count,
        menu,
    };
    (model, a)
}

#[cfg(test)]
mod tests;
