//! The old server of an upgrade closing terminals the new one was given: the closes count only once the upgrade fails
//! (#674).

use super::takeover::paired;
use super::*;

/// The terminals `peer` is told are held: each with its owner's pid.
fn listed(rig: &mut Rig, peer: &Peer) -> Vec<(TerminalId, u32)> {
    let _ = peer.received();
    assert_eq!(rig.msg(peer, ToKeeper::List, vec![]), Flow::Go);
    let Some(FromKeeper::Held { terminals }) = peer.msgs().pop() else {
        panic!("no list");
    };
    terminals.iter().map(|t| (t.terminal, t.server)).collect()
}

fn close(id: u64) -> ToKeeper {
    ToKeeper::Close {
        terminal: TerminalId(id),
    }
}

fn failure() -> ToKeeper {
    ToKeeper::TakeOverResult {
        ok: false,
        text: "the old server gave up".into(),
    }
}

/// A program ends while an upgrade runs, and the old server, which gave up, closes its terminal before the new server
/// says the upgrade failed. The terminal is let go, not given back: the old server would never close it again. A later
/// crash restarts a server for the other terminal only.
#[test]
fn a_terminal_the_old_server_closed_mid_upgrade_is_let_go_when_it_fails() {
    let mut rig = Rig::new();
    let (old, new, [closed, kept]) = paired(&mut rig);
    let take = ToKeeper::TakeTerminals { from: old.pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    // The copies it was sent close with it.
    assert_eq!(new.server.received().len(), 3);
    assert_eq!(rig.msg(&old.server, close(1), vec![]), Flow::Go);
    assert!(closed.held(), "let go while the upgrade may still work");
    assert!(
        old.server.msgs().is_empty(),
        "its own program's exit it reaps itself"
    );

    assert_eq!(rig.msg(&new.server, failure(), vec![]), Flow::Go);
    assert!(closed.hung_up(), "still held");
    assert!(kept.held(), "the other program was hung up");
    assert_eq!(
        listed(&mut rig, &old.starter),
        [(TerminalId(2), old.pid)],
        "only the other is given back"
    );
    let gave_up = ChildExit::Code(1);
    assert_eq!(rig.exit(new.pid, Some(new.server.conn), gave_up), Flow::Go);
    assert_eq!(rig.procs.spawned().len(), 2, "the old server runs");

    let crash = ChildExit::Signal(9);
    assert_eq!(rig.exit(old.pid, Some(old.server.conn), crash), Flow::Go);
    let spawned = rig.procs.spawned();
    assert_eq!(spawned.len(), 3, "restarted for the other: {spawned:?}");
    let (accepted, s) = rig.hello(9, Role::Server, spawned[2].0);
    assert!(accepted);
    let _ = s.received();
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(
        s.msgs(),
        [
            FromKeeper::Orphan {
                terminal: TerminalId(2),
                pid: 600
            },
            FromKeeper::OrphansDone
        ]
    );
}

/// The upgrade's bound is the third way it fails: the old server had closed everything, so its later crash restarts
/// nothing and the keeper exits.
#[test]
fn a_bound_passed_lets_go_of_what_the_old_server_closed_and_nothing_is_restarted() {
    let mut rig = Rig::new();
    let (old, new, programs) = paired(&mut rig);
    let take = ToKeeper::TakeTerminals { from: old.pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    assert_eq!(new.server.received().len(), 3);
    for id in [1, 2] {
        assert_eq!(rig.msg(&old.server, close(id), vec![]), Flow::Go);
    }
    assert_eq!(rig.later(TAKEOVER_BOUND), Flow::Go);
    assert!(programs.iter().all(Program::hung_up), "still held");
    let killed = ChildExit::Signal(9);
    assert_eq!(rig.exit(new.pid, Some(new.server.conn), killed), Flow::Go);
    assert_eq!(rig.exit(old.pid, Some(old.server.conn), killed), Flow::Exit);
    assert_eq!(rig.procs.spawned().len(), 2, "a server was restarted");
}

/// The old server had itself taken the terminal over after a crash, so it can never reap the program: its close is
/// answered `Exited` at once, as outside an upgrade. The keeper would tell the program's exit to the new server, or,
/// once the terminal is let go, to nobody.
#[test]
fn a_noted_close_of_a_terminal_taken_over_is_answered_at_once() {
    let mut rig = Rig::new();
    let (old, [first, _second]) = crashed_with_two_terminals(&mut rig);
    assert_eq!(rig.msg(&old, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    let info = ToKeeper::ServerInfo {
        takeover_proto: 1,
        build: "old".into(),
    };
    assert_eq!(rig.msg(&old, info, vec![]), Flow::Go);
    let old_pid = rig.procs.spawned()[1].0;
    let new = rig.announced(4, "new");
    assert_eq!(rig.take_over(&new.server), Flow::Go);
    let take = ToKeeper::TakeTerminals { from: old_pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    let _ = (old.received(), new.server.received());

    assert_eq!(rig.msg(&old, close(1), vec![]), Flow::Go);
    assert_eq!(
        old.msgs(),
        [FromKeeper::Exited {
            terminal: TerminalId(1),
            code: None
        }]
    );
    assert!(first.held(), "let go while the upgrade may still work");
    assert_eq!(rig.msg(&new.server, failure(), vec![]), Flow::Go);
    assert!(first.hung_up(), "still held");
    assert_eq!(rig.reap(500, ChildExit::Code(0)), Flow::Go);
    assert!(old.msgs().is_empty(), "a second exit");
}
