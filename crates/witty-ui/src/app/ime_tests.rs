//! Input-method composition through the real `ClientApp` (see `test_support`):
//! commits, the keyboard moving, keys during a preedit, and the per-frame
//! glue (`ime_output`, the cursor reset, a resize). The `same_frame` tests
//! exercise event ordering across keys, pane menus and the palette.

mod same_frame;

use egui::{Event, Key, Modifiers};
use witty_protocol::{ClientMsg, KeyKind, OverviewRequest, Pos, SplitDir, TermUpdate, TerminalId};

use super::ClientApp;
use super::test_support::{CELL_PX, FrameIn, split, term, term_view, with_scratch};
use crate::ime::cursor_rect;
use crate::selection::Selection;
use crate::term_view::TermView;
use crate::test_events::{commit, key_event, preedit, primary, text};

/// An 80 × 24 screen with 100 lines of history, scrolled back `offset`
/// lines, the program's cursor at (3, 1).
fn screen(offset: u32) -> TermView {
    let mut v = term_view(80, 24, 100, offset);
    v.program_cursor.col = 3;
    v.program_cursor.row = 1;
    v.grid.cursor = v.program_cursor;
    v
}

/// Terminals 1 and 2 side by side, the keyboard on terminal 1. One frame
/// has run, so the terminal area holds egui's focus as in a drawn window.
fn app() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), screen(0));
    app.add_term(term(2), screen(0));
    app.mirror.focus(term(1));
    app.frame(Vec::new());
    app
}

fn row_text(app: &ClientApp, t: TerminalId, r: u16) -> String {
    let s: String = app
        .mirror
        .term(t)
        .expect("a screen")
        .grid
        .row(r)
        .iter()
        .map(|c| {
            if c.text.is_empty() {
                " "
            } else {
                c.text.as_str()
            }
        })
        .collect();
    s.trim_end().to_owned()
}

fn cursor_col(app: &ClientApp, t: TerminalId) -> u16 {
    app.mirror.term(t).expect("a screen").grid.cursor.col
}

/// The report of `t` gaining (`true`) or losing the keyboard's focus.
fn focus_report(t: u64, focused: bool) -> ClientMsg {
    ClientMsg::FocusReport {
        term: term(t),
        focused,
    }
}

fn is_key(m: &ClientMsg, to: TerminalId, kind: KeyKind) -> bool {
    matches!(m, ClientMsg::Key { term, event } if *term == to && event.kind == kind)
}

#[test]
fn commit_goes_to_the_key_target_as_text() {
    let mut app = app();
    app.mirror.focus(term(2));
    app.selection
        .set(Some(Selection::new(term(2), Pos::default())));
    app.frame(vec![preedit("ni")]);
    assert_eq!(row_text(&app, term(2), 1), "   ni");
    assert_eq!(
        row_text(&app, term(1), 1),
        "",
        "only the keyboard's terminal"
    );
    app.take_sent();
    app.frame(vec![commit("你好")]);
    assert_eq!(
        app.take_sent(),
        [ClientMsg::Text {
            term: term(2),
            text: witty_protocol::WireText::try_new("你好".to_owned()).expect("within the cap")
        }],
        "the commit is typed text; the server encodes it"
    );
    assert_eq!(row_text(&app, term(2), 1), "", "the preedit is gone");
    assert_eq!(cursor_col(&app, term(2)), 3);
    assert!(
        app.selection.current().is_none(),
        "typed input clears the selection"
    );
}

#[test]
fn commit_goes_to_the_scratch_terminal_when_it_has_the_keyboard() {
    let mut app = app();
    app.show(with_scratch(
        split(SplitDir::Right, term(1), term(2)),
        term(3),
    ));
    app.add_term(term(3), screen(0));
    app.scratch.has_keyboard = true;
    app.frame(vec![preedit("ni")]);
    assert_eq!(row_text(&app, term(3), 1), "   ni");
    assert_eq!(row_text(&app, term(1), 1), "");
    app.take_sent();
    app.frame(vec![commit("你")]);
    assert_eq!(
        app.take_sent(),
        [ClientMsg::Text {
            term: term(3),
            text: witty_protocol::WireText::try_new("你".to_owned()).expect("within the cap")
        }]
    );
}

