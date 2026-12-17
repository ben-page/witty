//! An activity output's selection through the real window while something
//! covers the panes (#579): a press in a dialog or the Overview ends no
//! selection, and a drag held when a dialog opens ends as its release would.
//! Nor does the Escape that closes the Overview; nor does a Copy chord there
//! copy it. A press on the
//! panes, or Escape, once the cover is gone ends it, as before.

use egui::{Event, FullOutput, Pos2, Rect};
use witty_protocol::OverviewRequest;

use super::agent_beside_a_shell;
use super::copy::copied;
use crate::app::test_support::{FrameIn, dialog_rect, settled, term, text, window};
use crate::app::{ClientApp, Dialog};
use crate::test_events::{press_with, primary, release};

/// The window the outputs are drawn in.
pub(super) fn big() -> Rect {
    window(1600.0, 1000.0)
}

/// Frames in a `big()` window: `events` in one, a tenth of a second on.
pub(in crate::app) fn big_frame(app: &mut ClientApp, events: Vec<Event>) -> FullOutput {
    app.frame(FrameIn::new(events).after(0.1).screen(big()))
}

/// An agent's activity panel open with a command's output (`ok: 3
/// passed`) expanded, in a `big()` window, no dialog open: the app and
/// where the output's text is drawn.
pub(super) fn shown_output() -> (ClientApp, Rect) {
    let agent = term(1);
    let mut app = agent_beside_a_shell(1);
    app.open_panel(agent);
    big_frame(&mut app, Vec::new());
    let out = big_frame(&mut app, Vec::new());
    let row = text(&out, "cargo test 1").1.center();
    big_frame(&mut app, vec![Event::PointerMoved(row), primary(row, true)]);
    big_frame(&mut app, vec![primary(row, false)]);
    app.deliver(witty_protocol::ServerMsg::ActivityOutput {
        term: agent,
        entry: 1,
        text: witty_protocol::WireText::cut("ok: 3 passed"),
        truncated: false,
    });
    big_frame(&mut app, Vec::new());
    let out = big_frame(&mut app, Vec::new());
    let shown = text(&out, "ok: 3 passed").1;
    (app, shown)
}

/// Where a drag over `shown` starts and ends: its first character's
/// right half to its middle.
pub(super) fn drag_ends(shown: Rect) -> (Pos2, Pos2) {
    (shown.left_center() + egui::vec2(1.0, 0.0), shown.center())
}

/// [`shown_output`] with part of the output selected and the drag
/// released.
pub(in crate::app) fn selected_activity_output() -> ClientApp {
    let (mut app, shown) = shown_output();
    let (from, to) = drag_ends(shown);
    big_frame(
        &mut app,
        vec![Event::PointerMoved(from), primary(from, true)],
    );
    big_frame(&mut app, vec![Event::PointerMoved(to)]);
    big_frame(&mut app, vec![primary(to, false)]);
    big_frame(&mut app, Vec::new());
    assert!(app.activity_outputs.has_selection(), "a selection to keep");
    app
}

/// A click at `pos` in `big()` with no dialog open: the pointer moves
/// there, then a press and a release a tenth of a second apart (a dialog's
/// click is `click_dialog_in`).
pub(super) fn click(app: &mut ClientApp, pos: Pos2) {
    big_frame(app, vec![Event::PointerMoved(pos)]);
    big_frame(app, vec![primary(pos, true)]);
    big_frame(app, vec![primary(pos, false)]);
}

/// Opens About and shows it until it is laid out.
fn open_about(app: &mut ClientApp) {
    assert!(app.open_dialog(Dialog::About));
    app.show_dialog(big(), 3, Vec::new());
}

/// What the Copy binding's chord (Ctrl+Shift+C), and a copy event with it,
/// copies, if anything.
fn copy(app: &mut ClientApp) -> Option<String> {
    let mods = egui::Modifiers {
        command: true,
        ..egui::Modifiers::CTRL | egui::Modifiers::SHIFT
    };
    let events = [
        press_with(egui::Key::C, mods),
        Event::Copy,
        release(egui::Key::C, mods),
    ];
    let outs = [events.to_vec(), Vec::new()].map(|e| big_frame(app, e));
    copied(&outs).pop()
}

#[test]
fn a_click_in_a_dialog_leaves_an_activity_selection() {
    let mut app = selected_activity_output();
    open_about(&mut app);
    let inside = dialog_rect(&app).center();
    app.click_dialog_in(big(), inside);
    assert!(app.dialog.is_open(), "the click landed in the dialog");
    assert!(
        app.activity_outputs.has_selection(),
        "a click in a dialog is not the output's"
    );
}

#[test]
fn a_press_over_the_output_beside_an_open_dialog_leaves_the_selection() {
    let mut app = selected_activity_output();
    open_about(&mut app);
    let out = big_frame(&mut app, Vec::new());
    let over = text(&out, "ok: 3 passed").1.center();
    assert!(!dialog_rect(&app).contains(over), "beside the dialog");
    app.click_dialog_in(big(), over);
    assert!(
        app.activity_outputs.has_selection(),
        "the dialog's backdrop covers the output"
    );
}

