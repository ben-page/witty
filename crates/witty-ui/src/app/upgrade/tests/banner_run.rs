//! What the banner offers for an older server, and the run: its outcomes, the launch request it carries,
//! and the relaunch on the link worker.
//! `launch` checks reconnects that need to resolve the default profile, including the other restart paths.

use super::*;

mod launch;

// What the banner offers: Upgrade… only for a server the keeper lists with a takeover version.

#[test]
fn an_older_server_with_a_takeover_version_offers_upgrade() {
    let fake = FakeUpgrade::with_servers(&[
        ServerSeen {
            pid: 7,
            takeover_proto: 0,
        },
        ServerSeen {
            pid: OLD_PID,
            takeover_proto: 1,
        },
    ]);
    let mut app = refused_by_older(&fake);
    assert_eq!(
        offered(&mut app),
        Some(BannerAction::UpgradeOrLater {
            closes_window: true
        })
    );
    let (text, _) = app.current_banner().expect("a banner");
    assert!(
        text.contains("Upgrade it now (every terminal keeps running)"),
        "{text}"
    );
    // Drawn: the button is there, Restart Now… is not.
    let out = app.frame(FrameIn::idle());
    super::super::super::test_support::button(&out, "Upgrade…");
    assert!(
        !super::super::super::test_support::shapes(&out)
            .iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "Restart Now…"))
    );
    // Upgrade… asks first.
    app.banner_clicked(
        BannerAction::UpgradeOrLater {
            closes_window: true,
        },
        true,
        false,
    );
    assert!(matches!(
        app.dialog.as_ref(),
        Some(Dialog::Confirm {
            then: Confirmed::Upgrade,
            ok: "Upgrade",
            ..
        })
    ));
    assert_eq!(
        *fake.ran.lock().unwrap(),
        0,
        "nothing runs before the answer"
    );
}

#[test]
fn without_one_offers_restart_now() {
    // The keeper parents the server, but it speaks no handoff version.
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 0,
    }]);
    let mut app = refused_by_older(&fake);
    assert_eq!(
        offered(&mut app),
        Some(BannerAction::RestartNowOrLater {
            closes_window: true
        })
    );
    // No keeper (or one that does not parent this server): the same.
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: 7,
        takeover_proto: 1,
    }]);
    let mut app = refused_by_older(&fake);
    assert_eq!(
        offered(&mut app),
        Some(BannerAction::RestartNowOrLater {
            closes_window: true
        })
    );
    // A server that could not be identified is never matched: no keeper is asked.
    let mut app = ClientApp::for_test_offline();
    let (conn, peer) = Connection::pair();
    peer.end(ConnState::Incompatible {
        server_version: "0.0.9".into(),
        server_proto: P - 1,
    });
    app.server = Server::Live(conn);
    app.drain();
    app.poll_upgrade();
    assert_eq!(
        app.banner_action(),
        Some(BannerAction::RestartNowOrLater {
            closes_window: true
        })
    );
}

// The new build's window: the run and its outcomes.

/// A window refused by the older server that has run Upgrade… (confirmed), with `fake`'s outcome held until
/// the returned gate opens.
fn upgrading_from(fake: &FakeUpgrade) -> (ClientApp, Sender<()>) {
    let mut app = refused_by_older(fake);
    offered(&mut app);
    let gate = fake.gated();
    app.start_upgrade();
    (app, gate)
}

