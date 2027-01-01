//! The text carried across a relaunch: the clipboard, read and handed on.

use super::*;

// The text carried across a relaunch.

#[test]
fn the_clipboard_fd_is_read_and_set_at_start() {
    // What the relaunched window's command line handed over (`--clipboard-fd`, read by `apps/client`).
    let handed = CarriedText::from_bytes(
        &CarriedText {
            clipboard: Some("copied".into()),
            primary: Some("selected".into()),
        }
        .to_bytes(),
    )
    .expect("the bytes read back");
    let mut app = ClientApp::for_test();
    app.upgrade = UpgradeUi::new(Some(Handed {
        text: handed,
        clipboard_set: false,
    }));
    let out = app.frame(FrameIn::idle());
    let commands = &out.platform_output.commands;
    assert!(
        commands.contains(&OutputCommand::CopyText("copied".into())),
        "{commands:?}"
    );
    assert!(
        commands.contains(&OutputCommand::TextSelectionSettled("selected".into())),
        "{commands:?}"
    );
    // Once: the next frame sets nothing.
    let out = app.frame(FrameIn::idle());
    assert_eq!(out.platform_output.commands, []);
    // Set by this window now: a later relaunch carries it on while the clipboard still holds it.
    assert_eq!(app.upgrade.copied(), Some("copied"));
}

#[test]
fn a_clipboard_set_before_the_window_opened_is_only_remembered() {
    let mut app = ClientApp::for_test();
    app.upgrade = UpgradeUi::new(Some(Handed {
        text: CarriedText {
            clipboard: Some("copied".into()),
            primary: None,
        },
        clipboard_set: true,
    }));
    // Setting it again could replace what another program copied since.
    let out = app.frame(FrameIn::idle());
    assert_eq!(out.platform_output.commands, []);
    assert_eq!(app.upgrade.copied(), Some("copied"));
}

#[test]
fn a_text_copied_past_the_terminal_is_remembered_too() {
    let mut app = showing();
    app.ctx.copy_text("a branch name".into());
    app.frame(FrameIn::idle());
    assert_eq!(app.upgrade.copied(), Some("a branch name"));
}

#[test]
fn closing_a_pane_of_a_split_tab_names_its_tab() {
    let mut app = ClientApp::for_test();
    let mut ws = split(SplitDir::Right, term(1), term(2));
    ws.tabs[0].title = WireName::cut("editor");
    app.show(ws);
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("x"),
    });
    app.run(Command::CloseTerminal(term(2)));
    let Some(Dialog::Confirm { text, .. }) = app.dialog.as_ref() else {
        panic!("a confirmation");
    };
    assert_eq!(text, &format!("{ABORTED_CLOSE} This ends:\n  editor\n"));
}

#[test]
fn a_relaunch_says_whether_the_clipboard_still_held_the_copied_text() {
    // Another program copied since.
    let fake = FakeUpgrade::default();
    let mut app = showing();
    relaunching(&mut app, &fake, "ours");
    app.frame(vec![egui::Event::Paste("theirs".into())]);
    app.relaunch_for_test(None);
    // No answer from the clipboard (empty, or the window hidden): not known to hold it.
    let mut app = showing();
    relaunching(&mut app, &fake, "ours");
    app.relaunch_for_test(None);
    // Still ours (egui hands a paste over with `\n` line ends).
    let mut app = showing();
    relaunching(&mut app, &fake, "line one\r\nline two");
    app.frame(vec![egui::Event::Paste("line one\nline two".into())]);
    app.relaunch_for_test(None);
    let copied: Vec<_> = fake
        .relaunched
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.copied.clone())
        .collect();
    let says = |text: &str, held| {
        Some(Copied {
            text: text.into(),
            held,
        })
    };
    assert_eq!(
        copied,
        [
            says("ours", false),
            says("ours", false),
            says("line one\r\nline two", true),
        ]
    );
}

/// An old window that copied "ours", got `Relaunch` and has its token, whose clipboard read was asked at the
/// returned moment.
fn waiting_for_the_clipboard(fake: &FakeUpgrade) -> (ClientApp, Instant) {
    let mut app = showing();
    relaunching(&mut app, fake, "ours");
    let mut r = app.upgrade.take_relaunch().expect("a relaunch waits");
    r.token_ready_for_test(None);
    let asked = r.clipboard_asked_at().expect("the clipboard was asked");
    app.upgrade.relaunching(r);
    (app, asked)
}

#[test]
fn a_relaunch_waits_for_the_clipboard_until_its_read_wait() {
    let fake = FakeUpgrade::default();
    let (mut app, asked) = waiting_for_the_clipboard(&fake);
    let r = app.upgrade.take_relaunch().expect("a relaunch waits");
    app.advance_relaunch(
        r,
        asked + CLIPBOARD_READ_WAIT.saturating_sub(Duration::from_millis(1)),
    );
    app.flush_worker();
    assert_eq!(fake.relaunched.lock().unwrap().len(), 0, "still waiting");
    assert!(app.upgrade.holds_input());
    let r = app.upgrade.take_relaunch().expect("it waits on");
    app.advance_relaunch(r, asked + CLIPBOARD_READ_WAIT);
    app.flush_worker();
    let sent = fake.relaunched.lock().unwrap();
    assert_eq!(sent.len(), 1, "the wait passed");
    assert!(sent[0].copied.as_ref().is_some_and(|c| !c.held));
}

/// `app`'s relaunch gave up its read and failed; its terminal is back in use.
fn failed_after_a_given_up_read(fake: &FakeUpgrade, app: &mut ClientApp, asked: Instant) {
    let r = app.upgrade.take_relaunch().expect("a relaunch waits");
    app.advance_relaunch(r, asked + CLIPBOARD_READ_WAIT);
    app.flush_worker();
    assert_eq!(fake.relaunched.lock().unwrap().len(), 1);
    assert!(!app.upgrade.holds_input(), "the failure ended the overlay");
    // The window reached a server again (the new build's).
    app.server = Server::Live(Connection::pair().0);
    app.take_sent();
}

fn pastes(sent: &[ClientMsg]) -> Vec<&ClientMsg> {
    sent.iter()
        .filter(|m| matches!(m, ClientMsg::Paste { .. }))
        .collect()
}

#[test]
fn a_late_clipboard_answer_after_a_failed_relaunch_reaches_no_terminal() {
    let fake = FakeUpgrade::default();
    let (mut app, asked) = waiting_for_the_clipboard(&fake);
    failed_after_a_given_up_read(&fake, &mut app, asked);
    // The user pastes; egui answers with the relaunch's late answer first.
    app.run(Command::Paste(term(1)));
    app.frame(vec![egui::Event::Paste("old".into())]);
    assert_eq!(pastes(&app.take_sent()), Vec::<&ClientMsg>::new());
    // The one late answer is all that was swallowed.
    app.frame(vec![egui::Event::Paste("second".into())]);
    assert_eq!(pastes(&app.take_sent()).len(), 1);
}

#[test]
fn a_paste_after_the_stale_bound_is_pasted() {
    let fake = FakeUpgrade::default();
    let (mut app, asked) = waiting_for_the_clipboard(&fake);
    failed_after_a_given_up_read(&fake, &mut app, asked);
    app.run(Command::Paste(term(1)));
    app.frame(FrameIn::new(vec![egui::Event::Paste("late".into())]).at(1.0e6));
    let sent = app.take_sent();
    assert_eq!(pastes(&sent).len(), 1);
}
