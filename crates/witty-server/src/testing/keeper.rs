//! Shared checks for the server's [`TerminalKeeper`] port. Only a holding
//! keeper supplies copies at registration.

#![allow(
    clippy::expect_used,
    reason = "test helpers assert the keeper contract"
)]

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::time::Duration;

use witty_core::TerminalId;
use witty_platform::wait_readable;

use crate::{EndedOrphan, Orphan, TerminalKeeper};

const WAIT: Duration = Duration::from_secs(10);

/// Close an unknown terminal (2), register terminal 3 with PID 42, then close it.
/// In `observe`, return the copies a holding keeper received, or None for a
/// recorder that discards them. Check the IDs and ordering in the fixture.
///
/// # Panics
/// If the copies are wrong or a writer remains open after close.
pub fn registration<K: TerminalKeeper + ?Sized>(
    keeper: &K,
    observe: impl FnOnce() -> Option<(OwnedFd, OwnedFd)>,
) {
    let id = TerminalId::from(3);
    let (reader, writer) = std::io::pipe().expect("pipe");
    let mut probe = reader.try_clone().expect("probe");
    keeper.close(TerminalId::from(2));
    keeper.register(id, 42, (reader.into(), writer.into()));
    if let Some((master, pidfd)) = observe() {
        let mut write = File::from(pidfd);
        write.write_all(b"x").expect("writer handed over");
        assert!(wait_readable(&probe, Some(Duration::ZERO)).expect("probe ready"));
        assert!(wait_readable(&master, Some(Duration::ZERO)).expect("reader ready"));
        let mut byte = [0];
        File::from(master)
            .read_exact(&mut byte)
            .expect("reader handed over");
        assert_eq!(byte, *b"x");
    }
    keeper.close(id);
    assert!(
        wait_readable(&probe, Some(WAIT)).expect("pipe closed"),
        "writer still held"
    );
    assert_eq!(probe.read(&mut [0]).expect("EOF"), 0);
}

/// A complete startup with nothing to recover.
///
/// # Panics
/// If the keeper reports a different state or a terminal.
pub fn empty_start<K: TerminalKeeper + ?Sized>(keeper: &K, keeps: bool) {
    startup(keeper, keeps, true, &[], &[]);
}

fn check_live(orphans: &[Orphan], expected: &[(u64, u32)]) {
    let actual: Vec<_> = orphans.iter().map(|o| (o.id.get(), o.pid)).collect();
    assert_eq!(actual, expected, "terminal IDs and PIDs");
}

/// Check current protection, completeness and the live and ended programs
/// returned at startup. Return the live programs for exit checks.
///
/// # Panics
/// On incorrect status, IDs, PIDs or exit codes.
pub fn startup<K: TerminalKeeper + ?Sized>(
    keeper: &K,
    keeps: bool,
    whole: bool,
    live: &[(u64, u32)],
    ended: &[EndedOrphan],
) -> Vec<Orphan> {
    assert_eq!(keeper.keeps(), keeps, "protection");
    let taken = keeper.take_orphans();
    assert_eq!(taken.whole, whole, "complete orphan list");
    check_live(&taken.orphans, live);
    assert_eq!(taken.ended, ended);
    taken.orphans
}

/// Take the older server's terminals for an upgrade.
///
/// # Panics
/// If the take fails or the identities differ.
pub fn upgrade<K: TerminalKeeper + ?Sized>(
    keeper: &K,
    from: u32,
    live: &[(u64, u32)],
) -> Vec<Orphan> {
    let taken = keeper.take_terminals(from).expect("complete takeover");
    check_live(&taken, live);
    taken
}

/// Check that a lost, incomplete or unsupported handoff fails with a reason.
///
/// # Panics
/// On an accepted upgrade or an empty reason.
pub fn refused_upgrade<K: TerminalKeeper + ?Sized>(keeper: &K) {
    let error = keeper
        .take_terminals(4321)
        .expect_err("incomplete takeover");
    assert!(!error.0.is_empty(), "missing reason");
}

/// Check a terminal's exit after the fixture reports it.
///
/// # Panics
/// If the code does not arrive or differs.
pub fn exited(orphan: &Orphan, code: Option<i32>) {
    assert_eq!(orphan.exit.recv_timeout(WAIT), Ok(code));
}
