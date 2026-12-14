//! The link against a fake keeper: a real packet socket whose other end the test plays.

use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;
use std::thread;

use crossbeam_channel::unbounded;
use jetty_platform::{SeqListener, recv_with_fds, send_with_fds, seq_listen_at, wait_readable};
use jetty_protocol::keeper::{FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, decode, encode};

use super::*;

mod take;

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
        |_, _| {},
        move |orphan| {
            let _ = handed_tx.send(orphan);
        },
    );
    (link, fake, lost, handed, dir)
}

/// Like [`linked_at`], handing each orphan that comes after the take to `late`.
fn linked_with(
    proto: u32,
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
    let link = connect(
        &path,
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
    assert!(orphans[0].exit.recv_timeout(LIVENESS).is_err());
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
