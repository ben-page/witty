use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jetty_config::{Action, WindowMode};
use jetty_platform::ActivationToken;
use jetty_protocol::{AttachTo, LaunchPlace, OverviewRequest, SplitDir};

use super::super::OpenWindow;
use super::super::link_worker::{Executor, HeldJobs, Job, LinkWorker, Open, Origin, Reply};
use super::super::test_support::{FakeDesktop, FakeFiles, split};
use super::*;
use crate::ConnState;
use crate::command::Command;
use crate::token_wait::{Answer, TOKEN_WAIT, TokenWaiter};

fn ws(n: u64) -> WindowTarget {
    WindowTarget::Workspace(WorkspaceId::from(n))
}

fn as_pair(l: WindowLaunch) -> (WindowTarget, Option<String>) {
    (l.target, l.activation_token.map(|t| t.as_str().to_owned()))
}

/// An answer of `text` to a token request, as a token source's arrives.
fn answer(text: &str) -> Answer {
    Answer::Token(ActivationToken::new(text).expect("a valid token"))
}

#[test]
fn new_window_queues_a_launch_on_a_new_workspace() {
    let t = Instant::now();
    let mut w = WindowsUi::default();
    w.queue(WindowTarget::NewWorkspace {
        cwd_from: Some(TerminalId::from(4)),
        profile: None,
        name: None,
    });
    assert!(w.launches.token_request(t), "asks for an activation token");
    let l = w
        .launches
        .poll(Answer::NotYet, t + TOKEN_WAIT)
        .expect("a launch");
    assert_eq!(
        l.target,
        WindowTarget::NewWorkspace {
            cwd_from: Some(TerminalId::from(4)),
            profile: None,
            name: None,
        }
    );
    assert!(w.launches.is_empty());
}

#[test]
fn new_window_carries_the_profile() {
    let t = Instant::now();
    let mut w = WindowsUi::default();
    w.queue(WindowTarget::NewWorkspace {
        cwd_from: None,
        profile: Some("Claude Code here".into()),
        name: None,
    });
    assert!(w.launches.token_request(t));
    let l = w
        .launches
        .poll(Answer::NotYet, t + TOKEN_WAIT)
        .expect("a launch");
    assert_eq!(
        l.target,
        WindowTarget::NewWorkspace {
            cwd_from: None,
            profile: Some("Claude Code here".into()),
            name: None,
        }
    );
}

#[test]
fn a_launch_waits_for_its_token_then_goes_without() {
    let t = Instant::now();
    let ms = Duration::from_millis;
    let mut q = LaunchQueue::default();
    q.push(ws(1));
    assert!(
        q.poll(Answer::NotYet, t + TOKEN_WAIT).is_none(),
        "has not asked yet"
    );
    assert!(q.token_request(t));
    assert!(
        q.poll(Answer::NotYet, t + ms(100)).is_none(),
        "still waiting"
    );
    assert_eq!(
        q.poll(answer("tok"), t + ms(120)).map(as_pair),
        Some((ws(1), Some("tok".to_owned())))
    );
    q.push(ws(2));
    assert!(q.token_request(t + ms(120)));
    assert!(
        q.poll(Answer::NotYet, t + ms(400)).is_none(),
        "waits from its own request"
    );
    assert_eq!(
        q.poll(Answer::NotYet, t + ms(120) + TOKEN_WAIT)
            .map(as_pair),
        Some((ws(2), None))
    );
    assert!(q.is_empty());
    assert!(q.poll(answer("late"), t + TOKEN_WAIT).is_none());
    assert!(!q.token_request(t + TOKEN_WAIT), "nothing to ask for");
}

#[test]
fn second_launch_waits_for_the_first_token() {
    let t = Instant::now();
    let ms = Duration::from_millis;
    let mut w = WindowsUi::default();
    // Two New Window commands in one frame.
    w.queue(WindowTarget::NewWorkspace {
        cwd_from: Some(TerminalId::from(4)),
        profile: None,
        name: None,
    });
    w.queue(WindowTarget::NewWorkspace {
        cwd_from: None,
        profile: None,
        name: None,
    });
    assert!(w.launches.token_request(t), "the first launch asks");
    assert!(
        !w.launches.token_request(t + ms(50)),
        "one request in flight: the second waits"
    );
    assert_eq!(
        w.launches.poll(answer("tok-1"), t + ms(60)).map(as_pair),
        Some((
            WindowTarget::NewWorkspace {
                cwd_from: Some(TerminalId::from(4)),
                profile: None,
                name: None,
            },
            Some("tok-1".to_owned())
        ))
    );
    assert!(w.launches.poll(Answer::NotYet, t + ms(60)).is_none());
    assert!(w.launches.token_request(t + ms(60)), "then the second asks");
    assert_eq!(
        w.launches.poll(answer("tok-2"), t + ms(90)).map(as_pair),
        Some((
            WindowTarget::NewWorkspace {
                cwd_from: None,
                profile: None,
                name: None,
            },
            Some("tok-2".to_owned())
        ))
    );
    assert!(w.launches.is_empty());
}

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

