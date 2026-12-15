//! Servers whose pids coincide: a pid is free once its process is reaped, so a later server, or an orphan's program,
//! may hold it while the first server's exit is still undecided or its terminals are still held (#660).

use super::takeover::paired;
use super::*;

/// `peer` registers terminal `id` for program `pid`; the program.
fn register(rig: &mut Rig, peer: &Peer, id: u64, pid: u32) -> Program {
    let (program, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(id),
        pid,
    };
    assert_eq!(rig.msg(peer, register, fds), Flow::Go);
    program
}

/// Server `pid` connects as `conn`; its connection, the welcome read.
fn connect(rig: &mut Rig, conn: u64, pid: u32) -> Peer {
    let (accepted, server) = rig.hello(conn, Role::Server, pid);
    assert!(accepted);
    let _ = server.received();
    server
}

#[test]
fn a_server_restarted_with_the_crashed_ones_pid_takes_its_terminal_over() {
    let mut rig = Rig::new();
    let (pid, _starter) = rig.start_server(1);
    let s = connect(&mut rig, 2, pid);
    let _program = register(&mut rig, &s, 7, 500);
    rig.procs.next_is(pid);
    assert_eq!(rig.exit(pid, Some(2), ChildExit::Signal(9)), Flow::Go);
    let spawned = rig.procs.spawned();
    assert_eq!(spawned.len(), 2, "not restarted: {spawned:?}");
    assert_eq!(spawned[1].0, pid, "the pid is reused");

    let s = connect(&mut rig, 3, pid);
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    let got = s.received();
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(
        got[0].msg,
        FromKeeper::Orphan {
            terminal: TerminalId(7),
            pid: 500
        }
    );
    assert_eq!(got[0].fds.len(), 2, "the orphan's copies");
    assert_eq!(got[1].msg, FromKeeper::OrphansDone);
}

/// Server A is reaped, its exit waiting for its connection's end, when a starter's server B gets its pid. A's exit,
/// once decided, takes nothing from B: not its place among the servers, its connection, its starter or its terminal.
#[test]
fn a_server_given_an_undecided_servers_pid_keeps_its_own_identity() {
    let mut rig = Rig::new();
    let (pid, a_starter) = rig.start_server(1);
    let a = connect(&mut rig, 2, pid);
    let _t1 = register(&mut rig, &a, 1, 500);
    assert_eq!(rig.reap(pid, ChildExit::Signal(9)), Flow::Go);
    assert_eq!(
        a_starter.msgs(),
        [FromKeeper::ServerExited { code: None }],
        "A's starter hears of A"
    );

    rig.procs.next_is(pid);
    let (b_pid, b_starter) = rig.start_server(3);
    assert_eq!(b_pid, pid, "the pid is reused");
    let b = connect(&mut rig, 4, pid);
    let t2 = register(&mut rig, &b, 2, 501);

    // B's own connection stays open: it is A's end alone that decides A's exit.
    assert_eq!(rig.gone(2), Flow::Go);
    assert_eq!(rig.procs.spawned().len(), 2, "B runs: nothing is restarted");
    assert_eq!(rig.msg(&b, ToKeeper::ListServers, vec![]), Flow::Go);
    assert_eq!(
        b.msgs(),
        [
            FromKeeper::Server {
                pid,
                takeover_proto: 0,
                build: String::new()
            },
            FromKeeper::ServersDone
        ],
        "B alone runs"
    );
    assert_eq!(rig.msg(&b, ToKeeper::List, vec![]), Flow::Go);
    let Some(FromKeeper::Held { terminals }) = b.msgs().pop() else {
        panic!("no list");
    };
    let named: Vec<(u64, u32)> = terminals.iter().map(|t| (t.terminal.0, t.pid)).collect();
    assert_eq!(named, [(1, 500), (2, 501)]);

    // A's terminal is an orphan B may take, whose exit reaches B on its connection.
    assert_eq!(rig.msg(&b, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(
        b.msgs(),
        [
            FromKeeper::Orphan {
                terminal: TerminalId(1),
                pid: 500
            },
            FromKeeper::OrphansDone
        ]
    );
    assert_eq!(rig.reap(500, ChildExit::Code(4)), Flow::Go);
    assert_eq!(
        b.msgs(),
        [FromKeeper::Exited {
            terminal: TerminalId(1),
            code: Some(4)
        }]
    );
    // B's terminal is its own: its close gets no answer.
    let close = ToKeeper::Close {
        terminal: TerminalId(2),
    };
    assert_eq!(rig.msg(&b, close, vec![]), Flow::Go);
    assert!(b.msgs().is_empty(), "an answer to closing its own terminal");
    assert!(t2.hung_up(), "its closed terminal is still held");

    // B's exit is B's: its starter hears it, and A's does not.
    assert!(b_starter.msgs().is_empty(), "told of A's exit");
    assert_eq!(rig.exit(pid, Some(4), ChildExit::Code(0)), Flow::Exit);
    assert_eq!(
        b_starter.msgs(),
        [FromKeeper::ServerExited { code: Some(0) }]
    );
    assert!(a_starter.msgs().is_empty(), "told of B's exit");
}

/// Server A, restarted for an earlier server's terminal, is reaped and undecided when that terminal's program, which
/// has A's pid, exits: it is the program's exit, kept for the next server, and A's own is decided once.
#[test]
fn an_orphan_given_a_reaped_servers_pid_is_not_taken_for_the_server() {
    let mut rig = Rig::new();
    let (first, _starter) = rig.start_server(1);
    let s = connect(&mut rig, 2, first);
    let a_pid = first + 1;
    let _program = register(&mut rig, &s, 1, a_pid);
    assert_eq!(rig.exit(first, Some(2), ChildExit::Signal(9)), Flow::Go);
    assert_eq!(rig.procs.spawned()[1].0, a_pid, "A has the program's pid");
    let _a = connect(&mut rig, 3, a_pid);
    assert_eq!(rig.reap(a_pid, ChildExit::Signal(9)), Flow::Go);

    assert_eq!(rig.reap(a_pid, ChildExit::Code(4)), Flow::Go);
    assert_eq!(
        rig.keeper.table.held(),
        vec![],
        "its terminal is still held"
    );
    assert_eq!(rig.procs.spawned().len(), 2, "A's exit was decided early");
    assert_eq!(rig.gone(3), Flow::Go);
    let spawned = rig.procs.spawned();
    assert_eq!(spawned.len(), 3, "restarted once, to tell the exit");
    assert_eq!(rig.later(DECIDE_WAIT), Flow::Go);
    assert_eq!(rig.procs.spawned().len(), 3, "A's exit was decided twice");

    let s = connect(&mut rig, 4, spawned[2].0);
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(
        s.msgs(),
        [
            FromKeeper::Ended {
                terminal: TerminalId(1),
                code: Some(4)
            },
            FromKeeper::OrphansDone
        ]
    );
}

/// `TakeTerminals` names the old server by its pid: the upgrade's new server, naming any other, is sent none.
#[test]
fn a_new_server_that_names_another_pid_takes_nothing() {
    let mut rig = Rig::new();
    let (old, new, _programs) = paired(&mut rig);
    let take = ToKeeper::TakeTerminals { from: new.pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    assert_eq!(new.server.msgs(), [FromKeeper::OrphansDone]);
    let take = ToKeeper::TakeTerminals { from: old.pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    assert_eq!(new.server.msgs().len(), 3, "its two terminals and the end");
}
