use super::super::dialog::quit_all_dialog;
use super::super::held_dialog::held_dialog;
use super::super::test_support::FrameIn;
use super::*;
use crate::app::test_support::{AREA, button, split, term, term_view, text};
use crate::reopen::{Reopen, reopen_request, rerun_choice};
use crate::test_events::{click_at, commit, key_event, preedit, press, press_with, tap};
use crate::workspaces::rename_message;
use egui::{Event, Key};
use std::collections::HashSet;
use std::sync::Arc;
use witty_protocol::{
    ClientMsg, CloseTarget, LaunchSpec, ServerMsg, SessionId, SessionView, TerminalId,
    WorkspaceView,
};
use witty_protocol::{LayoutNode, SplitDir, TerminalView, WireName};

/// The Reopen dialog for `s`, as the app opens it.
fn rerun_dialog(
    s: &SessionView,
    command: &str,
    launch: Option<LaunchSpec>,
    missing: Option<String>,
) -> Dialog {
    crate::reopen::rerun_dialog(s, command, launch, missing, None).into()
}

/// `ws` with `held` as the commands its terminals hold.
fn holding(mut ws: WorkspaceView, held: &[(TerminalId, &str)]) -> WorkspaceView {
    ws.tabs[0].title = witty_protocol::WireName::cut("web");
    ws.terminals = witty_protocol::WireVec::cut(
        held.iter()
            .map(|(t, c)| {
                let mut v = TerminalView::default();
                v.id = *t;
                v.held_command = Some(witty_protocol::WireText::cut(*c));
                v
            })
            .collect(),
    );
    ws
}

fn idle(_: TerminalId) -> bool {
    false
}

#[allow(clippy::needless_pass_by_value)] // takes `held_dialog`'s result as it comes
fn held_term(d: Option<Dialog>) -> Option<TerminalId> {
    match d.as_ref() {
        Some(Dialog::Held { term, .. }) => Some(*term),
        _ => None,
    }
}

#[test]
fn the_held_prompt_asks_for_the_focused_terminal_first_and_once() {
    let ws = holding(
        split(SplitDir::Right, term(1), term(2)),
        &[(term(1), "npm run dev"), (term(2), "make watch")],
    );
    let mut asked = HashSet::new();
    assert_eq!(
        held_term(held_dialog(&ws, Some(term(2)), &asked, &idle)),
        Some(term(2))
    );
    assert_eq!(
        held_term(held_dialog(&ws, None, &asked, &idle)),
        Some(term(1))
    );
    asked.insert(term(2));
    assert_eq!(
        held_term(held_dialog(&ws, Some(term(2)), &asked, &idle)),
        Some(term(1))
    );
    asked.insert(term(1));
    assert_eq!(
        held_term(held_dialog(&ws, Some(term(2)), &asked, &idle)),
        None
    );
    // A terminal running a program waits until it is idle.
    let two_busy = |t: TerminalId| t == term(2);
    assert_eq!(
        held_term(held_dialog(&ws, Some(term(2)), &HashSet::new(), &two_busy)),
        Some(term(1))
    );
    let Some(Dialog::Held { command, label, .. }) =
        held_dialog(&ws, Some(term(1)), &HashSet::new(), &idle)
    else {
        panic!("a held dialog");
    };
    assert_eq!(command, "npm run dev");
    assert!(label.contains("“web”"), "{label}");
}

#[test]
fn only_the_active_tab_and_a_held_command_are_asked_about() {
    let plain = holding(split(SplitDir::Right, term(1), term(2)), &[]);
    assert!(held_dialog(&plain, None, &HashSet::new(), &idle).is_none());
    let mut background = holding(
        split(SplitDir::Right, term(1), term(2)),
        &[(term(3), "make")],
    );
    let mut tab = background.tabs[0].clone();
    tab.layout_mut().expect("terminal tab").nodes = [LayoutNode::Leaf(term(3))].into();
    background.tabs.try_push(tab).expect("within the cap");
    assert!(held_dialog(&background, None, &HashSet::new(), &idle).is_none());
    background.active_tab = 1;
    assert_eq!(
        held_term(held_dialog(&background, None, &HashSet::new(), &idle)),
        Some(term(3))
    );
}

#[test]
fn a_window_showing_a_held_command_asks_and_sends_the_answer() {
    for (label, run) in [("Run", true), ("Don't Run", false)] {
        let mut app = ClientApp::for_test();
        app.settle();
        app.show(holding(
            split(SplitDir::Right, term(1), term(2)),
            &[(term(1), "npm run dev")],
        ));
        let out = app.show_dialog(AREA, 8, Vec::new());
        assert!(
            matches!(app.dialog.as_ref(), Some(Dialog::Held { .. })),
            "{label}"
        );
        app.click_dialog(button(&out, label).center());
        assert!(!app.dialog.is_open(), "{label}");
        assert!(
            app.take_sent()
                .contains(&ClientMsg::AnswerHeld { term: term(1), run }),
            "{label}"
        );
        // Don't Run is asked once in this window, even while the view still shows it held. After Run, a view
        // that still holds it (a program started meanwhile) asks again once the terminal is idle.
        app.mirror.set_busy(term(1), run);
        app.show_dialog(AREA, 2, Vec::new());
        assert!(!app.dialog.is_open(), "{label}");
        app.mirror.set_busy(term(1), false);
        app.show_dialog(AREA, 2, Vec::new());
        assert_eq!(app.dialog.is_open(), run, "{label}");
    }
}

#[test]
fn the_held_prompt_takes_no_answer_until_it_arms() {
    let escape = || press(Key::Escape);
    let mut app = ClientApp::for_test();
    app.settle();
    app.show(holding(
        split(SplitDir::Right, term(1), term(2)),
        &[(term(1), "npm run dev")],
    ));
    // Witty opened it, not the user: typing that was meant for the terminal must not answer it.
    let t0 = app.ctx.input(|i| i.time);
    app.frame(FrameIn::idle().at(t0 + 0.05));
    app.frame(FrameIn::new(vec![escape()]).at(t0 + 0.1));
    assert!(
        matches!(app.dialog.as_ref(), Some(Dialog::Held { .. })),
        "unarmed"
    );
    app.show_dialog(AREA, 2, vec![escape()]);
    assert!(!app.dialog.is_open(), "armed: Escape cancels");
}

#[test]
fn the_held_prompts_first_tab_lands_on_cancel() {
    // Don't Run drops the command, so Cancel (which leaves it held) is
    // the safe button: Tab then Space answers nothing.
    let tab = press;
    let mut app = ClientApp::for_test();
    app.settle();
    app.show(holding(
        split(SplitDir::Right, term(1), term(2)),
        &[(term(1), "npm run dev")],
    ));
    // Each frame a second after the last: armed by the second.
    app.show_dialog(AREA, 3, Vec::new());
    // The frames report the keyboard's terminal and send the panes' sizes.
    app.take_sent();
    app.show_dialog(AREA, 1, vec![tab(egui::Key::Tab)]);
    app.show_dialog(AREA, 1, vec![tab(egui::Key::Space)]);
    assert_eq!(app.take_sent(), Vec::new());
    assert!(!app.dialog.is_open(), "Cancel closed it");
}

#[test]
fn cancel_leaves_the_command_held_unanswered() {
    let mut app = ClientApp::for_test();
    app.settle();
    app.show(holding(
        split(SplitDir::Right, term(1), term(2)),
        &[(term(1), "npm run dev")],
    ));
    let out = app.show_dialog(AREA, 8, Vec::new());
    app.click_dialog(button(&out, "Cancel").center());
    assert!(!app.dialog.is_open());
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::AnswerHeld { .. }))
    );
}

/// Terminals 1 and 2 with screens, the keyboard in terminal 1, terminal 2 holding a command and still busy.
fn holding_while_busy() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(holding(
        split(SplitDir::Right, term(1), term(2)),
        &[(term(2), "make watch")],
    ));
    app.mirror.set_busy(term(2), true);
    for t in [1, 2] {
        app.add_term(term(t), term_view(80, 24, 0, 0));
    }
    app.mirror.focus(term(1));
    app.settle();
    assert!(!app.dialog.is_open(), "busy: not asked about");
    app
}

/// The server's report that terminal 2's program ended.
fn two_is_idle() -> ServerMsg {
    ServerMsg::ForegroundBusy {
        term: term(2),
        busy: false,
    }
}

#[test]
fn a_held_prompt_ends_the_composition_in_its_first_frame() {
    let mut app = holding_while_busy();
    let out = app.frame(vec![preedit("ni")]);
    assert!(out.platform_output.ime.is_some(), "composing");
    assert!(app.mirror.term(term(1)).expect("a screen").has_preedit());
    app.take_sent();
    app.deliver(two_is_idle());
    let out = app.frame(FrameIn::idle());
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::Held { .. })));
    assert!(
        out.platform_output.ime.is_none(),
        "the terminal is advertised"
    );
    assert!(!app.ime.showing());
    assert!(!app.mirror.term(term(1)).expect("a screen").has_preedit());
    // What the input method still sends for it reaches no terminal.
    app.frame(vec![preedit("nih"), preedit(""), commit("你")]);
    let typed = |m: &ClientMsg| matches!(m, ClientMsg::Text { .. } | ClientMsg::Key { .. });
    assert!(!app.take_sent().iter().any(typed));
}

#[test]
fn a_dialog_picked_as_a_held_prompt_comes_due_opens_first() {
    let mut app = holding_while_busy();
    let at = app.pane_rects(term(1)).0.center();
    app.frame(vec![Event::PointerMoved(at)]);
    app.frame(
        [true, false]
            .map(|down| {
                crate::test_events::button(
                    at,
                    egui::PointerButton::Secondary,
                    down,
                    egui::Modifiers::NONE,
                )
            })
            .to_vec(),
    );
    let out = app.show_dialog(AREA, 3, Vec::new());
    let stack = text(&out, "Stack with…").1.center();
    app.frame(vec![Event::PointerMoved(stack)]);
    app.deliver(two_is_idle());
    app.frame(click_at(stack));
    assert!(
        matches!(app.dialog.as_ref(), Some(Dialog::Stack(..))),
        "the user's own dialog"
    );
    app.close_dialog();
    app.frame(FrameIn::idle());
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::Held { .. })));
}

