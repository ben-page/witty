//! Pointer tests: drags that save their result or follow the pointer.

use egui::pos2;
use jetty_config::SettingValue;
use jetty_protocol::{ClientMsg, MouseMode};

use super::{
    drag_target, edge, lane, scroll_to_offset, scrollback_of, stacked_with_panel,
    terminal_2_reports, thumb_of,
};
use crate::app::ClientApp;
use crate::app::test_support::{term, term_view};
use crate::scrollbar::target_offset;

#[test]
fn panel_drag_saves_its_width_once_on_release() {
    let mut app = stacked_with_panel();
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(700.0, e.center().y));
    app.move_to(pos2(650.0, e.center().y));
    assert_eq!(app.settings.get().activity_panel.width_px, 550.0);
    assert_eq!(app.take_saved(), [], "saved during the drag");
    app.release_at(pos2(650.0, e.center().y));
    assert!(app.pointer.panel_drag().is_none());
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(550.0)
        )]
    );
    // Over: moving changes nothing more.
    app.move_to(pos2(500.0, e.center().y));
    assert_eq!(app.settings.get().activity_panel.width_px, 550.0);
    assert_eq!(app.take_saved(), []);
}

#[test]
fn panel_drag_back_to_its_start_saves_nothing() {
    let mut app = stacked_with_panel();
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.release_at(e.center());
    assert!(app.pointer.panel_drag().is_none());
    app.press_at(e.center());
    assert_eq!(
        app.pointer.panel_drag().map(|d| d.term),
        Some(term(1)),
        "the press took the panel's edge"
    );
    app.move_to(pos2(700.0, e.center().y));
    app.move_to(e.center());
    app.release_at(e.center());
    assert_eq!(app.take_saved(), []);
}

#[test]
fn scroll_drag_ends_on_release() {
    let mut app = stacked_with_panel();
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    app.take_sent();
    let up = t.center() - egui::vec2(0.0, 100.0);
    let target = drag_target(&app, term(1), up.y);
    assert!(target > 0, "{target}");
    app.move_to(up);
    assert_eq!(app.take_sent(), vec![scroll_to_offset(target)]);
    app.release_at(t.center());
    assert!(app.pointer.scroll_drag().is_none());
    app.move_to(t.center() - egui::vec2(0.0, 200.0));
    assert_eq!(app.take_sent(), []);
}

#[test]
fn thumb_drag_sends_an_absolute_offset_only_when_it_changes() {
    let mut app = stacked_with_panel();
    app.add_term(term(1), term_view(80, 24, 100, 0));
    // The keyboard on pane 2: a press on pane 1's thumb focuses it.
    app.mirror.focus(term(2));
    // What the frame sends by itself for the keyboard's move (focus reports) is dropped.
    app.settle();
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    // The frame reports the keyboard's move to the two programs (#437's ledger: a bare pointer
    // step sent no focus reports).
    assert_eq!(
        app.take_sent(),
        vec![
            ClientMsg::Focus { term: term(1) },
            ClientMsg::FocusReport {
                term: term(2),
                focused: false
            },
            ClientMsg::FocusReport {
                term: term(1),
                focused: true
            },
        ],
        "a press on the thumb focuses and scrolls nothing"
    );
    // A still pointer sends nothing.
    app.move_to(t.center());
    assert_eq!(app.take_sent(), []);
    let up = t.center() - egui::vec2(0.0, 100.0);
    let first = drag_target(&app, term(1), up.y);
    assert!(first > 0, "{first}");
    app.move_to(up);
    assert_eq!(app.take_sent(), vec![scroll_to_offset(first)]);
    // A sideways move keeps the target: nothing is sent.
    app.move_to(up + egui::vec2(3.0, 0.0));
    assert_eq!(app.take_sent(), []);
    // Output streams in: the server's view holds more history and has
    // anchored to its text, further back. The same pointer height asks
    // for its own absolute offset, not a step from the last one.
    if let Some(v) = app.mirror.term_mut(term(1)) {
        v.history = 400;
        v.viewport_offset = first + 300;
    }
    // The grab is where the press caught the thumb, before it shrank.
    let grab_dy = t.height() / 2.0;
    let streamed = target_offset(
        lane(&app, term(1)),
        &scrollback_of(&app, term(1)),
        grab_dy,
        up.y,
    );
    assert_ne!(streamed, first);
    app.move_to(up);
    assert_eq!(app.take_sent(), vec![scroll_to_offset(streamed)]);
    // Past the bottom: offset 0, the live screen.
    app.move_to(pos2(up.x, 5000.0));
    assert_eq!(app.take_sent(), vec![scroll_to_offset(0)]);
}

#[test]
fn a_thumb_drag_ends_when_its_bar_goes_away() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    assert!(app.pointer.scroll_drag().is_some());
    // The program enters the alternate screen and asks for mouse reports.
    if let Some(v) = app.mirror.term_mut(term(1)) {
        v.modes.alt_screen = true;
        v.modes.mouse = MouseMode::Click;
    }
    app.take_sent();
    let over_1 = app.pane_rects(term(1)).0.center();
    app.move_to(over_1);
    assert!(
        app.pointer.scroll_drag().is_none(),
        "the drag outlived its bar"
    );
    let sent = app.take_sent();
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ClientMsg::ScrollToOffset { .. })),
        "{sent:?}"
    );
    // History cleared mid-drag ends it too.
    app.add_term(term(1), term_view(80, 24, 100, 0));
    app.press_at(thumb_of(&app, term(1)).center());
    assert!(app.pointer.scroll_drag().is_some());
    if let Some(v) = app.mirror.term_mut(term(1)) {
        v.history = 0;
    }
    app.take_sent();
    app.move_to(over_1);
    assert!(
        app.pointer.scroll_drag().is_none(),
        "the drag outlived its history"
    );
    assert_eq!(app.take_sent(), []);
}