/// A test app in `mode`.
fn app_in(mode: WindowMode) -> ClientApp {
    let mut app = ClientApp::for_test();
    app.settings.get_mut().workspaces.window_mode = mode;
    app
}

#[test]
fn single_mode_launch_queue_switches_instead_of_opening() {
    let mut app = app_in(WindowMode::Single);
    app.new_window(None, None);
    app.queue_window(WorkspaceId::from(7));
    assert!(
        app.windows
            .next_launch_for_test(Some("tok".into()))
            .is_none(),
        "no window opens"
    );
    let launch = app
        .profiles
        .default_launch(app.settings.get())
        .expect("within the caps");
    assert!(launch.is_some());
    assert_eq!(
        app.take_sent(),
        vec![
            ClientMsg::SwitchWorkspace {
                to: AttachTo::NewWorkspace {
                    cwd_from: None,
                    name: None
                },
                launch,
            },
            ClientMsg::SwitchWorkspace {
                to: AttachTo::Workspace(WorkspaceId::from(7)),
                launch: None,
            },
        ]
    );
}

#[test]
fn a_refused_default_launch_says_so_and_sends_nothing() {
    // Single window mode's New Window (a new workspace here) and New Workspace's Create in each mode.
    let mut app = app_in(WindowMode::Single);
    super::super::tests::refused_default(&mut app);
    app.queue_launch(WindowTarget::NewWorkspace {
        cwd_from: None,
        profile: None,
        name: None,
    });
    assert_eq!(
        app.take_sent(),
        Vec::<ClientMsg>::new(),
        "no plain shell instead"
    );
    assert!(
        app.notice
            .as_ref()
            .is_some_and(|(t, _)| t.starts_with("Not launched: path is ")),
        "{:?}",
        app.notice
    );
    for mode in [WindowMode::Window, WindowMode::Switcher, WindowMode::Single] {
        let mut app = app_in(mode);
        super::super::tests::refused_default(&mut app);
        app.start_new_workspace(None);
        assert_eq!(app.take_sent(), Vec::<ClientMsg>::new(), "{mode:?}");
        assert!(app.windows.next_launch_for_test(None).is_none(), "{mode:?}");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|(t, _)| t.starts_with("Not launched: ")),
            "{mode:?}"
        );
    }
}

#[test]
fn single_mode_new_window_keeps_its_folder_and_profile() {
    let mut app = app_in(WindowMode::Single);
    let name = app.settings.get().profiles[0].name.clone();
    app.queue_launch(WindowTarget::NewWorkspace {
        cwd_from: Some(TerminalId::from(4)),
        profile: Some(name.clone()),
        name: None,
    });
    let launch = app
        .profiles
        .first_launch(app.settings.get(), Some(&name))
        .expect("within the caps");
    assert_eq!(
        app.take_sent(),
        vec![ClientMsg::SwitchWorkspace {
            to: AttachTo::NewWorkspace {
                cwd_from: Some(TerminalId::from(4)),
                name: None,
            },
            launch,
        }]
    );
}

#[test]
fn single_mode_opens_the_overview_here() {
    let mut app = app_in(WindowMode::Single);
    app.queue_launch(WindowTarget::Overview {
        request: OverviewRequest::ConfirmQuitAll,
    });
    assert!(
        app.windows
            .next_launch_for_test(Some("tok".into()))
            .is_none()
    );
    assert!(app.overview.is_some(), "the overlay opens in this window");
}

#[test]
fn other_modes_queue_launches() {
    for mode in [WindowMode::Window, WindowMode::Switcher] {
        let mut app = app_in(mode);
        app.new_window(None, None);
        app.queue_window(WorkspaceId::from(7));
        let first = app.windows.next_launch_for_test(Some("a".into()));
        let second = app.windows.next_launch_for_test(Some("b".into()));
        assert_eq!(
            [first, second].map(|l| l.map(|l| l.target)),
            [
                Some(WindowTarget::NewWorkspace {
                    cwd_from: None,
                    profile: None,
                    name: None,
                }),
                Some(ws(7))
            ],
            "{mode:?}"
        );
        assert_eq!(app.take_sent(), vec![]);
    }
}