#[test]
fn a_preedit_starting_scrolled_back_returns_to_the_live_screen() {
    let mut app = app();
    app.add_term(term(1), screen(5));
    app.take_sent();
    app.frame(vec![preedit("n")]);
    assert_eq!(
        app.take_sent(),
        [ClientMsg::ScrollToBottom { term: term(1) }]
    );
    // The next preedit of the composition asks for nothing more.
    app.frame(vec![preedit("ni")]);
    assert_eq!(app.take_sent(), []);
}

#[test]
fn a_click_in_another_pane_ends_the_composition() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    assert_eq!(row_text(&app, term(1), 1), "   ni");
    let (grid2, _) = app.pane_rects(term(2));
    // The frame of the click sends the interrupt.
    let at = grid2.center();
    let out = app
        .frame(vec![Event::PointerMoved(at), primary(at, true)])
        .platform_output
        .ime
        .expect("IME on in terminal 2");
    assert!(out.should_interrupt_composition, "the click's frame");
    let out = app
        .frame(vec![primary(at, false)])
        .platform_output
        .ime
        .expect("IME on in terminal 2");
    assert!(!out.should_interrupt_composition, "a frame later: dropped");
    assert_eq!(
        row_text(&app, term(1), 1),
        "",
        "the overlay left terminal 1"
    );
    assert_eq!(cursor_col(&app, term(1)), 3);
    // Keys reach the new terminal.
    app.take_sent();
    app.frame(vec![
        key_event(Key::A, true, false, Modifiers::NONE),
        text("a"),
    ]);
    let sent = app.take_sent();
    assert!(
        sent.iter().any(|m| is_key(m, term(2), KeyKind::Press)),
        "{sent:?}"
    );
}

#[test]
fn the_keyboard_moving_without_a_click_ends_the_composition() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    // The tab bar, a menu command or the server moves the keyboard.
    app.focus(term(2));
    let out = app
        .frame(Vec::new())
        .platform_output
        .ime
        .expect("IME on in terminal 2");
    assert!(out.should_interrupt_composition);
    assert_eq!(row_text(&app, term(1), 1), "");
    assert_eq!(row_text(&app, term(2), 1), "", "not carried to terminal 2");
    let (grid2, _) = app.pane_rects(term(2));
    assert_eq!(out.rect, grid2);
}

#[test]
fn a_commit_after_the_keyboard_moved_is_not_typed_elsewhere() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    // The keyboard moves between frames (a server message); the input
    // method's commit for the preedit shown in terminal 1 arrives before
    // the frame's end (not typed into terminal 2).
    app.focus(term(2));
    app.take_sent();
    let out = app
        .frame(vec![commit("你")])
        .platform_output
        .ime
        .expect("IME on");
    // The frame reports the keyboard's move; nothing is typed.
    assert_eq!(
        app.take_sent(),
        [focus_report(1, false), focus_report(2, true)]
    );
    assert!(out.should_interrupt_composition);
    assert_eq!(row_text(&app, term(1), 1), "");
}

#[test]
fn a_commit_batch_after_the_keyboard_moved_is_not_typed_elsewhere() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    app.focus(term(2));
    app.take_sent();
    // winit on Wayland ends a composition with an empty preedit, then the
    // commit, in one batch.
    let out = app
        .frame(vec![preedit(""), commit("你")])
        .platform_output
        .ime
        .expect("IME on");
    assert_eq!(
        app.take_sent(),
        [focus_report(1, false), focus_report(2, true)],
        "typed nowhere"
    );
    assert!(out.should_interrupt_composition);
    assert_eq!(row_text(&app, term(1), 1), "");
    assert_eq!(row_text(&app, term(2), 1), "");
}

