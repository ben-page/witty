//! The old server's closes of terminals moved from it, while the new server owns them: nothing is let go unless the
//! upgrade fails (#674).

use super::ends::mid_upgrade;
use super::*;

const T3: TerminalId = TerminalId(3);

/// [`mid_upgrade`] once 11 has taken 10's terminals and 10 has closed `T1`, which is 11's and stays held.
fn closed_mid_upgrade() -> (Table<&'static str>, ServerId, ServerId) {
    let (mut t, s10, s11) = mid_upgrade();
    assert_eq!(t.take_terminals(s10, s11).len(), 2);
    assert_eq!(t.close(s10, T1), Some(Closed::Noted { taken_over: false }));
    assert_eq!(t.held(), vec![held(T1, 11, 100), held(T2, 11, 200)]);
    (t, s10, s11)
}

/// The end of a failed upgrade from `old` to `new` that let go of `closed` terminals the old server had closed.
fn failed(old: ServerId, new: ServerId, closed: usize) -> TakeoverEnd {
    TakeoverEnd {
        closed,
        ..ended(old, new)
    }
}

/// The new server reports the failure: the old one gets back only what it had not closed, so its later crash restarts
/// a server for that alone, and for nothing once it has closed that too.
#[test]
fn a_reported_failure_lets_go_of_what_the_old_server_closed() {
    let now = Instant::now();
    let (mut t, s10, s11) = closed_mid_upgrade();
    assert_eq!(t.end_takeover(false), Some(failed(s10, s11, 1)));
    assert_eq!(t.held(), vec![held(T2, 10, 200)]);
    assert_eq!(t.close(s10, T1), None, "let go already");
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed).decision,
        Decision::Wait,
        "10 runs"
    );
    assert_eq!(t.close(s10, T2), Some(Closed::Own("t2")));
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        Decision::Exit
    );
}

/// The new server exits without a word: the same.
#[test]
fn a_new_servers_exit_lets_go_of_what_the_old_server_closed() {
    let now = Instant::now();
    let (mut t, s10, s11) = closed_mid_upgrade();
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed),
        Exited {
            decision: Decision::Wait,
            let_go: None,
            failed: Some(failed(s10, s11, 1)),
        }
    );
    assert_eq!(t.held(), vec![held(T2, 10, 200)]);
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    assert_eq!(t.held(), vec![held(T2, 10, 200)]);
}

/// The old server closed a terminal, then handed over (code 4) or crashed, and the upgrade then fails: a server is
/// restarted for what it had not closed, and none when it had closed everything, though the programs have exited.
#[test]
fn what_the_old_server_closed_before_it_exited_restarts_nothing() {
    let now = Instant::now();
    for end in [ServerEnd::HandedOver, ServerEnd::Crashed] {
        let (mut t, s10, s11) = closed_mid_upgrade();
        assert_eq!(
            t.server_exited(s10, now, live, end).decision,
            Decision::Wait,
            "11 runs"
        );
        let exited = t.server_exited(s11, now, live, ServerEnd::Crashed);
        assert_eq!(exited.decision, restart(), "{end:?}");
        assert_eq!(exited.failed, Some(failed(s10, s11, 1)), "{end:?}");
        assert_eq!(t.held(), vec![held(T2, 11, 200)], "{end:?}");

        let (mut t, s10, s11) = closed_mid_upgrade();
        assert!(t.close(s10, T2).is_some());
        assert_eq!(
            t.server_exited(s10, now, live, end).decision,
            Decision::Wait,
            "11 runs"
        );
        let exited = t.server_exited(s11, now, |_| true, ServerEnd::Crashed);
        assert_eq!(exited.decision, Decision::Exit, "{end:?}");
        assert_eq!(exited.failed, Some(failed(s10, s11, 2)), "{end:?}");
        assert!(t.is_empty(), "{end:?}: no end is kept for a next server");
    }
}

/// An old server that stopped closed its terminals on the way out: each is let go once, whichever rule names it.
#[test]
fn a_stopped_old_servers_closes_are_counted_apart_from_the_rest() {
    let (mut t, s10, s11) = closed_mid_upgrade();
    assert_eq!(
        t.server_exited(s10, Instant::now(), live, ServerEnd::Clean)
            .decision,
        Decision::Wait,
        "11 runs"
    );
    assert_eq!(
        t.end_takeover(false),
        Some(TakeoverEnd {
            let_go: Some(1),
            ..failed(s10, s11, 1)
        })
    );
    assert_eq!(t.held(), vec![]);
}

