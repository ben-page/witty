//! Tests for the menu bar's entries and the chord labels; `highlight` tests a
//! highlighted or pressed row's text.

use super::context::panel_item_label;
use super::layout;
use super::mode::MenuBarMode;
use super::overview_button::badge_text_color;
use super::tree::{Entry, EntryKind, MenuId, TOP_MENUS, TopMenu};
use super::*;
use crate::chords::{chord_keys, chord_label};
use crate::chrome::ChromeColors;
use crate::command::{Command, CommandId, PanelItem, SwitcherEntry, WindowFacts, WorkspaceChoice};
use crate::test_events::click_at;
use crate::test_frame::{Drawn, HeadlessUi};
use egui::{Color32, Ui};
use std::fmt::Write as _;
use witty_config::{
    Action, Chord, Profile, TabPosition, WindowMode, default_bindings, default_profiles,
    parse_chord,
};
use witty_protocol::{
    SessionId, SessionView, SplitDir, StatusView, TabId, TabView, TerminalId, WorkspaceId,
};

/// The window state the menu tests share: default bindings, two
/// profiles (the second with a shortcut), two closed sessions, a
/// focused terminal, a selection, two tabs, a scratch terminal, and two
/// workspaces (this window's, and one another window shows).
struct Fixture {
    bindings: Vec<(Chord, Action)>,
    profiles: Vec<Profile>,
    profile_bindings: Vec<(Chord, usize)>,
    closed: Vec<SessionView>,
    tabs: Vec<TabView>,
    workspaces: Vec<SwitcherEntry>,
}

fn workspace(id: u64, name: &str, here: bool) -> SwitcherEntry {
    SwitcherEntry {
        id: WorkspaceId::from(id),
        name: name.to_owned(),
        here,
        elsewhere: !here,
        needs_you: 0,
    }
}

fn term() -> TerminalId {
    TerminalId::from(1)
}

fn closed_session(id: u64, title: &str, cwd: Option<&str>) -> SessionView {
    let mut s = SessionView::default();
    s.id = SessionId::from(id);
    s.title = witty_protocol::WireChars::cut(title);
    s.cwd = cwd.and_then(witty_protocol::WirePath::new);
    s
}

fn tab(id: u64, title: &str) -> TabView {
    let mut t = TabView::default();
    t.id = TabId::from(id);
    t.title = witty_protocol::WireChars::cut(title);
    t
}

fn fixture() -> Fixture {
    Fixture {
        bindings: default_bindings(),
        profiles: default_profiles(),
        profile_bindings: vec![(parse_chord("ctrl+shift+k").unwrap(), 1)],
        closed: vec![
            closed_session(7, "vim", Some("/tmp")),
            closed_session(8, "htop", None),
        ],
        tabs: vec![tab(1, "zsh"), tab(2, "vim")],
        workspaces: vec![workspace(1, "witty", true), workspace(2, "notes", false)],
    }
}

fn full(f: &Fixture) -> WindowFacts<'_> {
    WindowFacts {
        focused: Some(term()),
        key_target: Some(term()),
        home: None,
        closed: &f.closed,
        tab_position: TabPosition::Top,
        has_selection: true,
        mouse_reporting: false,
        active_tab: Some(TabId::from(1)),
        tabs: &f.tabs,
        has_scratch: true,
        bindings: &f.bindings,
        profiles: &f.profiles,
        profile_bindings: &f.profile_bindings,
        workspaces: &f.workspaces,
        focused_alone: false,
        focused_alone_in_tab: false,
        split_rects: &[],
        activity_panel: PanelItem {
            open: true,
            too_narrow: false,
            agent_commands: 0,
            agent_messages: 0,
        },
        has_workspace: true,
        window_mode: WindowMode::Window,
        workspace: Some(WorkspaceId::from(1)),
        scratch_has_keyboard: false,
        witty_mode: true,
        chords: crate::menus::mode::ChordKeys {
            ctrl: true,
            alt: true,
        },
    }
}

/// No terminal, no selection, no tab, no scratch terminal, nothing
/// closed, no activity panel open, the tab bar at the bottom.
fn bare(f: &Fixture) -> WindowFacts<'_> {
    WindowFacts {
        focused: None,
        key_target: None,
        closed: &[],
        tab_position: TabPosition::Bottom,
        has_selection: false,
        active_tab: None,
        tabs: &[],
        has_scratch: false,
        workspaces: &[],
        focused_alone: true,
        focused_alone_in_tab: true,
        activity_panel: PanelItem::default(),
        ..full(f)
    }
}

fn top(title: &str) -> &'static TopMenu {
    TOP_MENUS.iter().find(|m| m.title == title).unwrap()
}

/// Every entry of `entries`, submenus' entries included.
fn flat(entries: &[Entry]) -> Vec<&Entry> {
    let mut out = Vec::new();
    for e in entries {
        out.push(e);
        if let EntryKind::Submenu(sub) = &e.kind {
            out.extend(flat(sub));
        }
    }
    out
}

fn command_of(e: &Entry) -> Option<Command> {
    match e.kind {
        EntryKind::Command { command } | EntryKind::Check { command, .. } => command,
        EntryKind::Radio { command, .. } => Some(command),
        _ => None,
    }
}

/// The top menu and the entry that runs `command`, if any menu has it.
fn find(cx: &WindowFacts<'_>, command: Command) -> Option<(&'static str, Entry)> {
    TOP_MENUS.iter().find_map(|m| {
        let entries = menu_entries(m, cx);
        flat(&entries)
            .into_iter()
            .find(|e| command_of(e) == Some(command))
            .map(|e| (m.title, e.clone()))
    })
}

/// The top menu and the entry labeled `label`, if any menu has it.
fn find_label(cx: &WindowFacts<'_>, label: &str) -> Option<(&'static str, Entry)> {
    TOP_MENUS.iter().find_map(|m| {
        let entries = menu_entries(m, cx);
        flat(&entries)
            .into_iter()
            .find(|e| e.label == label)
            .map(|e| (m.title, e.clone()))
    })
}

/// Whether `e` can run: a command or check entry carries a command.
fn enabled(e: &Entry) -> bool {
    match e.kind {
        EntryKind::Command { command } | EntryKind::Check { command, .. } => command.is_some(),
        _ => true,
    }
}

/// The entry at `path`: a top menu's title, then the labels down to it.
fn entry_at(cx: &WindowFacts<'_>, path: &[&str]) -> Entry {
    let (menu, labels) = path.split_first().expect("a path");
    let mut level = menu_entries(top(menu), cx);
    let mut found = None;
    for label in labels {
        let e = level
            .iter()
            .find(|e| e.label == *label)
            .cloned()
            .unwrap_or_else(|| panic!("{path:?}: no {label}"));
        if let EntryKind::Submenu(sub) = &e.kind {
            level = sub.clone();
        }
        found = Some(e);
    }
    found.unwrap_or_else(|| panic!("{path:?} names no entry"))
}

fn check_levels(entries: &[Entry], path: &str) {
    let mut seen = Vec::new();
    for e in entries {
        if command_of(e).is_some() || matches!(e.kind, EntryKind::Submenu(_)) {
            let letter = e
                .letter
                .unwrap_or_else(|| panic!("{path} › {} has no letter", e.label));
            assert!(
                letter.is_ascii_lowercase() || letter.is_ascii_digit(),
                "{path} › {}: {letter:?}",
                e.label
            );
            assert!(
                !seen.contains(&letter),
                "{path} › {} repeats {letter:?}",
                e.label
            );
            seen.push(letter);
        }
        if let EntryKind::Submenu(sub) = &e.kind {
            check_levels(sub, &format!("{path} › {}", e.label));
        }
    }
}

#[test]
fn every_command_in_every_menu_has_a_unique_letter() {
    let f = fixture();
    for cx in [full(&f), bare(&f)] {
        for m in TOP_MENUS {
            check_levels(&menu_entries(m, &cx), m.title);
        }
    }
}

/// Every table command a layout places, recursively.
fn placed_ids(items: &[layout::Item], out: &mut Vec<CommandId>) {
    for item in items {
        match item {
            layout::Item::Submenu(_, _, sub) => placed_ids(sub, out),
            other => out.extend(other.id()),
        }
    }
}

#[test]
fn every_placed_command_has_a_letter() {
    let mut ids = Vec::new();
    for m in TOP_MENUS {
        placed_ids(layout::layout(m.id), &mut ids);
    }
    assert!(ids.len() > 30, "the walk found {} commands", ids.len());
    for id in ids {
        assert!(id.spec().key.is_some(), "{id:?} has no letter");
    }
}

#[test]
fn top_menu_letters_match_the_config() {
    assert_eq!(TOP_MENUS.len(), witty_config::TOP_MENU_LETTERS.len());
    for (menu, config) in TOP_MENUS.iter().zip(witty_config::TOP_MENU_LETTERS) {
        assert_eq!(menu.letter, config.letter, "{}", menu.title);
        assert_eq!(menu.title, config.title);
    }
}

/// Every (label, letter) of a menu's fixed entries, recursively.
fn label_letters(entries: &[Entry], out: &mut Vec<(String, Option<char>)>) {
    for e in entries {
        if matches!(e.kind, EntryKind::Separator | EntryKind::Note) {
            continue;
        }
        out.push((e.label.clone(), e.letter));
        if let EntryKind::Submenu(sub) = &e.kind
            && !DYNAMIC.contains(&e.label.as_str())
        {
            label_letters(sub, out);
        }
    }
}

#[test]
fn letters_do_not_depend_on_the_window() {
    use std::collections::HashMap;
    let f = fixture();
    let single = WindowFacts {
        window_mode: WindowMode::Single,
        ..full(&f)
    };
    let by_label = |cx: WindowFacts<'_>| {
        let mut v = Vec::new();
        for m in TOP_MENUS {
            label_letters(&menu_entries(m, &cx), &mut v);
        }
        v.into_iter().collect::<HashMap<_, _>>()
    };
    let reference = by_label(full(&f));
    assert!(reference.len() > 30, "the walk found {}", reference.len());
    for other in [by_label(bare(&f)), by_label(single)] {
        for (label, letter) in other {
            if let Some(want) = reference.get(&label) {
                assert_eq!(*want, letter, "{label}");
            }
        }
    }
}

#[test]
fn every_top_menu_has_entries() {
    let f = fixture();
    for m in TOP_MENUS {
        assert!(
            !menu_entries(m, &full(&f)).is_empty(),
            "{} is empty",
            m.title
        );
    }
}

/// The submenus whose contents are dynamic lists: their length varies.
const DYNAMIC: [&str; 6] = [
    "New Tab with Profile",
    "Go to Tab",
    "Recently Closed",
    "Switch to Workspace",
    "Move Tab to Workspace",
    "Move Pane to Workspace",
];

/// Every lettered entry as (path, letter), dynamic lists' contents left out.
fn letter_map(entries: &[Entry], path: &str, out: &mut Vec<(String, Option<char>)>) {
    for e in entries {
        if matches!(e.kind, EntryKind::Separator | EntryKind::Note) {
            continue;
        }
        let here = format!("{path} › {}", e.label);
        out.push((here.clone(), e.letter));
        if let EntryKind::Submenu(sub) = &e.kind
            && !DYNAMIC.contains(&e.label.as_str())
        {
            letter_map(sub, &here, out);
        }
    }
}

#[test]
fn built_in_letters_do_not_depend_on_window_state() {
    let f = fixture();
    for m in TOP_MENUS {
        let (mut full_map, mut bare_map) = (Vec::new(), Vec::new());
        letter_map(&menu_entries(m, &full(&f)), m.title, &mut full_map);
        letter_map(&menu_entries(m, &bare(&f)), m.title, &mut bare_map);
        assert_eq!(full_map, bare_map, "{}", m.title);
    }
}

#[test]
fn top_menus_read_file_edit_pane_tab_workspace_help() {
    let got: Vec<(&str, char)> = TOP_MENUS.iter().map(|m| (m.title, m.letter)).collect();
    assert_eq!(
        got,
        [
            ("File", 'f'),
            ("Edit", 'e'),
            ("Pane", 'p'),
            ("Tab", 't'),
            ("Workspace", 'w'),
            ("Help", 'h')
        ]
    );
}

#[test]
fn top_letters_are_unique() {
    let ids: Vec<MenuId> = TOP_MENUS.iter().map(|m| m.id).collect();
    assert_eq!(
        ids,
        [
            MenuId::File,
            MenuId::Edit,
            MenuId::Pane,
            MenuId::Tab,
            MenuId::Workspace,
            MenuId::Help
        ]
    );
    let letters: Vec<char> = TOP_MENUS.iter().map(|m| m.letter).collect();
    for (i, a) in letters.iter().enumerate() {
        assert!(a.is_ascii_lowercase());
        assert!(!letters[i + 1..].contains(a), "{a:?} repeats");
    }
}

