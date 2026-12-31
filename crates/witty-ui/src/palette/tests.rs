use super::view::shortcut_color;
use super::*;
use witty_config::default_bindings;

pub(super) fn actions() -> Palette {
    actions_in(witty_config::WindowMode::Window)
}

/// The built-in rows for a window in `mode` showing a workspace.
fn actions_in(mode: witty_config::WindowMode) -> Palette {
    let b = default_bindings();
    let mut out = Vec::new();
    BuiltinSource.entries(
        &WindowFacts {
            bindings: &b,
            window_mode: mode,
            has_workspace: true,
            ..WindowFacts::empty()
        },
        &mut out,
    );
    Palette::new(out)
}

#[test]
fn a_window_with_no_workspace_lists_only_what_can_run() {
    use witty_protocol::{TabView, TerminalId, WorkspaceId};
    let b = default_bindings();
    let tabs = [TabView::default(), TabView::default()];
    // Even with stale targets: nothing here may act on a workspace.
    let facts = WindowFacts {
        bindings: &b,
        window_mode: witty_config::WindowMode::Window,
        has_workspace: false,
        focused: Some(TerminalId::from(1)),
        key_target: Some(TerminalId::from(1)),
        active_tab: tabs.first().map(|t| t.id),
        tabs: &tabs,
        has_selection: true,
        has_scratch: true,
        workspace: Some(WorkspaceId::from(1)),
        ..WindowFacts::empty()
    };
    let mut out = Vec::new();
    BuiltinSource.entries(&facts, &mut out);
    let labels: Vec<&str> = out.iter().map(|e| e.label.as_str()).collect();
    for gone in [
        "Split Right",
        "Close Pane",
        "Go to Tab 1",
        "Toggle Scratch Terminal",
    ] {
        assert!(!labels.contains(&gone), "{gone} is listed: {labels:?}");
    }
    assert_eq!(
        labels,
        [
            "New Tab",
            "New Window",
            "Font Bigger",
            "Font Smaller",
            "Font Reset",
            "Save Font Size as Default",
            "Command Palette",
            "Open Settings",
            "Close Window",
            "Quit and End Everything",
            "Menu Mode",
            "Toggle Witty Mode",
            "Tab Style: Wrap",
            "Tab Style: Scroll",
            "Tab Position: Top",
            "Tab Position: Bottom",
            "New Workspace…",
            "Workspace Manager",
            "Agent Messages",
            "Open Overview",
            "Keyboard Shortcuts",
            "User Guides",
            "Tab markers",
            "About Witty",
        ]
    );
}

pub(super) fn first(p: &mut Palette, q: &str) -> PaletteTarget {
    p.set_query(q, |_| true);
    p.chosen()
        .unwrap_or_else(|| panic!("{q:?} matched nothing"))
        .target
        .clone()
}

#[test]
fn builtin_rows_list_every_command_with_its_shortcut() {
    // With a workspace: every command, in table order, named as the
    // table names it, whether or not it can act now.
    let p = actions();
    let rows: Vec<(&str, &PaletteTarget)> = p
        .entries
        .iter()
        .map(|e| (e.label.as_str(), &e.target))
        .collect();
    let table: Vec<(&str, PaletteTarget)> = CommandId::ALL
        .iter()
        .map(|&id| (id.spec().name, PaletteTarget::Builtin(id)))
        .collect();
    assert_eq!(rows, table.iter().map(|(n, t)| (*n, t)).collect::<Vec<_>>());
    let find = |a| {
        p.entries
            .iter()
            .find(|e| e.target == PaletteTarget::Builtin(a))
            .unwrap()
    };
    assert_eq!(
        find(CommandId::NewTab).shortcut.as_deref(),
        Some("Ctrl+Shift+T")
    );
    assert_eq!(
        find(CommandId::ToggleScratch).shortcut.as_deref(),
        Some("F12")
    );
    assert_eq!(
        find(CommandId::NewWindow).shortcut.as_deref(),
        Some("Ctrl+Shift+N")
    );
    assert_eq!(find(CommandId::MoveTabToNewWindow).shortcut, None);
}

#[test]
fn single_mode_palette_hides_new_window_entries() {
    use witty_config::WindowMode;
    let hidden = [CommandId::NewWindow, CommandId::MoveTabToNewWindow];
    let has = |p: &Palette, a: CommandId| {
        p.entries
            .iter()
            .any(|e| e.target == PaletteTarget::Builtin(a))
    };
    let single = actions_in(WindowMode::Single);
    for a in hidden {
        assert!(!has(&single, a), "{a:?} is listed");
    }
    assert_eq!(single.entries.len(), CommandId::ALL.len() - hidden.len());
    assert!(has(&single, CommandId::NewWorkspace));
    for mode in [WindowMode::Window, WindowMode::Switcher] {
        let p = actions_in(mode);
        for a in hidden {
            assert!(has(&p, a), "{a:?} is missing in {mode:?}");
        }
    }
}

#[test]
fn palette_lists_toggle_activity_panel_with_its_chord() {
    let mut p = actions();
    let e = p
        .entries
        .iter()
        .find(|e| e.target == PaletteTarget::Builtin(CommandId::ToggleActivityPanel))
        .expect("listed");
    assert_eq!(e.label, "Toggle Activity Panel");
    assert_eq!(e.shortcut.as_deref(), Some("Ctrl+Shift+Y"));
    assert_eq!(
        first(&mut p, "activity"),
        PaletteTarget::Builtin(CommandId::ToggleActivityPanel)
    );
}

