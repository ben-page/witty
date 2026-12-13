//! The link against a fake keeper: a real packet socket whose other end the test plays.

use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;
use std::thread;

use crossbeam_channel::unbounded;
use jetty_platform::{SeqListener, recv_with_fds, send_with_fds, seq_listen_at, wait_readable};
use jetty_protocol::keeper::{FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, decode, encode};

use super::*;

/// Bounds every wait, so a hang fails instead of stalling.
const LIVENESS: Duration = Duration::from_secs(10);

fn t(n: u64) -> TerminalId {
    TerminalId::from(n)
}

fn wire(n: u64) -> jetty_protocol::TerminalId {
    jetty_protocol::TerminalId(n)
}

/// The keeper's end of the connection.
struct Fake {
    stream: SeqStream,
    buf: Vec<u8>,
}

impl Fake {
    /// The next message from the server and its descriptors; `None` once the server has closed.
    fn recv(&mut self) -> Option<(ToKeeper, Vec<OwnedFd>)> {
        assert!(
            wait_readable(&self.stream, Some(LIVENESS)).expect("wait"),
            "the server sent nothing"
        );
        let (n, fds) = recv_with_fds(&self.stream, &mut self.buf, 2).expect("receive");
        if n == 0 && fds.is_empty() {
            return None;
        }
        Some((decode(&self.buf[..n]).expect("decode"), fds))
    }

    /// The next message, which must carry no descriptors.
    fn recv_plain(&mut self) -> ToKeeper {
        let (msg, fds) = self.recv().expect("a message");
        assert!(fds.is_empty(), "{msg:?} carried descriptors");
        msg
    }

    fn send(&self, msg: &FromKeeper, fds: &[BorrowedFd<'_>]) {
        send_with_fds(&self.stream, &encode(msg).expect("encode"), fds).expect("send");
    }
}

/// A listener for a fake keeper in a fresh folder, and its path.
fn listener() -> (SeqListener, PathBuf, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("keeper.sock");
    (seq_listen_at(&path).expect("listen"), path, dir)
}

/// A link to a fake keeper that welcomed it, the fake, and what `lost` reports.
fn linked() -> (KeeperLink, Fake, Receiver<()>, tempfile::TempDir) {
    linked_at(KEEPER_PROTO, |_, _| {})
}

/// A link to a fake keeper that welcomed it in version `proto`, handing each `HandoffRequested` to `handoff`; the
/// fake, and what `lost` reports.
fn linked_at(
    proto: u32,
    handoff: impl Fn(Vec<u8>, OwnedFd) + Send + Sync + 'static,
) -> (KeeperLink, Fake, Receiver<()>, tempfile::TempDir) {
    linked_with(proto, handoff, |_| {})
}

/// [`linked_at`], handing each answer to a `List` to `older`.
fn linked_with(
    proto: u32,
    handoff: impl Fn(Vec<u8>, OwnedFd) + Send + Sync + 'static,
    older: impl Fn(Vec<OlderTerminal>) + Send + Sync + 'static,
) -> (KeeperLink, Fake, Receiver<()>, tempfile::TempDir) {
    let (listener, path, dir) = listener();
    let keeper = thread::spawn(move || {
        let mut fake = Fake {
            stream: listener.accept().expect("accept"),
            buf: vec![0; KEEPER_MAX_PACKET],
        };
        assert_eq!(
            fake.recv_plain(),
            ToKeeper::Hello {
                proto: KEEPER_PROTO,
                role: Role::Server
            }
        );
        fake.send(&FromKeeper::Welcome { proto }, &[]);
        fake
    });
    let (lost_tx, lost) = unbounded();
    let link = connect(
        &path,
        move || {
            let _ = lost_tx.send(());
        },
        handoff,
        older,
    )
    .expect("connect");
    (link, keeper.join().expect("the fake keeper"), lost, dir)
}

/// The server says what upgrades it takes part in (`ServerInfo`) when the router tells the link, not as it connects:
/// the router knows whether it can hand itself over. One that cannot says takeover protocol 0, so a newer window
/// offers Restart Now… for it.
#[test]
fn a_server_says_whether_it_can_hand_over_when_told() {
    let (link, mut fake, _lost, _dir) = linked();
    link.close(t(1));
    assert_eq!(
        fake.recv_plain(),
        ToKeeper::Close { terminal: wire(1) },
        "nothing said as it connected"
    );
    let build = env!("CARGO_PKG_VERSION").to_owned();
    for (can, takeover_proto) in [(false, 0), (true, TAKEOVER_PROTO)] {
        link.can_hand_over(can);
        assert_eq!(
            fake.recv_plain(),
            ToKeeper::ServerInfo {
                takeover_proto,
                build: build.clone(),
            },
            "can hand over: {can}"
        );
    }
}

/// A keeper of version 1 has no `ServerInfo`: the server does not send it.
#[test]
fn a_server_says_nothing_of_upgrades_to_a_keeper_without_them() {
    let (link, mut fake, _lost, _dir) = linked_at(1, |_, _| {});
    link.can_hand_over(true);
    link.close(t(1));
    assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(1) });
}

