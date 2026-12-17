//! Fault injection for the upgrade tests (ADR-0037), built only with the `takeover-faults` feature (`cargo test`
//! turns it on; a shipped build never has it, and `install.sh` builds without it).
//!
//! - `WITTY_TAKEOVER_FAIL=<stage>`: an upgrade's new server gives up at that stage (`witty_server::TakeoverStage`'s
//!   names: `hello`, `state`, `terminals`, `restore`, `ready`, `released`), as a real failure there would: up to
//!   `ready` the older server is told `Abort` and serves on; at `released` the older server has let go of everything
//!   and exits, and the keeper restarts a server that takes the terminals as after a crash.
//! - `WITTY_TAKEOVER_PROTO=<n>`: an upgrade's new server speaks takeover version `n` (`Upgrade::speaks`) instead of
//!   `TAKEOVER_PROTO`, as a newer build's would: with another one, the older server refuses it the state part
//!   (fallback step 3).
//! - `WITTY_TAKEOVER_HOLD=<path>`: a server handing itself over holds after the new server's `Hello`, before the
//!   state part or `Refused`, until a file exists at `path` (`ServerConfig::takeover_hold`), for at most
//!   `TAKEOVER_STATE_WAIT`. Its readers are paused by then, so a test writes to a terminal while no server reads it,
//!   or attaches a window that waits. A test sets it on the older server's start.
//! - `WITTY_TAKEOVER_HOLD_BIND=<path>`: at step 3 the new server waits before binding its listeners until the
//!   file exists, bounded by `TAKEOVER_STATE_WAIT`. This lets a relaunched window try before the server listens.
//!
//! The starter passes its whole environment to the server the keeper starts, so a test sets `FAIL`, `PROTO` and
//! `HOLD_BIND` on the starter.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use witty_protocol::handoff::TAKEOVER_PROTO;
use witty_server::{TAKEOVER_STATE_WAIT, TakeoverStage};

/// The environment variable naming the stage.
pub const FAIL_VAR: &str = "WITTY_TAKEOVER_FAIL";

/// The environment variable naming the takeover version an upgrade's new server speaks.
pub const PROTO_VAR: &str = "WITTY_TAKEOVER_PROTO";

/// The environment variable naming the file a server handing itself over waits for.
pub const HOLD_VAR: &str = "WITTY_TAKEOVER_HOLD";

/// The environment variable naming the file that lets the new server bind at step 3.
pub const HOLD_BIND_VAR: &str = "WITTY_TAKEOVER_HOLD_BIND";

/// Waits until the file `HOLD_BIND_VAR` names exists, at most `TAKEOVER_STATE_WAIT` (the test makes the file on its
/// first missed connection), if the variable is set.
pub fn hold_bind() {
    let Some(path) = std::env::var_os(HOLD_BIND_VAR) else {
        return;
    };
    if !wait_for(Path::new(&path), TAKEOVER_STATE_WAIT) {
        tracing::warn!("{HOLD_BIND_VAR}: no file in time; going on");
    }
}

/// How often the hold looks for its file.
const HOLD_POLL: Duration = Duration::from_millis(10);

/// The stage `WITTY_TAKEOVER_FAIL` names, if it is set to one (a name that is none is logged and ignored).
#[must_use]
pub fn fail_at() -> Option<TakeoverStage> {
    stage(std::env::var(FAIL_VAR).ok().as_deref())
}

/// The takeover version `WITTY_TAKEOVER_PROTO` names, else `TAKEOVER_PROTO` (a value that is no number is logged
/// and ignored).
#[must_use]
pub fn speaks() -> u32 {
    proto(std::env::var(PROTO_VAR).ok().as_deref())
}

fn proto(value: Option<&str>) -> u32 {
    let Some(value) = value else {
        return TAKEOVER_PROTO;
    };
    value.parse().unwrap_or_else(|_| {
        tracing::warn!(value, "{PROTO_VAR} names no version; ignored");
        TAKEOVER_PROTO
    })
}

/// The hold `WITTY_TAKEOVER_HOLD` asks for: it waits until the file it names exists, at most
/// `TAKEOVER_STATE_WAIT`. `None` when it is not set.
#[must_use]
pub fn hold() -> Option<Arc<dyn Fn() + Send + Sync>> {
    let path = PathBuf::from(std::env::var_os(HOLD_VAR)?);
    Some(Arc::new(move || {
        tracing::info!(path = %path.display(), "{HOLD_VAR}: the handoff holds");
        if !wait_for(&path, TAKEOVER_STATE_WAIT) {
            tracing::warn!(path = %path.display(), "{HOLD_VAR}: no file in time; going on");
        }
    }))
}

/// Whether a file at `path` exists within `wait`.
fn wait_for(path: &Path, wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    loop {
        if path.exists() {
            return true;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        thread::sleep(HOLD_POLL.min(left));
    }
}

fn stage(value: Option<&str>) -> Option<TakeoverStage> {
    let value = value?;
    let stage = TakeoverStage::from_name(value);
    if stage.is_none() {
        tracing::warn!(value, "{FAIL_VAR} names no stage; ignored");
    }
    stage
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_stage_is_named_as_the_variable_gives_it() {
        for s in TakeoverStage::ALL {
            assert_eq!(stage(Some(s.name())), Some(s));
        }
        assert_eq!(stage(Some("ready")), Some(TakeoverStage::Ready));
        assert_eq!(stage(Some("released")), Some(TakeoverStage::Released));
        assert_eq!(TakeoverStage::ALL.len(), 6);
        assert_eq!(stage(Some("nowhere")), None);
        assert_eq!(stage(None), None);
    }

    #[test]
    fn the_version_spoken_is_the_variables_number_else_this_builds() {
        assert_eq!(proto(Some("7")), 7);
        assert_eq!(proto(Some("seven")), TAKEOVER_PROTO);
        assert_eq!(proto(None), TAKEOVER_PROTO);
    }

    #[test]
    fn the_hold_waits_for_its_file_within_its_bound() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("hold");
        assert!(!wait_for(&file, Duration::from_millis(30)));
        let writer = {
            let file = file.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(30));
                std::fs::write(file, b"").expect("the file");
            })
        };
        assert!(wait_for(&file, Duration::from_secs(10)));
        writer.join().expect("the writer");
    }
}
