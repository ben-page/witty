//! The contract every [`SettingsPort`] implementation must meet, as one
//! suite each implementation's tests run: [`settings_port_conformance`].
//!
//! It is a test helper: it panics (asserts) on a violation, which is its
//! purpose. It exists under `cfg(test)` and the `conformance` feature, for
//! the adapter crate's tests. The contract is the rustdoc on the trait; the
//! suite checks:
//!
//! - **the order of reads:** two `save_now`s are answered by two
//!   [`FileRead::Saved`], in order, each carrying its own edit's value, and
//!   no other read comes;
//! - **discovery:** a scan returns the installed built-ins with no additions
//!   to announce for an empty file;
//! - **a pending key:** after `save`, its key is pending and another is not;
//!   once the work is done it is not, and the next Save's read-back holds
//!   the value;
//! - **a stopped writer:** it is not running, `save_now` says false, a read
//!   made before the stop can still be taken, and a `save` leaves nothing
//!   pending;
//! - **the wake:** the wake `set_wake` gave is called when a read is ready,
//!   and a second `set_wake` replaces the first.
//!
//! What the trait cannot do comes from a [`PortHarness`]: a new port over
//! its own file, a barrier, a stop. The harness's port does not watch its
//! file (a watcher's reads of the suite's own writes would come at times the
//! suite does not control), so each read follows a Save or a scan. A port the test plays
//! the writer for (a test port fed reads by hand) is outside the contract.
//! The suite does no file I/O: the harness owns the files. Every wait is a
//! channel receive with a deadline or the harness's `settle`.
//!
//! In tests only: `tests` runs the suite over the test ports and checks that
//! it catches a port with each flaw.

#![allow(
    clippy::expect_used,
    reason = "a test helper: it panics on a contract violation, by design"
)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use witty_config::{Entry, FileRead, SaveOutcome, SettingEdit, SettingValue, entry};

use super::SettingsPort;

/// The longest the suite waits for a wake, and a stop for its thread.
const WAIT: Duration = Duration::from_secs(10);

/// The setting the suite writes: a number, so each value is its own.
const KEY: &str = "scrollback_lines";

/// A catalogue key the suite never writes.
const OTHER_KEY: &str = "cursor.style";

/// What a run of the suite needs that the trait does not give.
pub trait PortHarness {
    /// The implementation under test.
    type Port: SettingsPort;
    /// A new port over its own new, empty config file, its thread running.
    /// Its save delay does not run out before `settle`: a queued save is
    /// written only by `settle`, a Save, or the port's end.
    fn start(&mut self) -> Self::Port;
    /// Returns once everything queued on `port` before the call is done and its reads are ready.
    fn settle(&self, port: &Self::Port);
    /// Ends `port`'s thread as a failure would; returns once `port.is_running()` is false.
    fn stop(&self, port: &Self::Port);
}

/// Asserts that the ports `harness` starts meet the [`SettingsPort`]
/// contract (see the module docs). Each case runs on a port of its own.
///
/// # Panics
/// On a violation of the contract, naming it.
pub fn settings_port_conformance<H: PortHarness>(harness: &mut H) {
    reads_come_in_order(harness);
    discovery_reads_back_installed_profiles(harness);
    a_saved_key_is_pending_until_written(harness);
    a_stopped_writer_saves_nothing(harness);
    the_last_wake_given_is_called(harness);
}

/// Ends `port`'s thread the way a failure does: it sets a wake that panics,
/// then makes a read (an empty Save) for the thread to wake on. Returns once
/// `port.is_running()` is false. For a harness's `stop` over a port whose
/// thread does not catch a panic. The panic skips the panic hook, so it
/// prints nothing.
///
/// # Panics
/// If `port` refuses the Save, or still runs ten seconds after it.
pub fn stop_with_a_panicking_wake(port: &impl SettingsPort) {
    port.set_wake(Box::new(|| {
        std::panic::resume_unwind(Box::new("the harness stops the port's thread"))
    }));
    assert!(
        port.save_now(Vec::new()),
        "a running port takes the Save the stop wakes on"
    );
    let end = Instant::now() + WAIT;
    while port.is_running() {
        assert!(
            Instant::now() < end,
            "the port still runs {WAIT:?} after its wake panicked"
        );
        std::thread::yield_now();
    }
}

/// Two Saves, answered in order, each with its own value.
fn reads_come_in_order<H: PortHarness>(harness: &mut H) {
    let port = harness.start();
    assert!(
        port.save_now(vec![lines(2000)]),
        "a running port takes a Save"
    );
    assert!(
        port.save_now(vec![lines(3000)]),
        "a running port takes a Save"
    );
    harness.settle(&port);
    assert_eq!(
        saved_lines(port.try_read(), "the first Save's answer"),
        2000,
        "the first Save's read-back must come first and carry its value"
    );
    assert_eq!(
        saved_lines(port.try_read(), "the second Save's answer"),
        3000,
        "the second Save's read-back must come second and carry its value"
    );
    assert!(
        port.try_read().is_none(),
        "two Saves must be answered by two reads, no more"
    );
}

