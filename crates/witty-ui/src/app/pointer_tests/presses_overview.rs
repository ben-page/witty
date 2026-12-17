//! Pointer tests: what a press reaches while the Overview or a dialog owns input.

use witty_protocol::{ClientMsg, MouseMode, OverviewRequest};

use super::{all_report, reports, stacked_with_panel};
use crate::app::test_support::{term, term_view};

#[test]
fn a_press_over_a_pane_reaches_no_terminal_while_the_overview_owns_input() {
    let mut app = stacked_with_panel();
    all_report(&mut app);
    app.mirror.focus(term(1));
    app.open_overview(OverviewRequest::Show);
    assert_eq!(app.input_owner(), crate::key_mode::InputOwner::Overview);
    let _ = app.take_sent();
    let over_2 = app.pane_rects(term(2)).0.center();
    // The press is over terminal 2 in the frame's layout: no tab bar or panel takes it.
    assert_eq!(app.pane_at(over_2).map(|(t, _)| t), Some(term(2)));
    app.press_at(over_2);
    app.move_to(over_2 + egui::vec2(30.0, 20.0));
    app.release_at(over_2);
    assert_eq!(reports(&app.take_sent()), [], "no report");
    assert_eq!(app.mirror.focused(), Some(term(1)), "no focus change");
    // Nor a selection, in a terminal that does not report.
    let mut v = term_view(80, 24, 0, 0);
    v.modes.mouse = MouseMode::Off;
    app.add_term(term(2), v);
    app.press_at(over_2);
    app.move_to(over_2 + egui::vec2(30.0, 20.0));
    assert!(app.selection.current().is_none(), "no selection");
    assert!(app.pointer.selection_drag().is_none());
}

#[test]
fn the_panes_are_covered_by_a_dialog_or_the_overview() {
    use crate::app::pointer::covers_panes;
    use crate::key_mode::{InputOwner, Over};
    // Every owner: what the window draws over the panes covers them.
    let table = [
        (InputOwner::Dialog, true),
        (InputOwner::Menu(Over::Overview), true),
        (InputOwner::Overview, true),
        (InputOwner::Menu(Over::Panes), false),
        (InputOwner::Mode, false),
        (InputOwner::Ime(term(1)), false),
        (InputOwner::Terminal(term(1)), false),
        (InputOwner::Nobody, false),
    ];
    for (owner, covered) in table {
        assert_eq!(covers_panes(owner), covered, "{owner:?}");
    }
}

#[test]
fn pointer_input_under_menu_mode_over_the_overview_reaches_no_terminal() {
    use crate::key_mode::{InputOwner, Over};
    let mut app = stacked_with_panel();
    all_report(&mut app);
    app.mirror.focus(term(1));
    app.open_overview(OverviewRequest::Show);
    app.toggle_menu_mode();
    assert_eq!(app.input_owner(), InputOwner::Menu(Over::Overview));
    let _ = app.take_sent();
    let over_2 = app.pane_rects(term(2)).0.center();
    // Motion and the wheel leave menu mode on (only a press leaves it, in the key pass), so they
    // reach the pointer pass with menu mode over the Overview: the panes under the overlay are
    // covered there too (`covers_panes`), though egui finds their layer at `over_2`.
    app.frame(vec![
        egui::Event::PointerMoved(over_2),
        egui::Event::PointerMoved(over_2 + egui::vec2(30.0, 20.0)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 3.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        },
    ]);
    assert!(app.mode.menu().is_some(), "menu mode is still on");
    let sent = app.take_sent();
    assert_eq!(reports(&sent), [], "no motion or wheel report");
    let links: Vec<_> = sent
        .iter()
        .filter(|m| matches!(m, ClientMsg::LinkAt { .. }))
        .collect();
    assert_eq!(links, [] as [&ClientMsg; 0], "no link asked about");
    assert_eq!(app.mirror.focused(), Some(term(1)), "no focus change");
}

#[test]
fn a_press_over_a_pane_reaches_no_terminal_under_menu_mode_over_the_overview() {
    use crate::key_mode::{InputOwner, Over};
    let mut app = stacked_with_panel();
    all_report(&mut app);
    app.mirror.focus(term(1));
    app.open_overview(OverviewRequest::Show);
    app.toggle_menu_mode();
    assert_eq!(app.input_owner(), InputOwner::Menu(Over::Overview));
    let _ = app.take_sent();
    let over_2 = app.pane_rects(term(2)).0.center();
    app.press_at(over_2);
    // A press in a frame leaves menu mode (`menu_event`, in the key pass); the Overview still
    // covers the panes. Input that keeps menu mode on:
    // `pointer_input_under_menu_mode_over_the_overview_reaches_no_terminal`.
    assert_eq!(app.input_owner(), InputOwner::Overview);
    app.move_to(over_2 + egui::vec2(30.0, 20.0));
    app.release_at(over_2);
    assert_eq!(reports(&app.take_sent()), [], "no report");
    assert_eq!(app.mirror.focused(), Some(term(1)), "no focus change");
    // Nor a selection, in a terminal that does not report.
    let mut v = term_view(80, 24, 0, 0);
    v.modes.mouse = MouseMode::Off;
    app.add_term(term(2), v);
    app.press_at(over_2);
    app.move_to(over_2 + egui::vec2(30.0, 20.0));
    assert!(app.selection.current().is_none(), "no selection");
    assert!(app.pointer.selection_drag().is_none());
    app.release_at(over_2);

    // A press in a whole frame also leaves menu mode (`menu_event`, in the
    // key pass): the pointer pass after it still finds the panes covered.
    all_report(&mut app);
    // Menu mode again: the first press above left it.
    app.toggle_menu_mode();
    assert!(app.mode.menu().is_some(), "menu mode is on");
    let _ = app.take_sent();
    app.frame(vec![
        egui::Event::PointerMoved(over_2),
        crate::test_events::primary(over_2, true),
    ]);
    assert!(app.mode.menu().is_none(), "the press left menu mode");
    assert_eq!(app.input_owner(), InputOwner::Overview);
    assert_eq!(
        reports(&app.take_sent()),
        [],
        "the press reached no terminal"
    );
    assert_eq!(app.mirror.focused(), Some(term(1)), "no focus change");
}
