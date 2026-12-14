use super::*;
use std::rc::Rc;

const T1: TerminalId = TerminalId(1);
const T2: TerminalId = TerminalId(2);

fn exe() -> PathBuf {
    PathBuf::from("/usr/bin/jetty-server")
}

fn args() -> Vec<OsString> {
    vec![OsString::from("--foreground")]
}

fn env() -> Vec<(OsString, OsString)> {
    vec![(
        OsString::from("DBUS_SESSION_BUS_ADDRESS"),
        OsString::from("unix:path=/run/user/1000/bus"),
    )]
}

fn log() -> PathBuf {
    PathBuf::from("/state/jetty/server.log")
}

fn restart() -> Decision {
    Decision::Restart {
        exe: exe(),
        args: args(),
        env: env(),
        log: log(),
    }
}

/// A table with server `server` started with [`exe`], [`args`], [`env`] and [`log`].
fn started(server: u32) -> Table<&'static str> {
    let mut t = Table::new();
    t.server_started(server, exe(), args(), env(), log());
    t
}

/// No held terminal's program has exited.
fn live<H>(_: &H) -> bool {
    false
}

fn held(terminal: TerminalId, server: u32, pid: u32) -> HeldTerminal {
    HeldTerminal {
        terminal,
        server,
        pid,
    }
}

#[test]
fn a_server_exit_with_terminals_held_restarts_it() {
    let now = Instant::now();
    let mut t = started(10);
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert!(t.is_server(10));
    assert_eq!(t.server_exited(10, now, live), restart());
    assert!(!t.is_server(10));
    assert!(!t.is_empty(), "the terminal stays held for the new server");
}

#[test]
fn a_server_exit_with_nothing_held_and_no_other_server_exits() {
    let now = Instant::now();
    let mut t = started(10);
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert!(t.close(10, T1).is_some());
    assert_eq!(t.server_exited(10, now, live), Decision::Exit);
    assert!(t.is_empty());

    // Another server still runs: the keeper waits for it.
    let mut t = started(10);
    t.server_started(11, exe(), args(), env(), log());
    assert_eq!(t.server_exited(11, now, live), Decision::Wait);
    assert!(!t.is_empty());
    assert_eq!(t.server_exited(10, now, live), Decision::Exit);
}

#[test]
fn the_fourth_crash_in_600_s_waits() {
    let now = Instant::now();
    let mut t = started(10);
    assert!(t.register(10, T1, 100, "t1").is_ok());
    for (i, server) in (10..13).enumerate() {
        let at = now + Duration::from_secs(u64::try_from(i).unwrap() * 100);
        assert_eq!(
            t.server_exited(server, at, live),
            restart(),
            "crash {}",
            i + 1
        );
        t.server_started(server + 1, exe(), args(), env(), log());
    }
    // A fourth crash 300 s after the first: the budget is spent, and the terminal stays held.
    assert_eq!(
        t.server_exited(13, now + Duration::from_secs(300), live),
        Decision::Wait
    );
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);
    assert!(!t.is_empty());

    // The next server started takes it over; once the first crash is 600 s old, a crash restarts again.
    t.server_started(14, exe(), args(), env(), log());
    assert_eq!(t.take_orphans(14).len(), 1);
    assert_eq!(t.server_exited(14, now + RESTART_WINDOW, live), restart());
}

/// Logout: `SIGTERM` reaches the keeper and the server in any order. Once restarts are stopped and no server runs,
/// nothing can take the terminals over: every one is let go (its program gets its hangup) and the keeper exits.
#[test]
fn after_stop_restarts_the_last_server_exit_lets_every_terminal_go() {
    let now = Instant::now();
    let h = Rc::new(());
    let mut t = Table::new();
    t.server_started(10, exe(), args(), env(), log());
    t.server_started(11, exe(), args(), env(), log());
    assert!(t.register(10, T1, 100, Rc::clone(&h)).is_ok());
    t.stop_restarts();
    assert_eq!(t.server_exited(10, now, live), Decision::Wait, "11 runs");
    assert_eq!(Rc::strong_count(&h), 2, "held while a server runs");
    assert_eq!(t.server_exited(11, now, live), Decision::Exit);
    assert_eq!(Rc::strong_count(&h), 1, "let go");
    assert!(t.is_empty());

    let mut t = started(10);
    t.stop_restarts();
    assert_eq!(t.server_exited(10, now, live), Decision::Exit);
}

