use super::view::{PAGE, shortcut_color};
use super::*;
use crate::test_frame::HeadlessUi;
use egui::{Key, Modifiers};
use jetty_config::Chord;
use jetty_config::{Action, default_bindings};

fn actions() -> Palette {
    actions_in(jetty_config::WindowMode::Window)
}

/// The built-in rows for a window in `mode` showing a workspace.
fn actions_in(mode: jetty_config::WindowMode) -> Palette {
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
    use jetty_protocol::{TabView, TerminalId, WorkspaceId};
    let b = default_bindings();
    let tabs = [TabView::default(), TabView::default()];
    // Even with stale targets: nothing here may act on a workspace.
    let facts = WindowFacts {
        bindings: &b,
        window_mode: jetty_config::WindowMode::Window,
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
            "Toggle Jetty Mode",
            "Tab Style: Wrap",
            "Tab Style: Scroll",
            "Tab Position: Top",
            "Tab Position: Bottom",
            "New Workspace…",
            "Open Overview",
            "Keyboard Shortcuts",
            "User Guides",
            "Tab markers",
            "About Jetty",
        ]
    );
}

fn first(p: &mut Palette, q: &str) -> PaletteTarget {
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
    use jetty_config::WindowMode;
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
fn exact_scores_follow_the_rules() {
    // "s" at index 0: a word start and the first char, 16 + 8 = 24.
    // "r" at index 6, after a space: a word start, 16. Skipped between
    // them: "plit " (indices 1 to 5), 5 chars at 1 point each, -5.
    // 24 - 5 + 16 = 35.
    assert_eq!(score("sr", "split right"), Some(35));
    assert_eq!(
        WORD_START + FIRST_CHAR - 5 * SCATTERED + WORD_START,
        35,
        "the arithmetic above, from the constants"
    );
}

#[test]
fn highlighted_row_shortcut_uses_strong_text() {
    let v = egui::Visuals::dark();
    assert_eq!(shortcut_color(&v, true), v.strong_text_color());
    assert_eq!(shortcut_color(&v, false), v.weak_text_color());
    assert_ne!(v.strong_text_color(), v.weak_text_color());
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

struct Profiles;
impl PaletteSource for Profiles {
    fn entries(&self, _: &WindowFacts<'_>, out: &mut Vec<PaletteEntry>) {
        out.push(PaletteEntry {
            label: "Profile: fish".to_owned(),
            keywords: "shell".to_owned(),
            shortcut: None,
            target: PaletteTarget::Command(Command::NewTab),
        });
    }
}

/// The default Command Palette chord, Ctrl+Shift+P.
fn palette_chord() -> Chord {
    default_bindings()
        .into_iter()
        .find(|(_, a)| *a == Action::CommandPalette)
        .map(|(c, _)| c)
        .unwrap()
}

fn key_p(pressed: bool) -> egui::Event {
    crate::test_events::key_event(Key::P, pressed, false, Modifiers::CTRL | Modifiers::SHIFT)
}

/// Runs one egui frame with `events`, showing the palette in it.
fn frame(h: &mut HeadlessUi, p: &mut Palette, events: Vec<egui::Event>) -> PaletteOutcome {
    frame_in(h, p, &WindowFacts::empty(), events)
}

/// [`frame`] for a window with these facts.
fn frame_in(
    h: &mut HeadlessUi,
    p: &mut Palette,
    facts: &WindowFacts<'_>,
    events: Vec<egui::Event>,
) -> PaletteOutcome {
    let chord = palette_chord();
    let mut outcomes = Vec::new();
    let _ = h.frame(events, |ui| {
        outcomes.push(show(ui.ctx(), p, facts, Some(&chord), &crisp_dark()));
    });
    outcomes.remove(0)
}

#[test]
fn the_chord_that_opened_the_palette_does_not_close_it() {
    // The app opens the palette from this frame's key events, then shows
    // it in the same frame: that press must not toggle it shut again.
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let mut p = actions();
    assert_eq!(
        frame(&mut h, &mut p, vec![key_p(true)]),
        PaletteOutcome::Open
    );
}

#[test]
fn holding_the_chord_keeps_the_palette_open_and_a_new_press_closes_it() {
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    let mut p = actions();
    assert_eq!(
        frame(&mut h, &mut p, vec![key_p(true)]),
        PaletteOutcome::Open
    );
    // Still held: egui marks the next press a key-repeat.
    assert_eq!(
        frame(&mut h, &mut p, vec![key_p(true)]),
        PaletteOutcome::Open
    );
    assert_eq!(
        frame(&mut h, &mut p, vec![key_p(false)]),
        PaletteOutcome::Open
    );
    assert_eq!(
        frame(&mut h, &mut p, vec![key_p(true)]),
        PaletteOutcome::Close
    );
}

#[test]
fn registered_sources_follow_the_actions() {
    let b = default_bindings();
    let cx = WindowFacts {
        bindings: &b,
        window_mode: jetty_config::WindowMode::Window,
        has_workspace: true,
        ..WindowFacts::empty()
    };
    let sources: Vec<Box<dyn PaletteSource>> = vec![Box::new(BuiltinSource), Box::new(Profiles)];
    let mut out = Vec::new();
    for src in &sources {
        src.entries(&cx, &mut out);
    }
    let mut p = Palette::new(out);
    assert_eq!(p.entries.len(), CommandId::ALL.len() + 1);
    assert_eq!(
        p.entries.last().map(|e| e.label.as_str()),
        Some("Profile: fish")
    );
    assert_eq!(
        first(&mut p, "fish"),
        PaletteTarget::Command(Command::NewTab)
    );
}

/// A window with a workspace and two tabs, the first active, and no
/// selection, as `has_selection` says.
fn two_tabs<'a>(
    bindings: &'a [(Chord, Action)],
    tabs: &'a [jetty_protocol::TabView],
    has_selection: bool,
) -> WindowFacts<'a> {
    WindowFacts {
        bindings,
        window_mode: jetty_config::WindowMode::Window,
        has_workspace: true,
        active_tab: tabs.first().map(|t| t.id),
        tabs,
        has_selection,
        ..WindowFacts::empty()
    }
}

