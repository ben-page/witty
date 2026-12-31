use std::io::{PipeWriter, Write as _, pipe};
use std::os::unix::net::UnixListener;
use std::thread;
use std::time::Instant;

use crossbeam_channel::{Receiver, unbounded};
use witty_agents::{ControlCall, ControlReply, ControlRequest};

use super::*;
use crate::test_witty::{WAIT, Witty, claude_caller, refuse};

const NOTICE: &str = "Witty: a message is waiting.";

/// Limits that no test reaches.
const LONG: Limits = Limits {
    no_server: Duration::from_secs(600),
    settled: Duration::from_secs(600),
    stdin: Duration::from_secs(600),
};

/// What a waiter ended with: its exit code and what it printed.
type End = (u8, String);

/// Runs a waiter whose agent has closed the hook's stdin.
fn start(witty: &Witty, limits: Limits) -> Receiver<End> {
    start_with(witty, std::io::empty(), limits)
}

fn start_with(witty: &Witty, stdin: impl Read + Send + 'static, limits: Limits) -> Receiver<End> {
    let waiter = Waiter::new("claude-code", |name| witty.var(name)).expect("in Witty");
    let (tx, end) = unbounded();
    thread::spawn(move || {
        let mut printed = Vec::new();
        let code = waiter.run(stdin, &mut printed, limits);
        tx.send((code, String::from_utf8(printed).unwrap()))
    });
    end
}

fn quiet() -> End {
    (0, String::new())
}

fn notice(call: &ControlCall) {
    let text = NOTICE.to_owned();
    call.reply.send(ControlReply::Notice { text }).unwrap();
}

/// The next call, which must be a waiter's.
fn waits(witty: &Witty, reconnecting: bool) -> ControlCall {
    let call = witty.next();
    let caller = claude_caller();
    let wait = ControlRequest::Wait {
        caller,
        reconnecting,
    };
    assert_eq!(call.request, wait);
    call
}

#[test]
fn a_notice_goes_to_stderr_and_exits_2() {
    let witty = Witty::start();
    let end = start(&witty, LONG);
    notice(&waits(&witty, false));
    assert_eq!(end.recv_timeout(WAIT), Ok((2, format!("{NOTICE}\n"))));
}

#[test]
fn replaced_exits_0_and_prints_nothing() {
    let witty = Witty::start();
    let end = start(&witty, LONG);
    let call = waits(&witty, false);
    call.reply.send(ControlReply::Replaced).unwrap();
    assert_eq!(end.recv_timeout(WAIT), Ok(quiet()));
}

#[test]
fn a_refusal_ends_it_quietly() {
    let witty = Witty::start();
    for code in ["kind_off", "not_the_agent", "bad_caller", "exited", "later"] {
        let end = start(&witty, LONG);
        refuse(&waits(&witty, false), code, "No.");
        assert_eq!(end.recv_timeout(WAIT), Ok(quiet()), "{code}");
        witty.not_called();
    }
}

#[test]
fn no_server_for_60_seconds_exits_0() {
    assert_eq!(LIMITS.no_server, Duration::from_secs(60));
    let witty = Witty::stopped();
    let no_server = Duration::from_millis(300);
    let started = Instant::now();
    let end = start(&witty, Limits { no_server, ..LONG });
    assert_eq!(end.recv_timeout(WAIT), Ok(quiet()));
    assert!(started.elapsed() >= no_server);
}

#[test]
fn outside_witty_it_exits_0_at_once() {
    let witty = Witty::start();
    assert!(Waiter::new("claude-code", |name| witty.var(name)).is_some());
    for (name, value) in [
        ("WITTY_TERMINAL_ID", None),
        ("WITTY_TERMINAL_ID", Some("")),
        ("WITTY_TERMINAL_ID", Some("seven")),
        ("WITTY_HOOK_SOCKET", None),
        ("WITTY_HOOK_SOCKET", Some("")),
    ] {
        let var = |asked: &str| {
            if asked == name {
                value.map(OsString::from)
            } else {
                witty.var(asked)
            }
        };
        let waiter = Waiter::new("claude-code", var);
        assert!(waiter.is_none(), "{name}={value:?}");
    }
    assert!(Waiter::new("not an id\n", |name| witty.var(name)).is_none());
}

