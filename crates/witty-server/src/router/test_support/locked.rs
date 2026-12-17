//! A router's turn while another thread holds a terminal's lock.

use std::thread;

use crossbeam_channel::bounded;
use witty_pty::testing::TerminalScript;

use super::LIVENESS;

/// Runs `turn` while another thread holds `terminal`'s lock, as a PTY reader in a long parse does. Whether `turn`
/// ended with the lock still held: a turn that waits for the lock gets it after [`LIVENESS`], so its test fails
/// instead of hanging.
pub(crate) fn ends_while_locked(terminal: &TerminalScript, turn: impl FnOnce()) -> bool {
    let state = terminal.shared();
    let (held_tx, held) = bounded(1);
    let (ended_tx, ended) = bounded::<()>(1);
    let holder = thread::spawn(move || {
        let _guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
        held_tx.send(()).expect("the test waits for the lock");
        ended.recv_timeout(LIVENESS).is_ok()
    });
    held.recv().expect("the holder has the lock");
    turn();
    // Refused once the holder gave up, which its answer says.
    let _ = ended_tx.send(());
    holder.join().expect("the holder")
}
