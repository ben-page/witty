//! The foreground run's command line ([`parse_foreground`]): where it logs, what it says of the keeper ([`KeeperArg`])
//! and whether it takes over. And the server's log: the size-capped log of a daemonized run and its rotation, and the
//! tracing setup (`WITTY_LOG`, the latency split trace's target).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::Context;
use witty_protocol::CrashProtectionOffView;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

/// A log longer than this many bytes is rotated at the next daemonized start.
const LOG_MAX: u64 = 1024 * 1024;

/// Renames a log over [`LOG_MAX`] bytes to `<path>.1`, replacing an older one, so the next open
/// starts a new log. Anything that is not a regular file is left alone.
fn rotate_log(path: &Path) -> std::io::Result<()> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(());
    };
    if !meta.is_file() || meta.len() <= LOG_MAX {
        return Ok(());
    }
    let mut old = path.as_os_str().to_owned();
    old.push(".1");
    std::fs::rename(path, old)
}

/// Opens `path` for appending, creating it private to the user. A log over [`LOG_MAX`] bytes
/// becomes `<path>.1` first; if that fails `warn` is told and the log is appended to as it is.
pub(crate) fn open_log(path: &Path, warn: &mut impl FnMut(String)) -> anyhow::Result<File> {
    if let Err(e) = rotate_log(path) {
        warn(format!("witty-server: {} not rotated: {e}", path.display()));
    }
    open_append(path).with_context(|| format!("open log {}", path.display()))
}

/// Opens `path` for appending, creating it private to the user.
pub(crate) fn open_append(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

/// A daemonized server's log may grow this many bytes within a run before it is rotated.
const LOG_RUN_MAX: u64 = 8 * 1024 * 1024;

/// The hidden argument `daemonize` passes the server it starts, naming the log that server's
/// stderr is: `--foreground --log <path>`. It is an argument, not an environment variable, so
/// it never reaches the terminals the server spawns. It is not in [`USAGE`](crate::USAGE).
pub(crate) const LOG_ARG: &str = "--log";

/// The hidden argument the keeper's starter passes the server it asks the keeper to start, right
/// after `--foreground`: `--foreground --keeper [--log <path>]`. That server registers its
/// terminals with the keeper (ADR-0037); a restart by the keeper reruns the same command line, so
/// it does too. It is not in [`USAGE`](crate::USAGE).
pub(crate) const KEEPER_ARG: &str = "--keeper";

/// The hidden argument of a server started without a keeper because no working one took the start, right after
/// `--foreground` with the cause as the next argument: `--foreground --no-keeper <why> [--log <path>]`. That server
/// logs the cause and tells its windows that crash protection is off (#441). A server run by hand has neither this
/// nor [`KEEPER_ARG`] and says nothing. It is not in [`USAGE`](crate::USAGE).
pub(crate) const NO_KEEPER_ARG: &str = "--no-keeper";

/// The hidden argument of an upgrade (ADR-0037): right after [`KEEPER_ARG`] in the command line the keeper starts
/// a newer build's server with, `--foreground --keeper --take-over [--log <path>]`, that server takes over from the
/// running one. Alone (`witty-server --take-over`) it is the starter a window runs to ask for that. It is not in
/// [`USAGE`](crate::USAGE).
pub(crate) const TAKE_OVER_ARG: &str = witty_platform::launch::SERVER_TAKE_OVER;

/// Where a foreground run logs.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ForegroundLog<'a> {
    /// To stderr: `--foreground`.
    Stderr,
    /// To the size-capped log at this path: `--foreground --log <path>`, the daemonized child.
    File(&'a Path),
}

/// What a foreground run's command line says of the keeper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeeperArg<'a> {
    /// Nothing: run by hand, or started on a platform with no keeper.
    Unsaid,
    /// [`KEEPER_ARG`]: the keeper started it, so it registers its terminals with the keeper.
    Started,
    /// [`NO_KEEPER_ARG`]: no working keeper took the start, and why.
    Missing(&'a str),
}

impl KeeperArg<'_> {
    /// Why crash protection is off in a server started so, `linked` to a keeper or not: off when the server should
    /// have a keeper and is not linked to one.
    pub(crate) fn off(self, linked: bool) -> Option<CrashProtectionOffView> {
        match self {
            Self::Started | Self::Missing(_) if !linked => Some(CrashProtectionOffView::NoKeeper),
            Self::Unsaid | Self::Started | Self::Missing(_) => None,
        }
    }
}