/// There is no Window menu: File starts with New Window (left out in single
/// window mode) and Workspace has Open Overview, each with its configured
/// shortcut.
#[test]
fn new_window_is_in_file_and_open_overview_in_workspace() {
    let f = fixture();
    let cx = full(&f);
    assert!(TOP_MENUS.iter().all(|m| m.title != "Window"));
    let file = menu_entries(top("File"), &cx);
    assert_eq!(file[0].label, "New Window");
    assert_eq!(command_of(&file[0]), Some(Command::NewWindow));
    let workspace = menu_entries(top("Workspace"), &cx);
    let open = workspace
        .iter()
        .find(|e| e.label == "Open Overview")
        .expect("Workspace has Open Overview");
    assert_eq!(command_of(open), Some(Command::OpenOverview));
    assert!(enabled(open));
    assert_eq!(open.shortcut.as_deref(), Some("Ctrl+Shift+O"));
    // Rebound: the menu shows the new chord.
    let mut rebound = fixture();
    rebound
        .bindings
        .retain(|(_, a)| *a != witty_config::Action::OpenOverview);
    rebound.bindings.push((
        parse_chord("ctrl+alt+o").unwrap(),
        witty_config::Action::OpenOverview,
    ));
    let workspace = menu_entries(top("Workspace"), &full(&rebound));
    let open = workspace.iter().find(|e| e.label == "Open Overview");
    assert_eq!(open.and_then(|e| e.shortcut.as_deref()), Some("Ctrl+Alt+O"));
}

/// Every item the File, Edit, View and Window menus offered at a7174c9,
/// with its label and enabled rule.
#[test]
fn every_old_item_is_still_in_the_menus() {
    let t = term();
    let f = fixture();
    let cx = full(&f);
    let old = [
        ("New Tab", Command::NewTab, true),
        (">_  Shell", Command::NewTabWith(0), true),
        ("*  Claude Code here", Command::NewTabWith(1), true),
        ("New Window", Command::NewWindow, true),
        ("Split Right", Command::Split(t, SplitDir::Right), true),
        ("Split Down", Command::Split(t, SplitDir::Down), true),
        (
            "vim — /tmp",
            Command::ReopenClosed(SessionId::from(7)),
            true,
        ),
        ("htop", Command::ReopenClosed(SessionId::from(8)), true),
        ("Close Pane", Command::CloseTerminal(t), true),
        ("Close Window", Command::CloseWindow, true),
        ("Quit and End Everything", Command::QuitAll, true),
        ("Copy", Command::Copy, true),
        ("Paste", Command::Paste(t), true),
        ("Paste Raw", Command::PasteRaw(t), true),
        ("Select All", Command::SelectAll(t), true),
        ("Command Palette…", Command::OpenPalette, true),
        ("Scratch Terminal", Command::ToggleScratch, true),
        ("Resize Panes", Command::ResizeMode, true),
        ("Font Bigger", Command::FontBigger, true),
        ("Font Smaller", Command::FontSmaller, true),
        ("Font Reset", Command::FontReset, true),
        (
            "Move Tab to New Window",
            Command::MoveTabToNewWindow(TabId::from(1)),
            true,
        ),
        ("Promote Scratch to Tab", Command::PromoteScratch, true),
    ];
    // By label and command: a profile's label is also in Pane › Split with
    // Profile, and a closed session's command also in Reopen Last Closed.
    for (label, command, on) in old {
        let e = TOP_MENUS
            .iter()
            .find_map(|m| {
                flat(&menu_entries(m, &cx))
                    .into_iter()
                    .find(|e| e.label == label && command_of(e) == Some(command))
                    .cloned()
            })
            .unwrap_or_else(|| panic!("{label} is missing"));
        assert_eq!(enabled(&e), on, "{label}");
    }

    // The bare state: every built-in item is still there (letters never
    // depend on the window's state); what has no target or cannot act is
    // disabled.
    let cx = bare(&f);
    for (label, on) in [
        ("Copy", false),
        ("Paste", false),
        ("Paste Raw", false),
        ("Select All", false),
        ("Split Right", false),
        ("Split Down", false),
        ("Resize Panes", false),
        ("Close Pane", false),
        ("Rename Tab…", false),
        ("Close Tab", false),
        ("Close Other Tabs", false),
        ("Move Tab Left", false),
        ("Move Tab Right", false),
        ("Reopen Last Closed", false),
        ("Move Tab to New Window", false),
        ("Promote Scratch to Tab", false),
        ("Activity panel", false),
        ("New Tab", true),
        ("New Window", true),
        ("Open Overview", true),
        ("Close Window", true),
        ("Quit and End Everything", true),
        ("Scratch Terminal", true),
        ("Command Palette…", true),
    ] {
        let (_, e) = find_label(&cx, label).unwrap_or_else(|| panic!("{label} is missing"));
        assert_eq!(enabled(&e), on, "{label}");
    }
    let tab = menu_entries(top("Tab"), &cx);
    let closed = tab.iter().find(|e| e.label == "Recently Closed").unwrap();
    let EntryKind::Submenu(sub) = &closed.kind else {
        panic!("Recently Closed is not a submenu");
    };
    assert_eq!(sub.as_slice(), [Entry::note("Nothing closed yet")]);
}

#[test]
fn tab_entries_act_on_the_active_tab() {
    let f = fixture();
    let cx = WindowFacts {
        active_tab: Some(TabId::from(2)),
        ..full(&f)
    };
    for (label, command) in [
        ("Rename Tab…", Command::RenameTab(TabId::from(2))),
        ("Close Other Tabs", Command::CloseOtherTabs(TabId::from(2))),
        (
            "Move Tab to New Window",
            Command::MoveTabToNewWindow(TabId::from(2)),
        ),
    ] {
        let (menu, e) = find(&cx, command).unwrap_or_else(|| panic!("{label} is missing"));
        assert_eq!((menu, e.label.as_str()), ("Tab", label));
        assert!(enabled(&e));
    }
    // One tab: nothing else to close or move away.
    let cx = WindowFacts {
        tabs: &f.tabs[..1],
        ..full(&f)
    };
    assert!(!enabled(&find_label(&cx, "Close Other Tabs").unwrap().1));
    assert!(enabled(
        &find(&cx, Command::RenameTab(TabId::from(1))).unwrap().1
    ));
    // No active tab: no tab to act on, so shown but disabled.
    let cx = WindowFacts {
        active_tab: None,
        ..full(&f)
    };
    for label in ["Rename Tab…", "Close Other Tabs", "Move Tab to New Window"] {
        let (_, e) = find_label(&cx, label).unwrap_or_else(|| panic!("{label} is missing"));
        assert!(!enabled(&e), "{label}");
    }
}

#[test]
fn promote_pane_is_disabled_for_a_lone_pane() {
    let f = fixture();
    let t = term();
    let cx = full(&f);
    assert!(enabled(&find(&cx, Command::PromotePane(t)).unwrap().1));
    let lone = WindowFacts {
        focused_alone_in_tab: true,
        ..full(&f)
    };
    assert!(!enabled(
        &find_label(&lone, "Promote Pane to Tab").unwrap().1
    ));
}

#[test]
fn promote_pane_is_disabled_while_the_scratch_terminal_has_the_keyboard() {
    let f = fixture();
    let scratch = TerminalId::from(99);
    let cx = WindowFacts {
        key_target: Some(scratch),
        scratch_has_keyboard: true,
        ..full(&f)
    };
    let e = entry_at(&cx, &["Pane", "Promote Pane to Tab"]);
    assert_eq!(
        command_of(&e),
        None,
        "it would promote {:?}",
        command_of(&e)
    );
    // The entry stays, so the letters after it do not move.
    assert_eq!(e.letter, Some('p'));
    // Nothing in the bar promotes the pane under the scratch terminal.
    assert!(find(&cx, Command::PromotePane(term())).is_none());
    assert!(find(&cx, Command::PromotePane(scratch)).is_none());
}

#[test]
fn the_edit_menu_checks_witty_mode() {
    let f = fixture();
    for on in [true, false] {
        let cx = WindowFacts {
            witty_mode: on,
            ..full(&f)
        };
        let edit = menu_entries(top("Edit"), &cx);
        let last = edit.last().expect("Edit has entries");
        assert_eq!(last.label, "Witty Mode");
        assert_eq!(last.letter, Some('w'));
        assert_eq!(last.shortcut.as_deref(), Some("Ctrl+Shift+L"));
        assert!(
            matches!(last.kind, EntryKind::Check { checked, command: Some(Command::ToggleWittyMode) } if checked == on),
            "{:?}",
            last.kind
        );
    }
}

#[test]
fn items_sit_in_their_noun_menus() {
    let t = term();
    let f = fixture();
    let cx = full(&f);
    for (menu, command) in [
        ("Edit", Command::Copy),
        ("Edit", Command::Paste(t)),
        ("Edit", Command::PasteRaw(t)),
        ("Edit", Command::SelectAll(t)),
        ("Edit", Command::Find(t)),
        ("Edit", Command::SelectMode(t)),
        ("Edit", Command::PreviousPrompt(t)),
        ("Edit", Command::NextPrompt(t)),
        ("Edit", Command::PreviousFailedCommand(t)),
        ("Edit", Command::ScrollCommandToTop(t)),
        ("Edit", Command::SelectCommandOutput(t)),
        ("Edit", Command::CopyLastOutput(t)),
        ("Edit", Command::QuickSelect(t)),
        ("Edit", Command::FontBigger),
        ("Edit", Command::FontSmaller),
        ("Edit", Command::FontReset),
        ("Edit", Command::SaveFontSize),
        ("Pane", Command::Split(t, SplitDir::Right)),
        ("Pane", Command::Split(t, SplitDir::Down)),
        ("Pane", Command::SplitWith(t, SplitDir::Right, 0)),
        ("Pane", Command::SplitWith(t, SplitDir::Right, 1)),
        ("Pane", Command::ResizeMode),
        ("Pane", Command::CloseTerminal(t)),
        (
            "Pane",
            Command::MovePaneToWorkspace(t, WorkspaceChoice::New),
        ),
        ("Pane", Command::ToggleActivityPanel(t)),
        ("File", Command::OpenPalette),
        ("File", Command::OpenSettings),
        ("File", Command::CloseWindow),
        ("File", Command::QuitAll),
        ("Tab", Command::SetTabPosition(TabPosition::Top)),
        ("Tab", Command::NewTab),
        ("Tab", Command::NewTabWith(0)),
        ("Tab", Command::RenameTab(TabId::from(1))),
        ("Tab", Command::CloseOtherTabs(TabId::from(1))),
        ("Tab", Command::MoveTabToNewWindow(TabId::from(1))),
        ("Tab", Command::CloseTab(TabId::from(1))),
        (
            "Tab",
            Command::MoveTab {
                tab: TabId::from(1),
                to: 1,
            },
        ),
        ("Tab", Command::SelectTab(TabId::from(1))),
        ("Tab", Command::ReopenClosed(SessionId::from(7))),
        ("Workspace", Command::NewWorkspace),
        ("Workspace", Command::RenameWorkspace),
        ("Workspace", Command::EndWorkspace(WorkspaceId::from(1))),
        ("Workspace", Command::OpenWorkspace(WorkspaceId::from(1))),
        (
            "Workspace",
            Command::MoveTabToWorkspace(TabId::from(1), WorkspaceChoice::New),
        ),
        ("Pane", Command::PromotePane(t)),
        ("Workspace", Command::ToggleScratch),
        ("Workspace", Command::PromoteScratch),
        ("File", Command::NewWindow),
        ("Workspace", Command::OpenOverview),
    ] {
        let (found, _) = find(&cx, command).unwrap_or_else(|| panic!("{command:?} is missing"));
        assert_eq!(found, menu, "{command:?}");
    }
}