/// An empty config uses the scan's built-ins and announces no additions.
fn discovery_reads_back_installed_profiles<H: PortHarness>(harness: &mut H) {
    let port = harness.start();
    let mut installed = witty_config::Installed::default();
    installed.shells.push(witty_config::InstalledShell::new(
        "zsh",
        "Zsh",
        "/usr/bin/zsh",
    ));
    let expected = witty_config::builtin_profiles(&installed);
    port.discover(installed);
    harness.settle(&port);
    let Some(FileRead::Discovered { file, added }) = port.try_read() else {
        panic!("discovery must return the updated settings");
    };
    assert_eq!(file.settings.profiles, expected);
    assert!(added.is_empty(), "built-ins are silent");
    assert!(port.try_read().is_none(), "one read per scan");
}

/// A saved key is pending until written; then the file holds it.
fn a_saved_key_is_pending_until_written<H: PortHarness>(harness: &mut H) {
    let port = harness.start();
    port.save(vec![lines(4000)]);
    assert!(
        port.is_pending(KEY),
        "after save, its key must be pending until written"
    );
    assert!(
        !port.is_pending(OTHER_KEY),
        "a key no save named must not be pending"
    );
    harness.settle(&port);
    assert!(
        !port.is_pending(KEY),
        "a key must not be pending once its write is done"
    );
    assert!(port.save_now(Vec::new()), "a running port takes a Save");
    harness.settle(&port);
    assert_eq!(
        saved_lines(port.try_read(), "the next Save's answer"),
        4000,
        "the next Save's read-back must hold the saved value"
    );
}

/// A stopped port: not running, refuses Saves, keeps what it read.
fn a_stopped_writer_saves_nothing<H: PortHarness>(harness: &mut H) {
    let port = harness.start();
    assert!(port.is_running(), "a new port runs");
    assert!(
        port.save_now(vec![lines(5000)]),
        "a running port takes a Save"
    );
    harness.settle(&port);
    harness.stop(&port);
    assert!(!port.is_running(), "a stopped port must not say it runs");
    assert!(
        !port.save_now(vec![lines(6000)]),
        "a stopped port must refuse a Save: nothing would answer it"
    );
    assert_eq!(
        saved_lines(port.try_read(), "a read made before the stop"),
        5000,
        "a read made before the stop must still be taken"
    );
    port.save(vec![lines(7000)]);
    assert!(
        !port.is_pending(KEY),
        "a save after the stop must leave nothing pending"
    );
}

/// The wake `set_wake` gave is called; a second replaces the first.
fn the_last_wake_given_is_called<H: PortHarness>(harness: &mut H) {
    let port = harness.start();
    let (first, woken_first) = mpsc::channel();
    port.set_wake(Box::new(move || {
        let _ = first.send(());
    }));
    assert!(
        port.save_now(vec![lines(8000)]),
        "a running port takes a Save"
    );
    woken_first
        .recv_timeout(WAIT)
        .expect("a wake given by set_wake must be called when a read is ready");
    assert!(
        port.try_read().is_some(),
        "the read the wake was called for must be ready"
    );
    harness.settle(&port);
    while woken_first.try_recv().is_ok() {}

    let (second, woken_second) = mpsc::channel();
    port.set_wake(Box::new(move || {
        let _ = second.send(());
    }));
    assert!(
        port.save_now(vec![lines(9000)]),
        "a running port takes a Save"
    );
    woken_second
        .recv_timeout(WAIT)
        .expect("a second set_wake's wake must be called when a read is ready");
    harness.settle(&port);
    assert!(
        woken_first.try_recv().is_err(),
        "a second set_wake must replace the first: only the second is called"
    );
}

/// The catalogue's entry for [`KEY`].
fn key_entry() -> &'static Entry {
    entry(KEY).expect("the catalogue has the suite's key")
}

/// The edit that saves `n` at [`KEY`].
fn lines(n: i64) -> SettingEdit {
    key_entry().edit(&SettingValue::Int(n))
}

/// [`KEY`]'s value in `read`, which must be a written Save's read-back.
fn saved_lines(read: Option<FileRead>, what: &str) -> i64 {
    match read {
        Some(FileRead::Saved(SaveOutcome::Written(file))) => {
            match key_entry().read(&file.settings) {
                SettingValue::Int(n) => n,
                other => panic!("{what}: {KEY} reads as {other:?}"),
            }
        }
        other => panic!("{what}: want a written Save's read-back, got {other:?}"),
    }
}

#[cfg(test)]
mod tests;
