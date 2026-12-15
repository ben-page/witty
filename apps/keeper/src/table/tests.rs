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

/// A table with a server started with pid `pid`, [`exe`], [`args`], [`env`] and [`log`], and the server.
fn started(pid: u32) -> (Table<&'static str>, ServerId) {
    let mut t = Table::new();
    let server = t.server_started(pid, exe(), args(), env(), log());
    (t, server)
}

/// The end of the upgrade from `old` to `new`, which let go of nothing.
fn ended(old: ServerId, new: ServerId) -> TakeoverEnd {
    TakeoverEnd {
        old,
        new,
        closed: 0,
        let_go: None,
    }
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
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert!(t.runs(s10));
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    assert!(!t.runs(s10));
    assert!(!t.is_empty(), "the terminal stays held for the new server");
}

#[test]
fn a_server_exit_with_nothing_held_and_no_other_server_exits() {
    let now = Instant::now();
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert!(t.close(s10, T1).is_some());
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        Decision::Exit
    );
    assert!(t.is_empty());

    // Another server still runs: the keeper waits for it.
    let (mut t, s10) = started(10);
    let s11 = t.server_started(11, exe(), args(), env(), log());
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed).decision,
        Decision::Wait
    );
    assert!(!t.is_empty());
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        Decision::Exit
    );
}

#[test]
fn the_fourth_crash_in_600_s_waits() {
    let now = Instant::now();
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    let mut server = s10;
    for (i, next) in (11..14).enumerate() {
        let at = now + Duration::from_secs(u64::try_from(i).unwrap() * 100);
        assert_eq!(
            t.server_exited(server, at, live, ServerEnd::Crashed)
                .decision,
            restart(),
            "crash {}",
            i + 1
        );
        server = t.server_started(next, exe(), args(), env(), log());
    }
    // A fourth crash 300 s after the first: the budget is spent, and the terminal stays held.
    assert_eq!(
        t.server_exited(
            server,
            now + Duration::from_secs(300),
            live,
            ServerEnd::Crashed
        )
        .decision,
        Decision::Wait
    );
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);
    assert!(!t.is_empty());

    // The next server started takes it over; once the first crash is 600 s old, a crash restarts again.
    let s14 = t.server_started(14, exe(), args(), env(), log());
    assert_eq!(t.take_orphans(s14).len(), 1);
    assert_eq!(
        t.server_exited(s14, now + RESTART_WINDOW, live, ServerEnd::Crashed)
            .decision,
        restart()
    );
}

/// Logout: `SIGTERM` reaches the keeper and the server in any order. Once restarts are stopped and no server runs,
/// nothing can take the terminals over: every one is let go (its program gets its hangup) and the keeper exits.
#[test]
fn after_stop_restarts_the_last_server_exit_lets_every_terminal_go() {
    let now = Instant::now();
    let h = Rc::new(());
    let mut t = Table::new();
    let s10 = t.server_started(10, exe(), args(), env(), log());
    let s11 = t.server_started(11, exe(), args(), env(), log());
    assert!(t.register(s10, T1, 100, Rc::clone(&h)).is_ok());
    t.stop_restarts();
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        Decision::Wait,
        "11 runs"
    );
    assert_eq!(Rc::strong_count(&h), 2, "held while a server runs");
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed).decision,
        Decision::Exit
    );
    assert_eq!(Rc::strong_count(&h), 1, "let go");
    assert!(t.is_empty());

    let (mut t, s10) = started(10);
    t.stop_restarts();
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        Decision::Exit
    );
}

/// `SIGTERM` after the last server exited (its restart budget spent, say): the terminals held are let go at once.
#[test]
fn stopping_restarts_with_no_server_lets_every_terminal_go() {
    let now = Instant::now();
    let h = Rc::new(());
    let mut t = Table::new();
    let s10 = t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(s10, T1, 100, Rc::clone(&h)).is_ok());
    let mut server = s10;
    for _ in 0..MAX_RESTARTS {
        assert_eq!(
            t.server_exited(server, now, live, ServerEnd::Crashed)
                .decision,
            restart()
        );
        server = t.server_started(10, exe(), args(), env(), log());
    }
    assert_eq!(
        t.server_exited(server, now, live, ServerEnd::Crashed)
            .decision,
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
    let s10 = t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(s10, T1, 100, Rc::clone(&h)).is_ok());
    t.stop_restarts();
    assert_eq!(t.release_if_stopped(), 0, "server 10 runs");
}

/// A server's exit drops every orphan whose program has already exited (one the dead server reaped but never
/// closed): it is no terminal for the next server, which is told it ended instead.
#[test]
fn a_server_exit_drops_orphans_whose_program_has_exited() {
    let now = Instant::now();
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T1, 100, "live").is_ok());
    assert!(t.register(s10, T2, 200, "dead").is_ok());
    assert_eq!(
        t.server_exited(s10, now, |h| *h == "dead", ServerEnd::Crashed)
            .decision,
        restart()
    );
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);
    assert_eq!(t.take_ended(), vec![(T2, None)]);
}