/// The palette's built-in rows for `facts`.
fn rows_for(facts: &WindowFacts<'_>) -> Palette {
    let mut out = Vec::new();
    BuiltinSource.entries(facts, &mut out);
    Palette::new(out)
}

fn can_run<'a>(facts: &'a WindowFacts<'a>) -> impl Fn(&PaletteEntry) -> bool + 'a {
    |e| e.target.resolve(facts).is_some()
}

fn label(p: &Palette) -> Option<&str> {
    p.chosen().map(|e| e.label.as_str())
}

/// A headless window that has laid out the palette once (the first frames
/// run with the fonts installed).
fn settled(p: &mut Palette, facts: &WindowFacts<'_>) -> HeadlessUi {
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    frame_in(&mut h, p, facts, Vec::new());
    frame_in(&mut h, p, facts, Vec::new());
    h
}

#[test]
fn selection_and_arrows_skip_disabled_rows() {
    let b = default_bindings();
    let tabs = [
        jetty_protocol::TabView::default(),
        jetty_protocol::TabView::default(),
    ];
    let facts = two_tabs(&b, &tabs, false);
    let mut p = rows_for(&facts);
    // Disabled rows still match and keep their place: five tab rows, two
    // of them able to run.
    p.set_query("gototab", can_run(&facts));
    let rows: Vec<_> = p
        .matches
        .iter()
        .map(|&i| p.entries[i].label.as_str())
        .collect();
    assert_eq!(
        &rows[..5],
        [
            "Go to Tab 1",
            "Go to Tab 2",
            "Go to Tab 3",
            "Go to Tab 4",
            "Go to Tab 5"
        ]
    );
    assert_eq!(label(&p), Some("Go to Tab 1"));
    p.move_selection(1, can_run(&facts));
    assert_eq!(label(&p), Some("Go to Tab 2"));
    // Down skips the tabs that do not exist; Up comes back over them.
    p.move_selection(1, can_run(&facts));
    assert_eq!(label(&p), Some("Go to Last Tab"));
    p.move_selection(-1, can_run(&facts));
    assert_eq!(label(&p), Some("Go to Tab 2"));
    // A page key lands on an enabled row further on, never a disabled one.
    p.move_selection(PAGE, can_run(&facts));
    assert!(p.chosen().is_some_and(|e| can_run(&facts)(e)));
    assert_ne!(label(&p), Some("Go to Tab 2"), "the page key moved");
    p.move_selection(-PAGE, can_run(&facts));
    assert_eq!(label(&p), Some("Go to Tab 1"));
    // A query matching only disabled rows selects nothing.
    p.set_query("gototab5", can_run(&facts));
    assert_eq!(p.matches.len(), 1);
    assert_eq!(p.chosen().map(|e| &e.target), None);
}

