use super::*;
use std::sync::Arc;

#[test]
fn only_jetty_latency_trace_1_turns_the_trace_on() {
    assert!(latency_trace(Some("1")));
    for off in [None, Some(""), Some("0"), Some("true"), Some(" 1")] {
        assert!(!latency_trace(off), "{off:?}");
    }
}

/// The trace's target reaches the log only when the trace is on, whatever
/// `JETTY_LOG` says.
#[test]
fn the_trace_reaches_the_log_only_when_asked() {
    use tracing::Level;
    for level in [Level::ERROR, Level::WARN, Level::INFO, Level::TRACE] {
        assert!(log_filter(level, true).would_enable("jetty_latency", &Level::INFO));
        assert!(!log_filter(level, false).would_enable("jetty_latency", &Level::INFO));
    }
    let filter = log_filter(Level::WARN, true);
    assert!(filter.would_enable("jetty_server", &Level::WARN));
    assert!(!filter.would_enable("jetty_server", &Level::INFO));
}

fn mode_of(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn writes_under_the_run_cap_never_rotate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let log = RotatingLog::open(path.clone(), 10, Box::new(|_| Ok(()))).unwrap();
    (&log).write_all(b"12345").unwrap();
    (&log).write_all(b"67890").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"1234567890");
    assert!(!dir.path().join("server.log.1").exists());
}

#[test]
fn a_write_past_the_run_cap_rotates_once_then_again_replacing_the_old() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let old = dir.path().join("server.log.1");
    let log = RotatingLog::open(path.clone(), 10, Box::new(|_| Ok(()))).unwrap();
    (&log).write_all(b"aaaaaaaa").unwrap();
    (&log).write_all(b"bbbb").unwrap();
    assert_eq!(std::fs::read(&old).unwrap(), b"aaaaaaaa");
    assert_eq!(std::fs::read(&path).unwrap(), b"bbbb");
    assert_eq!(mode_of(&path), 0o600);

    (&log).write_all(b"cccccccc").unwrap();
    assert_eq!(std::fs::read(&old).unwrap(), b"bbbb");
    assert_eq!(std::fs::read(&path).unwrap(), b"cccccccc");
    assert_eq!(mode_of(&path), 0o600);
}

#[test]
fn a_failed_run_rotation_keeps_appending_and_does_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let old = dir.path().join("server.log.1");
    std::fs::create_dir(&old).unwrap();
    std::fs::write(old.join("f"), b"x").unwrap();
    let log = RotatingLog::open(path.clone(), 10, Box::new(|_| Ok(()))).unwrap();
    (&log).write_all(b"aaaaaaaa").unwrap();
    (&log).write_all(b"bbbb").unwrap();
    (&log).write_all(b"cc").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"aaaaaaaabbbbcc");
    assert!(old.join("f").exists());
}

#[test]
fn a_log_moved_away_is_not_replaced_and_a_new_one_is_started() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let moved = dir.path().join("moved.log");
    let log = RotatingLog::open(path.clone(), 10, Box::new(|_| Ok(()))).unwrap();
    (&log).write_all(b"aaaaaaaa").unwrap();
    std::fs::rename(&path, &moved).unwrap();
    (&log).write_all(b"bbbb").unwrap();
    assert_eq!(std::fs::read(&moved).unwrap(), b"aaaaaaaa");
    assert_eq!(std::fs::read(&path).unwrap(), b"bbbb");
    assert_eq!(mode_of(&path), 0o600);
    assert!(!dir.path().join("server.log.1").exists());
}

#[test]
fn a_rotation_whose_reopen_failed_reopens_at_the_next_one() {
    // The state a rename that succeeded and a reopen that failed leave: the held file is
    // `<path>.1` and `path` is gone.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let old = dir.path().join("server.log.1");
    let log = RotatingLog::open(path.clone(), 10, Box::new(|_| Ok(()))).unwrap();
    (&log).write_all(b"aaaaaaaa").unwrap();
    std::fs::rename(&path, &old).unwrap();
    (&log).write_all(b"bbbb").unwrap();
    assert_eq!(std::fs::read(&old).unwrap(), b"aaaaaaaa");
    assert_eq!(std::fs::read(&path).unwrap(), b"bbbb");
    // Capped again from here: the next rotation moves the new log over `.1`.
    (&log).write_all(b"cccccccc").unwrap();
    assert_eq!(std::fs::read(&old).unwrap(), b"bbbb");
    assert_eq!(std::fs::read(&path).unwrap(), b"cccccccc");
}

