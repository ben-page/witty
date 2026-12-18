//! Which mouse presses end an activity output's selection (#665): one that
//! lands on the panes, the scratch terminal included. The menu bar, the tab
//! bar and anything drawn over the panes leave it, so Edit › Copy, clicked,
//! copies it. (A dialog and the Overview: `selection`.)
//! The child `escape` covers Escape while a menu or Find is open.

mod escape;

use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2};
use witty_protocol::SplitDir;

use super::copy::{copied, run_copy, selects};
use super::selection::{big_frame, click, selected_activity_output};
use crate::app::ClientApp;
use crate::app::test_support::{shapes, split, term, term_view, text, with_scratch};
use crate::test_events::{button, primary};

/// Idle frames until a popup just opened is laid out; the last one.
fn laid_out(app: &mut ClientApp) -> FullOutput {
    for _ in 0..3 {
        big_frame(app, Vec::new());
    }
    big_frame(app, Vec::new())
}

/// The menu bar's title `title` clicked: the frame that shows its menu.
fn open_menu(app: &mut ClientApp, title: &str) -> FullOutput {
    let out = laid_out(app);
    click(app, text(&out, title).1.center());
    assert!(egui::Popup::is_any_open(&app.ctx), "{title} is open");
    laid_out(app)
}

/// Where an open menu drew the entry `label` (after its key badge, if any).
fn entry_at(out: &FullOutput, label: &str) -> Pos2 {
    shapes(out)
        .into_iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text().ends_with(label) => {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label:?} is drawn"))
}

/// A press of `which` at `pos`, the pointer there first, then its release.
fn press(app: &mut ClientApp, pos: Pos2, which: PointerButton) {
    big_frame(app, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        big_frame(app, vec![button(pos, which, pressed, Modifiers::NONE)]);
    }
}

#[test]
fn edit_copy_clicked_copies_an_activity_selection() {
    let mut app = selected_activity_output();
    let out = open_menu(&mut app, "Edit");
    assert!(
        app.activity_outputs.has_selection(),
        "a press on the menu bar leaves it"
    );
    let at = entry_at(&out, "Copy");
    app.take_sent();
    let outs = [
        vec![Event::PointerMoved(at)],
        vec![primary(at, true)],
        vec![primary(at, false)],
        Vec::new(),
    ]
    .map(|events| big_frame(&mut app, events));
    assert_eq!(copied(&outs), ["ok: 3 "], "the output's text");
    assert_eq!(selects(&app.take_sent()), [], "no terminal's is asked for");
    assert!(app.activity_outputs.has_selection(), "the selection stays");
}

#[test]
fn a_press_on_a_bar_leaves_an_activity_selection() {
    let mut app = selected_activity_output();
    let out = big_frame(&mut app, Vec::new());
    let edit = text(&out, "Edit").1.center();
    let panes = app
        .mirror
        .tab_panes()
        .iter()
        .map(|p| p.outer.top())
        .fold(f32::INFINITY, f32::min);
    // The menu bar's and the tab bar's bare right ends: nothing is under them
    // but the bars, which are drawn in the panes' layer.
    let tabs = f32::midpoint(text(&out, "+").1.center().y, panes);
    for (bar, at) in [
        ("menu bar", egui::pos2(1000.0, edit.y)),
        ("tab bar", egui::pos2(1000.0, tabs)),
    ] {
        assert!(at.y < panes, "{bar}: above the panes");
        for which in [PointerButton::Primary, PointerButton::Secondary] {
            press(&mut app, at, which);
            assert!(app.activity_outputs.has_selection(), "{bar} {which:?}");
        }
    }
    let (got, _) = run_copy(&mut app);
    assert_eq!(got, ["ok: 3 "]);
}

#[test]
fn a_press_on_an_open_menu_over_the_panes_leaves_an_activity_selection() {
    let mut app = selected_activity_output();
    let out = open_menu(&mut app, "Edit");
    // An entry that opens nothing and runs nothing when only pressed.
    let at = entry_at(&out, "Select Mode");
    assert!(
        app.pane_at(at).is_some() || app.mirror.panels().iter().any(|(_, r)| r.contains(at)),
        "over the panes"
    );
    big_frame(&mut app, vec![Event::PointerMoved(at)]);
    big_frame(&mut app, vec![primary(at, true)]);
    assert!(app.activity_outputs.has_selection(), "the menu's press");
}

#[test]
fn a_press_on_a_pane_ends_an_activity_selection() {
    for which in [
        PointerButton::Primary,
        PointerButton::Secondary,
        PointerButton::Middle,
    ] {
        let mut app = selected_activity_output();
        let pane = app.pane_rects(term(2)).0.center();
        press(&mut app, pane, which);
        assert!(!app.activity_outputs.has_selection(), "{which:?}");
    }
    // The press that closes an open menu lands on the pane too.
    let mut app = selected_activity_output();
    open_menu(&mut app, "Edit");
    let pane = app.pane_rects(term(2)).0.center();
    press(&mut app, pane, PointerButton::Primary);
    assert!(!app.activity_outputs.has_selection(), "closing a menu");
}

#[test]
fn a_press_on_the_scratch_terminal_ends_an_activity_selection() {
    let mut app = selected_activity_output();
    let scratch = term(99);
    let mut ws = with_scratch(split(SplitDir::Down, term(1), term(2)), scratch);
    // The agent's panel stays open only while the view says it is one.
    let agent = app.mirror.statuses()[&term(1)].clone();
    ws.terminals = witty_protocol::WireVec::cut(vec![agent]);
    app.show(ws);
    app.add_term(scratch, term_view(80, 24, 0, 0));
    laid_out(&mut app);
    assert!(app.activity_outputs.has_selection(), "shown: still held");
    let at = app.pane_rects(scratch).0.center();
    assert_eq!(app.pane_at(at).map(|(t, _)| t), Some(scratch));
    press(&mut app, at, PointerButton::Primary);
    assert!(
        !app.activity_outputs.has_selection(),
        "the scratch terminal is a pane"
    );
}
