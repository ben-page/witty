//! Pointer tests: a lost release, a focus loss or a dialog ends a selection drag as its release
//! would, and a focus loss is read in order with the presses (#150, #154).

use egui::{Event, Pos2};
use jetty_protocol::{ClientMsg, MouseKind, Pos, PosRange, ScreenView, TerminalId};

use super::{double_click_held, grab, reports, stacked_with_panel, terminal_2_reports, word_span};
use crate::app::test_support::{FrameIn, term};
use crate::app::{ClientApp, Dialog};
use crate::test_events::primary;

/// The ranges `sent` offers (`SelectRange`) for `to`, in order.
fn offers(sent: &[ClientMsg], to: TerminalId) -> Vec<PosRange> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::SelectRange { term, range, .. } if *term == to => Some(*range),
            _ => None,
        })
        .collect()
}

/// A press at the centre of terminal 2 and a drag 40 points left: the press point and the
/// selection's range. What the drag sent is dropped.
fn select_on_2(app: &mut ClientApp) -> (Pos2, PosRange) {
    let p = app.pane_rects(term(2)).0.center();
    app.press_at(p);
    app.move_to(p - egui::vec2(40.0, 0.0));
    let before = app.selection.current().expect("a selection").range();
    app.take_sent();
    (p, before)
}

/// The selection drag on terminal 2 ended as its release would: the drag is off, the selection
/// is still `before`, and it was offered once.
fn ended_as_released(app: &ClientApp, before: PosRange) {
    assert_eq!(app.pointer.selection_drag(), None, "the drag goes on");
    let sent = app.take_sent();
    assert_eq!(offers(&sent, term(2)), vec![before], "{sent:?}");
    assert_eq!(
        app.selection
            .current()
            .map(crate::selection::Selection::range),
        Some(before)
    );
}

/// With the button up, a move with no button leaves the selection at `before`, and a press on
/// the separator starts its drag alone.
fn nothing_follows(app: &mut ClientApp, p: Pos2, before: PosRange) {
    app.move_to(p - egui::vec2(120.0, 0.0));
    let after = app.selection.current().expect("a selection").range();
    assert_eq!(after, before, "the move extended it");
    app.press_at(grab(app).center());
    assert!(app.pointer.sep_drag().is_some());
    assert_eq!(app.pointer.selection_drag(), None);
}

#[test]
fn after_a_focus_loss_mid_selection_the_drag_ends_as_a_release_would() {
    let mut app = stacked_with_panel();
    let (p, before) = select_on_2(&mut app);
    app.frame(FrameIn::new(vec![Event::WindowFocused(false)]));
    ended_as_released(&app, before);
    // The release happened elsewhere; the window finds the button up.
    app.lose_release(p);
    app.frame(FrameIn::idle());
    nothing_follows(&mut app, p, before);
}

#[test]
fn a_lost_release_mid_selection_ends_the_drag_as_a_release_would() {
    let mut app = stacked_with_panel();
    let (p, before) = select_on_2(&mut app);
    app.lose_release(p);
    app.frame(FrameIn::idle());
    ended_as_released(&app, before);
    nothing_follows(&mut app, p, before);
}

#[test]
fn a_click_whose_release_is_lost_selects_nothing() {
    let mut app = stacked_with_panel();
    let p = app.pane_rects(term(2)).0.center();
    app.press_at(p);
    app.take_sent();
    app.lose_release(p);
    app.frame(FrameIn::idle());
    assert!(app.selection.current().is_none(), "the click selected");
    let sent = app.take_sent();
    assert_eq!(offers(&sent, term(2)), [], "{sent:?}");
}

#[test]
fn a_word_drag_cut_by_a_focus_loss_is_offered_when_its_span_arrives() {
    let mut app = stacked_with_panel();
    let request = double_click_held(&mut app, 6);
    app.frame(FrameIn::new(vec![Event::WindowFocused(false)]));
    let sent = app.take_sent();
    assert_eq!(offers(&sent, term(1)), [], "offered before its span");
    app.deliver(word_span(request, 4, 10));
    let row0 = |offset| Pos::new(ScreenView::Primary, 0, offset);
    assert_eq!(
        offers(&app.take_sent(), term(1)),
        [PosRange::new(row0(4), row0(10))]
    );
}

#[test]
fn focus_loss_is_read_in_order_with_the_presses() {
    let lost = || Event::WindowFocused(false);
    // A press before the focus loss: its separator drag ends.
    let mut app = stacked_with_panel();
    let g = grab(&app).center();
    app.frame(FrameIn::new(vec![primary(g, true), lost()]));
    assert!(
        app.pointer.sep_drag().is_none(),
        "the separator drag goes on"
    );
    // Its selection drag ends.
    let mut app = stacked_with_panel();
    let p = app.pane_rects(term(2)).0.center();
    app.frame(FrameIn::new(vec![primary(p, true), lost()]));
    assert_eq!(
        app.pointer.selection_drag(),
        None,
        "the selection drag goes on"
    );
    // Its reported press is released.
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    app.take_sent();
    app.frame(FrameIn::new(vec![primary(p, true), lost()]));
    let kinds: Vec<(TerminalId, MouseKind)> = reports(&app.take_sent())
        .into_iter()
        .map(|(t, kind, ..)| (t, kind))
        .collect();
    assert_eq!(
        kinds,
        [(term(2), MouseKind::Press), (term(2), MouseKind::Release)]
    );
    assert!(!app.pointer.holds_press(), "the press is held");
    // A press after the focus loss starts its drag: the button is down.
    let mut app = stacked_with_panel();
    app.frame(FrameIn::new(vec![lost(), primary(g, true)]));
    assert!(app.pointer.sep_drag().is_some(), "the separator drag ended");
}

#[test]
fn a_dialog_opened_mid_selection_ends_the_drag_as_a_release_would() {
    let mut app = stacked_with_panel();
    let (_, before) = select_on_2(&mut app);
    assert!(app.open_dialog(Dialog::About));
    app.frame(FrameIn::idle());
    ended_as_released(&app, before);
}
