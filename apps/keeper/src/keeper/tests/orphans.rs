//! Recovery after a server crash, including failures when copying descriptors
//! and the exit reported when the new owner closes a terminal.

use super::*;

#[test]
fn a_crashed_server_is_restarted_and_the_next_takes_its_terminal_over() {
    let mut rig = Rig::new();
    let (server, starter) = rig.start_server(1);
    let (accepted, s) = rig.hello(2, Role::Server, server);
    assert!(accepted);
    assert_eq!(
        s.msgs(),
        [FromKeeper::Welcome {
            proto: KEEPER_PROTO
        }]
    );
    let register = ToKeeper::Register {
        terminal: TerminalId(7),
        pid: 500,
    };
    let (_program, fds) = Program::new();
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);

    assert_eq!(rig.exit(server, Some(2), ChildExit::Signal(9)), Flow::Go);
    assert_eq!(
        starter.msgs().last(),
        Some(&FromKeeper::ServerExited { code: None })
    );
    let spawned = rig.procs.spawned();
    assert_eq!(spawned.len(), 2, "restarted: {spawned:?}");
    let restarted = spawned[1].0;

    let (accepted, s) = rig.hello(3, Role::Server, restarted);
    assert!(accepted);
    let _ = s.received();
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

/// After a crash nothing would ever show a terminal held for no server, so one whose descriptors cannot be copied is
/// closed in the keeper (its program gets its hangup) and the restored layout starts a fresh shell in its place.
#[test]
fn a_terminal_whose_copies_fail_after_a_crash_is_let_go_not_moved() {
    let mut rig = Rig::new();
    let (s, [first, second]) = crashed_with_two_terminals(&mut rig);
    copies_fail_after(1);
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(
        s.msgs(),
        [
            FromKeeper::Orphan {
                terminal: TerminalId(1),
                pid: 500
            },
            FromKeeper::OrphansDone
        ]
    );
    assert_eq!(rig.msg(&s, ToKeeper::List, vec![]), Flow::Go);
    let Some(FromKeeper::Held { terminals }) = s.msgs().pop() else {
        panic!("no list");
    };
    assert_eq!(terminals.len(), 1, "{terminals:?}");
    assert_eq!(terminals[0].terminal, TerminalId(1));
    assert_eq!(terminals[0].server, rig.procs.spawned()[1].0);
    assert!(first.held(), "the copied terminal was hung up");
    assert!(second.hung_up(), "the terminal not copied was kept");

    assert_eq!(rig.reap(501, ChildExit::Code(0)), Flow::Go);
    assert!(
        s.msgs().is_empty(),
        "an exit was sent for a let-go terminal"
    );
}

#[test]
fn when_every_copy_fails_the_list_is_empty_and_ended() {
    let mut rig = Rig::new();
    let (s, [first, second]) = crashed_with_two_terminals(&mut rig);
    copies_fail_after(0);
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(s.msgs(), [FromKeeper::OrphansDone]);
    assert!(first.hung_up() && second.hung_up(), "a program was kept");
    assert_eq!(rig.msg(&s, ToKeeper::List, vec![]), Flow::Go);
    let Some(FromKeeper::Held { terminals }) = s.msgs().pop() else {
        panic!("no list");
    };
    assert!(terminals.is_empty(), "{terminals:?}");
}

/// A server that closes a terminal it took over does not reap its program (it is not that server's child), so the
/// keeper answers its exit at once with no code, and the program's later exit tells it nothing more. A terminal
/// the server registered itself is its own child, whose code it reaps: its close gets no answer. A close of another
/// server's terminal does nothing.
#[test]
fn closing_a_terminal_taken_over_answers_its_exit_at_once() {
    let mut rig = Rig::new();
    let (s, [first, second]) = crashed_with_two_terminals(&mut rig);
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    let _ = s.received();

    let close = ToKeeper::Close {
        terminal: TerminalId(1),
    };
    assert_eq!(rig.msg(&s, close, vec![]), Flow::Go);
    assert_eq!(
        s.msgs(),
        [FromKeeper::Exited {
            terminal: TerminalId(1),
            code: None
        }]
    );
    assert!(first.hung_up(), "the closed terminal is still held");
    assert_eq!(rig.reap(500, ChildExit::Code(0)), Flow::Go);
    assert!(s.msgs().is_empty(), "a second exit for a closed terminal");

    // Its own terminal: no answer.
    let (own, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(3),
        pid: 502,
    };
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    let close = ToKeeper::Close {
        terminal: TerminalId(3),
    };
    assert_eq!(rig.msg(&s, close, vec![]), Flow::Go);
    assert!(s.msgs().is_empty(), "an answer to closing its own terminal");
    assert!(own.hung_up(), "its own closed terminal is still held");

    // Another server's terminal: nothing, and nothing closed.
    let (other, _starter) = rig.start_server(4);
    let (accepted, o) = rig.hello(5, Role::Server, other);
    assert!(accepted);
    let (theirs, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(4),
        pid: 503,
    };
    assert_eq!(rig.msg(&o, register, fds), Flow::Go);
    let _ = o.received();
    let close = ToKeeper::Close {
        terminal: TerminalId(4),
    };
    assert_eq!(rig.msg(&s, close, vec![]), Flow::Go);
    assert!(
        s.msgs().is_empty(),
        "an answer to closing another's terminal"
    );
    assert!(o.msgs().is_empty(), "the owner was told of a close");
    assert!(theirs.held(), "another server's terminal was closed");
    assert!(second.held(), "an unclosed terminal was let go");
}
