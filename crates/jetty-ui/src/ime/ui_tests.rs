use super::*;
use egui::{Key, Modifiers, pos2, vec2};
use jetty_protocol::TermUpdate;

use crate::key_mode::Over;
use crate::test_events::{commit, key_event, preedit, text};

/// A blank view of `cols` × `rows` with the cursor at (`col`, `row`).
fn view(cols: u16, rows: u16, col: u16, row: u16) -> TermView {
    let mut u = TermUpdate::default();
    u.cols = cols;
    u.rows = rows;
    u.full = true;
    u.cursor.col = col;
    u.cursor.row = row;
    let mut v = TermView::default();
    v.apply(&u);
    v
}

fn row_text(v: &TermView, r: u16) -> String {
    let s: String = v
        .grid
        .row(r)
        .iter()
        .map(|c| {
            if c.text.is_empty() {
                " "
            } else {
                c.text.as_str()
            }
        })
        .collect();
    s.trim_end().to_owned()
}

/// An `ImeUi` with `t` shown as a preedit, belonging to terminal `term` and drawn into `v`.
fn composing(t: &str, term: TerminalId, v: &mut TermView) -> ImeUi {
    let mut ime = ImeUi::default();
    assert_eq!(ime.route(&preedit(t)), ImeStep::Start);
    ime.target = on(term);
    ime.draw(v);
    ime
}

/// The keyboard's terminal, which owns the keys.
fn t1() -> TerminalId {
    TerminalId::from(1)
}

/// Terminal `t` as the input method's target.
#[allow(clippy::unnecessary_wraps)]
fn on(t: TerminalId) -> Option<ImeTarget> {
    Some(ImeTarget::Terminal(t))
}

#[test]
fn only_the_first_preedit_of_a_composition_starts_it() {
    let mut ime = ImeUi::default();
    assert_eq!(ime.route(&preedit("n")), ImeStep::Start);
    assert_eq!(ime.route(&preedit("ni")), ImeStep::Redraw);
    assert_eq!(ime.route(&commit("你")), ImeStep::Commit("你".to_owned()));
    // A new composition starts again.
    assert_eq!(ime.route(&preedit("h")), ImeStep::Start);
    // An empty preedit ends it: drawn again, which removes it.
    assert_eq!(ime.route(&preedit("")), ImeStep::Redraw);
    assert!(!ime.showing());
}

#[test]
fn ime_rect_is_the_cursor_cell_in_points() {
    let grid = egui::Rect::from_min_size(pos2(10.0, 40.0), vec2(300.0, 200.0));
    let r = cursor_rect(grid, (9.0, 18.0), 1.5, 4, 2);
    assert_eq!(r.min, pos2(34.0, 64.0));
    assert_eq!(r.size(), vec2(6.0, 12.0));
    // The first cell is the grid's corner.
    assert_eq!(cursor_rect(grid, (9.0, 18.0), 1.5, 0, 0).min, grid.min);
}

#[test]
fn the_input_method_serves_what_takes_text() {
    // Why, the owner, the open bar's terminal, whether the Overview's
    // search box has the keys, and the target.
    type Case = (
        &'static str,
        InputOwner,
        Option<TerminalId>,
        bool,
        Option<ImeTarget>,
    );
    let bar = Some(TerminalId::from(2));
    let cases: [Case; 11] = [
        (
            "a terminal",
            InputOwner::Terminal(t1()),
            None,
            false,
            on(t1()),
        ),
        (
            "while composing",
            InputOwner::Ime(t1()),
            None,
            false,
            on(t1()),
        ),
        (
            "the search bar",
            InputOwner::Mode,
            bar,
            false,
            Some(ImeTarget::SearchBar(TerminalId::from(2))),
        ),
        ("another keyboard mode", InputOwner::Mode, None, false, None),
        (
            "the Overview's search box",
            InputOwner::Overview,
            None,
            true,
            Some(ImeTarget::OverviewSearch),
        ),
        (
            "the rest of the Overview",
            InputOwner::Overview,
            None,
            false,
            None,
        ),
        ("dialog", InputOwner::Dialog, bar, true, None),
        (
            "menu mode",
            InputOwner::Menu(Over::Panes),
            None,
            false,
            None,
        ),
        (
            "menu mode over the Overview",
            InputOwner::Menu(Over::Overview),
            None,
            true,
            None,
        ),
        ("nobody", InputOwner::Nobody, None, false, None),
        (
            "nobody, a box with keys",
            InputOwner::Nobody,
            None,
            true,
            None,
        ),
    ];
    for (why, owner, bar, box_has_keys, want) in cases {
        assert_eq!(target_of(owner, bar, box_has_keys, None), want, "{why}");
    }
}