/// `SIGTERM` after the last server exited (its restart budget spent, say): the terminals held are let go at once.
#[test]
fn stopping_restarts_with_no_server_lets_every_terminal_go() {
    let now = Instant::now();
    let h = Rc::new(());
    let mut t = Table::new();
    t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(10, T1, 100, Rc::clone(&h)).is_ok());
    for _ in 0..MAX_RESTARTS {
        assert_eq!(t.server_exited(10, now, live), restart());
        t.server_started(10, exe(), args(), env(), log());
    }
    assert_eq!(
        t.server_exited(10, now, live),
        Decision::Wait,
        "budget spent"
    );
    assert_eq!(t.release_if_stopped(), 0, "restarts are not stopped");
    assert_eq!(Rc::strong_count(&h), 2, "held");

    t.stop_restarts();
    assert_eq!(t.release_if_stopped(), 1);
    assert_eq!(Rc::strong_count(&h), 1, "let go");
    assert!(t.is_empty());

    // While a server runs, it may still take the terminals over.
    let mut t = Table::new();
    t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(10, T1, 100, Rc::clone(&h)).is_ok());
    t.stop_restarts();
    assert_eq!(t.release_if_stopped(), 0, "server 10 runs");
}

/// A server's exit drops every orphan whose program has already exited (one the dead server reaped but never
/// closed): it is no terminal for the next server, and is no reason to restart one.
#[test]
fn a_server_exit_drops_orphans_whose_program_has_exited() {
    let now = Instant::now();
    let mut t = started(10);
    assert!(t.register(10, T1, 100, "live").is_ok());
    assert!(t.register(10, T2, 200, "dead").is_ok());
    assert_eq!(t.server_exited(10, now, |h| *h == "dead"), restart());
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);

    let mut t = started(10);
    assert!(t.register(10, T2, 200, "dead").is_ok());
    assert_eq!(t.server_exited(10, now, |h| *h == "dead"), Decision::Exit);
}

#[test]
fn an_orphan_exit_names_its_terminal_and_current_server() {
    let now = Instant::now();
    let mut t = started(10);
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert_eq!(t.server_exited(10, now, live), restart());
    t.server_started(11, exe(), args(), env(), log());
    assert_eq!(t.take_orphans(11), vec![(T1, 100, &"t1")]);
    assert_eq!(t.orphan_exited(100), Some((11, T1)));
    assert_eq!(t.held(), vec![]);
    assert!(!t.is_empty(), "server 11 still runs");
    assert_eq!(t.server_exited(11, now, live), Decision::Exit);
}

#[test]
fn an_orphan_exiting_before_takeover_is_dropped() {
    let now = Instant::now();
    let mut t = started(10);
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert_eq!(t.server_exited(10, now, live), restart());
    t.server_started(11, exe(), args(), env(), log());
    assert_eq!(t.orphan_exited(100), None);
    assert_eq!(t.held(), vec![]);
    assert_eq!(t.take_orphans(11), vec![]);
}

#[test]
fn take_orphans_moves_ownership_to_the_new_server() {
    let now = Instant::now();
    let mut t = started(10);
    assert!(t.register(10, T2, 200, "t2").is_ok());
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert_eq!(t.server_exited(10, now, live), restart());
    t.server_started(11, exe(), args(), env(), log());
    assert!(t.register(11, TerminalId(3), 300, "t3").is_ok());
    assert_eq!(
        t.take_orphans(11),
        vec![(T1, 100, &"t1"), (T2, 200, &"t2")],
        "every orphan, in terminal order, and not server 11's own"
    );
    assert!(t.take_orphans(11).is_empty(), "they are no longer orphans");
    assert_eq!(
        t.held(),
        vec![
            held(T1, 11, 100),
            held(T2, 11, 200),
            held(TerminalId(3), 11, 300)
        ]
    );
    assert_eq!(t.close(10, T1), None, "the old server no longer owns it");
    assert_eq!(t.close(11, T1), Some("t1"));
}

#[test]
fn close_returns_the_handle_so_it_drops() {
    let h = Rc::new(());
    let mut t = Table::new();
    t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(10, T1, 100, Rc::clone(&h)).is_ok());
    assert_eq!(Rc::strong_count(&h), 2);
    assert!(t.close(10, T2).is_none(), "an unknown terminal");
    assert!(t.close(11, T1).is_none(), "another server's terminal");
    drop(t.close(10, T1));
    assert_eq!(Rc::strong_count(&h), 1, "the table let go of it");
    assert!(t.close(10, T1).is_none(), "closed once");
}

#[test]
fn an_exit_no_orphan_explains_is_ignored() {
    // A program whose server lives is that server's child: its pid reaching the keeper (a recycled pid) is not
    // the terminal's exit. A pid the keeper holds nothing for (a shell's background job) is reaped and forgotten.
    let mut t = started(10);
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert_eq!(t.orphan_exited(100), None);
    assert_eq!(t.orphan_exited(555), None);
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);
}

