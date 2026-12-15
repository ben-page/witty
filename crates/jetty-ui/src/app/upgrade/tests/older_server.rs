//! The older server's window under `Upgrading`, `Relaunch` and `UpgradeAborted`: the overlay, the abort, and
//! what the window keeps or sends meanwhile.

use super::*;

// The older server's window while the upgrade runs: open dialogs go unanswered and no input is sent.

/// A dialog's name, and what opens it (whether it opened).
type Opener<'a> = (&'a str, &'a dyn Fn(&mut ClientApp) -> bool);

#[test]
fn upgrading_shows_the_overlay_and_drops_every_dialog_unanswered() {
    let held = |app: &mut ClientApp| {
        app.open_dialog(Dialog::Held {
            term: term(1),
            command: "make deploy".into(),
            label: "Run \"make deploy\" again in build?".into(),
        })
    };
    let end_workspace = |app: &mut ClientApp| {
        app.run(Command::EndWorkspace(WorkspaceId::from(5)));
        app.dialog.is_open()
    };
    let consent = |app: &mut ClientApp| {
        let mut view = jetty_protocol::ConsentView::default();
        view.adapter = WireText::cut("claude_code");
        view.agent_name = WireName::cut("Claude Code");
        app.deliver(ServerMsg::ConsentRequest(view));
        // A second request waits behind the dialog.
        let mut other = jetty_protocol::ConsentView::default();
        other.adapter = WireText::cut("codex");
        app.deliver(ServerMsg::ConsentRequest(other));
        matches!(app.dialog.as_ref(), Some(Dialog::Consent(_)))
    };
    let settings = |app: &mut ClientApp| {
        app.run(Command::OpenSettings);
        let Some(Dialog::Settings(d)) = app.dialog.as_mut() else {
            return false;
        };
        d.draft.set(
            entry("colors.scheme").expect("entry"),
            SettingValue::Str("gruvbox-dark".into()),
        );
        app.preview_settings();
        assert_eq!(app.settings.get().colors.name(), "gruvbox-dark");
        true
    };
    let openers: [Opener<'_>; 4] = [
        ("held", &held),
        ("end workspace", &end_workspace),
        ("consent", &consent),
        ("settings", &settings),
    ];
    for (what, open) in openers {
        let mut app = showing();
        let before = app.settings.get().colors.name().to_owned();
        assert!(open(&mut app), "{what}: the dialog opens");
        app.take_sent();
        app.deliver(ServerMsg::Upgrading);
        assert!(!app.dialog.is_open(), "{what}: the dialog went");
        assert_eq!(app.take_sent(), Vec::new(), "{what}: unanswered");
        assert_eq!(app.take_saved(), Vec::new(), "{what}: nothing saved");
        assert_eq!(
            app.settings.get().colors.name(),
            before,
            "{what}: a previewed setting is put back"
        );
        // The overlay is drawn over the window, the banner is not, and nothing waits to open.
        let out = app.frame(FrameIn::idle());
        super::super::super::test_support::text(&out, OVERLAY_TITLE);
        super::super::super::test_support::text(&out, OVERLAY_TEXT);
        assert_eq!(app.current_banner(), None, "{what}");
        assert!(!app.dialog.is_open(), "{what}: no queued request opens");
        assert_eq!(app.take_sent(), Vec::new(), "{what}");
    }
}

#[test]
fn input_after_upgrading_is_not_sent() {
    let mut app = showing();
    // Mid-drag on a selection when the upgrade starts.
    let at = egui::pos2(40.0, 40.0);
    app.press_at(at);
    app.move_to(egui::pos2(120.0, 60.0));
    app.take_sent();
    app.deliver(ServerMsg::Upgrading);
    assert!(app.pointer.selection_drag().is_none(), "the drag ended");
    // Typing, a paste, Enter, a shortcut (New Tab), a click and a command: none of it goes out.
    app.frame(vec![text("rm -rf build"), press(Key::Enter)]);
    app.frame(vec![egui::Event::Paste("make deploy\n".into())]);
    app.frame(vec![crate::test_events::press_with(
        Key::T,
        egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
    )]);
    app.release_at(egui::pos2(120.0, 60.0));
    app.press_at(at);
    app.release_at(at);
    app.run(Command::NewTab);
    app.run(Command::CloseTab(TabId::from(2)));
    app.run(Command::OpenSettings);
    assert_eq!(app.take_sent(), Vec::new());
    assert!(!app.dialog.is_open(), "no dialog opens under the overlay");
    // Closing the window still detaches it: the old server lets `Detach` through.
    app.send(ClientMsg::Detach);
    assert_eq!(app.take_sent(), [ClientMsg::Detach]);

    // The upgrade aborted: the window serves again.
    let mut app = showing();
    app.deliver(ServerMsg::Upgrading);
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("The upgrade did not finish."),
    });
    app.frame(vec![text("ls")]);
    assert!(
        app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Text { term: t, .. } if *t == term(1))),
        "typing reaches the shell again"
    );
}

