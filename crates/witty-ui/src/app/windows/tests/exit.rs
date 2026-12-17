//! The exit: launches still queued or held flush as the window quits.

use witty_protocol::ServerMsg;

use super::*;

#[test]
fn pending_launches_flush_on_exit() {
    let t = Instant::now();
    let mut q = LaunchQueue::default();
    q.push(ws(1));
    q.push(WindowTarget::NewWorkspace {
        cwd_from: None,
        profile: None,
        name: None,
    });
    q.push(ws(2));
    assert!(q.token_request(t), "the first is waiting for its token");
    let opened = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&opened);
    let open: OpenWindow = Arc::new(move |l: WindowLaunch| {
        seen.lock().expect("lock").push(as_pair(l));
        Ok(())
    });
    flush_launches(&open, &mut q);
    assert_eq!(
        *opened.lock().expect("lock"),
        vec![
            (ws(1), None),
            (
                WindowTarget::NewWorkspace {
                    cwd_from: None,
                    profile: None,
                    name: None,
                },
                None
            ),
            (ws(2), None),
        ],
        "every launch, oldest first, token or not"
    );
    assert!(q.is_empty());
    assert_eq!(q.drain_all(), []);
}

#[test]
fn the_exit_flush_opens_every_launch_on_the_exiting_thread() {
    // The worker is a detached thread the process's exit ends: a launch handed to it might never run.
    for off in [false, true] {
        let (open, opened) = recording_open(None);
        let (mut app, held) = held_app(open);
        if off {
            app.link_worker = LinkWorker::off();
        }
        app.queue_window(WorkspaceId::from(3));
        app.new_window(None, None);
        assert!(app.windows.launches.token_request(Instant::now()));
        app.flush_launches(LAUNCH_EXIT_WAIT);
        assert_eq!(
            launches(&opened),
            [(ws(3), None), (fresh(), None)],
            "off: {off}; every launch, oldest first, token or not"
        );
        assert!(
            opened
                .lock()
                .expect("lock")
                .iter()
                .all(|(_, thread)| *thread == std::thread::current().id()),
            "off: {off}; on the exiting thread"
        );
        assert!(!held.run_next(), "off: {off}; nothing went to the worker");
        app.flush_worker();
        assert_eq!(notice(&app), None, "off: {off}");
        assert!(app.windows.launches.is_empty());
    }
}

#[test]
fn a_quitting_window_does_not_wait_for_its_launches() {
    let (open, _) = recording_open(None);
    let (mut app, _held) = held_app(open);
    send_launch(&mut app, ws(3));
    app.life.quit();
    let start = Instant::now();
    app.flush_launches(Duration::from_secs(30));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "Quit All exits at once"
    );
}

/// Another window's Quit All: the server says it exits, then closes this window. A launch queued just before is
/// not opened, so it starts no stray client and server (#85); the exit does not wait for it.
#[test]
fn a_launch_queued_before_another_windows_quit_all_is_not_opened() {
    let (open, opened) = recording_open(None);
    let (mut app, _held) = held_app(open);
    send_launch(&mut app, ws(3));
    app.deliver(ServerMsg::Exiting);
    app.deliver(ServerMsg::WindowClosed);
    assert_eq!(app.conn_state(), Some(ConnState::Closed));
    let start = Instant::now();
    app.flush_launches(Duration::from_secs(30));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the exiting server's window exits at once"
    );
    assert_eq!(launches(&opened), [], "nothing opened");

    // The same close with no `Exiting` (the server goes on): the launch opens.
    let (open, opened) = recording_open(None);
    let (mut app, held) = held_app(open);
    send_launch(&mut app, ws(3));
    app.deliver(ServerMsg::WindowClosed);
    assert_eq!(app.conn_state(), Some(ConnState::Closed));
    let runner = std::thread::spawn(move || held.run_next());
    app.flush_launches(Duration::from_secs(30));
    assert!(runner.join().expect("the runner"), "the worker ran it");
    assert_eq!(
        launches(&opened),
        [(ws(3), Some("tok".to_owned()))],
        "an ordinary close opens it"
    );
}

#[test]
fn the_exit_tells_the_server_before_it_waits_for_launches() {
    let (open, opened) = recording_open(None);
    let (mut app, held) = held_app(open);
    send_launch(&mut app, ws(3));
    assert_eq!(app.take_sent(), []);
    let peer = app.peer();
    let worker = held.clone();
    // The worker runs the launch only once the window's `Detach` has reached the server.
    let runner = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut sent = Vec::new();
        while !sent.contains(&ClientMsg::Detach) && Instant::now() < deadline {
            sent.extend(peer.sent());
            std::thread::yield_now();
        }
        sent.contains(&ClientMsg::Detach) && worker.run_next()
    });
    app.exit_within(Duration::from_secs(30), Duration::from_secs(30));
    assert_eq!(
        launches(&opened),
        [(ws(3), Some("tok".to_owned()))],
        "the launch ran while the exit waited, after the Detach"
    );
    assert!(runner.join().expect("the runner"), "the Detach was sent");
}

#[test]
fn quitting_or_a_gone_server_skips_the_flush() {
    assert!(flush_on_exit(false, Some(&ConnState::Ready)));
    assert!(
        flush_on_exit(false, Some(&ConnState::Closed)),
        "closed by its server: the moved tab still gets its window"
    );
    // Ending: this window's Quit All, or the server said it exits.
    assert!(!flush_on_exit(true, Some(&ConnState::Ready)), "ending");
    assert!(!flush_on_exit(true, Some(&ConnState::Closed)), "ending");
    assert!(!flush_on_exit(false, Some(&ConnState::ServerGone)));
    assert!(!flush_on_exit(false, Some(&ConnState::Connecting)));
    assert!(!flush_on_exit(false, None));
}