#[test]
fn a_failed_upgrade_offers_end_old_terminals_and_keep_old_build() {
    let line = "The new build's server did not take over: an abort injected at state.";
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 1,
    }])
    .will(TakeOver::Failed(line.into()));
    *fake.held.lock().unwrap() = vec!["vim notes.md".into(), "cargo build".into()];
    let (mut app, gate) = upgrading_from(&fake);
    // The older server still serves after the failure: the window reaches it again.
    let asked = connects_to(&mut app, refusing_older);
    assert_eq!(
        app.current_banner(),
        Some((UPGRADING.to_owned(), BannerAction::None)),
        "the banner says the upgrade runs"
    );
    gate.send(()).unwrap();
    app.await_upgrade();
    app.await_connect();
    app.drain();
    assert_eq!(
        *asked.lock().unwrap(),
        [(AttachTo::Default, crate::conn::ServerStart::Never)],
        "it connects as a launch does, never starting a server"
    );
    app.poll_upgrade();
    assert_eq!(
        app.current_banner(),
        Some((failed_text(line), BannerAction::EndOldOrKeep))
    );
    assert_eq!(
        failed_text(line),
        "The new build couldn't take over: an abort injected at state. The old build keeps running \
         its terminals."
    );
    assert_eq!(
        failed_text("the keeper closed the connection"),
        "The new build couldn't take over: the keeper closed the connection. The old build keeps \
         running its terminals."
    );
    let out = app.frame(FrameIn::idle());
    super::super::super::test_support::button(&out, "End Old Terminals…");
    super::super::super::test_support::button(&out, "Keep Old Build");

    // End Old Terminals… asks with the list, then stops the older server and starts this version's.
    app.banner_clicked(BannerAction::EndOldOrKeep, true, false);
    let Some(Dialog::Confirm { text, ok, then }) = app.dialog.as_ref() else {
        panic!("a confirmation");
    };
    assert_eq!(
        text,
        "End every terminal of the old build and start this version's server? This ends:\n  vim \
         notes.md\n  cargo build\n"
    );
    assert_eq!(*ok, "End Old Terminals");
    assert!(matches!(then, Confirmed::RestartServer));
    app.close_dialog();

    // Keep Old Build closes this window, detaching nothing (the server never attached it).
    let out = app.pass_in(AREA, 1.0, Vec::new(), |app, _| {
        app.banner_clicked(BannerAction::EndOldOrKeep, false, true);
    });
    let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(
        commands.contains(&egui::ViewportCommand::Close),
        "{commands:?}"
    );
    assert_eq!(app.take_sent(), Vec::new());
}

#[test]
fn a_failed_upgrade_that_left_this_builds_server_serving_shows_nothing() {
    // Nothing could hand over, so the new server runs plain: the window is welcomed (the starter's exit 1 covers
    // both a failure and no server to take over from).
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 1,
    }])
    .will(TakeOver::Failed(
        "no running server can hand its terminals over".into(),
    ));
    let (mut app, gate) = upgrading_from(&fake);
    connects_to(&mut app, || {
        let (conn, peer) = Connection::pair();
        peer.ready(P);
        conn
    });
    drop(gate);
    app.await_upgrade();
    app.await_connect();
    app.poll_upgrade();
    assert_eq!(app.current_banner(), None);
}

/// The attach and start of each connect a window made.
type Connects = Arc<Mutex<Vec<(AttachTo, crate::conn::ServerStart)>>>;

/// A window refused by the older server, launched for `request`, that ran Upgrade… and had it finish; the
/// recorder holds the connects after it.
fn upgraded_after_launch(request: Option<LaunchRequest>) -> (ClientApp, Connects) {
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 1,
    }])
    .will(TakeOver::Done(
        "The new build took over 3 terminal(s).".into(),
    ));
    let (mut app, gate) = upgrading_from(&fake);
    app.launch_request = request;
    let asked = connects_to(&mut app, || {
        let (conn, peer) = Connection::pair();
        peer.ready(P);
        conn
    });
    drop(gate);
    app.await_upgrade();
    app.await_connect();
    (app, asked)
}

fn request(attach: AttachTo, profile: Option<&str>, overview: bool) -> LaunchRequest {
    LaunchRequest {
        attach,
        launch: profile.map(|name| {
            let mut spec = witty_protocol::LaunchSpec::default();
            spec.profile = witty_protocol::WireName::cut(name);
            spec
        }),
        refusal: None,
        overview: overview.then_some(witty_protocol::OverviewRequest::Show),
    }
}

#[test]
fn after_an_upgrade_the_window_asks_for_what_it_was_launched_for() {
    use crate::conn::ServerStart::Never;
    let new_workspace = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let (app, asked) =
        upgraded_after_launch(Some(request(new_workspace.clone(), Some("X"), false)));
    assert_eq!(*asked.lock().unwrap(), [(new_workspace, Never)]);
    assert!(app.overview.is_none());
    assert_eq!(app.current_banner(), None);

    let (_, asked) = upgraded_after_launch(Some(request(AttachTo::Default, None, false)));
    assert_eq!(*asked.lock().unwrap(), [(AttachTo::Default, Never)]);

    let (app, asked) = upgraded_after_launch(Some(request(AttachTo::Overview, None, true)));
    assert_eq!(*asked.lock().unwrap(), [(AttachTo::Overview, Never)]);
    assert!(app.overview.is_some(), "the Overview is open");
}