// The relaunch.

#[test]
fn a_relaunch_hands_the_new_client_its_target_token_and_clipboard() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    app.upgrader = Arc::new(fake.clone());
    // What the window copied and selected last, as the server answered it.
    app.selection.copy_requested(CopyTarget::Clipboard);
    app.deliver(ServerMsg::SelectedText {
        text: WireText::cut("first copy"),
    });
    app.selection.copy_requested(CopyTarget::Clipboard);
    app.deliver(ServerMsg::SelectedText {
        text: WireText::cut("copied"),
    });
    app.selection.copy_requested(CopyTarget::Primary);
    app.deliver(ServerMsg::SelectedText {
        text: WireText::cut("selected"),
    });
    app.deliver(ServerMsg::Upgrading);
    app.deliver(ServerMsg::Relaunch {
        exe: WirePath::new("/opt/jetty-new/jetty").expect("a path"),
        args: WireVec::cut(vec![
            WireText::cut("--attach-workspace"),
            WireText::cut("5"),
        ]),
    });
    // The server hangs up after `Relaunch`: the window says nothing of a stopped server meanwhile.
    app.peer().end(ConnState::ServerGone);
    app.drain();
    assert_eq!(app.current_banner(), None);
    assert!(app.upgrade.holds_input());
    // The clipboard, read back, still holds what this window copied: the window owns it.
    app.frame(vec![egui::Event::Paste("copied".into())]);
    let token = ActivationToken::new("tok-relaunch").expect("a token");
    app.relaunch_for_test(Some(token.clone()));
    app.flush_worker();
    assert_eq!(
        *fake.relaunched.lock().unwrap(),
        [Relaunch {
            exe: "/opt/jetty-new/jetty".into(),
            args: vec!["--attach-workspace".into(), "5".into()],
            activation_token: Some(token),
            // The primary selection is never carried: egui cannot read it back to tell who owns it.
            carried: CarriedText {
                clipboard: Some("copied".into()),
                primary: None,
            },
        }]
    );
    // The `exec` failed: the window says why, and takes input again.
    let (text, _) = app.current_banner().expect("a banner");
    assert!(
        text.starts_with("Could not reopen this window as the new version: no exec in a test."),
        "{text}"
    );
    assert!(!app.upgrade.holds_input());
}

// An aborted upgrade, in the old windows (ADR-0037, "Nothing runs unseen").

#[test]
fn upgrade_aborted_shows_the_warning_and_closes_confirm_with_the_list() {
    let mut app = showing();
    app.deliver(ServerMsg::Upgrading);
    let why = "The upgrade to the new build did not finish (an abort injected at state). This window \
               and its terminals stay with the build they run on.";
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut(why),
    });
    let (warning, action) = app.current_banner().expect("the warning");
    assert_eq!(warning, format!("{why} {ABORTED_TAIL}"));
    assert_eq!(action, BannerAction::None);
    let out = app.frame(FrameIn::idle());
    super::super::super::test_support::text(&out, &warning);
    app.take_sent();

    // Close Window asks, listing the tabs, and ends the workspace on OK; nothing goes before.
    app.run(Command::CloseWindow);
    let Some(Dialog::Confirm { text, ok, then }) = app.dialog.as_ref() else {
        panic!("a confirmation");
    };
    assert!(text.starts_with(ABORTED_CLOSE), "{text}");
    assert!(
        text.contains("  build\n") && text.contains("  notes\n"),
        "{text}"
    );
    assert_eq!(*ok, "End Workspace");
    assert!(matches!(then, Confirmed::Send(m)
        if m == &[ClientMsg::EndWorkspace { workspace: WorkspaceId::from(5) }]));
    assert_eq!(app.take_sent(), Vec::new(), "no Detach");
    app.close_dialog();

    // Closing an idle tab asks too, naming it.
    app.run(Command::CloseTab(TabId::from(2)));
    let Some(Dialog::Confirm { text, then, .. }) = app.dialog.as_ref() else {
        panic!("a confirmation");
    };
    assert_eq!(text, &format!("{ABORTED_CLOSE} This ends:\n  notes\n"));
    assert!(matches!(then, Confirmed::Send(m)
        if m == &[ClientMsg::CloseTab { tab: TabId::from(2) }]));
    app.close_dialog();
    // So does closing a pane.
    app.run(Command::CloseTerminal(term(1)));
    let Some(Dialog::Confirm { text, then, .. }) = app.dialog.as_ref() else {
        panic!("a confirmation");
    };
    assert_eq!(text, &format!("{ABORTED_CLOSE} This ends:\n  build\n"));
    assert!(matches!(then, Confirmed::Send(m)
        if m == &[ClientMsg::CloseTerminal { term: term(1) }]));
    assert_eq!(app.take_sent(), Vec::new());
}

