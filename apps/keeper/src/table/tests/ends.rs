//! How a server's exit ends: a clean exit lets go of what its server still held (#429), and an orphan's exit with no
//! running owner is kept for the next server (#439).

use super::*;

/// Servers 10 (the old one) and 11 (the new one) in an upgrade, both announced, 10 holding `T1` and `T2`.
pub(super) fn mid_upgrade() -> (Table<&'static str>, ServerId, ServerId) {
    let (mut t, s10) = started(10);
    let s11 = t.server_started(11, exe(), args(), env(), log());
    t.server_info(s10, 1, "old".into());
    t.server_info(s11, 1, "new".into());
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert!(t.register(s10, T2, 200, "t2").is_ok());
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    (t, s10, s11)
}

/// Server 10 held `T1` (program 100) and crashed; it was restarted, and server 11 runs but has taken nothing yet. The
/// table, and server 11.
fn crashed_and_restarted() -> (Table<&'static str>, ServerId) {
    let now = Instant::now();
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    let s11 = t.server_started(11, exe(), args(), env(), log());
    (t, s11)
}

/// A server that exits with code 0 meant to: it is not restarted, and what it still held is let go (each program
/// gets its hangup), since no server will ask for it.
#[test]
fn a_clean_exit_lets_go_of_what_its_server_still_held() {
    let now = Instant::now();
    let h = Rc::new(());
    let mut t = Table::new();
    let s10 = t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(s10, T1, 100, Rc::clone(&h)).is_ok());
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Clean),
        Exited {
            decision: Decision::Exit,
            let_go: Some(1),
            failed: None,
        }
    );
    assert_eq!(t.held(), vec![]);
    assert_eq!(Rc::strong_count(&h), 1, "still held");
    assert!(t.is_empty());

    // The old server of an upgrade exits cleanly mid-upgrade: its terminals are the new one's now, and none is let go.
    let (mut t, s10, _s11) = mid_upgrade();
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Clean),
        Exited {
            decision: Decision::Wait,
            let_go: Some(0),
            failed: None,
        }
    );
    assert_eq!(t.held(), vec![held(T1, 11, 100), held(T2, 11, 200)]);

    // Another dead server's orphans are not the clean server's: they stay held for the next server.
    let (mut t, s10) = started(10);
    let s11 = t.server_started(11, exe(), args(), env(), log());
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert!(t.register(s11, T2, 200, "t2").is_ok());
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        Decision::Wait,
        "11 runs"
    );
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Clean).decision,
        Decision::Wait
    );
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);

    // Exits kept for the next server are no reason to restart a server that exited cleanly.
    let (mut t, s11) = crashed_and_restarted();
    assert_eq!(t.orphan_exited(100, Some(4)), OrphanExit::Kept(T1));
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Clean).decision,
        Decision::Wait
    );
    assert_eq!(t.take_ended(), vec![(T1, Some(4))]);

    // A crash still restarts the server for its terminals.
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed),
        Exited {
            decision: restart(),
            let_go: None,
            failed: None,
        }
    );
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);
}

/// An orphan that exits before any server took it over is no terminal for the next server, but its exit is kept
/// for it, told once.
#[test]
fn an_orphan_exit_before_takeover_is_kept_for_the_next_server() {
    let now = Instant::now();
    let (mut t, s11) = crashed_and_restarted();
    assert_eq!(t.orphan_exited(100, Some(4)), OrphanExit::Kept(T1));
    assert_eq!(t.held(), vec![]);
    assert!(!t.is_empty(), "an exit is kept");
    assert_eq!(t.take_orphans(s11), vec![]);
    assert_eq!(t.take_ended(), vec![(T1, Some(4))]);
    assert_eq!(t.take_ended(), vec![], "told once");

    // Only the last `MAX_ENDED` are kept: the 65th drops the first.
    let (mut t, s10) = started(10);
    let count = u64::try_from(MAX_ENDED).unwrap() + 1;
    for i in 1..=count {
        let pid = 100 + u32::try_from(i).unwrap();
        assert!(t.register(s10, TerminalId(i), pid, "t").is_ok());
    }
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    for i in 1..=count {
        let pid = 100 + u32::try_from(i).unwrap();
        let code = i32::try_from(i).unwrap();
        assert_eq!(
            t.orphan_exited(pid, Some(code)),
            OrphanExit::Kept(TerminalId(i))
        );
    }
    let ended = t.take_ended();
    assert_eq!(ended.len(), MAX_ENDED);
    assert_eq!(
        ended.first(),
        Some(&(TerminalId(2), Some(2))),
        "the oldest dropped"
    );
    assert_eq!(
        ended.last(),
        Some(&(TerminalId(count), Some(i32::try_from(count).unwrap())))
    );

    // An orphan a server's exit drops as already ended is kept with no code, and its crash restarts the server.
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T1, 100, "dead").is_ok());
    assert_eq!(
        t.server_exited(s10, now, |h| *h == "dead", ServerEnd::Crashed)
            .decision,
        restart()
    );
    assert_eq!(t.held(), vec![]);
    assert_eq!(t.take_ended(), vec![(T1, None)]);

    // `SIGTERM` with no server: nothing will take the kept exits either; they are forgotten and the table is empty.
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    assert_eq!(t.orphan_exited(100, Some(4)), OrphanExit::Kept(T1));
    assert!(!t.is_empty());
    t.stop_restarts();
    assert_eq!(t.release_if_stopped(), 0, "no terminal was held");
    assert!(t.is_empty());
    assert_eq!(t.take_ended(), vec![]);

    // A crash whose only terminal had already ended still restarts the server: the next one is told the exit.
    let (mut t, s11) = crashed_and_restarted();
    assert_eq!(t.orphan_exited(100, Some(4)), OrphanExit::Kept(T1));
    assert_eq!(t.held(), vec![]);
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    assert_eq!(t.take_ended(), vec![(T1, Some(4))]);
}