/// The keeper's `HandoffRequested` reaches the router with the newer client's path and this server's end of the
/// channel, which talks to the other end.
#[test]
fn a_handoff_request_is_handed_on_with_its_channel() {
    let (got_tx, got) = unbounded();
    let (_link, fake, _lost, _dir) = linked_at(KEEPER_PROTO, move |client, channel| {
        let _ = got_tx.send((client, channel));
    });
    let (ours, theirs) = jetty_platform::seq_pair().expect("pair");
    let ours = OwnedFd::from(ours);
    fake.send(
        &FromKeeper::HandoffRequested {
            client: b"/opt/new/jetty".to_vec(),
        },
        &[ours.as_fd()],
    );
    let (client, channel) = got.recv_timeout(LIVENESS).expect("handed on");
    assert_eq!(client, b"/opt/new/jetty");
    let channel = SeqStream::from(channel);
    send_with_fds(&theirs, b"hi", &[]).expect("send");
    let mut buf = [0u8; 8];
    let (n, _) = recv_with_fds(&channel, &mut buf, 0).expect("receive");
    assert_eq!(&buf[..n], b"hi");
}

/// A pipe as two owned descriptors, and a second copy of its read end to read what reaches it.
fn pipe() -> (OwnedFd, OwnedFd, std::io::PipeReader) {
    let (r, w) = std::io::pipe().expect("pipe");
    let copy = r.try_clone().expect("copy");
    (OwnedFd::from(r), OwnedFd::from(w), copy)
}

#[test]
fn registers_and_closes_reach_the_keeper_in_order_with_their_descriptors() {
    let (link, mut fake, _lost, _dir) = linked();
    let (r, w, mut reads) = pipe();
    link.register(t(3), 42, (r, w));
    link.close(t(3));

    let (msg, fds) = fake.recv().expect("the register");
    assert_eq!(
        msg,
        ToKeeper::Register {
            terminal: wire(3),
            pid: 42
        }
    );
    // The very descriptors: what is written to the second reaches the pipe.
    let [_, writer]: [OwnedFd; 2] = fds.try_into().expect("two descriptors");
    std::fs::File::from(writer).write_all(b"x").expect("write");
    let mut got = [0u8; 1];
    reads.read_exact(&mut got).expect("read");
    assert_eq!(&got, b"x");
    assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(3) });
}

#[test]
fn take_orphans_returns_each_orphan_and_its_exit_code_follows() {
    let (link, mut fake, _lost, _dir) = linked();
    let link = Arc::new(link);
    let taking = {
        let link = Arc::clone(&link);
        thread::spawn(move || link.take_orphans())
    };
    assert_eq!(fake.recv_plain(), ToKeeper::TakeOrphans);
    let (master, pidfd, _) = pipe();
    fake.send(
        &FromKeeper::Orphan {
            terminal: wire(5),
            pid: 77,
        },
        &[master.as_fd(), pidfd.as_fd()],
    );
    fake.send(&FromKeeper::OrphansDone, &[]);
    let orphans = taking.join().expect("take_orphans");
    assert_eq!(orphans.len(), 1);
    let orphan = &orphans[0];
    assert_eq!((orphan.id, orphan.pid), (t(5), 77));

    fake.send(
        &FromKeeper::Exited {
            terminal: wire(5),
            code: Some(3),
        },
        &[],
    );
    assert_eq!(orphan.exit.recv_timeout(LIVENESS), Ok(Some(3)));
}

