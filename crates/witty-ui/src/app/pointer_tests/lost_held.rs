//! Pointer tests: lost releases and focus loss for held presses.

use egui::PointerButton;
use witty_protocol::{LayoutNode, MouseKind, OverviewRequest, TabView, WorkspaceView};

use super::{
    all_report, hold_over_2, on_other_tab, reports, stacked_with_panel, terminal_2_reports,
};
use crate::app::test_support::{FrameIn, term};
use crate::app::{ClientApp, Dialog};
use crate::cell::Cell;
use crate::overview::overlay::OverviewState;

#[test]
fn two_held_buttons_each_report_their_release() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let p = app.pane_rects(term(2)).0.center();
    app.press_at(p);
    app.press_button(p, PointerButton::Secondary);
    let pressed = reports(&app.take_sent());
    assert_eq!(pressed.len(), 2, "{pressed:?}");
    let cell = pressed[0].3;
    app.release_at(p);
    app.release_button(p, PointerButton::Secondary);
    assert_eq!(
        reports(&app.take_sent()),
        vec![
            (term(2), MouseKind::Release, 0, cell),
            (term(2), MouseKind::Release, 2, cell),
        ]
    );
}

#[test]
fn a_held_press_is_released_when_its_tab_is_left() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let last = hold_over_2(&mut app);
    let ws = on_other_tab(app.mirror.workspace().cloned().expect("a workspace"));
    app.show(ws);
    let over_3 = app.pane_rects(term(3)).0.center();
    app.move_to(over_3);
    let sent = reports(&app.take_sent());
    assert_eq!(
        sent.first(),
        Some(&(term(2), MouseKind::Release, 0, last)),
        "{sent:?}"
    );
    // The move itself is terminal 3's, with no button held.
    assert!(
        sent[1..]
            .iter()
            .all(|r| r.0 == term(3) && r.1 == MouseKind::Move && r.2 == 3),
        "{sent:?}"
    );
    // The real release comes later: nothing more is reported.
    app.release_at(over_3);
    assert_eq!(reports(&app.take_sent()), []);
}

/// A press held over terminal 2 when `open` (a dialog or the Overview)
/// shows: the next frame releases it at its last cell; the real release
/// after `close` reports nothing more.
fn held_press_released_when(open: fn(&mut ClientApp), close: fn(&mut ClientApp)) {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let last = hold_over_2(&mut app);
    open(&mut app);
    app.frame(FrameIn::idle());
    assert_eq!(
        reports(&app.take_sent()),
        vec![(term(2), MouseKind::Release, 0, last)]
    );
    close(&mut app);
    app.release_at(app.pane_rects(term(2)).0.center());
    assert_eq!(reports(&app.take_sent()), []);
}

#[test]
fn a_held_press_is_released_when_a_dialog_opens() {
    held_press_released_when(
        |app| {
            assert!(app.open_dialog(Dialog::About));
        },
        ClientApp::close_dialog,
    );
}

#[test]
fn a_held_press_is_released_when_the_overview_opens() {
    held_press_released_when(
        |app| {
            let ov = OverviewState::new(
                OverviewRequest::Show,
                None,
                &app.bindings,
                true,
                app.overview_list.clone(),
            );
            app.overview = Some(ov);
        },
        |app| app.overview = None,
    );
}

#[test]
fn a_held_press_whose_release_is_lost_is_released_at_its_last_cell() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let last = hold_over_2(&mut app);
    // egui saw the release somewhere else; this frame finds the button up.
    app.lose_release(app.pane_rects(term(1)).0.center());
    app.frame(FrameIn::idle());
    assert_eq!(
        reports(&app.take_sent()),
        vec![(term(2), MouseKind::Release, 0, last)]
    );
}

#[test]
fn a_held_press_is_released_when_focus_is_lost() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let last = hold_over_2(&mut app);
    app.frame(FrameIn::new(vec![egui::Event::WindowFocused(false)]));
    assert_eq!(
        reports(&app.take_sent()),
        vec![(term(2), MouseKind::Release, 0, last)]
    );
    // The release the window gets later reports nothing more.
    app.release_at(app.pane_rects(term(2)).0.center());
    assert_eq!(reports(&app.take_sent()), []);
}

