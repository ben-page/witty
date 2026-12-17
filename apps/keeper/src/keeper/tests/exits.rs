//! Servers' exits: `SIGTERM` with no server, and a reaped server's exit decided after its last words.

use super::*;

/// A server that registered a terminal and crashed past its restarts leaves it held with no server.
fn held_with_no_server(rig: &mut Rig) -> Program {
    let (server, _starter) = rig.start_server(1);
    let (accepted, s) = rig.hello(2, Role::Server, server);
    assert!(accepted);
    let (program, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(1),
        pid: 500,
    };
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    assert_eq!(rig.exit(server, Some(2), ChildExit::Signal(9)), Flow::Go);
    // Each server restarted crashes before it connects.
    for _ in 1..=MAX_RESTARTS {
        let pid = rig.procs.spawned().last().expect("restarted").0;
        assert_eq!(rig.reap(pid, ChildExit::Signal(9)), Flow::Go);
        assert_eq!(rig.later(UNCONNECTED_WAIT), Flow::Go);
    }
    assert_eq!(
        rig.procs.spawned().len(),
        1 + MAX_RESTARTS,
        "the budget is spent"
    );
    assert!(program.held(), "held");
    program
}

/// A keeper holding terminals with no server, told `SIGTERM`, lets every terminal go (its program gets its
/// hangup) and exits, rather than holding them for a server that will never come.
#[test]
fn sigterm_with_terminals_held_and_no_server_lets_them_go_and_exits() {
    let mut rig = Rig::new();
    let program = held_with_no_server(&mut rig);
    assert_eq!(rig.keeper.on_term(), Flow::Exit);
    assert!(program.hung_up(), "the keeper's copy is still open");
}

/// An orphan whose program has exited (its dead server reaped it but never closed it) is let go at a server's exit,
/// and its end is kept: the server restarted for it is told the terminal ended, with no code.
#[test]
fn an_orphan_whose_program_exited_is_let_go_at_a_server_exit_and_its_end_kept() {
    let mut rig = Rig::new();
    let (server, _starter) = rig.start_server(1);
    let (accepted, s) = rig.hello(2, Role::Server, server);
    assert!(accepted);
    let (mut program, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(1),
        pid: 500,
    };
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    program.exit();
    assert_eq!(rig.exit(server, Some(2), ChildExit::Signal(9)), Flow::Go);
    assert!(program.hung_up(), "still held");
    let spawned = rig.procs.spawned();
    assert_eq!(spawned.len(), 2, "not restarted to tell the end");

    let (accepted, s) = rig.hello(3, Role::Server, spawned[1].0);
    assert!(accepted);
    let _ = s.received();
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(
        s.msgs(),
        [
            FromKeeper::Ended {
                terminal: TerminalId(1),
                code: None
            },
            FromKeeper::OrphansDone
        ]
    );
}

/// A server that exits with code 0 (it stopped) is not restarted, even with a terminal held: the
/// terminal is let go (its program gets its hangup), and the keeper, with nothing left, exits.
#[test]
fn a_clean_exit_with_a_terminal_held_lets_it_go_and_is_not_restarted() {
    let mut rig = Rig::new();
    let (server, starter) = rig.start_server(1);
    let (accepted, s) = rig.hello(2, Role::Server, server);
    assert!(accepted);
    let (program, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(1),
        pid: 500,
    };
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    assert_eq!(rig.exit(server, Some(2), ChildExit::Code(0)), Flow::Exit);
    assert_eq!(rig.procs.spawned().len(), 1, "restarted after a clean exit");
    assert!(program.hung_up(), "still held");
    assert_eq!(
        starter.msgs().last(),
        Some(&FromKeeper::ServerExited { code: Some(0) })
    );
}