#[test]
fn a_waiting_consent_request_opens_before_a_held_prompt() {
    let mut app = holding_while_busy();
    assert!(app.open_dialog(Dialog::About));
    app.deliver(consent_request("claude"));
    app.deliver(two_is_idle());
    app.frame(FrameIn::idle());
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::About)));
    app.close_dialog();
    app.frame(FrameIn::idle());
    assert_eq!(asking(&app), Some("claude"));
    app.close_dialog();
    app.frame(FrameIn::idle());
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::Held { .. })));
}

fn closed(id: u64, last_command: Option<&str>) -> SessionView {
    let mut s = SessionView::default();
    s.id = SessionId::from(id);
    s.title = witty_protocol::WireName::cut("logs");
    s.cwd = Some(witty_protocol::WirePath::new("/var/log").expect("fits"));
    s.last_command = last_command.map(witty_protocol::WireText::cut);
    s
}

#[test]
fn reopen_shows_the_home_path_without_changing_the_command() {
    let mut app = ClientApp::keyboard_on_1();
    app.profiles.home = Some("/var".into());
    app.mirror
        .set_closed(vec![closed(4, Some("cat /var/log/file"))]);
    app.run(crate::command::Command::ReopenClosed(SessionId::from(4)));
    let Some(Dialog::Reopen { label, command, .. }) = app.dialog.as_ref() else {
        panic!("expected the reopen dialog");
    };
    assert!(label.contains("logs — ~/log"), "{label}");
    assert_eq!(command, "cat /var/log/file");
}

#[test]
fn reopen_with_a_last_command_asks_before_rerunning() {
    assert_eq!(
        reopen_request(&closed(3, Some("tail -f log")), None, None),
        Reopen::Ask {
            command: "tail -f log".into(),
            launch: None,
            missing: None,
        }
    );
    assert_eq!(
        reopen_request(&closed(3, None), None, None),
        Reopen::Send {
            msg: ClientMsg::ReopenClosed {
                session: SessionId::from(3),
                rerun: false,
                launch: None,
            },
            missing: None,
        }
    );
}

#[test]
fn reopen_carries_the_launch_and_defers_the_missing_profile_notice() {
    let mut spec = LaunchSpec::default();
    spec.profile = witty_protocol::WireName::cut("Claude Code here");
    let Reopen::Ask {
        launch, missing, ..
    } = reopen_request(&closed(3, Some("x")), Some(spec.clone()), None)
    else {
        panic!("ask");
    };
    assert_eq!(launch, Some(spec.clone()));
    assert_eq!(missing, None);
    let Reopen::Send { msg, .. } = reopen_request(&closed(3, None), Some(spec.clone()), None)
    else {
        panic!("send");
    };
    assert_eq!(
        msg,
        ClientMsg::ReopenClosed {
            session: SessionId::from(3),
            rerun: false,
            launch: Some(spec.clone()),
        }
    );
    assert_eq!(
        rerun_choice(SessionId::from(3), true, Some(spec.clone())),
        ClientMsg::ReopenClosed {
            session: SessionId::from(3),
            rerun: true,
            launch: Some(spec),
        }
    );

    // With a command to re-run the request only asks: nothing is
    // reopened (so no notice) until the dialog sends it; the name rides
    // along to be shown then.
    let Reopen::Ask { missing, .. } =
        reopen_request(&closed(3, Some("x")), None, Some("Gone".into()))
    else {
        panic!("ask");
    };
    assert_eq!(missing.as_deref(), Some("Gone"));
    assert_eq!(
        missing_profile_notice("Gone"),
        "Profile \"Gone\" no longer exists; reopened a shell instead."
    );
}

#[test]
fn rerun_dialog_buttons_send_the_choice() {
    let s = SessionId::from(9);
    assert_eq!(
        rerun_choice(s, true, None),
        ClientMsg::ReopenClosed {
            session: s,
            rerun: true,
            launch: None
        }
    );
    assert_eq!(
        rerun_choice(s, false, None),
        ClientMsg::ReopenClosed {
            session: s,
            rerun: false,
            launch: None
        }
    );
}

#[test]
fn rerun_dialog_shows_the_whole_command() {
    let line = "x".repeat(666);
    let command = format!("{line}\n{line}\n{line}");
    assert_eq!(command.chars().count(), 2000);
    assert_eq!(command.lines().count(), 3);
    let s = closed(4, Some(&command));
    let Reopen::Ask { command: asked, .. } = reopen_request(&s, None, None) else {
        panic!("a session with a last command must ask");
    };
    let Dialog::Reopen {
        session,
        command: shown,
        label,
        ..
    } = rerun_dialog(&s, &asked, None, None)
    else {
        panic!("the re-run dialog");
    };
    assert_eq!(session, SessionId::from(4));
    assert_eq!(shown, command, "shown unchanged and untruncated");
    assert!(label.contains("logs — /var/log"), "{label}");
}

#[test]
fn rerun_dialog_makes_control_characters_visible() {
    // A paste-end escape, a carriage return that would hide what follows
    // it, a bell and DEL: each shown in caret notation (plain ASCII, so
    // every font draws it), nothing dropped.
    let command = "echo hi\u{1b}[201~\rrm -rf ~\u{7}\u{7f}\tend";
    let s = closed(5, Some(command));
    let Dialog::Reopen { command: shown, .. } = rerun_dialog(&s, command, None, None) else {
        panic!("the re-run dialog");
    };
    assert_eq!(shown, "echo hi^[[201~^Mrm -rf ~^G^?\tend");
}

#[test]
fn enter_does_nothing_in_confirm_consent_or_rerun() {
    let mut view = witty_protocol::ConsentView::default();
    view.adapter = witty_protocol::WireText::cut("claude-code");
    view.agent_name = witty_protocol::WireName::cut("Claude Code");
    view.path = witty_protocol::WireText::cut("/home/u/.claude/settings.json");
    view.addition = witty_protocol::WireText::cut("{ \"hooks\": {} }");
    view.summary = witty_protocol::WireText::cut("Witty can add hooks.");
    let cases = [
        (
            "Confirm",
            Dialog::Confirm {
                text: "Detach?".into(),
                ok: "Detach",
                then: Confirmed::Send(vec![ClientMsg::Detach]),
            },
        ),
        ("Quit and End Everything", quit_all_dialog()),
        ("Consent", Dialog::Consent(ConsentDialog::new(view))),
        (
            "Re-run",
            rerun_dialog(&closed(4, Some("make")), "make", None, None),
        ),
    ];
    for (name, d) in cases {
        let mut app = ClientApp::for_test();
        app.settle();
        assert!(app.open_dialog(d));
        app.show_dialog(super::super::test_support::AREA, 3, Vec::new());
        let out = app.show_dialog(super::super::test_support::AREA, 1, vec![press(Key::Enter)]);
        assert_eq!(app.take_sent(), Vec::new(), "{name}");
        assert!(app.dialog.is_open(), "{name}: still open");
        // Quit not started: `quit_all` sets `quitting` when connected and
        // otherwise (the test app's server connection has failed) closes the window
        // with `ViewportCommand::Close`.
        assert!(!app.life.quitting(), "{name}");
        let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(
            !commands.contains(&egui::ViewportCommand::Close),
            "{name}: {commands:?}"
        );
    }
}

#[test]
fn the_first_tab_lands_on_the_safe_button_not_the_leftmost() {
    // Enter picks nothing, so Tab is the keyboard's way to a button: the
    // first Tab (or Shift+Tab) focuses the safe one, so the habit Tab
    // then Enter (or Space) cannot confirm. (A dialog the user did not
    // open takes neither inside its arming time, below.)
    let cases = || {
        [
            (
                "Confirm",
                Dialog::Confirm {
                    text: "Detach?".into(),
                    ok: "Detach",
                    then: Confirmed::Send(vec![ClientMsg::Detach]),
                },
                Vec::new(),
            ),
            ("Quit and End Everything", quit_all_dialog(), Vec::new()),
            (
                "Re-run",
                rerun_dialog(&closed(4, Some("make")), "make", None, None),
                vec![rerun_choice(SessionId::from(4), false, None)],
            ),
        ]
    };
    for first in [
        vec![press(Key::Tab)],
        vec![press_with(Key::Tab, egui::Modifiers::SHIFT)],
    ] {
        for then in [Key::Space, Key::Enter] {
            for (name, d, picked) in cases() {
                let mut app = ClientApp::for_test();
                app.settle();
                assert!(app.open_dialog(d));
                app.show_dialog(super::super::test_support::AREA, 3, Vec::new());
                app.show_dialog(super::super::test_support::AREA, 1, first.clone());
                app.show_dialog(super::super::test_support::AREA, 1, vec![press(then)]);
                assert_eq!(app.take_sent(), picked, "{name} {then:?}");
                assert!(!app.dialog.is_open(), "{name} {then:?}: closed");
                assert!(!app.life.quitting(), "{name}");
            }
        }
    }
}

#[test]
fn a_second_tab_moves_on_from_the_safe_button() {
    // Past the safe button the keyboard reaches every button: from
    // Cancel, the next Tab goes round to the confirming one.
    let mut app = ClientApp::for_test();
    app.settle();
    assert!(app.open_dialog(Dialog::Confirm {
        text: "Detach?".into(),
        ok: "Detach",
        then: Confirmed::Send(vec![ClientMsg::Detach]),
    }));
    app.show_dialog(super::super::test_support::AREA, 3, Vec::new());
    for _ in 0..2 {
        app.show_dialog(super::super::test_support::AREA, 1, vec![press(Key::Tab)]);
    }
    app.show_dialog(super::super::test_support::AREA, 1, vec![press(Key::Space)]);
    assert_eq!(app.take_sent(), vec![ClientMsg::Detach]);
}

