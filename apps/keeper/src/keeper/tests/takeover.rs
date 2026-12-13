//! Upgrades: the keeper pairs a new server with the old one, moves the terminals, and tells the starter how it
//! ended; and `End`, `ListServers`.

use super::*;
use jetty_platform::{SeqStream, Signal, recv_with_fds, send_with_fds};

/// A server started by its own starter and connected, which said `ServerInfo` with `build`.
struct Started {
    pid: u32,
    starter: Peer,
    server: Peer,
}

impl Rig {
    /// Starter connection `conn` starts a server, which connects as `conn + 1` and says `ServerInfo`.
    fn announced(&mut self, conn: u64, build: &str) -> Started {
        let (pid, starter) = self.start_server(conn);
        let (accepted, server) = self.hello(conn + 1, Role::Server, pid);
        assert!(accepted);
        let info = ToKeeper::ServerInfo {
            takeover_proto: 1,
            build: build.into(),
        };
        assert_eq!(self.msg(&server, info, vec![]), Flow::Go);
        let _ = (starter.received(), server.received());
        Started {
            pid,
            starter,
            server,
        }
    }

    /// `peer` registers terminal `id` for program `pid`; the program.
    fn register(&mut self, peer: &Peer, id: u64, pid: u32) -> Program {
        let (program, fds) = Program::new();
        let register = ToKeeper::Register {
            terminal: TerminalId(id),
            pid,
        };
        assert_eq!(self.msg(peer, register, fds), Flow::Go);
        program
    }

    fn take_over(&mut self, peer: &Peer) -> Flow {
        let msg = ToKeeper::TakeOver {
            client: b"/new/jetty".to_vec(),
        };
        self.msg(peer, msg, vec![])
    }
}

/// The one descriptor `out` carried, as the packet socket it is.
fn channel(out: Out) -> SeqStream {
    let [fd]: [OwnedFd; 1] = out.fds.try_into().expect("one descriptor");
    SeqStream::from(fd)
}

/// An old server holding two terminals, and a new one that asked to take over and got its channel.
fn paired(rig: &mut Rig) -> (Started, Started, [Program; 2]) {
    let old = rig.announced(1, "old");
    let programs = [
        rig.register(&old.server, 1, 500),
        rig.register(&old.server, 2, 600),
    ];
    let new = rig.announced(3, "new");
    assert_eq!(rig.take_over(&new.server), Flow::Go);
    let mut to_old = old.server.received();
    let mut to_new = new.server.received();
    assert_eq!(to_old.len(), 1, "{to_old:?}");
    assert_eq!(to_new.len(), 1, "{to_new:?}");
    let (to_old, to_new) = (to_old.remove(0), to_new.remove(0));
    assert_eq!(
        to_old.msg,
        FromKeeper::HandoffRequested {
            client: b"/new/jetty".to_vec()
        }
    );
    assert_eq!(
        to_new.msg,
        FromKeeper::HandoffChannel { old: old.pid },
        "the new server learns whom it takes over from"
    );
    // The two ends are one channel.
    let (a, b) = (channel(to_old), channel(to_new));
    send_with_fds(&a, b"hello", &[]).expect("send");
    let mut buf = [0u8; 8];
    let (n, _) = recv_with_fds(&b, &mut buf, 0).expect("receive");
    assert_eq!(&buf[..n], b"hello");
    (old, new, programs)
}

/// Two new windows both press Upgrade (one upgrade at a time). The second new server is answered `Busy` and nothing
/// reaches the old server; once the first upgrade has ended, it may try again.
#[test]
fn a_second_takeover_is_busy() {
    let mut rig = Rig::new();
    let (old, first, _programs) = paired(&mut rig);
    let second = rig.announced(5, "newer");
    assert_eq!(rig.take_over(&second.server), Flow::Go);
    assert_eq!(second.server.msgs(), [FromKeeper::Busy]);
    assert_eq!(
        second.starter.msgs(),
        [FromKeeper::Busy],
        "the window retries"
    );
    assert!(
        old.server.msgs().is_empty(),
        "the old server was asked twice"
    );

    let result = ToKeeper::TakeOverResult {
        ok: false,
        text: "the old build refused".into(),
    };
    assert_eq!(rig.msg(&first.server, result, vec![]), Flow::Go);
    assert_eq!(
        first.starter.msgs(),
        [FromKeeper::TakeOverDone {
            ok: false,
            text: "the old build refused".into()
        }]
    );
    assert_eq!(rig.take_over(&second.server), Flow::Go);
    let got = second.server.msgs();
    assert_eq!(
        got,
        [FromKeeper::HandoffChannel { old: old.pid }],
        "paired after the first"
    );
    assert!(matches!(
        old.server.msgs().as_slice(),
        [FromKeeper::HandoffRequested { .. }]
    ));
}

