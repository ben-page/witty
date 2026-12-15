//! The old server's exit around an upgrade that fails once the terminals moved: its exit code says whether it stopped
//! (they are let go, whichever of the two exits is decided first) or handed over (they are kept, and a server is
//! restarted for them).

use super::takeover::{Started, paired};
use super::*;
use jetty_protocol::keeper::SERVER_HANDED_OVER;

/// An upgrade whose new server took the terminals, reported a failure and exited: the old server, which still runs, and
/// the programs of its two terminals.
fn failed_after_the_terminals_moved(rig: &mut Rig) -> (Started, [Program; 2]) {
    let (old, new, programs) = paired(rig);
    let take = ToKeeper::TakeTerminals { from: old.pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    // The copies it was sent close with it.
    assert_eq!(new.server.received().len(), 3);
    let result = ToKeeper::TakeOverResult {
        ok: false,
        text: "a listener did not start".into(),
    };
    assert_eq!(rig.msg(&new.server, result, vec![]), Flow::Go);
    assert_eq!(
        rig.exit(new.pid, Some(new.server.conn), ChildExit::Code(1)),
        Flow::Go
    );
    assert_eq!(rig.procs.spawned().len(), 2, "the old server runs");
    (old, programs)
}

#[test]
fn a_server_that_handed_over_before_its_upgrade_failed_is_restarted_for_its_programs() {
    let mut rig = Rig::new();
    let (old, programs) = failed_after_the_terminals_moved(&mut rig);
    let handed_over = ChildExit::Code(SERVER_HANDED_OVER);
    assert_eq!(
        rig.exit(old.pid, Some(old.server.conn), handed_over),
        Flow::Go
    );
    assert_eq!(rig.procs.spawned().len(), 3, "one more server");
    assert!(programs.iter().all(Program::held), "a program was hung up");
}

#[test]
fn a_server_that_stops_after_a_failed_upgrade_lets_its_programs_go() {
    let mut rig = Rig::new();
    let (old, programs) = failed_after_the_terminals_moved(&mut rig);
    assert_eq!(
        rig.exit(old.pid, Some(old.server.conn), ChildExit::Code(0)),
        Flow::Exit
    );
    assert_eq!(rig.procs.spawned().len(), 2, "restarted after a clean exit");
    assert!(programs.iter().all(Program::hung_up), "still held");
}

/// An upgrade whose new server took the terminals, and whose old server then stopped (a quit, say) and exited 0.
fn stopped_mid_upgrade(rig: &mut Rig) -> (Started, [Program; 2]) {
    let (old, new, programs) = paired(rig);
    let take = ToKeeper::TakeTerminals { from: old.pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    // The copies it was sent close with it.
    assert_eq!(new.server.received().len(), 3);
    assert_eq!(
        rig.exit(old.pid, Some(old.server.conn), ChildExit::Code(0)),
        Flow::Go
    );
    assert!(
        programs.iter().all(Program::held),
        "let go while the upgrade may still work"
    );
    (new, programs)
}

/// The user quits during an upgrade and the keeper decides the old server's exit first: the new one's failure brings
/// nothing back (#669).
#[test]
fn a_new_server_exiting_after_the_old_one_stopped_brings_no_program_back() {
    let mut rig = Rig::new();
    let (new, programs) = stopped_mid_upgrade(&mut rig);
    assert_eq!(
        rig.exit(new.pid, Some(new.server.conn), ChildExit::Code(1)),
        Flow::Exit
    );
    assert_eq!(rig.procs.spawned().len(), 2, "a server was restarted");
    assert!(programs.iter().all(Program::hung_up), "still held");
    let told = new.starter.msgs();
    assert!(
        matches!(
            told.as_slice(),
            [
                FromKeeper::ServerExited { code: Some(1) },
                FromKeeper::TakeOverDone { ok: false, .. }
            ]
        ),
        "{told:?}"
    );
}

#[test]
fn a_failure_reported_after_the_old_server_stopped_brings_no_program_back() {
    let mut rig = Rig::new();
    let (new, programs) = stopped_mid_upgrade(&mut rig);
    let result = ToKeeper::TakeOverResult {
        ok: false,
        text: "the old server stopped".into(),
    };
    assert_eq!(rig.msg(&new.server, result, vec![]), Flow::Go);
    assert!(programs.iter().all(Program::hung_up), "still held");
    assert_eq!(
        rig.exit(new.pid, Some(new.server.conn), ChildExit::Code(1)),
        Flow::Exit
    );
    assert_eq!(rig.procs.spawned().len(), 2, "a server was restarted");
}

#[test]
fn an_upgrade_past_its_bound_after_the_old_server_stopped_brings_no_program_back() {
    let mut rig = Rig::new();
    let (new, programs) = stopped_mid_upgrade(&mut rig);
    assert_eq!(rig.later(TAKEOVER_BOUND), Flow::Go);
    assert!(programs.iter().all(Program::hung_up), "still held");
    assert_eq!(rig.procs.killed(), [new.pid]);
    assert_eq!(
        rig.exit(new.pid, Some(new.server.conn), ChildExit::Signal(9)),
        Flow::Exit
    );
    assert_eq!(rig.procs.spawned().len(), 2, "a server was restarted");
}