/// Without the keeper's `OrphansDone`, `take_orphans` returns what came by its wait. No timing window: the orphan
/// is read before the wait starts, and the wait has already run out when it does.
#[test]
fn take_orphans_returns_what_came_by_its_wait() {
    let (link, mut fake, _lost, _dir) = linked();
    let (master, pidfd, _) = pipe();
    fake.send(
        &FromKeeper::Orphan {
            terminal: wire(9),
            pid: 90,
        },
        &[master.as_fd(), pidfd.as_fd()],
    );
    let deadline = Instant::now() + LIVENESS;
    while link.orphans.is_empty() {
        assert!(Instant::now() < deadline, "the orphan was never read");
        thread::sleep(Duration::from_millis(5));
    }
    // No `OrphansDone`.
    let orphans = link.take_orphans_by(Instant::now());
    assert_eq!(orphans.iter().map(|o| o.id).collect::<Vec<_>>(), [t(9)]);
    assert_eq!(fake.recv_plain(), ToKeeper::TakeOrphans);
}

#[test]
fn an_orphan_that_comes_after_the_take_is_closed() {
    let (link, mut fake, _lost, _dir) = linked();
    let link = Arc::new(link);
    let taking = {
        let link = Arc::clone(&link);
        thread::spawn(move || link.take_orphans_by(Instant::now()))
    };
    assert_eq!(fake.recv_plain(), ToKeeper::TakeOrphans);
    assert!(taking.join().expect("take_orphans").is_empty());

    let (master, pidfd, mut reads) = pipe();
    fake.send(
        &FromKeeper::Orphan {
            terminal: wire(9),
            pid: 90,
        },
        &[master.as_fd(), pidfd.as_fd()],
    );
    drop((master, pidfd));
    assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(9) });
    // Every copy of the pipe's write end (the stand-in pidfd) is closed: the link let go of its own.
    assert_eq!(reads.read(&mut [0u8; 1]).expect("read"), 0);
}

#[test]
fn a_keeper_that_goes_is_reported_once_and_the_link_then_does_nothing() {
    let (link, fake, lost, _dir) = linked();
    let link = Arc::new(link);
    // An orphan taken before the keeper goes.
    let taking = {
        let link = Arc::clone(&link);
        thread::spawn(move || link.take_orphans())
    };
    let mut fake = fake;
    assert_eq!(fake.recv_plain(), ToKeeper::TakeOrphans);
    let (master, pidfd, _) = pipe();
    fake.send(
        &FromKeeper::Orphan {
            terminal: wire(2),
            pid: 20,
        },
        &[master.as_fd(), pidfd.as_fd()],
    );
    fake.send(&FromKeeper::OrphansDone, &[]);
    let orphans = taking.join().expect("take_orphans");

    drop(fake);
    assert_eq!(lost.recv_timeout(LIVENESS), Ok(()), "the loss reported");
    // Its exit code can no longer come.
    assert!(orphans[0].exit.recv_timeout(LIVENESS).is_err());
    let (r, w, _) = pipe();
    link.register(t(4), 40, (r, w));
    link.close(t(4));
    let started = Instant::now();
    assert!(link.take_orphans().is_empty());
    assert!(started.elapsed() < ORPHANS_WAIT, "it waited for nobody");
    assert!(!link.finish(FINISH_WAIT), "nobody handled anything");
    assert!(
        lost.recv_timeout(Duration::from_millis(200)).is_err(),
        "reported twice"
    );
}

#[test]
fn finish_returns_once_the_keeper_has_handled_what_was_sent_and_its_end_is_no_loss() {
    let (link, mut fake, lost, _dir) = linked();
    let link = Arc::new(link);
    link.close(t(1));
    let finishing = {
        let link = Arc::clone(&link);
        thread::spawn(move || link.finish(LIVENESS))
    };
    assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(1) });
    // The keeper answers in order, so its answer to the `List` sent last means the close was handled.
    assert_eq!(fake.recv_plain(), ToKeeper::List);
    fake.send(&FromKeeper::Held { terminals: vec![] }, &[]);
    assert!(
        finishing.join().expect("finish"),
        "it did not see the answer"
    );

    // A keeper that goes while the server stops (logout) is not news for windows that are closing.
    drop(fake);
    assert!(lost.recv_timeout(Duration::from_millis(300)).is_err());
}

