//! A starting server asks before a reaped server's exit is decided.

use super::*;

fn take(rig: &mut Rig, peer: &Peer) {
    assert_eq!(rig.msg(peer, ToKeeper::TakeOrphans, vec![]), Flow::Go);
}

fn received_program(peer: &Peer, terminal: u64, pid: u32) {
    let got = peer.received();
    assert_eq!(got.len(), 2, "one orphan and the end: {got:?}");
    assert_eq!(
        got[0].msg,
        FromKeeper::Orphan {
            terminal: TerminalId(terminal),
            pid
        }
    );
    assert_eq!(got[0].fds.len(), 2);
    assert_eq!(got[1].msg, FromKeeper::OrphansDone);
}

#[test]
fn a_crashed_servers_last_register_and_close_precede_the_answer() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "old");
    let closed = rig.register(&old.server, 1, 500);
    assert_eq!(rig.reap(old.pid, ChildExit::Signal(9)), Flow::Go);
    let new = rig.announced(3, "new");
    take(&mut rig, &new.server);

    // Both messages were sent before death but read after the new server's request.
    let _live = rig.register(&old.server, 2, 501);
    assert_eq!(
        rig.msg(
            &old.server,
            ToKeeper::Close {
                terminal: TerminalId(1)
            },
            vec![]
        ),
        Flow::Go
    );
    assert!(closed.hung_up());
    assert_eq!(rig.gone(old.server.conn), Flow::Go);
    received_program(&new.server, 2, 501);
    assert_eq!(rig.keeper.table.held()[0].server, new.pid);
    assert_eq!(rig.procs.spawned().len(), 2);
    assert_eq!(rig.reap(501, ChildExit::Code(4)), Flow::Go);
    assert_eq!(
        new.server.msgs(),
        [FromKeeper::Exited {
            terminal: TerminalId(2),
            code: Some(4)
        }]
    );
}

#[test]
fn a_clean_server_is_decided_before_returning_an_empty_list() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "old");
    let program = rig.register(&old.server, 1, 500);
    assert_eq!(rig.reap(old.pid, ChildExit::Code(0)), Flow::Go);
    let new = rig.announced(3, "new");
    take(&mut rig, &new.server);
    assert_eq!(new.server.msgs(), vec![], "premature reply");
    assert_eq!(rig.gone(old.server.conn), Flow::Go);
    assert!(program.hung_up());
    assert_eq!(new.server.msgs(), [FromKeeper::OrphansDone]);
}

#[test]
fn two_askers_get_one_owner_at_the_existing_exit_deadline() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "old");
    let _live = rig.register(&old.server, 1, 500);
    assert_eq!(rig.reap(old.pid, ChildExit::Signal(9)), Flow::Go);
    let first = rig.announced(3, "first");
    let second = rig.announced(5, "second");
    take(&mut rig, &first.server);
    let tick = Duration::from_millis(1);
    assert_eq!(rig.later(DECIDE_WAIT.saturating_sub(tick)), Flow::Go);
    take(&mut rig, &second.server);
    assert_eq!(first.server.msgs(), vec![], "early first reply");
    assert_eq!(second.server.msgs(), vec![], "early second reply");
    assert_eq!(rig.later(tick), Flow::Go);
    received_program(&first.server, 1, 500);
    assert_eq!(second.server.msgs(), [FromKeeper::OrphansDone]);
    assert_eq!(rig.keeper.table.held()[0].server, first.pid);
    assert_eq!(rig.gone(old.server.conn), Flow::Go);
    assert_eq!(first.server.msgs(), vec![]);
    assert_eq!(second.server.msgs(), vec![]);
}

#[test]
fn an_asker_that_disconnected_or_was_reaped_cannot_take_a_program() {
    for reaped in [false, true] {
        let mut rig = Rig::new();
        let old = rig.announced(1, "old");
        let _live = rig.register(&old.server, 1, 500);
        assert_eq!(rig.reap(old.pid, ChildExit::Signal(9)), Flow::Go);
        let first = rig.announced(3, "first");
        let second = rig.announced(5, "second");
        take(&mut rig, &first.server);
        take(&mut rig, &second.server);
        if reaped {
            assert_eq!(rig.reap(first.pid, ChildExit::Code(0)), Flow::Go);
        } else {
            assert_eq!(rig.gone(first.server.conn), Flow::Go);
        }
        assert_eq!(rig.gone(old.server.conn), Flow::Go);
        received_program(&second.server, 1, 500);
        assert_eq!(rig.keeper.table.held()[0].server, second.pid);
        assert_eq!(first.server.msgs(), vec![]);
    }
}