#[test]
fn new_window_and_detach_are_off_after_an_abort() {
    let mut app = showing();
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("The upgrade did not finish."),
    });
    app.run(Command::NewWindow);
    app.run(Command::MoveTabToNewWindow(TabId::from(2)));
    // A window the server asks for does not open either.
    app.deliver(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(9),
    });
    assert!(
        app.windows
            .next_launch_for_test(Some("tok".into()))
            .is_none(),
        "no window opens"
    );
    assert_eq!(
        app.notice.as_ref().map(|(t, _)| t.as_str()),
        Some(NO_NEW_WINDOW)
    );
    // Close Window does not detach: it asks to end the workspace instead.
    app.run(Command::CloseWindow);
    assert!(app.dialog.is_open());
    assert_eq!(
        app.take_sent(),
        Vec::new(),
        "no MoveTabToNewWindow, no Detach"
    );
    app.close_dialog();
    // Nor does the window's close button: its close is cancelled, and it asks the same.
    let out = app.frame(FrameIn::idle().closing());
    let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(
        commands.contains(&egui::ViewportCommand::CancelClose),
        "{commands:?}"
    );
    assert!(matches!(
        app.dialog.as_ref(),
        Some(Dialog::Confirm { text, .. }) if text.starts_with(ABORTED_CLOSE)
    ));
    assert!(!app.take_sent().contains(&ClientMsg::Detach));
    app.close_dialog();

    // Nothing else leaves its terminals in a workspace no window shows: moves to another workspace, a tab
    // dropped outside the window, or (switcher mode) a workspace switch.
    app.notice = None;
    app.run(Command::MoveTabToWorkspace(
        TabId::from(2),
        crate::WorkspaceChoice::New,
    ));
    assert_eq!(app.take_sent(), Vec::new(), "no MoveTabToWorkspace");
    app.poll_upgrade();
    assert_eq!(
        app.notice.as_ref().map(|(t, _)| t.as_str()),
        Some(NO_DETACH)
    );
    app.run(Command::MovePaneToWorkspace(
        term(1),
        crate::WorkspaceChoice::New,
    ));
    app.send(ClientMsg::DropTabOutside {
        tab: TabId::from(2),
    });
    app.settings.get_mut().workspaces.window_mode = jetty_config::WindowMode::Switcher;
    app.run(Command::OpenWorkspace(WorkspaceId::from(9)));
    app.run(Command::NewWorkspace);
    app.send(ClientMsg::SwitchWorkspace {
        to: AttachTo::Workspace(WorkspaceId::from(9)),
        launch: None,
    });
    assert_eq!(app.take_sent(), Vec::new(), "no move, drop or switch");
}

/// An update of terminal 1's 80 × 24 screen, numbered `seq`.
fn update_of_1(seq: u64) -> ServerMsg {
    let mut u = jetty_protocol::TermUpdate::default();
    u.term = term(1);
    u.seq = seq;
    u.cols = 80;
    u.rows = 24;
    u.row_starts = Some(
        (0..24)
            .map(|l| jetty_protocol::Pos::new(jetty_protocol::ScreenView::Primary, l, 0))
            .collect(),
    );
    ServerMsg::TermUpdate(u)
}