/// An orphan that exits while no server owns it (its server crashed, the restarted one has not taken it yet) is
/// told to the server that takes the orphans: after the orphans, before the list's end.
#[test]
fn a_restarted_server_is_told_an_orphan_exit_after_the_orphans() {
    let mut rig = Rig::new();
    let (s, [_first, _second]) = crashed_with_two_terminals(&mut rig);
    assert_eq!(rig.reap(500, ChildExit::Code(4)), Flow::Go);
    assert!(s.msgs().is_empty(), "told before it took the orphans");
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(
        s.msgs(),
        [
            FromKeeper::Orphan {
                terminal: TerminalId(2),
                pid: 501
            },
            FromKeeper::Ended {
                terminal: TerminalId(1),
                code: Some(4)
            },
            FromKeeper::OrphansDone
        ]
    );
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(s.msgs(), [FromKeeper::OrphansDone], "told once");
}

/// A version 2 server cannot read `Ended`: it gets the orphans and the list's end, and the kept exits are drained
/// all the same, so no later server is told them.
#[test]
fn a_v2_server_is_not_told_kept_exits_and_they_are_drained() {
    let mut rig = Rig::new();
    let (server, _starter) = rig.start_server(1);
    let (accepted, s) = rig.hello(2, Role::Server, server);
    assert!(accepted);
    // Kept alive: a program dropped reads as exited.
    let mut programs = Vec::new();
    for (terminal, pid) in [(1, 500), (2, 501)] {
        let (program, fds) = Program::new();
        programs.push(program);
        let register = ToKeeper::Register {
            terminal: TerminalId(terminal),
            pid,
        };
        assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    }
    assert_eq!(rig.exit(server, Some(2), ChildExit::Signal(9)), Flow::Go);
    assert_eq!(rig.reap(500, ChildExit::Code(4)), Flow::Go);
    let restarted = rig.procs.spawned()[1].0;
    let (accepted, s) = rig.hello_at(3, Role::Server, restarted, 2);
    assert!(accepted);
    let _ = s.received();
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(
        s.msgs(),
        [
            FromKeeper::Orphan {
                terminal: TerminalId(2),
                pid: 501
            },
            FromKeeper::OrphansDone
        ]
    );
    assert_eq!(rig.keeper.table.take_ended(), vec![], "still kept");
}

/// A server's exit is decided only once its connection has ended, after every message it sent. A `Register`
/// read after the server was reaped is held (its descriptors may be the program's last copy of its master) and
/// handed to the server restarted for it.
#[test]
fn a_register_read_after_its_server_was_reaped_is_held_for_the_next() {
    let mut rig = Rig::new();
    let (server, _starter) = rig.start_server(1);
    let (accepted, s) = rig.hello(2, Role::Server, server);
    assert!(accepted);

    assert_eq!(rig.reap(server, ChildExit::Signal(9)), Flow::Go);
    assert_eq!(
        rig.procs.spawned().len(),
        1,
        "decided before its last words"
    );
    let (program, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(7),
        pid: 500,
    };
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    assert_eq!(rig.gone(2), Flow::Go);
    let spawned = rig.procs.spawned();
    assert_eq!(spawned.len(), 2, "not restarted for its terminal");
    assert!(program.held(), "its terminal was let go");

    let (accepted, s) = rig.hello(3, Role::Server, spawned[1].0);
    assert!(accepted);
    let _ = s.received();
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(
        s.msgs().first(),
        Some(&FromKeeper::Orphan {
            terminal: TerminalId(7),
            pid: 500
        })
    );
}

/// A server restarted for a terminal, reaped before connecting.
fn restarted_and_reaped_unconnected(rig: &mut Rig) -> (u32, Program) {
    let (server, _starter) = rig.start_server(1);
    let (accepted, s) = rig.hello(2, Role::Server, server);
    assert!(accepted);
    let (program, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(1),
        pid: 500,
    };
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    assert_eq!(rig.exit(server, Some(2), ChildExit::Signal(9)), Flow::Go);
    let restarted = rig.procs.spawned()[1].0;
    assert_eq!(rig.reap(restarted, ChildExit::Signal(9)), Flow::Go);
    (restarted, program)
}