fn render(out: &mut String, entries: &[Entry], depth: usize) {
    let pad = "  ".repeat(depth + 1);
    for e in entries {
        let letter = e.letter.unwrap_or('-');
        match &e.kind {
            EntryKind::Separator => writeln!(out, "{pad}---").unwrap(),
            EntryKind::Note => writeln!(out, "{pad}{letter} {} (note)", e.label).unwrap(),
            EntryKind::Submenu(sub) => {
                writeln!(out, "{pad}{letter} {} ›", e.label).unwrap();
                render(out, sub, depth + 1);
            }
            EntryKind::Command { command } => {
                write!(out, "{pad}{letter} {}", e.label).unwrap();
                if let Some(s) = &e.shortcut {
                    write!(out, " [{s}]").unwrap();
                }
                if command.is_none() {
                    out.push_str(" (disabled)");
                }
                out.push('\n');
            }
            EntryKind::Radio { selected, .. } => {
                write!(out, "{pad}{letter} {}", e.label).unwrap();
                if let Some(s) = &e.shortcut {
                    write!(out, " [{s}]").unwrap();
                }
                if *selected {
                    out.push_str(" (selected)");
                }
                out.push('\n');
            }
            EntryKind::Check { command, checked } => {
                write!(out, "{pad}{letter} {}", e.label).unwrap();
                if let Some(s) = &e.shortcut {
                    write!(out, " [{s}]").unwrap();
                }
                if *checked {
                    out.push_str(" (checked)");
                }
                if command.is_none() {
                    out.push_str(" (disabled)");
                }
                out.push('\n');
            }
        }
    }
}

#[test]
fn help_menu_has_its_three_items() {
    let f = fixture();
    let entries = menu_entries(top("Help"), &full(&f));
    let got: Vec<(&str, Option<char>, Option<Command>)> = entries
        .iter()
        .map(|e| (e.label.as_str(), e.letter, command_of(e)))
        .collect();
    assert_eq!(
        got,
        [
            (
                "Keyboard Shortcuts",
                Some('k'),
                Some(Command::ShowShortcuts)
            ),
            ("User Guides", Some('u'), Some(Command::OpenUserGuides)),
            ("Tab markers", Some('m'), Some(Command::ShowTabMarkers)),
            ("About Witty", Some('a'), Some(Command::ShowAbout)),
        ]
    );
}

#[test]
fn built_in_letters_are_pinned() {
    let f = fixture();
    let cx = full(&f);
    let mut out = String::new();
    for m in TOP_MENUS {
        writeln!(out, "{} ({})", m.title, m.letter).unwrap();
        render(&mut out, &menu_entries(m, &cx), 0);
    }
    insta::assert_snapshot!(out);
}

/// Every letter of every level, recursively, with its path.
fn all_letters(entries: &[Entry], path: &str, out: &mut Vec<(String, char)>) {
    for e in entries {
        let here = format!("{path} › {}", e.label);
        out.extend(e.letter.map(|l| (here.clone(), l)));
        if let EntryKind::Submenu(sub) = &e.kind {
            all_letters(sub, &here, out);
        }
    }
}

#[test]
fn every_menu_letter_is_a_lowercase_ascii_letter_or_a_digit() {
    let mut f = fixture();
    // Many workspaces, so the dynamic rows run past the letters.
    f.workspaces = (1..=40)
        .map(|i| workspace(i, &format!("w{i}"), i == 1))
        .collect();
    let mut all = Vec::new();
    for cx in [full(&f), bare(&f)] {
        for m in TOP_MENUS {
            all_letters(&menu_entries(m, &cx), m.title, &mut all);
        }
    }
    assert!(all.len() > 100, "the walk found {} letters", all.len());
    for (path, letter) in all {
        assert!(
            letter.is_ascii_lowercase() || letter.is_ascii_digit(),
            "{path}: {letter:?}"
        );
    }
    for m in TOP_MENUS {
        assert!(m.letter.is_ascii_lowercase(), "{}", m.title);
    }
}

#[test]
fn close_window_and_quit_show_their_configured_shortcuts() {
    let mut f = fixture();
    f.bindings
        .push((parse_chord("ctrl+shift+q").unwrap(), Action::QuitAll));
    f.bindings
        .push((parse_chord("ctrl+alt+w").unwrap(), Action::CloseWindow));
    let cx = full(&f);
    let (_, close) = find(&cx, Command::CloseWindow).unwrap();
    let (_, quit) = find(&cx, Command::QuitAll).unwrap();
    assert_eq!(close.shortcut.as_deref(), Some("Ctrl+Alt+W"));
    assert_eq!(quit.shortcut.as_deref(), Some("Ctrl+Shift+Q"));
}

/// The table command an entry of the bar shows, found by its label.
fn spec_of(e: &Entry) -> Option<&'static crate::command::CommandSpec> {
    crate::command::CommandId::ALL
        .iter()
        .map(|id| id.spec())
        .find(|spec| spec.label == e.label)
}

#[test]
fn every_entry_with_an_action_shows_its_shortcut() {
    let mut f = fixture();
    // Every action bound, each to its own chord.
    f.bindings = Action::ALL
        .iter()
        .enumerate()
        .map(|(i, &a)| {
            let mut chord = Chord::default();
            chord.ctrl = true;
            chord.key = format!("k{i}");
            (chord, a)
        })
        .collect();
    let cx = full(&f);
    let mut asked = 0;
    for m in TOP_MENUS {
        let entries = menu_entries(m, &cx);
        // Dynamic lists' rows are no table command: profiles show their own
        // shortcuts (tested above); closed sessions and workspaces have none.
        for e in flat(&entries) {
            let Some(spec) = spec_of(e) else { continue };
            asked += 1;
            let want = chord_label(cx.bindings, spec.action);
            assert_eq!(
                e.shortcut, want,
                "{} › {} shows the wrong shortcut",
                m.title, e.label
            );
        }
    }
    // Every table command the bar places (68) was asked about.
    assert_eq!(asked, 68);
}

/// The table commands no bar menu offers: the palette and shortcuts run
/// them (tab cycling, scrolling, resize steps, going to a tab by
/// number, and menu mode itself).
const PALETTE_ONLY: &[CommandId] = &[
    CommandId::NextTab,
    CommandId::PrevTab,
    CommandId::ScrollPageUp,
    CommandId::ScrollPageDown,
    CommandId::ResizeLeft,
    CommandId::ResizeRight,
    CommandId::ResizeUp,
    CommandId::ResizeDown,
    CommandId::GoToTab1,
    CommandId::GoToTab2,
    CommandId::GoToTab3,
    CommandId::GoToTab4,
    CommandId::GoToTab5,
    CommandId::GoToTab6,
    CommandId::GoToTab7,
    CommandId::GoToTab8,
    CommandId::GoToLastTab,
    CommandId::TabStyleWrap,
    CommandId::TabStyleScroll,
    CommandId::AgentMessages,
    CommandId::MenuMode,
];

/// The title of the menu each table command in `items` sits in (fixed
/// submenus included), into `out`.
fn placed(title: &'static str, items: &[layout::Item], out: &mut Vec<(CommandId, &'static str)>) {
    for &item in items {
        if let Some(id) = item.id() {
            out.push((id, title));
        }
        if let layout::Item::Submenu(_, _, sub) = item {
            placed(title, sub, out);
        }
    }
}