/// The (device, inode) of each file a [`recording_follow`] was given, in order.
type Seen = Arc<Mutex<Vec<(u64, u64)>>>;

/// A [`Follow`] that records the (device, inode) of each file it is given, and fails with
/// `fail` when set.
fn recording_follow(fail: Option<&'static str>) -> (Follow, Seen) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    let follow: Follow = Box::new(move |file: &File| {
        let m = file.metadata()?;
        record.lock().unwrap().push((m.dev(), m.ino()));
        fail.map_or(Ok(()), |e| Err(std::io::Error::other(e)))
    });
    (follow, seen)
}

fn identity(p: &Path) -> (u64, u64) {
    let m = std::fs::metadata(p).unwrap();
    (m.dev(), m.ino())
}

#[test]
fn each_rotation_points_stdout_and_stderr_at_the_new_log() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let (follow, seen) = recording_follow(None);
    let log = RotatingLog::open(path.clone(), 10, follow).unwrap();
    (&log).write_all(b"aaaaaaaa").unwrap();
    assert!(seen.lock().unwrap().is_empty(), "not before a rotation");
    (&log).write_all(b"bbbb").unwrap();
    assert_eq!(*seen.lock().unwrap(), [identity(&path)]);
    (&log).write_all(b"cccccccc").unwrap();
    let first = seen.lock().unwrap()[0];
    assert_eq!(*seen.lock().unwrap(), [first, identity(&path)]);
    assert_ne!(first, identity(&path));
}

#[test]
fn a_rotation_that_keeps_the_held_file_leaves_stdout_and_stderr_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    std::fs::create_dir(dir.path().join("server.log.1")).unwrap();
    std::fs::write(dir.path().join("server.log.1").join("f"), b"x").unwrap();
    let (follow, seen) = recording_follow(None);
    let log = RotatingLog::open(path.clone(), 10, follow).unwrap();
    (&log).write_all(b"aaaaaaaa").unwrap();
    (&log).write_all(b"bbbb").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"aaaaaaaabbbb");
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn a_log_moved_away_points_stdout_and_stderr_at_the_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let (follow, seen) = recording_follow(None);
    let log = RotatingLog::open(path.clone(), 10, follow).unwrap();
    (&log).write_all(b"aaaaaaaa").unwrap();
    std::fs::rename(&path, dir.path().join("moved.log")).unwrap();
    (&log).write_all(b"bbbb").unwrap();
    assert_eq!(*seen.lock().unwrap(), [identity(&path)]);
}

#[test]
fn stdout_and_stderr_that_cannot_follow_are_reported_in_the_new_log() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let (follow, seen) = recording_follow(Some("no dup2"));
    let log = RotatingLog::open(path.clone(), 100, follow).unwrap();
    (&log).write_all(&[b'a'; 90]).unwrap();
    (&log).write_all(b"bbbbbbbbbbbbbbbbbbbb").unwrap();
    assert_eq!(seen.lock().unwrap().len(), 1);
    let new = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        new,
        "jetty-server: stderr still goes to the old log: no dup2\nbbbbbbbbbbbbbbbbbbbb"
    );
}

#[test]
fn a_log_another_start_rotated_is_not_replaced_by_the_new_one() {
    // Another `jetty-server` start moved this run's log to `.1` and created a new one.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let old = dir.path().join("server.log.1");
    let log = RotatingLog::open(path.clone(), 10, Box::new(|_| Ok(()))).unwrap();
    (&log).write_all(b"aaaaaaaa").unwrap();
    std::fs::rename(&path, &old).unwrap();
    drop(open_append(&path).unwrap());
    std::fs::write(&path, b"new").unwrap();
    (&log).write_all(b"bbbb").unwrap();
    assert_eq!(std::fs::read(&old).unwrap(), b"aaaaaaaa");
    assert_eq!(std::fs::read(&path).unwrap(), b"newbbbb");
}

