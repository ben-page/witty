//! The link's takes against a fake keeper: orphans, and the old server's terminals in an upgrade.

use std::os::fd::AsFd;
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use jetty_protocol::keeper::FromKeeper;

use super::*;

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
    let taken = taking.join().expect("take_orphans");
    assert!(taken.whole, "the keeper ended the list");
    let orphans = taken.orphans;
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
    let taken = link.take_orphans_by(Instant::now());
    assert!(
        !taken.whole,
        "no OrphansDone: the list is not known to be whole"
    );
    assert_eq!(
        taken.orphans.iter().map(|o| o.id).collect::<Vec<_>>(),
        [t(9)]
    );
    assert_eq!(fake.recv_plain(), ToKeeper::TakeOrphans);
}

/// An orphan that comes after the take (the keeper's list was not whole) is handed to the router, which takes it
/// over (#438): nothing is closed in the keeper, and its exit code still reaches it.
#[test]
fn an_orphan_that_comes_after_the_take_is_handed_to_the_router() {
    let (link, mut fake, _lost, handed, _dir) = linked_handing();
    let link = Arc::new(link);
    let taking = {
        let link = Arc::clone(&link);
        thread::spawn(move || link.take_orphans_by(Instant::now()))
    };
    assert_eq!(fake.recv_plain(), ToKeeper::TakeOrphans);
    assert!(taking.join().expect("take_orphans").orphans.is_empty());

    let (master, pidfd, _) = pipe();
    fake.send(
        &FromKeeper::Orphan {
            terminal: wire(9),
            pid: 90,
        },
        &[master.as_fd(), pidfd.as_fd()],
    );
    let orphan = handed.recv_timeout(LIVENESS).expect("handed to the router");
    assert_eq!((orphan.id, orphan.pid), (t(9), 90));

    // Not closed: the reader handles in order, so once it has this answer it has handled the orphan, and the next
    // thing the keeper hears is this close.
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

    fake.send(
        &FromKeeper::Exited {
            terminal: wire(9),
            code: Some(4),
        },
        &[],
    );
    assert_eq!(orphan.exit.recv_timeout(LIVENESS), Ok(Some(4)));
}

/// After an upgrade's whole take of the older server's terminals, an orphan that comes is closed in the keeper: nothing
/// will take it over, so its program gets its hangup instead of running unseen. It is not handed to the router.
#[test]
fn after_a_whole_take_of_terminals_a_late_orphan_is_closed() {
    let (link, mut fake, _lost, handed, _dir) = linked_handing();
    let link = Arc::new(link);
    let taking = {
        let link = Arc::clone(&link);
        thread::spawn(move || link.take_terminals_by(4321, Instant::now() + LIVENESS))
    };
    assert_eq!(fake.recv_plain(), ToKeeper::TakeTerminals { from: 4321 });
    fake.send(&FromKeeper::OrphansDone, &[]);
    let taken = taking.join().expect("take_terminals");
    assert!(taken.is_ok_and(|t| t.is_empty()), "a whole, empty list");

    let (master, pidfd, mut reads) = pipe();
    fake.send(
        &FromKeeper::Orphan {
            terminal: wire(10),
            pid: 100,
        },
        &[master.as_fd(), pidfd.as_fd()],
    );
    drop((master, pidfd));
    assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(10) });
    // Every copy of the pipe's write end (the stand-in pidfd) is closed: the link let go of its own.
    assert_eq!(reads.read(&mut [0u8; 1]).expect("read"), 0);
    assert!(handed.try_recv().is_err(), "handed to the router");
}

/// After an incomplete take of an upgrade's terminals, an orphan that comes is still only dropped here, never handed
/// to the router: the upgrade aborts, and the keeper gives it back to the older server.
#[test]
fn after_an_incomplete_take_of_terminals_a_late_orphan_is_only_dropped() {
    let (link, mut fake, _lost, handed, _dir) = linked_handing();
    let taken = link.take_terminals_by(4321, Instant::now());
    assert!(matches!(taken, Err(TakeIncomplete(_))), "{taken:?}");
    assert_eq!(fake.recv_plain(), ToKeeper::TakeTerminals { from: 4321 });

    let (master, pidfd, mut reads) = pipe();
    fake.send(
        &FromKeeper::Orphan {
            terminal: wire(10),
            pid: 100,
        },
        &[master.as_fd(), pidfd.as_fd()],
    );
    drop((master, pidfd));
    fake.send(
        &FromKeeper::Held {
            terminals: Vec::new(),
        },
        &[],
    );
    link.handled
        .recv_timeout(LIVENESS)
        .expect("the reader got that far");
    assert!(handed.try_recv().is_err(), "handed to the router");
    link.close(t(1));
    assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(1) });
    // Every copy of the pipe's write end (the stand-in pidfd) is closed: the link let go of its own.
    assert_eq!(reads.read(&mut [0u8; 1]).expect("read"), 0);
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