#[test]
fn take_terminals_moves_ownership_and_returns_the_fds() {
    let mut rig = Rig::new();
    let (old, new, programs) = paired(&mut rig);
    let take = ToKeeper::TakeTerminals { from: old.pid };
    assert_eq!(rig.msg(&new.server, take.clone(), vec![]), Flow::Go);
    let got = new.server.received();
    let msgs: Vec<&FromKeeper> = got.iter().map(|o| &o.msg).collect();
    assert_eq!(
        msgs,
        [
            &FromKeeper::Orphan {
                terminal: TerminalId(1),
                pid: 500
            },
            &FromKeeper::Orphan {
                terminal: TerminalId(2),
                pid: 600
            },
            &FromKeeper::OrphansDone
        ]
    );
    assert_eq!(got[0].fds.len(), 2, "the master and pidfd copies");
    assert_eq!(got[1].fds.len(), 2);
    drop(got);
    assert!(!programs[0].hung_up(), "the keeper still holds its copy");

    // The new server owns them now: listed so, and the old one's close is refused.
    let _ = old.starter.received();
    assert_eq!(rig.msg(&old.starter, ToKeeper::List, vec![]), Flow::Go);
    let Some(FromKeeper::Held { terminals }) = old.starter.msgs().pop() else {
        panic!("no list");
    };
    assert!(
        terminals.iter().all(|t| t.server == new.pid),
        "{terminals:?}"
    );
    let close = ToKeeper::Close {
        terminal: TerminalId(1),
    };
    assert_eq!(rig.msg(&old.server, close, vec![]), Flow::Go);
    assert!(
        !programs[0].hung_up(),
        "the old server closed what it gave away"
    );

    // Only the new server of the upgrade may take, and only from its old one.
    let other = rig.announced(7, "other");
    assert_eq!(rig.msg(&other.server, take, vec![]), Flow::Go);
    assert_eq!(other.server.msgs(), [FromKeeper::OrphansDone]);
}

