//! Upgrades: the keeper pairs a new server with the old one, moves the terminals, and tells the starter how it
//! ended; and `End`, `ListServers`.
//!
//! The file stays whole: every test runs an upgrade on the same rig (`Started`, `announced`, `paired`), and the two
//! tests that do not (`End`, `ListServers`) are too few to stand apart.

use super::*;
use jetty_platform::{SeqStream, recv_with_fds, send_with_fds};
use jetty_protocol::keeper::SERVER_HANDED_OVER;

/// A server started by its own starter and connected, which said `ServerInfo` with `build`.
pub(super) struct Started {
    pub(super) pid: u32,
    pub(super) starter: Peer,
    pub(super) server: Peer,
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
pub(super) fn paired(rig: &mut Rig) -> (Started, Started, [Program; 2]) {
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

/// A new server that hangs after `TakeOver` would hold the upgrade open, every later one answered `Busy`, until it
/// exited. At `TAKEOVER_BOUND` the upgrade fails: the old server keeps everything, the starter hears it failed, and
/// the new server is killed; its exit is then that of any failed new server.
#[test]
fn a_takeover_past_its_bound_fails_and_the_new_server_is_killed() {
    let mut rig = Rig::new();
    let (old, new, _programs) = paired(&mut rig);
    let take = ToKeeper::TakeTerminals { from: old.pid };
    assert_eq!(rig.msg(&new.server, take, vec![]), Flow::Go);
    assert_eq!(new.server.received().len(), 3);
    assert_eq!(
        rig.keeper.next_takeover_deadline(),
        Some(rig.now + TAKEOVER_BOUND),
        "the main loop wakes at the bound"
    );

    assert_eq!(
        rig.later(TAKEOVER_BOUND.saturating_sub(Duration::from_millis(1))),
        Flow::Go
    );
    assert!(new.starter.msgs().is_empty(), "ended before the bound");
    assert!(rig.procs.killed().is_empty(), "killed before the bound");

    assert_eq!(rig.later(Duration::from_millis(1)), Flow::Go);
    let told = new.starter.msgs();
    assert!(
        matches!(
            told.as_slice(),
            [FromKeeper::TakeOverDone { ok: false, .. }]
        ),
        "{told:?}"
    );
    assert_eq!(rig.procs.killed(), [new.pid]);
    assert_eq!(rig.keeper.next_takeover_deadline(), None);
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

    // Before the killed server is reaped, the next upgrade pairs.
    let third = rig.announced(5, "newer");
    assert_eq!(rig.take_over(&third.server), Flow::Go);
    assert_eq!(
        third.server.msgs(),
        [FromKeeper::HandoffChannel { old: old.pid }]
    );
    // The killed server's exit is told to its starter once, restarts nothing and leaves the next upgrade running.
    assert_eq!(rig.exit(new.pid, Some(4), ChildExit::Signal(9)), Flow::Go);
    assert_eq!(
        new.starter.msgs(),
        [FromKeeper::ServerExited { code: None }]
    );
    assert_eq!(rig.procs.spawned().len(), 3, "restarted a server");
    assert_eq!(rig.keeper.table.takeover(), Some((old.pid, third.pid)));
    let told = third.starter.msgs();
    assert!(told.is_empty(), "{told:?}");
}

/// The new server's `TakeOver` repeated is not another upgrade: neither it nor its starter is told `Busy`, which the
/// starter would report as another upgrade in progress, and the upgrade goes on as paired, its bound unchanged.
#[test]
fn a_repeated_take_over_from_the_upgrades_new_server_is_ignored() {
    let mut rig = Rig::new();
    let (old, new, _programs) = paired(&mut rig);
    let deadline = rig.keeper.next_takeover_deadline();
    assert!(deadline.is_some());
    rig.now += Duration::from_secs(1);
    assert_eq!(rig.take_over(&new.server), Flow::Go);
    let told = new.server.msgs();
    assert!(told.is_empty(), "{told:?}");
    let told = new.starter.msgs();
    assert!(told.is_empty(), "{told:?}");
    assert!(
        old.server.msgs().is_empty(),
        "the old server was asked twice"
    );
    assert_eq!(rig.keeper.table.takeover(), Some((old.pid, new.pid)));
    assert_eq!(
        rig.keeper.next_takeover_deadline(),
        deadline,
        "the bound restarted"
    );
}

/// After an upgrade that never began (`old` was not paired after all), both servers are as before: listed with their
/// takeover versions, and either may still be paired. `old` exits, holding nothing (its connection `old_conn`, if
/// still open, ends with it); a third server's `TakeOver` then pairs with `new`, which a retired server never is.
fn retired_nobody(rig: &mut Rig, old: &Started, new: &Started, old_conn: Option<u64>) {
    let (accepted, lister) = rig.hello(9, Role::Starter, 1);
    assert!(accepted);
    let _ = lister.received();
    assert_eq!(rig.msg(&lister, ToKeeper::ListServers, vec![]), Flow::Go);
    assert_eq!(
        lister.msgs(),
        [
            FromKeeper::Server {
                pid: old.pid,
                takeover_proto: 1,
                build: "old".into()
            },
            FromKeeper::Server {
                pid: new.pid,
                takeover_proto: 1,
                build: "new".into()
            },
            FromKeeper::ServersDone
        ]
    );
    assert_eq!(rig.keeper.table.takeover(), None);
    assert_eq!(rig.keeper.next_takeover_deadline(), None);

    assert_eq!(rig.exit(old.pid, old_conn, ChildExit::Code(0)), Flow::Go);
    let third = rig.announced(11, "newer");
    assert_eq!(rig.take_over(&third.server), Flow::Go);
    assert_eq!(
        third.server.msgs(),
        [FromKeeper::HandoffChannel { old: new.pid }],
        "the server that asked first was retired"
    );
}

/// The old server can hand over but has no connection to be asked on: the upgrade is cancelled, not failed, and
/// retires nobody.
#[test]
fn an_old_server_not_connected_cancels_the_takeover_and_retires_nobody() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "old");
    assert_eq!(rig.gone(old.server.conn), Flow::Go);
    let new = rig.announced(3, "new");
    assert_eq!(rig.take_over(&new.server), Flow::Go);
    for told in [new.server.msgs(), new.starter.msgs()] {
        assert!(
            matches!(
                told.as_slice(),
                [FromKeeper::TakeOverDone { ok: false, text }] if text.contains("not connected")
            ),
            "{told:?}"
        );
    }
    retired_nobody(&mut rig, &old, &new, None);
}

