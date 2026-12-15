//! The take of the orphans brings the terminals the keeper reports ended during the restart (#439); one reported
//! once the take has returned reaches nothing.

use std::os::fd::AsFd;
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use jetty_protocol::keeper::FromKeeper;
use jetty_server::EndedOrphan;

use super::*;

#[test]
fn take_orphans_returns_the_terminals_the_keeper_reports_ended() {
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
            terminal: wire(9),
            pid: 90,
        },
        &[master.as_fd(), pidfd.as_fd()],
    );
    fake.send(
        &FromKeeper::Ended {
            terminal: wire(6),
            code: Some(3),
        },
        &[],
    );
    fake.send(&FromKeeper::OrphansDone, &[]);
    let taken = taking.join().expect("take_orphans");
    assert!(taken.whole, "the keeper ended the list");
    assert_eq!(
        taken.orphans.iter().map(|o| o.id).collect::<Vec<_>>(),
        [t(9)]
    );
    assert_eq!(
        taken.ended,
        [EndedOrphan {
            id: t(6),
            code: Some(3)
        }]
    );
}

/// An `Ended` once the take has returned (its list was not whole) is only logged: nothing is handed to the router,
/// nothing is closed in the keeper, and nothing is left for a take.
#[test]
fn an_ended_terminal_after_the_take_reaches_nothing_and_closes_nothing() {
    let (link, mut fake, _lost, handed, _dir) = linked_handing();
    let taken = link.take_orphans_by(Instant::now());
    assert!(!taken.whole, "no OrphansDone");
    assert!(taken.ended.is_empty(), "{:?}", taken.ended);
    assert_eq!(fake.recv_plain(), ToKeeper::TakeOrphans);

    fake.send(
        &FromKeeper::Ended {
            terminal: wire(6),
            code: Some(3),
        },
        &[],
    );
    // The reader handles in order: once it has this answer, it has handled the `Ended`.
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
    assert!(link.orphans.is_empty(), "left in the take's channel");
    // Nothing closed: the next thing the keeper hears is this close.
    link.close(t(1));
    assert_eq!(fake.recv_plain(), ToKeeper::Close { terminal: wire(1) });
}
