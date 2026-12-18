//! Key and composition ordering through the window, including the frame
//! a pane or dialog command moves the keyboard.

use egui::{Event, Key, Modifiers};
use witty_protocol::{ClientMsg, KeyKind, SplitDir};

use super::{app, cursor_col, focus_report, row_text, screen};
use crate::app::Dialog;
use crate::app::test_support::{self, split, term, with_scratch};
use crate::test_events::{button, click_at, commit, preedit, press, release, text};

#[test]
fn a_preedit_between_a_press_and_its_text_types_only_the_commit() {
    let mut app = app();
    app.take_sent();
    app.frame(vec![
        press(Key::N),
        preedit("ni"),
        text("n"),
        release(Key::N, Modifiers::NONE),
    ]);
    assert_eq!(row_text(&app, term(1), 1), "   ni");
    assert_eq!(app.take_sent(), [], "no unpaired press, text or release");

    app.frame(vec![preedit(""), commit("你")]);
    assert_eq!(
        app.take_sent(),
        [ClientMsg::Text {
            term: term(1),
            text: witty_protocol::WireText::cut("你"),
        }]
    );
    assert_eq!(row_text(&app, term(1), 1), "");
}

#[test]
fn text_before_a_preedit_in_the_same_frame_belongs_to_the_press() {
    let mut app = app();
    app.take_sent();
    app.frame(vec![
        press(Key::N),
        text("n"),
        preedit("ni"),
        release(Key::N, Modifiers::NONE),
    ]);
    assert_eq!(row_text(&app, term(1), 1), "   ni");
    let sent = app.take_sent();
    let [
        ClientMsg::Key { term: to, event },
        ClientMsg::Key {
            term: target,
            event: up,
        },
    ] = sent.as_slice()
    else {
        panic!("a press and its release: {sent:?}")
    };
    assert_eq!(
        (*to, event.kind, event.text.as_str()),
        (term(1), KeyKind::Press, "n")
    );
    assert_eq!(event.key, witty_protocol::KeyCode::Char('n'));
    assert_eq!(
        (*target, up.kind, up.key),
        (term(1), KeyKind::Release, event.key)
    );
}

#[test]
fn a_palette_command_moves_focus_with_the_old_preedit_cleared() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    assert_eq!(row_text(&app, term(1), 1), "   ni");
    app.run(crate::command::Command::OpenPalette);
    let Some(Dialog::Palette(p)) = app.dialog.as_mut() else {
        panic!("palette open");
    };
    p.set_query("Focus Right", |_| true);
    assert_eq!(p.chosen().expect("matching command").label, "Focus Right");
    app.take_sent();
    // Enter runs the command at the end of the first frame with the dialog.
    app.frame(vec![press(Key::Enter)]);
    assert!(!app.dialog.is_open());
    assert_eq!(app.key_target(), Some(term(2)));
    assert_eq!(row_text(&app, term(1), 1), "");
    assert_eq!(cursor_col(&app, term(1)), 3);
    assert_eq!(row_text(&app, term(2), 1), "");
    assert_eq!(
        app.take_sent(),
        [
            ClientMsg::Focus { term: term(2) },
            focus_report(1, false),
            focus_report(2, true)
        ]
    );
}

#[test]
fn hiding_scratch_from_its_menu_clears_the_preedit_when_the_keyboard_moves() {
    let mut app = app();
    let mut ws = with_scratch(split(SplitDir::Right, term(1), term(2)), term(3));
    app.show(ws.clone());
    app.add_term(term(3), screen(0));
    app.scratch.has_keyboard = false;
    app.frame(Vec::new());
    let at = app.pane_rects(term(3)).0.center();
    app.frame(vec![Event::PointerMoved(at), preedit("ni")]);
    assert_eq!(row_text(&app, term(1), 1), "   ni");
    // The press that opens the menu already moved the keyboard.
    app.frame(vec![
        button(at, egui::PointerButton::Secondary, true, Modifiers::NONE),
        button(at, egui::PointerButton::Secondary, false, Modifiers::NONE),
    ]);
    assert_eq!(app.key_target(), Some(term(3)));
    assert_eq!(row_text(&app, term(1), 1), "");
    assert!(egui::Popup::is_any_open(&app.ctx));

    // A fresh composition in the scratch terminal. Hide asks the server.
    app.frame(Vec::new());
    let out = app.frame(vec![preedit("ma")]);
    let hide = test_support::text(&out, "Hide").1.center();
    app.frame(vec![Event::PointerMoved(hide)]);
    app.take_sent();
    app.frame(click_at(hide));
    assert_eq!(app.take_sent(), [ClientMsg::ToggleScratch]);
    assert_eq!(app.key_target(), Some(term(3)));
    assert_eq!(row_text(&app, term(3), 1), "   ma");

    // The server's reply moves the keyboard before the next event batch.
    ws.scratch.as_mut().expect("scratch terminal").shown = false;
    app.deliver(witty_protocol::ServerMsg::Workspace(ws));
    assert_eq!(app.key_target(), Some(term(1)));
    let out = app.frame(vec![preedit(""), commit("吗")]);
    assert!(
        out.platform_output
            .ime
            .expect("IME on")
            .should_interrupt_composition
    );
    assert_eq!(row_text(&app, term(3), 1), "");
    assert_eq!(row_text(&app, term(1), 1), "");
    assert_eq!(
        app.take_sent(),
        [focus_report(3, false), focus_report(1, true)]
    );
}
