//! Typing into the Overview's focused preview returns the window's own
//! scrolled-back view of the terminal to the live screen, as typing in its
//! pane does (#485), through the real `ClientApp`: a key that types, text,
//! an input method's commit, a preedit starting and a paste. Only a terminal
//! of the window's own workspace: another window's is never scrolled from a
//! preview (the server refuses it). The preview's own keys type nothing and
//! scroll nothing. The child `releases` checks key and focus changes as a
//! preview stops being shown.

use egui::{Key, Modifiers};
use witty_protocol::{ClientMsg, KeyKind, OverviewRequest, Pos, SplitDir, TerminalId, WireText};

use super::ClientApp;
use super::overview_tests::{move_keyboard, previewing_nine, select_term, witty_view};
use super::test_support::{FrameIn, split, term, term_view};
use crate::overview::KeyboardAt;
use crate::selection::Selection;
use crate::test_events::{commit, preedit, press, press_with, text};

/// Terminals 1 and 2 side by side, the keyboard on terminal 1's pane;
/// terminal 2 scrolled back `offset` lines. The Overview open previewing 2,
/// the keys in the preview. A scroll for 2 is the preview's: the pane's
/// keys would go to 1.
fn previewing_two(offset: u32) -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 100, 0));
    app.add_term(term(2), term_view(80, 24, 100, offset));
    app.mirror.focus(term(1));
    app.open_overview(OverviewRequest::Show);
    let view = witty_view(&app);
    app.overview_view(view);
    app.refresh_overview();
    for _ in 0..2 {
        app.frame(FrameIn::idle().after(0.1));
    }
    select_term(&mut app, term(2));
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent();
    app
}

/// What `sent` asked of terminals as input: scrolls, key presses, text and
/// pastes, in order (focus, size and seen messages left out).
fn input(sent: Vec<ClientMsg>) -> Vec<ClientMsg> {
    sent.into_iter()
        .filter(|m| match m {
            ClientMsg::Key { event, .. } => event.kind != KeyKind::Release,
            ClientMsg::Scroll { .. }
            | ClientMsg::ScrollToBottom { .. }
            | ClientMsg::Text { .. }
            | ClientMsg::Paste { .. } => true,
            _ => false,
        })
        .collect()
}

/// The terminals `sent` scrolled.
fn scrolled(sent: &[ClientMsg]) -> Vec<TerminalId> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Scroll { term, .. } | ClientMsg::ScrollToBottom { term } => Some(*term),
            _ => None,
        })
        .collect()
}

fn to_live(t: TerminalId) -> ClientMsg {
    ClientMsg::ScrollToBottom { term: t }
}

fn text_msg(t: TerminalId, s: &str) -> ClientMsg {
    ClientMsg::Text {
        term: t,
        text: WireText::try_new(s.to_owned()).expect("within the cap"),
    }
}

/// The terminal a key press in `msg` reached, with its text.
fn key_text(msg: &ClientMsg) -> Option<(TerminalId, &str)> {
    match msg {
        ClientMsg::Key { term, event } if event.kind == KeyKind::Press => {
            Some((*term, event.text.as_str()))
        }
        _ => None,
    }
}

#[test]
fn a_typed_character_returns_a_scrolled_back_preview_to_live_first() {
    let mut app = previewing_two(5);
    app.frame(vec![press(Key::B), text("b")]);
    let sent = input(app.take_sent());
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], to_live(term(2)), "{sent:?}");
    assert_eq!(key_text(&sent[1]), Some((term(2), "b")), "{sent:?}");
    // Text with no key behind it (a compose result) does the same.
    let mut app = previewing_two(5);
    app.frame(vec![text("é")]);
    assert_eq!(
        input(app.take_sent()),
        [to_live(term(2)), text_msg(term(2), "é")]
    );
}

