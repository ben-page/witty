use super::*;
use crate::USAGE;
use crate::log::{Foreground, ForegroundLog, parse_foreground};
use std::cell::Cell;
use std::path::PathBuf;

/// Without a state folder the starter's one line says so, whether no folder is named (no home) or the one named
/// cannot be made (a file stands where its parent goes); one that can be made is the folder.
#[cfg(target_os = "linux")]
#[test]
fn the_starters_line_without_a_state_folder() {
    let line = state_folder(Err(PlatformError::NoHome)).unwrap_err();
    assert!(
        line.starts_with("no state folder: no home folder"),
        "{line}"
    );
    assert_eq!(line.lines().count(), 1, "{line}");
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("file");
    std::fs::write(&file, "").unwrap();
    let line = state_folder(Ok(file.join("jetty"))).unwrap_err();
    assert!(line.starts_with("no state folder: create "), "{line}");
    let dir = tmp.path().join("state").join("jetty");
    assert_eq!(state_folder(Ok(dir.clone())), Ok(dir.clone()));
    assert!(dir.is_dir());
}

/// A start the keeper left unanswered is the server that answers by the deadline, and starts nothing without the
/// keeper; with none answering, it falls back. Only that start asks.
#[cfg(target_os = "linux")]
#[test]
fn an_unanswered_start_waits_for_its_server_before_a_plain_start() {
    use keeper::KeeperStartError::{Failed, NoKeeper, Unanswered};
    let asked = &Cell::new(0);
    let answers = |yes: bool| {
        move || {
            asked.set(asked.get() + 1);
            yes
        }
    };
    let unanswered = || Unanswered(anyhow::anyhow!("the keeper closed"));
    assert!(matches!(
        after_keeper_start(Err(unanswered()), answers(true)),
        Ok(AfterKeeper::Done(Started::Answers))
    ));
    match after_keeper_start(Err(unanswered()), answers(false)) {
        Ok(AfterKeeper::Plain(cause)) => assert_eq!(cause.to_string(), "the keeper closed"),
        other => panic!("{other:?}"),
    }
    assert_eq!(asked.get(), 2);

    let no_keeper = Err(NoKeeper(anyhow::anyhow!("no keeper")));
    assert!(matches!(
        after_keeper_start(no_keeper, answers(true)),
        Ok(AfterKeeper::Plain(_))
    ));
    let failed = Err(Failed(anyhow::anyhow!("no such file")));
    assert!(after_keeper_start(failed, answers(true)).is_err());
    let started = Ok(Started::StillStarting);
    assert!(matches!(
        after_keeper_start(started, answers(true)),
        Ok(AfterKeeper::Done(Started::StillStarting))
    ));
    assert_eq!(asked.get(), 2, "only an unanswered start asks");
}

#[test]
fn the_daemonized_command_line_parses_as_a_foreground_run() {
    use std::os::unix::ffi::OsStrExt as _;
    // What `main` sees: `std::env::args` would panic on an argument that is not UTF-8.
    let strings = |args: Vec<OsString>| {
        args.into_iter()
            .map(|a| a.into_string().unwrap())
            .collect::<Vec<_>>()
    };
    let log = Path::new("/state/jetty/server.log");
    for keeper in [
        KeeperArg::Unsaid,
        KeeperArg::Started,
        KeeperArg::Missing("no keeper answered in time"),
    ] {
        let args = strings(child_args(log, keeper));
        assert_eq!(
            parse_foreground(&args),
            Some(Foreground {
                log: ForegroundLog::File(log),
                keeper,
                take_over: false,
            })
        );
        // A log path that is not UTF-8 is not passed: the child logs to its stderr, the log.
        let odd = Path::new(std::ffi::OsStr::from_bytes(b"/state/\xff/server.log"));
        let args = strings(child_args(odd, keeper));
        assert_eq!(
            parse_foreground(&args),
            Some(Foreground {
                log: ForegroundLog::Stderr,
                keeper,
                take_over: false,
            })
        );
    }
    // The server an upgrade's starter has the keeper start.
    let args = strings(take_over_args(log));
    assert_eq!(
        args[..3],
        ["--foreground", KEEPER_ARG, TAKE_OVER_ARG],
        "{args:?}"
    );
    assert_eq!(
        parse_foreground(&args),
        Some(Foreground {
            log: ForegroundLog::File(log),
            keeper: KeeperArg::Started,
            take_over: true,
        })
    );
    // The argument is hidden.
    assert!(!USAGE.contains(LOG_ARG));
}

