use super::tests::{actions, first};
use super::view::PAGE;
use super::*;
use crate::test_frame::HeadlessUi;
use egui::{Key, Modifiers};
use witty_config::Chord;
use witty_config::{Action, default_bindings};

pub(super) struct Profiles;
impl PaletteSource for Profiles {
    fn entries(&self, _: &WindowFacts<'_>, out: &mut Vec<PaletteEntry>) {
        out.push(PaletteEntry {
            label: "Profile: fish".to_owned(),
            keywords: "shell".to_owned(),
            shortcut: None,
            target: PaletteTarget::Command(Command::NewTab),
            uncut: None,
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
pub(super) fn frame_in(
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
        window_mode: witty_config::WindowMode::Window,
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
pub(super) fn two_tabs<'a>(
    bindings: &'a [(Chord, Action)],
    tabs: &'a [witty_protocol::TabView],
    has_selection: bool,
) -> WindowFacts<'a> {
    WindowFacts {
        bindings,
        window_mode: witty_config::WindowMode::Window,
        has_workspace: true,
        active_tab: tabs.first().map(|t| t.id),
        tabs,
        has_selection,
        ..WindowFacts::empty()
    }
}

/// The palette's built-in rows for `facts`.
pub(super) fn rows_for(facts: &WindowFacts<'_>) -> Palette {
    let mut out = Vec::new();
    BuiltinSource.entries(facts, &mut out);
    Palette::new(out)
}

pub(super) fn can_run<'a>(facts: &'a WindowFacts<'a>) -> impl Fn(&PaletteEntry) -> bool + 'a {
    |e| e.target.resolve(facts).is_some()
}

pub(super) fn label(p: &Palette) -> Option<&str> {
    p.chosen().map(|e| e.label.as_str())
}

/// A headless window that has laid out the palette once (the first frames
/// run with the fonts installed).
pub(super) fn settled(p: &mut Palette, facts: &WindowFacts<'_>) -> HeadlessUi {
    let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
    frame_in(&mut h, p, facts, Vec::new());
    frame_in(&mut h, p, facts, Vec::new());
    h
}

#[test]
fn selection_and_arrows_skip_disabled_rows() {
    let b = default_bindings();
    let tabs = [
        witty_protocol::TabView::default(),
        witty_protocol::TabView::default(),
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
        witty_protocol::TabView::default(),
        witty_protocol::TabView::default(),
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

pub(super) fn crisp_dark() -> crate::chrome::ChromeColors {
    crate::chrome::chrome_colors(&witty_config::scheme("crisp-dark").expect("a built-in scheme"))
}