/// A terminal whose descriptors cannot be copied would run unseen: given to the new server but never sent to it, and
/// with no screen to name it (fallback step 3) the new server could not tell. The list is left without its end, so
/// the new server takes it as incomplete and aborts; its failed result gives every terminal back to the old server.
#[test]
fn a_failed_copy_leaves_the_list_unended_and_the_abort_gives_the_terminals_back() {
    let mut rig = Rig::new();
    let (old, new, programs) = paired(&mut rig);
    // The first terminal's copies are made (master and pidfd), then every copy fails.
    super::copies_fail_after(1);
    let take = ToKeeper::TakeTerminals { from: old.pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    assert_eq!(
        new.server.msgs(),
        [FromKeeper::Orphan {
            terminal: TerminalId(1),
            pid: 500
        }],
        "the list ends without OrphansDone"
    );

    let result = ToKeeper::TakeOverResult {
        ok: false,
        text: "the keeper's list of terminals is incomplete".into(),
    };
    assert_eq!(rig.msg(&new.server, result, vec![]), Flow::Go);
    let _ = old.starter.received();
    assert_eq!(rig.msg(&old.starter, ToKeeper::List, vec![]), Flow::Go);
    let Some(FromKeeper::Held { terminals }) = old.starter.msgs().pop() else {
        panic!("no list");
    };
    assert_eq!(terminals.len(), 2, "{terminals:?}");
    assert!(
        terminals.iter().all(|t| t.server == old.pid),
        "given back: {terminals:?}"
    );
    assert!(
        programs.iter().all(|p| !p.hung_up()),
        "a program was hung up"
    );
}

#[test]
fn the_new_servers_result_reaches_its_starter_and_the_old_server_retires() {
    let mut rig = Rig::new();
    let (old, new, _programs) = paired(&mut rig);
    let take = ToKeeper::TakeTerminals { from: old.pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    let result = ToKeeper::TakeOverResult {
        ok: true,
        text: "upgraded".into(),
    };
    assert_eq!(rig.msg(&new.server, result, vec![]), Flow::Go);
    assert_eq!(
        new.starter.msgs(),
        [FromKeeper::TakeOverDone {
            ok: true,
            text: "upgraded".into()
        }]
    );
    // The old server exits as it should: nothing is restarted, and its programs' exits go to the new server.
    assert_eq!(rig.exit(old.pid, Some(2), ChildExit::Code(0)), Flow::Go);
    assert_eq!(rig.procs.spawned().len(), 2, "restarted a server");
    assert_eq!(rig.reap(500, ChildExit::Code(3)), Flow::Go);
    assert_eq!(
        new.server.msgs().last(),
        Some(&FromKeeper::Exited {
            terminal: TerminalId(1),
            code: Some(3)
        })
    );
}

/// The old server crashes mid-handoff, through the keeper. No server is restarted, and the new server takes the
/// terminals from the dead one.
#[test]
fn the_old_server_crashing_mid_takeover_restarts_nothing() {
    let mut rig = Rig::new();
    let (old, new, _programs) = paired(&mut rig);
    assert_eq!(rig.exit(old.pid, Some(2), ChildExit::Signal(9)), Flow::Go);
    assert_eq!(rig.procs.spawned().len(), 2, "restarted a server");
    let take = ToKeeper::TakeTerminals { from: old.pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    let got = new.server.received();
    assert_eq!(got.len(), 3, "{got:?}");
    assert!(got[..2].iter().all(|o| o.fds.len() == 2));
}

/// The new server exits before it reports (it crashed, or gave up): the old server keeps everything, and the
/// starter that waits for the result hears that it failed.
#[test]
fn the_new_server_exiting_mid_takeover_tells_its_starter_it_failed() {
    let mut rig = Rig::new();
    let (old, new, programs) = paired(&mut rig);
    let take = ToKeeper::TakeTerminals { from: old.pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    // The new server dies with the copies it was sent.
    assert_eq!(new.server.received().len(), 3);
    assert_eq!(rig.exit(new.pid, Some(4), ChildExit::Signal(9)), Flow::Go);
    let told = new.starter.msgs();
    assert!(
        matches!(
            told.as_slice(),
            [
                FromKeeper::ServerExited { code: None },
                FromKeeper::TakeOverDone { ok: false, .. }
            ]
        ),
        "{told:?}"
    );
    assert_eq!(rig.procs.spawned().len(), 2, "restarted a server");
    let close = ToKeeper::Close {
        terminal: TerminalId(1),
    };
    assert_eq!(rig.msg(&old.server, close, vec![]), Flow::Go);
    assert!(
        programs[0].hung_up(),
        "the old server does not own it again"
    );
}

/// No server can hand over (none said `ServerInfo`): the upgrade is over at once, and both the new server and
/// its starter hear so.
#[test]
fn a_takeover_with_no_server_to_hand_over_fails_at_once() {
    let mut rig = Rig::new();
    let (pid, _starter) = rig.start_server(1);
    let (accepted, _old) = rig.hello(2, Role::Server, pid);
    assert!(accepted);
    let new = rig.announced(3, "new");
    assert_eq!(rig.take_over(&new.server), Flow::Go);
    for told in [new.server.msgs(), new.starter.msgs()] {
        assert!(
            matches!(
                told.as_slice(),
                [FromKeeper::TakeOverDone { ok: false, .. }]
            ),
            "{told:?}"
        );
    }
}

#[test]
fn servers_lists_each_with_its_takeover_version() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "build-a");
    // A server that never said what it speaks (a build without the upgrade): version 0, no build.
    let (quiet, _starter) = rig.start_server(3);
    let (lister_ok, lister) = rig.hello(5, Role::Starter, 1);
    assert!(lister_ok);
    let _ = lister.received();
    assert_eq!(rig.msg(&lister, ToKeeper::ListServers, vec![]), Flow::Go);
    assert_eq!(
        lister.msgs(),
        [
            FromKeeper::Server {
                pid: old.pid,
                takeover_proto: 1,
                build: "build-a".into()
            },
            FromKeeper::Server {
                pid: quiet,
                takeover_proto: 0,
                build: String::new()
            },
            FromKeeper::ServersDone
        ]
    );
}

#[test]
fn end_signals_then_kills_and_closes_the_copy() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "old");
    let mut programs = [
        rig.register(&old.server, 1, 500),
        rig.register(&old.server, 2, 600),
    ];
    let new = rig.announced(3, "new");
    for id in [1, 2] {
        let end = ToKeeper::End {
            server: old.pid,
            terminal: TerminalId(id),
        };
        assert_eq!(rig.msg(&new.server, end, vec![]), Flow::Go);
    }
    assert_eq!(signals(), [Signal::Hup, Signal::Hup]);
    assert!(
        programs.iter().all(Program::hung_up),
        "a copy is still open"
    );
    assert_eq!(
        rig.msg(&old.starter, ToKeeper::List, vec![]),
        Flow::Go,
        "listed"
    );
    assert_eq!(old.starter.msgs(), [FromKeeper::Held { terminals: vec![] }]);

    // The second program ends on its hangup; the first ignores it and is killed after the wait, never before.
    programs[1].exit();
    assert_eq!(
        rig.later(KILL_WAIT.saturating_sub(Duration::from_millis(1))),
        Flow::Go
    );
    assert_eq!(signals(), [Signal::Hup, Signal::Hup], "killed early");
    assert_eq!(rig.later(Duration::from_millis(1)), Flow::Go);
    assert_eq!(signals(), [Signal::Hup, Signal::Hup, Signal::Kill]);

    // Another server's terminal, or one not held, is not ended.
    let _program = rig.register(&old.server, 3, 700);
    let end = ToKeeper::End {
        server: new.pid,
        terminal: TerminalId(3),
    };
    assert_eq!(rig.msg(&new.server, end, vec![]), Flow::Go);
    assert_eq!(signals().len(), 3);
}