/// No argument can hold a NUL: one in the cause would fail the start the cause explains.
#[test]
fn a_cause_with_a_nul_still_starts_a_server() {
    let args = child_args(Path::new("/s/server.log"), KeeperArg::Missing("a\0b\0"));
    assert_eq!(args[1..3], [NO_KEEPER_ARG, "ab"]);
    // `Command` refuses a NUL before it runs anything.
    let mut started = Command::new("true").args(&args).spawn().unwrap();
    assert!(started.wait().unwrap().success());
}

#[test]
fn a_log_that_cannot_be_opened_does_not_stop_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("server.log");
    std::fs::create_dir(&log).unwrap();
    assert!(open_log(&log, &mut |_| {}).is_err());
    // The server's output goes to /dev/null instead, with one warning, and the start goes on.
    let mut warnings = Vec::new();
    let _ = server_stdio_with(&log, &mut |w| warnings.push(w), File::try_clone);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].starts_with("jetty-server: no log, output discarded: "));
    assert!(warnings[0].contains("open log"), "{warnings:?}");
    let ok = dir.path().join("ok.log");
    let mut quiet = Vec::new();
    let _ = server_stdio_with(&ok, &mut |w| quiet.push(w), File::try_clone);
    assert!(quiet.is_empty(), "{quiet:?}");
    assert!(ok.is_file());
}

#[test]
fn a_log_handle_that_cannot_be_duplicated_does_not_stop_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("server.log");
    let mut warnings = Vec::new();
    let _ = server_stdio_with(&log, &mut |w| warnings.push(w), |_| {
        Err(std::io::Error::other("no handles left"))
    });
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("duplicate log handle"), "{warnings:?}");
    assert!(warnings[0].contains("no handles left"), "{warnings:?}");
}

fn exit_code(code: i32) -> ServerExit {
    ServerExit { code: Some(code) }
}

#[test]
fn a_server_that_answers_has_started() {
    let asked = &Cell::new(0);
    let got = wait_for_start(
        || {
            asked.set(asked.get() + 1);
            asked.get() > 2
        },
        || None,
        |d| {
            assert_eq!(d, DAEMON_POLL);
            true
        },
    );
    assert_eq!(got, Started::Answers);
    assert_eq!(asked.get(), 3);
}

#[test]
fn a_server_that_exits_first_is_reported_with_its_status() {
    let polls = Cell::new(0);
    let got = wait_for_start(
        || false,
        || {
            polls.set(polls.get() + 1);
            (polls.get() > 1).then(|| exit_code(EXIT_STATE_IN_USE.into()))
        },
        |_| true,
    );
    assert_eq!(got, Started::Exited(exit_code(EXIT_STATE_IN_USE.into())));
    let got = wait_for_start(|| false, || Some(exit_code(1)), |_| panic!("no wait"));
    assert_eq!(got, Started::Exited(exit_code(1)));
}

#[test]
fn a_server_that_steps_aside_for_one_now_answering_has_started() {
    let asked = &Cell::new(0);
    let got = wait_for_start(
        || {
            asked.set(asked.get() + 1);
            asked.get() > 1
        },
        || Some(exit_code(0)),
        |_| panic!("no wait"),
    );
    assert_eq!(got, Started::Answers);
    assert_eq!(asked.get(), 2, "asked once more after the exit");
    let got = wait_for_start(|| false, || Some(exit_code(0)), |_| panic!("no wait"));
    assert_eq!(got, Started::Exited(exit_code(0)));
}