/// A packet the link cannot read (a newer keeper's message, say) is skipped: the link goes on, and the keeper is
/// not reported gone.
#[test]
fn a_packet_the_link_cannot_read_is_skipped() {
    let (link, mut fake, lost, _dir) = linked();
    let link = Arc::new(link);
    let finishing = {
        let link = Arc::clone(&link);
        thread::spawn(move || link.finish(LIVENESS))
    };
    assert_eq!(fake.recv_plain(), ToKeeper::List);
    send_with_fds(&fake.stream, &[0x7f, 0x01], &[]).expect("send");
    // `OrphansDone` carrying a descriptor it should not.
    let (r, _w, _) = pipe();
    fake.send(&FromKeeper::OrphansDone, &[r.as_fd()]);
    fake.send(&FromKeeper::Held { terminals: vec![] }, &[]);
    assert!(
        finishing.join().expect("finish"),
        "the answer after the packet skipped was not seen"
    );
    assert!(
        lost.recv_timeout(Duration::from_millis(300)).is_err(),
        "reported lost"
    );
}

/// A send that fails ends the link: it is reported lost once and shut down (the keeper reads its end), and every
/// call then does nothing. It never lives on half-dead, dropping each close unsent.
#[test]
fn a_failed_send_reports_the_link_lost_once_and_ends_it() {
    let (link, mut fake, lost, _dir) = linked();
    // The keeper's end takes nothing more: the link's next send fails, while it could still read.
    fake.stream
        .shutdown(std::net::Shutdown::Read)
        .expect("shutdown");
    link.close(t(1));
    assert_eq!(lost.recv_timeout(LIVENESS), Ok(()), "the loss reported");
    assert!(fake.recv().is_none(), "the link was not shut down");
    link.close(t(2));
    let started = Instant::now();
    assert!(link.take_orphans().is_empty());
    assert!(started.elapsed() < ORPHANS_WAIT, "it waited for nobody");
    assert!(
        lost.recv_timeout(Duration::from_millis(200)).is_err(),
        "reported twice"
    );
}

#[test]
fn a_keeper_that_refuses_is_not_connected() {
    let (listener, path, _dir) = listener();
    let keeper = thread::spawn(move || {
        let mut fake = Fake {
            stream: listener.accept().expect("accept"),
            buf: vec![0; KEEPER_MAX_PACKET],
        };
        let _ = fake.recv_plain();
        fake.send(&FromKeeper::Refused { keeper_proto: 99 }, &[]);
        fake
    });
    let err = connect(&path, || {}, |_, _| {}, |_| {})
        .err()
        .expect("refused");
    assert!(format!("{err:#}").contains("99"), "{err:#}");
    drop(keeper.join());

    let missing = path.with_file_name("none.sock");
    assert!(connect(&missing, || {}, |_, _| {}, |_| {}).is_err());
}