#[test]
fn held_acks_pace_and_size_go_out_after_an_abort() {
    // A window that has drawn nothing yet: its refresh rate and pane sizes are still to be sent.
    let mut app = ClientApp::for_test();
    let mut ws = tabs(&[(1, 1)], 0);
    ws.id = WorkspaceId::from(5);
    app.show(ws);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    app.mirror.focus(term(1));
    // An update arrives, then the upgrade starts; the window draws it under the overlay.
    app.deliver(update_of_1(41));
    app.deliver(ServerMsg::Upgrading);
    app.frame(FrameIn::idle().screen(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(900.0, 600.0),
    )));
    assert_eq!(app.take_sent(), Vec::new(), "held under the overlay");
    // No user input meanwhile either.
    app.frame(
        FrameIn::new(vec![text("ls"), press(Key::Enter)]).screen(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 600.0),
        )),
    );
    assert_eq!(app.take_sent(), Vec::new());
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("The upgrade did not finish."),
    });
    app.frame(FrameIn::idle().screen(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(900.0, 600.0),
    )));
    let sent = app.take_sent();
    assert!(
        sent.iter()
            .any(|m| matches!(m, ClientMsg::FrameDone { seq: 41, .. })),
        "the held ack goes: {sent:?}"
    );
    assert!(
        sent.iter().any(|m| matches!(m, ClientMsg::Pace { .. })),
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .any(|m| matches!(m, ClientMsg::Resize { term: t, .. } if *t == term(1))),
        "the size it took under the overlay: {sent:?}"
    );
    assert!(
        !sent.iter().any(|m| matches!(
            m,
            ClientMsg::Text { .. } | ClientMsg::Key { .. } | ClientMsg::Paste { .. }
        )),
        "nothing typed under the overlay: {sent:?}"
    );
}

#[test]
fn a_server_gone_under_the_overlay_leaves_it_and_reconnects_without_starting_one() {
    let mut app = showing();
    app.deliver(ServerMsg::Upgrading);
    app.peer().end(ConnState::ServerGone);
    app.drain();
    app.poll_upgrade();
    assert!(!app.upgrade.holds_input(), "the overlay went");
    assert_eq!(
        app.current_banner(),
        Some((
            "The Jetty server stopped.".to_owned(),
            BannerAction::Reconnect
        ))
    );
    // Restart, right after: the keeper may be handing the terminals to the new server; none is started.
    let asked = connects_to(&mut app, || Connection::pair().0);
    app.banner_clicked(BannerAction::Reconnect, true, false);
    app.await_connect();
    assert_eq!(
        *asked.lock().unwrap(),
        [(AttachTo::Default, crate::conn::ServerStart::Never)]
    );
    // Once [`AWAIT_SERVER`] has passed, a reconnect may start one again.
    assert_eq!(
        app.upgrade
            .reconnect_start(std::time::Instant::now() + crate::AWAIT_SERVER),
        crate::conn::ServerStart::IfNoneAnswers
    );
}

/// The bound is measured from the instant the overlay went up, which the test reads from the app: a clock read after
/// `deliver` would trail it on a loaded machine and make the first call land at the bound.
#[test]
fn a_silent_upgrade_leaves_the_overlay_after_its_bound() {
    let mut app = showing();
    app.deliver(ServerMsg::Upgrading);
    let since = app.upgrade.upgrading_since().expect("the overlay is up");
    app.leave_silent_upgrade(since + UPGRADING_WAIT.saturating_sub(Duration::from_millis(1)));
    assert!(app.upgrade.holds_input(), "not yet");
    app.leave_silent_upgrade(since + UPGRADING_WAIT);
    assert!(!app.upgrade.holds_input(), "the overlay went");
    assert_eq!(
        app.notice.as_ref().map(|(t, _)| t.as_str()),
        Some(UPGRADE_SILENT)
    );
    assert_eq!(
        UPGRADING_WAIT,
        Duration::from_secs(30),
        "past the server's 10 + 10 + 2 + 1 s"
    );
    // The window serves again.
    app.frame(vec![text("ls")]);
    assert!(
        app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Text { .. }))
    );
}

#[test]
fn no_window_opens_during_an_upgrade() {
    let mut app = showing();
    // Queued just before: dropped with the old server's launches.
    app.deliver(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(9),
    });
    app.deliver(ServerMsg::Upgrading);
    assert!(
        app.windows
            .next_launch_for_test(Some("tok".into()))
            .is_none()
    );
    // Asked for under the overlay (a menu clicked in its first frame, the server's last word): refused.
    app.run(Command::NewWindow);
    app.queue_launch(crate::WindowTarget::Workspace(WorkspaceId::from(9)));
    assert!(
        app.windows
            .next_launch_for_test(Some("tok".into()))
            .is_none(),
        "a window started now would find no server and start one"
    );
}

