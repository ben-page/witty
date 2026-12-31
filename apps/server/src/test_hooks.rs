//! Triggers for the end-to-end tests, built only with the `test-hooks` feature (`cargo test` turns it on; a
//! shipped build never has it). A server the keeper restarts gets the environment of the one it replaces, so each
//! trigger is a file the test makes when it wants it, not the variable alone; the two times are for every server.
//!
//! - `WITTY_TEST_PANIC_FILE=<path>`: the next terminal started while a file exists at `<path>` panics the router
//!   instead, with no terminal to blame (a new tab's start blames none), once: the file is removed first, so the
//!   restarted server starts terminals as usual.
//! - `WITTY_TEST_HOLD_KEEPER=<path>` (Linux): a starter that needs to launch a keeper signals
//!   its decision and waits for the test to let it launch.
//! - `WITTY_TEST_HOLD_START=<path>`: a starting server waits, before its locks and its keeper link, while a file
//!   exists at `<path>`, for at most [`START_HOLD`] ([`hold_start`]). The keeper then runs with no server connected
//!   for as long as a test needs.
//! - `WITTY_TEST_KILL_AFTER_REGISTER=<path>` (Linux): once a terminal's `Register` was handed to the keeper link, and
//!   a file exists at `<path>`, the server removes the file and kills itself with `SIGKILL`
//!   ([`kill_after_register`]): the earliest crash that terminal can outlive. From the moment the file exists the
//!   link's writer thread sends nothing more ([`park_if_killing`]), so only what was sent on the caller's own thread
//!   reaches the keeper, however long the kill takes.
//! - `WITTY_TEST_PATIENCE_MS=<n>`: how long a terminal's start and a client's handshake may take, in place of
//!   production's limits ([`patience`]), which a busy machine can exceed.
//! - `WITTY_TEST_SLOW_START_MS=<n>`: every terminal starts that much later, as on a busy machine.

use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use witty_core::TerminalId;
use witty_server::ServerConfig;
use witty_term::ports::{PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner};

/// The environment variable naming the trigger file.
const PANIC_FILE: &str = "WITTY_TEST_PANIC_FILE";

/// The environment variable naming the barrier before a starter launches a keeper.
#[cfg(target_os = "linux")]
const HOLD_KEEPER: &str = "WITTY_TEST_HOLD_KEEPER";

/// The environment variable naming the file a starting server waits for the end of.
const HOLD_START: &str = "WITTY_TEST_HOLD_START";

/// The environment variable naming the file that has the server kill itself after a `Register`.
#[cfg(target_os = "linux")]
const KILL_AFTER_REGISTER: &str = "WITTY_TEST_KILL_AFTER_REGISTER";

/// The environment variable giving a terminal's start and a client's handshake this many milliseconds.
const PATIENCE: &str = "WITTY_TEST_PATIENCE_MS";

/// The environment variable holding every terminal's start back this many milliseconds.
const SLOW_START: &str = "WITTY_TEST_SLOW_START_MS";

/// [`kill_after_register`] is about to remove its file and kill this process.
#[cfg(target_os = "linux")]
static KILLING: AtomicBool = AtomicBool::new(false);

/// The longest a start is held.
pub const START_HOLD: Duration = Duration::from_secs(20);

/// How often a held start looks for its file.
const HOLD_POLL: Duration = Duration::from_millis(10);

/// After a failed Hello, mark this starter ready with its pid as the hold file's
/// extension. Wait for release, excluding only the barrier from the daemon budget.
///
/// # Errors
/// The marker could not be written, or the test did not release the starters.
#[cfg(target_os = "linux")]
pub fn hold_keeper(deadline: &mut Instant) -> std::io::Result<()> {
    let Some(path) = std::env::var_os(HOLD_KEEPER).map(PathBuf::from) else {
        return Ok(());
    };
    if path.exists() {
        let start = Instant::now();
        std::fs::write(path.with_extension(std::process::id().to_string()), b"")?;
        if !gone_within(&path, START_HOLD) {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        *deadline += start.elapsed();
    }
    Ok(())
}

/// Holds this server's start while the file `WITTY_TEST_HOLD_START` names exists, for at most [`START_HOLD`]; past it
/// the start goes on, logged at `warn`. Returns at once when the variable is not set or no file is there.
pub fn hold_start() {
    let Some(path) = std::env::var_os(HOLD_START).map(PathBuf::from) else {
        return;
    };
    if !path.exists() {
        return;
    }
    tracing::info!(path = %path.display(), "{HOLD_START}: the start holds");
    if !gone_within(&path, START_HOLD) {
        tracing::warn!(path = %path.display(), "{HOLD_START}: the file is still there; going on");
    }
}

/// Whether no file is at `path` within `wait`.
fn gone_within(path: &Path, wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    while path.exists() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        thread::sleep(HOLD_POLL.min(left));
    }
    true
}

