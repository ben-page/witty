//! The link against a fake keeper: a real packet socket whose other end the test plays.

use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;
use std::thread;

use crossbeam_channel::unbounded;
use witty_platform::{SeqListener, recv_with_fds, send_with_fds, seq_listen_at, wait_readable};
use witty_protocol::keeper::{FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, decode, encode};

use witty_server::testing::keeper as contract;

use super::*;

mod ended;
mod take;

/// Bounds every wait, so a hang fails instead of stalling.
const LIVENESS: Duration = Duration::from_secs(10);

fn t(n: u64) -> TerminalId {
    TerminalId::from(n)
}

fn wire(n: u64) -> witty_protocol::TerminalId {
    witty_protocol::TerminalId(n)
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
    linked_with(proto, QUEUE_CAP, handoff, |_| {})
}

/// A link to a fake keeper that welcomed it, the fake, what `lost` reports, and the orphans it hands the router
/// after the take.
fn linked_handing() -> (
    KeeperLink,
    Fake,
    Receiver<()>,
    Receiver<Orphan>,
    tempfile::TempDir,
) {
    let (handed_tx, handed) = unbounded();
    let (link, fake, lost, dir) = linked_with(
        KEEPER_PROTO,
        QUEUE_CAP,
        |_, _| {},
        move |orphan| {
            let _ = handed_tx.send(orphan);
        },
    );
    (link, fake, lost, handed, dir)
}

/// Like [`linked_at`], its backlog capped at `cap`, handing each orphan that comes after the take to `late`.
fn linked_with(
    proto: u32,
    cap: usize,
    handoff: impl Fn(Vec<u8>, OwnedFd) + Send + Sync + 'static,
    late: impl Fn(Orphan) + Send + Sync + 'static,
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
    let link = connect_capped(
        &path,
        cap,
        move || {
            let _ = lost_tx.send(());
        },
        handoff,
        late,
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
    let (ours, theirs) = witty_platform::seq_pair().expect("pair");
    let ours = OwnedFd::from(ours);
    fake.send(
        &FromKeeper::HandoffRequested {
            client: b"/opt/new/witty".to_vec(),
        },
        &[ours.as_fd()],
    );
    let (client, channel) = got.recv_timeout(LIVENESS).expect("handed on");
    assert_eq!(client, b"/opt/new/witty");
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
fn keeper_contract_before_and_after_link_loss() {
    let (link, mut fake, lost, _dir) = linked();
    assert!(link.keeps());
    contract::registration(&link, || {
        assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(2) });
        let (msg, fds) = fake.recv().expect("register");
        assert_eq!(
            msg,
            ToKeeper::Register {
                terminal: wire(3),
                pid: 42
            }
        );
        let [r, w] = fds.try_into().expect("two copies");
        Some((r, w))
    });
    assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(3) });

    drop(fake);
    lost.recv_timeout(LIVENESS).expect("the keeper's loss");
    contract::startup(&link, false, false, &[], &[]);
    contract::registration(&link, || None);
    contract::refused_upgrade(&link);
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
    let orphans = taking.join().expect("take_orphans").orphans;

    drop(fake);
    assert_eq!(lost.recv_timeout(LIVENESS), Ok(()), "the loss reported");
    // Its exit code can no longer come.
    assert_eq!(
        orphans[0].exit.recv_timeout(LIVENESS),
        Err(crossbeam_channel::RecvTimeoutError::Disconnected)
    );
    let (r, w, _) = pipe();
    link.register(t(4), 40, (r, w));
    link.close(t(4));
    let started = Instant::now();
    assert!(link.take_orphans().orphans.is_empty());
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
    assert!(link.take_orphans().orphans.is_empty());
    assert!(started.elapsed() < ORPHANS_WAIT, "it waited for nobody");
    assert!(
        lost.recv_timeout(Duration::from_millis(200)).is_err(),
        "reported twice"
    );
}