#[test]
fn preedits_after_the_keyboard_moved_do_not_start_in_the_new_terminal() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    app.focus(term(2));
    let out = app
        .frame(vec![preedit("nih"), preedit("niha")])
        .platform_output
        .ime
        .expect("IME on");
    assert!(out.should_interrupt_composition);
    assert_eq!(row_text(&app, term(1), 1), "");
    assert_eq!(row_text(&app, term(2), 1), "", "no overlay in terminal 2");
    assert_eq!(cursor_col(&app, term(2)), 3);
    // Nothing is left showing to eat keys: a press reaches terminal 2.
    app.take_sent();
    app.frame(vec![
        key_event(Key::A, true, false, Modifiers::NONE),
        text("a"),
    ]);
    let sent = app.take_sent();
    assert!(
        sent.iter().any(|m| is_key(m, term(2), KeyKind::Press)),
        "{sent:?}"
    );
}

/// On X11 off and on again makes the input method forget the language chosen in it.
#[test]
fn a_window_that_loses_the_focus_leaves_the_input_method_on() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    let mut ime = |focused| {
        let out = app.frame(FrameIn::new(Vec::new()).focused(focused));
        let ime = out.platform_output.ime.expect("the input method is on");
        ime.should_interrupt_composition
    };
    assert!(ime(false), "the composition ends");
    assert!(!ime(false));
    assert!(!ime(true));

    // What took the keys meanwhile still turns it off.
    assert!(app.open_dialog(super::banner::restart_server_dialog()));
    for focused in [false, true] {
        let out = app.frame(FrameIn::new(Vec::new()).focused(focused));
        assert_eq!(out.platform_output.ime, None, "{focused}");
    }
}

#[test]
fn window_focus_loss_ends_the_composition() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    app.take_sent();
    app.frame(FrameIn::new(vec![commit("你")]).focused(false));
    assert_eq!(
        app.take_sent(),
        [
            ClientMsg::WindowFocused { focused: false },
            focus_report(1, false)
        ],
        "nothing typed"
    );
    assert_eq!(row_text(&app, term(1), 1), "", "overlay removed");
    assert_eq!(cursor_col(&app, term(1)), 3);
    // Focused again, keys pass: no preedit is left showing.
    app.frame(vec![
        key_event(Key::A, true, false, Modifiers::NONE),
        text("a"),
    ]);
    let sent = app.take_sent();
    assert!(
        sent.iter().any(|m| is_key(m, term(1), KeyKind::Press)),
        "{sent:?}"
    );
}

#[test]
fn keys_do_not_leak_during_a_preedit() {
    let mut app = app();
    // A press sent before the composition starts.
    app.frame(vec![
        key_event(Key::A, true, false, Modifiers::NONE),
        text("a"),
    ]);
    let sent = app.take_sent();
    assert!(
        sent.iter().any(|m| is_key(m, term(1), KeyKind::Press)),
        "{sent:?}"
    );
    app.frame(vec![preedit("ni")]);
    app.take_sent();
    // While the preedit shows: presses and text are the input method's; the
    // release of the press sent before still goes out.
    app.frame(vec![
        key_event(Key::A, false, false, Modifiers::NONE),
        key_event(Key::B, true, false, Modifiers::NONE),
        text("b"),
        key_event(Key::B, false, false, Modifiers::NONE),
    ]);
    let sent = app.take_sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(is_key(&sent[0], term(1), KeyKind::Release));
    // After the commit, keys pass again.
    app.frame(vec![commit("你")]);
    app.take_sent();
    app.frame(vec![
        key_event(Key::B, true, false, Modifiers::NONE),
        text("b"),
    ]);
    let sent = app.take_sent();
    assert!(
        sent.iter().any(|m| is_key(m, term(1), KeyKind::Press)),
        "{sent:?}"
    );
}

