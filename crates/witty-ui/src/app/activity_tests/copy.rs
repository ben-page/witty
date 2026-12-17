//! The Copy command (the Copy binding, Ctrl+Shift+C by default) with an
//! activity output's selection, through the real window (#537): it copies the
//! output's text, and asks the server for nothing.
//! The terminal's selection is copied when no output has one, or when select
//! mode or Select All made it after the output's. Ctrl+C is the program's, as
//! in the panes: only the Copy binding and the Copy entries copy (#663).

use egui::{Event, FullOutput, Key, Modifiers, OutputCommand};
use witty_config::Action;
use witty_protocol::{ClientMsg, KeyCode, KeyKind, TerminalId};

use super::selection::{big_frame, selected_activity_output, shown_output};
use crate::app::test_support::term;
use crate::app::{ClientApp, Dialog};
use crate::command::Command;
use crate::key_mode::InputOwner;
use crate::test_events::{press_with, release};

/// The texts `outs` copied to the clipboard, in order.
pub(super) fn copied<'a>(outs: impl IntoIterator<Item = &'a FullOutput>) -> Vec<String> {
    outs.into_iter()
        .flat_map(|o| &o.platform_output.commands)
        .filter_map(|c| match c {
            OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// The terminals `sent` asks for a selection's text (`SelectRange`).
pub(super) fn selects(sent: &[ClientMsg]) -> Vec<TerminalId> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::SelectRange { term, .. } => Some(*term),
            _ => None,
        })
        .collect()
}

/// Runs the Copy command, then a frame: what it copied, and what the window
/// sent.
pub(super) fn run_copy(app: &mut ClientApp) -> (Vec<String>, Vec<ClientMsg>) {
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
    assert_eq!(app.selection.current(), None, "no terminal selection");
    let (got, sent) = run_copy(&mut app);
    assert_eq!(got, ["ok: 3 "], "the output's text");
    assert_eq!(selects(&sent), [], "the server is asked for nothing");

    // The binding: Ctrl+Shift+C.
    let mut app = selected_activity_output();
    let (got, sent) = chord_c(&mut app, ctrl(true), &[]);
    assert_eq!(got, ["ok: 3 "], "Ctrl+Shift+C copies it");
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
    let mut e = witty_protocol::ActivityEntryView::default();
    e.id = 1;
    e.command = witty_protocol::WireText::cut("cargo test 1");
    e.state = witty_protocol::EntryStateView::Passed;
    e.output_bytes = 99;
    app.deliver(witty_protocol::ServerMsg::Activity {
        term: term(1),
        reset: false,
        entries: witty_protocol::WireVec::cut(vec![e]),
    });
    app.deliver(witty_protocol::ServerMsg::ActivityOutput {
        term: term(1),
        entry: 1,
        text: witty_protocol::WireText::cut("zzzzzzzzzzzz"),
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

/// The keys `sent` gives terminals: the terminal, key, modifiers and kind.
fn keys(sent: &[ClientMsg]) -> Vec<(TerminalId, KeyCode, u8, KeyKind)> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Key { term, event } => Some((*term, event.key, event.mods, event.kind)),
            _ => None,
        })
        .collect()
}

/// `app` with Copy bound to `chord` alone.
fn bind_copy(app: &mut ClientApp, chord: &str) {
    app.bindings.retain(|(_, a)| *a != Action::Copy);
    let chord = witty_config::parse_chord(chord).expect("a chord");
    app.bindings.push((chord, Action::Copy));
}

#[test]
fn ctrl_c_with_an_activity_selection_goes_to_the_terminal_only() {
    // The window turns egui's clipboard shortcuts off, so the platform sends
    // the key alone; a copy event beside it changes nothing either.
    for extra in [&[][..], &[Event::Copy], &[Event::Cut]] {
        let mut app = selected_activity_output();
        let (got, sent) = chord_c(&mut app, ctrl(false), extra);
        assert_eq!(got, [] as [String; 0], "{extra:?}: nothing is copied");
        let c = KeyCode::Char('c');
        assert_eq!(
            keys(&sent),
            [
                (term(1), c, 4, KeyKind::Press),
                (term(1), c, 4, KeyKind::Release),
            ],
            "{extra:?}: the key reaches the focused terminal: {sent:?}"
        );
        assert!(app.activity_outputs.has_selection(), "the selection stays");
    }
}

#[test]
fn ctrl_c_in_the_search_bar_copies_no_activity_selection() {
    let mut app = selected_activity_output();
    app.run(Command::Find(term(1)));
    assert_eq!(app.input_owner(), InputOwner::Mode, "the bar has the keys");
    let (got, sent) = chord_c(&mut app, ctrl(false), &[Event::Copy]);
    assert_eq!(got, [] as [String; 0], "nothing is copied");
    assert_eq!(keys(&sent), [], "no terminal has the keyboard");
    assert!(app.activity_outputs.has_selection(), "the selection stays");
    // The bar's own Copy chord is the binding.
    let (got, sent) = chord_c(&mut app, ctrl(true), &[]);
    assert_eq!(got, ["ok: 3 "], "Ctrl+Shift+C copies it");
    assert_eq!(keys(&sent), []);
}

#[test]
fn a_copy_binding_on_ctrl_c_copies_an_activity_selection_once() {
    let mut app = selected_activity_output();
    bind_copy(&mut app, "ctrl+c");
    let (got, sent) = chord_c(&mut app, ctrl(false), &[Event::Copy]);
    assert_eq!(got, ["ok: 3 "], "the binding copies it, once");
    assert_eq!(sent, [], "the shortcut's key reaches no terminal");
    assert!(app.activity_outputs.has_selection(), "the selection stays");
}

#[test]
fn the_palettes_copy_copies_an_activity_selection() {
    let mut app = selected_activity_output();
    app.run(Command::OpenPalette);
    let Some(Dialog::Palette(p)) = app.dialog.as_mut() else {
        panic!("the palette is open");
    };
    p.set_query("copy", |_| true);
    let row = p.chosen().expect("a match");
    assert_eq!(row.label, "Copy", "the first match");
    let picked = big_frame(&mut app, vec![press_with(Key::Enter, Modifiers::NONE)]);
    assert!(!app.dialog.is_open(), "the palette closed");
    let next = big_frame(&mut app, Vec::new());
    assert_eq!(copied([&picked, &next]), ["ok: 3 "]);
    assert!(app.activity_outputs.has_selection(), "the selection stays");
}

#[test]
fn menu_modes_copy_copies_an_activity_selection() {
    let mut app = selected_activity_output();
    app.take_sent();
    app.toggle_menu_mode();
    let outs = [Key::E, Key::C].map(|key| big_frame(&mut app, crate::test_events::tap(key)));
    assert_eq!(app.mode.menu(), None, "the entry ran");
    assert_eq!(copied(&outs), ["ok: 3 "]);
    assert_eq!(keys(&app.take_sent()), [], "menu mode took the keys");
    assert!(app.activity_outputs.has_selection(), "the selection stays");
}