/// A register with nothing waiting is in the keeper's socket before `register` returns: a `SIGKILL` right after it
/// loses nothing, since a packet the kernel has taken outlives its sender.
#[test]
fn a_register_with_nothing_queued_is_sent_before_it_returns() {
    let (link, mut fake, _lost, _dir) = linked();
    let (r, w, _) = pipe();
    link.register(t(5), 50, (r, w));
    assert_eq!(link.queue.backlog(), 0, "it was left to the writer");
    let (msg, fds) = fake.recv().expect("the register");
    assert_eq!(
        msg,
        ToKeeper::Register {
            terminal: wire(5),
            pid: 50
        }
    );
    assert_eq!(fds.len(), 2);
}

/// Closes, each to its own terminal id from 100 up, until one waits in the link's backlog (the fake reads nothing);
/// how many were called.
fn fill(link: &KeeperLink) -> u64 {
    // The socket's buffer is finite: a keeper that reads nothing fills it long before this bound.
    for n in 0..100_000 {
        link.close(t(100 + n));
        if link.queue.backlog() > 0 {
            return n + 1;
        }
    }
    panic!("100000 closes and none waited");
}

/// A message sent while others wait goes behind them, never past them: a `Close` that overtook its `Register` would
/// leave the keeper holding a dead terminal's master.
#[test]
fn queued_messages_keep_their_order_behind_a_backlog() {
    // Queued behind the first that waited, while the writer reaches its send and waits there.
    const BEHIND: u64 = 500;
    let (link, mut fake, _lost, _dir) = linked();
    let mut closes = fill(&link);
    for _ in 0..BEHIND {
        link.close(t(100 + closes));
        closes += 1;
    }
    // One read makes room in the socket while the writer still waits (Linux wakes a waiting sender only once most of
    // the buffer is free): a send that skipped the backlog would get in ahead of all of it.
    assert_eq!(
        fake.recv_plain(),
        ToKeeper::Close {
            terminal: wire(100)
        }
    );
    let (r, w, _) = pipe();
    link.register(t(9), 90, (r, w));
    link.close(t(9));

    for n in 1..closes {
        assert_eq!(
            fake.recv_plain(),
            ToKeeper::Close {
                terminal: wire(100 + n)
            }
        );
    }
    let (msg, fds) = fake.recv().expect("the register");
    assert_eq!(
        msg,
        ToKeeper::Register {
            terminal: wire(9),
            pid: 90
        }
    );
    assert_eq!(fds.len(), 2);
    assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(9) });
}

/// A keeper that stops reading ends the link once the backlog reaches its cap, as a failed send does: reported once,
/// the connection shut down, later calls sending nothing.
#[test]
fn a_keeper_that_stops_reading_is_lost_past_the_cap() {
    const CAP: usize = 8;
    let (link, mut fake, lost, _dir) = linked_with(KEEPER_PROTO, CAP, |_, _| {}, |_| {});
    let closes = fill(&link);
    // The backlog holds one; `CAP - 1` more fill it, and the next finds it full.
    for n in 0..CAP as u64 {
        link.close(t(100 + closes + n));
    }
    assert_eq!(lost.recv_timeout(LIVENESS), Ok(()), "the loss reported");
    let (r, w, mut reads) = pipe();
    link.register(t(9), 90, (r, w));
    link.close(t(9));
    // The refused register's descriptors were dropped: with its only write end closed, the pipe reads end-of-file.
    let (eof_tx, eof) = crossbeam_channel::bounded(1);
    thread::spawn(move || {
        let mut rest = Vec::new();
        let _ = eof_tx.send(reads.read_to_end(&mut rest).map(|_| rest));
    });
    assert_eq!(
        eof.recv_timeout(LIVENESS)
            .expect("end-of-file: a write end is still open")
            .expect("read"),
        b"",
        "the refused register's pipe"
    );

    // What the kernel took before the end is read, then end-of-file: nothing queued, nothing called later.
    let mut read = 0;
    while let Some((msg, _)) = fake.recv() {
        assert_eq!(
            msg,
            ToKeeper::Close {
                terminal: wire(100 + read)
            }
        );
        read += 1;
    }
    assert_eq!(read, closes - 1, "the sends the kernel took, and no more");
    assert!(
        lost.recv_timeout(Duration::from_millis(200)).is_err(),
        "reported twice"
    );
}