#[test]
fn no_menu_chord_while_a_preedit_shows() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    app.take_sent();
    // Ctrl+T and Alt+T: no menu opens; the input method has the keys.
    for mods in [Modifiers::CTRL, Modifiers::ALT] {
        app.frame(vec![
            key_event(Key::T, true, false, mods),
            text("t"),
            key_event(Key::T, false, false, mods),
        ]);
        assert!(app.mode.menu().is_none(), "{mods:?}");
        assert!(app.ime.showing(), "{mods:?}: the preedit stays");
    }
    // Nor does an Alt tap enter menu mode.
    app.frame(vec![
        key_event(Key::AltLeft, true, false, Modifiers::NONE),
        key_event(Key::AltLeft, false, false, Modifiers::ALT),
    ]);
    assert!(app.mode.menu().is_none(), "the Alt tap");
    let sent = app.take_sent();
    assert!(
        !sent.iter().any(|m| is_key(m, term(1), KeyKind::Press)),
        "{sent:?}"
    );
    // After the commit, Ctrl+T opens Tab again.
    app.frame(vec![commit("你")]);
    app.frame(vec![key_event(Key::T, true, false, Modifiers::CTRL)]);
    assert_eq!(
        app.mode.menu().map(|m| &m.mode),
        Some(&crate::menus::mode::MenuBarMode::Open(vec![3]))
    );
}

#[test]
fn ime_output_is_the_keyboard_terminals_cursor_cell() {
    let mut app = app();
    let out = app
        .frame(vec![preedit("ni")])
        .platform_output
        .ime
        .expect("IME on");
    let (grid, _) = app.pane_rects(term(1));
    assert_eq!(out.purpose, egui::IMEPurpose::Terminal);
    assert_eq!(out.rect, grid);
    // The caret: after "ni", two columns right of the program's cursor.
    assert_eq!(out.cursor_rect, cursor_rect(grid, CELL_PX, 1.0, 5, 1));
    assert!(!out.should_interrupt_composition);
}

#[test]
fn the_caret_survives_the_per_frame_cursor_reset() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    // `update_select_cursor` ran after the preedit was drawn: the drawn
    // cursor is still the caret, the program's is unchanged.
    assert_eq!(cursor_col(&app, term(1)), 5);
    assert_eq!(
        app.mirror
            .term(term(1))
            .expect("a screen")
            .program_cursor
            .col,
        3
    );
    app.frame(Vec::new());
    assert_eq!(cursor_col(&app, term(1)), 5, "and in the frames after");
    // Terminal 2 keeps the program's cursor.
    assert_eq!(cursor_col(&app, term(2)), 3);
}

#[test]
fn select_mode_entered_while_composing_shows_its_cursor_at_once() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    app.enter_select_mode(term(1));
    // Away from the program's cursor, so the two cannot be confused.
    let at = app.mirror.term(term(1)).expect("a screen").row_starts[3];
    match &mut app.mode {
        crate::key_mode::KeyMode::Select(m) => m.cursor = at,
        _ => panic!("select mode"),
    }
    // The frame ends the preedit (select mode takes the keyboard), which
    // puts the program's cursor back; select mode's cursor must follow it.
    app.frame(Vec::new());
    assert!(!app.mirror.term(term(1)).expect("a screen").has_preedit());
    assert_eq!(
        app.mirror.term(term(1)).expect("a screen").grid.cursor.row,
        3
    );
}

#[test]
fn a_preedit_is_drawn_again_after_a_resize() {
    let mut app = app();
    app.frame(vec![preedit("ni")]);
    let mut u = TermUpdate::default();
    u.cols = 100;
    u.rows = 30;
    u.full = true;
    u.cursor.col = 3;
    u.cursor.row = 1;
    app.mirror.term_mut(term(1)).expect("terminal 1").apply(&u);
    assert_eq!(
        row_text(&app, term(1), 1),
        "",
        "a new size drops the overlay"
    );
    app.frame(Vec::new());
    assert_eq!(
        row_text(&app, term(1), 1),
        "   ni",
        "drawn again on the new grid"
    );
    assert_eq!(cursor_col(&app, term(1)), 5);
}