/// Each table command not in exactly one place, a bar menu (by title) or
/// `palette_only`, with the places it is in.
fn misplaced(menus: &[(&'static str, &[layout::Item])], palette_only: &[CommandId]) -> Vec<String> {
    let mut at = Vec::new();
    for (title, items) in menus {
        placed(title, items, &mut at);
    }
    CommandId::ALL
        .iter()
        .filter_map(|&id| {
            let mut places: Vec<&str> = at
                .iter()
                .filter(|(placed, _)| *placed == id)
                .map(|(_, title)| *title)
                .collect();
            if palette_only.contains(&id) {
                places.push("palette only");
            }
            (places.len() != 1).then(|| format!("{id:?}: {places:?}"))
        })
        .collect()
}

/// The bar's menus as (title, layout).
fn bar_layouts() -> Vec<(&'static str, &'static [layout::Item])> {
    TOP_MENUS
        .iter()
        .map(|m| (m.title, layout::layout(m.id)))
        .collect()
}

#[test]
fn every_command_is_placed_or_palette_only() {
    // No command is offered only by a context menu or the New button, so
    // there is no context-only list.
    assert_eq!(
        misplaced(&bar_layouts(), PALETTE_ONLY),
        Vec::<String>::new()
    );
}

#[test]
fn a_command_in_two_places_or_none_is_misplaced() {
    const TWICE: &[layout::Item] = &[layout::Item::Command(CommandId::Copy)];
    let mut menus = bar_layouts();
    menus.push(("Twice", TWICE));
    assert_eq!(
        misplaced(&menus, PALETTE_ONLY),
        [r#"Copy: ["Edit", "Twice"]"#]
    );
    // Placed in a menu and listed as palette-only.
    let both = [PALETTE_ONLY, &[CommandId::NewTab]].concat();
    assert_eq!(
        misplaced(&bar_layouts(), &both),
        [r#"NewTab: ["Tab", "palette only"]"#]
    );
    // Nowhere.
    let short = &PALETTE_ONLY[..PALETTE_ONLY.len() - 1];
    assert_eq!(misplaced(&bar_layouts(), short), ["MenuMode: []"]);
}

#[test]
fn placed_commands_follow_each_menu() {
    use CommandId as C;
    assert_eq!(
        layout::placed_commands(MenuId::File),
        [
            C::NewWindow,
            C::OpenGit,
            C::FileBrowser,
            C::CommandPalette,
            C::OpenSettings,
            C::CloseWindow,
            C::QuitAll
        ]
    );
    // A fixed submenu's commands count where it sits.
    let tab = layout::placed_commands(MenuId::Tab);
    assert!(
        tab.ends_with(&[C::TabPositionTop, C::TabPositionBottom]),
        "{tab:?}"
    );
    assert!(layout::placed_commands(MenuId::Pane).contains(&C::ToggleActivityPanel));
    // No command is placed in two menus, and every placed one is outside
    // the palette-only list.
    let mut seen: Vec<CommandId> = Vec::new();
    for m in TOP_MENUS {
        for id in layout::placed_commands(m.id) {
            assert!(!seen.contains(&id), "{id:?} in two menus");
            assert!(!PALETTE_ONLY.contains(&id), "{id:?} is palette-only");
            seen.push(id);
        }
    }
    assert_eq!(seen.len() + PALETTE_ONLY.len(), CommandId::ALL.len());
}

#[test]
fn tab_menu_offers_tab_position_only() {
    let f = fixture();
    for (cx, top_on, bottom_on) in [(full(&f), true, false), (bare(&f), false, true)] {
        let tab = menu_entries(top("Tab"), &cx);
        let pos = tab.iter().find(|e| e.label == "Tab Position").unwrap();
        assert_eq!(pos.letter, Some('p'));
        let EntryKind::Submenu(sub) = &pos.kind else {
            panic!("Tab Position is not a submenu");
        };
        let sel = |label: &str| {
            let e = sub.iter().find(|e| e.label == label).unwrap();
            let EntryKind::Radio { selected, .. } = e.kind else {
                panic!("{label} is not a radio");
            };
            (command_of(e), selected)
        };
        assert_eq!(
            sel("Top"),
            (Some(Command::SetTabPosition(TabPosition::Top)), top_on)
        );
        assert_eq!(
            sel("Bottom"),
            (
                Some(Command::SetTabPosition(TabPosition::Bottom)),
                bottom_on
            )
        );
        // Tab Style lives in Settings and the palette, not here.
        assert!(tab.iter().all(|e| e.label != "Tab Style"));
    }
}

#[test]
fn pane_menu_checks_the_focused_terminals_activity_panel() {
    let f = fixture();
    let t = term();
    let (menu, e) = find(&full(&f), Command::ToggleActivityPanel(t)).unwrap();
    assert_eq!(
        (menu, e.label.as_str(), e.letter),
        ("Pane", "Activity panel", Some('a'))
    );
    assert_eq!(e.shortcut.as_deref(), Some("Ctrl+Shift+Y"));
    assert!(matches!(
        e.kind,
        EntryKind::Check {
            command: Some(_),
            checked: true,
        }
    ));
    // Closed, or no focused terminal to act on.
    let cx = WindowFacts {
        activity_panel: PanelItem::default(),
        ..full(&f)
    };
    let (_, e) = find(&cx, Command::ToggleActivityPanel(t)).unwrap();
    assert!(matches!(e.kind, EntryKind::Check { checked: false, .. }));
    let (_, e) = find_label(&bare(&f), "Activity panel").unwrap();
    assert!(!enabled(&e));
}

#[test]
fn profiles_and_closed_sessions_use_list_keys() {
    let f = fixture();
    let tab = menu_entries(top("Tab"), &full(&f));
    let sub = |label: &str| -> Vec<Entry> {
        let e = tab.iter().find(|e| e.label == label).unwrap();
        let EntryKind::Submenu(sub) = &e.kind else {
            panic!("{label} is not a submenu");
        };
        sub.clone()
    };
    for label in ["New Tab with Profile", "Recently Closed"] {
        let sub = sub(label);
        let keys: Vec<_> = sub.iter().map(|e| e.letter).collect();
        assert_eq!(keys, [Some('1'), Some('2')], "{label}");
    }
    let profiles = sub("New Tab with Profile");
    assert_eq!(profiles[0].shortcut, None);
    assert_eq!(profiles[1].shortcut.as_deref(), Some("Ctrl+Shift+K"));
}

#[test]
fn shortcut_keys_split_into_boxes_with_display_names() {
    assert_eq!(
        chord_keys(&parse_chord("ctrl+pageup").unwrap()),
        ["Ctrl", "PgUp"]
    );
    assert_eq!(
        chord_keys(&parse_chord("ctrl+alt+shift+plus").unwrap()),
        ["Ctrl", "Alt", "Shift", "Plus"]
    );
}

#[test]
fn chord_labels_read_like_shortcuts() {
    let b = default_bindings();
    assert_eq!(
        chord_label(&b, Action::NewTab).as_deref(),
        Some("Ctrl+Shift+T")
    );
    assert_eq!(
        chord_label(&b, Action::SplitRight).as_deref(),
        Some("Alt+Shift+Right")
    );
    assert_eq!(
        chord_label(&b, Action::ScrollPageUp).as_deref(),
        Some("Shift+PgUp")
    );
    assert_eq!(chord_label(&[], Action::NewTab), None);
}

#[test]
fn panel_item_says_when_the_terminal_is_too_narrow() {
    let item = |open, too_narrow| PanelItem {
        open,
        too_narrow,
        agent_commands: 0,
        agent_messages: 0,
    };
    assert_eq!(panel_item_label(item(false, false)), "Activity panel");
    assert_eq!(panel_item_label(item(true, false)), "Activity panel");
    assert_eq!(
        panel_item_label(item(true, true)),
        "Activity panel (terminal too narrow)"
    );
}

#[test]
fn session_labels_show_the_folder() {
    let mut s = SessionView::default();
    s.title = witty_protocol::WireName::cut("vim");
    s.cwd = Some(witty_protocol::WirePath::new("/tmp").expect("fits"));
    assert_eq!(session_label(&s, None), "vim — /tmp");
    s.cwd = None;
    s.title = witty_protocol::WireName::default();
    assert_eq!(session_label(&s, None), "(untitled)");
}

/// The entries of the Tab menu's submenu `label`.
fn tab_sub(cx: &WindowFacts<'_>, label: &str) -> Vec<Entry> {
    let tab = menu_entries(top("Tab"), cx);
    let e = tab.iter().find(|e| e.label == label).unwrap();
    let EntryKind::Submenu(sub) = &e.kind else {
        panic!("{label} is not a submenu");
    };
    sub.clone()
}

#[test]
fn tab_keyboard_entries_follow_the_active_tab_and_show_shortcuts() {
    let f = fixture();
    let tab_labels = |cx: &WindowFacts<'_>| -> Vec<String> {
        menu_entries(top("Tab"), cx)
            .iter()
            .filter(|e| !matches!(e.kind, EntryKind::Separator))
            .map(|e| e.label.clone())
            .collect()
    };
    assert_eq!(
        tab_labels(&full(&f)),
        [
            "New Tab",
            "New Tab with Profile",
            "Rename Tab…",
            "Close Tab",
            "Close Other Tabs",
            "Move Tab Left",
            "Move Tab Right",
            "Move Tab to New Window",
            "Go to Tab",
            "Reopen Last Closed",
            "Recently Closed",
            "Tab Position",
        ]
    );
    // First tab of two: can move right, not left.
    let cx = full(&f);
    let (_, left) = find_label(&cx, "Move Tab Left").unwrap();
    assert!(!enabled(&left));
    assert_eq!(left.letter, Some('h'));
    let (_, right) = find(
        &cx,
        Command::MoveTab {
            tab: TabId::from(1),
            to: 1,
        },
    )
    .unwrap();
    assert!(enabled(&right));
    assert_eq!(right.letter, Some('l'));
    assert_eq!(right.shortcut.as_deref(), Some("Ctrl+Shift+Right"));
    // Last tab of two: the other way round.
    let cx = WindowFacts {
        active_tab: Some(TabId::from(2)),
        ..full(&f)
    };
    let (_, left) = find(
        &cx,
        Command::MoveTab {
            tab: TabId::from(2),
            to: 0,
        },
    )
    .unwrap();
    assert!(enabled(&left));
    assert_eq!(left.shortcut.as_deref(), Some("Ctrl+Shift+Left"));
    assert!(!enabled(&find_label(&cx, "Move Tab Right").unwrap().1));
    // Close Tab and Reopen Last Closed.
    let (_, close) = find(&cx, Command::CloseTab(TabId::from(2))).unwrap();
    assert!(enabled(&close));
    // The closed list is newest first: Reopen Last Closed reopens [0].
    let (_, reopen) = find_label(&cx, "Reopen Last Closed").unwrap();
    assert_eq!(
        command_of(&reopen),
        Some(Command::ReopenClosed(SessionId::from(7)))
    );
    assert!(enabled(&reopen));
    assert!(!enabled(
        &find_label(&bare(&f), "Reopen Last Closed").unwrap().1
    ));
}

#[test]
fn recently_closed_cuts_a_deep_folder_from_the_left() {
    let deep = format!("/home/{}/project", "d".repeat(40));
    let s = closed_session(7, "notes", Some(&deep));
    let label = closed_label(&s, None).text;
    let folder = label.strip_prefix("notes — ").unwrap();
    assert!(
        folder.starts_with('…') && folder.ends_with("/project"),
        "{label}"
    );
    assert_eq!(folder.chars().count(), 32);
    assert!(
        session_label(&s, None).ends_with(&deep),
        "the dialog's is whole"
    );
}

#[test]
fn go_to_tab_and_recently_closed_cut_long_titles() {
    let long = "t".repeat(60);
    let cut = format!("{}…", "t".repeat(47));
    let mut f = fixture();
    f.tabs[1] = tab(2, &long);
    f.closed[0] = closed_session(7, &long, Some("/tmp"));
    let sub = tab_sub(&full(&f), "Go to Tab");
    assert_eq!(sub[1].label, cut);
    // A short folder is kept whole.
    assert_eq!(
        closed_label(&f.closed[0], None).text,
        format!("{cut} — /tmp")
    );
    assert_eq!(
        session_label(&f.closed[0], None),
        format!("{long} — /tmp"),
        "the dialog's"
    );
}

#[test]
fn go_to_tab_lists_the_tabs_with_list_keys_and_stays_when_empty() {
    let f = fixture();
    let sub = tab_sub(&full(&f), "Go to Tab");
    let got: Vec<_> = sub
        .iter()
        .map(|e| {
            (
                e.label.as_str(),
                e.letter,
                command_of(e),
                e.shortcut.clone(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (
                "zsh",
                Some('1'),
                Some(Command::SelectTab(TabId::from(1))),
                Some("Ctrl+Alt+1".into())
            ),
            (
                "vim",
                Some('2'),
                Some(Command::SelectTab(TabId::from(2))),
                Some("Ctrl+Alt+2".into())
            ),
        ]
    );
    // No tabs: the entry is still there, with a note.
    assert_eq!(
        tab_sub(&bare(&f), "Go to Tab").as_slice(),
        [Entry::note("No tabs")]
    );
}

#[test]
fn go_to_tab_marks_the_active_tab() {
    let f = fixture();
    let marks = |cx: &WindowFacts<'_>| -> Vec<bool> {
        tab_sub(cx, "Go to Tab")
            .iter()
            .map(|e| matches!(e.kind, EntryKind::Radio { selected: true, .. }))
            .collect()
    };
    assert_eq!(marks(&full(&f)), [true, false]);
    let mut cx = full(&f);
    cx.active_tab = Some(TabId::from(2));
    assert_eq!(marks(&cx), [false, true]);
    // A marked entry keeps its list key and its chord.
    let sub = tab_sub(&cx, "Go to Tab");
    assert_eq!(sub[1].shortcut.as_deref(), Some("Ctrl+Alt+2"));
    assert_eq!(sub[1].letter, Some('2'));
    assert_eq!(
        command_of(&sub[1]),
        Some(Command::SelectTab(TabId::from(2)))
    );
    // No active tab: no mark.
    cx.active_tab = None;
    assert_eq!(marks(&cx), [false, false]);
    // The ninth tab has no action or chord, and is still marked.
    let tabs: Vec<TabView> = (0..9).map(|i| tab(i + 1, &format!("t{i}"))).collect();
    let mut cx = full(&f);
    cx.tabs = &tabs;
    cx.active_tab = Some(TabId::from(9));
    let sub = tab_sub(&cx, "Go to Tab");
    assert_eq!(sub.len(), 9);
    assert!(matches!(
        sub[8].kind,
        EntryKind::Radio { selected: true, .. }
    ));
    assert_eq!(sub[8].shortcut, None);
    assert_eq!(marks(&cx).iter().filter(|m| **m).count(), 1);
}

fn workspace_sub(cx: &WindowFacts<'_>, label: &str) -> Vec<Entry> {
    let menu = if label == "Move Pane to Workspace" {
        "Pane"
    } else {
        "Workspace"
    };
    let entries = menu_entries(top(menu), cx);
    match entries
        .into_iter()
        .find(|e| e.label == label)
        .map(|e| e.kind)
    {
        Some(EntryKind::Submenu(sub)) => sub,
        other => panic!("{label}: {other:?}"),
    }
}

/// (label, command, enabled, radio mark) of each entry; separators and
/// notes as their label alone.
fn summary(entries: &[Entry]) -> Vec<(String, Option<Command>, bool, bool)> {
    entries
        .iter()
        .map(|e| {
            let selected = matches!(e.kind, EntryKind::Radio { selected: true, .. });
            (e.label.clone(), command_of(e), enabled(e), selected)
        })
        .collect()
}

#[test]
fn switch_to_workspace_lists_every_workspace_and_marks_this_one() {
    let f = fixture();
    let row = |l: &str, id: u64, sel: bool| {
        let open = Command::OpenWorkspace(WorkspaceId::from(id));
        (l.to_owned(), Some(open), true, sel)
    };
    assert_eq!(
        summary(&workspace_sub(&full(&f), "Switch to Workspace")),
        vec![
            row("witty", 1, true),
            row("notes (in another window)", 2, false),
        ]
    );
    let none = workspace_sub(&bare(&f), "Switch to Workspace");
    assert!(matches!(
        none[..],
        [Entry {
            kind: EntryKind::Note,
            ..
        }]
    ));
}

/// New Workspace holds `n`, so the workspace rows never take it, however
/// many there are.
#[test]
fn move_to_workspace_letters_stay_unique_with_many_workspaces() {
    let mut f = fixture();
    f.workspaces = (1..=40)
        .map(|i| workspace(i, &format!("w{i}"), i == 1))
        .collect();
    let cx = full(&f);
    for (menu, label) in [
        ("Workspace", "Move Tab to Workspace"),
        ("Pane", "Move Pane to Workspace"),
    ] {
        let entries = menu_entries(top(menu), &cx);
        let EntryKind::Submenu(sub) = &entries.iter().find(|e| e.label == label).unwrap().kind
        else {
            panic!("{label} is not a submenu");
        };
        let letters: Vec<char> = sub.iter().filter_map(|e| e.letter).collect();
        for (i, a) in letters.iter().enumerate() {
            assert!(!letters[i + 1..].contains(a), "{label}: {a:?} repeats");
        }
        let new = sub.iter().find(|e| e.label == "New Workspace").unwrap();
        assert_eq!(new.letter, Some('n'), "{label}");
    }
}

#[test]
fn move_to_workspace_offers_the_others_then_a_new_one() {
    let f = fixture();
    let t = term();
    let other = WorkspaceChoice::Existing(WorkspaceId::from(2));
    let sep = (String::new(), None, true, false);
    assert_eq!(
        summary(&workspace_sub(&full(&f), "Move Tab to Workspace")),
        vec![
            (
                "notes (in another window)".to_owned(),
                Some(Command::MoveTabToWorkspace(TabId::from(1), other)),
                true,
                false
            ),
            sep.clone(),
            (
                "New Workspace".to_owned(),
                Some(Command::MoveTabToWorkspace(
                    TabId::from(1),
                    WorkspaceChoice::New
                )),
                true,
                false
            ),
        ]
    );
    assert_eq!(
        summary(&workspace_sub(&full(&f), "Move Pane to Workspace")),
        vec![
            (
                "notes (in another window)".to_owned(),
                Some(Command::MovePaneToWorkspace(t, other)),
                true,
                false
            ),
            sep,
            (
                "New Workspace".to_owned(),
                Some(Command::MovePaneToWorkspace(t, WorkspaceChoice::New)),
                true,
                false
            ),
        ]
    );
    // The tab may move even when its pane cannot move separately.
    let lone = WindowFacts {
        tabs: &f.tabs[..1],
        focused_alone: true,
        ..full(&f)
    };
    assert_eq!(
        summary(&workspace_sub(&lone, "Move Tab to Workspace")),
        summary(&workspace_sub(&full(&f), "Move Tab to Workspace"))
    );
    {
        let label = "Move Pane to Workspace";
        let sub = workspace_sub(&lone, label);
        assert!(
            matches!(
                sub[..],
                [Entry {
                    kind: EntryKind::Note,
                    ..
                }]
            ),
            "{label}: {sub:?}"
        );
    }
}

#[test]
fn a_window_with_no_workspace_disables_what_needs_one() {
    let f = fixture();
    // Even with stale targets: nothing here may act on a workspace.
    let cx = WindowFacts {
        has_workspace: false,
        ..full(&f)
    };
    let t = term();
    // Disabled entries carry no command: found by where they sit.
    let disabled: [&[&str]; 20] = [
        &["Edit", "Copy"],
        &["Edit", "Paste"],
        &["Edit", "Select All"],
        &["Pane", "Split Right"],
        &["Pane", "Split Down"],
        &["Pane", "Split with Profile", ">_  Shell"],
        &["Pane", "Resize Panes"],
        &["Pane", "Promote Pane to Tab"],
        &["Pane", "Close Pane"],
        &["Tab", "Rename Tab…"],
        &["Tab", "Close Tab"],
        &["Tab", "Close Other Tabs"],
        &["Tab", "Move Tab Right"],
        &["Tab", "Move Tab to New Window"],
        &["Tab", "Go to Tab", "vim"],
        &["Workspace", "Rename Workspace…"],
        &["Workspace", "End Workspace…"],
        &["Workspace", "Scratch Terminal"],
        &["Workspace", "Promote Scratch to Tab"],
        &["Pane", "Activity panel"],
    ];
    for path in disabled {
        let e = entry_at(&cx, path);
        assert!(!enabled(&e), "{path:?} is enabled");
    }
    // The moves offer no destination (a note stands in their submenus).
    for command in [
        Command::MoveTabToWorkspace(TabId::from(1), WorkspaceChoice::New),
        Command::MovePaneToWorkspace(t, WorkspaceChoice::New),
    ] {
        assert!(find(&cx, command).is_none(), "{command:?} is offered");
    }
    // What attaches a new workspace in place, and what needs none, stays.
    for command in [
        Command::NewTab,
        Command::NewTabWith(0),
        Command::NewWorkspace,
        Command::NewWindow,
        Command::OpenOverview,
        Command::CloseWindow,
        Command::QuitAll,
        Command::ReopenClosed(f.closed[0].id),
        Command::OpenPalette,
        Command::OpenSettings,
        Command::FontBigger,
    ] {
        let (_, e) = find(&cx, command).unwrap_or_else(|| panic!("{command:?} is missing"));
        assert!(enabled(&e), "{command:?} is disabled");
    }
}

#[test]
fn badge_counts_and_caps() {
    assert_eq!(badge_text(0), None);
    assert_eq!(badge_text(1).as_deref(), Some("1"));
    assert_eq!(badge_text(99).as_deref(), Some("99"));
    assert_eq!(badge_text(100).as_deref(), Some("99+"));
}

/// Runs one headless frame of the menu bar (menu mode off) in a window
/// 1440 wide and returns what it picked.
fn bar_frame(
    h: &mut HeadlessUi,
    f: &Fixture,
    overview: OverviewButton,
    events: Vec<egui::Event>,
) -> Option<Command> {
    bar_frame_at(h, f, overview, events, 1440.0)
}

/// [`bar_frame`] in a window `width` wide.
fn bar_frame_at(
    h: &mut HeadlessUi,
    f: &Fixture,
    overview: OverviewButton,
    events: Vec<egui::Event>,
    width: f32,
) -> Option<Command> {
    bar_frame_facts(h, &full(f), overview, events, width)
}

/// [`bar_frame_at`] for the given window facts.
fn bar_frame_facts(
    h: &mut HeadlessUi,
    facts: &WindowFacts<'_>,
    overview: OverviewButton,
    events: Vec<egui::Event>,
    width: f32,
) -> Option<Command> {
    let colors = crisp_dark();
    let mut picked = None;
    h.screen = egui::vec2(width, 900.0);
    let drawn = h.frame(events, |ui| {
        egui::Panel::top("witty-menu")
            .frame(crate::chrome::menu_frame(&colors))
            .show_separator_line(false)
            .show(ui, |ui| {
                picked = menu_bar(ui, facts, &MenuBarMode::Off, None, &colors, overview, QUIET);
            });
    });
    LAST.with(|c| *c.borrow_mut() = drawn);
    picked.map(|p| match p {
        MenuPick::Run(c) => c,
        MenuPick::OpenSubmenu { .. } => panic!("menu mode is off, yet a pick opened a submenu"),
    })
}

thread_local! {
    /// What the last [`bar_frame`] drew and reported.
    static LAST: std::cell::RefCell<Drawn> = std::cell::RefCell::new(Drawn::default());
}

/// The colour the last bar frame drew the text `s` in.
fn text_color(s: &str) -> Color32 {
    LAST.with(|c| c.borrow().text_color(s))
}

/// The labels of the widgets the last bar frame reported clicked.
fn clicked_labels() -> Vec<String> {
    LAST.with(|c| c.borrow().clicked_labels())
}

/// The vertical centre of the text `s` the last bar frame drew.
fn text_center_y(s: &str) -> f32 {
    LAST.with(|c| c.borrow().text_center_y(s))
}

#[test]
fn the_overview_label_shares_the_menu_titles_line() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let shown = OverviewButton {
        count: 0,
        open: false,
        shown: true,
    };
    let _ = bar_frame(&mut h, &f, shown, vec![]);
    let _ = bar_frame(&mut h, &f, shown, vec![]);
    let (title, label) = (text_center_y("Pane"), text_center_y("Overview"));
    assert!((title - label).abs() < 1.0, "title {title}, label {label}");
}

#[test]
fn badge_text_is_readable_on_every_scheme() {
    let marker = crate::status::marker(StatusView::NeedsYou).unwrap().color;
    for name in witty_config::SCHEME_NAMES {
        let colors = crate::chrome::chrome_colors(&witty_config::scheme(name).unwrap());
        let ink = badge_text_color(&colors, marker);
        let r = crate::chrome::contrast32(ink, marker);
        assert!(r >= 4.5, "{name}: badge text contrast {r}");
    }
}

#[test]
fn the_overview_button_sits_at_the_right_and_a_click_opens_it() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let shown = OverviewButton {
        count: 3,
        open: false,
        shown: true,
    };
    let _ = bar_frame(&mut h, &f, shown, vec![]);
    let at = egui::pos2(1400.0, 15.0);
    let _ = bar_frame(&mut h, &f, shown, vec![egui::Event::PointerMoved(at)]);
    assert_eq!(
        bar_frame(&mut h, &f, shown, click_at(at)),
        Some(Command::OpenOverview)
    );
}

#[test]
fn no_button_when_the_window_has_no_workspace() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let hidden = OverviewButton {
        count: 3,
        open: false,
        shown: false,
    };
    let _ = bar_frame(&mut h, &f, hidden, vec![]);
    let at = egui::pos2(1400.0, 15.0);
    let _ = bar_frame(&mut h, &f, hidden, vec![egui::Event::PointerMoved(at)]);
    // The pill is there instead: a click at the right end opens no Overview.
    assert_ne!(
        bar_frame(&mut h, &f, hidden, click_at(at)),
        Some(Command::OpenOverview)
    );
}

/// The galley rect of the text `s` the last bar frame drew.
fn text_rect(s: &str) -> egui::Rect {
    LAST.with(|c| c.borrow().text_rect(s))
}

/// The rectangle filled with `fill` holding `at` that the last bar frame drew.
fn filled_rect_at(fill: Color32, at: egui::Pos2) -> Option<egui::Rect> {
    LAST.with(|c| c.borrow().filled_rect_at(fill, at))
}

fn crisp_dark() -> ChromeColors {
    crate::chrome::chrome_colors(&witty_config::scheme("crisp-dark").unwrap())
}

/// The badges as they are by default: Witty mode on, `hints = "always"`,
/// nothing held.
const HINTS_ON: hints::HintFacts = hints::HintFacts {
    witty_mode: true,
    hints: witty_config::MenuHints::Always,
    held: false,
};

/// No badges outside menu mode (`hints = "never"`): the bar tests that
/// measure titles and rows.
const QUIET: hints::HintFacts = hints::HintFacts {
    hints: witty_config::MenuHints::Never,
    ..HINTS_ON
};

const NO_OVERVIEW: OverviewButton = OverviewButton {
    count: 0,
    open: false,
    shown: false,
};

#[test]
fn a_menu_title_has_the_chrome_padding() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    let text = text_rect("Pane");
    let _ = bar_frame(
        &mut h,
        &f,
        NO_OVERVIEW,
        vec![egui::Event::PointerMoved(text.center())],
    );
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    let fill = filled_rect_at(crisp_dark().hover, text.center()).expect("no hovered title fill");
    let expansion = h.ctx.global_style().visuals.widgets.hovered.expansion;
    let want = text.width() + 2.0 * 10.0 + 2.0 * expansion;
    assert!(
        (fill.width() - want).abs() < 0.5,
        "title fill {} wide for text {} wide (want {want})",
        fill.width(),
        text.width()
    );
}