#[test]
fn a_dialog_takes_the_keyboard_from_the_terminal_area() {
    // The terminal area holds egui's focus (and its Tab) while no dialog
    // is open; a dialog the user opens takes it, so its first Tab still
    // lands on the safe button.
    let mut app = ClientApp::for_test();
    app.settle();
    let area = super::super::test_support::AREA;
    let frame = |app: &mut ClientApp, time: f64, events| {
        app.frame(FrameIn::new(events).at(time).screen(area))
    };
    frame(&mut app, 1.0, Vec::new());
    assert!(app.ctx.memory(egui::Memory::focused).is_some());
    assert!(app.open_dialog(quit_all_dialog()));
    for t in 2..5 {
        frame(&mut app, f64::from(t), Vec::new());
    }
    frame(&mut app, 5.0, vec![press(Key::Tab)]);
    let out = frame(&mut app, 6.0, vec![press(Key::Enter)]);
    assert!(!app.dialog.is_open(), "Cancel closed it");
    // Quit not started (the test app's failed connection would close the window).
    assert!(!app.life.quitting());
    let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(
        !commands.contains(&egui::ViewportCommand::Close),
        "{commands:?}"
    );
}

/// The clock when an arming test's dialog is first shown, in seconds.
const T0: f64 = 10.0;

/// The primary button pressed or released at `pos`, the pointer there.
fn primary(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        crate::test_events::primary(pos, pressed),
    ]
}

/// One window frame (the open dialog in it) at `time` with `events`.
fn dialog_at(app: &mut ClientApp, time: f64, events: Vec<egui::Event>) -> egui::FullOutput {
    app.frame(super::super::test_support::FrameIn::new(events).at(time))
}

/// The widget holding egui's keyboard focus, if any.
fn focus(app: &ClientApp) -> Option<egui::Id> {
    app.ctx.memory(egui::Memory::focused)
}

/// The consent dialog's Add answer.
fn add() -> ClientMsg {
    ClientMsg::Consent {
        adapter: witty_protocol::WireText::cut("claude-code"),
        about: witty_protocol::ConsentAbout::Activity,
        choice: witty_protocol::ConsentChoice::Add,
    }
}

/// The alpha of the color the label `text` was drawn in (a disabled
/// widget is drawn faded).
fn alpha(out: &egui::FullOutput, text: &str) -> u8 {
    super::super::test_support::shapes(out)
        .into_iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == text => Some(t.fallback_color.a()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{text:?} is drawn"))
}

#[test]
fn tab_then_space_inside_the_arming_time_answers_nothing() {
    // Built as in the test above, and as the server's request opens it.
    for arrives in [false, true] {
        let mut app = ClientApp::for_test();
        app.settle();
        if arrives {
            app.deliver(consent_request("claude-code"));
        } else {
            let d = Dialog::Consent(ConsentDialog::new(consent_view("claude-code")));
            assert!(app.open_dialog(d));
        }
        for t in [0.0, 0.1, 0.2] {
            dialog_at(&mut app, T0 + t, Vec::new());
        }
        dialog_at(&mut app, T0 + 0.3, vec![press(Key::Tab)]);
        assert_eq!(focus(&app), None, "{arrives}: Tab focused nothing");
        dialog_at(&mut app, T0 + 0.4, vec![press(Key::Space)]);
        assert_eq!(app.take_sent(), Vec::new(), "{arrives}");
        assert_eq!(asking(&app), Some("claude-code"), "{arrives}: still open");
    }
}

/// Whether a toast has time left.
fn toast_up(app: &ClientApp) -> bool {
    let now = std::time::Instant::now();
    app.toasts.visible(now).next().is_some()
}

/// One window frame (the dialogs, then the repo toast) at `time`.
fn dialog_and_toast_at(
    app: &mut ClientApp,
    time: f64,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    app.frame(FrameIn::new(events).at(time))
}

#[test]
fn the_repo_toast_takes_no_focus_while_a_dialog_is_open() {
    let mut app = ClientApp::for_test();
    app.settings.get_mut().workspaces.auto_per_repo = true;
    app.settle();
    app.offer_repo_move(
        witty_protocol::TerminalId::from(1),
        "/src/witty/.git",
        "witty",
    );
    assert!(toast_up(&app));
    app.deliver(consent_request("claude-code"));
    // Models chrome-less dialogs then toast; the toast stays up (8 s of
    // real time) while the test's clock is explicit.
    for t in [0.0, 0.1, 0.2] {
        dialog_and_toast_at(&mut app, T0 + t, Vec::new());
    }
    // Inside the arming time: Tab then Space answers nothing anywhere.
    dialog_and_toast_at(&mut app, T0 + 0.3, vec![press(Key::Tab)]);
    assert_eq!(focus(&app), None, "Tab focused nothing while unarmed");
    dialog_and_toast_at(&mut app, T0 + 0.4, vec![press(Key::Space)]);
    assert_eq!(app.take_sent(), Vec::new(), "nothing pressed while unarmed");
    assert!(toast_up(&app));
    assert_eq!(asking(&app), Some("claude-code"), "still open");
    // Armed: Tab reaches the dialog's buttons, not the toast's.
    for t in [0.5, 0.6] {
        dialog_and_toast_at(&mut app, T0 + t, Vec::new());
    }
    dialog_and_toast_at(&mut app, T0 + 0.7, vec![press(Key::Tab)]);
    dialog_and_toast_at(&mut app, T0 + 0.8, vec![press(Key::Space)]);
    assert_eq!(
        app.take_sent(),
        vec![not_now("claude-code")],
        "Tab reached the dialog"
    );
    assert!(toast_up(&app));
    // Closed: the toast takes Tab focus again.
    assert!(!app.dialog.is_open());
    dialog_and_toast_at(&mut app, T0 + 0.9, Vec::new());
    dialog_and_toast_at(&mut app, T0 + 1.0, vec![press(Key::Tab)]);
    assert!(focus(&app).is_some(), "the toast's button takes Tab again");
}

#[test]
fn the_repo_toast_clears_a_bottom_menu_bar() {
    let mut app = ClientApp::for_test();
    crate::chrome::install_fonts(&app.ctx);
    let settings = app.settings.get_mut();
    settings.workspaces.auto_per_repo = true;
    settings.menus.position = witty_config::MenuPosition::Bottom;
    settings.tabs.position = witty_config::TabPosition::Bottom;
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.settle();
    app.offer_repo_move(TerminalId::from(1), "/src/witty/.git", "witty");
    let mut out = egui::FullOutput::default();
    for t in [0.0, 0.1, 0.2] {
        out = dialog_and_toast_at(&mut app, T0 + t, Vec::new());
    }
    let toast = app
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("witty-repo-toast")))
        .expect("the toast is shown");
    let window = app.ctx.content_rect();
    assert!(
        window.contains_rect(toast),
        "{toast:?} is inside {window:?}"
    );
    // Both bars are below the panes: the menu bar's File title, the tabs.
    let file = text(&out, "File").1;
    assert!(
        toast.bottom() <= file.top(),
        "the toast {toast:?} covers the menu bar's File {file:?}"
    );
    for tab in app.windows.tab_rects() {
        assert!(
            toast.bottom() <= tab.top(),
            "the toast {toast:?} covers the tab {tab:?}"
        );
    }
}

#[test]
fn an_armed_consent_dialog_takes_tab_then_space() {
    let mut app = ClientApp::for_test();
    app.settle();
    app.deliver(consent_request("claude-code"));
    // The repaint the dialog asks for at its arming time comes at 0.5.
    for t in [0.0, 0.1, 0.2, 0.5] {
        dialog_at(&mut app, T0 + t, Vec::new());
    }
    // The first Tab lands on Not now, the safe answer; the next on Never,
    // the one after goes round to Add.
    dialog_at(&mut app, T0 + 0.6, vec![press(Key::Tab)]);
    dialog_at(&mut app, T0 + 0.7, vec![press(Key::Space)]);
    assert_eq!(app.take_sent(), vec![not_now("claude-code")]);
    assert!(!app.dialog.is_open(), "closed");
    let mut app = ClientApp::for_test();
    app.settle();
    app.deliver(consent_request("claude-code"));
    for t in [0.0, 0.1, 0.2, 0.5] {
        dialog_at(&mut app, T0 + t, Vec::new());
    }
    for t in [0.6, 0.7, 0.8] {
        dialog_at(&mut app, T0 + t, vec![press(Key::Tab)]);
    }
    dialog_at(&mut app, T0 + 0.9, vec![press(Key::Space)]);
    assert_eq!(app.take_sent(), vec![add()]);
}

#[test]
fn escape_in_the_arrival_frame_is_not_not_now() {
    // Held into the dialog, or pressed and released in its first frame;
    // the dialog opened by the request, or by the queue it waited in.
    for held in [true, false] {
        for queued in [false, true] {
            let name = format!("held {held}, queued {queued}");
            let mut app = ClientApp::for_test();
            app.settle();
            if queued {
                assert!(app.open_dialog(Dialog::About));
                app.deliver(consent_request("claude-code"));
                app.close_dialog();
                assert_eq!(asking(&app), None, "{name}: waits");
            } else {
                app.deliver(consent_request("claude-code"));
            }
            let escape = if held {
                vec![press(Key::Escape)]
            } else {
                tap(Key::Escape)
            };
            dialog_at(&mut app, T0, escape);
            assert_eq!(app.take_sent(), Vec::new(), "{name}");
            assert_eq!(asking(&app), Some("claude-code"), "{name}: still open");
            // Released, then armed: Escape is Not now again.
            dialog_at(
                &mut app,
                T0 + 0.1,
                vec![key_event(Key::Escape, false, false, egui::Modifiers::NONE)],
            );
            dialog_at(&mut app, T0 + 0.5, Vec::new());
            dialog_at(&mut app, T0 + 0.6, tap(Key::Escape));
            assert_eq!(app.take_sent(), vec![not_now("claude-code")], "{name}");
            assert!(!app.dialog.is_open(), "{name}: closed");
        }
    }
}