#[test]
fn after_an_upgrade_the_launch_goes_with_the_attach() {
    let attach = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let want = request(attach, Some("X"), false);
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 1,
    }])
    .will(TakeOver::Done("done".into()));
    let (mut app, gate) = upgrading_from(&fake);
    crate::app::tests::refused_default(&mut app);
    app.launch_request = Some(want.clone());
    let sent = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&sent);
    app.connect = Arc::new(move |req: ConnectRequest| {
        record.lock().unwrap().push(req.launch);
        let (conn, peer) = Connection::pair();
        peer.ready(P);
        Ok(conn)
    });
    drop(gate);
    app.await_upgrade();
    app.await_connect();
    assert!(
        app.notice.is_none(),
        "the saved launch bypasses the default"
    );
    assert_eq!(*sent.lock().unwrap(), [want.launch]);
}

#[test]
fn the_launch_request_runs_once() {
    use crate::conn::ServerStart::Never;
    let attach = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let (mut app, asked) = upgraded_after_launch(Some(request(attach.clone(), Some("X"), false)));
    app.drain();
    app.restart();
    app.await_connect();
    let seen = asked.lock().unwrap().clone();
    assert_eq!(seen[0], (attach, Never));
    assert_eq!(
        seen[1].0,
        AttachTo::Default,
        "a later connect attaches Default"
    );
    assert_eq!(seen.len(), 2);
}

#[test]
fn restart_now_asks_for_what_the_window_was_launched_for() {
    use crate::conn::ServerStart::IfNoneAnswers;
    let attach = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let mut app = ClientApp::for_test_offline();
    app.server = Server::Live(Connection::pair().0.with_stoppable_server_for_test());
    crate::app::tests::refused_default(&mut app);
    app.launch_request = Some(request(attach.clone(), Some("X"), false));
    let asked = connects_to(&mut app, Connection::pair_for_test);
    app.restart_server();
    app.await_connect();
    assert!(
        app.notice.is_none(),
        "the saved launch bypasses the default"
    );
    assert_eq!(*asked.lock().unwrap(), [(attach, IfNoneAnswers)]);
    assert!(app.launch_request.is_none(), "used once");
}

/// Once a connection is welcomed the window has attached as it was launched: the request is used up, so a later
/// Restart Now… attaches `Default` and does not run the launch a second time. Until then (an older server's refusal
/// comes in place of `Welcome`) the window keeps it.
#[test]
fn a_welcomed_window_does_not_run_its_launch_again() {
    use crate::conn::ServerStart::IfNoneAnswers;
    let attach = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let mut app = ClientApp::for_test_offline();
    let (conn, peer) = Connection::pair();
    app.server = Server::Live(conn.with_stoppable_server_for_test());
    app.launch_request = Some(request(attach, Some("X"), false));
    app.drain();
    assert!(app.launch_request.is_some(), "used before the Welcome");
    peer.ready(P);
    app.drain();
    assert!(app.launch_request.is_none(), "kept after the Welcome");

    let asked = connects_to(&mut app, Connection::pair_for_test);
    app.restart_server();
    app.await_connect();
    assert_eq!(*asked.lock().unwrap(), [(AttachTo::Default, IfNoneAnswers)]);
}

#[test]
fn a_restart_that_could_not_stop_the_server_keeps_the_request_for_the_next_try() {
    use crate::conn::ServerStart::IfNoneAnswers;
    let attach = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let mut app = ClientApp::for_test_offline();
    // A connection with no server process to stop: Restart Now's stop fails.
    app.server = Server::Live(Connection::pair().0);
    crate::app::tests::refused_default(&mut app);
    app.launch_request = Some(request(attach.clone(), Some("X"), false));
    let asked = connects_to(&mut app, Connection::pair_for_test);
    app.restart_server();
    app.await_connect();
    assert!(matches!(app.server, Server::Failed(_)), "the stop failed");
    assert!(asked.lock().unwrap().is_empty(), "nothing connected");
    app.restart();
    app.await_connect();
    assert!(
        app.notice.is_none(),
        "the saved launch bypasses the default"
    );
    assert_eq!(
        asked.lock().unwrap()[0].0,
        attach,
        "the retry runs the request"
    );
    app.drain();
    app.restart();
    app.await_connect();
    assert!(app.notice.is_some(), "the next restart uses the default");
    assert_eq!(asked.lock().unwrap()[1], (AttachTo::Default, IfNoneAnswers));
}

#[test]
fn a_window_told_to_show_the_overview_after_an_upgrade_shows_it() {
    let (mut app, asked) = upgraded_after_launch(Some(request(AttachTo::Default, None, false)));
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert!(app.overview.is_none());
    app.deliver(ServerMsg::OverviewRequest(
        witty_protocol::OverviewRequest::Show,
    ));
    assert!(app.overview.is_some(), "the Overview is open");
}