#[test]
fn a_hovered_menu_row_gets_the_pop_up_fill_and_padding() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    let _ = bar_frame(
        &mut h,
        &f,
        NO_OVERVIEW,
        click_at(text_rect("Help").center()),
    );
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    let row = text_rect("About Witty");
    let _ = bar_frame(
        &mut h,
        &f,
        NO_OVERVIEW,
        vec![egui::Event::PointerMoved(row.center())],
    );
    // Past the pop-up's fade-in, which draws its fills translucent.
    for _ in 0..10 {
        let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    }
    let fill = filled_rect_at(crisp_dark().menu_hover, row.center())
        .expect("no hovered row in the pop-up hover fill");
    assert!(
        fill.height() >= row.height() + 2.0 * 5.0,
        "row fill {} high for text {} high",
        fill.height(),
        row.height()
    );
}

#[test]
fn a_menus_separators_are_the_divider() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    let file = click_at(text_rect("File").center());
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, file);
    // Past the pop-up's fade-in, which draws its lines translucent.
    for _ in 0..20 {
        let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    }
    let lines: Vec<egui::Stroke> = LAST.with(|c| {
        let shapes = &c.borrow().shapes;
        shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::LineSegment {
                    points: [a, b],
                    stroke,
                } if (a.y - b.y).abs() < 0.1 => Some(*stroke),
                _ => None,
            })
            .collect()
    });
    assert_ne!(lines, [], "the File menu has separators");
    let want = egui::Stroke::new(1.0, crisp_dark().divider);
    assert!(lines.iter().all(|s| *s == want), "{lines:?}");
}

const THREE: OverviewButton = OverviewButton {
    count: 3,
    open: false,
    shown: true,
};

#[test]
fn the_overview_label_turns_strong_when_hovered_or_open_like_the_titles() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let colors = crisp_dark();
    let _ = bar_frame(&mut h, &f, THREE, vec![]);
    let _ = bar_frame(&mut h, &f, THREE, vec![]);
    assert_eq!(text_color("Overview"), colors.text, "at rest");
    let at = text_rect("Overview").center();
    let _ = bar_frame(&mut h, &f, THREE, vec![egui::Event::PointerMoved(at)]);
    let _ = bar_frame(&mut h, &f, THREE, vec![]);
    assert_eq!(text_color("Overview"), colors.strong, "hovered");
    let open = OverviewButton {
        open: true,
        ..THREE
    };
    let _ = bar_frame(&mut h, &f, open, vec![egui::Event::PointerGone]);
    assert_eq!(text_color("Overview"), colors.strong, "open");
}

#[test]
fn the_overview_button_names_itself_and_its_count() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let _ = bar_frame(&mut h, &f, THREE, vec![]);
    let _ = bar_frame(&mut h, &f, THREE, vec![]);
    let at = text_rect("Overview").center();
    let _ = bar_frame(&mut h, &f, THREE, vec![egui::Event::PointerMoved(at)]);
    let _ = bar_frame(&mut h, &f, THREE, click_at(at));
    assert_eq!(
        clicked_labels(),
        vec!["Overview, 3 terminals need you".to_owned()]
    );
    let none = OverviewButton { count: 0, ..THREE };
    let _ = bar_frame(&mut h, &f, none, vec![]);
    let _ = bar_frame(&mut h, &f, none, click_at(at));
    assert_eq!(clicked_labels(), vec!["Overview".to_owned()]);
}