#[test]
fn a_key_held_since_before_the_dialog_keeps_it_unarmed() {
    let mut app = ClientApp::for_test();
    app.settle();
    // Tab goes down before the request arrives.
    dialog_at(
        &mut app,
        T0 - 0.1,
        vec![key_event(Key::Tab, true, false, egui::Modifiers::NONE)],
    );
    app.deliver(consent_request("claude-code"));
    dialog_at(&mut app, T0, Vec::new());
    // It repeats past the arming time; Space after it answers nothing.
    for t in [0.5, 0.6, 0.7, 0.8] {
        dialog_at(
            &mut app,
            T0 + t,
            vec![key_event(Key::Tab, true, true, egui::Modifiers::NONE)],
        );
    }
    assert_eq!(focus(&app), None, "the repeats focused nothing");
    dialog_at(&mut app, T0 + 0.9, tap(Key::Space));
    dialog_at(&mut app, T0 + 0.95, tap(Key::Escape));
    assert_eq!(app.take_sent(), Vec::new());
    assert_eq!(asking(&app), Some("claude-code"), "still open");
    // Released after a last repeat: the frame that sees it arms the
    // dialog but takes nothing (the repeat focuses no button for the
    // Space after it); then the dialog takes Tab and Space.
    let last = vec![
        key_event(Key::Tab, true, true, egui::Modifiers::NONE),
        key_event(Key::Tab, false, false, egui::Modifiers::NONE),
    ];
    dialog_at(&mut app, T0 + 1.0, last);
    assert_eq!(focus(&app), None, "the last repeat focused nothing");
    dialog_at(&mut app, T0 + 1.05, tap(Key::Space));
    assert_eq!(app.take_sent(), Vec::new(), "armed by the release frame");
    dialog_at(&mut app, T0 + 1.1, tap(Key::Tab));
    dialog_at(&mut app, T0 + 1.2, tap(Key::Space));
    assert_eq!(
        app.take_sent(),
        vec![not_now("claude-code")],
        "the safe button"
    );
}

#[test]
fn a_held_key_holds_off_arming_for_two_seconds_at_most() {
    // egui keeps a key pressed as `1` and released under Shift as `!`
    // down until the window loses focus: its release never reads.
    let mut app = ClientApp::for_test();
    app.settle();
    dialog_at(
        &mut app,
        T0 - 0.1,
        vec![key_event(Key::Num1, true, false, egui::Modifiers::NONE)],
    );
    app.deliver(consent_request("claude-code"));
    for t in [0.0, 0.5, 1.0, 1.5] {
        dialog_at(&mut app, T0 + t, Vec::new());
    }
    dialog_at(&mut app, T0 + 1.9, tap(Key::Escape));
    assert_eq!(app.take_sent(), Vec::new(), "held, inside two seconds");
    dialog_at(&mut app, T0 + 2.0, Vec::new());
    dialog_at(&mut app, T0 + 2.1, tap(Key::Escape));
    assert_eq!(app.take_sent(), vec![not_now("claude-code")]);
}

#[test]
fn a_pointer_button_held_since_before_the_dialog_keeps_it_unarmed() {
    let mut app = ClientApp::for_test();
    app.settle();
    // Pressed on the terminal area before the request arrives.
    dialog_at(&mut app, T0 - 0.1, primary(egui::pos2(5.0, 5.0), true));
    app.deliver(consent_request("claude-code"));
    dialog_at(&mut app, T0, Vec::new());
    dialog_at(&mut app, T0 + 0.1, Vec::new());
    let out = dialog_at(&mut app, T0 + 0.2, Vec::new());
    let on_add = super::super::test_support::button(&out, "Add").center();
    dialog_at(&mut app, T0 + 0.3, vec![egui::Event::PointerMoved(on_add)]);
    dialog_at(&mut app, T0 + 0.5, Vec::new());
    // Still held past the arming time: Escape answers nothing.
    dialog_at(&mut app, T0 + 1.0, tap(Key::Escape));
    // Released on Add: no click.
    dialog_at(&mut app, T0 + 1.1, primary(on_add, false));
    dialog_at(&mut app, T0 + 1.2, Vec::new());
    assert_eq!(app.take_sent(), Vec::new());
    assert_eq!(asking(&app), Some("claude-code"), "still open");
    // Armed once released: a click on Add is Add.
    dialog_at(&mut app, T0 + 1.3, primary(on_add, true));
    dialog_at(&mut app, T0 + 1.4, primary(on_add, false));
    assert_eq!(app.take_sent(), vec![add()]);
}

#[test]
fn losing_window_focus_lets_a_dialog_held_by_a_button_arm() {
    // egui clears the keys down when the window loses focus, but not
    // the pointer buttons: the button stops holding the dialog anyway.
    let mut app = ClientApp::for_test();
    app.settle();
    dialog_at(&mut app, T0 - 0.1, primary(egui::pos2(5.0, 5.0), true));
    app.deliver(consent_request("claude-code"));
    dialog_at(&mut app, T0, Vec::new());
    dialog_at(&mut app, T0 + 0.3, vec![egui::Event::WindowFocused(false)]);
    dialog_at(&mut app, T0 + 0.4, vec![egui::Event::WindowFocused(true)]);
    assert!(
        app.ctx.input(|i| i.pointer.primary_down()),
        "egui still reads the button down"
    );
    dialog_at(&mut app, T0 + 0.5, Vec::new());
    dialog_at(&mut app, T0 + 0.6, tap(Key::Escape));
    assert_eq!(app.take_sent(), vec![not_now("claude-code")]);
}

#[test]
fn a_press_and_release_inside_the_arming_time_answers_nothing() {
    let mut app = ClientApp::for_test();
    app.settle();
    app.deliver(consent_request("claude-code"));
    dialog_at(&mut app, T0, Vec::new());
    dialog_at(&mut app, T0 + 0.1, Vec::new());
    let out = dialog_at(&mut app, T0 + 0.2, Vec::new());
    let on_add = super::super::test_support::button(&out, "Add").center();
    dialog_at(&mut app, T0 + 0.25, primary(on_add, true));
    dialog_at(&mut app, T0 + 0.3, primary(on_add, false));
    dialog_at(&mut app, T0 + 0.35, tap(Key::Tab));
    dialog_at(&mut app, T0 + 0.4, tap(Key::Space));
    dialog_at(&mut app, T0 + 0.42, tap(Key::Enter));
    dialog_at(&mut app, T0 + 0.45, tap(Key::Escape));
    assert_eq!(app.take_sent(), Vec::new());
    assert_eq!(asking(&app), Some("claude-code"), "still open");
    assert_eq!(focus(&app), None);
    // Nothing was held when it opened: armed at 0.5.
    dialog_at(&mut app, T0 + 0.5, Vec::new());
    dialog_at(&mut app, T0 + 0.6, tap(Key::Escape));
    assert_eq!(app.take_sent(), vec![not_now("claude-code")]);
}

#[test]
fn a_dialog_the_user_opened_is_armed_at_once() {
    let cases = [
        (
            "Confirm",
            Dialog::Confirm {
                text: "Detach?".into(),
                ok: "Detach",
                then: Confirmed::Send(vec![ClientMsg::Detach]),
            },
            Vec::new(),
        ),
        (
            "Re-run",
            rerun_dialog(&closed(4, Some("make")), "make", None, None),
            vec![rerun_choice(SessionId::from(4), false, None)],
        ),
    ];
    // Tab then Space at once, on the safe button: Cancel, Just Reopen.
    for (name, d, picked) in cases {
        let mut app = ClientApp::for_test();
        app.settle();
        assert!(app.open_dialog(d));
        dialog_at(&mut app, T0, Vec::new());
        dialog_at(&mut app, T0 + 0.01, tap(Key::Tab));
        dialog_at(&mut app, T0 + 0.02, tap(Key::Space));
        assert_eq!(app.take_sent(), picked, "{name}");
        assert!(!app.dialog.is_open(), "{name}: closed");
    }
    // Escape in its first frame closes it.
    let mut app = ClientApp::for_test();
    app.settle();
    assert!(app.open_dialog(quit_all_dialog()));
    dialog_at(&mut app, T0, tap(Key::Escape));
    assert!(!app.dialog.is_open(), "Escape closed it");
}

#[test]
fn an_unarmed_dialog_asks_for_a_repaint_at_its_arming_time() {
    let delay = |out: &egui::FullOutput| out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    let mut app = ClientApp::for_test();
    app.settle();
    app.deliver(consent_request("claude-code"));
    // The first frames size and centre the dialog.
    for t in [0.0, 0.05, 0.1, 0.15, 0.2] {
        dialog_at(&mut app, T0 + t, Vec::new());
    }
    let out = dialog_at(&mut app, T0 + 0.25, Vec::new());
    let d = delay(&out).as_secs_f64();
    assert!((d - 0.25).abs() < 1e-3, "{d}");
    // The frame that arms it draws again at once, with the buttons on.
    let out = dialog_at(&mut app, T0 + 0.5, Vec::new());
    assert_eq!(delay(&out), std::time::Duration::ZERO);

    // A key held since before it: asked again at the two-second bound.
    let mut app = ClientApp::for_test();
    app.settle();
    dialog_at(
        &mut app,
        T0 - 0.1,
        vec![key_event(Key::Num1, true, false, egui::Modifiers::NONE)],
    );
    app.deliver(consent_request("claude-code"));
    for t in [0.0, 0.05, 0.1, 0.15, 0.2] {
        dialog_at(&mut app, T0 + t, Vec::new());
    }
    let out = dialog_at(&mut app, T0 + 0.5, Vec::new());
    let d = delay(&out).as_secs_f64();
    assert!((d - 1.5).abs() < 1e-3, "{d}");
}

#[test]
fn an_unarmed_dialog_draws_its_buttons_disabled() {
    let mut app = ClientApp::for_test();
    app.settle();
    app.deliver(consent_request("claude-code"));
    dialog_at(&mut app, T0, Vec::new());
    dialog_at(&mut app, T0 + 0.1, Vec::new());
    let out = dialog_at(&mut app, T0 + 0.2, Vec::new());
    for label in ["Add", "Not now", "Never"] {
        assert!(alpha(&out, label) < 255, "{label}: faded");
    }
    dialog_at(&mut app, T0 + 0.5, Vec::new());
    let out = dialog_at(&mut app, T0 + 0.6, Vec::new());
    for label in ["Add", "Not now", "Never"] {
        assert_eq!(alpha(&out, label), 255, "{label}: on");
    }
}