/// A panic exit waits until the kernel has taken what the link holds, not for the keeper to handle it.
#[test]
fn flush_waits_for_the_backlog_to_be_written() {
    let (link, mut fake, _lost, _dir) = linked();
    assert!(
        link.flush(Duration::ZERO),
        "nothing waited, so nothing to write"
    );
    let closes = fill(&link);
    assert!(!link.flush(Duration::ZERO), "a backlog and no time");
    thread::scope(|s| {
        let flushed = s.spawn(|| link.flush(LIVENESS));
        for _ in 0..closes {
            assert!(fake.recv().is_some());
        }
        assert!(
            flushed.join().expect("the flush"),
            "the backlog was written"
        );
    });
    assert_eq!(link.queue.backlog(), 0);
}

/// A lost link's backlog never empties: the flush says so at once, not after its whole wait.
#[test]
fn flush_on_a_lost_link_returns_false_without_waiting() {
    const CAP: usize = 8;
    let (link, _fake, lost, _dir) = linked_with(KEEPER_PROTO, CAP, |_, _| {}, |_| {});
    let closes = fill(&link);
    for n in 0..CAP as u64 {
        link.close(t(100 + closes + n));
    }
    assert_eq!(lost.recv_timeout(LIVENESS), Ok(()), "the loss reported");
    let started = Instant::now();
    assert!(!link.flush(LIVENESS));
    assert!(started.elapsed() < LIVENESS / 2, "it waited out its time");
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

/// `finish` waits for the answer to its own `List`, not an earlier one: the keeper answers in
/// order, so only the last answer says the last closes were handled.
#[test]
fn finish_waits_for_the_answer_to_its_own_list() {
    let (link, mut fake, _lost, _dir) = linked();
    let _ = link.ask_list();
    assert_eq!(fake.recv_plain(), ToKeeper::List);
    fake.send(&FromKeeper::Held { terminals: vec![] }, &[]);
    link.handled
        .recv_timeout(LIVENESS)
        .expect("the earlier answer read");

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

/// What was logged at `warn` or above while `f` ran on this thread.
fn warnings(f: impl FnOnce()) -> String {
    #[derive(Clone, Default)]
    struct Buf(Arc<Mutex<Vec<u8>>>);
    impl Write for Buf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("log").extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let buf = Buf::default();
    let sink = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_ansi(false)
        .with_writer(move || sink.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, f);
    let log = buf.0.lock().expect("log").clone();
    String::from_utf8(log).expect("utf-8")
}

/// A server exiting with its terminals left to the keeper says when the link's backlog was not all written (here the
/// link was lost with a backlog), and says nothing when it was.
#[test]
fn a_flush_before_the_exit_warns_when_the_backlog_is_not_written() {
    const CAP: usize = 8;
    let (link, _fake, _lost, _dir) = linked();
    assert_eq!(warnings(|| link.flush_before_exit()), "", "nothing waited");

    let (link, _fake, lost, _dir) = linked_with(KEEPER_PROTO, CAP, |_, _| {}, |_| {});
    let closes = fill(&link);
    for n in 0..CAP as u64 {
        link.close(t(100 + closes + n));
    }
    assert_eq!(lost.recv_timeout(LIVENESS), Ok(()), "the loss reported");
    let log = warnings(|| link.flush_before_exit());
    assert!(
        log.contains("the keeper link's backlog was not all written"),
        "{log}"
    );
}