/// Servers 10 and 11 after an upgrade that failed once 11 had taken 10's terminals: they are 10's again, and 11 has
/// exited. The table, and server 10.
fn given_back() -> (Table<&'static str>, ServerId) {
    let (mut t, s10, s11) = mid_upgrade();
    assert_eq!(t.take_terminals(s10, s11).len(), 2);
    assert_eq!(t.end_takeover(false), Some(ended(s10, s11)));
    assert_eq!(
        t.server_exited(s11, Instant::now(), live, ServerEnd::Crashed)
            .decision,
        Decision::Wait,
        "10 runs"
    );
    (t, s10)
}

/// An upgrade that fails after its old server handed over gives the terminals back to it. Its exit says it handed over,
/// not that it closed them, so it is restarted for them.
#[test]
fn a_handed_over_server_given_its_terminals_back_is_restarted_for_them() {
    let (mut t, s10) = given_back();
    assert_eq!(
        t.server_exited(s10, Instant::now(), live, ServerEnd::HandedOver),
        Exited {
            decision: restart(),
            let_go: None,
            failed: None,
        }
    );
    assert_eq!(t.held(), vec![held(T1, 10, 100), held(T2, 10, 200)]);
}

/// A server that stopped meant to, whatever happened to it before: one that a failed upgrade gave its terminals back
/// to, and that served on, lets go of them as any other does.
#[test]
fn a_clean_exit_after_a_failed_upgrade_lets_go_of_what_it_got_back() {
    let (mut t, s10) = given_back();
    assert_eq!(
        t.server_exited(s10, Instant::now(), live, ServerEnd::Clean),
        Exited {
            decision: Decision::Exit,
            let_go: Some(2),
            failed: None,
        }
    );
    assert!(t.is_empty());
}

/// A handover is no reason to restart by itself: the old server of an upgrade owns nothing once it handed over.
#[test]
fn a_handed_over_server_that_owns_nothing_is_not_restarted() {
    let now = Instant::now();
    let waits = Exited {
        decision: Decision::Wait,
        let_go: None,
        failed: None,
    };
    let moved = vec![held(T1, 11, 100), held(T2, 11, 200)];
    // It exits after the new server said it took over.
    let (mut t, s10, s11) = mid_upgrade();
    assert_eq!(t.take_terminals(s10, s11).len(), 2);
    assert_eq!(t.end_takeover(true), Some(ended(s10, s11)));
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::HandedOver),
        waits
    );
    assert_eq!(t.held(), moved);

    // It exits before: the upgrade is still in progress.
    let (mut t, s10, s11) = mid_upgrade();
    assert_eq!(t.take_terminals(s10, s11).len(), 2);
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::HandedOver),
        waits
    );
    assert_eq!(t.held(), moved);

    // No other server runs, and nothing is held.
    let (mut t, s10) = started(10);
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::HandedOver),
        Exited {
            decision: Decision::Exit,
            let_go: None,
            failed: None,
        }
    );
}

/// A failed upgrade that moved nothing gave nothing back: the old server's clean exit still lets go.
#[test]
fn a_clean_exit_after_an_upgrade_that_moved_nothing_lets_go() {
    let now = Instant::now();
    let (mut t, s10, s11) = mid_upgrade();
    assert_eq!(t.end_takeover(false), Some(ended(s10, s11)));
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed).decision,
        Decision::Wait
    );
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Clean),
        Exited {
            decision: Decision::Exit,
            let_go: Some(2),
            failed: None,
        }
    );
    assert!(t.is_empty());
}

/// [`mid_upgrade`] once 11 has taken 10's terminals and 10 has exited as `end`: they are 11's, and the upgrade goes on.
/// The table, and servers 10 and 11.
fn old_exited_mid_upgrade(end: ServerEnd) -> (Table<&'static str>, ServerId, ServerId) {
    let (mut t, s10, s11) = mid_upgrade();
    assert_eq!(t.take_terminals(s10, s11).len(), 2);
    assert_eq!(
        t.server_exited(s10, Instant::now(), live, end).decision,
        Decision::Wait,
        "11 runs"
    );
    assert_eq!(t.held(), vec![held(T1, 11, 100), held(T2, 11, 200)]);
    assert_eq!(t.takeover(), Some((s10, s11)), "11 still reports");
    (t, s10, s11)
}

