//! Starting the server in the background: the child's command line and output, the wait for it to answer, the line
//! a failed start prints, and the foreground server's exit code. On Linux the keeper starts it ([`keeper`]).

#[cfg(target_os = "linux")]
mod keeper;

use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::os::unix::process::CommandExt;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use anyhow::Context;
use jetty_platform::{
    PlatformError, connect_at, create_private_dir_all, runtime_dir, socket_path_in, state_dir,
};

use crate::log::{KEEPER_ARG, LOG_ARG, TAKE_OVER_ARG, open_log};
use crate::state_lock::pause_until;

/// How long the daemonizing `jetty-server` waits for the server it started to answer on the
/// socket or exit, so a server that refuses to start can say why to whoever started it (#344).
/// A server still starting after this (waiting for a finishing server's lock, up to
/// [`LOCK_WAIT`](crate::state_lock::LOCK_WAIT)) is left running and reported as started; the
/// client's own retry covers it.
pub(crate) const DAEMON_WAIT: Duration = Duration::from_secs(2);
/// The pause between the daemonizing `jetty-server`'s checks on the server it started.
const DAEMON_POLL: Duration = Duration::from_millis(20);
/// The foreground server's exit code when it refuses to start because another server uses its
/// state folder (#299). The daemonizing `jetty-server` reads it to report the refusal (#344).
const EXIT_STATE_IN_USE: u8 = 3;

/// The server's stdout and stderr: the log at `path`, or `/dev/null` (with a warning on this
/// process's stderr, still the caller's) when the log cannot be opened or its handle duplicated,
/// so a bad log never stops the start.
fn server_stdio(path: &Path) -> (Stdio, Stdio) {
    server_stdio_with(path, &mut |line| eprintln!("{line}"), File::try_clone)
}

/// [`server_stdio`] with its warnings going to `warn` and the handle duplicated by `dup`.
fn server_stdio_with(
    path: &Path,
    warn: &mut impl FnMut(String),
    dup: impl FnOnce(&File) -> std::io::Result<File>,
) -> (Stdio, Stdio) {
    match open_log(path, warn) {
        Ok(log) => match dup(&log) {
            Ok(copy) => (copy.into(), log.into()),
            Err(e) => {
                warn(format!(
                    "jetty-server: no log, output discarded: duplicate log handle: {e}"
                ));
                (Stdio::null(), Stdio::null())
            }
        },
        Err(e) => {
            warn(format!("jetty-server: no log, output discarded: {e:#}"));
            (Stdio::null(), Stdio::null())
        }
    }
}

/// The command line `daemonize` starts the server with: `--foreground --log <log>`, or plain
/// `--foreground` when `log` is not UTF-8 (`main` reads its arguments as UTF-8). That server
/// then logs to its stderr, which is the log all the same, only not size-capped within the run.
/// With `keeper` (a start through the keeper), [`KEEPER_ARG`] follows `--foreground`: the server
/// registers its terminals with the keeper.
fn child_args(log: &Path, keeper: bool) -> Vec<OsString> {
    let mut args = vec![OsString::from("--foreground")];
    if keeper {
        args.push(OsString::from(KEEPER_ARG));
    }
    with_log(args, log)
}

/// The command line an upgrade's starter has the keeper start the newer build's server with: [`child_args`] through
/// the keeper, [`TAKE_OVER_ARG`] after [`KEEPER_ARG`].
fn take_over_args(log: &Path) -> Vec<OsString> {
    let args = ["--foreground", KEEPER_ARG, TAKE_OVER_ARG].map(OsString::from);
    with_log(args.into(), log)
}

/// `args`, then `--log <log>` when `log` is UTF-8.
fn with_log(mut args: Vec<OsString>, log: &Path) -> Vec<OsString> {
    if let Some(log) = log.to_str() {
        args.extend([OsString::from(LOG_ARG), OsString::from(log)]);
    }
    args
}

/// Starts `jetty-server --foreground` in the background ([`start_in_background`]), with its
/// output going to the log file, then waits for it as [`wait_for_start`] does. A server that
/// exited first is reported in one line on stderr ([`start_failure`]) and a failed exit; the
/// server is never killed.
pub(crate) fn daemonize() -> anyhow::Result<ExitCode> {
    let dir = state_dir()?;
    create_private_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let log = dir.join("server.log");
    let started = start_in_background(&dir, &log)?;
    Ok(match start_failure(started, &dir, &log) {
        None => ExitCode::SUCCESS,
        Some(line) => {
            eprintln!("{line}");
            ExitCode::FAILURE
        }
    })
}