/// Later reap events cannot extend a pending take, even if the clock has not advanced.
#[test]
fn each_request_waits_for_exactly_the_exits_pending_when_it_arrived() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "old");
    let _live = rig.register(&old.server, 1, 500);
    assert_eq!(rig.reap(old.pid, ChildExit::Signal(9)), Flow::Go);
    let first = rig.announced(3, "first");
    take(&mut rig, &first.server);
    let other = rig.announced(5, "other");
    assert_eq!(rig.reap(other.pid, ChildExit::Code(0)), Flow::Go);
    let second = rig.announced(7, "second");
    take(&mut rig, &second.server);
    assert_eq!(rig.gone(old.server.conn), Flow::Go);
    received_program(&first.server, 1, 500);
    assert_eq!(second.server.msgs(), vec![]);
    assert_eq!(rig.gone(other.server.conn), Flow::Go);
    assert_eq!(second.server.msgs(), [FromKeeper::OrphansDone]);
}

/// A server that has already died cannot claim ownership with a message still in its socket.
#[test]
fn a_reaped_asker_cannot_consume_a_previous_servers_orphan() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "old");
    let _live = rig.register(&old.server, 1, 500);
    let first = rig.announced(3, "first");
    let second = rig.announced(5, "second");
    assert_eq!(
        rig.exit(old.pid, Some(old.server.conn), ChildExit::Signal(9)),
        Flow::Go
    );
    assert_eq!(rig.reap(first.pid, ChildExit::Code(0)), Flow::Go);
    take(&mut rig, &first.server);
    take(&mut rig, &second.server);
    assert_eq!(rig.gone(first.server.conn), Flow::Go);
    received_program(&second.server, 1, 500);
    assert_eq!(first.server.msgs(), vec![]);
    assert_eq!(rig.keeper.table.held()[0].server, second.pid);
}

#[test]
fn a_reaped_server_without_a_connection_only_delays_the_take_until_its_own_bound() {
    let mut rig = Rig::new();
    let (old, _starter) = rig.start_server(1);
    assert_eq!(rig.reap(old, ChildExit::Code(0)), Flow::Go);
    let new = rig.announced(3, "new");
    assert_eq!(rig.later(UNCONNECTED_WAIT / 2), Flow::Go);
    take(&mut rig, &new.server);
    assert_eq!(new.server.msgs(), vec![]);
    assert_eq!(rig.later(UNCONNECTED_WAIT / 2), Flow::Go);
    assert_eq!(new.server.msgs(), [FromKeeper::OrphansDone]);
}

/// A writer may already be gone even though its reader has not sent Gone yet.
#[test]
fn a_stopped_writer_leaves_both_the_program_and_its_siblings_exit_for_the_next_asker() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "old");
    let _live = rig.register(&old.server, 1, 500);
    let mut ended = rig.register(&old.server, 2, 501);
    assert_eq!(rig.reap(old.pid, ChildExit::Signal(9)), Flow::Go);
    let first = rig.announced(3, "first");
    let second = rig.announced(5, "second");
    take(&mut rig, &first.server);
    take(&mut rig, &second.server);
    drop(first.server.out);
    ended.exit();
    assert_eq!(rig.gone(old.server.conn), Flow::Go);
    assert_eq!(
        second.server.msgs(),
        [
            FromKeeper::Orphan {
                terminal: TerminalId(1),
                pid: 500
            },
            FromKeeper::Ended {
                terminal: TerminalId(2),
                code: None
            },
            FromKeeper::OrphansDone,
        ]
    );
    assert_eq!(rig.keeper.table.held()[0].server, second.pid);
}