// The window under the overlay keeps no bookkeeping of what it could not send.

/// A window showing tab 1 that last told the server it was unfocused, under the overlay (`Upgrading`), with focus
/// moved to terminal 2, the window focused and terminal 1 Done: what a frame would report and mark.
fn changed_under_the_overlay() -> ClientApp {
    use jetty_protocol::{StatusView, TerminalView};
    let mut app = showing();
    app.upgrader = Arc::new(FakeUpgrade::default());
    app.frame(FrameIn::idle().focused(false));
    app.take_sent();
    app.deliver(ServerMsg::Upgrading);
    app.mirror.focus(term(2));
    let mut v = TerminalView::default();
    v.id = term(1);
    v.status = StatusView::Done;
    app.mirror.insert_status(v);
    app.frame(FrameIn::idle().focused(true));
    app.frame(FrameIn::idle().focused(true).hidden());
    assert_eq!(
        app.take_sent(),
        Vec::new(),
        "nothing goes under the overlay"
    );
    app
}

#[test]
fn seen_marks_and_focus_reports_under_the_overlay_go_out_after_an_abort() {
    let mut app = changed_under_the_overlay();
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("The upgrade did not finish."),
    });
    app.frame(FrameIn::idle().focused(true));
    let sent = app.take_sent();
    assert!(
        sent.contains(&ClientMsg::WindowFocused { focused: true }),
        "{sent:?}"
    );
    assert!(
        sent.iter().any(
            |m| matches!(m, ClientMsg::FocusReport { term: t, focused: true } if *t == term(2))
        ),
        "{sent:?}"
    );
    assert!(
        sent.contains(&ClientMsg::MarkSeen { term: term(1) }),
        "{sent:?}"
    );
}

#[test]
fn a_relaunch_under_the_overlay_sends_no_focus_report_or_seen_mark() {
    let mut app = changed_under_the_overlay();
    app.deliver(ServerMsg::Relaunch {
        exe: WirePath::new("/opt/jetty-new/jetty").expect("a path"),
        args: WireVec::cut(Vec::new()),
    });
    app.frame(FrameIn::idle().focused(true));
    app.frame(FrameIn::idle().focused(true));
    assert_eq!(app.take_sent(), Vec::new());
}

// An older server that did not keep the layout closes every window but one.

/// The window's root viewport commands in `out`.
fn viewport_commands(out: &egui::FullOutput) -> Vec<egui::ViewportCommand> {
    out.viewport_output
        .get(&egui::ViewportId::ROOT)
        .map_or_else(Vec::new, |v| v.commands.clone())
}

#[test]
fn an_old_window_told_window_closed_under_the_overlay_exits_without_a_launch_or_a_server() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    app.upgrader = Arc::new(fake.clone());
    let opened = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&opened);
    app.open_window = Arc::new(move |l: super::super::super::WindowLaunch| {
        seen.lock().unwrap().push(l.target);
        Ok(())
    });
    let asked = connects_to(&mut app, || Connection::pair().0);
    // A window asked for just before the upgrade, one asked for under the overlay, then the close.
    let peer = app.peer();
    peer.deliver(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(9),
    });
    peer.deliver(ServerMsg::Upgrading);
    peer.deliver(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(10),
    });
    peer.deliver(ServerMsg::WindowClosed);
    let out = app.frame(FrameIn::idle());
    assert_eq!(app.conn_state(), Some(ConnState::Closed));
    let commands = viewport_commands(&out);
    assert!(
        commands.contains(&egui::ViewportCommand::Close),
        "the window closes: {commands:?}"
    );
    assert!(
        !commands.contains(&egui::ViewportCommand::CancelClose),
        "nothing holds the close"
    );
    app.exit_within(Duration::from_secs(5), Duration::from_secs(5));
    assert!(!app.dialog.is_open(), "no confirmation");
    assert_eq!(*opened.lock().unwrap(), [], "no window opened");
    assert_eq!(*asked.lock().unwrap(), [], "no connect, so no server start");
    assert!(
        fake.relaunched.lock().unwrap().is_empty(),
        "no relaunch, so no text carried"
    );
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Detach)),
        "the server closed it: nothing to detach from"
    );
}