/// Kills this process with `SIGKILL` if the file `WITTY_TEST_KILL_AFTER_REGISTER` names exists, which it removes first,
/// so the server started in its place lives. It does not return then.
#[cfg(target_os = "linux")]
pub fn kill_after_register() {
    let Some(path) = std::env::var_os(KILL_AFTER_REGISTER).map(PathBuf::from) else {
        return;
    };
    if !path.exists() {
        return;
    }
    // Before the file goes, so `park_if_killing` always sees one of the two.
    KILLING.store(true, Ordering::SeqCst);
    if let Err(e) = std::fs::remove_file(path) {
        tracing::error!(error = %e, "{KILL_AFTER_REGISTER}: the file stays; the next server dies too");
    }
    let killed = witty_platform::ProcessHandle::open(std::process::id())
        .and_then(|me| me.send_signal(witty_platform::Signal::Kill));
    if let Err(e) = killed {
        tracing::error!(error = %e, "{KILL_AFTER_REGISTER}: this server could not kill itself");
    }
}

/// For the keeper link's writer thread, before each send: never returns once [`kill_after_register`]'s file exists or
/// its kill has begun.
#[cfg(target_os = "linux")]
pub fn park_if_killing() {
    // The file first: the flag is set before the file goes.
    let armed = std::env::var_os(KILL_AFTER_REGISTER).is_some_and(|f| Path::new(&f).exists());
    if armed || KILLING.load(Ordering::SeqCst) {
        loop {
            thread::park();
        }
    }
}

/// The time the variable `name` gives, if it is set.
///
/// # Panics
/// It is set to something other than a number of milliseconds: the test that set it would mean nothing.
fn millis(name: &str) -> Option<Duration> {
    let value = std::env::var_os(name)?;
    let ms = value.to_str().and_then(|v| v.parse().ok());
    assert!(ms.is_some(), "test hook: {name} is {}", value.display());
    ms.map(Duration::from_millis)
}

/// Gives a terminal's start and a client's handshake the time `WITTY_TEST_PATIENCE_MS` names, if it is set.
pub fn patience(cfg: &mut ServerConfig) {
    if let Some(limit) = millis(PATIENCE) {
        cfg.intervals.start_wait = limit;
        cfg.exit_waits.handshake = limit;
    }
}

/// `spawner`, late as `WITTY_TEST_SLOW_START_MS` asks and panicking as `WITTY_TEST_PANIC_FILE` does, when they are set.
#[must_use]
pub fn spawner(mut spawner: Arc<dyn TerminalSpawner>) -> Arc<dyn TerminalSpawner> {
    if let Some(late) = millis(SLOW_START) {
        spawner = Arc::new(LateSpawn {
            inner: spawner,
            late,
        });
    }
    match std::env::var_os(PANIC_FILE) {
        Some(file) => Arc::new(PanicOnSpawn {
            inner: spawner,
            file: PathBuf::from(file),
        }),
        None => spawner,
    }
}

/// A spawner whose every start is `late`.
struct LateSpawn {
    inner: Arc<dyn TerminalSpawner>,
    late: Duration,
}

impl TerminalSpawner for LateSpawn {
    fn spawn(
        &self,
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        thread::sleep(self.late);
        self.inner.spawn(id, spec, sink)
    }

    #[cfg(unix)]
    fn adopt(
        &self,
        id: TerminalId,
        spec: witty_term::ports::AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.inner.adopt(id, spec, sink)
    }
}

/// A spawner whose start panics once while its trigger file exists.
struct PanicOnSpawn {
    inner: Arc<dyn TerminalSpawner>,
    file: PathBuf,
}

impl TerminalSpawner for PanicOnSpawn {
    fn spawn(
        &self,
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        assert!(
            std::fs::remove_file(&self.file).is_err(),
            "test hook: {PANIC_FILE} asked for a router panic"
        );
        self.inner.spawn(id, spec, sink)
    }

    #[cfg(unix)]
    fn adopt(
        &self,
        id: TerminalId,
        spec: witty_term::ports::AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.inner.adopt(id, spec, sink)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_file_terminal_contract() {
        let dir = tempfile::tempdir().expect("private triggers");
        let scripts = witty_pty::testing::ScriptedSpawner::new();
        let spawner = PanicOnSpawn {
            inner: scripts.clone(),
            file: dir.path().join("unarmed"),
        };
        witty_pty::testing::conformance::spawner(&spawner, Some(&scripts));
    }

    #[test]
    fn late_spawn_terminal_contract() {
        let scripts = witty_pty::testing::ScriptedSpawner::new();
        let spawner = LateSpawn {
            inner: scripts.clone(),
            late: Duration::from_millis(1),
        };
        witty_pty::testing::conformance::spawner(&spawner, Some(&scripts));
    }

    #[test]
    fn a_start_is_held_while_its_file_exists_within_its_bound() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("hold");
        assert!(gone_within(&file, Duration::ZERO), "no file holds nothing");

        std::fs::write(&file, b"").expect("the file");
        assert!(!gone_within(&file, Duration::from_millis(30)));

        let remover = {
            let file = file.clone();
            thread::spawn(move || std::fs::remove_file(file).expect("remove the file"))
        };
        assert!(gone_within(&file, Duration::from_secs(10)));
        remover.join().expect("the remover");
    }
}
