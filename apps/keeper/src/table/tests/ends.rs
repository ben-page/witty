//! How a server's exit ends: a clean exit lets go of what its server still held (#429), and an orphan's exit with no
//! running owner is kept for the next server (#439).

use super::*;

/// Servers 10 (the old one) and 11 (the new one) in an upgrade, both announced, 10 holding `T1` and `T2`.
fn mid_upgrade() -> Table<&'static str> {
    let mut t = started(10);
    t.server_started(11, exe(), args(), env(), log());
    t.server_info(10, 1, "old".into());
    t.server_info(11, 1, "new".into());
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert!(t.register(10, T2, 200, "t2").is_ok());
    assert_eq!(t.begin_takeover(11), Ok(10));
    t
}

/// Server 10 held `T1` (program 100) and crashed; it was restarted, and server 11 runs but has taken nothing yet.
fn crashed_and_restarted() -> Table<&'static str> {
    let now = Instant::now();
    let mut t = started(10);
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert_eq!(
        t.server_exited(10, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    t.server_started(11, exe(), args(), env(), log());
    t
}

/// A server that exits with code 0 meant to: it is not restarted, and what it still held is let go (each program
/// gets its hangup), since no server will ask for it.
#[test]
fn a_clean_exit_lets_go_of_what_its_server_still_held() {
    let now = Instant::now();
    let h = Rc::new(());
    let mut t = Table::new();
    t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(10, T1, 100, Rc::clone(&h)).is_ok());
    assert_eq!(
        t.server_exited(10, now, live, ServerEnd::Clean),
        Exited {
            decision: Decision::Exit,
            let_go: Some(1)
        }
    );
    assert_eq!(t.held(), vec![]);
    assert_eq!(Rc::strong_count(&h), 1, "still held");
    assert!(t.is_empty());

    // The old server of an upgrade exits cleanly mid-upgrade: its terminals are the new one's now, and none is let go.
    let mut t = mid_upgrade();
    assert_eq!(
        t.server_exited(10, now, live, ServerEnd::Clean),
        Exited {
            decision: Decision::Wait,
            let_go: Some(0)
        }
    );
    assert_eq!(t.held(), vec![held(T1, 11, 100), held(T2, 11, 200)]);

    // Another dead server's orphans are not the clean server's: they stay held for the next server.
    let mut t = started(10);
    t.server_started(11, exe(), args(), env(), log());
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert!(t.register(11, T2, 200, "t2").is_ok());
    assert_eq!(
        t.server_exited(10, now, live, ServerEnd::Crashed).decision,
        Decision::Wait,
        "11 runs"
    );
    assert_eq!(
        t.server_exited(11, now, live, ServerEnd::Clean).decision,
        Decision::Wait
    );
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);

    // Exits kept for the next server are no reason to restart a server that exited cleanly.
    let mut t = crashed_and_restarted();
    assert_eq!(t.orphan_exited(100, Some(4)), OrphanExit::Kept(T1));
    assert_eq!(
        t.server_exited(11, now, live, ServerEnd::Clean).decision,
        Decision::Wait
    );
    assert_eq!(t.take_ended(), vec![(T1, Some(4))]);

    // A crash still restarts the server for its terminals.
    let mut t = started(10);
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert_eq!(
        t.server_exited(10, now, live, ServerEnd::Crashed),
        Exited {
            decision: restart(),
            let_go: None
        }
    );
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);
}

/// An orphan that exits before any server took it over is no terminal for the next server, but its exit is kept
/// for it, told once.
#[test]
fn an_orphan_exit_before_takeover_is_kept_for_the_next_server() {
    let now = Instant::now();
    let mut t = crashed_and_restarted();
    assert_eq!(t.orphan_exited(100, Some(4)), OrphanExit::Kept(T1));
    assert_eq!(t.held(), vec![]);
    assert!(!t.is_empty(), "an exit is kept");
    assert_eq!(t.take_orphans(11), vec![]);
    assert_eq!(t.take_ended(), vec![(T1, Some(4))]);
    assert_eq!(t.take_ended(), vec![], "told once");

    // Only the last `MAX_ENDED` are kept: the 65th drops the first.
    let mut t = started(10);
    let count = u64::try_from(MAX_ENDED).unwrap() + 1;
    for i in 1..=count {
        let pid = 100 + u32::try_from(i).unwrap();
        assert!(t.register(10, TerminalId(i), pid, "t").is_ok());
    }
    assert_eq!(
        t.server_exited(10, now, live, ServerEnd::Crashed).decision,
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
    let mut t = started(10);
    assert!(t.register(10, T1, 100, "dead").is_ok());
    assert_eq!(
        t.server_exited(10, now, |h| *h == "dead", ServerEnd::Crashed)
            .decision,
        restart()
    );
    assert_eq!(t.held(), vec![]);
    assert_eq!(t.take_ended(), vec![(T1, None)]);

    // `SIGTERM` with no server: nothing will take the kept exits either; they are forgotten and the table is empty.
    let mut t = started(10);
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert_eq!(
        t.server_exited(10, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    assert_eq!(t.orphan_exited(100, Some(4)), OrphanExit::Kept(T1));
    assert!(!t.is_empty());
    t.stop_restarts();
    assert_eq!(t.release_if_stopped(), 0, "no terminal was held");
    assert!(t.is_empty());
    assert_eq!(t.take_ended(), vec![]);

    // A crash whose only terminal had already ended still restarts the server: the next one is told the exit.
    let mut t = crashed_and_restarted();
    assert_eq!(t.orphan_exited(100, Some(4)), OrphanExit::Kept(T1));
    assert_eq!(t.held(), vec![]);
    assert_eq!(
        t.server_exited(11, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    assert_eq!(t.take_ended(), vec![(T1, Some(4))]);
}

/// An upgrade that fails after its new server took the old one's terminals gives them back to the old one, which may
/// have handed over already and exits 0 (`HandedOver`): its 0 does not mean it closed them, so it ends as a crash,
/// restarted for them.
#[test]
fn a_clean_exit_after_a_failed_upgrade_gave_terminals_back_is_a_crash() {
    let now = Instant::now();
    let mut t = mid_upgrade();
    assert_eq!(t.take_terminals(10, 11).len(), 2);
    assert_eq!(t.end_takeover(false), Some((10, 11)));
    assert_eq!(
        t.server_exited(11, now, live, ServerEnd::Crashed).decision,
        Decision::Wait,
        "10 runs"
    );
    assert_eq!(
        t.server_exited(10, now, live, ServerEnd::Clean),
        Exited {
            decision: restart(),
            let_go: None
        }
    );
    assert_eq!(t.held(), vec![held(T1, 10, 100), held(T2, 10, 200)]);
}

/// A failed upgrade that moved nothing gave nothing back: the old server's clean exit still lets go.
#[test]
fn a_clean_exit_after_an_upgrade_that_moved_nothing_lets_go() {
    let now = Instant::now();
    let mut t = mid_upgrade();
    assert_eq!(t.end_takeover(false), Some((10, 11)));
    assert_eq!(
        t.server_exited(11, now, live, ServerEnd::Crashed).decision,
        Decision::Wait
    );
    assert_eq!(
        t.server_exited(10, now, live, ServerEnd::Clean),
        Exited {
            decision: Decision::Exit,
            let_go: Some(2)
        }
    );
    assert!(t.is_empty());
}