/// A stop in the middle of an upgrade ends the old server's programs, though the keeper lists them as the new one's by
/// then. When the new server says the upgrade failed, they are let go, and its own exit restarts nothing (#669).
#[test]
fn a_failure_reported_after_the_old_server_stopped_lets_its_terminals_go() {
    let (mut t, s10, s11) = old_exited_mid_upgrade(ServerEnd::Clean);
    let failed = TakeoverEnd {
        let_go: Some(2),
        ..ended(s10, s11)
    };
    assert_eq!(t.end_takeover(false), Some(failed));
    assert_eq!(t.held(), vec![]);
    assert_eq!(
        t.orphan_exited(100, Some(0)),
        OrphanExit::Unknown,
        "the exit of a program let go is nobody's"
    );
    assert_eq!(
        t.server_exited(s11, Instant::now(), live, ServerEnd::Crashed)
            .decision,
        Decision::Exit
    );
    assert!(t.is_empty());
}

/// The same when the new server exits without a word, whether or not it had taken the terminals yet, and whether or not
/// their programs have exited: no end is kept for a next server either.
#[test]
fn a_new_server_exiting_after_the_old_one_stopped_is_not_restarted_for_its_terminals() {
    let now = Instant::now();
    for exited in [false, true] {
        let (mut t, s10, s11) = old_exited_mid_upgrade(ServerEnd::Clean);
        assert_eq!(
            t.server_exited(s11, now, |_| exited, ServerEnd::Crashed),
            Exited {
                decision: Decision::Exit,
                let_go: None,
                failed: Some(TakeoverEnd {
                    let_go: Some(2),
                    ..ended(s10, s11)
                }),
            }
        );
        assert!(t.is_empty());
    }

    let (mut t, s10, s11) = mid_upgrade();
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Clean).decision,
        Decision::Wait
    );
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed).decision,
        Decision::Exit
    );
    assert!(t.is_empty());
}

/// The two exits in the other order come to the same: the terminals go back to the old server, whose stop lets them go.
#[test]
fn an_old_server_stopping_after_the_new_one_exited_lets_its_terminals_go() {
    let now = Instant::now();
    let (mut t, s10, s11) = mid_upgrade();
    assert_eq!(t.take_terminals(s10, s11).len(), 2);
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed).decision,
        Decision::Wait,
        "10 runs"
    );
    let exited = t.server_exited(s10, now, live, ServerEnd::Clean);
    assert_eq!(exited.decision, Decision::Exit);
    assert_eq!(exited.let_go, Some(2));
    assert!(t.is_empty());
}

/// Only what came from the old server goes: a terminal the new server registered is its own, one under an id it took
/// over and closed included, and it is restarted for them.
#[test]
fn a_failed_upgrade_lets_go_of_no_terminal_the_new_server_registered() {
    let (mut t, s10, s11) = old_exited_mid_upgrade(ServerEnd::Clean);
    assert_eq!(t.close(s11, T1), Some(Closed::TakenOver("t1")));
    assert!(t.register(s11, T1, 101, "fresh").is_ok());
    assert!(t.register(s11, TerminalId(3), 300, "t3").is_ok());
    let exited = t.server_exited(s11, Instant::now(), live, ServerEnd::Crashed);
    assert_eq!(exited.decision, restart());
    assert_eq!(
        exited.failed,
        Some(TakeoverEnd {
            let_go: Some(1),
            ..ended(s10, s11)
        })
    );
    assert_eq!(
        t.held(),
        vec![held(T1, 11, 101), held(TerminalId(3), 11, 300)]
    );
}

/// An old server that handed over, or crashed, did not mean to end its programs: after a failed upgrade they stay with
/// the new server, and a server is started for them when it exits.
#[test]
fn a_failure_after_the_old_server_handed_over_or_crashed_keeps_its_terminals() {
    for end in [ServerEnd::HandedOver, ServerEnd::Crashed] {
        for reported in [false, true] {
            let (mut t, s10, s11) = old_exited_mid_upgrade(end);
            if reported {
                assert_eq!(t.end_takeover(false), Some(ended(s10, s11)));
            }
            assert_eq!(
                t.server_exited(s11, Instant::now(), live, ServerEnd::Crashed)
                    .decision,
                restart(),
                "{end:?}, reported: {reported}"
            );
            assert_eq!(t.held(), vec![held(T1, 11, 100), held(T2, 11, 200)]);
        }
    }
}

/// An older build's server exits 0 once it has handed over, so a clean exit ends nothing by itself: an upgrade that then
/// works leaves the terminals with the new server, which is restarted for them as for its own.
#[test]
fn an_upgrade_that_works_after_the_old_server_exited_cleanly_keeps_its_terminals() {
    let (mut t, s10, s11) = old_exited_mid_upgrade(ServerEnd::Clean);
    assert_eq!(t.end_takeover(true), Some(ended(s10, s11)));
    assert_eq!(t.held(), vec![held(T1, 11, 100), held(T2, 11, 200)]);
    assert_eq!(
        t.server_exited(s11, Instant::now(), live, ServerEnd::Crashed)
            .decision,
        restart()
    );
}