#[test]
fn an_orphan_exit_names_its_terminal_and_current_server() {
    let now = Instant::now();
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    let s11 = t.server_started(11, exe(), args(), env(), log());
    assert_eq!(t.take_orphans(s11), vec![(T1, 100, &"t1")]);
    assert_eq!(
        t.orphan_exited(100, None),
        OrphanExit::Tell {
            server: s11,
            terminal: T1
        }
    );
    assert_eq!(t.held(), vec![]);
    assert!(!t.is_empty(), "server 11 still runs");
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed).decision,
        Decision::Exit
    );
}

#[test]
fn take_orphans_moves_ownership_to_the_new_server() {
    let now = Instant::now();
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T2, 200, "t2").is_ok());
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    let s11 = t.server_started(11, exe(), args(), env(), log());
    assert!(t.register(s11, TerminalId(3), 300, "t3").is_ok());
    assert_eq!(
        t.take_orphans(s11),
        vec![(T1, 100, &"t1"), (T2, 200, &"t2")],
        "every orphan, in terminal order, and not server 11's own"
    );
    assert!(t.take_orphans(s11).is_empty(), "they are no longer orphans");
    assert_eq!(
        t.held(),
        vec![
            held(T1, 11, 100),
            held(T2, 11, 200),
            held(TerminalId(3), 11, 300)
        ]
    );
    assert_eq!(t.close(s10, T1), None, "the old server no longer owns it");
    assert_eq!(t.close(s11, T1), Some(Closed::TakenOver("t1")));
    assert_eq!(
        t.close(s11, TerminalId(3)),
        Some(Closed::Own("t3")),
        "its own"
    );
}

/// A later server can reuse the pid of an orphan's crashed parent: an orphan it took over is still not its child, so
/// its close is a takeover's, and the keeper tells it the exit it cannot reap.
#[test]
fn an_orphan_taken_over_by_a_server_with_its_parents_pid_is_taken_over() {
    let now = Instant::now();
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert_eq!(
        t.server_exited(s10, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    let s11 = t.server_started(11, exe(), args(), env(), log());
    assert_eq!(t.take_orphans(s11), vec![(T1, 100, &"t1")]);
    assert_eq!(
        t.server_exited(s11, now, live, ServerEnd::Crashed).decision,
        restart()
    );
    let s10 = t.server_started(10, exe(), args(), env(), log());
    assert_eq!(t.take_orphans(s10), vec![(T1, 100, &"t1")]);
    assert_eq!(t.close(s10, T1), Some(Closed::TakenOver("t1")));
}

#[test]
fn close_returns_the_handle_so_it_drops() {
    let h = Rc::new(());
    let mut t = Table::new();
    let s10 = t.server_started(10, exe(), args(), env(), log());
    assert!(t.register(s10, T1, 100, Rc::clone(&h)).is_ok());
    let s11 = t.server_started(11, exe(), args(), env(), log());
    assert_eq!(Rc::strong_count(&h), 2);
    assert!(t.close(s10, T2).is_none(), "an unknown terminal");
    assert!(t.close(s11, T1).is_none(), "another server's terminal");
    drop(t.close(s10, T1));
    assert_eq!(Rc::strong_count(&h), 1, "the table let go of it");
    assert!(t.close(s10, T1).is_none(), "closed once");
}

#[test]
fn an_exit_no_orphan_explains_is_ignored() {
    // A program whose server lives is that server's child: its pid reaching the keeper (a recycled pid) is not
    // the terminal's exit. A pid the keeper holds nothing for (a shell's background job) is reaped and forgotten.
    let (mut t, s10) = started(10);
    assert!(t.register(s10, T1, 100, "t1").is_ok());
    assert_eq!(t.orphan_exited(100, None), OrphanExit::Unknown);
    assert_eq!(t.orphan_exited(555, None), OrphanExit::Unknown);
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);
}

/// A terminal registered again (by any server: an orphan's id, say) is refused: the new copies are given back to be
/// dropped, and the copy held stays, since dropping it could hang up a live program.
#[test]
fn registering_a_held_terminal_again_is_refused() {
    let held_first = Rc::new(());
    let second = Rc::new(());
    let mut t = Table::new();
    let s10 = t.server_started(10, exe(), args(), env(), log());
    let s11 = t.server_started(11, exe(), args(), env(), log());
    assert!(t.register(s10, T1, 100, Rc::clone(&held_first)).is_ok());
    let refused = t.register(s11, T1, 101, Rc::clone(&second));
    assert!(refused.is_err(), "registered twice");
    drop(refused);
    assert_eq!(Rc::strong_count(&second), 1, "the new copy is kept");
    assert_eq!(Rc::strong_count(&held_first), 2, "the held copy was let go");
    assert_eq!(t.held(), vec![held(T1, 10, 100)]);
}

mod closes;
mod ends;
mod ids;
mod upgrade;