/// The upgrade works: the new server keeps every terminal, and closes its own.
#[test]
fn an_upgrade_that_works_keeps_what_the_old_server_closed() {
    let (mut t, s10, s11) = closed_mid_upgrade();
    assert_eq!(t.end_takeover(true), Some(ended(s10, s11)));
    assert_eq!(t.held(), vec![held(T1, 11, 100), held(T2, 11, 200)]);
    assert_eq!(t.close(s10, T2), None, "the upgrade is over");
    assert_eq!(t.close(s11, T1), Some(Closed::TakenOver("t1")));
}

/// Only the upgrade's old server, and only what moved from it: any other close of another server's terminal is ignored,
/// and the terminal goes back as if nobody had closed it.
#[test]
fn a_close_by_a_stranger_or_of_a_terminal_that_never_moved_is_ignored() {
    let (mut t, s10, s11) = mid_upgrade();
    // It has the old server's pid, and is another server.
    let stranger = t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(stranger, T3, 300, "t3").is_ok());
    assert_eq!(t.close(s11, T1), None, "not moved yet");
    assert_eq!(t.take_terminals(s10, s11).len(), 2);
    assert_eq!(t.close(stranger, T1), None);
    assert_eq!(t.close(s10, T3), None, "the stranger's");
    let own = TerminalId(4);
    assert!(t.register(s11, own, 400, "t4").is_ok());
    assert_eq!(t.close(s10, own), None, "the new server's own");
    // The stranger crashes, and the new server takes its terminal over: it never was the old one's.
    let end = t.server_exited(stranger, Instant::now(), live, ServerEnd::Crashed);
    assert_eq!(end.decision, Decision::Wait, "others run");
    assert_eq!(t.take_orphans(s11), vec![(T3, 300, &"t3")]);
    assert_eq!(t.close(s10, T3), None, "the new server's, not moved");

    assert_eq!(t.end_takeover(false), Some(ended(s10, s11)));
    assert_eq!(
        t.held(),
        vec![
            held(T1, 10, 100),
            held(T2, 10, 200),
            held(T3, 11, 300),
            held(own, 11, 400)
        ]
    );
}

/// The new server closed a moved terminal and registered another under its id: that one is its own, so the old server's
/// close, whether it came before or after, ends nothing, and a failure leaves it with the new server.
#[test]
fn a_close_never_reaches_a_terminal_the_new_server_registered_under_a_moved_id() {
    for before in [true, false] {
        let (mut t, s10, s11) = mid_upgrade();
        assert_eq!(t.take_terminals(s10, s11).len(), 2);
        if before {
            assert_eq!(t.close(s10, T1), Some(Closed::Noted { taken_over: false }));
        }
        assert_eq!(t.close(s11, T1), Some(Closed::TakenOver("t1")));
        assert!(t.register(s11, T1, 101, "fresh").is_ok());
        if !before {
            assert_eq!(t.close(s10, T1), None);
        }
        assert_eq!(t.end_takeover(false), Some(ended(s10, s11)));
        assert_eq!(t.held(), vec![held(T1, 11, 101), held(T2, 10, 200)]);
    }
}

/// A terminal the old server had itself taken over (a late orphan it refused, say) is noted as such: its program is not
/// that server's child.
#[test]
fn a_noted_close_says_whether_the_old_server_had_taken_the_terminal_over() {
    let (mut t, s9) = started(9);
    let s10 = t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(s9, T1, 100, "t1").is_ok());
    let end = t.server_exited(s9, Instant::now(), live, ServerEnd::Crashed);
    assert_eq!(end.decision, Decision::Wait, "server 10 runs");
    assert_eq!(t.take_orphans(s10).len(), 1);
    let s11 = t.server_started(11, exe(), args(), env(), log());
    t.server_info(s10, 1, "old".into());
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    assert_eq!(t.take_terminals(s10, s11).len(), 1);

    assert_eq!(t.close(s10, T1), Some(Closed::Noted { taken_over: true }));

    assert_eq!(t.end_takeover(false), Some(failed(s10, s11, 1)));
    assert_eq!(t.held(), vec![]);
}