/// An ending program not yet killed keeps the keeper: it exits only once the kill is done.
#[test]
fn the_keeper_stays_for_a_kill_due() {
    let mut rig = Rig::new();
    let (pid, starter) = rig.start_server(1);
    let (accepted, server) = rig.hello(2, Role::Server, pid);
    assert!(accepted);
    let _program = rig.register(&server, 1, 500);
    let end = ToKeeper::End {
        server: pid,
        terminal: TerminalId(1),
    };
    assert_eq!(rig.msg(&server, end, vec![]), Flow::Go);
    assert_eq!(
        rig.exit(pid, Some(2), ChildExit::Code(0)),
        Flow::Go,
        "exited before the kill"
    );
    assert_eq!(rig.gone(starter.conn), Flow::Go);
    assert_eq!(rig.later(KILL_WAIT), Flow::Exit);
    assert_eq!(signals(), [Signal::Hup, Signal::Kill]);
}

/// A program the keeper parents (its server crashed; a restarted server took it), ended by another server: once
/// reaped, its exit still reaches the server that owns the terminal.
#[test]
fn an_ended_orphans_exit_is_reported_to_its_owner() {
    let mut rig = Rig::new();
    let (pid, _starter) = rig.start_server(1);
    let (accepted, crashed) = rig.hello(2, Role::Server, pid);
    assert!(accepted);
    let _program = rig.register(&crashed, 1, 500);
    assert_eq!(rig.exit(pid, Some(2), ChildExit::Signal(9)), Flow::Go);
    let restarted = rig.procs.spawned()[1].0;
    let (accepted, owner) = rig.hello(3, Role::Server, restarted);
    assert!(accepted);
    assert_eq!(rig.msg(&owner, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    let _ = owner.received();

    let other = rig.announced(4, "newer");
    let end = ToKeeper::End {
        server: restarted,
        terminal: TerminalId(1),
    };
    assert_eq!(rig.msg(&other.server, end, vec![]), Flow::Go);
    assert_eq!(rig.reap(500, ChildExit::Signal(1)), Flow::Go);
    assert_eq!(
        owner.msgs(),
        [FromKeeper::Exited {
            terminal: TerminalId(1),
            code: None
        }]
    );
}