/// A foreground run's command line: where it logs, and what it says of the keeper.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Foreground<'a> {
    /// Where it logs.
    pub(crate) log: ForegroundLog<'a>,
    /// Whether the keeper started it, or why none did.
    pub(crate) keeper: KeeperArg<'a>,
    /// [`TAKE_OVER_ARG`]: it takes over from the running server, an older build's.
    pub(crate) take_over: bool,
}

/// The foreground run `args` ask for (`--foreground [--keeper [--take-over] | --no-keeper <why>] [--log <path>]`),
/// or none when they are not a valid `--foreground` command line. `<why>` may be any text, one that looks like an
/// argument too.
pub(crate) fn parse_foreground(args: &[String]) -> Option<Foreground<'_>> {
    let (keeper, take_over, rest) = match args {
        [f, k, t, rest @ ..] if f == "--foreground" && k == KEEPER_ARG && t == TAKE_OVER_ARG => {
            (KeeperArg::Started, true, rest)
        }
        [f, k, rest @ ..] if f == "--foreground" && k == KEEPER_ARG => {
            (KeeperArg::Started, false, rest)
        }
        [f, n, why, rest @ ..] if f == "--foreground" && n == NO_KEEPER_ARG => {
            (KeeperArg::Missing(why), false, rest)
        }
        [f, rest @ ..] if f == "--foreground" => (KeeperArg::Unsaid, false, rest),
        _ => return None,
    };
    let log = match rest {
        [] => ForegroundLog::Stderr,
        [l, path] if l == LOG_ARG => ForegroundLog::File(Path::new(path)),
        _ => return None,
    };
    Some(Foreground {
        log,
        keeper,
        take_over,
    })
}

/// The size-capped log writer for a daemonized run (`log` is its path), or none (log to stderr)
/// for a foreground run or a log that cannot be opened.
fn run_log(log: &ForegroundLog<'_>) -> Option<RotatingLog> {
    match log {
        ForegroundLog::Stderr => None,
        ForegroundLog::File(path) => RotatingLog::open(
            path.to_path_buf(),
            LOG_RUN_MAX,
            Box::new(witty_platform::redirect_stdout_stderr),
        )
        .ok(),
    }
}

/// The daemonized server's tracing writer: appends to the log and, when a write would take it
/// past `max` bytes, renames it to `<path>.1` (replacing an older one) and starts a new private
/// log, then hands that log to `follow`, which in a daemonized run points the process's stdout
/// and stderr at it (they held the handle `daemonize` opened), so panic output follows the
/// rotation. A `follow` that fails is reported as the new log's first line; stderr (and stdout,
/// when its move failed first) then stays on the old log, `<path>.1` and after the next rotation an unlinked file, until a
/// later rotation succeeds. A tray helper already running keeps the stderr it inherited.
///
/// A rotation that fails keeps appending to the current file, and tries again after another
/// `max` bytes. A rotation checks that `path` still names the file it holds: if `path` is gone
/// or names another file (say another start rotated the log and made a new one), it renames
/// nothing and reopens `path`, so it never moves a file it does not hold over `<path>.1`. So if
/// the rename succeeds but the new log cannot be opened, lines keep going to the old handle, now
/// `<path>.1`, until the next rotation attempt (after `max` more bytes) opens `path` again.
pub(crate) struct RotatingLog {
    path: PathBuf,
    max: u64,
    follow: Follow,
    state: Mutex<LogState>,
}

/// What a rotation does with each new log it opens, before writing to it: in a daemonized run,
/// point the process's stdout and stderr at it.
type Follow = Box<dyn Fn(&File) -> std::io::Result<()> + Send + Sync>;

struct LogState {
    file: File,
    written: u64,
}

