//! Upgrades: a new server taking the terminals of the one started before it.

use super::*;

/// Servers 10 (the old one, started first) and 11 (the new one), both announced, 10 holding `T1` and `T2`.
fn two_servers() -> (Table<&'static str>, ServerId, ServerId) {
    let (mut t, s10) = started(10);
    let s11 = t.server_started(11, exe(), args(), env(), log());
    t.server_info(s10, 1, "old".into());
    t.server_info(s11, 1, "new".into());
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert!(t.register(s10, T2, 200, "t2").is_ok());
    (t, s10, s11)
}

#[test]
fn begin_takeover_pairs_the_new_server_with_the_one_started_before() {
    let (mut t, s10, s11) = two_servers();
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    assert_eq!(t.takeover(), Some((s10, s11)));

    // A server that never said it can hand over is not paired.
    let (mut t, _s10) = started(10);
    let s11 = t.server_started(11, exe(), args(), env(), log());
    assert_eq!(t.begin_takeover(s11), Err(TakeoverError::NoServer));
    assert_eq!(t.takeover(), None);
    // Nor is the new server with itself.
    let (mut t, s11) = started(11);
    t.server_info(s11, 1, "new".into());
    assert_eq!(t.begin_takeover(s11), Err(TakeoverError::NoServer));
    // Nor one that said it cannot (takeover protocol 0): asked, it could only refuse, and its windows would be told
    // of an upgrade that never began.
    let (mut t, s10) = started(10);
    let s11 = t.server_started(11, exe(), args(), env(), log());
    t.server_info(s10, 0, "old".into());
    t.server_info(s11, 1, "new".into());
    assert_eq!(t.begin_takeover(s11), Err(TakeoverError::NoServer));
    assert_eq!(t.takeover(), None);
}

#[test]
fn a_takeover_in_progress_makes_another_busy() {
    let (mut t, s10, s11) = two_servers();
    let s12 = t.server_started(12, exe(), args(), env(), log());
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    assert_eq!(t.begin_takeover(s12), Err(TakeoverError::Busy));
    assert_eq!(t.takeover(), Some((s10, s11)), "the first goes on");
}

#[test]
fn take_terminals_moves_the_old_servers_terminals_to_the_new_one() {
    let (mut t, s10, s11) = two_servers();
    assert!(t.register(s11, TerminalId(3), 300, "t3").is_ok());
    assert!(t.take_terminals(s10, s11).is_empty(), "no takeover yet");
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    assert!(
        t.take_terminals(s11, s10).is_empty(),
        "only the new server takes, from the old"
    );
    assert_eq!(
        t.take_terminals(s10, s11),
        vec![(T1, 100, &"t1"), (T2, 200, &"t2")]
    );
    assert_eq!(
        t.held(),
        vec![
            held(T1, 11, 100),
            held(T2, 11, 200),
            held(TerminalId(3), 11, 300)
        ]
    );
    assert_eq!(t.close(s10, T1), None, "the old server no longer owns it");
    // Asked again, the same terminals come again.
    assert_eq!(t.take_terminals(s10, s11).len(), 2);
}

/// An orphan the old server was handed is one of its terminals, whether or not it has read it yet: the new server takes
/// it with the rest, and a failure gives it back, no longer an orphan for anybody to ask for.
#[test]
fn an_orphan_handed_to_the_old_server_moves_like_its_other_terminals() {
    let (mut t, s9) = started(9);
    let s10 = t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(s9, T1, 100, "t1").is_ok());
    let end = t.server_exited(s9, Instant::now(), live, ServerEnd::Crashed);
    assert_eq!(end.decision, Decision::Wait, "server 10 runs");
    assert_eq!(t.take_orphans(s10), vec![(T1, 100, &"t1")]);
    let s11 = t.server_started(11, exe(), args(), env(), log());
    t.server_info(s10, 1, "old".into());
    t.server_info(s11, 1, "new".into());
    assert_eq!(t.begin_takeover(s11), Ok(s10));

    assert_eq!(t.take_terminals(s10, s11), vec![(T1, 100, &"t1")]);

    assert_eq!(t.end_takeover(false), Some(ended(s10, s11)));
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);
    assert!(t.take_orphans(s10).is_empty(), "handed over a second time");
}

#[test]
fn a_failed_takeover_gives_the_terminals_back_and_retires_the_new_server() {
    let (mut t, s10, s11) = two_servers();
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    assert_eq!(t.take_terminals(s10, s11).len(), 2);
    assert_eq!(t.end_takeover(false), Some(ended(s10, s11)));
    assert_eq!(t.takeover(), None);
    assert_eq!(t.held(), vec![held(T1, 10, 100), held(T2, 10, 200)]);
    // A later upgrade pairs with the old server again, never the one that failed.
    let s12 = t.server_started(12, exe(), args(), env(), log());
    assert_eq!(t.begin_takeover(s12), Ok(s10));
}

#[test]
fn a_takeover_that_worked_retires_the_old_server() {
    let now = Instant::now();
    let (mut t, s10, s11) = two_servers();
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    assert_eq!(t.take_terminals(s10, s11).len(), 2);
    assert_eq!(t.end_takeover(true), Some(ended(s10, s11)));
    assert_eq!(t.end_takeover(true), None, "ended once");
    // A next upgrade, asked before the old server has exited, pairs with the new one.
    let s12 = t.server_started(12, exe(), args(), env(), log());
    assert_eq!(t.begin_takeover(s12), Ok(s11));
    assert_eq!(t.end_takeover(false), Some(ended(s11, s12)));

    // The old server exits: its programs are now the keeper's children, reported to their new owner.
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        Decision::Wait
    );
    assert_eq!(
        t.orphan_exited(100, None),
        OrphanExit::Tell {
            server: s11,
            terminal: T1
        }
    );
}