/// `jetty-server --take-over`, which a newer build's window runs to upgrade (ADR-0037): has the keeper start this
/// executable as the server that takes over from the running one, and waits for the upgrade to end
/// ([`keeper::take_over`]). Prints exactly one line on stdout on every path, and exits 0 when the new server took
/// over, 75 (`EXIT_BUSY`) when another upgrade is in progress, 1 when it did not happen (the line says why;
/// with no state folder, "no state folder: <why>", and nothing is started).
#[cfg(target_os = "linux")]
pub(crate) fn take_over() -> ExitCode {
    let outcome = match state_folder(state_dir()) {
        Ok(dir) => {
            let log = dir.join("server.log");
            match runtime_dir().context("find the runtime folder") {
                Ok(runtime) => keeper::take_over(&runtime, &dir, &log),
                Err(e) => keeper::TookOver::Failed(format!("{e:#}")),
            }
        }
        Err(line) => keeper::TookOver::Failed(line),
    };
    println!("{}", outcome.line());
    ExitCode::from(outcome.exit_code())
}

/// The state folder `dir` names (`state_dir`'s answer), made if missing; `Err` is the starter's line when there is
/// none: "no state folder: " and why.
#[cfg(target_os = "linux")]
fn state_folder(dir: Result<PathBuf, PlatformError>) -> Result<PathBuf, String> {
    let dir = dir.map_err(|e| format!("no state folder: {e}"))?;
    create_private_dir_all(&dir)
        .map_err(|e| format!("no state folder: create {}: {e}", dir.display()))?;
    Ok(dir)
}

/// Has the keeper start the server as its child ([`keeper::start_server`]), the whole start ending [`DAEMON_WAIT`] from
/// now. When no working keeper takes the start, one line on stderr says why, and the server is started without one
/// ([`start_plain`], with a wait of its own): it works the same, only its terminals do not outlive a crash. A start the
/// keeper took but left unanswered may still have started a server, so a server answering by the same deadline
/// ([`answered_by`]) is the start, and only none answering starts one without the keeper ([`after_keeper_start`]);
/// two servers would race for the state folder. The log is rotated and opened first, so a log that cannot be opened
/// is reported here either way; the keeper opens it again for the server it starts.
///
/// # Errors
/// The start failed other than for want of a keeper (see [`keeper::KeeperStartError`]), or the
/// plain start failed.
#[cfg(target_os = "linux")]
fn start_in_background(state: &Path, log: &Path) -> anyhow::Result<Started> {
    let stdio = server_stdio(log);
    let deadline = Instant::now() + DAEMON_WAIT;
    let cause = match runtime_dir().context("find the runtime folder") {
        Ok(runtime) => {
            let result = keeper::start_server(&runtime, state, log, deadline);
            let answered = || answered_by(&socket_path_in(&runtime), deadline);
            match after_keeper_start(result, answered)? {
                AfterKeeper::Done(started) => return Ok(started),
                AfterKeeper::Plain(cause) => cause,
            }
        }
        Err(e) => e,
    };
    eprintln!(
        "jetty-server: starting the server without the keeper, so its terminals will not outlive a crash: {cause:#}"
    );
    start_plain(log, stdio)
}

/// What follows a start through the keeper.
#[cfg(target_os = "linux")]
#[derive(Debug)]
enum AfterKeeper {
    /// The start is over, as this says.
    Done(Started),
    /// No server is known to run: one is started without the keeper, and this says why.
    Plain(anyhow::Error),
}

/// What follows a start through the keeper that ended as `result`. A start the keeper took but left unanswered may
/// still have started a server, so only then is `answered` asked (whether a server answers by the start's deadline):
/// a server answering is the start, and only none answering starts one without the keeper.
///
/// # Errors
/// The start failed other than for want of a keeper ([`keeper::KeeperStartError::Failed`]).
#[cfg(target_os = "linux")]
fn after_keeper_start(
    result: Result<Started, keeper::KeeperStartError>,
    answered: impl FnOnce() -> bool,
) -> anyhow::Result<AfterKeeper> {
    Ok(match result {
        Ok(started) => AfterKeeper::Done(started),
        Err(keeper::KeeperStartError::Failed(e)) => return Err(e),
        Err(keeper::KeeperStartError::Unanswered(_)) if answered() => {
            AfterKeeper::Done(Started::Answers)
        }
        Err(keeper::KeeperStartError::NoKeeper(e) | keeper::KeeperStartError::Unanswered(e)) => {
            AfterKeeper::Plain(e)
        }
    })
}

/// Starts the server ([`start_plain`]).
///
/// # Errors
/// The server could not be started.
#[cfg(not(target_os = "linux"))]
fn start_in_background(_state: &Path, log: &Path) -> anyhow::Result<Started> {
    start_plain(log, server_stdio(log))
}