#[test]
fn an_input_methods_commit_and_preedit_return_a_scrolled_back_preview_to_live() {
    // A commit with no preedit before it (the platform's batch).
    let mut app = previewing_two(5);
    app.frame(vec![commit("你")]);
    assert_eq!(
        input(app.take_sent()),
        [to_live(term(2)), text_msg(term(2), "你")]
    );
    // A preedit starting scrolls at once; the composition asks nothing more.
    let mut app = previewing_two(5);
    app.frame(vec![preedit("n")]);
    assert_eq!(input(app.take_sent()), [to_live(term(2))]);
    app.frame(vec![preedit("ni")]);
    assert_eq!(input(app.take_sent()), []);
}

#[test]
fn a_paste_returns_a_scrolled_back_preview_to_live_first() {
    let mut app = previewing_two(5);
    app.frame(
        FrameIn::new(vec![press_with(Key::V, Modifiers::CTRL | Modifiers::SHIFT)]).after(0.1),
    );
    assert_eq!(scrolled(&app.take_sent()), [], "asking for the clipboard");
    app.frame(FrameIn::new(vec![egui::Event::Paste("x".to_owned())]).after(0.1));
    let sent = input(app.take_sent());
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0], to_live(term(2)));
    assert!(
        matches!(&sent[1], ClientMsg::Paste { term: t, text } if *t == term(2) && text.as_str() == "x"),
        "{sent:?}"
    );
}

#[test]
fn typing_into_a_preview_on_the_live_screen_sends_no_scroll() {
    let mut app = previewing_two(0);
    app.frame(vec![press(Key::B), text("b"), commit("你")]);
    let sent = app.take_sent();
    assert_eq!(scrolled(&sent), [], "{sent:?}");
    assert_eq!(input(sent).len(), 2, "the key and the commit still go");
    app.frame(vec![preedit("n")]);
    assert_eq!(scrolled(&app.take_sent()), []);
}

#[test]
fn typing_into_another_windows_terminal_never_scrolls_it() {
    // Streamed: the window has no copy of terminal 9. And with a copy of 9
    // left from before it left this workspace, scrolled back: stale, not the
    // window's to scroll.
    for stale_copy in [false, true] {
        let mut app = previewing_nine(false, stale_copy, true);
        if let Some(v) = app.mirror.term_mut(term(9)) {
            v.history = 100;
            v.viewport_offset = 5;
        }
        for _ in 0..2 {
            app.frame(FrameIn::idle().after(0.1));
        }
        move_keyboard(&mut app, KeyboardAt::Preview);
        app.take_sent();
        app.frame(vec![press(Key::B), text("b")]);
        app.frame(vec![commit("你")]);
        app.frame(vec![preedit("n")]);
        let sent = app.take_sent();
        assert_eq!(scrolled(&sent), [], "stale copy {stale_copy}: {sent:?}");
        let sent = input(sent);
        let keys: Vec<_> = sent.iter().filter_map(key_text).collect();
        assert_eq!(keys, [(term(9), "b")], "stale copy {stale_copy}");
    }
}

#[test]
fn the_previews_own_keys_scroll_nothing() {
    let mut app = previewing_two(5);
    // Ctrl+Tab moves the keys on to the list: it reaches no terminal.
    app.frame(FrameIn::new(vec![press_with(Key::Tab, Modifiers::CTRL)]).after(0.1));
    assert_ne!(
        app.overview.as_ref().expect("open").keyboard(),
        KeyboardAt::Preview
    );
    assert_eq!(input(app.take_sent()), []);
    // Paste's chord only asks for the clipboard.
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.take_sent();
    app.frame(
        FrameIn::new(vec![press_with(Key::V, Modifiers::CTRL | Modifiers::SHIFT)]).after(0.1),
    );
    assert_eq!(input(app.take_sent()), []);
}

#[test]
fn typing_into_a_preview_drops_a_selection_only_in_its_terminal() {
    let mut app = previewing_two(0);
    app.selection
        .set(Some(Selection::new(term(1), Pos::default())));
    app.frame(vec![press(Key::B), text("b")]);
    assert!(
        app.selection.current().is_some_and(|s| s.term == term(1)),
        "a selection in another terminal stays"
    );
    app.selection
        .set(Some(Selection::new(term(2), Pos::default())));
    app.frame(vec![press(Key::B), text("b")]);
    assert!(
        app.selection.current().is_none(),
        "the typed terminal's goes"
    );
}

mod releases;