#[test]
fn enter_runs_nothing_without_an_enabled_row() {
    let b = default_bindings();
    let tabs = [
        jetty_protocol::TabView::default(),
        jetty_protocol::TabView::default(),
    ];
    let facts = two_tabs(&b, &tabs, false);
    let mut p = rows_for(&facts);
    let mut h = settled(&mut p, &facts);
    p.set_query("gototab5", can_run(&facts));
    assert_eq!(
        frame_in(
            &mut h,
            &mut p,
            &facts,
            vec![crate::test_events::press(Key::Enter)]
        ),
        PaletteOutcome::Open
    );
    // Enter on the enabled row runs it.
    p.set_query("gototab2", can_run(&facts));
    assert_eq!(
        frame_in(
            &mut h,
            &mut p,
            &facts,
            vec![crate::test_events::press(Key::Enter)]
        ),
        PaletteOutcome::Run(PaletteTarget::Builtin(CommandId::GoToTab2))
    );
}

/// The chrome's colours [`HeadlessUi::new`] styles a context with.
fn crisp_dark() -> crate::chrome::ChromeColors {
    crate::chrome::chrome_colors(&jetty_config::scheme("crisp-dark").expect("a built-in scheme"))
}

/// What one frame draws of the palette.
fn draw(h: &mut HeadlessUi, p: &mut Palette, facts: &WindowFacts<'_>) -> crate::test_frame::Drawn {
    h.frame(Vec::new(), |ui| {
        let _ = show(ui.ctx(), p, facts, None, &crisp_dark());
    })
}

#[test]
fn disabled_rows_are_drawn_faded_like_the_menus_and_enabled_rows_are_not() {
    let b = default_bindings();
    let tabs = [
        jetty_protocol::TabView::default(),
        jetty_protocol::TabView::default(),
    ];
    let facts = two_tabs(&b, &tabs, false);
    let mut p = rows_for(&facts);
    let mut h = settled(&mut p, &facts);
    let visuals = h.ctx.global_style().visuals.clone();
    // As the menus draw a disabled entry: an enabled row's look, faded by
    // the disabled alpha, label and shortcut both. egui fades by changing
    // the colours; the modal fades as it opens, so compare two rows of the
    // same frame, neither of them selected (Go to Tab 1 is).
    p.set_query("gototab", can_run(&facts));
    let drawn = draw(&mut h, &mut p, &facts);
    let shortcut = |label: &str| {
        let e = p.entries.iter().find(|e| e.label == label).unwrap();
        e.shortcut.clone().expect("a Go to Tab row has a shortcut")
    };
    let fade = |c: egui::Color32| c.gamma_multiply(visuals.disabled_alpha());
    let paint = |t: &str| drawn.text_painted_color(t);
    assert_eq!(paint("Go to Tab 5"), fade(paint("Go to Tab 2")));
    assert_eq!(
        paint(&shortcut("Go to Tab 5")),
        fade(paint(&shortcut("Go to Tab 2")))
    );
    assert!(visuals.disabled_alpha() < 1.0);
}

