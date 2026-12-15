//! A server started with the pid of one that crashed: the crashed one's terminals are orphans, not the new one's
//! (#660).

use super::*;

/// Server 10 registered `T1` (program 100) and crashed, and the server started next got pid 10 too: the table, and
/// that server.
fn restarted_with_the_same_pid() -> (Table<&'static str>, ServerId) {
    let (mut t, crashed) = started(10);
    assert!(t.register(crashed, T1, 100, "t1").is_ok());
    assert_eq!(
        t.server_exited(crashed, Instant::now(), live, ServerEnd::Crashed)
            .decision,
        restart()
    );
    let again = t.server_started(10, exe(), args(), env(), log());
    assert_eq!(again.pid(), crashed.pid(), "the pid is reused");
    assert_eq!(t.server_named(10), Some(again));
    (t, again)
}

#[test]
fn a_restarted_server_with_the_crashed_ones_pid_is_handed_its_terminals() {
    let (mut t, again) = restarted_with_the_same_pid();
    assert_eq!(t.take_orphans(again), vec![(T1, 100, &"t1")]);
    assert_eq!(
        t.close(again, T1),
        Some(Closed::TakenOver("t1")),
        "its program is not this server's child"
    );
}

#[test]
fn an_orphans_exit_is_kept_though_a_server_with_its_owners_pid_runs() {
    let (mut t, _again) = restarted_with_the_same_pid();
    assert_eq!(t.orphan_exited(100, Some(4)), OrphanExit::Kept(T1));
    assert_eq!(t.take_ended(), vec![(T1, Some(4))]);
}

#[test]
fn a_clean_exit_lets_go_only_of_its_own_terminals() {
    let (mut t, again) = restarted_with_the_same_pid();
    assert!(t.register(again, T2, 200, "t2").is_ok());
    assert_eq!(
        t.server_exited(again, Instant::now(), live, ServerEnd::Clean),
        Exited {
            decision: Decision::Wait,
            let_go: Some(1),
            failed: None,
        }
    );
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);
}
