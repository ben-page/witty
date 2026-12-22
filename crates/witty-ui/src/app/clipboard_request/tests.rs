use super::super::{
    ClientApp,
    paste_tests::click_button,
    test_support::{FrameIn, tabs, term, term_view},
};
use crate::test_events::press;
use egui::{Key, OutputCommand};
use witty_protocol::{ClientMsg, ServerMsg, WireText};

fn app() -> ClientApp {
    let mut a = ClientApp::for_test();
    a.show(tabs(&[(1, 1), (2, 2)], 0));
    a.add_term(term(1), term_view(80, 24, 0, 0));
    a.settle();
    a
}
fn question(n: u64, bytes: u32) -> ServerMsg {
    ServerMsg::ClipboardQuestion {
        term: term(n),
        request: 42,
        bytes,
    }
}
fn offer(id: u64, text: &str) -> ServerMsg {
    ServerMsg::ClipboardWrite {
        term: term(1),
        request: Some(id),
        text: WireText::cut(text),
    }
}
/// A write the settings allow without a question.
fn unasked(n: u64, text: &str) -> ServerMsg {
    ServerMsg::ClipboardWrite {
        term: term(n),
        request: None,
        text: WireText::cut(text),
    }
}
fn answer(allow: bool) -> ClientMsg {
    ClientMsg::ClipboardAnswer { request: 42, allow }
}
fn copies(a: &mut ClientApp, input: FrameIn) -> Vec<OutputCommand> {
    a.frame(input)
        .platform_output
        .commands
        .into_iter()
        .filter(|c| {
            matches!(
                c,
                OutputCommand::CopyText(_) | OutputCommand::TextSelectionSettled(_)
            )
        })
        .collect()
}

#[test]
fn terminal_must_wait_for_an_explicit_answer_and_the_matching_release() {
    for text in ["hi", ""] {
        let mut a = app();
        a.peer()
            .deliver(question(1, text.len().try_into().unwrap()));
        a.peer().deliver(offer(42, text));
        assert_eq!(copies(&mut a, FrameIn::new(vec![press(Key::Enter)])), []);
        assert!(a.dialog.is_open());
        assert_eq!(a.take_sent(), []);
        click_button(&mut a, "Allow once");
        assert_eq!(a.take_sent(), [answer(true)]);
        a.peer().deliver(offer(41, text));
        assert_eq!(copies(&mut a, FrameIn::idle()), []);
        a.peer().deliver(offer(42, text));
        a.peer().deliver(offer(42, text));
        assert_eq!(
            copies(&mut a, FrameIn::idle()),
            [OutputCommand::CopyText(text.into())]
        );
        assert!(!a.dialog.is_open());
    }
}
#[test]
fn hidden_terminal_timeout_focus_loss_or_deny_never_changes_the_clipboard() {
    for case in 0..4 {
        let mut a = app();
        a.peer().deliver(question(if case == 0 { 2 } else { 1 }, 2));
        a.frame(Vec::new());
        match case {
            0 => {}
            1 => {
                a.frame(FrameIn::idle().after(15.));
            }
            2 => {
                a.frame(FrameIn::idle().focused(false));
            }
            _ => click_button(&mut a, "Deny"),
        }
        assert!(!a.dialog.is_open());
        assert!(a.take_sent().contains(&answer(false)));
        a.peer().deliver(offer(42, "hi"));
        assert_eq!(copies(&mut a, FrameIn::idle()), []);
    }
}
#[test]
fn an_answer_in_flight_expires_with_focus() {
    let mut a = app();
    a.peer().deliver(question(1, 2));
    a.frame(Vec::new());
    click_button(&mut a, "Allow once");
    a.peer().deliver(offer(42, "hi"));
    assert_eq!(copies(&mut a, FrameIn::idle().focused(false)), []);
    assert!(!a.dialog.is_open());
}

#[test]
fn invalid_releases_and_oversized_questions_never_set_the_clipboard() {
    let mut a = app();
    a.peer().deliver(question(1, 1_048_577));
    a.frame(Vec::new());
    assert_eq!(a.take_sent(), [answer(false)]);
    assert!(!a.dialog.is_open());

    for invalid in ["\0x", "longer"] {
        let mut a = app();
        a.peer().deliver(question(1, 2));
        a.frame(Vec::new());
        click_button(&mut a, "Allow once");
        a.peer().deliver(offer(42, invalid));
        assert_eq!(copies(&mut a, FrameIn::idle()), []);
    }
}

#[test]
fn an_idle_dialog_keeps_its_deadline_and_never_blocks_the_next_question() {
    let mut a = app();
    a.peer().deliver(question(1, 1));
    a.frame(Vec::new());
    for _ in 0..7 {
        a.frame(FrameIn::idle());
    }
    let out = a.frame(FrameIn::idle());
    let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    assert!(delay <= std::time::Duration::from_secs(7), "{delay:?}");
    a.peer().deliver(ServerMsg::ClipboardQuestion {
        term: term(1),
        request: 43,
        bytes: 0,
    });
    a.frame(FrameIn::idle().after(7.1));
    assert_eq!(a.take_sent(), [answer(false)]);
    assert!(a.dialog.is_open());
}

#[test]
fn an_allowed_write_sets_the_clipboard_with_no_dialog() {
    for text in ["hi", ""] {
        let mut a = app();
        a.peer().deliver(unasked(1, text));
        assert_eq!(
            copies(&mut a, FrameIn::idle()),
            [OutputCommand::CopyText(text.into())]
        );
        assert!(!a.dialog.is_open());
        assert_eq!(a.take_sent(), []);
    }
}

#[test]
fn an_allowed_write_needs_the_focused_terminal_and_valid_text() {
    for (n, text, focused) in [(2, "hi", true), (1, "hi", false), (1, "\0x", true)] {
        let mut a = app();
        a.peer().deliver(unasked(n, text));
        assert_eq!(copies(&mut a, FrameIn::idle().focused(focused)), []);
    }
}

#[test]
fn an_allowed_write_does_not_answer_an_open_question() {
    let mut a = app();
    a.peer().deliver(question(1, 2));
    a.frame(Vec::new());
    a.peer().deliver(unasked(1, "hi"));
    assert_eq!(
        copies(&mut a, FrameIn::idle()),
        [OutputCommand::CopyText("hi".into())]
    );
    assert!(a.dialog.is_open());
    assert_eq!(a.take_sent(), []);
}