#[test]
fn the_log_argument_selects_the_rotating_writer_and_its_absence_stderr() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    let a = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let stderr = a(&["--foreground"]);
    assert_eq!(
        parse_foreground(&stderr).map(|f| f.log),
        Some(ForegroundLog::Stderr)
    );
    let with = a(&["--foreground", "--log", path.to_str().unwrap()]);
    assert_eq!(
        parse_foreground(&with).map(|f| f.log),
        Some(ForegroundLog::File(path.as_path()))
    );
    assert!(run_log(&ForegroundLog::File(&path)).is_some());
    assert!(run_log(&ForegroundLog::Stderr).is_none());
    // A log that cannot be opened falls back to stderr.
    assert!(
        run_log(&ForegroundLog::File(
            &dir.path().join("no/such/dir/server.log")
        ))
        .is_none()
    );
}

#[test]
fn a_log_argument_without_a_path_or_with_extras_is_refused() {
    let a = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(parse_foreground(&a(&["--foreground", "--log"])), None);
    assert_eq!(parse_foreground(&a(&["--foreground", "--lg", "x"])), None);
    assert_eq!(
        parse_foreground(&a(&["--foreground", "--log", "x", "y"])),
        None
    );
    assert_eq!(parse_foreground(&a(&["--foreground", "x"])), None);
}

#[test]
fn the_keeper_argument_follows_foreground() {
    let a = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        parse_foreground(&a(&["--foreground", "--keeper"])),
        Some(Foreground {
            log: ForegroundLog::Stderr,
            keeper: KeeperArg::Started,
            take_over: false,
        })
    );
    assert_eq!(
        parse_foreground(&a(&["--foreground", "--keeper", "--log", "/s/server.log"])),
        Some(Foreground {
            log: ForegroundLog::File(Path::new("/s/server.log")),
            keeper: KeeperArg::Started,
            take_over: false,
        })
    );
    assert_eq!(
        parse_foreground(&a(&["--foreground", "--log", "/s/server.log"])).map(|f| f.keeper),
        Some(KeeperArg::Unsaid)
    );
    // Only right after `--foreground`, and only once.
    assert_eq!(parse_foreground(&a(&["--keeper"])), None);
    assert_eq!(
        parse_foreground(&a(&["--foreground", "--log", "x", "--keeper"])),
        None
    );
    assert_eq!(
        parse_foreground(&a(&["--foreground", "--keeper", "--keeper"])),
        None
    );
    assert!(!crate::USAGE.contains(KEEPER_ARG), "the argument is hidden");
}

#[test]
fn the_no_keeper_argument_carries_its_cause() {
    let a = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let missing = |why, log| {
        Some(Foreground {
            log,
            keeper: KeeperArg::Missing(why),
            take_over: false,
        })
    };
    let file = || ForegroundLog::File(Path::new("/s/server.log"));
    // Any one argument is the cause, also one that looks like another argument.
    for why in ["no keeper: none found", "", "--log", "--keeper"] {
        assert_eq!(
            parse_foreground(&a(&["--foreground", "--no-keeper", why])),
            missing(why, ForegroundLog::Stderr)
        );
        assert_eq!(
            parse_foreground(&a(&[
                "--foreground",
                "--no-keeper",
                why,
                "--log",
                "/s/server.log"
            ])),
            missing(why, file())
        );
    }
    for refused in [
        &["--foreground", "--no-keeper"][..],
        &["--foreground", "--keeper", "--no-keeper", "x"],
        &["--foreground", "--no-keeper", "x", "--keeper"],
        &["--foreground", "--no-keeper", "x", "--take-over"],
        &["--foreground", "--log", "x", "--no-keeper", "y"],
    ] {
        assert_eq!(parse_foreground(&a(refused)), None, "{refused:?}");
    }
    assert!(
        !crate::USAGE.contains(NO_KEEPER_ARG),
        "the argument is hidden"
    );
}