#[test]
fn the_overview_serves_its_preview_while_the_preview_has_the_keys() {
    // Why, the owner, whether the search box has the keys, the typing
    // target, and the target.
    type Case = (
        &'static str,
        InputOwner,
        bool,
        Option<TerminalId>,
        Option<ImeTarget>,
    );
    let nine = TerminalId::from(9);
    let typing = Some(nine);
    let cases: [Case; 6] = [
        (
            "the preview has the keys",
            InputOwner::Overview,
            false,
            typing,
            Some(ImeTarget::Preview(nine)),
        ),
        (
            "the list has the keys",
            InputOwner::Overview,
            false,
            None,
            None,
        ),
        (
            "the search box has the keys",
            InputOwner::Overview,
            true,
            None,
            Some(ImeTarget::OverviewSearch),
        ),
        (
            "menu mode over the Overview",
            InputOwner::Menu(Over::Overview),
            false,
            typing,
            None,
        ),
        ("dialog", InputOwner::Dialog, false, typing, None),
        (
            "a terminal: the typing target is the Overview's",
            InputOwner::Terminal(t1()),
            false,
            typing,
            on(t1()),
        ),
    ];
    for (why, owner, box_has_keys, typing, want) in cases {
        assert_eq!(target_of(owner, None, box_has_keys, typing), want, "{why}");
    }
}

#[test]
fn ime_is_allowed_only_with_a_target() {
    assert!(allowed(true, true, on(t1())));
    assert!(allowed(true, true, Some(ImeTarget::OverviewSearch)));
    assert!(!allowed(false, true, on(t1())), "setting off");
    assert!(!allowed(true, false, on(t1())), "not focused");
    assert!(!allowed(true, true, None), "nothing takes text");
}

#[test]
fn a_field_is_told_normal_text_and_a_terminal_terminal_text() {
    assert_eq!(
        ImeTarget::Terminal(t1()).purpose(),
        egui::IMEPurpose::Terminal
    );
    assert_eq!(
        ImeTarget::SearchBar(t1()).purpose(),
        egui::IMEPurpose::Normal
    );
    assert_eq!(
        ImeTarget::OverviewSearch.purpose(),
        egui::IMEPurpose::Normal
    );
    assert_eq!(
        ImeTarget::Preview(t1()).purpose(),
        egui::IMEPurpose::Terminal,
        "the preview types into a terminal"
    );
}

#[test]
fn menu_mode_disallows_ime() {
    let owner = InputOwner::Menu(Over::Panes);
    assert!(!allowed(true, true, target_of(owner, None, false, None)));
    // Menu mode starting while composing ends the preedit and asks for an interrupt.
    let term = TerminalId::from(1);
    let mut v = view(20, 4, 3, 1);
    let mut ime = composing("ni", term, &mut v);
    let allowed_now = allowed(true, true, target_of(owner, None, false, None));
    assert_eq!(ime.boundary(on(term), allowed_now), on(term));
    assert!(!ime.showing());
    assert!(ime.take_interrupt());
}

#[test]
fn a_preedit_shows_only_in_its_own_target() {
    let mut ime = ImeUi::default();
    assert_eq!(ime.route(&preedit("ni")), ImeStep::Start);
    ime.target = Some(ImeTarget::SearchBar(t1()));
    let shown = |ime: &ImeUi, t| ime.preedit_in(t).map(|p| p.text.clone());
    assert_eq!(
        shown(&ime, ImeTarget::SearchBar(t1())).as_deref(),
        Some("ni")
    );
    assert_eq!(shown(&ime, ImeTarget::OverviewSearch), None);
    assert_eq!(shown(&ime, ImeTarget::Terminal(t1())), None);
    assert_eq!(ime.end(), Some(ImeTarget::SearchBar(t1())));
    assert_eq!(shown(&ime, ImeTarget::SearchBar(t1())), None);
}

