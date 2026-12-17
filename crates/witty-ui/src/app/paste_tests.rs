//! Every window paste through `paste_to`: sent at once, or asked about in the paste dialog (its question and
//! preview, Paste or Paste Raw, Cancel, Escape, no Enter default, the first Tab on Cancel), through the real
//! `ClientApp` (see `test_support`).

use egui::{Event, Key, PointerButton};
use witty_protocol::{ClientMsg, MAX_PASTE, SplitDir, TerminalId, WireText};

use super::test_support::{AREA, FrameIn, button, split, term, term_view};
use super::{ClientApp, Confirmed, Dialog};
use crate::command::Command;
use crate::paste_check::PasteKind;
use crate::test_events::press;

/// Terminals 1 and 2 side by side; neither scrolls back, reports the mouse or has bracketed paste on.
fn app() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 100, 0));
    app.add_term(term(2), term_view(80, 24, 100, 0));
    // One frame, as in a drawn window: what it sends (the window's focus,
    // prefs, pace and the panes' sizes) is taken.
    app.frame(Vec::new());
    app.take_sent();
    app
}

fn wire(text: &str) -> WireText<MAX_PASTE> {
    WireText::try_new(text.to_owned()).expect("within the cap")
}

fn paste(term: TerminalId, text: &str) -> ClientMsg {
    ClientMsg::Paste {
        term,
        text: wire(text),
    }
}

/// Shows the open dialog until it is laid out and clicks its button `label`.
pub(super) fn click_button(app: &mut ClientApp, label: &str) {
    let out = app.show_dialog(AREA, 8, Vec::new());
    app.click_dialog(button(&out, label).center());
}

fn paste_dialog(app: &ClientApp) -> Option<(TerminalId, PasteKind, &str, &str, &str)> {
    match app.dialog.as_ref() {
        Some(Dialog::Paste {
            term,
            kind,
            text,
            question,
            preview,
            ..
        }) => Some((
            *term,
            *kind,
            text.as_str(),
            question.as_str(),
            preview.as_str(),
        )),
        _ => None,
    }
}

#[test]
fn multi_line_paste_into_unbracketed_terminal_opens_the_dialog() {
    let mut app = app();
    app.paste_to(term(1), "a\nb", PasteKind::Plain);
    assert_eq!(app.take_sent(), []);
    assert_eq!(
        paste_dialog(&app),
        Some((
            term(1),
            PasteKind::Plain,
            "a\nb",
            "Paste this text?\n2 lines, and the program has not turned on bracketed paste: each line may run as a \
             command.",
            "a\nb",
        ))
    );
}

#[test]
fn confirming_sends_the_held_text() {
    // Checked: the dialog closes and the held text reaches the server
    // (`Peer::sent`). `cancel_and_escape_send_nothing` is the control.
    let mut app = app();
    // Scrolled back: Paste returns it to the live screen first.
    app.add_term(term(1), term_view(80, 24, 100, 5));
    app.paste_to(term(1), "a\nb", PasteKind::Plain);
    click_button(&mut app, "Paste");
    assert!(!app.dialog.is_open());
    assert_eq!(
        app.take_sent(),
        [
            ClientMsg::ScrollToBottom { term: term(1) },
            paste(term(1), "a\nb")
        ]
    );
}

/// 80 KiB on 10 241 lines: over the default 64 KiB, so it asks even into a bracketed terminal.
pub(super) fn large_lines() -> String {
    "echo hi\n".repeat(10 * 1024)
}

/// The question for [`large_lines`] into a terminal with bracketed paste off.
pub(super) const LARGE_LINES_UNBRACKETED: &str = "Paste this text?\n10241 lines, and the program has not turned on \
     bracketed paste: each line may run as a command.\n80 KiB.";

