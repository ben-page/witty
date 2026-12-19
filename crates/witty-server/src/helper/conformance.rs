//! Shared checks for the tray helper launchers. Each test supplies its own
//! stand-in process or recorded launches, far from a desktop session.
#![allow(clippy::expect_used, reason = "test assertions")]

use crossbeam_channel::{Receiver, RecvTimeoutError, TryRecvError, unbounded};

use super::{Duration, HelperEnd, HelperExit, HelperLauncher, RouterMsg, WireToken, io};

const WAIT: Duration = Duration::from_secs(20);

fn reporter(launch: u64) -> (HelperExit, Receiver<RouterMsg>) {
    let (tx, rx) = unbounded();
    (HelperExit { tx, launch }, rx)
}

fn finished(rx: &Receiver<RouterMsg>) {
    assert!(
        matches!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected)),
        "extra exit report or reporter retained"
    );
}

/// Launch with `bus`. Only after launch returns may `finish` check the token and
/// release the process. Require exactly one report with this launch's id and end.
///
/// # Panics
/// If launch fails or the reports differ.
pub fn launched(
    launcher: &impl HelperLauncher,
    bus: Option<&str>,
    expected: &HelperEnd,
    finish: impl FnOnce(&WireToken),
) {
    let (id, value) = if bus.is_some() {
        (38, "edcb0123456789abcdef0123456789ab")
    } else {
        (37, "ab890123456789abcdef0123456789ab")
    };
    let token = WireToken::try_new(value).expect("launch token");
    let (exit, rx) = reporter(id);
    launcher.launch(exit, bus, &token).expect("launch");
    assert!(
        matches!(rx.try_recv(), Err(TryRecvError::Empty)),
        "early report or dropped reporter"
    );
    finish(&token);
    let RouterMsg::HelperEnded(launch, end) = rx.recv_timeout(WAIT).expect("exit report") else {
        panic!("expected helper exit");
    };
    assert_eq!(launch, id);
    assert_eq!(&end, expected);
    finished(&rx);
}

/// Check a recording fake on two successive launches. `next` takes the next
/// recorded launch, with its reporter, session bus and token.
///
/// # Panics
/// If a launch, its arguments or its exit report differ.
pub fn fake_launches(
    launcher: &impl HelperLauncher,
    mut next: impl FnMut() -> (HelperExit, Option<String>, WireToken),
) {
    for (bus, end) in [
        (None, HelperEnd::Exited),
        (
            Some("unix:path=/test/bus"),
            HelperEnd::Failed {
                how: "test failure".into(),
            },
        ),
    ] {
        launched(launcher, bus, &end, |token| {
            let (exit, observed_bus, observed_token) = next();
            assert_eq!(observed_bus.as_deref(), bus);
            assert_eq!(&observed_token, token);
            exit.ended(end.clone());
        });
    }
}

/// Check the launcher's missing-program case.
///
/// # Panics
/// Unless launch returns the spawn error and releases the reporter without using it.
pub fn missing_program(launcher: &impl HelperLauncher) {
    let token = WireToken::try_new("0123456789abcdef0123456789abcdef").expect("launch token");
    let (exit, rx) = reporter(39);
    let err = launcher
        .launch(exit, None, &token)
        .expect_err("missing program");
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    finished(&rx);
}