impl RotatingLog {
    fn open(path: PathBuf, max: u64, follow: Follow) -> std::io::Result<Self> {
        let file = open_append(&path)?;
        let written = file.metadata().map_or(0, |m| m.len());
        Ok(Self {
            path,
            max,
            follow,
            state: Mutex::new(LogState { file, written }),
        })
    }

    /// Moves the full log aside and opens a new one at `path`. When `path` no longer names the
    /// held file (it is gone, or another start rotated it and made a new one), nothing is renamed,
    /// so a file this writer does not hold is never moved over `<path>.1`: `path` is just
    /// reopened. If the rename fails otherwise, or the reopen fails, the current file stays.
    fn rotate(&self, state: &mut LogState) {
        let reopen = if self.path_names(&state.file) {
            let mut old = self.path.as_os_str().to_owned();
            old.push(".1");
            match std::fs::rename(&self.path, old) {
                Ok(()) => true,
                // Gone since the check: there is nothing to move, but a new log can start.
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            }
        } else {
            true
        };
        // Either way the count restarts, so a failing rotation is retried once per `max` bytes,
        // not once per line.
        state.written = 0;
        if reopen && let Ok(file) = open_append(&self.path) {
            state.file = file;
            // Inside the tracing writer: a failure is reported in the new log directly, as a
            // line of its own.
            if let Err(e) = (self.follow)(&state.file) {
                let line = format!("witty-server: stderr still goes to the old log: {e}\n");
                if state.file.write_all(line.as_bytes()).is_ok() {
                    state.written = u64::try_from(line.len()).unwrap_or(u64::MAX);
                }
            }
        }
    }

    /// Whether `path` names `file` (the same device and inode). A missing `path` does not; a
    /// `file` whose metadata cannot be read is taken to be `path`, as before any move.
    fn path_names(&self, file: &File) -> bool {
        let Ok(at_path) = std::fs::metadata(&self.path) else {
            return false;
        };
        file.metadata().map_or(true, |held| {
            held.dev() == at_path.dev() && held.ino() == at_path.ino()
        })
    }
}

impl Write for &RotatingLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // A poisoned lock still guards a usable file: the logger never panics.
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        if state.written > 0 && state.written.saturating_add(len) > self.max {
            self.rotate(&mut state);
        }
        let n = state.file.write(buf)?;
        state.written = state
            .written
            .saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.file.flush()
    }
}

impl<'a> MakeWriter<'a> for RotatingLog {
    type Writer = &'a RotatingLog;

    fn make_writer(&'a self) -> Self::Writer {
        self
    }
}

/// Whether `WITTY_LATENCY_TRACE` turns the latency split trace on: only `1`.
pub(crate) fn latency_trace(value: Option<&str>) -> bool {
    value == Some("1")
}

/// What reaches the log: `level`, except the latency trace's target, which
/// reaches it at `info` when `latency_trace` is on and never otherwise.
fn log_filter(level: tracing::Level, latency_trace: bool) -> Targets {
    let trace = if latency_trace {
        LevelFilter::INFO
    } else {
        LevelFilter::OFF
    };
    Targets::new()
        .with_default(level)
        .with_target("witty_latency", trace)
}

pub(crate) fn init_tracing(latency_trace: bool, log: &ForegroundLog<'_>) {
    let level = std::env::var("WITTY_LOG")
        .ok()
        .and_then(|v| v.parse::<tracing::Level>().ok())
        .unwrap_or(tracing::Level::INFO);
    let builder = tracing_subscriber::fmt()
        .with_max_level(LevelFilter::TRACE)
        .with_ansi(false)
        .with_thread_names(true);
    // Daemonized: through the size-capped writer. Otherwise (or if it cannot open): stderr.
    match run_log(log) {
        Some(log) => builder
            .with_writer(log)
            .finish()
            .with(log_filter(level, latency_trace))
            .init(),
        None => builder
            .with_writer(std::io::stderr)
            .finish()
            .with(log_filter(level, latency_trace))
            .init(),
    }
}

#[cfg(test)]
mod tests;