#[test]
fn a_preedit_is_drawn_once_its_terminal_has_a_screen() {
    let mut app = app();
    app.mirror.remove_term(term(1));
    app.frame(vec![preedit("ni")]);
    app.add_term(term(1), screen(0));
    app.frame(Vec::new());
    assert_eq!(row_text(&app, term(1), 1), "   ni");
}

/// Turns on something that takes the keyboard from the terminal.
type TurnOn = fn(&mut ClientApp);

/// The search bar and the Overview's search box take text too: see
/// `ime_field_tests`.
#[test]
fn the_input_method_runs_only_when_a_terminal_or_a_field_owns_the_keys() {
    let cases: [(&str, TurnOn); 7] = [
        ("setting off", |a| a.settings.get_mut().keyboard.ime = false),
        ("menu mode", ClientApp::toggle_menu_mode),
        ("menu mode over the Overview", |a| {
            a.open_overview(OverviewRequest::Show);
            a.toggle_menu_mode();
        }),
        ("select mode", |a| a.enter_select_mode(term(1))),
        ("resize mode", ClientApp::toggle_resize_mode),
        ("dialog", |a| {
            assert!(a.open_dialog(super::banner::restart_server_dialog()));
        }),
        ("Overview, the keys in its list", |a| {
            a.open_overview(OverviewRequest::Show);
        }),
    ];
    for (why, turn_on) in cases {
        let mut app = app();
        app.frame(vec![preedit("ni")]);
        assert_eq!(row_text(&app, term(1), 1), "   ni", "{why}");
        turn_on(&mut app);
        assert_eq!(
            app.frame(Vec::new()).platform_output.ime,
            None,
            "{why}: IME off"
        );
        assert_eq!(row_text(&app, term(1), 1), "", "{why}: preedit gone");
        // What the platform still sends is neither shown nor typed.
        app.take_sent();
        app.frame(vec![preedit("ma"), commit("吗")]);
        assert_eq!(row_text(&app, term(1), 1), "", "{why}");
        assert!(
            !app.take_sent()
                .iter()
                .any(|m| matches!(m, ClientMsg::Text { .. })),
            "{why}"
        );
    }

    // A terminal owns the keys: a pane, or the scratch terminal.
    let mut app = app();
    assert!(
        app.frame(Vec::new()).platform_output.ime.is_some(),
        "a pane"
    );
    app.show(with_scratch(
        split(SplitDir::Right, term(1), term(2)),
        term(3),
    ));
    app.add_term(term(3), screen(0));
    assert!(app.scratch_has_keyboard());
    assert!(
        app.frame(Vec::new()).platform_output.ime.is_some(),
        "the scratch terminal"
    );
}

#[test]
fn the_input_method_is_off_with_no_terminal() {
    // With no workspace nobody owns the keys: the input method is off, so a
    // composition cannot start and its commit has nowhere to go.
    let mut bare = ClientApp::for_test();
    bare.frame(Vec::new());
    assert_eq!(bare.input_owner(), crate::key_mode::InputOwner::Nobody);
    assert_eq!(bare.frame(Vec::new()).platform_output.ime, None);
    // What the first frames sent (the window's focus, prefs and pace).
    bare.take_sent();
    bare.frame(vec![preedit("ni"), commit("你")]);
    assert_eq!(bare.take_sent(), []);

    // A preedit showing when the window loses its workspace (a reconnect's
    // `reset`) ends on the next frame; a commit after it types nothing. The
    // interrupt is taken that frame and not sent: IME is off, so there is no
    // output to carry it, and the platform's own input method is off.
    let mut live = app();
    live.frame(vec![preedit("ni")]);
    assert!(live.ime.showing());
    live.reconnect();
    assert_eq!(live.frame(Vec::new()).platform_output.ime, None);
    assert!(!live.ime.showing(), "the preedit ended");
    assert!(!live.ime.take_interrupt(), "taken by that frame, once");
    live.take_sent();
    live.frame(vec![commit("你")]);
    assert!(
        !live
            .take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Text { .. })),
        "a commit after the reset"
    );
}