/// An upgrade's new server asks to take over: the keeper's `HandoffChannel` comes back with the old server's pid and
/// this server's end of the channel; `Busy` and a refusal (`TakeOverDone`, no server to take over from) come back as
/// such.
#[test]
fn take_over_returns_the_keepers_answer() {
    let (link, mut fake, _lost, _dir) = linked();
    let link = Arc::new(link);
    let asking = {
        let link = Arc::clone(&link);
        thread::spawn(move || link.take_over(b"/opt/new/jetty".to_vec(), LIVENESS))
    };
    assert_eq!(
        fake.recv_plain(),
        ToKeeper::TakeOver {
            client: b"/opt/new/jetty".to_vec()
        }
    );
    let (ours, theirs) = jetty_platform::seq_pair().expect("pair");
    let ours = OwnedFd::from(ours);
    fake.send(&FromKeeper::HandoffChannel { old: 4321 }, &[ours.as_fd()]);
    let TakeOverAnswer::Channel { old, channel } = asking.join().expect("take_over") else {
        panic!("no channel");
    };
    assert_eq!(old, 4321);
    let channel = SeqStream::from(channel);
    send_with_fds(&theirs, b"hi", &[]).expect("send");
    let mut buf = [0u8; 2];
    assert_eq!(recv_with_fds(&channel, &mut buf, 1).expect("recv").0, 2);

    for (answer, busy) in [
        (FromKeeper::Busy, true),
        (
            FromKeeper::TakeOverDone {
                ok: false,
                text: "no running server can hand its terminals over".into(),
            },
            false,
        ),
    ] {
        let asking = {
            let link = Arc::clone(&link);
            thread::spawn(move || link.take_over(Vec::new(), LIVENESS))
        };
        let _ask = fake.recv_plain();
        fake.send(&answer, &[]);
        match (asking.join().expect("take_over"), busy) {
            (TakeOverAnswer::Busy, true) => {}
            (TakeOverAnswer::Refused(text), false) => assert!(text.contains("no running server")),
            (other, _) => panic!("{other:?} for {}", answer.name()),
        }
    }
}

/// A keeper that does not answer `TakeOver` in time, or of a version without upgrades, takes nothing over.
#[test]
fn take_over_without_an_answer_is_refused() {
    let (link, mut fake, _lost, _dir) = linked();
    match link.take_over(Vec::new(), Duration::ZERO) {
        TakeOverAnswer::Refused(_) => {}
        other => panic!("{other:?}"),
    }
    let _ask = fake.recv_plain();
    let (old, _fake, _lost, _dir) = linked_at(1, |_, _| {});
    match old.take_over(Vec::new(), LIVENESS) {
        TakeOverAnswer::Refused(text) => assert!(text.contains("upgrade"), "{text}"),
        other => panic!("{other:?}"),
    }
}

/// `take_terminals` asks for the old server's terminals by its pid and returns each, its exit code following as an
/// orphan's does; the end of the upgrade is reported as `TakeOverResult`.
#[test]
fn take_terminals_returns_the_old_servers_terminals_and_the_result_follows() {
    let (link, mut fake, _lost, _dir) = linked();
    let link = Arc::new(link);
    let taking = {
        let link = Arc::clone(&link);
        thread::spawn(move || link.take_terminals(4321))
    };
    assert_eq!(fake.recv_plain(), ToKeeper::TakeTerminals { from: 4321 });
    let (master, pidfd, _) = pipe();
    fake.send(
        &FromKeeper::Orphan {
            terminal: wire(5),
            pid: 77,
        },
        &[master.as_fd(), pidfd.as_fd()],
    );
    fake.send(&FromKeeper::OrphansDone, &[]);
    let terminals = taking
        .join()
        .expect("take_terminals")
        .expect("a whole list");
    assert_eq!(terminals.len(), 1);
    assert_eq!((terminals[0].id, terminals[0].pid), (t(5), 77));
    fake.send(
        &FromKeeper::Exited {
            terminal: wire(5),
            code: Some(0),
        },
        &[],
    );
    assert_eq!(terminals[0].exit.recv_timeout(LIVENESS), Ok(Some(0)));

    link.takeover_result(true, "took over");
    assert_eq!(
        fake.recv_plain(),
        ToKeeper::TakeOverResult {
            ok: true,
            text: "took over".into()
        }
    );
}