#[test]
fn a_press_on_a_terminal_in_the_first_frame_after_a_dialog_closes_ends_the_selection() {
    let mut app = selected_activity_output();
    let p = app.pane_rects(term(2)).0.center();
    app.close_a_dialog_over_in(big(), p, false);
    big_frame(&mut app, vec![Event::PointerMoved(p), primary(p, true)]);
    assert!(
        !app.activity_outputs.has_selection(),
        "the dialog is closed: the press is the panes'"
    );
}

#[test]
fn a_press_on_a_terminal_after_a_dialog_closes_ends_the_selection() {
    let mut app = selected_activity_output();
    let p = app.pane_rects(term(2)).0.center();
    app.close_a_dialog_over_in(big(), p, true);
    big_frame(&mut app, Vec::new());
    big_frame(&mut app, Vec::new());
    assert!(app.activity_outputs.has_selection(), "kept until a press");
    click(&mut app, p);
    assert!(!app.activity_outputs.has_selection(), "ended");
}

#[test]
fn a_drag_held_when_a_dialog_opens_ends_as_its_release_would() {
    let (mut app, shown) = shown_output();
    let (from, to) = drag_ends(shown);
    big_frame(
        &mut app,
        vec![Event::PointerMoved(from), primary(from, true)],
    );
    let out = big_frame(&mut app, vec![Event::PointerMoved(to)]);
    assert_eq!(settled(&out), [] as [String; 0], "held: not yet settled");
    // A shortcut or the server opens a dialog while the button is held.
    assert!(app.open_dialog(Dialog::About));
    let mut given = Vec::new();
    for _ in 0..3 {
        given.extend(settled(&big_frame(&mut app, Vec::new())));
    }
    assert_eq!(given.len(), 1, "one primary selection: {given:?}");
    assert!(app.activity_outputs.has_selection(), "the selection stays");
    // Closed with the button still held: motion over the output moves no
    // head, and the release gives nothing more.
    app.close_dialog();
    let mut later = Vec::new();
    for p in [shown.right_center(), shown.center_bottom()] {
        later.extend(settled(&big_frame(&mut app, vec![Event::PointerMoved(p)])));
    }
    later.extend(settled(&big_frame(
        &mut app,
        vec![primary(shown.right_center(), false)],
    )));
    assert_eq!(later, [] as [String; 0], "the drag had ended");
    assert_eq!(copy(&mut app), given.pop(), "the selection the drag left");
}

#[test]
fn a_click_in_the_overview_leaves_an_activity_selection() {
    let mut app = selected_activity_output();
    app.open_overview(OverviewRequest::Show);
    assert_eq!(app.input_owner(), crate::key_mode::InputOwner::Overview);
    let out = big_frame(&mut app, Vec::new());
    assert!(
        text(&out, "ok: 3 passed").1.is_positive(),
        "the panels still draw under the Overview"
    );
    let over = app.pane_rects(term(2)).0.center();
    click(&mut app, over);
    assert!(
        app.activity_outputs.has_selection(),
        "a click in the Overview is not the output's"
    );
}

#[test]
fn copy_under_the_overview_copies_no_activity_selection() {
    let mut app = selected_activity_output();
    app.open_overview(OverviewRequest::Show);
    big_frame(&mut app, Vec::new());
    assert_eq!(
        copy(&mut app),
        None,
        "the Overview's copy is not the output's"
    );
    assert!(app.activity_outputs.has_selection(), "the selection stays");
}

/// A frame with Escape pressed and released.
pub(super) fn escape(app: &mut ClientApp) {
    let none = egui::Modifiers::NONE;
    big_frame(
        app,
        vec![
            press_with(egui::Key::Escape, none),
            release(egui::Key::Escape, none),
        ],
    );
}

#[test]
fn an_escape_that_closes_the_overview_leaves_an_activity_selection() {
    let mut app = selected_activity_output();
    app.open_overview(OverviewRequest::Show);
    big_frame(&mut app, Vec::new());
    escape(&mut app);
    assert!(app.overview.is_none(), "Escape closed the Overview");
    assert!(
        app.activity_outputs.has_selection(),
        "the Overview's Escape is not the output's"
    );
    // The Overview's cover ends with the frame it closed in: a later press
    // on the panes, or Escape, is the output's again.
    big_frame(&mut app, Vec::new());
    let p = app.pane_rects(term(2)).0.center();
    click(&mut app, p);
    assert!(
        !app.activity_outputs.has_selection(),
        "a press on terminal 2 ends it"
    );
}

#[test]
fn an_escape_after_the_overview_closed_ends_an_activity_selection() {
    let mut app = selected_activity_output();
    app.open_overview(OverviewRequest::Show);
    big_frame(&mut app, Vec::new());
    escape(&mut app);
    assert!(
        app.activity_outputs.has_selection(),
        "the Overview's Escape"
    );
    escape(&mut app);
    assert!(
        !app.activity_outputs.has_selection(),
        "the next Escape is the output's"
    );
}

#[test]
fn an_escape_in_menu_mode_over_the_overview_leaves_an_activity_selection() {
    let mut app = selected_activity_output();
    app.open_overview(OverviewRequest::Show);
    app.toggle_menu_mode();
    assert_eq!(
        app.input_owner(),
        crate::key_mode::InputOwner::Menu(crate::key_mode::Over::Overview)
    );
    big_frame(&mut app, Vec::new());
    escape(&mut app);
    assert!(app.overview.is_some(), "Escape left menu mode only");
    assert!(
        app.activity_outputs.has_selection(),
        "menu mode's Escape is not the output's"
    );
}