#[test]
fn keys_typed_around_an_unarmed_dialog_reach_no_terminal() {
    use super::super::test_support::{split, term};
    // A window frame: the request in `logic`, then the keys, then the
    // dialogs.
    let frame = |app: &mut ClientApp, t: f64, events: Vec<egui::Event>| {
        app.frame(FrameIn::new(events).at(t));
    };
    let typed = |c: &str| {
        let k = match c {
            "a" => Key::A,
            _ => Key::Space,
        };
        vec![
            key_event(k, true, false, egui::Modifiers::NONE),
            egui::Event::Text(c.into()),
            key_event(k, false, false, egui::Modifiers::NONE),
        ]
    };
    let mut app = ClientApp::for_test();
    app.settle();
    app.show(split(witty_protocol::SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), super::super::test_support::term_view(80, 24, 0, 0));
    app.mirror.focus(term(1));
    frame(&mut app, T0 - 0.2, Vec::new());
    // The control: with no dialog, a typed key reaches terminal 1.
    frame(&mut app, T0 - 0.1, typed("a"));
    assert!(
        app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Key { term: t, .. } if *t == term(1))),
        "typed into terminal 1"
    );
    assert_eq!(
        focus(&app),
        Some(super::super::panes::terminal_widget_id()),
        "the control: the terminal area holds the focus"
    );
    app.deliver(consent_request("claude-code"));
    frame(&mut app, T0, typed("a"));
    assert_eq!(focus(&app), None, "taken in the dialog's first frame");
    frame(&mut app, T0 + 0.1, tap(Key::Tab));
    frame(&mut app, T0 + 0.2, typed(" "));
    frame(&mut app, T0 + 0.3, tap(Key::Enter));
    frame(&mut app, T0 + 0.4, tap(Key::Escape));
    assert_eq!(app.take_sent(), Vec::new());
    assert_eq!(asking(&app), Some("claude-code"), "still open");
    assert_eq!(focus(&app), None, "no widget took it since");
}

#[test]
fn rename_still_confirms_with_enter() {
    let mut app = ClientApp::for_test();
    app.settle();
    let tab = witty_protocol::TabId::from(7);
    assert!(app.open_dialog(Dialog::Rename {
        tab,
        text: "logs".into(),
    }));
    // The field takes the focus once shown.
    app.show_dialog(super::super::test_support::AREA, 3, Vec::new());
    app.show_dialog(super::super::test_support::AREA, 1, vec![press(Key::Enter)]);
    assert_eq!(
        app.take_sent(),
        vec![ClientMsg::RenameTab {
            tab,
            title: Some(witty_protocol::WireName::cut("logs")),
        }]
    );
    assert!(!app.dialog.is_open());
}

#[test]
fn tab_reaches_the_rename_buttons() {
    use super::super::test_support::AREA;
    let rename_tab = |tab, title: &str| ClientMsg::RenameTab {
        tab,
        title: Some(witty_protocol::WireName::try_new(title).expect("within the cap")),
    };
    let tab = witty_protocol::TabId::from(7);
    let open = |d: Dialog| {
        let mut app = ClientApp::for_test();
        app.settle();
        assert!(app.open_dialog(d));
        app.show_dialog(AREA, 3, Vec::new());
        app
    };
    let tab_dialog = || Dialog::Rename {
        tab,
        text: "logs".into(),
    };

    // Tab leaves the field for Rename; a frame later the field does not
    // take the focus back, and Enter on Rename sends one message.
    // A typed character tells the field from the button: it only
    // reaches the field.
    let typed = || vec![egui::Event::Text("x".into())];
    let mut app = open(tab_dialog());
    app.show_dialog(AREA, 1, vec![press(Key::Tab)]);
    app.show_dialog(AREA, 2, Vec::new());
    app.show_dialog(AREA, 1, typed());
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    assert_eq!(app.take_sent(), vec![rename_tab(tab, "logs")]);
    assert!(!app.dialog.is_open());

    // Tab twice reaches Cancel, which closes without a message.
    let mut app = open(tab_dialog());
    for _ in 0..2 {
        app.show_dialog(AREA, 2, vec![press(Key::Tab)]);
    }
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    assert_eq!(app.take_sent(), Vec::new());
    assert!(!app.dialog.is_open());

    // Shift+Tab goes back to the field, where Enter still confirms.
    let mut app = open(tab_dialog());
    app.show_dialog(AREA, 2, vec![press(Key::Tab)]);
    app.show_dialog(AREA, 2, vec![press_with(Key::Tab, egui::Modifiers::SHIFT)]);
    app.show_dialog(AREA, 2, Vec::new());
    app.show_dialog(AREA, 1, typed());
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    assert_eq!(app.take_sent(), vec![rename_tab(tab, "logsx")]);

    // The workspace rename too.
    let workspace = witty_protocol::WorkspaceId::from(3);
    let mut app = open(Dialog::RenameWorkspace {
        workspace,
        current: "old".into(),
        text: "new".into(),
    });
    app.show_dialog(AREA, 2, vec![press(Key::Tab)]);
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    assert_eq!(
        app.take_sent(),
        rename_message(workspace, "old", "new")
            .into_iter()
            .collect::<Vec<_>>()
    );
    assert!(!app.dialog.is_open());

    // Tab twice reaches its Cancel too.
    let mut app = open(Dialog::RenameWorkspace {
        workspace,
        current: "old".into(),
        text: "new".into(),
    });
    for _ in 0..2 {
        app.show_dialog(AREA, 2, vec![press(Key::Tab)]);
    }
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    assert_eq!(app.take_sent(), Vec::new());
    assert!(!app.dialog.is_open());
}

/// New Workspace asks for a name first: Create (or Enter) starts the
/// workspace with it, a blank name leaves the server to generate one,
/// and Cancel (or Escape) starts nothing.
#[test]
fn new_workspace_asks_for_a_name_first() {
    use super::super::test_support::AREA;
    use crate::command::Command;
    use witty_config::WindowMode;
    use witty_protocol::AttachTo;
    let typed = |t: &str| vec![egui::Event::Text(t.into())];
    let asked = |mode: WindowMode| {
        let mut app = with_workspace();
        app.settings.get_mut().workspaces.window_mode = mode;
        app.mirror.focus(super::super::test_support::term(1));
        app.run(Command::NewWorkspace);
        assert!(
            matches!(app.dialog.as_ref(), Some(Dialog::NewWorkspace { .. })),
            "{mode:?}: the dialog opens"
        );
        assert_eq!(app.take_sent(), vec![], "{mode:?}: nothing yet");
        app.show_dialog(AREA, 3, Vec::new());
        // The frames tell the server the window mode.
        app.take_sent();
        app
    };
    let switch = |name: Option<&str>, app: &ClientApp| ClientMsg::SwitchWorkspace {
        to: AttachTo::NewWorkspace {
            cwd_from: Some(super::super::test_support::term(1)),
            name: name.map(WireName::cut),
        },
        launch: app
            .profiles
            .default_launch(app.settings.get())
            .expect("within the caps"),
    };

    // Switcher mode: Enter in the field creates it here, named.
    let mut app = asked(WindowMode::Switcher);
    app.show_dialog(AREA, 1, typed(" release prep "));
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    assert_eq!(app.take_sent(), vec![switch(Some("release prep"), &app)]);
    assert!(!app.dialog.is_open());

    // Left empty: a generated name.
    let mut app = asked(WindowMode::Single);
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    assert_eq!(app.take_sent(), vec![switch(None, &app)]);

    // Escape starts nothing.
    let mut app = asked(WindowMode::Switcher);
    app.show_dialog(AREA, 1, typed("docs"));
    app.show_dialog(AREA, 1, vec![press(Key::Escape)]);
    assert!(!app.dialog.is_open());
    assert_eq!(app.take_sent(), vec![]);
    assert!(app.windows.next_launch_for_test(Some("t".into())).is_none());

    // Window mode: a window opens on it, named.
    let mut app = asked(WindowMode::Window);
    app.show_dialog(AREA, 1, typed("docs"));
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    assert_eq!(app.take_sent(), vec![]);
    let launch = app
        .windows
        .next_launch_for_test(Some("t".into()))
        .expect("a window");
    assert_eq!(
        launch.target,
        crate::WindowTarget::NewWorkspace {
            cwd_from: app.key_target(),
            profile: None,
            name: Some(WireName::cut("docs")),
        }
    );

    // A window with no workspace asks too, then attaches it in place.
    let mut app = ClientApp::for_test();
    app.settle();
    app.empty = super::super::empty_window::EmptyWindow::new(&AttachTo::Overview);
    app.run(Command::NewWorkspace);
    assert!(matches!(
        app.dialog.as_ref(),
        Some(Dialog::NewWorkspace { .. })
    ));
    app.show_dialog(AREA, 3, Vec::new());
    app.show_dialog(AREA, 1, typed("docs"));
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    let sent = app.take_sent();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientMsg::SwitchWorkspace {
                to: AttachTo::NewWorkspace { cwd_from: None, name: Some(n) },
                launch: Some(_),
            }, ClientMsg::Sync { .. }] if n == "docs"
        ),
        "{sent:?}"
    );
}

#[test]
fn quit_all_always_asks_first() {
    let Dialog::Confirm { text, ok, then } = quit_all_dialog() else {
        panic!("Quit and End Everything must open a confirmation");
    };
    assert_eq!(
        text,
        "This ends every terminal in every workspace, including detached ones."
    );
    assert_eq!(ok, "Quit and End Everything");
    assert!(matches!(then, Confirmed::QuitAll));
}

/// The consent request the server sends for `adapter`.
fn consent_view(adapter: &str) -> witty_protocol::ConsentView {
    let mut view = witty_protocol::ConsentView::default();
    view.adapter = witty_protocol::WireText::cut(adapter);
    view.agent_name = witty_protocol::WireName::cut("Claude Code");
    view.path = witty_protocol::WireText::cut("/home/u/.claude/settings.json");
    view.addition = witty_protocol::WireText::cut("{ \"hooks\": {} }");
    view.summary = witty_protocol::WireText::cut("Witty can add hooks.");
    view
}