#[test]
fn another_upgrade_in_progress_offers_try_again() {
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 1,
    }])
    .will(TakeOver::Busy("an upgrade is already in progress".into()));
    let (mut app, gate) = upgrading_from(&fake);
    let asked = connects_to(&mut app, refusing_older);
    drop(gate);
    app.await_upgrade();
    assert_eq!(
        app.current_banner(),
        Some((
            BUSY.to_owned(),
            BannerAction::TryAgainOrLater {
                closes_window: true
            }
        ))
    );
    assert!(asked.lock().unwrap().is_empty(), "it waits for the user");
    // Try Again connects (starting nothing); the server that answers says what to offer.
    app.banner_clicked(
        BannerAction::TryAgainOrLater {
            closes_window: true,
        },
        true,
        false,
    );
    app.await_connect();
    app.drain();
    assert_eq!(
        *asked.lock().unwrap(),
        [(AttachTo::Default, crate::conn::ServerStart::Never)]
    );
    assert_eq!(
        offered(&mut app),
        Some(BannerAction::UpgradeOrLater {
            closes_window: true
        })
    );
}

#[test]
fn restart_after_a_failed_relaunch_starts_no_server() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    relaunching(&mut app, &fake, "x");
    app.peer().end(ConnState::ServerGone);
    app.drain();
    app.relaunch_for_test(None);
    app.flush_worker();
    let asked = connects_to(&mut app, || Connection::pair().0);
    app.banner_clicked(BannerAction::Reconnect, true, false);
    app.await_connect();
    assert_eq!(
        *asked.lock().unwrap(),
        [(AttachTo::Default, crate::conn::ServerStart::Never)],
        "the new server may not listen yet"
    );
}

// The relaunch runs on the link worker (ADR-0053).

/// The banner a failed relaunch shows, up to its error's end.
fn relaunch_failure(app: &ClientApp) -> String {
    let (text, _) = app.current_banner().expect("a banner");
    assert!(
        text.starts_with("Could not reopen this window as the new version: "),
        "{text}"
    );
    text
}

#[test]
fn a_relaunch_runs_once_on_the_link_worker_while_the_overlay_waits() {
    let fake = FakeUpgrade::default();
    let gate = fake.relaunch_gated();
    let mut app = showing();
    let (woke_tx, woke) = unbounded();
    app.link_worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        Arc::new(witty_platform::NoMountTable),
        false,
        move || {
            let _ = woke_tx.send(());
        },
    );
    relaunching(&mut app, &fake, "x");
    app.relaunch_for_test(None);
    // The worker holds the relaunch: the window waits under the overlay, and its frames run no second one.
    for _ in 0..3 {
        app.frame(vec![]);
    }
    assert!(app.upgrade.holds_input(), "the overlay stays up");
    assert_eq!(app.current_banner(), None);
    gate.send(()).expect("the relaunch waits at its gate");
    woke.recv_timeout(Duration::from_secs(10))
        .expect("the worker answered");
    app.flush_worker();
    assert_eq!(fake.relaunched.lock().unwrap().len(), 1, "it ran once");
    let threads = fake.relaunch_threads.lock().unwrap().clone();
    assert_eq!(threads.len(), 1);
    assert_ne!(
        threads[0],
        thread::current().id(),
        "the relaunch ran on the worker's thread, not the window's"
    );
    // The `exec` failed: the window says why, and serves on.
    let text = relaunch_failure(&app);
    assert!(text.contains("no exec in a test."), "{text}");
    assert!(!app.upgrade.holds_input());
    assert_eq!(
        app.upgrade.reconnect_start(Instant::now()),
        crate::conn::ServerStart::Never
    );
}

#[test]
fn a_relaunch_with_its_link_worker_off_fails_at_once_and_serves_on() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    app.link_worker = LinkWorker::off();
    relaunching(&mut app, &fake, "x");
    app.relaunch_for_test(None);
    app.flush_worker();
    assert!(
        fake.relaunched.lock().unwrap().is_empty(),
        "never on the window's thread"
    );
    let text = relaunch_failure(&app);
    assert!(
        text.contains("Witty's link worker is not running."),
        "{text}"
    );
    assert!(!app.upgrade.holds_input());
    assert_eq!(
        app.upgrade.reconnect_start(Instant::now()),
        crate::conn::ServerStart::Never
    );
}