#[test]
fn empty_query_lists_everything_in_order() {
    let mut p = actions();
    p.set_query("sr", |_| true);
    p.set_query("", |_| true);
    assert_eq!(p.matches, (0..CommandId::ALL.len()).collect::<Vec<_>>());
    assert_eq!(
        p.chosen().map(|e| e.target.clone()),
        Some(PaletteTarget::Builtin(CommandId::ALL[0]))
    );
}

#[test]
fn word_starts_beat_scattered_letters() {
    let mut p = actions();
    p.set_query("sr", |_| true);
    let order: Vec<_> = p.visible().map(|(_, e)| e.target.clone()).collect();
    let at = |a| order.iter().position(|t| *t == PaletteTarget::Builtin(a));
    assert!(at(CommandId::SplitRight).unwrap() < at(CommandId::ScrollPageUp).unwrap());
}

#[test]
fn prefix_beats_inner_match() {
    let mut p = actions();
    p.set_query("pa", |_| true);
    let order: Vec<_> = p
        .matches
        .iter()
        .map(|&i| p.entries[i].target.clone())
        .collect();
    let at = |a| order.iter().position(|t| *t == PaletteTarget::Builtin(a));
    assert!(at(CommandId::Paste).unwrap() < at(CommandId::CommandPalette).unwrap());
}

#[test]
fn the_palette_lists_paste_raw() {
    let mut p = actions();
    p.set_query("paste raw", |_| true);
    let first = p.matches.first().map(|&i| p.entries[i].target.clone());
    assert_eq!(first, Some(PaletteTarget::Builtin(CommandId::PasteRaw)));
}

#[test]
fn keywords_match_config_names() {
    let mut p = actions();
    assert_eq!(
        first(&mut p, "split_right"),
        PaletteTarget::Builtin(CommandId::SplitRight)
    );
    assert_eq!(
        first(&mut p, "toggle_scratch"),
        PaletteTarget::Builtin(CommandId::ToggleScratch)
    );
}

#[test]
fn palette_ties_keep_declaration_order() {
    let mut p = actions();
    let toggle = "Toggle Scratch Terminal scratch";
    let promote = "Promote Scratch to Tab scratch";
    // Both say "scratch" at a word start: the same score.
    assert_eq!(score("scratch", toggle), score("scratch", promote));
    p.set_query("scratch", |_| true);
    let order: Vec<_> = p
        .matches
        .iter()
        .map(|&i| p.entries[i].target.clone())
        .collect();
    let at = |a| order.iter().position(|t| *t == PaletteTarget::Builtin(a));
    assert!(
        at(CommandId::ToggleScratch).unwrap() < at(CommandId::PromoteScratch).unwrap(),
        "declaration order, not the shorter label: {order:?}"
    );
    assert_eq!(
        first(&mut p, "scratch"),
        PaletteTarget::Builtin(CommandId::ToggleScratch)
    );
}

#[test]
fn a_highlighted_rows_shortcut_takes_the_highlights_text() {
    let c = super::frame_tests::crisp_dark();
    assert_eq!(shortcut_color(&c, true), c.highlight_text);
    assert_eq!(shortcut_color(&c, false), c.dim);
    assert_ne!(c.highlight_text, c.dim);
}

#[test]
fn query_is_case_insensitive() {
    let mut p = actions();
    assert_eq!(
        first(&mut p, "NEW TAB"),
        PaletteTarget::Builtin(CommandId::NewTab)
    );
    assert_eq!(
        first(&mut p, "new tab"),
        PaletteTarget::Builtin(CommandId::NewTab)
    );
    assert_eq!(score("SR", "Split Right"), score("sr", "split right"));
}

#[test]
fn no_match_chooses_nothing() {
    let mut p = actions();
    p.set_query("xyzzy", |_| true);
    assert_eq!(p.matches.len(), 0);
    assert!(p.chosen().is_none());
    assert_eq!(p.visible().count(), 0);
}

#[test]
fn selection_moves_clamps_and_resets_on_new_query() {
    let mut p = actions();
    p.move_selection(-1, |_| true);
    assert_eq!(p.selected, Some(0));
    p.move_selection(2, |_| true);
    assert_eq!(p.selected, Some(2));
    p.move_selection(1000, |_| true);
    assert_eq!(p.selected, Some(CommandId::ALL.len() - 1));
    p.set_query("tab", |_| true);
    assert_eq!(p.selected, Some(0));
    p.move_selection(-1000, |_| true);
    assert_eq!(p.selected, Some(0));
}

#[test]
fn visible_shows_at_most_twelve_rows_around_the_selection() {
    let mut p = actions();
    assert_eq!(p.visible().count(), MAX_ROWS);
    p.move_selection(20, |_| true);
    let rows: Vec<_> = p.visible().map(|(i, _)| i).collect();
    assert_eq!(rows.len(), MAX_ROWS);
    assert!(rows.contains(&20));
}

#[test]
fn odd_queries_do_not_panic() {
    let mut p = actions();
    for q in ["é", "日本", "   ", &"a".repeat(10_000), "\u{0}"] {
        p.set_query(q, |_| true);
        let _ = p.chosen();
        let _ = p.visible().count();
    }
    p.set_query("   ", |_| true);
    assert_eq!(p.matches.len(), CommandId::ALL.len());
    assert_eq!(score(&"a".repeat(10_000), "new tab"), None);
}