#[test]
fn single_mode_new_terminal_window_opens_a_tab() {
    let mut app = app_in(WindowMode::Single);
    app.settings.get_mut().new_terminal = jetty_config::NewTerminal::Window;
    let t = TerminalId::from(1);
    app.show(split(SplitDir::Right, t, TerminalId::from(2)));
    app.run(Command::NewTab);
    assert!(
        app.windows
            .next_launch_for_test(Some("tok".into()))
            .is_none()
    );
    let sent = app.take_sent();
    assert!(
        matches!(
            sent.as_slice(),
            [ClientMsg::Launch {
                place: LaunchPlace::NewTab,
                ..
            }]
        ),
        "a tab, as with new_terminal = \"tab\": {sent:?}"
    );
}

#[test]
fn single_mode_shortcuts_switch_or_do_nothing() {
    let t = TerminalId::from(1);
    let mut app = app_in(WindowMode::Single);
    app.show(split(SplitDir::Right, t, TerminalId::from(2)));
    app.mirror.focus(t);
    // New Window's shortcut acts as New Workspace.
    app.run_action(Action::NewWindow);
    let launch = app
        .profiles
        .default_launch(app.settings.get())
        .expect("within the caps");
    assert_eq!(
        app.take_sent(),
        vec![ClientMsg::SwitchWorkspace {
            to: AttachTo::NewWorkspace {
                cwd_from: Some(t),
                name: None,
            },
            launch,
        }]
    );
    // Move Tab to New Window's does nothing.
    app.run_action(Action::MoveTabToNewWindow);
    assert_eq!(app.take_sent(), vec![]);
    assert!(
        app.windows
            .next_launch_for_test(Some("tok".into()))
            .is_none()
    );
}

/// What a [`recording_open`] was called with: each launch as a pair, and the thread it ran on.
type Opened = Arc<Mutex<Vec<((WindowTarget, Option<String>), std::thread::ThreadId)>>>;

/// An `OpenWindow` that fails with `error` (`None`: it opens), and what it was called with.
fn recording_open(error: Option<&'static str>) -> (OpenWindow, Opened) {
    let opened: Opened = Arc::default();
    let seen = Arc::clone(&opened);
    let open: OpenWindow = Arc::new(move |l: WindowLaunch| {
        seen.lock()
            .expect("lock")
            .push((as_pair(l), std::thread::current().id()));
        error.map_or(Ok(()), |e| Err(io::Error::other(e)))
    });
    (open, opened)
}

/// The launches `opened` saw, in order.
fn launches(opened: &Opened) -> Vec<(WindowTarget, Option<String>)> {
    opened
        .lock()
        .expect("lock")
        .iter()
        .map(|(l, _)| l.clone())
        .collect()
}

/// A test app in window mode that opens windows through `open`, its link worker held.
fn held_app(open: OpenWindow) -> (ClientApp, HeldJobs) {
    let mut app = app_in(WindowMode::Window);
    app.open_window = open;
    let (worker, held) = LinkWorker::held(FakeFiles::with(&[]), Arc::new(FakeDesktop::default()));
    app.link_worker = worker;
    (app, held)
}

fn notice(app: &ClientApp) -> Option<&str> {
    app.notice.as_ref().map(|(t, _)| t.as_str())
}

fn fresh() -> WindowTarget {
    WindowTarget::NewWorkspace {
        cwd_from: None,
        profile: None,
        name: None,
    }
}

#[test]
fn a_launch_opens_only_when_the_link_worker_runs_it() {
    let (open, opened) = recording_open(None);
    let (mut app, held) = held_app(open);
    app.queue_window(WorkspaceId::from(3));
    let l = app
        .windows
        .next_launch_for_test(Some("tok".into()))
        .expect("a launch");
    app.open_launch(l);
    assert!(launches(&opened).is_empty(), "not on the window's thread");
    assert!(held.run_next(), "the launch waits on the worker");
    app.flush_worker();
    assert_eq!(
        launches(&opened),
        [(ws(3), Some("tok".to_owned()))],
        "once, with its target and token"
    );
    assert!(!held.run_next(), "nothing else went to the worker");
    assert_eq!(notice(&app), None, "it opened: nothing to say");
}

