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
    assert!(!program.hung_up(), "held");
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

/// An orphan whose program has exited (its dead server reaped it but never closed it) is dropped at a server's
/// exit, and is no reason to restart one.
#[test]
fn an_orphan_whose_program_exited_is_dropped_at_a_server_exit() {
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
    assert_eq!(rig.exit(server, Some(2), ChildExit::Signal(9)), Flow::Exit);
    assert_eq!(rig.procs.spawned().len(), 1, "restarted for a dead program");
    assert!(program.hung_up(), "still held");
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
    assert!(!program.hung_up(), "its terminal was let go");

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

/// A table whose server 10 holds one terminal, and that terminal's program.
fn crashed_with_a_terminal() -> (Table<FakeHeld>, Program) {
    let mut table = Table::new();
    table.server_started(10, "/bin/server".into(), vec![], vec![], "/log".into());
    let (program, fds) = Program::new();
    let [master, pidfd]: [OwnedFd; 2] = fds.try_into().expect("two");
    let held = FakeHeld::from_fds(master, pidfd);
    assert!(
        table
            .register(10, jetty_protocol::TerminalId(1), 100, held)
            .is_ok()
    );
    (table, program)
}

#[test]
fn a_pending_sigterm_is_applied_before_a_server_exit_is_decided() {
    // `select!` picks a ready arm at random: at logout the server's exit may be handled before the keeper's
    // own SIGTERM. The pending SIGTERM must still stop the restart: with no server left, the terminal is let go.
    let (term_tx, term_rx) = bounded(1);
    term_tx.try_send(()).unwrap();
    let (mut table, _program) = crashed_with_a_terminal();
    assert_eq!(
        decide_server_exit(&mut table, &term_rx, 10, Instant::now()),
        Decision::Exit
    );
    assert!(term_rx.try_recv().is_err(), "the SIGTERM was taken");

    // No SIGTERM: the crash restarts the server.
    let (mut table, _program) = crashed_with_a_terminal();
    assert!(matches!(
        decide_server_exit(&mut table, &term_rx, 10, Instant::now()),
        Decision::Restart { .. }
    ));
}