/// The agent writes the hook's payload while the waiter already waits, and must neither block nor fail.
#[test]
fn it_reads_the_hooks_stdin_to_the_end() {
    let witty = Witty::start();
    let (stdin, mut agent) = pipe().unwrap();
    let end = start_with(&witty, stdin, LONG);
    let call = waits(&witty, false);
    // More than a pipe holds.
    let part = vec![b'x'; 1024 * 1024];
    agent.write_all(&part).unwrap();
    notice(&call);
    // The notice came first, and the rest is still taken.
    agent.write_all(&part).unwrap();
    let early = end.recv_timeout(Duration::from_millis(100));
    assert!(early.is_err(), "it ended before the agent was done");
    drop(agent);
    assert_eq!(end.recv_timeout(WAIT), Ok((2, format!("{NOTICE}\n"))));
}

#[test]
fn a_stdin_that_stays_open_does_not_hold_it() {
    let witty = Witty::start();
    let (stdin, _agent): (_, PipeWriter) = pipe().unwrap();
    let stdin_limit = Duration::from_millis(100);
    let limits = Limits {
        stdin: stdin_limit,
        ..LONG
    };
    let end = start_with(&witty, stdin, limits);
    notice(&waits(&witty, false));
    assert_eq!(end.recv_timeout(WAIT).unwrap().0, 2);
}

/// The server announces unread messages again to one that reconnects, so only a wait it had taken may say so.
#[test]
fn it_says_that_it_reconnects_only_after_a_wait_was_cut_off() {
    let mut witty = Witty::stopped();
    let end = start(&witty, LONG);
    thread::sleep(Duration::from_millis(50));
    witty.serve();
    // After a failed connect, and after refusals of a request that was not taken.
    for code in ["busy", "restarting"] {
        refuse(&waits(&witty, false), code, "Later.");
    }
    let taken = waits(&witty, false);
    witty.stop();
    drop(taken);
    witty.serve();
    // Until a wait ends with a notice, that one may still be lost.
    refuse(&waits(&witty, true), "restarting", "Later.");
    notice(&waits(&witty, true));
    assert_eq!(end.recv_timeout(WAIT).unwrap().0, 2);
}

/// It would get the same reply at once, over and over.
#[test]
fn a_reply_it_cannot_read_ends_it_quietly() {
    let witty = Witty::stopped();
    let listener = UnixListener::bind(witty.socket()).unwrap();
    let end = start(&witty, LONG);
    let (mut stream, _) = listener.accept().unwrap();
    stream.write_all(b"{\"op\":\"later\"}\n").unwrap();
    assert_eq!(end.recv_timeout(WAIT), Ok(quiet()));
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err(), "it connected again");
}

/// Every connection starts as a lost one ends, so the time without a server never ends either.
#[test]
fn a_server_that_ends_every_wait_at_once_counts_as_none() {
    let witty = Witty::stopped();
    let listener = UnixListener::bind(witty.socket()).unwrap();
    let (tx, connections) = unbounded();
    thread::spawn(move || {
        for stream in listener.incoming() {
            drop(stream);
            if tx.send(()).is_err() {
                return;
            }
        }
    });
    let no_server = Duration::from_secs(1);
    let end = start(&witty, Limits { no_server, ..LONG });
    assert_eq!(end.recv_timeout(WAIT), Ok(quiet()));
    let times = connections.try_iter().count();
    assert!((2..20).contains(&times), "connected {times} times");
}

/// A server that served for a while and stops starts the time anew.
#[test]
fn a_long_wait_gives_the_next_server_the_whole_time() {
    let mut witty = Witty::start();
    let limits = Limits {
        no_server: Duration::from_secs(3),
        settled: Duration::from_millis(100),
        ..LONG
    };
    let end = start(&witty, limits);
    let taken = waits(&witty, false);
    thread::sleep(Duration::from_millis(3100));
    witty.stop();
    drop(taken);
    witty.serve();
    notice(&waits(&witty, true));
    assert_eq!(end.recv_timeout(WAIT).unwrap().0, 2);
}
