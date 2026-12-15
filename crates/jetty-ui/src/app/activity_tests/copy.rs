//! The Copy command (the Copy binding, Ctrl+Shift+C by default) with an
//! activity output's selection, through the real window (#537): it copies the
//! output's text, as egui's own copy does, and asks the server for nothing.
//! The terminal's selection is copied when no output has one, or when select
//! mode or Select All made it after the output's. Ctrl+C is left as it was:
//! it copies the output's selection and still reaches the terminal.

use egui::{Event, FullOutput, Key, Modifiers, OutputCommand};
use jetty_protocol::{ClientMsg, KeyCode, KeyKind, TerminalId};

use super::selection::{big_frame, copy, selected_activity_output, shown_output};
use crate::app::ClientApp;
use crate::app::test_support::term;
use crate::command::Command;
use crate::test_events::{press_with, release};

/// The texts `outs` copied to the clipboard, in order.
fn copied<'a>(outs: impl IntoIterator<Item = &'a FullOutput>) -> Vec<String> {
    outs.into_iter()
        .flat_map(|o| &o.platform_output.commands)
        .filter_map(|c| match c {
            OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// The terminals `sent` asks for a selection's text (`SelectRange`).
fn selects(sent: &[ClientMsg]) -> Vec<TerminalId> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::SelectRange { term, .. } => Some(*term),
            _ => None,
        })
        .collect()
}

/// Runs the Copy command, then a frame: what it copied, and what the window
/// sent.
fn run_copy(app: &mut ClientApp) -> (Vec<String>, Vec<ClientMsg>) {
    app.take_sent();
    app.run(Command::Copy);
    let out = big_frame(app, Vec::new());
    (copied([&out]), app.take_sent())
}

/// Ctrl, with Shift if `shift`, as egui-winit gives them on Linux.
fn ctrl(shift: bool) -> Modifiers {
    Modifiers {
        ctrl: true,
        shift,
        command: true,
        ..Modifiers::NONE
    }
}

/// C pressed with `mods` (and `extra` in the same frame), then released: what
/// the two frames copied, and what the window sent.
fn chord_c(app: &mut ClientApp, mods: Modifiers, extra: &[Event]) -> (Vec<String>, Vec<ClientMsg>) {
    app.take_sent();
    let mut events = vec![press_with(Key::C, mods)];
    events.extend_from_slice(extra);
    let down = big_frame(app, events);
    let up = big_frame(app, vec![release(Key::C, mods)]);
    (copied([&down, &up]), app.take_sent())
}

#[test]
fn the_copy_command_copies_an_activity_selection() {
    let mut app = selected_activity_output();
    let want = copy(&mut app).expect("egui's copy copies the selection");
    assert!(!want.is_empty(), "a selection to copy");
    assert_eq!(app.selection.current(), None, "no terminal selection");

    let (got, sent) = run_copy(&mut app);
    assert_eq!(got, std::slice::from_ref(&want), "the output's text");
    assert_eq!(selects(&sent), [], "the server is asked for nothing");

    // The binding: Ctrl+Shift+C, which carries no egui copy event.
    let mut app = selected_activity_output();
    let (got, sent) = chord_c(&mut app, ctrl(true), &[]);
    assert_eq!(got, [want], "Ctrl+Shift+C copies it");
    assert_eq!(sent, [], "nothing reaches the server");
}

#[test]
fn an_activity_selection_alone_enables_copy() {
    let (app, _) = shown_output();
    assert!(!app.window_facts().has_selection, "nothing selected yet");
    let app = selected_activity_output();
    assert_eq!(app.selection.current(), None, "no terminal selection");
    assert!(app.window_facts().has_selection, "the output's counts");
}

#[test]
fn a_terminal_selection_made_before_the_activity_one_yields_to_it() {
    let (mut app, shown) = shown_output();
    app.select_all(term(2));
    let (from, to) = super::selection::drag_ends(shown);
    big_frame(
        &mut app,
        vec![
            Event::PointerMoved(from),
            crate::test_events::primary(from, true),
        ],
    );
    big_frame(&mut app, vec![Event::PointerMoved(to)]);
    big_frame(&mut app, vec![crate::test_events::primary(to, false)]);
    assert!(app.selection.is_some(), "the terminal's selection is kept");
    let (got, sent) = run_copy(&mut app);
    assert_eq!(got, ["ok: 3 "], "the later, the output's");
    assert_eq!(selects(&sent), [], "the terminal's is not asked for");
}