#[test]
fn in_a_narrow_window_the_overview_button_leaves_the_menus_their_clicks() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let wide = OverviewButton {
        count: 100,
        ..THREE
    };
    let _ = bar_frame(&mut h, &f, wide, vec![]);
    let _ = bar_frame(&mut h, &f, wide, vec![]);
    // Room for every title, but not for the Overview button beside them.
    let help = text_rect("Help");
    let width = help.right() + 10.0 + 10.0 + 20.0;
    let _ = bar_frame_at(&mut h, &f, wide, vec![], width);
    let _ = bar_frame_at(&mut h, &f, wide, vec![], width);
    let at = text_rect("Help").center();
    let _ = bar_frame_at(&mut h, &f, wide, vec![egui::Event::PointerMoved(at)], width);
    let picked = bar_frame_at(&mut h, &f, wide, click_at(at), width);
    assert_eq!(picked, None, "the click went to the Overview button");
    let _ = bar_frame_at(&mut h, &f, wide, vec![], width);
    let _ = text_rect("About Witty"); // the Help menu opened
}

#[test]
fn the_overview_button_is_filled_with_the_chromes_hover_and_active_colours() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let colors = crisp_dark();
    let _ = bar_frame(&mut h, &f, THREE, vec![]);
    let _ = bar_frame(&mut h, &f, THREE, vec![]);
    let at = text_rect("Overview").center();
    for fill in [colors.hover, colors.active] {
        assert_eq!(filled_rect_at(fill, at), None, "{fill:?} at rest");
    }
    let _ = bar_frame(&mut h, &f, THREE, vec![egui::Event::PointerMoved(at)]);
    let _ = bar_frame(&mut h, &f, THREE, vec![]);
    assert!(filled_rect_at(colors.hover, at).is_some(), "hover fill");
    assert_eq!(filled_rect_at(colors.active, at), None, "only hover");
    let open = OverviewButton {
        open: true,
        ..THREE
    };
    let _ = bar_frame(&mut h, &f, open, vec![egui::Event::PointerGone]);
    assert!(filled_rect_at(colors.active, at).is_some(), "open fill");
    assert_eq!(filled_rect_at(colors.hover, at), None, "only active");
}

#[test]
fn the_badge_is_a_needs_you_pill_with_readable_text() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let colors = crisp_dark();
    let marker = crate::status::marker(StatusView::NeedsYou).unwrap().color;
    let _ = bar_frame(&mut h, &f, THREE, vec![]);
    let _ = bar_frame(&mut h, &f, THREE, vec![]);
    let digit = text_rect("3").center();
    let pill = filled_rect_at(marker, digit).expect("no pill behind the count");
    assert!(pill.width() >= pill.height(), "a pill is as wide as tall");
    let ink = text_color("3");
    assert_eq!(ink, badge_text_color(&colors, marker));
    let ratio = crate::chrome::contrast32(ink, marker);
    assert!(ratio >= 4.5, "the count reads on the pill: {ratio:.2}");
    let none = OverviewButton { count: 0, ..THREE };
    let _ = bar_frame(&mut h, &f, none, vec![]);
    assert_eq!(filled_rect_at(marker, digit), None, "no badge at zero");
}

/// Every command the bar's menus offer for `cx`, submenus included.
fn all_commands(cx: &WindowFacts<'_>) -> Vec<Command> {
    TOP_MENUS
        .iter()
        .flat_map(|m| {
            let entries = menu_entries(m, cx);
            flat(&entries)
                .into_iter()
                .filter_map(command_of)
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn single_mode_hides_new_window_entries() {
    let f = fixture();
    let opens_window =
        |c: &Command| matches!(c, Command::NewWindow | Command::MoveTabToNewWindow(_));
    let single = WindowFacts {
        window_mode: WindowMode::Single,
        ..full(&f)
    };
    let offered: Vec<Command> = all_commands(&single)
        .into_iter()
        .filter(opens_window)
        .collect();
    assert_eq!(offered, vec![], "single window mode offers no new window");
    assert!(find(&single, Command::NewWorkspace).is_some());
    // Open Overview keeps its letter.
    let (_, overview) = find(&single, Command::OpenOverview).expect("Open Overview");
    let (_, before) = find(&full(&f), Command::OpenOverview).expect("Open Overview");
    assert_eq!(overview.letter, before.letter);
    for mode in [WindowMode::Window, WindowMode::Switcher] {
        let cx = WindowFacts {
            window_mode: mode,
            ..full(&f)
        };
        assert_eq!(
            all_commands(&cx).iter().filter(|c| opens_window(c)).count(),
            2,
            "New Window and Move Tab to New Window in {mode:?}"
        );
    }
}

/// A headless window holding one context menu's function in a plain panel,
/// driven a frame at a time.
struct MenuRig {
    h: HeadlessUi,
    styles: crate::chrome::MenuStyles,
}

type MenuFn<'a> = dyn FnMut(&mut Ui, &crate::chrome::MenuStyles) -> Option<Command> + 'a;

impl MenuRig {
    fn new() -> Self {
        let h = HeadlessUi::new(egui::vec2(800.0, 600.0));
        let styles = crate::chrome::menu_styles(&h.ctx, &crisp_dark());
        Self { h, styles }
    }

    /// One frame with `events`: what the menu picked in it, and what it drew.
    fn frame(
        &mut self,
        events: Vec<egui::Event>,
        menu: &mut MenuFn<'_>,
    ) -> (Option<Command>, Drawn) {
        let mut picked = None;
        let styles = &self.styles;
        let drawn = self.h.frame(events, |ui| {
            egui::CentralPanel::default().show(ui, |ui| picked = menu(ui, styles));
        });
        (picked, drawn)
    }

    /// Two frames with no input: the fonts installed, the layout settled.
    fn settle(&mut self, menu: &mut MenuFn<'_>) -> Drawn {
        let _ = self.frame(vec![], menu);
        self.frame(vec![], menu).1
    }

    /// Finds the text `label` in one frame, hovers it in the next and
    /// clicks it in the third; the command the click picked.
    fn click(&mut self, label: &str, menu: &mut MenuFn<'_>) -> Option<Command> {
        let at = self.settle(menu).text_rect(label).center();
        let _ = self.frame(vec![egui::Event::PointerMoved(at)], menu);
        self.frame(click_at(at), menu).0
    }
}

fn drew(drawn: &Drawn, text: &str) -> bool {
    drawn
        .shapes
        .iter()
        .any(|cs| matches!(&cs.shape, egui::Shape::Text(t) if t.galley.text() == text))
}

const PANEL: PanelItem = PanelItem {
    open: false,
    too_narrow: false,
    agent_commands: 0,
    agent_messages: 0,
};

/// The tab menu of the last of `tab_count` tabs, in `mode`, with the
/// fixture's workspaces: the facts aimed at that tab, its focused terminal
/// `term()`.
fn tab_menu_of(
    f: &Fixture,
    tab_count: usize,
    mode: WindowMode,
) -> impl FnMut(&mut Ui, &crate::chrome::MenuStyles) -> Option<Command> + '_ {
    let facts = WindowFacts {
        tabs: &f.tabs[..tab_count],
        active_tab: f.tabs[..tab_count].last().map(|t| t.id),
        activity_panel: PANEL,
        window_mode: mode,
        ..full(f)
    };
    move |ui, styles| tab_menu(ui, &facts, styles)
}

#[test]
fn the_activity_panel_check_reads_on_its_box() {
    let f = fixture();
    let facts = WindowFacts {
        tabs: &f.tabs[..2],
        active_tab: f.tabs[..2].last().map(|t| t.id),
        activity_panel: PanelItem {
            open: true,
            too_narrow: false,
            agent_commands: 0,
            agent_messages: 0,
        },
        ..full(&f)
    };
    let mut menu =
        move |ui: &mut Ui, styles: &crate::chrome::MenuStyles| tab_menu(ui, &facts, styles);
    let drawn = MenuRig::new().settle(&mut menu);
    let label = drawn.text_rect("Activity panel");
    // The box: the filled rect left of the label, on its row.
    let boxed = drawn
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Rect(r)
                if r.fill.a() > 0
                    && r.rect.right() <= label.left()
                    && r.rect.y_range().contains(label.center().y) =>
            {
                Some(r.clone())
            }
            _ => None,
        })
        .expect("the check box's box is drawn");
    let mark = drawn
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Path(p)
                if p.points.iter().all(|q| boxed.rect.expand(1.0).contains(*q)) =>
            {
                match p.stroke.color {
                    egui::epaint::ColorMode::Solid(c) => Some(c),
                    egui::epaint::ColorMode::UV(_) => None,
                }
            }
            _ => None,
        })
        .expect("the check mark is drawn in the box");
    let r = crate::chrome::contrast32(mark, boxed.fill);
    assert!(
        r >= crate::chrome::MIN_CONTRAST,
        "the mark reads {r:.2} on its box"
    );
}

#[test]
fn the_tab_menu_runs_each_entry_on_its_tab() {
    let f = fixture();
    for (label, want) in [
        ("Close", Command::CloseTab(TabId::from(2))),
        ("Close Others", Command::CloseOtherTabs(TabId::from(2))),
        ("Rename", Command::RenameTab(TabId::from(2))),
        (
            "Move to New Window",
            Command::MoveTabToNewWindow(TabId::from(2)),
        ),
        ("Activity panel", Command::ToggleActivityPanel(term())),
        ("Tab markers", Command::ShowTabMarkers),
    ] {
        let mut menu = tab_menu_of(&f, 2, WindowMode::Window);
        assert_eq!(
            MenuRig::new().click(label, &mut menu),
            Some(want),
            "{label}"
        );
    }
}

#[test]
fn the_tab_menu_of_a_lone_tab_offers_only_what_one_tab_can_do() {
    let f = fixture();
    let mut menu = tab_menu_of(&f, 1, WindowMode::Window);
    // Close and Rename act on the one tab (tab 1, the only one).
    assert_eq!(
        MenuRig::new().click("Close", &mut menu),
        Some(Command::CloseTab(TabId::from(1)))
    );
    assert_eq!(
        MenuRig::new().click("Rename", &mut menu),
        Some(Command::RenameTab(TabId::from(1)))
    );
    // The rows that need a second tab are drawn but give no command.
    for label in ["Close Others", "Move to New Window"] {
        let mut rig = MenuRig::new();
        assert_eq!(rig.click(label, &mut menu), None, "{label}");
    }
    // Move to Workspace remains available.
    let mut rig = MenuRig::new();
    assert_eq!(rig.click("Move to Workspace", &mut menu), None);
    let after = rig.settle(&mut menu);
    assert!(drew(&after, "New Workspace"), "the submenu did not open");
}

#[test]
fn the_tab_menu_in_single_window_mode_has_no_new_window_row() {
    let f = fixture();
    let mut menu = tab_menu_of(&f, 2, WindowMode::Single);
    let drawn = MenuRig::new().settle(&mut menu);
    assert!(!drew(&drawn, "Move to New Window"));
    for label in ["Close", "Close Others", "Rename", "Move to Workspace"] {
        assert!(drew(&drawn, label), "{label} is missing");
    }
}

#[test]
fn the_tab_menu_moves_a_tab_to_a_workspace() {
    let f = fixture();
    let mut menu = tab_menu_of(&f, 2, WindowMode::Window);
    let mut rig = MenuRig::new();
    assert_eq!(rig.click("Move to Workspace", &mut menu), None);
    let open = rig.settle(&mut menu);
    assert!(drew(&open, "notes (in another window)"));
    let at = open.text_rect("notes (in another window)").center();
    let _ = rig.frame(vec![egui::Event::PointerMoved(at)], &mut menu);
    assert_eq!(
        rig.frame(click_at(at), &mut menu).0,
        Some(Command::MoveTabToWorkspace(
            TabId::from(2),
            WorkspaceChoice::Existing(WorkspaceId::from(2))
        ))
    );
    let mut rig = MenuRig::new();
    let _ = rig.click("Move to Workspace", &mut menu);
    assert_eq!(
        rig.click("New Workspace", &mut menu),
        Some(Command::MoveTabToWorkspace(
            TabId::from(2),
            WorkspaceChoice::New
        ))
    );
}

/// The pane menu of terminal 1: the pane's facts as the call site knows them.
#[derive(Clone, Copy)]
struct PaneFacts {
    has_selection: bool,
    alone: bool,
    alone_in_tab: bool,
}