/// A terminal registered again (by any server: an orphan's id, say) is refused: the new copies are given back to be
/// dropped, and the copy held stays, since dropping it could hang up a live program.
#[test]
fn registering_a_held_terminal_again_is_refused() {
    let held_first = Rc::new(());
    let second = Rc::new(());
    let mut t = Table::new();
    t.server_started(10, exe(), args(), env(), log());
    t.server_started(11, exe(), args(), env(), log());
    assert!(t.register(10, T1, 100, Rc::clone(&held_first)).is_ok());
    let refused = t.register(11, T1, 101, Rc::clone(&second));
    assert!(refused.is_err(), "registered twice");
    drop(refused);
    assert_eq!(Rc::strong_count(&second), 1, "the new copy is kept");
    assert_eq!(Rc::strong_count(&held_first), 2, "the held copy was let go");
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);
}

/// Servers 10 (the old one, started first) and 11 (the new one), both announced, 10 holding `T1` and `T2`.
fn two_servers() -> Table<&'static str> {
    let mut t = started(10);
    t.server_started(11, exe(), args(), env(), log());
    t.server_info(10, 1, "old".into());
    t.server_info(11, 1, "new".into());
    assert!(t.register(10, T1, 100, "t1").is_ok());
    assert!(t.register(10, T2, 200, "t2").is_ok());
    t
}

#[test]
fn begin_takeover_pairs_the_new_server_with_the_one_started_before() {
    let mut t = two_servers();
    assert_eq!(t.begin_takeover(11), Ok(10));
    assert_eq!(t.takeover(), Some((10, 11)));

    // A server that never said it can hand over is not paired.
    let mut t = started(10);
    t.server_started(11, exe(), args(), env(), log());
    assert_eq!(t.begin_takeover(11), Err(TakeoverError::NoServer));
    assert_eq!(t.takeover(), None);
    // Nor is the new server with itself.
    let mut t = started(11);
    t.server_info(11, 1, "new".into());
    assert_eq!(t.begin_takeover(11), Err(TakeoverError::NoServer));
    // Nor one that said it cannot (takeover protocol 0): asked, it could only refuse, and its windows would be told
    // of an upgrade that never began.
    let mut t = started(10);
    t.server_started(11, exe(), args(), env(), log());
    t.server_info(10, 0, "old".into());
    t.server_info(11, 1, "new".into());
    assert_eq!(t.begin_takeover(11), Err(TakeoverError::NoServer));
    assert_eq!(t.takeover(), None);
}

#[test]
fn a_takeover_in_progress_makes_another_busy() {
    let mut t = two_servers();
    t.server_started(12, exe(), args(), env(), log());
    assert_eq!(t.begin_takeover(11), Ok(10));
    assert_eq!(t.begin_takeover(12), Err(TakeoverError::Busy));
    assert_eq!(t.takeover(), Some((10, 11)), "the first goes on");
}