#[test]
fn select_mode_ends_an_activity_selection_and_copies_its_own() {
    let mut app = selected_activity_output();
    // Select mode lives in the terminal with the keyboard: terminal 1.
    app.enter_select_mode(term(1));
    assert!(app.select_mode_in(term(1)), "select mode is on");
    assert!(
        !app.activity_outputs.has_selection(),
        "select mode ended it"
    );
    let shift = Modifiers::SHIFT;
    big_frame(
        &mut app,
        vec![
            press_with(Key::ArrowDown, shift),
            release(Key::ArrowDown, shift),
        ],
    );
    assert!(app.selection.is_some(), "select mode's selection");
    let (got, sent) = run_copy(&mut app);
    assert_eq!(got, [] as [String; 0], "no output's text");
    assert_eq!(
        selects(&sent),
        [term(1)],
        "select mode's selection is asked for"
    );
}

#[test]
fn select_all_ends_an_activity_selection_and_copies_its_own() {
    let mut app = selected_activity_output();
    app.select_all(term(2));
    assert!(!app.activity_outputs.has_selection(), "Select All ended it");
    let (got, sent) = run_copy(&mut app);
    assert_eq!(got, [] as [String; 0], "no output's text");
    assert_eq!(
        selects(&sent),
        [term(2)],
        "Select All's selection is asked for"
    );
}

#[test]
fn an_output_fetched_again_and_not_yet_drawn_copies_nothing() {
    let mut app = selected_activity_output();
    // The entry changes, so its output is asked for again, and the new
    // answer arrives before a frame draws it.
    let mut e = jetty_protocol::ActivityEntryView::default();
    e.id = 1;
    e.command = jetty_protocol::WireText::cut("cargo test 1");
    e.state = jetty_protocol::EntryStateView::Passed;
    e.output_bytes = 99;
    app.deliver(jetty_protocol::ServerMsg::Activity {
        term: term(1),
        reset: false,
        entries: jetty_protocol::WireVec::cut(vec![e]),
    });
    app.deliver(jetty_protocol::ServerMsg::ActivityOutput {
        term: term(1),
        entry: 1,
        text: jetty_protocol::WireText::cut("zzzzzzzzzzzz"),
        truncated: false,
    });
    let (got, _) = run_copy(&mut app);
    assert_eq!(
        got,
        [] as [String; 0],
        "the old range is not the new text's"
    );
}

#[test]
fn a_collapsed_rows_selection_copies_nothing() {
    let mut app = selected_activity_output();
    let panel = app.mirror.activity_panel_mut(term(1)).expect("a panel");
    assert_eq!(panel.toggle(1), None, "collapsed");
    assert!(
        app.activity_outputs.has_selection(),
        "held until the next frame"
    );
    let (got, sent) = run_copy(&mut app);
    assert_eq!(got, [] as [String; 0], "the output is gone");
    assert_eq!(selects(&sent), [], "no terminal selection either");
}

#[test]
fn the_copy_command_with_nothing_selected_copies_nothing() {
    let (mut app, _) = shown_output();
    let (got, sent) = run_copy(&mut app);
    assert_eq!(got, [] as [String; 0]);
    assert_eq!(sent, []);
}

#[test]
fn ctrl_c_with_an_activity_selection_copies_it_and_still_reaches_the_terminal() {
    let mut app = selected_activity_output();
    // egui-winit gives Ctrl+C a copy event as well as the key.
    let (got, sent) = chord_c(&mut app, ctrl(false), &[Event::Copy]);
    assert_eq!(got, ["ok: 3 "], "copied once");
    let keys: Vec<_> = sent
        .iter()
        .map(|m| match m {
            ClientMsg::Key { term, event } => Some((*term, event.key, event.mods, event.kind)),
            _ => None,
        })
        .collect();
    let c = KeyCode::Char('c');
    assert_eq!(
        keys,
        [
            Some((term(1), c, 4, KeyKind::Press)),
            Some((term(1), c, 4, KeyKind::Release)),
        ],
        "the key reaches the focused terminal: {sent:?}"
    );
    assert!(app.activity_outputs.has_selection(), "the selection stays");
}