/// The old server crashes mid-handoff (ADR-0037). Nothing is restarted: its terminals go to the new server,
/// which takes them (processes only), and their exits are reported to it.
#[test]
fn the_old_server_dying_mid_takeover_gives_its_terminals_to_the_new_one() {
    let now = Instant::now();
    let (mut t, s10, s11) = two_servers();
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        Decision::Wait
    );
    assert_eq!(t.held(), vec![held(T1, 11, 100), held(T2, 11, 200)]);
    let s12 = t.server_started(12, exe(), args(), env(), log());
    assert!(
        t.take_orphans(s12).is_empty(),
        "no orphan for another server"
    );
    assert_eq!(
        t.takeover(),
        Some((s10, s11)),
        "the new server still reports"
    );
    assert_eq!(
        t.take_terminals(s10, s11),
        vec![(T1, 100, &"t1"), (T2, 200, &"t2")]
    );
    assert_eq!(
        t.orphan_exited(200, None),
        OrphanExit::Tell {
            server: s11,
            terminal: T2
        }
    );
    assert_eq!(t.end_takeover(true), Some(ended(s10, s11)));
    assert_eq!(t.held(), vec![held(T1, 11, 100)]);
}

/// The new server exits mid-takeover (crashed, or gave up): the old one keeps everything, and the takeover ends.
#[test]
fn the_new_server_exiting_mid_takeover_leaves_everything_with_the_old_one() {
    let now = Instant::now();
    let (mut t, s10, s11) = two_servers();
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    assert_eq!(t.take_terminals(s10, s11).len(), 2);
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed).decision,
        Decision::Wait
    );
    assert_eq!(t.takeover(), None);
    assert_eq!(t.held(), vec![held(T1, 10, 100), held(T2, 10, 200)]);
    assert_eq!(
        t.orphan_exited(100, None),
        OrphanExit::Unknown,
        "still the old server's child"
    );
}

/// The old server exits mid-takeover and the next server started gets its pid. That server is a stranger to the
/// upgrade: it takes nothing from it, and a failed upgrade gives it nothing back.
#[test]
fn a_failed_takeover_gives_nothing_to_a_server_that_reused_the_old_pid() {
    let now = Instant::now();
    let (mut t, s10, s11) = two_servers();
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        Decision::Wait
    );
    let stranger = t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(stranger, TerminalId(3), 300, "t3").is_ok());
    assert_eq!(
        t.take_terminals(s10, s11),
        vec![(T1, 100, &"t1"), (T2, 200, &"t2")],
        "the stranger's terminal was taken"
    );
    assert_eq!(t.end_takeover(false), Some(ended(s10, s11)));
    assert_eq!(
        t.held(),
        vec![
            held(T1, 11, 100),
            held(T2, 11, 200),
            held(TerminalId(3), 10, 300)
        ]
    );
}

/// A server that reused the old one's pid exits mid-takeover: its terminal is its own orphan, never moved to the
/// upgrade's new server as the old server's would be.
#[test]
fn a_server_that_reused_the_old_pid_exiting_mid_takeover_moves_nothing() {
    let now = Instant::now();
    let (mut t, s10, s11) = two_servers();
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        Decision::Wait
    );
    let stranger = t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(stranger, TerminalId(3), 300, "t3").is_ok());
    assert_eq!(
        t.server_exited(stranger, now, live, ServerEnd::Crashed)
            .decision,
        Decision::Wait
    );
    assert_eq!(
        t.held(),
        vec![
            held(T1, 11, 100),
            held(T2, 11, 200),
            held(TerminalId(3), 10, 300)
        ],
        "the stranger's terminal went to the new server"
    );
}

/// An upgrade that worked retires its old server, never a server that reused its pid: that one can still hand over
/// in a later upgrade.
#[test]
fn a_takeover_that_worked_does_not_retire_a_server_that_reused_the_old_pid() {
    let now = Instant::now();
    let (mut t, s10, s11) = two_servers();
    assert_eq!(t.begin_takeover(s11), Ok(s10));
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        Decision::Wait
    );
    let stranger = t.server_started(10, exe(), args(), env(), log());
    t.server_info(stranger, 1, "stranger".into());
    assert_eq!(t.end_takeover(true), Some(ended(s10, s11)));
    // The upgrade's new server exits; the next server to ask pairs with the stranger, the only one left.
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed).decision,
        Decision::Wait
    );
    let s12 = t.server_started(12, exe(), args(), env(), log());
    assert_eq!(
        t.begin_takeover(s12),
        Ok(stranger),
        "the stranger was retired with the old server"
    );
}

#[test]
fn servers_are_listed_in_start_order_with_what_they_said() {
    let (mut t, s20) = started(20);
    let s11 = t.server_started(11, exe(), args(), env(), log());
    t.server_info(s11, 1, "b".into());
    assert_eq!(t.servers(), vec![(20, 0, ""), (11, 1, "b")]);
    assert_eq!(
        t.server_exited(s20, Instant::now(), live, ServerEnd::Crashed)
            .decision,
        Decision::Wait
    );
    assert_eq!(t.servers(), vec![(11, 1, "b")]);
}