/// A server that handed over while its starter still waited for it: the newer build's server is the one to ask for, and
/// until it has bound the socket the start goes on, which is no failure to report.
#[test]
fn a_server_that_handed_over_is_still_starting_until_its_successor_answers() {
    let (state, log) = (Path::new("/s/jetty"), Path::new("/s/jetty/server.log"));
    let asked = &Cell::new(0);
    let exits = |code: i32, answers_at: u32| {
        asked.set(0);
        wait_for_start(
            || {
                asked.set(asked.get() + 1);
                asked.get() >= answers_at
            },
            || Some(exit_code(code)),
            |_| panic!("no wait"),
        )
    };
    assert_eq!(exits(SERVER_HANDED_OVER, 2), Started::Answers);
    assert_eq!(asked.get(), 2, "asked once more after the exit");
    let unanswered = exits(SERVER_HANDED_OVER, u32::MAX);
    assert_eq!(unanswered, Started::StillStarting);
    assert_eq!(asked.get(), 2, "asked once more after the exit");
    assert_eq!(start_failure(unanswered, state, log), None);

    // The code beside it is still the refusal for the state folder, and only that one.
    let refused = start_failure(exits(EXIT_STATE_IN_USE.into(), u32::MAX), state, log);
    assert_eq!(
        refused.as_deref(),
        Some("another server uses the state folder (/s/jetty)")
    );
    let line = start_failure(Started::Exited(exit_code(SERVER_HANDED_OVER)), state, log);
    assert!(
        line.as_deref().is_some_and(|l| !l.contains("state folder")),
        "{line:?}"
    );
}

/// Every code `jetty-server` exits with, and a panic's, means one thing.
#[test]
fn the_exit_codes_are_distinct() {
    let codes = [
        0,
        1,
        2,
        EXIT_STATE_IN_USE.into(),
        SERVER_HANDED_OVER,
        jetty_platform::launch::TAKE_OVER_BUSY.into(),
        101,
        130,
        143,
    ];
    let distinct: std::collections::BTreeSet<i32> = codes.into_iter().collect();
    assert_eq!(distinct.len(), codes.len(), "{codes:?}");
}

#[test]
fn a_server_still_starting_when_the_wait_ends_is_left_running() {
    let pauses = Cell::new(0);
    let got = wait_for_start(
        || false,
        || None,
        |_| {
            pauses.set(pauses.get() + 1);
            pauses.get() < 5
        },
    );
    assert_eq!(got, Started::StillStarting);
    assert_eq!(pauses.get(), 5);
}

#[test]
fn only_a_server_that_exited_is_a_failure_and_its_line_says_why() {
    let (state, log) = (Path::new("/s/jetty"), Path::new("/s/jetty/server.log"));
    let line = |s: Started| start_failure(s, state, log);
    assert_eq!(line(Started::Answers), None);
    assert_eq!(line(Started::StillStarting), None);
    assert_eq!(
        line(Started::Exited(exit_code(EXIT_STATE_IN_USE.into()))).as_deref(),
        Some("another server uses the state folder (/s/jetty)")
    );
    assert_eq!(
        line(Started::Exited(exit_code(1))).as_deref(),
        Some("the server exited at start (exit status: 1); see /s/jetty/server.log")
    );
    assert_eq!(
        line(Started::Exited(exit_code(0))).as_deref(),
        Some("the server exited without starting; see /s/jetty/server.log")
    );
    assert_eq!(
        line(Started::Exited(ServerExit { code: None })).as_deref(),
        Some("the server exited at start (ended by a signal); see /s/jetty/server.log")
    );
}

#[test]
fn only_a_state_folder_refusal_exits_with_its_code() {
    let refused = || {
        Err::<(), _>(PlatformError::StateInUse {
            path: PathBuf::from("/s/jetty/state.lock"),
        })
        .context("refusing to start")
        .context("serve")
    };
    assert!(state_in_use(&refused().unwrap_err()));
    assert_eq!(
        serve_exit(refused()).unwrap(),
        ExitCode::from(EXIT_STATE_IN_USE)
    );
    let other = || Err::<(), _>(PlatformError::NoRuntimeDir).context("runtime directory");
    assert!(!state_in_use(&other().unwrap_err()));
    assert!(
        serve_exit(other()).is_err(),
        "other errors keep main's exit"
    );
    assert_eq!(serve_exit(Ok(())).unwrap(), ExitCode::SUCCESS);
}

/// A server answering at the socket is an answer; with none, and the deadline passed, there is none, at once.
#[cfg(target_os = "linux")]
#[test]
fn a_server_answers_by_the_deadline_or_not() {
    let dir = tempfile::tempdir().expect("dir");
    let socket = dir.path().join("server.sock");
    let far = Instant::now() + Duration::from_secs(10);
    let listener = jetty_platform::listen_at(&socket).expect("listen");
    assert!(answered_by(&socket, far));
    drop(listener);
    assert!(!answered_by(&dir.path().join("none.sock"), Instant::now()));
}
