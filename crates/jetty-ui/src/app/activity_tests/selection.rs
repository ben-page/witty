//! An activity output's selection through the real window while something
//! covers the panes (#579): a press in a dialog or the Overview ends no
//! selection, and a drag held when a dialog opens ends as its release would.
//! A press on the panes once the cover is gone ends it, as before.

use egui::{Event, FullOutput, OutputCommand, Pos2, Rect};
use jetty_protocol::OverviewRequest;

use super::agent_beside_a_shell;
use crate::app::dialog_frame::modal_id;
use crate::app::test_support::{FrameIn, dialog_rect, term, text, window};
use crate::app::{ClientApp, Dialog};
use crate::test_events::primary;

/// The window the outputs are drawn in.
fn big() -> Rect {
    window(1600.0, 1000.0)
}

/// Frames in a `big()` window: `events` in one, a tenth of a second on.
fn big_frame(app: &mut ClientApp, events: Vec<Event>) -> FullOutput {
    app.frame(FrameIn::new(events).after(0.1).screen(big()))
}

/// An agent's activity panel open with a command's output (`ok: 3
/// passed`) expanded, in a `big()` window, no dialog open: the app and
/// where the output's text is drawn.
fn shown_output() -> (ClientApp, Rect) {
    let agent = term(1);
    let mut app = agent_beside_a_shell(1);
    app.open_panel(agent);
    big_frame(&mut app, Vec::new());
    let out = big_frame(&mut app, Vec::new());
    let row = text(&out, "cargo test 1").1.center();
    big_frame(&mut app, vec![Event::PointerMoved(row), primary(row, true)]);
    big_frame(&mut app, vec![primary(row, false)]);
    app.deliver(jetty_protocol::ServerMsg::ActivityOutput {
        term: agent,
        entry: 1,
        text: jetty_protocol::WireText::cut("ok: 3 passed"),
        truncated: false,
    });
    big_frame(&mut app, Vec::new());
    let out = big_frame(&mut app, Vec::new());
    let shown = text(&out, "ok: 3 passed").1;
    (app, shown)
}

/// Where a drag over `shown` starts and ends: its first character's
/// right half to its middle.
fn drag_ends(shown: Rect) -> (Pos2, Pos2) {
    (shown.left_center() + egui::vec2(1.0, 0.0), shown.center())
}

/// [`shown_output`] with part of the output selected and the drag
/// released (the settings dialog's tests hold a copy; the two fold into one
/// in the plan's closing task).
fn selected_activity_output() -> ClientApp {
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

/// A click at `pos` in `big()`: the pointer moves there, then a press and a
/// release a tenth of a second apart.
fn click(app: &mut ClientApp, pos: Pos2) {
    big_frame(app, vec![Event::PointerMoved(pos)]);
    big_frame(app, vec![primary(pos, true)]);
    big_frame(app, vec![primary(pos, false)]);
}

/// Opens About and shows it until it is laid out.
fn open_about(app: &mut ClientApp) {
    assert!(app.open_dialog(Dialog::About));
    app.show_dialog(big(), 3, Vec::new());
}

/// The primary selections `out` gave.
fn settled(out: &FullOutput) -> Vec<String> {
    out.platform_output
        .commands
        .iter()
        .filter_map(|c| match c {
            OutputCommand::TextSelectionSettled(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// The text a frame with [`Event::Copy`] copies, if any.
fn copy(app: &mut ClientApp) -> Option<String> {
    let out = big_frame(app, vec![Event::Copy]);
    out.platform_output.commands.iter().find_map(|c| match c {
        OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    })
}

#[test]
fn a_click_in_a_dialog_leaves_an_activity_selection() {
    let mut app = selected_activity_output();
    open_about(&mut app);
    let inside = dialog_rect(&app).center();
    click(&mut app, inside);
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
    click(&mut app, over);
    assert!(
        app.activity_outputs.has_selection(),
        "the dialog's backdrop covers the output"
    );
}

#[test]
fn a_press_on_a_terminal_in_the_first_frame_after_a_dialog_closes_ends_the_selection() {
    let mut app = selected_activity_output();
    let p = app.pane_rects(term(2)).0.center();
    open_about(&mut app);
    app.close_dialog();
    assert_eq!(
        app.ctx.layer_id_at(p).map(|l| l.id),
        Some(modal_id()),
        "egui still finds the closed dialog at {p:?} (#503)"
    );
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
    open_about(&mut app);
    app.close_dialog();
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