#[test]
fn take_terminals_moves_the_old_servers_terminals_to_the_new_one() {
    let mut t = two_servers();
    assert!(t.register(11, TerminalId(3), 300, "t3").is_ok());
    assert!(t.take_terminals(10, 11).is_empty(), "no takeover yet");
    assert_eq!(t.begin_takeover(11), Ok(10));
    assert!(
        t.take_terminals(11, 10).is_empty(),
        "only the new server takes, from the old"
    );
    assert_eq!(
        t.take_terminals(10, 11),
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
    assert_eq!(t.close(10, T1), None, "the old server no longer owns it");
    // Asked again, the same terminals come again.
    assert_eq!(t.take_terminals(10, 11).len(), 2);
}

#[test]
fn a_failed_takeover_gives_the_terminals_back_and_retires_the_new_server() {
    let mut t = two_servers();
    assert_eq!(t.begin_takeover(11), Ok(10));
    assert_eq!(t.take_terminals(10, 11).len(), 2);
    assert_eq!(t.end_takeover(false), Some((10, 11)));
    assert_eq!(t.takeover(), None);
    assert_eq!(t.held(), vec![held(T1, 10, 100), held(T2, 10, 200)]);
    // A later upgrade pairs with the old server again, never the one that failed.
    t.server_started(12, exe(), args(), env(), log());
    assert_eq!(t.begin_takeover(12), Ok(10));
}

#[test]
fn a_takeover_that_worked_retires_the_old_server() {
    let now = Instant::now();
    let mut t = two_servers();
    assert_eq!(t.begin_takeover(11), Ok(10));
    assert_eq!(t.take_terminals(10, 11).len(), 2);
    assert_eq!(t.end_takeover(true), Some((10, 11)));
    assert_eq!(t.end_takeover(true), None, "ended once");
    // A next upgrade, asked before the old server has exited, pairs with the new one.
    t.server_started(12, exe(), args(), env(), log());
    assert_eq!(t.begin_takeover(12), Ok(11));
    assert_eq!(t.end_takeover(false), Some((11, 12)));

    // The old server exits: its programs are now the keeper's children, reported to their new owner.
    assert_eq!(t.server_exited(10, now, live), Decision::Wait);
    assert_eq!(t.orphan_exited(100), Some((11, T1)));
}

/// The old server crashes mid-handoff (ADR-0037). Nothing is restarted: its terminals go to the new server,
/// which takes them (processes only), and their exits are reported to it.
#[test]
fn the_old_server_dying_mid_takeover_gives_its_terminals_to_the_new_one() {
    let now = Instant::now();
    let mut t = two_servers();
    assert_eq!(t.begin_takeover(11), Ok(10));
    assert_eq!(t.server_exited(10, now, live), Decision::Wait);
    assert_eq!(t.held(), vec![held(T1, 11, 100), held(T2, 11, 200)]);
    assert!(
        t.take_orphans(12).is_empty(),
        "no orphan for another server"
    );
    assert_eq!(t.takeover(), Some((10, 11)), "the new server still reports");
    assert_eq!(
        t.take_terminals(10, 11),
        vec![(T1, 100, &"t1"), (T2, 200, &"t2")]
    );
    assert_eq!(t.orphan_exited(200), Some((11, T2)));
    assert_eq!(t.end_takeover(true), Some((10, 11)));
    assert_eq!(t.held(), vec![held(T1, 11, 100)]);
}

/// The new server exits mid-takeover (crashed, or gave up): the old one keeps everything, and the takeover ends.
#[test]
fn the_new_server_exiting_mid_takeover_leaves_everything_with_the_old_one() {
    let now = Instant::now();
    let mut t = two_servers();
    assert_eq!(t.begin_takeover(11), Ok(10));
    assert_eq!(t.take_terminals(10, 11).len(), 2);
    assert_eq!(t.server_exited(11, now, live), Decision::Wait);
    assert_eq!(t.takeover(), None);
    assert_eq!(t.held(), vec![held(T1, 10, 100), held(T2, 10, 200)]);
    assert_eq!(t.orphan_exited(100), None, "still the old server's child");
}

/// The old server exits mid-takeover and the next server started gets its pid. That server is a stranger to the
/// upgrade: it takes nothing from it, and a failed upgrade gives it nothing back.
#[test]
fn a_failed_takeover_gives_nothing_to_a_server_that_reused_the_old_pid() {
    let now = Instant::now();
    let mut t = two_servers();
    assert_eq!(t.begin_takeover(11), Ok(10));
    assert_eq!(t.server_exited(10, now, live), Decision::Wait);
    t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(10, TerminalId(3), 300, "t3").is_ok());
    assert_eq!(
        t.take_terminals(10, 11),
        vec![(T1, 100, &"t1"), (T2, 200, &"t2")],
        "the stranger's terminal was taken"
    );
    assert_eq!(t.end_takeover(false), Some((10, 11)));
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
    let mut t = two_servers();
    assert_eq!(t.begin_takeover(11), Ok(10));
    assert_eq!(t.server_exited(10, now, live), Decision::Wait);
    t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(10, TerminalId(3), 300, "t3").is_ok());
    assert_eq!(t.server_exited(10, now, live), Decision::Wait);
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
    let mut t = two_servers();
    assert_eq!(t.begin_takeover(11), Ok(10));
    assert_eq!(t.server_exited(10, now, live), Decision::Wait);
    t.server_started(10, exe(), args(), env(), log());
    t.server_info(10, 1, "stranger".into());
    assert_eq!(t.end_takeover(true), Some((10, 11)));
    // The upgrade's new server exits; the next server to ask pairs with the stranger, the only one left.
    assert_eq!(t.server_exited(11, now, live), Decision::Wait);
    t.server_started(12, exe(), args(), env(), log());
    assert_eq!(
        t.begin_takeover(12),
        Ok(10),
        "the stranger was retired with the old server"
    );
}

#[test]
fn servers_are_listed_in_start_order_with_what_they_said() {
    let mut t = started(20);
    t.server_started(11, exe(), args(), env(), log());
    t.server_info(11, 1, "b".into());
    assert_eq!(t.servers(), vec![(20, 0, ""), (11, 1, "b")]);
    assert_eq!(t.server_exited(20, Instant::now(), live), Decision::Wait);
    assert_eq!(t.servers(), vec![(11, 1, "b")]);
}