/// The consent request message for `adapter`.
fn consent_request(adapter: &str) -> witty_protocol::ServerMsg {
    witty_protocol::ServerMsg::ConsentRequest(consent_view(adapter))
}

/// The Not now answer for `adapter`.
fn not_now(adapter: &str) -> ClientMsg {
    ClientMsg::Consent {
        adapter: witty_protocol::WireText::try_new(adapter).expect("within the cap"),
        about: witty_protocol::ConsentAbout::Activity,
        choice: witty_protocol::ConsentChoice::NotNow,
    }
}

/// The adapter the open consent dialog asks about, if one is open.
fn asking(app: &ClientApp) -> Option<&str> {
    match app.dialog.as_ref() {
        Some(Dialog::Consent(c)) => Some(c.view.adapter.as_str()),
        _ => None,
    }
}

/// An app showing workspace 5 (one tab: terminals 1 and 2, terminal 2
/// busy) with session 4 (last command `make`) recently closed: every
/// opener has something to open.
pub(in crate::app) fn with_workspace() -> ClientApp {
    use super::super::test_support::{split, term};
    let mut app = ClientApp::for_test();
    app.settle();
    let mut ws = split(witty_protocol::SplitDir::Right, term(1), term(2));
    ws.id = witty_protocol::WorkspaceId::from(5);
    app.show(ws);
    app.mirror.set_busy(term(2), true);
    app.mirror.set_closed(vec![closed(4, Some("make"))]);
    app.settle();
    app
}

/// Opens a dialog the way the user does.
type Opener = fn(&mut ClientApp);

/// Whether the dialog is the one an opener opens.
type Opened = fn(&Dialog) -> bool;

/// The ways the user opens a name dialog (renaming, naming a new
/// workspace), by name, with the dialog each opens.
fn name_openers() -> [(&'static str, Opener, Opened); 3] {
    use crate::command::Command;
    [
        (
            "Rename Tab",
            |a| a.run(Command::RenameTab(witty_protocol::TabId::default())),
            |d| matches!(d, Dialog::Rename { .. }),
        ),
        (
            "Rename Workspace",
            |a| a.run(Command::RenameWorkspace),
            |d| matches!(d, Dialog::RenameWorkspace { .. }),
        ),
        (
            "New Workspace",
            |a| a.run(Command::NewWorkspace),
            |d| matches!(d, Dialog::NewWorkspace { .. }),
        ),
    ]
}

/// Every way the user opens a dialog, by name, with the dialog it opens.
fn openers() -> impl Iterator<Item = (&'static str, Opener, Opened)> {
    use crate::command::Command;
    let all: [(&'static str, Opener, Opened); 11] = [
        (
            "Quit All",
            |a| a.run(Command::QuitAll),
            |d| {
                matches!(
                    d,
                    Dialog::Confirm {
                        then: Confirmed::QuitAll,
                        ..
                    }
                )
            },
        ),
        (
            "Tab markers",
            |a| a.run(Command::ShowTabMarkers),
            |d| matches!(d, Dialog::TabMarkers),
        ),
        (
            "About",
            |a| a.run(Command::ShowAbout),
            |d| matches!(d, Dialog::About),
        ),
        (
            "the server's answer to a close",
            |a| {
                a.deliver(witty_protocol::ServerMsg::CloseAsks {
                    target: CloseTarget::Tabs([witty_protocol::TabId::default()].into()),
                    own: true,
                    scratch: false,
                });
            },
            |d| {
                matches!(
                    d,
                    Dialog::Confirm {
                        ok: "Close",
                        then: Confirmed::Send(_),
                        ..
                    }
                )
            },
        ),
        (
            "End Workspace",
            |a| a.run(Command::EndWorkspace(witty_protocol::WorkspaceId::from(5))),
            |d| {
                matches!(
                    d,
                    Dialog::Confirm {
                        ok: crate::end_workspace::OK,
                        ..
                    }
                )
            },
        ),
        (
            "Keyboard Shortcuts",
            |a| a.run(Command::ShowShortcuts),
            |d| matches!(d, Dialog::Shortcuts(_)),
        ),
        ("Restart Now", ClientApp::ask_restart_server, |d| {
            matches!(
                d,
                Dialog::Confirm {
                    then: Confirmed::RestartServer,
                    ..
                }
            )
        }),
        (
            "the palette",
            |a| a.run(Command::OpenPalette),
            |d| matches!(d, Dialog::Palette(_)),
        ),
        (
            "Settings",
            |a| a.run(Command::OpenSettings),
            |d| matches!(d, Dialog::Settings(_)),
        ),
        (
            "Reopen",
            |a| a.run(Command::ReopenClosed(SessionId::from(4))),
            |d| matches!(d, Dialog::Reopen { .. }),
        ),
        ("the Overview's dialog", open_overview_quit_all, |d| {
            matches!(
                d,
                Dialog::Confirm {
                    then: Confirmed::QuitAll,
                    ..
                }
            )
        }),
    ];
    all.into_iter().chain(name_openers())
}

/// The Overview's Quit and End Everything, as its request leaves it once
/// the view is in: the overlay's pending dialog, then the window shows it.
fn open_overview_quit_all(a: &mut ClientApp) {
    let mut ov = crate::overview::overlay::OverviewState::new(
        witty_protocol::OverviewRequest::ConfirmQuitAll,
        None,
        &a.bindings,
        true,
        a.overview_list.clone(),
    );
    ov.set_view(witty_protocol::OverviewView::default());
    a.overview = Some(ov);
    a.show_overview_dialog();
}

#[test]
fn every_opener_opens_its_dialog_when_none_is_open() {
    // The control for the refusal below: each row really opens.
    for (name, open, opened) in openers() {
        let mut app = with_workspace();
        open(&mut app);
        assert!(app.dialog.as_ref().is_some_and(opened), "{name}");
        assert_eq!(app.take_sent(), Vec::new(), "{name}: asks first");
    }
}

#[test]
fn an_opener_refuses_while_a_consent_dialog_is_open() {
    for (name, open, _) in openers() {
        // Built as the server's request builds it, then as it arrives:
        // in `logic`, before this frame's menus, keys and banner run.
        for arrives in [false, true] {
            let mut app = with_workspace();
            if arrives {
                app.deliver(consent_request("claude-code"));
            } else {
                let d = Dialog::Consent(ConsentDialog::new(consent_view("claude-code")));
                assert!(app.open_dialog(d), "{name}: opens");
            }
            open(&mut app);
            assert_eq!(asking(&app), Some("claude-code"), "{name} {arrives}");
            assert_eq!(
                app.take_sent(),
                Vec::new(),
                "{name} {arrives}: sends nothing"
            );
            assert!(!app.render_changes.font_list, "{name} {arrives}");
            // Still the user's to answer, and answered once.
            app.show_dialog(super::super::test_support::AREA, 3, Vec::new());
            app.show_dialog(
                super::super::test_support::AREA,
                1,
                vec![press(Key::Escape)],
            );
            // The Overview's opener's frames also subscribe to the
            // Overview and report the keyboard leaving terminal 1.
            let answers: Vec<ClientMsg> = app
                .take_sent()
                .into_iter()
                .filter(|m| matches!(m, ClientMsg::Consent { .. }))
                .collect();
            assert_eq!(answers, vec![not_now("claude-code")], "{name}");
            assert!(app.dialog.as_ref().is_none(), "{name}: closed");
            // Refused, not deferred: nothing opens once it closes (the
            // Overview's frame shows its pending dialog every frame).
            app.show_overview_dialog();
            app.show_dialog(super::super::test_support::AREA, 1, Vec::new());
            assert!(!app.dialog.is_open(), "{name} {arrives}: opened later");
        }
    }
}

/// A dialog's name, a way to build it, and the events that carry out
/// its choice.
type Answered = (&'static str, fn() -> Dialog, Vec<Vec<egui::Event>>);

#[test]
fn a_carried_out_choice_closes_the_dialog_and_reaches_the_server() {
    // Each dialog's choice closes it and its effect reaches the server
    // (`Peer::sent`); Escape is the control, closing each one with
    // nothing sent. Whether `close_dialog`'s duties ran is not seen here:
    // these kinds have none, and the window keeps no count of them.
    use super::super::test_support::AREA;
    // The first Tab lands on the safe button: Cancel for a confirmation
    // (a second Tab reaches its OK), Just Reopen for Re-run (an answer).
    let tab_tab_space = || {
        vec![
            vec![press(Key::Tab)],
            vec![press(Key::Tab)],
            vec![press(Key::Space)],
        ]
    };
    let tab_space = || vec![vec![press(Key::Tab)], vec![press(Key::Space)]];
    let field_enter = || vec![Vec::new(), vec![press(Key::Enter)]];
    let cases: [Answered; 4] = [
        (
            "Confirm",
            || Dialog::Confirm {
                text: "Detach?".into(),
                ok: "Detach",
                then: Confirmed::Send(vec![ClientMsg::Detach]),
            },
            tab_tab_space(),
        ),
        (
            "Re-run",
            || rerun_dialog(&closed(4, Some("make")), "make", None, None),
            tab_space(),
        ),
        (
            "Rename",
            || Dialog::Rename {
                tab: witty_protocol::TabId::from(7),
                text: "logs".into(),
            },
            field_enter(),
        ),
        (
            "Rename workspace",
            || Dialog::RenameWorkspace {
                workspace: witty_protocol::WorkspaceId::from(3),
                current: "old".into(),
                text: "new".into(),
            },
            field_enter(),
        ),
    ];
    for (name, dialog, answer) in cases {
        for escape in [false, true] {
            let mut app = ClientApp::for_test();
            app.settle();
            assert!(app.open_dialog(dialog()), "{name}");
            app.show_dialog(AREA, 3, Vec::new());
            let events = if escape {
                vec![vec![press(Key::Escape)]]
            } else {
                answer.clone()
            };
            for e in events {
                app.show_dialog(AREA, 1, e);
            }
            assert!(!app.dialog.is_open(), "{name} {escape}: closed");
            assert_eq!(app.take_sent().is_empty(), escape, "{name} {escape}");
        }
    }
    // The palette's Run: it closes, and its target opens.
    let mut app = with_workspace();
    app.run(crate::command::Command::OpenPalette);
    let Some(Dialog::Palette(p)) = app.dialog.as_mut() else {
        panic!("the palette is open");
    };
    p.set_query("open settings", |_| true);
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::Settings(_))));
}

