//! A stop that comes while a handoff runs, seen from the older server (ADR-0055).

use super::held::launched;
use super::*;
use common::GatedStore;

/// A launched command that failed during the upgrade is held, then the stop ends everything: no shell is kept open in
/// its place, and no session is recorded for one that never started. The layout on disk stays what the upgrade saved
/// as it began, with the failed command's leaf in it: an exit came since, so nothing is saved at the stop (ADR-0034).
/// (State: `a_program_that_exits_during_a_handoff_stays_listed_until_it_ends`.)
#[test]
fn a_stop_during_a_handoff_records_no_shell_it_never_started() {
    let (store, gate) = GatedStore::new();
    gate.release();
    let mut older = Older::start_with(LIVENESS, |cfg| cfg.store = Box::new(store));
    let (mut c, t) = launched(&older.server);
    script(&older.spawner, t).exit_at_the_pause(Some(1));
    let mut peer = older.request();
    upgrading(&mut c);
    // The exit was handled by the time this answer comes (see the test above).
    let _state = peer.take_state();

    older.server.stop();
    let served = older.server.wait_result().expect("the server's result");
    assert_eq!(served, Served::Stopped);
    assert_eq!(older.spawner.specs().len(), 1, "a shell was started");
    // The router has ended, and with it the persister that joined its writer.
    let saved = gate.saved();
    let last = saved.last().expect("the stop saved Recently closed");
    assert_eq!(last.len(), 1, "{last:?}");
    assert_eq!(last[0].profile.as_deref(), Some("Test"), "{last:?}");

    let layout = JsonLayoutStore::new(older.state.path())
        .load()
        .expect("the saved layout");
    let command = layout
        .workspaces
        .iter()
        .flat_map(|w| &w.tabs)
        .flat_map(|tab| tab.tree.terminals())
        .find(|leaf| leaf.id == Some(jetty_core::TerminalId::from(t)))
        .map(|leaf| leaf.command.clone());
    assert_eq!(command, Some(vec!["failing-prog".to_owned()]), "{layout:?}");
}