/// No socketpair for the upgrade (the keeper is out of descriptors, say): the upgrade is cancelled, not failed, and
/// retires nobody.
#[test]
fn no_channel_for_the_upgrade_cancels_it_and_retires_nobody() {
    let mut rig = Rig::new();
    rig.keeper.pair = || Err(io::Error::from_raw_os_error(24));
    let old = rig.announced(1, "old");
    let new = rig.announced(3, "new");
    assert_eq!(rig.take_over(&new.server), Flow::Go);
    for told in [new.server.msgs(), new.starter.msgs()] {
        assert!(
            matches!(
                told.as_slice(),
                [FromKeeper::TakeOverDone { ok: false, text }] if text.starts_with("no channel for the upgrade")
            ),
            "{told:?}"
        );
    }
    assert!(old.server.msgs().is_empty(), "the old server was asked");
    rig.keeper.pair = jetty_platform::seq_pair;
    retired_nobody(&mut rig, &old, &new, Some(old.server.conn));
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
    assert!(programs[0].held(), "the keeper still holds its copy");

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
        programs[0].held(),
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
        programs.iter().all(super::Program::held),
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
    let handed_over = ChildExit::Code(SERVER_HANDED_OVER);
    assert_eq!(rig.exit(old.pid, Some(2), handed_over), Flow::Go);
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

/// `End` is retired: an older build's server may still send it, and the keeper changes nothing for it.
#[test]
fn a_retired_end_changes_nothing() {
    let mut rig = Rig::new();
    let old = rig.announced(1, "old");
    let program = rig.register(&old.server, 1, 500);
    for server in [old.pid, old.pid + 1] {
        let end = ToKeeper::End {
            server,
            terminal: TerminalId(1),
        };
        assert_eq!(rig.msg(&old.server, end, vec![]), Flow::Go);
    }
    assert!(program.held(), "no hangup");
    assert_eq!(rig.later(Duration::from_secs(60)), Flow::Go, "no kill");
    assert_eq!(rig.msg(&old.starter, ToKeeper::List, vec![]), Flow::Go);
    assert_eq!(
        old.starter.msgs(),
        [FromKeeper::Held {
            terminals: vec![jetty_protocol::keeper::HeldTerminal {
                terminal: TerminalId(1),
                server: old.pid,
                pid: 500
            }]
        }]
    );
}