#[test]
fn the_palette_closes_before_its_target_opens() {
    // A request arriving behind the palette waits; the palette's Run
    // closes it, so the target opens; the request opens after that.
    let mut app = with_workspace();
    app.run(crate::command::Command::OpenPalette);
    app.deliver(consent_request("claude-code"));
    let Some(Dialog::Palette(p)) = app.dialog.as_mut() else {
        panic!("the palette is open");
    };
    p.set_query("open settings", |_| true);
    app.show_dialog(super::super::test_support::AREA, 1, vec![press(Key::Enter)]);
    assert!(
        matches!(app.dialog.as_ref(), Some(Dialog::Settings(_))),
        "the target opened"
    );
    app.show_dialog(super::super::test_support::AREA, 1, Vec::new());
    assert_eq!(asking(&app), None, "waits behind the settings dialog");
    app.close_dialog();
    app.show_dialog(super::super::test_support::AREA, 1, Vec::new());
    assert_eq!(asking(&app), Some("claude-code"));
}

/// Opens the palette, picks the row `name` (the query's first match)
/// with Enter, and returns the shortcut it showed.
fn pick(app: &mut ClientApp, name: &str) -> Option<String> {
    app.run(crate::command::Command::OpenPalette);
    choose(app, name)
}

/// Picks the row `name` in the open palette, as [`pick`] does.
fn choose(app: &mut ClientApp, name: &str) -> Option<String> {
    let Some(Dialog::Palette(p)) = app.dialog.as_mut() else {
        panic!("the palette is open");
    };
    p.set_query(name, |_| true);
    let row = p
        .chosen()
        .unwrap_or_else(|| panic!("{name:?} matched nothing"));
    assert_eq!(row.label, name, "the first match");
    let shortcut = row.shortcut.clone();
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    assert!(
        !matches!(app.dialog.as_ref(), Some(Dialog::Palette(_))),
        "{name}: the palette closed"
    );
    shortcut
}

#[test]
fn a_row_resolves_when_it_is_picked() {
    // The palette opens over a split tab, the keyboard on terminal 1.
    let mut app = with_workspace();
    app.mirror.focus(term(1));
    app.mirror.clear_busy();
    app.run(crate::command::Command::OpenPalette);
    // Terminal 1 exits while it is open: the tab holds terminal 2 only.
    let mut tab = witty_protocol::TabView::default();
    tab.content = witty_protocol::TabContentView::Terminals {
        layout: witty_protocol::LayoutView {
            nodes: [witty_protocol::LayoutNode::Leaf(term(2))].into(),
        },
        focused: term(2),
    };
    let mut ws = WorkspaceView::default();
    ws.id = witty_protocol::WorkspaceId::from(5);
    ws.tabs.try_push(tab).expect("within the cap");
    app.deliver(witty_protocol::ServerMsg::Workspace(ws));
    let _ = app.take_sent();
    // Close Pane acts on the keyboard's terminal when it is picked.
    let _ = choose(&mut app, "Close Pane");
    // The palette's frames also report the keyboard's move to terminal 2
    // and send its new pane's size.
    let sent: Vec<ClientMsg> = app
        .take_sent()
        .into_iter()
        .filter(|m| matches!(m, ClientMsg::CloseUnlessRunning(_)))
        .collect();
    let close = |t| ClientMsg::CloseUnlessRunning(CloseTarget::Terminal(t));
    assert!(
        !sent.contains(&close(term(1))),
        "nothing for the dead terminal: {sent:?}"
    );
    assert_eq!(sent, [close(term(2))]);
}

#[test]
fn commands_without_a_shortcut_are_listed() {
    use crate::app::link_worker::LinkWorker;
    use crate::app::test_support::{DesktopCall, FakeDesktop, FakeFiles};
    use crate::command::SwitcherEntry;
    use witty_config::{SettingValue, TabPosition, TabStyle};
    use witty_protocol::{LayoutNode, TabId, TabView, WorkspaceId};

    // Two tabs (terminals 1 and 2 split, then terminal 3), the keyboard
    // on terminal 1, and a second workspace to move it to.
    let mut app = ClientApp::for_test();
    app.settle();
    let mut ws = split(SplitDir::Right, term(1), term(2));
    ws.id = WorkspaceId::from(5);
    ws.tabs[0].id = TabId::from(10);
    let mut other = TabView::default();
    other.id = TabId::from(11);
    other.content = witty_protocol::TabContentView::Terminals {
        layout: witty_protocol::LayoutView {
            nodes: [LayoutNode::Leaf(term(3))].into(),
        },
        focused: term(3),
    };
    ws.tabs.try_push(other).expect("within the cap");
    app.show(ws);
    app.mirror.focus(term(1));
    let entry = |n: u64, name: &str, here: bool| SwitcherEntry {
        id: WorkspaceId::from(n),
        name: name.to_owned(),
        here,
        elsewhere: false,
        needs_you: 0,
    };
    app.workspaces.switcher = vec![entry(5, "main", true), entry(7, "notes", false)];
    app.palette_sources
        .push(Box::new(crate::workspaces::WorkspaceSource));
    let desktop = FakeDesktop::default();
    app.link_worker = LinkWorker::inline(FakeFiles::with(&[]), Arc::new(desktop.clone()));
    app.settings.choose_tab_style(TabStyle::Wrap);
    app.settings.choose_tab_position(TabPosition::Top);

    assert_eq!(pick(&mut app, "Keyboard Shortcuts"), None);
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::Shortcuts(_))));
    app.close_dialog();
    assert_eq!(pick(&mut app, "About Witty"), None);
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::About)));
    app.close_dialog();
    assert_eq!(pick(&mut app, "User Guides"), None);
    app.flush_worker();
    assert_eq!(
        desktop.calls(),
        [DesktopCall::Url(crate::help::USER_GUIDES_URL.to_owned())]
    );
    for (name, key, value) in [
        ("Tab Style: Scroll", "tabs.style", "scroll"),
        ("Tab Style: Wrap", "tabs.style", "wrap"),
        ("Tab Position: Bottom", "tabs.position", "bottom"),
        ("Tab Position: Top", "tabs.position", "top"),
    ] {
        let change = ClientApp::catalogue_edit(key, &SettingValue::Str(value.into()));
        assert_eq!(pick(&mut app, name), None);
        assert_eq!(app.take_saved(), [change], "{name}");
    }
    let _ = app.take_sent();
    assert_eq!(pick(&mut app, "Close Other Tabs"), None);
    assert_eq!(
        app.take_sent(),
        [ClientMsg::CloseUnlessRunning(CloseTarget::Tabs(
            [TabId::from(11)].into()
        ))]
    );
    assert_eq!(pick(&mut app, "Move Pane to Workspace: notes"), None);
    let sent = app.take_sent();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientMsg::MoveTerminalToWorkspace { term: t, .. }] if *t == term(1)
        ),
        "{sent:?}"
    );
    // Save Font Size as Default writes this window's size.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    app.test_port()
        .attach_file(&path, witty_config::Settings::default(), Box::new(|| {}));
    app.settings.set_font_px(21.0);
    assert_eq!(pick(&mut app, "Save Font Size as Default"), None);
    app.test_port().close_file(); // flushes the queued write
    let written = std::fs::read_to_string(&path).expect("written");
    assert!(written.contains("21"), "{written}");
}

#[test]
fn a_consent_request_behind_another_dialog_opens_when_it_closes() {
    let area = super::super::test_support::AREA;
    let mut app = ClientApp::for_test();
    app.settle();
    assert!(app.open_dialog(Dialog::About));
    // Two requests for one adapter: the latest waits, once.
    app.deliver(consent_request("claude-code"));
    app.deliver(consent_request("claude-code"));
    assert!(
        matches!(app.dialog.as_ref(), Some(Dialog::About)),
        "About stays"
    );
    app.close_dialog();
    app.show_dialog(area, 1, Vec::new());
    assert_eq!(asking(&app), Some("claude-code"), "opens when About closes");
    // A request for the adapter already asked about is dropped. (The
    // first of these frames arms the dialog; Escape comes in the next.)
    app.deliver(consent_request("claude-code"));
    app.show_dialog(area, 2, vec![press(Key::Escape)]);
    assert_eq!(app.take_sent(), vec![not_now("claude-code")]);
    app.show_dialog(area, 1, Vec::new());
    assert_eq!(asking(&app), None, "asked once");

    // A reconnect between: the new server never made the request, and
    // the old one gets no answer.
    assert!(app.open_dialog(Dialog::About));
    app.deliver(consent_request("claude-code"));
    let first = app.peer();
    app.reconnect();
    assert!(app.dialog.as_ref().is_none());
    app.show_dialog(area, 1, Vec::new());
    assert_eq!(asking(&app), None);
    app.deliver(consent_request("claude-code"));
    let second = app.peer();
    app.reconnect();
    assert!(app.dialog.as_ref().is_none());
    app.show_dialog(area, 1, Vec::new());
    assert_eq!(asking(&app), None);
    // Each new connection's frames send its first focus, prefs and pace:
    // no consent answer is among them.
    let answers = |sent: Vec<ClientMsg>| -> Vec<ClientMsg> {
        sent.into_iter()
            .filter(|m| matches!(m, ClientMsg::Consent { .. }))
            .collect()
    };
    assert_eq!(answers(first.sent()), [], "no answer on a reconnect");
    assert_eq!(answers(second.sent()), [], "no answer on a reconnect");
    assert_eq!(answers(app.take_sent()), [], "nor to the new server");
}