#[test]
fn paste_checks_again_on_confirm() {
    let mut app = app();
    let mut v = term_view(80, 24, 100, 0);
    v.modes.bracketed_paste = true;
    app.add_term(term(1), v);
    let text = large_lines();
    app.paste_to(term(1), &text, PasteKind::Plain);
    assert_eq!(
        paste_dialog(&app).map(|d| d.3),
        Some("Paste this text?\n80 KiB.")
    );
    let preview = paste_dialog(&app).map(|d| d.4.to_owned());
    // The agent CLI exits and a shell without bracketed paste takes the terminal over.
    if let Some(v) = app.mirror.term_mut(term(1)) {
        v.modes.bracketed_paste = false;
    }
    click_button(&mut app, "Paste");
    assert_eq!(app.take_sent(), [], "a new reason: nothing sent");
    assert_eq!(
        paste_dialog(&app).map(|d| d.3),
        Some(LARGE_LINES_UNBRACKETED),
        "asks again, naming the lines"
    );
    assert_eq!(paste_dialog(&app).map(|d| d.4.to_owned()), preview);
    click_button(&mut app, "Paste");
    assert!(!app.dialog.is_open());
    assert_eq!(app.take_sent(), [paste(term(1), &text)]);
}

#[test]
fn cancel_and_escape_send_nothing() {
    let mut app = app();
    app.paste_to(term(1), "a\nb", PasteKind::Plain);
    click_button(&mut app, "Cancel");
    assert!(!app.dialog.is_open(), "Cancel");
    assert_eq!(app.take_sent(), [], "Cancel");

    let mut app = self::app();
    app.paste_to(term(1), "a\nb", PasteKind::Plain);
    app.show_dialog(AREA, 3, Vec::new());
    app.show_dialog(AREA, 1, vec![press(Key::Escape)]);
    assert!(!app.dialog.is_open(), "Escape");
    assert_eq!(app.take_sent(), [], "Escape");
}

#[test]
fn enter_does_not_confirm() {
    let mut app = app();
    app.paste_to(term(1), "a\nb", PasteKind::Plain);
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    assert_eq!(app.take_sent(), []);
    assert!(paste_dialog(&app).is_some(), "still open");
}

#[test]
fn first_tab_focuses_cancel() {
    for then in [Key::Space, Key::Enter] {
        let mut app = app();
        app.paste_to(term(1), "a\nb", PasteKind::Plain);
        app.show_dialog(AREA, 3, Vec::new());
        app.show_dialog(AREA, 1, vec![press(Key::Tab)]);
        app.show_dialog(AREA, 1, vec![press(then)]);
        assert_eq!(app.take_sent(), [], "{then:?}");
        assert!(!app.dialog.is_open(), "{then:?}: Cancel closed it");
    }
}

#[test]
fn bracketed_terminal_pastes_lines_at_once() {
    let mut app = app();
    let mut v = term_view(80, 24, 100, 0);
    v.modes.bracketed_paste = true;
    app.add_term(term(1), v);
    app.paste_to(term(1), "a\nb", PasteKind::Plain);
    assert!(!app.dialog.is_open());
    assert_eq!(app.take_sent(), [paste(term(1), "a\nb")]);
}

#[test]
fn unknown_terminal_counts_as_unbracketed() {
    let mut app = app();
    app.paste_to(term(9), "a\nb", PasteKind::Plain);
    assert_eq!(app.take_sent(), []);
    assert_eq!(paste_dialog(&app).map(|d| d.0), Some(term(9)));
}

#[test]
fn single_copied_line_is_trimmed() {
    let mut app = app();
    app.paste_to(term(1), "ls\n", PasteKind::Plain);
    assert!(!app.dialog.is_open());
    assert_eq!(app.take_sent(), [paste(term(1), "ls")]);
}

#[test]
fn paste_while_a_dialog_is_open_is_not_sent() {
    let mut app = app();
    assert!(app.open_dialog(Dialog::Confirm {
        text: "Detach?".into(),
        ok: "Detach",
        then: Confirmed::Send(vec![ClientMsg::Detach]),
    }));
    app.paste_to(term(1), "a\nb", PasteKind::Plain);
    assert_eq!(app.take_sent(), []);
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::Confirm { .. })));
    assert_eq!(
        app.notice.as_ref().map(|(t, _)| t.as_str()),
        Some("Not pasted: another dialog is open.")
    );
}

#[test]
fn a_paste_that_needs_no_question_is_sent_under_a_dialog() {
    let mut app = app();
    assert!(app.open_dialog(Dialog::About));
    app.paste_to(term(1), "ls", PasteKind::Plain);
    assert_eq!(app.take_sent(), [paste(term(1), "ls")]);
    assert!(app.notice.is_none());
}