/// Without the keeper's `OrphansDone` by its wait, the upgrade's list of terminals is incomplete (the upgrade then
/// aborts), and a terminal that comes after it is left with the keeper, not closed: the keeper gives it back to the
/// older server. A keeper that is gone gives no whole list either.
#[test]
fn take_terminals_without_the_end_of_the_list_is_incomplete() {
    let (link, mut fake, lost, _dir) = linked();
    let (master, pidfd, _) = pipe();
    fake.send(
        &FromKeeper::Orphan {
            terminal: wire(9),
            pid: 90,
        },
        &[master.as_fd(), pidfd.as_fd()],
    );
    let deadline = Instant::now() + LIVENESS;
    while link.orphans.is_empty() {
        assert!(Instant::now() < deadline, "the orphan was never read");
        thread::sleep(Duration::from_millis(5));
    }
    // No `OrphansDone`.
    let taken = link.take_terminals_by(4321, Instant::now());
    assert!(
        matches!(&taken, Err(TakeIncomplete(why)) if why.contains("in time")),
        "{taken:?}"
    );
    assert_eq!(fake.recv_plain(), ToKeeper::TakeTerminals { from: 4321 });

    // A late one is not closed: the next thing the keeper hears is this close.
    fake.send(
        &FromKeeper::Orphan {
            terminal: wire(10),
            pid: 100,
        },
        &[master.as_fd(), pidfd.as_fd()],
    );
    fake.send(&FromKeeper::OrphansDone, &[]);
    // The reader handles in order: once it has this answer, it has handled the late one.
    fake.send(
        &FromKeeper::Held {
            terminals: Vec::new(),
        },
        &[],
    );
    link.handled
        .recv_timeout(LIVENESS)
        .expect("the reader got that far");
    link.close(t(1));
    assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(1) });

    drop(fake);
    lost.recv_timeout(LIVENESS).expect("the keeper's loss");
    assert!(matches!(link.take_terminals(4321), Err(TakeIncomplete(_))));
}

/// Process `pid`'s command line as `/proc` gives it, its arguments joined by spaces.
fn command_line_of(pid: u32) -> String {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).expect("cmdline");
    String::from_utf8_lossy(raw.strip_suffix(&[0]).unwrap_or(&raw)).replace('\0', " ")
}

/// The keeper's answer to a `List` reaches the router as the terminals of every other server, each with its
/// program's command line (a program already gone is named by its pid); this server's own are left out. Ending one
/// sends the keeper `End` with the server and terminal it named.
#[test]
fn the_keepers_list_reaches_the_router_as_the_older_terminals() {
    let (got_tx, got) = unbounded();
    let (link, mut fake, _lost, _dir) = linked_with(
        KEEPER_PROTO,
        |_, _| {},
        move |older| {
            let _ = got_tx.send(older);
        },
    );
    link.list_older();
    assert_eq!(fake.recv_plain(), ToKeeper::List);
    let me = std::process::id();
    let gone = u32::MAX;
    let held = |terminal, server, pid| jetty_protocol::keeper::HeldTerminal {
        terminal: wire(terminal),
        server,
        pid,
    };
    fake.send(
        &FromKeeper::Held {
            terminals: vec![held(1, me, me), held(7, 900, me), held(8, 900, gone)],
        },
        &[],
    );
    let older = got.recv_timeout(LIVENESS).expect("the answer handed on");
    assert_eq!(
        older,
        [
            OlderTerminal {
                server: 900,
                terminal: t(7),
                pid: me,
                command: command_line_of(me),
            },
            OlderTerminal {
                server: 900,
                terminal: t(8),
                pid: gone,
                command: format!("process {gone}"),
            },
        ]
    );

    link.end_older(900, t(7));
    assert_eq!(
        fake.recv_plain(),
        ToKeeper::End {
            server: 900,
            terminal: wire(7)
        }
    );
}

/// `finish` waits for the answer to its own `List`, not one the Overview asked for earlier: the keeper answers in
/// order, so only the last answer says the last closes were handled.
#[test]
fn finish_waits_for_the_answer_to_its_own_list() {
    let (got_tx, got) = unbounded();
    let (link, mut fake, _lost, _dir) = linked_with(
        KEEPER_PROTO,
        |_, _| {},
        move |older| {
            let _ = got_tx.send(older);
        },
    );
    link.list_older();
    assert_eq!(fake.recv_plain(), ToKeeper::List);
    fake.send(&FromKeeper::Held { terminals: vec![] }, &[]);
    got.recv_timeout(LIVENESS).expect("the earlier answer read");

    let link = Arc::new(link);
    link.close(t(1));
    let finishing = {
        let link = Arc::clone(&link);
        thread::spawn(move || link.finish(LIVENESS))
    };
    assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(1) });
    assert_eq!(fake.recv_plain(), ToKeeper::List);
    // The keeper goes before it answers this one: nothing confirmed the close.
    drop(fake);
    assert!(
        !finishing.join().expect("finish"),
        "finish took the earlier answer for its own"
    );
}