#[test]
fn off_is_only_for_a_server_that_should_have_a_keeper() {
    use CrashProtectionOffView::NoKeeper;
    for (keeper, unlinked) in [
        (KeeperArg::Unsaid, None),
        (KeeperArg::Started, Some(NoKeeper)),
        (KeeperArg::Missing("x"), Some(NoKeeper)),
    ] {
        assert_eq!(keeper.off(false), unlinked, "{keeper:?}");
        assert_eq!(keeper.off(true), None, "{keeper:?}, linked");
    }
}

#[test]
fn a_large_log_is_rotated_at_start() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("server.log");
    let old = dir.path().join("server.log.1");
    let big = |extra: u64| vec![b'x'; usize::try_from(LOG_MAX + extra).unwrap()];
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

    // No log yet: it is created, private, and nothing is rotated.
    drop(open_log(&log, &mut |_| {}).unwrap());
    assert_eq!(mode(&log), 0o600);
    assert!(!old.exists());

    // Exactly at the limit: kept and appended to.
    std::fs::write(&log, big(0)).unwrap();
    drop(open_log(&log, &mut |_| {}).unwrap());
    assert_eq!(std::fs::metadata(&log).unwrap().len(), LOG_MAX);
    assert!(!old.exists());

    // One byte over, with an older generation there: rotated, the old one replaced.
    std::fs::write(&old, b"older").unwrap();
    std::fs::write(&log, big(1)).unwrap();
    drop(open_log(&log, &mut |_| {}).unwrap());
    assert_eq!(std::fs::metadata(&old).unwrap().len(), LOG_MAX + 1);
    assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);
    assert_eq!(mode(&log), 0o600);
}

#[test]
fn a_failed_rotation_is_an_error_and_the_log_is_still_appended_to() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("server.log");
    // The next generation is a non-empty directory, so the rename fails.
    let old = dir.path().join("server.log.1");
    std::fs::create_dir(&old).unwrap();
    std::fs::write(old.join("f"), b"x").unwrap();
    std::fs::write(&log, vec![b'x'; usize::try_from(LOG_MAX + 1).unwrap()]).unwrap();
    assert!(rotate_log(&log).is_err());
    let mut warnings = Vec::new();
    drop(open_log(&log, &mut |w| warnings.push(w)).unwrap());
    assert_eq!(std::fs::metadata(&log).unwrap().len(), LOG_MAX + 1);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].starts_with("jetty-server: ") && warnings[0].contains("not rotated"),
        "{warnings:?}"
    );
    assert!(
        warnings[0].contains(&log.display().to_string()),
        "{warnings:?}"
    );
}

#[test]
fn a_log_that_is_a_directory_is_not_rotated() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("server.log");
    std::fs::create_dir(&log).unwrap();
    assert!(rotate_log(&log).is_ok());
    assert!(log.is_dir());
}

#[test]
fn the_take_over_argument_follows_the_keeper_argument() {
    let a = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        parse_foreground(&a(&[
            "--foreground",
            "--keeper",
            "--take-over",
            "--log",
            "/s/server.log"
        ])),
        Some(Foreground {
            log: ForegroundLog::File(Path::new("/s/server.log")),
            keeper: KeeperArg::Started,
            take_over: true,
        })
    );
    assert_eq!(
        parse_foreground(&a(&["--foreground", "--keeper", "--take-over"])).map(|f| f.take_over),
        Some(true)
    );
    // Only a server the keeper started takes over, and only there.
    assert_eq!(parse_foreground(&a(&["--foreground", "--take-over"])), None);
    assert_eq!(
        parse_foreground(&a(&[
            "--foreground",
            "--keeper",
            "--log",
            "x",
            "--take-over"
        ])),
        None
    );
    assert!(
        !crate::USAGE.contains(TAKE_OVER_ARG),
        "the argument is hidden"
    );
}