#[test]
fn a_failed_launch_shows_its_notice_once_the_worker_answers() {
    for (target, text) in [
        (
            ws(3),
            "Could not open a new window: no display. The tab is in a detached \
             workspace; launching Jetty opens it.",
        ),
        // New Window moved no tab: the notice says only that it failed.
        (fresh(), "Could not open a new window: no display."),
    ] {
        let (open, opened) = recording_open(Some("no display"));
        let (mut app, held) = held_app(open);
        app.queue_launch(target.clone());
        let l = app
            .windows
            .next_launch_for_test(Some("tok".into()))
            .expect("a launch");
        app.open_launch(l);
        app.flush_worker();
        assert_eq!(notice(&app), None, "{target:?}: no answer yet");
        assert!(held.run_next(), "{target:?}");
        app.flush_worker();
        assert_eq!(
            launches(&opened),
            [(target.clone(), Some("tok".to_owned()))]
        );
        assert_eq!(notice(&app), Some(text), "{target:?}");
    }
}

#[test]
fn a_launch_with_the_link_worker_off_fails_with_its_notice() {
    let (open, opened) = recording_open(None);
    let mut app = app_in(WindowMode::Window);
    app.open_window = open;
    app.link_worker = LinkWorker::off();
    app.queue_window(WorkspaceId::from(3));
    let l = app
        .windows
        .next_launch_for_test(Some("tok".into()))
        .expect("a launch");
    app.open_launch(l);
    app.flush_worker();
    assert!(launches(&opened).is_empty(), "never on the window's thread");
    assert_eq!(
        notice(&app),
        Some(
            "Could not open a new window: Jetty's link worker is not running. The tab is in a \
             detached workspace; launching Jetty opens it."
        )
    );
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

/// `app`'s one queued launch, sent to its link worker with the token `tok`.
fn send_launch(app: &mut ClientApp, target: WindowTarget) {
    app.queue_launch(target);
    let l = app
        .windows
        .next_launch_for_test(Some("tok".into()))
        .expect("a launch");
    app.open_launch(l);
}

#[test]
fn the_exit_waits_for_a_launch_the_worker_holds() {
    for error in [None, Some("no display")] {
        let (open, opened) = recording_open(error);
        let (mut app, held) = held_app(open);
        send_launch(&mut app, ws(3));
        assert_eq!(app.windows.in_flight, 1, "{error:?}");
        let worker = held.clone();
        // The worker runs the job about 100 ms into the exit, most likely after the exit began waiting (the bound test
        // shows the wait itself). Either way the exit returns only once the job's reply arrived.
        let runner = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            worker.run_next()
        });
        app.flush_launches(Duration::from_secs(30));
        assert_eq!(
            launches(&opened),
            [(ws(3), Some("tok".to_owned()))],
            "{error:?}: the exit returned once the worker ran it"
        );
        assert_eq!(app.windows.in_flight, 0, "{error:?}");
        assert!(runner.join().expect("the runner"), "{error:?}");
        assert_eq!(
            notice(&app),
            None,
            "{error:?}: no frame follows: logged only"
        );
    }
}

#[test]
fn the_exit_gives_up_on_an_unanswered_launch_after_its_bound() {
    let (open, opened) = recording_open(None);
    let (mut app, _held) = held_app(open);
    send_launch(&mut app, ws(3));
    let bound = Duration::from_millis(50);
    let start = Instant::now();
    app.flush_launches(bound);
    assert!(start.elapsed() >= bound, "it waited for the worker");
    assert_eq!(launches(&opened), []);
    assert_eq!(app.windows.in_flight, 1, "still unanswered");
}

#[test]
fn a_launch_that_panics_is_no_longer_awaited_and_shows_its_notice() {
    let open: OpenWindow = Arc::new(|_: WindowLaunch| -> io::Result<()> { panic!("no fork") });
    let (mut app, held) = held_app(open);
    send_launch(&mut app, fresh());
    assert_eq!(app.windows.in_flight, 1);
    assert!(held.run_next(), "the launch ran, and panicked");
    app.flush_worker();
    assert_eq!(app.windows.in_flight, 0, "its answer came");
    assert_eq!(
        notice(&app),
        Some("Could not open a new window: an internal error stopped it (no fork).")
    );
}