#[test]
fn middle_click_multi_line_asks() {
    let mut app = app();
    let p = app.pane_rects(term(1)).0.center();
    app.press_button(p, PointerButton::Middle);
    // The press focuses the pane.
    app.take_sent();
    app.frame(FrameIn::new(vec![Event::MiddleClickPaste {
        pos: p,
        text: "a\nb".to_owned(),
    }]));
    assert_eq!(app.take_sent(), []);
    assert_eq!(
        paste_dialog(&app).map(|d| (d.0, d.1)),
        Some((term(1), PasteKind::Plain))
    );
}

#[test]
fn paste_raw_command_requests_the_clipboard_and_pastes_raw() {
    let mut app = app();
    app.run(Command::PasteRaw(term(1)));
    assert_eq!(
        app.selection.queued_paste(),
        Some((term(1), PasteKind::Raw))
    );
    app.frame(vec![Event::Paste("\x1b".into())]);
    assert_eq!(app.selection.queued_paste(), None);
    assert_eq!(app.take_sent(), []);
    assert_eq!(
        paste_dialog(&app).map(|(t, kind, text, ..)| (t, kind, text)),
        Some((term(1), PasteKind::Raw, "\x1b"))
    );
}

#[test]
fn paste_raw_command_with_the_search_bar_open_fills_the_query() {
    let mut app = app();
    app.mirror.focus(term(1));
    app.frame(Vec::new());
    app.open_search(term(1));
    assert!(app.mode.search().is_some());
    app.run(Command::PasteRaw(term(1)));
    app.frame(vec![Event::Paste("abc".into())]);
    assert_eq!(
        app.mode.search().map(crate::search::SearchBar::query),
        Some("abc")
    );
    assert_eq!(app.selection.queued_paste(), None);
    assert!(!app.dialog.is_open());
    // The bar searched (and asked for this frame's visible matches);
    // nothing was pasted to the terminal.
    assert!(app.take_sent().iter().all(|m| matches!(
        m,
        ClientMsg::Search { .. } | ClientMsg::SearchVisible { .. }
    )));
}

#[test]
fn paste_raw_command_with_select_mode_on_pastes_nothing() {
    let mut app = app();
    app.mirror.focus(term(1));
    app.frame(Vec::new());
    app.enter_select_mode(term(1));
    assert!(app.mode.select().is_some());
    app.run(Command::PasteRaw(term(1)));
    app.frame(vec![Event::Paste("abc".into())]);
    assert!(app.mode.select().is_some(), "the mode took the paste");
    assert_eq!(
        app.selection.queued_paste(),
        None,
        "the next paste is not raw"
    );
    assert!(!app.dialog.is_open());
    assert_eq!(app.take_sent(), []);
}

#[test]
fn raw_paste_sends_paste_raw_after_confirm() {
    let mut app = app();
    app.paste_to(term(1), "\x1b", PasteKind::Raw);
    assert_eq!(app.take_sent(), []);
    assert_eq!(
        paste_dialog(&app),
        Some((
            term(1),
            PasteKind::Raw,
            "\x1b",
            "Paste this text with its control characters?\n1 control character (ESC), sent as typed.",
            "^[",
        ))
    );
    click_button(&mut app, "Paste Raw");
    assert!(!app.dialog.is_open());
    assert_eq!(
        app.take_sent(),
        [ClientMsg::PasteRaw {
            term: term(1),
            text: wire("\x1b"),
        }]
    );
}

#[test]
fn a_raw_paste_keeps_its_line_break_and_without_one_is_sent_at_once() {
    let mut app = app();
    app.paste_to(term(1), "ls\n", PasteKind::Raw);
    // Paste Raw keeps the text as is: no trim, and a line break still asks.
    assert!(paste_dialog(&app).is_some());
    let mut app = self::app();
    app.paste_to(term(1), "ls", PasteKind::Raw);
    assert!(!app.dialog.is_open());
    assert_eq!(
        app.take_sent(),
        [ClientMsg::PasteRaw {
            term: term(1),
            text: wire("ls"),
        }]
    );
}