#[test]
fn a_click_on_a_disabled_row_does_nothing() {
    let b = default_bindings();
    let tabs = [
        jetty_protocol::TabView::default(),
        jetty_protocol::TabView::default(),
    ];
    let facts = two_tabs(&b, &tabs, false);
    let mut p = rows_for(&facts);
    let mut h = settled(&mut p, &facts);
    p.set_query("gototab", can_run(&facts));
    // The modal re-centres as its list shrinks: measure once it has.
    let _ = draw(&mut h, &mut p, &facts);
    let _ = draw(&mut h, &mut p, &facts);
    let drawn = draw(&mut h, &mut p, &facts);
    let at = |t: &str| drawn.text_rect(t).center();
    assert_eq!(
        frame_in(
            &mut h,
            &mut p,
            &facts,
            crate::test_events::click_at(at("Go to Tab 5"))
        ),
        PaletteOutcome::Open
    );
    assert_eq!(label(&p), Some("Go to Tab 1"), "the selection did not move");
    // egui hit-tests against the previous frame: hover, then click.
    let second_row = at("Go to Tab 2");
    frame_in(
        &mut h,
        &mut p,
        &facts,
        vec![egui::Event::PointerMoved(second_row)],
    );
    assert_eq!(
        frame_in(
            &mut h,
            &mut p,
            &facts,
            crate::test_events::click_at(second_row)
        ),
        PaletteOutcome::Run(PaletteTarget::Builtin(CommandId::GoToTab2))
    );
}

#[test]
fn a_row_that_becomes_runnable_while_the_palette_is_open_becomes_enabled() {
    let b = default_bindings();
    let tabs = [
        jetty_protocol::TabView::default(),
        jetty_protocol::TabView::default(),
    ];
    let mut p = rows_for(&two_tabs(&b, &tabs, false));
    let none = two_tabs(&b, &tabs, false);
    let mut h = settled(&mut p, &none);
    p.set_query("copy", can_run(&none));
    assert_eq!(
        frame_in(
            &mut h,
            &mut p,
            &none,
            vec![crate::test_events::press(Key::Enter)]
        ),
        PaletteOutcome::Open
    );
    assert!(p.chosen().is_none());
    // The user selects text; the same open palette now offers Copy.
    let some = two_tabs(&b, &tabs, true);
    let drawn = draw(&mut h, &mut p, &some);
    let strong = h.ctx.global_style().visuals.strong_text_color();
    assert_eq!(drawn.text_color("Copy"), strong);
    assert_eq!(label(&p), Some("Copy"), "the selection moved onto it");
    assert_eq!(
        frame_in(
            &mut h,
            &mut p,
            &some,
            vec![crate::test_events::press(Key::Enter)]
        ),
        PaletteOutcome::Run(PaletteTarget::Builtin(CommandId::Copy))
    );
}

#[test]
fn a_selected_row_that_stops_being_runnable_hands_the_selection_on() {
    let b = default_bindings();
    let tabs = [
        jetty_protocol::TabView::default(),
        jetty_protocol::TabView::default(),
    ];
    let some = two_tabs(&b, &tabs, true);
    let none = two_tabs(&b, &tabs, false);
    let mut p = rows_for(&some);
    let mut h = settled(&mut p, &some);
    p.set_query("copy", can_run(&some));
    assert_eq!(label(&p), Some("Copy"));
    let _ = draw(&mut h, &mut p, &none);
    assert!(p.chosen().is_none(), "no enabled row matches");
}

/// Four rows, `e0 e1 d2 d3`: the `d` rows cannot run.
fn two_and_two() -> Palette {
    let row = |label: &str| PaletteEntry {
        label: label.to_owned(),
        keywords: String::new(),
        shortcut: None,
        target: PaletteTarget::Command(Command::NewTab),
    };
    Palette::new(["e0", "e1", "d2", "d3"].map(row).into())
}

fn not_d(e: &PaletteEntry) -> bool {
    !e.label.starts_with('d')
}

#[test]
fn page_down_over_disabled_rows_reaches_the_last_enabled_row() {
    let mut p = two_and_two();
    p.set_query("", not_d);
    assert_eq!(label(&p), Some("e0"));
    p.move_selection(PAGE, not_d);
    assert_eq!(label(&p), Some("e1"));
}

#[test]
fn page_up_over_disabled_rows_reaches_the_first_enabled_row() {
    // `d0 d1 e2 e3`, the selection on the last row.
    let mut p = two_and_two();
    p.entries.reverse();
    for (e, l) in p.entries.iter_mut().zip(["d0", "d1", "e2", "e3"]) {
        l.clone_into(&mut e.label);
    }
    p.set_query("", not_d);
    p.move_selection(2, not_d);
    assert_eq!(label(&p), Some("e3"));
    p.move_selection(-PAGE, not_d);
    assert_eq!(label(&p), Some("e2"));
}