/// A server reaped with no connection accepted waits a short, named time for one it made before dying, then is
/// decided.
#[test]
fn a_server_reaped_before_it_connected_is_decided_after_a_short_wait() {
    let mut rig = Rig::new();
    let (_, _program) = restarted_and_reaped_unconnected(&mut rig);
    let wait = UNCONNECTED_WAIT.saturating_sub(Duration::from_millis(1));
    assert_eq!(rig.later(wait), Flow::Go);
    assert_eq!(rig.procs.spawned().len(), 2, "decided before its wait");
    assert_eq!(rig.later(Duration::from_millis(1)), Flow::Go);
    assert_eq!(rig.procs.spawned().len(), 3, "not decided at its wait");
}

/// A connection a reaped server made before dying, accepted within the wait, is read to its end first.
#[test]
fn a_reaped_servers_late_connection_is_read_to_its_end_first() {
    let mut rig = Rig::new();
    let (restarted, _program) = restarted_and_reaped_unconnected(&mut rig);
    assert_eq!(rig.later(UNCONNECTED_WAIT / 2), Flow::Go);
    let (accepted, s) = rig.hello(5, Role::Server, restarted);
    assert!(accepted, "a reaped server's hello");
    assert_eq!(rig.later(UNCONNECTED_WAIT), Flow::Go);
    assert_eq!(
        rig.procs.spawned().len(),
        2,
        "decided under an open connection"
    );
    let (_second, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(2),
        pid: 600,
    };
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    assert_eq!(rig.gone(5), Flow::Go);
    assert_eq!(rig.procs.spawned().len(), 3, "not decided at its end");
    assert_eq!(
        rig.keeper.table.held().len(),
        2,
        "its register was not held"
    );
}

/// A reaped server's connection that never ends (a copy of its socket outlived it) delays its exit only up to
/// a bound.
#[test]
fn a_reaped_servers_exit_waits_for_its_connection_only_so_long() {
    let mut rig = Rig::new();
    let (server, _starter) = rig.start_server(1);
    let (accepted, s) = rig.hello(2, Role::Server, server);
    assert!(accepted);
    let (_program, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(1),
        pid: 500,
    };
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    assert_eq!(rig.reap(server, ChildExit::Signal(9)), Flow::Go);
    assert_eq!(rig.later(DECIDE_WAIT / 2), Flow::Go);
    assert_eq!(rig.procs.spawned().len(), 1);
    assert_eq!(rig.later(DECIDE_WAIT / 2), Flow::Go);
    assert_eq!(rig.procs.spawned().len(), 2, "never decided");
}

#[test]
fn sigterm_with_nothing_held_exits() {
    let mut rig = Rig::new();
    assert_eq!(rig.keeper.on_term(), Flow::Exit);
    drop(rig.term);
}

/// A table whose one server holds one terminal, the server, and the terminal's program.
fn crashed_with_a_terminal() -> (Table<FakeHeld>, ServerId, Program) {
    let mut table = Table::new();
    let server = table.server_started(10, "/bin/server".into(), vec![], vec![], "/log".into());
    let (program, fds) = Program::new();
    let [master, pidfd]: [OwnedFd; 2] = fds.try_into().expect("two");
    let held = FakeHeld::from_fds(master, pidfd);
    assert!(
        table
            .register(server, witty_protocol::TerminalId(1), 100, held)
            .is_ok()
    );
    (table, server, program)
}

#[test]
fn a_pending_sigterm_is_applied_before_a_server_exit_is_decided() {
    // `select!` picks a ready arm at random: at logout the server's exit may be handled before the keeper's
    // own SIGTERM. The pending SIGTERM must still stop the restart: with no server left, the terminal is let go.
    let (term_tx, term_rx) = bounded(1);
    term_tx.try_send(()).unwrap();
    let (mut table, server, _program) = crashed_with_a_terminal();
    assert_eq!(
        decide_server_exit(
            &mut table,
            &term_rx,
            server,
            ServerEnd::Crashed,
            Instant::now()
        ),
        Decision::Exit
    );
    assert!(term_rx.try_recv().is_err(), "the SIGTERM was taken");

    // No SIGTERM: the crash restarts the server.
    let (mut table, server, _program) = crashed_with_a_terminal();
    assert!(matches!(
        decide_server_exit(
            &mut table,
            &term_rx,
            server,
            ServerEnd::Crashed,
            Instant::now()
        ),
        Decision::Restart { .. }
    ));
}