/// An executor that keeps every job and runs none.
struct Keeps(Arc<Mutex<Vec<Job>>>);

impl Executor for Keeps {
    fn run(&mut self, job: Job) -> Result<(), Job> {
        self.0.lock().unwrap().push(job);
        Ok(())
    }
}

#[test]
fn a_relaunch_the_worker_never_answers_fails_after_the_overlays_bound() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    let kept = Arc::new(Mutex::new(Vec::new()));
    let keeps = Arc::clone(&kept);
    let (replies_tx, replies) = bounded(1);
    app.link_worker = LinkWorker::new(
        Box::new(|_| Some(Box::new(Keeps(Arc::clone(&kept))))),
        Box::new(move |tx| {
            let _ = replies_tx.send(tx);
            Some(Box::new(Keeps(keeps)))
        }),
        Box::new(|_| None),
    );
    let replies: Sender<Reply> = replies.recv().expect("the worker's reply sender");
    relaunching(&mut app, &fake, "x");
    app.relaunch_for_test(None);
    let ticket = match kept.lock().unwrap().as_slice() {
        [Job::Relaunch { ticket, .. }] => ticket.clone(),
        jobs => panic!("the relaunch went to the worker: {jobs:?}"),
    };
    assert!(fake.relaunched.lock().unwrap().is_empty());
    // The older server hangs up meanwhile: the overlay stays, as the `exec` may yet come.
    app.peer().end(ConnState::ServerGone);
    app.drain();
    app.poll_upgrade();
    assert!(app.upgrade.holds_input());
    assert_eq!(app.current_banner(), None);
    let sent = app
        .upgrade
        .relaunch_sent_at()
        .expect("a relaunch in flight");
    app.leave_silent_upgrade(sent + UPGRADING_WAIT.saturating_sub(Duration::from_millis(1)));
    assert!(app.upgrade.holds_input(), "not yet");
    app.leave_silent_upgrade(sent + UPGRADING_WAIT);
    assert!(!app.upgrade.holds_input(), "the overlay went");
    let text = relaunch_failure(&app);
    assert_eq!(
        text,
        "Could not reopen this window as the new version: the relaunch did not run within 30 s. Its \
         terminals run on in the new version; launching Witty shows them."
    );
    assert!(ticket.cancelled(), "the worker is told not to run it");
    assert_eq!(
        app.upgrade.reconnect_start(Instant::now()),
        crate::conn::ServerStart::Never
    );
    // The worker's answer, after the window gave up on it: only logged.
    replies
        .send(Reply::RelaunchFailed {
            ticket,
            error: "late".into(),
        })
        .expect("the window's channel");
    app.flush_worker();
    assert_eq!(relaunch_failure(&app), text);
}

#[test]
fn a_relaunch_the_window_gave_up_on_never_runs() {
    let fake = FakeUpgrade::default();
    let mut app = showing();
    let (worker, held) = LinkWorker::held(FakeFiles::with(&[]), Arc::new(FakeDesktop::default()));
    app.link_worker = worker;
    relaunching(&mut app, &fake, "x");
    app.relaunch_for_test(None);
    // The worker's launch thread is stuck (a launch's stat on a hung mount) past the bound: the window gives up and
    // serves on.
    let sent = app
        .upgrade
        .relaunch_sent_at()
        .expect("a relaunch in flight");
    app.leave_silent_upgrade(sent + UPGRADING_WAIT);
    assert!(relaunch_failure(&app).contains("the relaunch did not run within 30 s."));
    // A later upgrade's relaunch, over a new connection, is in flight when the worker comes back.
    app.server = Server::Live(Connection::pair().0);
    relaunching(&mut app, &fake, "y");
    app.relaunch_for_test(None);
    assert!(app.upgrade.holds_input());
    assert!(held.run_next(), "the first relaunch's job");
    app.flush_worker();
    assert!(
        fake.relaunched.lock().unwrap().is_empty(),
        "a relaunch the window gave up on never runs"
    );
    assert!(
        app.upgrade.holds_input(),
        "its answer is not the later relaunch's"
    );
    assert_eq!(app.current_banner(), None);
    // The later one runs, and its own failure is told.
    assert!(held.run_next(), "the second relaunch's job");
    app.flush_worker();
    assert_eq!(fake.relaunched.lock().unwrap().len(), 1);
    assert!(!app.upgrade.holds_input());
    assert!(relaunch_failure(&app).contains("no exec in a test."));
}
