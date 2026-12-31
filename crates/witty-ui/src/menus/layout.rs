//! The bar's menus: each is a list of table commands, separators, fixed
//! submenus and the lists the window has ([`layout`]), built into entries
//! from the command table and the window's facts ([`build`]).
//!
//! A table command's label, letter, shortcut and command come from its
//! spec. One the window does not offer (`available`: single window mode
//! leaves out New Window and Move Tab to New Window) is left out; one that
//! cannot act now (`resolve` gives nothing) is disabled and carries no
//! command. So every built-in entry a window offers is always present, and
//! its letter never depends on the window's state. `lists` holds the rows of
//! the lists the window has (its tabs, profiles and workspaces).

mod lists;

use lists::list_entry;

use witty_config::TabPosition;

use super::context::panel_item_label;
use crate::chords::chord_label;
use crate::command::{Command, CommandId, Offer, WindowFacts};
use crate::menus::tree::{Entry, EntryKind, MenuId};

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

impl Item {
    /// The table command this item places, if it places one (a submenu's
    /// own items are its children's).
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
    Id(C::OpenGit),
    Id(C::FileBrowser),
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
    Id(C::PreviousPrompt),
    Id(C::NextPrompt),
    Id(C::PreviousFailedCommand),
    Id(C::ScrollCommandToTop),
    Id(C::SelectCommandOutput),
    Id(C::CopyLastOutput),
    Id(C::QuickSelect),
    Sep,
    Id(C::FontBigger),
    Id(C::FontSmaller),
    Id(C::FontReset),
    Id(C::SaveFontSize),
    Sep,
    Item::Check(C::ToggleWittyMode, |f| f.witty_mode),
];

/// The focused pane: split, resize, promote to a tab, move to a workspace,
/// its activity panel, close.
const PANE: &[Item] = &[
    Id(C::SplitRight),
    Id(C::SplitDown),
    Item::List(List::SplitWithProfile),
    Id(C::ResizeMode),
    Id(C::ZoomPane),
    Id(C::StackWith),
    Id(C::FloatPane),
    Id(C::PinPane),
    Id(C::DockPane),
    Id(C::BroadcastInput),
    Item::Submenu(
        "Focus Pane",
        'f',
        &[
            Id(C::FocusLeft),
            Id(C::FocusRight),
            Id(C::FocusUp),
            Id(C::FocusDown),
        ],
    ),
    Item::Submenu(
        "Swap Pane",
        'n',
        &[
            Id(C::SwapLeft),
            Id(C::SwapRight),
            Id(C::SwapUp),
            Id(C::SwapDown),
        ],
    ),
    Sep,
    Id(C::PromotePane),
    Item::List(List::MovePaneToWorkspace),
    Item::ActivityPanel,
    Sep,
    Id(C::ClosePane),
];

/// New tabs; the active tab; moving and choosing tabs; reopening; the tab
/// bar's position.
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
    Id(C::SaveLayout),
    Id(C::OpenLayout),
    Id(C::RenameWorkspace),
    Id(C::EndWorkspace),
    Item::List(List::SwitchToWorkspace),
    Id(C::WorkspaceManager),
    Id(C::OpenOverview),
    Sep,
    Item::List(List::MoveTabToWorkspace),
    Sep,
    Id(C::ToggleScratch),
    Id(C::PromoteScratch),
];

/// The shortcut list, the user guides, the Tab markers legend, About.
const HELP: &[Item] = &[
    Id(C::ShowShortcuts),
    Id(C::OpenUserGuides),
    Id(C::ShowTabMarkers),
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

/// The table commands `menu` places, in its order, a fixed submenu's
/// included where it sits (the activity panel's as `ToggleActivityPanel`).
/// The lists the window has (profiles, tabs, workspaces) place none.
pub(crate) fn placed_commands(menu: MenuId) -> Vec<CommandId> {
    fn walk(items: &[Item], out: &mut Vec<CommandId>) {
        for &item in items {
            out.extend(item.id());
            if let Item::Submenu(_, _, sub) = item {
                walk(sub, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(layout(menu), &mut out);
    out
}

/// Whether `e` is a separator.
fn is_separator(e: &Entry) -> bool {
    matches!(e.kind, EntryKind::Separator)
}

/// The entries of `items` for the window `cx`.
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