/// The newer reap is decided first. The take still waits for the older one, including
/// any Register sent before death that its connection delivers while the take waits.
#[test]
fn reverse_decision_order_does_not_split_a_take_or_lose_a_registration() {
    let mut rig = Rig::new();
    let a = rig.announced(1, "a");
    let b = rig.announced(3, "b");
    let _b_live = rig.register(&b.server, 2, 501);
    assert_eq!(rig.reap(a.pid, ChildExit::Signal(9)), Flow::Go);
    assert_eq!(rig.reap(b.pid, ChildExit::Signal(9)), Flow::Go);
    let next = rig.announced(5, "next");
    take(&mut rig, &next.server);
    assert_eq!(rig.gone(b.server.conn), Flow::Go);
    assert_eq!(next.server.msgs(), vec![]);
    let _a_live = rig.register(&a.server, 1, 500);
    assert_eq!(rig.gone(a.server.conn), Flow::Go);
    assert_eq!(
        next.server.msgs(),
        [
            FromKeeper::Orphan {
                terminal: TerminalId(1),
                pid: 500
            },
            FromKeeper::Orphan {
                terminal: TerminalId(2),
                pid: 501
            },
            FromKeeper::OrphansDone,
        ]
    );
    assert!(rig.keeper.table.held().iter().all(|t| t.server == next.pid));
}

#[test]
fn a_replacement_connection_takes_the_orphans_even_before_the_old_reader_ends() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "old");
    let _live = rig.register(&old.server, 1, 500);
    assert_eq!(rig.reap(old.pid, ChildExit::Signal(9)), Flow::Go);
    let new = rig.announced(3, "new");
    take(&mut rig, &new.server);
    let (accepted, active) = rig.hello(5, Role::Server, new.pid);
    assert!(accepted);
    let _ = active.received();
    take(&mut rig, &active);
    assert_eq!(rig.gone(old.server.conn), Flow::Go);
    received_program(&active, 1, 500);
    assert_eq!(new.server.msgs(), vec![]);
    assert_eq!(rig.gone(new.server.conn), Flow::Go);
    assert_eq!(rig.reap(500, ChildExit::Code(0)), Flow::Go);
    assert_eq!(
        active.msgs(),
        [FromKeeper::Exited {
            terminal: TerminalId(1),
            code: Some(0)
        }]
    );
}

/// The main loop picks the request before the ready SIGCHLD wake-up. Both exits
/// must be in the snapshot even when the earlier decision is made first.
#[test]
fn a_take_checks_for_an_exit_before_the_child_wake_up() {
    let mut rig = Rig::new();
    let previous = rig.announced(1, "previous");
    let old = rig.announced(3, "old");
    let _live = rig.register(&old.server, 1, 500);
    assert_eq!(rig.reap(previous.pid, ChildExit::Code(0)), Flow::Go);
    let next = rig.announced(5, "next");
    rig.procs.exits(old.pid, ChildExit::Signal(9));
    take(&mut rig, &next.server);
    assert_eq!(rig.keeper.reap(rig.now), Flow::Go);
    assert_eq!(rig.gone(previous.server.conn), Flow::Go);
    assert_eq!(next.server.msgs(), vec![]);
    assert_eq!(rig.gone(old.server.conn), Flow::Go);
    received_program(&next.server, 1, 500);
    assert_eq!(rig.keeper.table.held()[0].server, next.pid);
}

#[test]
fn an_asker_reaped_by_its_own_request_cannot_take_ownership() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "old");
    let _live = rig.register(&old.server, 1, 500);
    let first = rig.announced(3, "first");
    let next = rig.announced(5, "next");
    assert_eq!(
        rig.exit(old.pid, Some(old.server.conn), ChildExit::Signal(9)),
        Flow::Go
    );
    rig.procs.exits(first.pid, ChildExit::Code(0));
    take(&mut rig, &first.server);
    assert_eq!(rig.keeper.reap(rig.now), Flow::Go);
    take(&mut rig, &next.server);
    assert_eq!(rig.gone(first.server.conn), Flow::Go);
    assert_eq!(first.server.msgs(), vec![]);
    received_program(&next.server, 1, 500);
}
