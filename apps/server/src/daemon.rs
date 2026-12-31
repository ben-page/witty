//! Starting the server in the background: the child's command line and output, the wait for it to answer, the line
//! a failed start prints, and the foreground server's exit code. On Linux the keeper starts it ([`keeper`]), and
//! whichever of the two this process starts gets a systemd scope of its own where there are scopes ([`scope`]).

#[cfg(target_os = "linux")]
mod keeper;
mod scope;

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
use witty_platform::{
    PlatformError, connect_at, create_private_dir_all, runtime_dir, socket_path_in, state_dir,
};
use witty_protocol::keeper::SERVER_HANDED_OVER;

use crate::log::{KEEPER_ARG, KeeperArg, LOG_ARG, NO_KEEPER_ARG, TAKE_OVER_ARG, open_log};
use crate::state_lock::pause_until;
use scope::ServerScope;
pub(crate) use scope::own_unit;

/// How long the daemonizing `witty-server` waits for the server it started to answer on the
/// socket or exit, so a server that refuses to start can say why to whoever started it (#344).
/// A server still starting after this (waiting for a finishing server's lock, up to
/// [`LOCK_WAIT`](crate::state_lock::LOCK_WAIT)) is left running and reported as started; the
/// client's own retry covers it.
pub(crate) const DAEMON_WAIT: Duration = Duration::from_secs(2);
/// The pause between the daemonizing `witty-server`'s checks on the server it started.
const DAEMON_POLL: Duration = Duration::from_millis(20);
/// The foreground server's exit code when it refuses to start because another server uses its
/// state folder (#299). The daemonizing `witty-server` reads it to report the refusal (#344).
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
                    "witty-server: no log, output discarded: duplicate log handle: {e}"
                ));
                (Stdio::null(), Stdio::null())
            }
        },
        Err(e) => {
            warn(format!("witty-server: no log, output discarded: {e:#}"));
            (Stdio::null(), Stdio::null())
        }
    }
}

/// The command line `daemonize` starts the server with: `--foreground --log <log>`, or plain
/// `--foreground` when `log` is not UTF-8 (`main` reads its arguments as UTF-8). That server
/// then logs to its stderr, which is the log all the same, only not size-capped within the run.
/// What `keeper` says follows `--foreground`: [`KEEPER_ARG`] for a start through the keeper, so the
/// server registers its terminals with it, or [`NO_KEEPER_ARG`] and the cause for a start for want
/// of one. The cause loses any NUL, which no argument can hold: a message never fails the start.
fn child_args(log: &Path, keeper: KeeperArg<'_>) -> Vec<OsString> {
    let mut args = vec![OsString::from("--foreground")];
    match keeper {
        KeeperArg::Unsaid => {}
        KeeperArg::Started => args.push(OsString::from(KEEPER_ARG)),
        KeeperArg::Missing(why) => {
            args.extend([NO_KEEPER_ARG.into(), why.replace('\0', "").into()]);
        }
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

/// Starts `witty-server --foreground` in the background ([`start_in_background`]), with its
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

/// `witty-server --take-over`, which a newer build's window runs to upgrade (ADR-0037): has the keeper start this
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
/// ([`start_plain`], with a wait of its own) and given the cause, which it logs, and it tells its windows
/// ([`NO_KEEPER_ARG`]): it works the same, only its terminals do not outlive a crash. A start the keeper took but left
/// unanswered may still have started a server, so a server answering by the same deadline ([`answered_by`]) is the
/// start, and only none answering starts one without the keeper ([`after_keeper_start`]); two servers would race for
/// the state folder. The log is rotated and opened first, so a log that cannot be opened is reported here either way;
/// the keeper opens it again for the server it starts.
///
/// # Errors
/// The start failed other than for want of a keeper (see [`keeper::KeeperStartError`]), or the
/// plain start failed.
#[cfg(target_os = "linux")]
fn start_in_background(state: &Path, log: &Path) -> anyhow::Result<Started> {
    let stdio = server_stdio(log);
    let mut deadline = Instant::now() + DAEMON_WAIT;
    let scope = ServerScope::for_this_process();
    let cause = match runtime_dir().context("find the runtime folder") {
        Ok(runtime) => {
            let result = keeper::start_server(&runtime, state, log, &scope, &mut deadline);
            let answered = || answered_by(&socket_path_in(&runtime), deadline);
            match after_keeper_start(result, answered)? {
                AfterKeeper::Done(started) => return Ok(started),
                AfterKeeper::Plain(cause) => cause,
            }
        }
        Err(e) => e,
    };
    let why = format!("{cause:#}");
    eprintln!(
        "witty-server: starting the server without the keeper, so its terminals will not outlive a crash: {why}"
    );
    start_plain(log, KeeperArg::Missing(&why), &scope, stdio)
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
    let scope = ServerScope::for_this_process();
    start_plain(log, KeeperArg::Unsaid, &scope, server_stdio(log))
}

/// Starts the server detached from this process and the caller's terminal job control (its
/// own process group) and in `scope`, with what `keeper` says on its command line and `stdio` (its
/// stdout and stderr, the log [`server_stdio`] opened), and waits for it. Placing it in the scope and
/// the wait take at most [`DAEMON_WAIT`] together.
///
/// # Errors
/// The server could not be started.
fn start_plain(
    log: &Path,
    keeper: KeeperArg<'_>,
    scope: &ServerScope,
    (out, err): (Stdio, Stdio),
) -> anyhow::Result<Started> {
    let exe = std::env::current_exe().context("locate own executable")?;
    let deadline = Instant::now() + DAEMON_WAIT;
    let mut server = Command::new(exe);
    server
        .args(child_args(log, keeper))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    let mut child = scope
        .spawn(&mut server)
        .context("start background server")?;
    // No runtime directory: the server fails on it too, and its exit is the report.
    let socket = runtime_dir().ok().map(|d| socket_path_in(&d));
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
    /// The wait ended with the server still running, or it handed itself over to a newer build's server, which does not
    /// answer yet.
    StillStarting,
    /// The server exited first, this way, and no server answers.
    Exited(ServerExit),
}

/// Waits for a started server: until a server `answers` on the socket, or the server has
/// `exited`, checking every [`DAEMON_POLL`] until `pause` says the wait is over. A server that
/// exited with success stepped aside for one already running, and one that exited with [`SERVER_HANDED_OVER`] handed
/// itself to a newer build's server, so the socket is asked once more. With no answer the first failed to start; after
/// the second, the newer server is still binding the socket.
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
            let handed_over = status.code == Some(SERVER_HANDED_OVER);
            if (status.success() || handed_over) && answers() {
                return Started::Answers;
            }
            if handed_over {
                return Started::StillStarting;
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
mod tests;