#[test]
fn keys_do_not_leak_during_preedit() {
    let mut ime = ImeUi::default();
    // No composition: keys and text pass.
    assert_eq!(
        ime.route(&key_event(Key::A, true, false, Modifiers::NONE)),
        ImeStep::Pass
    );
    assert_eq!(ime.route(&text("a")), ImeStep::Pass);
    // An Ime event is always taken.
    assert_eq!(ime.route(&preedit("")), ImeStep::Consumed);
    assert_eq!(ime.route(&preedit("ni")), ImeStep::Start);
    let repeat = Event::Key {
        key: Key::A,
        physical_key: Some(Key::A),
        pressed: true,
        repeat: true,
        modifiers: Modifiers::NONE,
    };
    let routed: Vec<ImeStep> = [
        key_event(Key::A, true, false, Modifiers::NONE),
        repeat,
        text("a"),
        key_event(Key::A, false, false, Modifiers::NONE),
        commit("你"),
        key_event(Key::B, true, false, Modifiers::NONE),
        text("b"),
    ]
    .iter()
    .map(|ev| ime.route(ev))
    .collect();
    assert_eq!(
        routed,
        [
            ImeStep::Consumed,
            ImeStep::Consumed,
            ImeStep::Consumed,
            // A release goes on to the key router.
            ImeStep::Pass,
            ImeStep::Commit("你".to_owned()),
            ImeStep::Pass,
            ImeStep::Pass,
        ]
    );
    // Other events never belong to the input method.
    assert_eq!(ime.route(&preedit("ni")), ImeStep::Start);
    assert_eq!(ime.route(&Event::WindowFocused(false)), ImeStep::Pass);
    assert_eq!(ime.route(&Event::Paste("x".into())), ImeStep::Pass);
}

#[test]
fn key_target_change_interrupts_and_clears() {
    let (t1, t2) = (TerminalId::from(1), TerminalId::from(2));
    let mut v = view(20, 4, 3, 1);
    // (old target, new target, preedit showing) → overlay to remove
    for (old, new, showing, ends) in [
        (t1, Some(t2), true, Some(t1)),
        (t1, None, true, Some(t1)),
        (t1, Some(t1), true, None),
        (t1, Some(t2), false, None),
    ] {
        let mut ime = if showing {
            composing("ni", old, &mut v)
        } else {
            ImeUi::default()
        };
        let new = new.map(ImeTarget::Terminal);
        let ends = ends.map(ImeTarget::Terminal);
        assert_eq!(ime.boundary(new, true), ends, "{old:?} {new:?}");
        assert_eq!(ime.showing(), showing && ends.is_none());
        // The interrupt is asked for once, and only when a preedit ended.
        assert_eq!(ime.take_interrupt(), ends.is_some());
        assert!(!ime.take_interrupt());
        v.set_preedit(None);
    }
    // After the change, keys reach the new terminal again.
    let mut ime = composing("ni", t1, &mut v);
    assert_eq!(
        ime.route(&key_event(Key::A, true, false, Modifiers::NONE)),
        ImeStep::Consumed
    );
    ime.boundary(on(t2), true);
    assert_eq!(
        ime.route(&key_event(Key::A, true, false, Modifiers::NONE)),
        ImeStep::Pass
    );
    // Ending twice removes nothing more and asks for no second interrupt.
    assert_eq!(ime.boundary(on(t2), true), None);
    assert!(ime.take_interrupt());
    assert!(!ime.take_interrupt());
}

#[test]
fn focus_loss_clears_preedit() {
    let term = TerminalId::from(1);
    let mut v = view(20, 4, 3, 1);
    let mut ime = composing("ni", term, &mut v);
    assert_eq!(row_text(&v, 1), "   ni");
    // Still allowed: the preedit stays.
    assert_eq!(ime.boundary(on(term), true), None);
    assert!(ime.showing());
    // Focus lost: IME is not allowed, the preedit ends and its overlay leaves `term`.
    let gone = ime.boundary(on(term), allowed(true, false, on(term)));
    assert_eq!(gone, on(term));
    assert!(!ime.showing());
    ime.draw(&mut v);
    assert_eq!(row_text(&v, 1), "");
    assert_eq!(
        v.grid.cursor.col, 3,
        "the cursor is back where the program put it"
    );
}

#[test]
fn end_clears_the_preedit_and_interrupts() {
    let term = TerminalId::from(1);
    let mut v = view(20, 4, 3, 1);
    let mut ime = composing("ni", term, &mut v);
    assert_eq!(ime.end(), on(term));
    ime.draw(&mut v);
    assert_eq!(row_text(&v, 1), "");
    assert!(ime.take_interrupt());
    // No composition: a click changes nothing.
    assert_eq!(ime.end(), None);
    assert!(!ime.take_interrupt());
}