#[test]
fn closing_the_window_answers_not_now_once() {
    use eframe::App as _;
    // Not live: connected, but not welcomed yet.
    let open = |live: bool| {
        let mut app = if live {
            ClientApp::for_test()
        } else {
            ClientApp::for_test_connecting()
        };
        app.settle();
        app.deliver(consent_request("claude-code"));
        assert_eq!(asking(&app), Some("claude-code"));
        app
    };
    // The window closes with the dialog open.
    let mut app = open(true);
    app.on_exit();
    assert_eq!(
        app.take_sent(),
        vec![not_now("claude-code"), ClientMsg::Detach]
    );
    app.on_exit();
    assert_eq!(app.take_sent(), Vec::new(), "once");
    // Closed unanswered, then the window: one Not now.
    let mut app = open(true);
    app.close_dialog();
    assert_eq!(app.take_sent(), vec![not_now("claude-code")]);
    app.on_exit();
    assert_eq!(app.take_sent(), vec![ClientMsg::Detach]);
    // Answered, then the window: the answer only.
    let mut app = open(true);
    app.show_dialog(super::super::test_support::AREA, 3, Vec::new());
    app.show_dialog(
        super::super::test_support::AREA,
        1,
        vec![press(Key::Escape)],
    );
    app.on_exit();
    assert_eq!(
        app.take_sent(),
        vec![not_now("claude-code"), ClientMsg::Detach]
    );
    // A reconnect between: nothing for the old server's request.
    let mut app = open(true);
    let old = app.peer();
    app.reconnect();
    app.on_exit();
    assert_eq!(old.sent(), Vec::new(), "nothing to the old server");
    assert_eq!(app.take_sent(), vec![ClientMsg::Detach]);
    // Not welcomed yet: nothing to answer.
    let mut app = open(false);
    app.close_dialog();
    app.on_exit();
    assert_eq!(app.take_sent(), vec![ClientMsg::Detach]);
}

/// The consent wiring through whole window frames (the frame entry of
/// `test_support`, with the keys, chrome and drain in front of the dialogs),
/// where the tests above run `dialogs()` alone.
mod in_frames {
    use super::*;

    /// Frames until the open consent dialog is armed: a dialog the user did
    /// not open takes no answer for its first moments.
    fn armed(app: &mut ClientApp) {
        for _ in 0..4 {
            app.frame(FrameIn::idle().after(0.5));
        }
    }

    #[test]
    fn a_consent_request_behind_another_dialog_opens_when_it_closes() {
        let mut app = ClientApp::for_test();
        app.settle();
        assert!(app.open_dialog(Dialog::About));
        // Two requests for one adapter: the latest waits, once.
        app.deliver(consent_request("claude-code"));
        app.deliver(consent_request("claude-code"));
        app.frame(FrameIn::idle());
        assert!(matches!(app.dialog.as_ref(), Some(Dialog::About)));
        // Escape closes About; the next frame opens the request.
        app.frame(vec![press(Key::Escape)]);
        app.frame(FrameIn::idle());
        assert_eq!(asking(&app), Some("claude-code"), "opens when About closes");
        // A request for the adapter being asked about, while its dialog is
        // showing, is dropped: it is not asked again after the answer.
        app.deliver(consent_request("claude-code"));
        armed(&mut app);
        app.frame(vec![press(Key::Escape)]);
        assert_eq!(app.take_sent(), vec![not_now("claude-code")]);
        app.frame(FrameIn::idle());
        assert_eq!(asking(&app), None, "asked once");
    }

    #[test]
    fn closing_the_window_answers_not_now() {
        use eframe::App as _;
        let mut app = ClientApp::for_test();
        app.settle();
        app.deliver(consent_request("claude-code"));
        app.frame(FrameIn::idle());
        assert_eq!(asking(&app), Some("claude-code"));
        // A waiting request is not answered: it never showed.
        app.deliver(consent_request("other-agent"));
        app.on_exit();
        assert_eq!(
            app.take_sent(),
            vec![not_now("claude-code"), ClientMsg::Detach]
        );
    }

    #[test]
    fn a_consent_dialog_lays_out_again_after_the_font_atlas_changes() {
        let mut app = ClientApp::for_test();
        app.settle();
        app.deliver(consent_request("claude-code"));
        let addition = "{ \"hooks\": {} }";
        armed(&mut app);
        let drawn = app.frame(FrameIn::idle());
        let (first, _) = text(&drawn, addition);
        let drawn = app.frame(FrameIn::idle());
        let (again, _) = text(&drawn, addition);
        assert!(
            std::sync::Arc::ptr_eq(&first, &again),
            "an unchanged atlas keeps the laid-out galley"
        );
        // The atlas fills while the dialog is open (other text elsewhere in
        // the window), then egui rebuilds it: it refills only with the
        // dialog's own glyphs, as many as when the dialog laid out (new font
        // data does it: the same definitions again rebuild nothing).
        let many: String = ('!'..='~').chain('\u{a1}'..='\u{17f}').collect();
        app.ctx.fonts_mut(|f| {
            f.layout_no_wrap(many, egui::FontId::proportional(15.0), egui::Color32::WHITE)
        });
        app.frame(FrameIn::idle());
        let mut fonts = egui::FontDefinitions::default();
        for data in fonts.font_data.values_mut() {
            std::sync::Arc::make_mut(data).tweak.scale = 1.1;
        }
        app.ctx.set_fonts(fonts);
        app.frame(FrameIn::idle());
        let drawn = app.frame(FrameIn::idle());
        let (after, _) = text(&drawn, addition);
        assert!(
            !std::sync::Arc::ptr_eq(&first, &after),
            "the galley points into the old atlas"
        );
    }
}

#[test]
fn the_name_dialog_s_field_takes_the_field_fill_and_edge() {
    let mut app = ClientApp::for_test();
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    assert!(app.open_dialog(Dialog::NewWorkspace {
        folder: Box::default(),
        text: "api".to_owned(),
    }));
    // Move focus past both fields.
    app.show_dialog(AREA, 2, Vec::new());
    for _ in 0..2 {
        app.show_dialog(AREA, 2, vec![press(Key::Tab)]);
    }
    let out = app.show_dialog(AREA, 1, Vec::new());
    let c = app.chrome;
    let dialog = super::super::test_support::dialog_rect(&app);
    let edges: Vec<_> = super::super::test_support::shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) if r.fill == c.field && dialog.contains_rect(r.rect) => {
                Some(r.stroke)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        edges,
        vec![egui::Stroke::new(crate::chrome::EDGE_W, c.field_edge); 2],
        "the name and folder fields, unfocused"
    );
}

/// The fill of the button labelled `label`, and the colour of its label.
fn button_look(out: &egui::FullOutput, label: &str) -> (egui::Color32, egui::Color32) {
    let at = button(out, label);
    let all = super::super::test_support::shapes(out);
    let fill = all
        .iter()
        .find_map(|s| match s {
            egui::Shape::Rect(r) if r.rect == at => Some(r.fill),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label:?} has a frame"));
    let ink = all
        .iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == label => {
                Some(t.override_text_color.unwrap_or_else(|| {
                    match t.galley.job.sections[0].format.color {
                        egui::Color32::PLACEHOLDER => t.fallback_color,
                        own => own,
                    }
                }))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label:?} is drawn"));
    (fill, ink)
}

#[test]
fn rename_is_the_accent() {
    // A name dialog's confirm is its main action and not destructive.
    for (d, ok) in [
        (
            Dialog::Rename {
                tab: witty_protocol::TabId::from(7),
                text: "logs".into(),
            },
            "Rename",
        ),
        (
            Dialog::NewWorkspace {
                text: "api".into(),
                folder: Box::default(),
            },
            "Create",
        ),
    ] {
        let mut app = ClientApp::for_test();
        crate::chrome::apply_style(&app.ctx, &app.chrome);
        assert!(app.open_dialog(d));
        let out = app.show_dialog(AREA, 4, Vec::new());
        let c = app.chrome;
        assert_eq!(button_look(&out, ok), (c.accent, c.accent_text), "{ok}");
        let (cancel, _) = button_look(&out, "Cancel");
        assert_eq!(cancel, c.button, "{ok}: Cancel");
    }
}

#[test]
fn a_destructive_confirm_is_not_the_accent() {
    // The accent never invites a risky click: no shape of a destructive
    // confirm's dialog takes it.
    let openers: [(&str, Opener); 3] = [
        ("Restart server", ClientApp::ask_restart_server),
        ("Quit and End Everything", |a| {
            assert!(a.open_dialog(quit_all_dialog()));
        }),
        ("Reopen and Run", |a| {
            let d = rerun_dialog(&closed(1, Some("make")), "make", None, None);
            assert!(a.open_dialog(d));
        }),
    ];
    for (ok, open) in openers {
        let mut app = ClientApp::for_test();
        crate::chrome::apply_style(&app.ctx, &app.chrome);
        open(&mut app);
        let out = app.show_dialog(AREA, 4, Vec::new());
        let c = app.chrome;
        let (fill, _) = button_look(&out, ok);
        assert_eq!(fill, c.button, "{ok}");
        let accented = super::super::test_support::shapes(&out)
            .into_iter()
            .filter(|s| matches!(s, egui::Shape::Rect(r) if r.fill == c.accent))
            .count();
        assert_eq!(accented, 0, "{ok}");
    }
}

#[test]
fn new_workspace_checks_the_selected_directory_before_creating() {
    use crate::app::test_support::FakeFiles;
    use crate::command::Command;
    use witty_preview::{FileFacts, FileKind};
    let mut app = with_workspace();
    let folder = "/repos/my project";
    app.files = FakeFiles::with(&[(
        folder,
        Some(FileFacts {
            kind: FileKind::Folder,
            mime: None,
        }),
    )]);
    app.run(Command::NewWorkspace);
    app.show_dialog(AREA, 3, vec![]);
    app.take_sent();
    app.show_dialog(AREA, 1, vec![egui::Event::Text("Project".into())]);
    app.show_dialog(AREA, 2, vec![press(Key::Tab)]);
    app.show_dialog(AREA, 1, vec![egui::Event::Text(folder.into())]);
    app.show_dialog(AREA, 1, vec![press(Key::Enter)]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while app.dialog.is_open() && std::time::Instant::now() < deadline {
        app.show_dialog(AREA, 1, vec![]);
    }
    let sent = app.take_sent();
    assert!(
        matches!(sent.as_slice(),
        [ClientMsg::CreateWorkspaceIn {name:Some(name), directory, ..}] if name == "Project" && directory.as_str() == folder),
        "{sent:?}"
    );
}