#[test]
fn held_presses_in_two_terminals_are_released_each_at_its_last_cell() {
    let mut app = stacked_with_panel();
    all_report(&mut app);
    let over_1 = app.pane_rects(term(1)).0.center();
    app.press_button(over_1, PointerButton::Secondary);
    let pressed = reports(&app.take_sent());
    let &[(_, MouseKind::Press, 2, at_1)] = pressed.as_slice() else {
        panic!("{pressed:?}");
    };
    // The drag over terminal 2 moves only the left press's cell.
    let last_2 = hold_over_2(&mut app);
    let ws = on_other_tab(app.mirror.workspace().cloned().expect("a workspace"));
    app.show(ws);
    app.frame(FrameIn::idle());
    assert_eq!(
        reports(&app.take_sent()),
        vec![
            (term(2), MouseKind::Release, 0, last_2),
            (term(1), MouseKind::Release, 2, at_1),
        ]
    );
}

#[test]
fn a_held_button_pressed_again_after_a_lost_release_is_held_once() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let (inner, _) = app.pane_rects(term(2));
    let (p1, p2) = (inner.center(), inner.center() + egui::vec2(40.0, 30.0));
    app.press_at(p1);
    app.lose_release(p1);
    app.press_at(p2);
    let sent = reports(&app.take_sent());
    let &[
        (_, MouseKind::Press, 0, c1),
        (_, MouseKind::Release, 0, r1),
        (_, MouseKind::Press, 0, c2),
    ] = sent.as_slice()
    else {
        panic!("each press gets its release: {sent:?}");
    };
    assert_eq!(r1, c1);
    assert!(sent.iter().all(|r| r.0 == term(2)), "{sent:?}");
    // One release for the second press, and nothing stays held.
    app.release_at(p2);
    assert_eq!(
        reports(&app.take_sent()),
        vec![(term(2), MouseKind::Release, 0, c2)]
    );
    app.move_to(p1);
    let moved = reports(&app.take_sent());
    assert!(
        moved.iter().all(|r| r.2 == 3),
        "a button stays held: {moved:?}"
    );
}

#[test]
fn a_held_press_released_over_another_pane_goes_to_its_terminal() {
    let mut app = stacked_with_panel();
    all_report(&mut app);
    app.press_at(app.pane_rects(term(2)).0.center());
    app.take_sent();
    // Terminal 1 is above terminal 2: the release is at terminal 2's top row.
    app.release_at(app.pane_rects(term(1)).0.center());
    let sent = reports(&app.take_sent());
    assert!(
        matches!(sent.as_slice(), [(t, MouseKind::Release, 0, Cell { row: 0, .. })] if *t == term(2)),
        "{sent:?}"
    );
}

#[test]
fn a_held_press_whose_terminal_closes_is_forgotten() {
    let mut app = stacked_with_panel();
    all_report(&mut app);
    hold_over_2(&mut app);
    // Terminal 2 closed: terminal 1 alone.
    app.mirror.remove_term(term(2));
    let mut ws = WorkspaceView::default();
    let mut tab = TabView::default();
    tab.content = witty_protocol::TabContentView::Terminals {
        layout: witty_protocol::LayoutView {
            nodes: [LayoutNode::Leaf(term(1))].into(),
        },
        focused: term(1),
    };
    ws.tabs.try_push(tab).expect("within the cap");
    app.show(ws);
    let over_1 = app.pane_rects(term(1)).0.center();
    app.move_to(over_1);
    // Nothing for the closed terminal; the move is terminal 1's, no button held.
    let sent = reports(&app.take_sent());
    assert!(
        matches!(sent.as_slice(), [(t, MouseKind::Move, 3, _)] if *t == term(1)),
        "{sent:?}"
    );
    app.release_at(over_1);
    assert_eq!(reports(&app.take_sent()), []);
}