#[test]
fn a_launch_answered_in_a_frame_is_no_longer_awaited() {
    // The worker answers each in a frame's drain: Ok, Err, and not running at all.
    for (error, off) in [(None, false), (Some("no display"), false), (None, true)] {
        let (open, _) = recording_open(error);
        let (mut app, held) = held_app(open);
        if off {
            app.link_worker = LinkWorker::off();
        }
        send_launch(&mut app, fresh());
        assert_eq!(app.windows.in_flight, 1, "{error:?}, off: {off}");
        assert_eq!(held.run_next(), !off, "{error:?}, off: {off}");
        app.flush_worker();
        assert_eq!(app.windows.in_flight, 0, "{error:?}, off: {off}");
        let start = Instant::now();
        app.flush_launches(Duration::from_secs(30));
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{error:?}, off: {off}: nothing to wait for"
        );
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

#[test]
fn a_launch_is_answered_while_a_file_job_waits() {
    let (open, opened) = recording_open(None);
    let mut app = app_in(WindowMode::Window);
    app.open_window = open;
    let (worker, links, launch) =
        LinkWorker::held_apart(FakeFiles::with(&[]), Arc::new(FakeDesktop::default()));
    app.link_worker = worker;
    // The links thread is stuck on an open (or the login shell, or a file on a hung mount).
    app.link_worker.send(Job::Open {
        open: Open::Url("https://a.example/".into()),
        origin: Origin::Link,
    });
    send_launch(&mut app, ws(3));
    assert!(launch.run_next(), "the launch waits on its own thread");
    app.flush_worker();
    assert_eq!(launches(&opened), [(ws(3), Some("tok".to_owned()))]);
    assert_eq!(app.windows.in_flight, 0, "answered");
    assert!(!launch.run_next(), "nothing else went to the launch thread");
    assert!(links.run_next(), "the open still waits on the links thread");
}

#[test]
fn the_exit_opens_the_launches_the_worker_holds_before_the_queued_ones() {
    let (open, opened) = recording_open(None);
    let (mut app, held) = held_app(open);
    send_launch(&mut app, ws(3));
    app.queue_window(WorkspaceId::from(4));
    let worker = held.clone();
    // Run about 100 ms into the exit: before the change, the queued launch had opened by then.
    let runner = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        worker.run_next()
    });
    app.flush_launches(Duration::from_secs(30));
    assert!(runner.join().expect("the runner"));
    assert_eq!(
        launches(&opened),
        [(ws(3), Some("tok".to_owned())), (ws(4), None)],
        "oldest first: the one the worker held, then the queued one"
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
    app.exit_within(Duration::from_secs(30));
    assert_eq!(
        launches(&opened),
        [(ws(3), Some("tok".to_owned()))],
        "the launch ran while the exit waited, after the Detach"
    );
    assert!(runner.join().expect("the runner"), "the Detach was sent");
}

/// An executor that keeps every job and runs none.
struct Keeps;

impl Executor for Keeps {
    fn run(&mut self, _job: Job) -> Result<(), Job> {
        Ok(())
    }
}

#[test]
fn the_exit_wait_skips_other_replies() {
    let (open, _) = recording_open(None);
    let mut app = app_in(WindowMode::Window);
    app.open_window = open;
    let mut replies = None;
    app.link_worker = LinkWorker::new(
        Box::new(|_| Some(Box::new(Keeps))),
        Box::new(|tx| {
            replies = Some(tx);
            Some(Box::new(Keeps))
        }),
    );
    let replies = replies.expect("the worker's reply sender");
    send_launch(&mut app, ws(3));
    for reply in [
        Reply::Opened {
            open: Open::Url("https://a.example/".into()),
            origin: Origin::Link,
            result: Ok(()),
        },
        Reply::Launched {
            shows: ws(3),
            result: Err("no display".into()),
        },
    ] {
        replies.send(reply).expect("the window's channel");
    }
    app.flush_launches(Duration::from_secs(30));
    assert_eq!(
        app.windows.in_flight, 0,
        "the wait went on past the other reply to the launch's"
    );
    assert_eq!(notice(&app), None);
}

#[test]
fn a_launch_in_flight_across_a_server_change_is_still_counted() {
    let (open, _) = recording_open(None);
    let (mut app, held) = held_app(open);
    send_launch(&mut app, ws(3));
    app.reset_windows();
    assert_eq!(app.windows.in_flight, 1, "its reply still comes");
    assert!(held.run_next());
    app.flush_worker();
    assert_eq!(app.windows.in_flight, 0);
}

#[test]
fn quitting_or_a_gone_server_skips_the_flush() {
    assert!(flush_on_exit(false, Some(&ConnState::Ready)));
    assert!(
        flush_on_exit(false, Some(&ConnState::Closed)),
        "closed by its server: the moved tab still gets its window"
    );
    assert!(!flush_on_exit(true, Some(&ConnState::Ready)), "Quit All");
    assert!(!flush_on_exit(true, Some(&ConnState::Closed)), "Quit All");
    assert!(!flush_on_exit(false, Some(&ConnState::ServerGone)));
    assert!(!flush_on_exit(false, Some(&ConnState::Connecting)));
    assert!(!flush_on_exit(false, None));
}
