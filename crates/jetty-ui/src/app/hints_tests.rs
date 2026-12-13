//! The menu letters' hints in the window's own frames (spec "Hints"):
//! nothing in the bar moves when Jetty mode toggles or Ctrl is held, the
//! letters light after the delay and go when Jetty mode turns off, and a
//! frame that arms the light asks to be drawn again when it lights.

use egui::{Event, FullOutput, Modifiers, Rect, Shape};
use jetty_config::MenuHints;

use super::ClientApp;
use super::dialogs::Dialog;
use super::test_support::{FrameIn, shapes, text};
use crate::menus::hints::HINT_LIGHT_DELAY;

/// The bar's titles, in order.
const TITLES: [&str; 6] = ["File", "Edit", "Pane", "Tab", "Workspace", "Help"];

/// Where each title's galley was drawn.
fn title_rects(out: &FullOutput) -> [Rect; 6] {
    TITLES.map(|t| text(out, t).1)
}

/// How many badges were drawn lit (filled with `hint_lit`).
fn lit_badges(app: &ClientApp, out: &FullOutput) -> usize {
    shapes(out)
        .into_iter()
        .filter(|s| matches!(s, Shape::Rect(r) if r.fill == app.chrome.hint_lit))
        .count()
}

/// A settled window and the time of its last frame.
fn settled() -> (ClientApp, f64) {
    let mut app = ClientApp::for_test();
    app.settle();
    app.frame(FrameIn::idle());
    let now = app.ctx.input(|i| i.time);
    (app, now)
}

/// Holds Ctrl alone from `at` and draws a frame past the delay.
fn hold_ctrl(app: &mut ClientApp, at: f64) -> FullOutput {
    app.frame(FrameIn::new(vec![Event::ModifiersChanged(Modifiers::CTRL)]).at(at));
    app.frame(FrameIn::idle().at(at + HINT_LIGHT_DELAY + 0.05))
}

#[test]
fn nothing_moves_when_jetty_mode_toggles_or_ctrl_is_held() {
    let (mut app, now) = settled();
    let on = app.frame(FrameIn::idle().at(now + 1.0));
    assert_eq!(lit_badges(&app, &on), 0, "faint at rest");
    app.set_jetty_mode(false);
    let off = app.frame(FrameIn::idle().at(now + 2.0));
    app.set_jetty_mode(true);
    let held = hold_ctrl(&mut app, now + 3.0);
    assert_eq!(lit_badges(&app, &held), TITLES.len(), "lit while held");
    assert_eq!(title_rects(&on), title_rects(&off), "Jetty mode off");
    assert_eq!(title_rects(&on), title_rects(&held), "Ctrl held");
    // With `hints = "never"` no room is kept: every title sits further left.
    let mut never = app.settings.get().clone();
    never.menus.hints = MenuHints::Never;
    app.reload_file(never);
    app.frame(FrameIn::new(vec![Event::ModifiersChanged(Modifiers::NONE)]).at(now + 4.0));
    let bare = app.frame(FrameIn::idle().at(now + 5.0));
    assert_eq!(app.settings.get().menus.hints, MenuHints::Never, "applied");
    for ((t, a), b) in TITLES.iter().zip(title_rects(&on)).zip(title_rects(&bare)) {
        assert!(
            b.left() < a.left(),
            "{t}: {} not left of {}",
            b.left(),
            a.left()
        );
    }
}

#[test]
fn the_lit_letters_go_when_jetty_mode_turns_off_elsewhere() {
    let (mut app, now) = settled();
    let held = hold_ctrl(&mut app, now + 1.0);
    assert_eq!(lit_badges(&app, &held), TITLES.len());
    // Another window turns Jetty mode off while Ctrl is still down.
    app.set_jetty_mode(false);
    let off = app.frame(FrameIn::idle().at(now + 2.0));
    assert_eq!(lit_badges(&app, &off), 0);
    assert_eq!(title_rects(&held), title_rects(&off));
}

#[test]
fn holding_ctrl_asks_for_a_repaint_at_the_delay() {
    let repaint = |out: &FullOutput| out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    let (mut app, now) = settled();
    let idle = app.frame(FrameIn::idle().at(now + 1.0));
    assert!(
        repaint(&idle).as_secs_f64() > HINT_LIGHT_DELAY,
        "an idle frame asks for no early repaint: {:?}",
        repaint(&idle)
    );
    // The press and the frame after it repaint anyway (egui repaints a pass
    // after any input); a later frame while Ctrl is held and not yet lit
    // asks for the one that lights it.
    app.frame(FrameIn::new(vec![Event::ModifiersChanged(Modifiers::CTRL)]).at(now + 2.0));
    app.frame(FrameIn::idle().at(now + 2.02));
    let held = app.frame(FrameIn::idle().at(now + 2.05));
    let delay = repaint(&held).as_secs_f64();
    assert!(
        delay > 0.0 && delay <= HINT_LIGHT_DELAY,
        "Ctrl held: repaint in {delay}"
    );
    // While Jetty mode is off, holding Ctrl wakes nothing.
    app.frame(FrameIn::new(vec![Event::ModifiersChanged(Modifiers::NONE)]).at(now + 3.0));
    app.set_jetty_mode(false);
    app.frame(FrameIn::idle().at(now + 4.0));
    app.frame(FrameIn::new(vec![Event::ModifiersChanged(Modifiers::CTRL)]).at(now + 5.0));
    app.frame(FrameIn::idle().at(now + 5.02));
    let off = app.frame(FrameIn::idle().at(now + 5.05));
    assert!(
        repaint(&off).as_secs_f64() > HINT_LIGHT_DELAY,
        "{:?}",
        repaint(&off)
    );
}

#[test]
fn no_light_while_a_dialog_owns_the_keyboard() {
    let (mut app, now) = settled();
    assert!(app.open_dialog(Dialog::About));
    app.frame(FrameIn::idle().at(now + 1.0));
    app.frame(FrameIn::new(vec![Event::ModifiersChanged(Modifiers::CTRL)]).at(now + 2.0));
    app.frame(FrameIn::idle().at(now + 2.02));
    let held = app.frame(FrameIn::idle().at(now + 2.05));
    let later = app.frame(FrameIn::idle().at(now + 3.0));
    assert_eq!(
        lit_badges(&app, &later),
        0,
        "the chords cannot fire under a dialog"
    );
    let delay = held.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    assert!(delay.as_secs_f64() > HINT_LIGHT_DELAY, "woke in {delay:?}");
}

#[test]
fn no_light_while_the_search_bar_or_select_mode_owns_the_keyboard() {
    use crate::mirror::test_views::term;
    type Enter = fn(&mut ClientApp);
    let cases: [(&str, Enter); 3] = [
        ("the panes", |_| {}),
        ("the search bar", |a| a.open_search(term(1))),
        ("select mode", |a| a.enter_select_mode(term(1))),
    ];
    for (name, enter) in cases {
        let mut app = ClientApp::keyboard_on_1();
        app.settle();
        enter(&mut app);
        let now = app.ctx.input(|i| i.time);
        app.frame(FrameIn::idle().at(now + 1.0));
        let held = hold_ctrl(&mut app, now + 2.0);
        let want = if name == "the panes" { TITLES.len() } else { 0 };
        assert_eq!(lit_badges(&app, &held), want, "Ctrl held over {name}");
    }
}