/// Starts the server detached from this process and the caller's terminal job control (its
/// own process group), with `stdio` (its stdout and stderr, the log [`server_stdio`] opened),
/// and waits for it, for at most [`DAEMON_WAIT`].
///
/// # Errors
/// The server could not be started.
fn start_plain(log: &Path, (out, err): (Stdio, Stdio)) -> anyhow::Result<Started> {
    let exe = std::env::current_exe().context("locate own executable")?;
    let mut child = Command::new(exe)
        .args(child_args(log, false))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()
        .context("start background server")?;
    // No runtime directory: the server fails on it too, and its exit is the report.
    let socket = runtime_dir().ok().map(|d| socket_path_in(&d));
    let deadline = Instant::now() + DAEMON_WAIT;
    Ok(wait_for_start(
        || socket.as_deref().is_some_and(|s| connect_at(s).is_ok()),
        || child.try_wait().ok().flatten().map(ServerExit::from),
        |d| pause_until(deadline, d),
    ))
}

/// How a server `daemonize` started ended: its exit code, or `None` when a signal ended it (the
/// keeper reports no more than that).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ServerExit {
    code: Option<i32>,
}

impl ServerExit {
    /// Whether it exited with code 0.
    fn success(self) -> bool {
        self.code == Some(0)
    }
}

impl From<ExitStatus> for ServerExit {
    fn from(status: ExitStatus) -> Self {
        Self {
            code: status.code(),
        }
    }
}

impl fmt::Display for ServerExit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.code {
            Some(code) => write!(f, "exit status: {code}"),
            None => f.write_str("ended by a signal"),
        }
    }
}

/// How the server `daemonize` started went, as far as it waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Started {
    /// A server answers on the socket.
    Answers,
    /// The wait ended with the server still running.
    StillStarting,
    /// The server exited first, this way, and no server answers.
    Exited(ServerExit),
}

/// Waits for a started server: until a server `answers` on the socket, or the server has
/// `exited`, checking every [`DAEMON_POLL`] until `pause` says the wait is over. A server that
/// exited with success stepped aside for one already running, so the socket is asked once more.
fn wait_for_start(
    mut answers: impl FnMut() -> bool,
    mut exited: impl FnMut() -> Option<ServerExit>,
    mut pause: impl FnMut(Duration) -> bool,
) -> Started {
    loop {
        if answers() {
            return Started::Answers;
        }
        if let Some(status) = exited() {
            if status.success() && answers() {
                return Started::Answers;
            }
            return Started::Exited(status);
        }
        if !pause(DAEMON_POLL) {
            return Started::StillStarting;
        }
    }
}

/// Whether a server answers on `socket` by `deadline`: [`wait_for_start`] with no exit to watch, for a start whose
/// server cannot be watched (the keeper left it unanswered). A deadline passed checks once.
#[cfg(target_os = "linux")]
fn answered_by(socket: &Path, deadline: Instant) -> bool {
    let started = wait_for_start(
        || connect_at(socket).is_ok(),
        || None,
        |d| pause_until(deadline, d),
    );
    started == Started::Answers
}

/// The line `daemonize` prints for `started`, naming the `state` folder or the `log`; `None`
/// when the server started or may still.
fn start_failure(started: Started, state: &Path, log: &Path) -> Option<String> {
    let Started::Exited(status) = started else {
        return None;
    };
    Some(if status.code == Some(EXIT_STATE_IN_USE.into()) {
        format!("another server uses the state folder ({})", state.display())
    } else if status.success() {
        format!("the server exited without starting; see {}", log.display())
    } else {
        format!(
            "the server exited at start ({status}); see {}",
            log.display()
        )
    })
}

/// The foreground server's exit for `served`, as `main` would have it, except that a refusal
/// because another server uses the state folder is printed as `main` prints an error (it lands
/// in the log) and exits with [`EXIT_STATE_IN_USE`].
pub(crate) fn serve_exit(served: anyhow::Result<()>) -> anyhow::Result<ExitCode> {
    match served {
        Err(e) if state_in_use(&e) => {
            eprintln!("Error: {e:?}");
            Ok(ExitCode::from(EXIT_STATE_IN_USE))
        }
        served => served.map(|()| ExitCode::SUCCESS),
    }
}

/// Whether `e`'s chain holds [`PlatformError::StateInUse`].
fn state_in_use(e: &anyhow::Error) -> bool {
    e.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<PlatformError>(),
            Some(PlatformError::StateInUse { .. })
        )
    })
}

#[cfg(test)]
mod tests {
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
        for keeper in [false, true] {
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
                keeper: true,
                take_over: true,
            })
        );
        // The argument is hidden.
        assert!(!USAGE.contains(LOG_ARG));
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
}