const PANE: PaneFacts = PaneFacts {
    has_selection: true,
    alone: false,
    alone_in_tab: false,
};

/// The facts aimed at terminal 1, a pane, as the app builds them for its
/// menu.
fn pane_facts(f: &Fixture, facts: PaneFacts) -> WindowFacts<'_> {
    WindowFacts {
        has_selection: facts.has_selection,
        focused_alone: facts.alone,
        focused_alone_in_tab: facts.alone_in_tab,
        activity_panel: PANEL,
        ..full(f)
    }
}

fn pane_menu_of(
    f: &Fixture,
    facts: PaneFacts,
) -> impl FnMut(&mut Ui, &crate::chrome::MenuStyles) -> Option<Command> + '_ {
    let facts = pane_facts(f, facts);
    move |ui, styles| pane_menu(ui, &facts, styles)
}

#[test]
fn the_pane_menu_runs_each_entry_on_its_pane() {
    let f = fixture();
    let t = term();
    for (label, want) in [
        ("Copy", Command::Copy),
        ("Paste", Command::Paste(t)),
        ("Paste Raw", Command::PasteRaw(t)),
        ("Split Right", Command::Split(t, SplitDir::Right)),
        ("Split Down", Command::Split(t, SplitDir::Down)),
        ("Promote Pane to Tab", Command::PromotePane(t)),
        ("Activity panel", Command::ToggleActivityPanel(t)),
        ("Close", Command::CloseTerminal(t)),
    ] {
        let mut menu = pane_menu_of(&f, PANE);
        assert_eq!(
            MenuRig::new().click(label, &mut menu),
            Some(want),
            "{label}"
        );
    }
}

#[test]
fn the_pane_menu_without_a_selection_cannot_copy() {
    let f = fixture();
    let facts = PaneFacts {
        has_selection: false,
        ..PANE
    };
    let mut menu = pane_menu_of(&f, facts);
    assert_eq!(MenuRig::new().click("Copy", &mut menu), None);
    assert_eq!(
        MenuRig::new().click("Paste", &mut menu),
        Some(Command::Paste(term()))
    );
}

#[test]
fn the_pane_menu_swaps_only_toward_an_existing_neighbor() {
    let f = fixture();
    let right = TerminalId::from(2);
    let rect = witty_core::Rect {
        x: 0.,
        y: 0.,
        w: 180.,
        h: 100.,
    };
    let positions = [
        (term().into(), rect),
        (right.into(), witty_core::Rect { x: 180., ..rect }),
    ];
    let mut facts = pane_facts(&f, PANE);
    facts.split_rects = &positions;
    let mut menu = |ui: &mut Ui, styles: &crate::chrome::MenuStyles| pane_menu(ui, &facts, styles);
    for (label, expected) in [
        ("Swap Left", None),
        (
            "Swap Right",
            Some(Command::SwapPanes(TabId(1), term(), right)),
        ),
    ] {
        let mut rig = MenuRig::new();
        assert_eq!(rig.click("Swap Pane", &mut menu), None);
        assert_eq!(rig.click(label, &mut menu), expected);
    }
}

#[test]
fn the_pane_menu_splits_with_a_profile() {
    let f = fixture();
    let mut menu = pane_menu_of(&f, PANE);
    let mut rig = MenuRig::new();
    assert_eq!(rig.click("Split with Profile", &mut menu), None);
    let second = crate::profiles::item_text(&f.profiles[1]);
    assert_eq!(
        rig.click(&second, &mut menu),
        Some(Command::SplitWith(term(), SplitDir::Right, 1))
    );
}

#[test]
fn a_pane_alone_in_its_tab_cannot_be_promoted_but_can_move() {
    let f = fixture();
    let facts = PaneFacts {
        alone_in_tab: true,
        ..PANE
    };
    let mut menu = pane_menu_of(&f, facts);
    assert_eq!(MenuRig::new().click("Promote Pane to Tab", &mut menu), None);
    let mut rig = MenuRig::new();
    assert_eq!(rig.click("Move Pane to Workspace", &mut menu), None);
    assert_eq!(
        rig.click("New Workspace", &mut menu),
        Some(Command::MovePaneToWorkspace(term(), WorkspaceChoice::New))
    );
}

#[test]
fn a_pane_alone_in_its_workspace_can_be_promoted_but_not_moved() {
    let f = fixture();
    let facts = PaneFacts {
        alone: true,
        ..PANE
    };
    let mut menu = pane_menu_of(&f, facts);
    assert_eq!(
        MenuRig::new().click("Promote Pane to Tab", &mut menu),
        Some(Command::PromotePane(term()))
    );
    let mut rig = MenuRig::new();
    assert_eq!(rig.click("Move Pane to Workspace", &mut menu), None);
    let after = rig.settle(&mut menu);
    assert!(!drew(&after, "New Workspace"), "the submenu opened");
}

#[test]
fn the_activity_panel_row_says_when_the_terminal_is_too_narrow() {
    let f = fixture();
    let narrow = PanelItem {
        open: true,
        too_narrow: true,
        agent_commands: 0,
        agent_messages: 0,
    };
    let facts = WindowFacts {
        activity_panel: narrow,
        ..pane_facts(&f, PANE)
    };
    let mut menu = |ui: &mut Ui, styles: &crate::chrome::MenuStyles| pane_menu(ui, &facts, styles);
    assert_eq!(
        MenuRig::new().click("Activity panel (terminal too narrow)", &mut menu),
        Some(Command::ToggleActivityPanel(term()))
    );
}

#[test]
fn the_scratch_menu_runs_each_entry() {
    let f = fixture();
    let t = term();
    // The facts aimed at the scratch terminal `t`: it has the keyboard.
    let scratch = |has_selection| WindowFacts {
        key_target: Some(t),
        scratch_has_keyboard: true,
        has_selection,
        ..full(&f)
    };
    for (label, want) in [
        ("Copy", Command::Copy),
        ("Paste", Command::Paste(t)),
        ("Paste Raw", Command::PasteRaw(t)),
        ("Promote to Tab", Command::PromoteScratch),
        ("Hide", Command::ToggleScratch),
    ] {
        let facts = scratch(true);
        let mut menu =
            |ui: &mut Ui, styles: &crate::chrome::MenuStyles| scratch_menu(ui, &facts, styles);
        assert_eq!(
            MenuRig::new().click(label, &mut menu),
            Some(want),
            "{label}"
        );
    }
    // Nothing selected: Copy is drawn but gives no command.
    let facts = scratch(false);
    let mut menu =
        |ui: &mut Ui, styles: &crate::chrome::MenuStyles| scratch_menu(ui, &facts, styles);
    assert_eq!(MenuRig::new().click("Copy", &mut menu), None);
    assert_eq!(
        MenuRig::new().click("Hide", &mut menu),
        Some(Command::ToggleScratch)
    );
}

#[test]
fn single_window_mode_offers_no_second_window_anywhere() {
    use crate::new_button::{NewItem, new_menu_items};
    use crate::palette::{BuiltinSource, PaletteSource, PaletteTarget};
    let second_window = [CommandId::NewWindow, CommandId::MoveTabToNewWindow];
    let f = fixture();
    // Each surface, in the mode that has no second window and in the one
    // that has: the bar, the tab menu, the New button, the palette, Help.
    for (mode, expect) in [
        (WindowMode::Single, false),
        (WindowMode::Window, true),
        (WindowMode::Switcher, true),
    ] {
        let cx = WindowFacts {
            window_mode: mode,
            ..full(&f)
        };
        let bar = all_commands(&cx)
            .into_iter()
            .any(|c| matches!(c, Command::NewWindow | Command::MoveTabToNewWindow(_)));
        let mut menu = tab_menu_of(&f, 2, mode);
        let tab_menu = drew(&MenuRig::new().settle(&mut menu), "Move to New Window");
        let button = new_menu_items(1, &cx)
            .into_iter()
            .any(|i| matches!(i, NewItem::Command(id) if second_window.contains(&id)));
        let mut entries = Vec::new();
        BuiltinSource.entries(&cx, &mut entries);
        let palette = entries
            .iter()
            .any(|e| matches!(e.target, PaletteTarget::Builtin(id) if second_window.contains(&id)));
        let help = crate::help::shortcut_rows(&cx, true)
            .iter()
            .any(|(what, _)| second_window.iter().any(|id| what == id.spec().name));
        for (surface, listed) in [
            ("bar", bar),
            ("tab menu", tab_menu),
            ("New button", button),
            ("palette", palette),
            ("Help", help),
        ] {
            assert_eq!(listed, expect, "{surface} in {mode:?}");
        }
    }
}

/// One headless frame of the menu bar in menu mode `mode` with `highlight`,
/// for the window `cx`: what a click picked, and what was drawn.
fn mode_frame(
    h: &mut HeadlessUi,
    cx: &WindowFacts<'_>,
    mode: &MenuBarMode,
    highlight: Option<usize>,
    events: Vec<egui::Event>,
) -> (Option<MenuPick>, Drawn) {
    let colors = crisp_dark();
    let mut picked = None;
    let drawn = h.frame(events, |ui| {
        egui::Panel::top("witty-menu")
            .frame(crate::chrome::menu_frame(&colors))
            .show_separator_line(false)
            .show(ui, |ui| {
                picked = menu_bar(ui, cx, mode, highlight, &colors, NO_OVERVIEW, HINTS_ON);
            });
    });
    (picked, drawn)
}

/// Menu mode with `path` open, drawn until its drop-downs have faded in.
fn mode_settled(
    h: &mut HeadlessUi,
    cx: &WindowFacts<'_>,
    path: &[usize],
    highlight: Option<usize>,
) -> Drawn {
    let mode = MenuBarMode::Open(path.to_vec());
    let mut drawn = Drawn::default();
    for _ in 0..12 {
        drawn = mode_frame(h, cx, &mode, highlight, vec![]).1;
    }
    drawn
}

/// The text shape drawn with exactly `text`.
fn text_shape<'a>(drawn: &'a Drawn, text: &str) -> &'a egui::epaint::TextShape {
    drawn
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.text() == text => Some(t),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{text:?} is drawn"))
}

/// In menu mode with `path` open, clicks the text `text`: what the click
/// picked.
fn mode_click(cx: &WindowFacts<'_>, path: &[usize], text: &str) -> Option<MenuPick> {
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let mode = MenuBarMode::Open(path.to_vec());
    let at = text_shape(&mode_settled(&mut h, cx, path, None), text)
        .visual_bounding_rect()
        .center();
    let _ = mode_frame(&mut h, cx, &mode, None, vec![egui::Event::PointerMoved(at)]);
    mode_frame(&mut h, cx, &mode, None, click_at(at)).0
}

/// The Tab menu's index in the bar and the index of its entry `label`.
fn tab_entry(cx: &WindowFacts<'_>, label: &str) -> (usize, Entry) {
    let tab = menu_entries(top("Tab"), cx);
    let i = tab.iter().position(|e| e.label == label).unwrap();
    (i, tab[i].clone())
}

const TAB_MENU: usize = 3;

#[test]
fn in_menu_mode_a_click_opens_a_submenu_and_runs_an_entry_inside_one() {
    let f = fixture();
    let cx = full(&f);
    assert_eq!(TOP_MENUS[TAB_MENU].title, "Tab");
    let (go, go_entry) = tab_entry(&cx, "Go to Tab");
    let (position, position_entry) = tab_entry(&cx, "Tab Position");
    // A submenu's entry opens it, as its letter does.
    assert_eq!(
        mode_click(&cx, &[TAB_MENU], &position_entry.label),
        Some(MenuPick::OpenSubmenu {
            depth: 0,
            index: position
        })
    );
    // An entry inside the open submenu runs.
    let vim = &tab_sub(&cx, "Go to Tab")[1];
    assert_eq!(
        mode_click(&cx, &[TAB_MENU, go], &vim.label),
        Some(MenuPick::Run(Command::SelectTab(TabId::from(2))))
    );
    // The parent of the open submenu: it opens it again (stays open).
    assert_eq!(
        mode_click(&cx, &[TAB_MENU, go], &go_entry.label),
        Some(MenuPick::OpenSubmenu {
            depth: 0,
            index: go
        })
    );
    // Another submenu's entry of the level above opens that one instead.
    assert_eq!(
        mode_click(&cx, &[TAB_MENU, go], &position_entry.label),
        Some(MenuPick::OpenSubmenu {
            depth: 0,
            index: position
        })
    );
}

#[test]
fn in_menu_mode_a_click_on_a_disabled_entry_or_a_note_picks_nothing() {
    let f = fixture();
    let cx = full(&f);
    // The first tab of two cannot move left.
    let (_, left) = tab_entry(&cx, "Move Tab Left");
    assert!(!enabled(&left));
    assert_eq!(mode_click(&cx, &[TAB_MENU], &left.label), None);
    // No tabs: Go to Tab holds a note.
    let bare = bare(&f);
    let (go, _) = tab_entry(&bare, "Go to Tab");
    assert_eq!(mode_click(&bare, &[TAB_MENU, go], "No tabs"), None);
}

/// The badge drawn just left of the text `text` on its row: its keycap's
/// rect shape, filled `hint_lit` when lit, unfilled when faint.
fn badge_before(drawn: &Drawn, text: &str) -> Option<egui::epaint::RectShape> {
    let at = drawn.text_rect(text);
    drawn.shapes.iter().find_map(|cs| match &cs.shape {
        egui::Shape::Rect(r)
            if r.rect.right() <= at.left()
                && at.left() - r.rect.right() < 12.0
                && (r.rect.center().y - at.center().y).abs() < 2.0 =>
        {
            Some(r.clone())
        }
        _ => None,
    })
}

/// Whether `text` has a lit badge (`Some(true)`), a faint one
/// (`Some(false)`) or none.
fn badge_lit(drawn: &Drawn, text: &str) -> Option<bool> {
    let colors = crisp_dark();
    badge_before(drawn, text).map(|r| {
        assert!(
            r.fill == colors.hint_lit || r.fill == Color32::TRANSPARENT,
            "{text:?}: a badge filled {:?}",
            r.fill
        );
        r.fill == colors.hint_lit
    })
}

/// The menu bar with menu mode off and `hints`, for `cx`: `title` opened
/// with a click, then (when given) its submenu `sub` opened by hovering,
/// each drawn until it has faded in. What the last frame drew.
fn mouse_menu(
    cx: &WindowFacts<'_>,
    hints: hints::HintFacts,
    title: &str,
    sub: Option<&str>,
) -> Drawn {
    let colors = crisp_dark();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let frame = |h: &mut HeadlessUi, events: Vec<egui::Event>| {
        h.frame(events, |ui| {
            egui::Panel::top("witty-menu")
                .frame(crate::chrome::menu_frame(&colors))
                .show_separator_line(false)
                .show(ui, |ui| {
                    let _ = menu_bar(ui, cx, &MenuBarMode::Off, None, &colors, NO_OVERVIEW, hints);
                });
        })
    };
    let settle = |h: &mut HeadlessUi, events: Vec<egui::Event>| {
        let mut drawn = frame(h, events);
        for _ in 0..12 {
            drawn = frame(h, vec![]);
        }
        drawn
    };
    let at = settle(&mut h, vec![]).text_rect(title).center();
    let mut drawn = settle(&mut h, click_at(at));
    if let Some(sub) = sub {
        let at = drawn.text_rect(sub).center();
        drawn = settle(&mut h, vec![egui::Event::PointerMoved(at)]);
    }
    drawn
}

#[test]
fn a_mouse_opened_menu_shows_faint_letters_and_keeps_their_room() {
    let f = fixture();
    let on_facts = WindowFacts {
        closed: &[],
        witty_mode: true,
        ..full(&f)
    };
    let off_facts = WindowFacts {
        witty_mode: false,
        ..on_facts
    };
    let off_hints = hints::HintFacts {
        witty_mode: false,
        ..HINTS_ON
    };
    let recent = Some("Recently Closed");
    for (title, sub) in [("Tab", recent), ("Edit", None)] {
        let on = mouse_menu(&on_facts, HINTS_ON, title, sub);
        let off = mouse_menu(&off_facts, off_hints, title, sub);
        let quiet = mouse_menu(&on_facts, QUIET, title, sub);
        let entries = menu_entries(top(title), &on_facts);
        let lettered: Vec<&Entry> = entries.iter().filter(|e| e.letter.is_some()).collect();
        assert!(lettered.iter().any(|e| enabled(e)), "{title}");
        for e in lettered {
            // Faint whether or not the entry can run: a mouse-opened menu
            // never lights its letters.
            assert_eq!(
                badge_lit(&on, &e.label),
                Some(false),
                "{title} › {:?}",
                e.label
            );
            // Witty mode off: hidden, its room kept.
            assert!(badge_before(&off, &e.label).is_none(), "{:?} off", e.label);
            assert_eq!(
                on.text_rect(&e.label).left(),
                off.text_rect(&e.label).left()
            );
            assert!(
                on.text_rect(&e.label).left() > quiet.text_rect(&e.label).left() + 8.0,
                "{:?}: the badge's room",
                e.label
            );
        }
    }
    // A note (no letter) keeps the slot's room beside its menu's badges.
    let note = "Nothing closed yet";
    let (on, quiet) = (
        mouse_menu(&on_facts, HINTS_ON, "Tab", recent),
        mouse_menu(&on_facts, QUIET, "Tab", recent),
    );
    assert!(badge_before(&on, note).is_none());
    assert!(on.text_rect(note).left() > quiet.text_rect(note).left() + 8.0);
    // Edit's Witty Mode is a check row like the others: its badge, then a
    // mark beside its shortcut at the right.
    let edit = mouse_menu(&on_facts, HINTS_ON, "Edit", None);
    assert_eq!(badge_lit(&edit, "Witty Mode"), Some(false));
    assert!(drew(&edit, "✔ Ctrl+Shift+L"));
    let row = edit.text_rect("Witty Mode");
    let copy = edit.text_rect("Copy");
    assert_eq!(
        row.left(),
        copy.left(),
        "Witty Mode's label lines up with Copy's"
    );
}

#[test]
fn menu_mode_draws_each_open_level_with_its_badges_and_highlight() {
    let f = fixture();
    let cx = full(&f);
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let (go, _) = tab_entry(&cx, "Go to Tab");
    // Go to Tab open, its second row highlighted.
    let drawn = mode_settled(&mut h, &cx, &[TAB_MENU, go], Some(1));
    let style = h.ctx.global_style();
    let selected = style.visuals.selection.bg_fill;
    let highlighted = |label: &str| {
        let at = drawn.text_rect(label).center();
        drawn.filled_rect_at(selected, at).is_some()
    };
    // The open top menu's title is lit; the others' are faint.
    assert_eq!(badge_lit(&drawn, "Tab"), Some(true));
    assert_eq!(badge_lit(&drawn, "File"), Some(false));
    // The top menu: every entry with a key shows it lit, a disabled one's
    // faint; the entry whose submenu is open is highlighted, and only it.
    let tab = menu_entries(top("Tab"), &cx);
    for (i, e) in tab.iter().enumerate() {
        if e.letter.is_some() {
            assert_eq!(
                badge_lit(&drawn, &e.label),
                Some(enabled(e)),
                "{:?}",
                e.label
            );
            assert_eq!(highlighted(&e.label), i == go, "{:?}", e.label);
        }
    }
    assert!(
        tab.iter().any(|e| e.letter.is_some() && !enabled(e)),
        "the fixture has a disabled entry with a letter"
    );
    // The submenu: its rows' keys, the highlight on the second.
    let rows = tab_sub(&cx, "Go to Tab");
    assert_eq!(rows.len(), 2);
    for (i, e) in rows.iter().enumerate() {
        assert_eq!(badge_lit(&drawn, &e.label), Some(true), "{:?}", e.label);
        assert_eq!(highlighted(&e.label), i == 1, "{:?}", e.label);
    }
    // The active tab is marked beside its chord; the other keeps its chord.
    assert!(drew(&drawn, "✔ Ctrl+Alt+1"));
    assert!(drew(&drawn, "Ctrl+Alt+2"));
}

const PILL_TEXT: &str = "Witty mode";

#[test]
fn the_tooltip_names_the_chord_when_bound() {
    use super::pill::pill_tooltip;
    assert_eq!(
        pill_tooltip(true, Some("Ctrl+Shift+L")),
        "Witty mode is on: Witty's menu chords and shortcuts work. \
         Click or press Ctrl+Shift+L to give every key to the program."
    );
    assert_eq!(
        pill_tooltip(true, None),
        "Witty mode is on: Witty's menu chords and shortcuts work. Click to give every key to the program."
    );
    assert_eq!(
        pill_tooltip(false, Some("Ctrl+Shift+L")),
        "Witty mode is off: every key goes to the program. Click or press Ctrl+Shift+L to turn Witty's keys back on."
    );
    assert_eq!(
        pill_tooltip(false, None),
        "Witty mode is off: every key goes to the program. Click to turn Witty's keys back on."
    );
}

#[test]
fn the_pill_sits_left_of_the_overview_button() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    // Open, so the button's own rectangle is filled and can be found.
    let open = OverviewButton {
        count: 0,
        open: true,
        shown: true,
    };
    let _ = bar_frame(&mut h, &f, open, vec![]);
    let _ = bar_frame(&mut h, &f, open, vec![]);
    let colors = crisp_dark();
    let pill = filled_rect_at(colors.pill_on, text_rect(PILL_TEXT).center()).expect("pill fill");
    let button = filled_rect_at(colors.active, text_rect("Overview").center()).expect("button");
    assert!(
        (pill.right() + 22.0 - button.left()).abs() <= 1.0,
        "pill {pill:?}, button {button:?}"
    );
    assert!((pill.height() - button.height()).abs() <= 0.5);
}

#[test]
fn clicking_the_pill_toggles_witty_mode() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let shown = OverviewButton {
        count: 0,
        open: false,
        shown: true,
    };
    let _ = bar_frame(&mut h, &f, shown, vec![]);
    let at = text_rect(PILL_TEXT).center();
    let _ = bar_frame(&mut h, &f, shown, vec![egui::Event::PointerMoved(at)]);
    assert_eq!(
        bar_frame(&mut h, &f, shown, click_at(at)),
        Some(Command::ToggleWittyMode)
    );
}

#[test]
fn the_off_pill_has_no_fill_and_dim_text() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let facts = WindowFacts {
        witty_mode: false,
        ..full(&f)
    };
    let _ = bar_frame_facts(&mut h, &facts, NO_OVERVIEW, vec![], 1440.0);
    let _ = bar_frame_facts(&mut h, &facts, NO_OVERVIEW, vec![], 1440.0);
    let colors = crisp_dark();
    assert_eq!(text_color(PILL_TEXT), colors.dim);
    assert!(filled_rect_at(colors.pill_on, text_rect(PILL_TEXT).center()).is_none());
}

#[test]
fn the_pill_shows_in_a_window_with_no_workspace() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![]);
    let colors = crisp_dark();
    let rect = text_rect(PILL_TEXT);
    assert_eq!(text_color(PILL_TEXT), colors.text);
    assert!(
        rect.right() > 1400.0,
        "the pill is at the right edge: {rect:?}"
    );
    // With no Overview button beside it, a click on it still toggles.
    let at = rect.center();
    let _ = bar_frame(&mut h, &f, NO_OVERVIEW, vec![egui::Event::PointerMoved(at)]);
    assert_eq!(
        bar_frame(&mut h, &f, NO_OVERVIEW, click_at(at)),
        Some(Command::ToggleWittyMode)
    );
}

#[test]
fn a_narrow_window_keeps_its_menus_and_drops_the_pill() {
    let f = fixture();
    let mut h = HeadlessUi::new(egui::vec2(300.0, 900.0));
    let shown = OverviewButton {
        count: 0,
        open: false,
        shown: true,
    };
    for _ in 0..2 {
        let _ = bar_frame_at(&mut h, &f, shown, vec![], 300.0);
    }
    let drawn = LAST.with(|c| c.borrow().has_text(PILL_TEXT));
    assert!(!drawn, "the pill does not fit beside the menus");
    assert!(text_rect("Pane").width() > 0.0);
}

/// Between the width that fits the pill and the width that fits only the
/// Overview button, the bar drops the pill and keeps the button; the pill
/// never shows without it.
#[test]
fn a_window_that_fits_the_overview_button_but_not_the_pill_keeps_the_button() {
    let f = fixture();
    let shown = OverviewButton {
        count: 0,
        open: false,
        shown: true,
    };
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let mut button_only = Vec::new();
    for width in (300_u16..=1440).step_by(4) {
        for _ in 0..2 {
            let _ = bar_frame_at(&mut h, &f, shown, vec![], f32::from(width));
        }
        let (button, pill) = LAST.with(|c| {
            let drawn = c.borrow();
            (drawn.has_text("Overview"), drawn.has_text(PILL_TEXT))
        });
        assert!(
            button || !pill,
            "the pill shows without the button at {width}"
        );
        if button && !pill {
            button_only.push(width);
        }
    }
    assert!(
        button_only.len() >= 10,
        "the widths that fit only the button: {button_only:?}"
    );
}

mod highlight;
