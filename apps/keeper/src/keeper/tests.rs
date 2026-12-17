#![allow(clippy::expect_used)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use crossbeam_channel::{Sender, bounded, unbounded};
use witty_protocol::TerminalId;
use witty_protocol::keeper::KEEPER_PROTO;

use super::exits::decide_server_exit;
use super::*;
use std::time::Duration;

use crate::{DECIDE_WAIT, Decision, MAX_RESTARTS, ServerEnd, UNCONNECTED_WAIT};

/// Held as the keeper holds it, over any two descriptors: its program has exited once the second (standing in for
/// the pidfd) is a pipe's read end with something written to it.
#[derive(Debug)]
struct FakeHeld {
    master: OwnedFd,
    pidfd: OwnedFd,
}

thread_local! {
    /// How many more copies a [`FakeHeld`] on this thread makes before every copy fails; `None`: no limit.
    static COPIES_LEFT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// From now on, on this test's thread, `n` more copies of held descriptors succeed and every later one fails (out
/// of descriptors, say).
fn copies_fail_after(n: usize) {
    COPIES_LEFT.with(|left| left.set(Some(n)));
}

impl Hold for FakeHeld {
    fn from_fds(master: OwnedFd, pidfd: OwnedFd) -> Self {
        Self { master, pidfd }
    }

    fn copies(&self) -> io::Result<[OwnedFd; 2]> {
        let left = COPIES_LEFT.with(std::cell::Cell::get);
        if left == Some(0) {
            return Err(io::Error::from_raw_os_error(24));
        }
        COPIES_LEFT.with(|l| l.set(left.map(|n| n - 1)));
        Ok([self.master.try_clone()?, self.pidfd.try_clone()?])
    }

    fn has_exited(&self) -> bool {
        witty_platform::wait_readable(&self.pidfd, Some(std::time::Duration::ZERO)).unwrap_or(false)
    }
}

/// What a [`FakeProcs`] did and will report, shared with the test.
#[derive(Default)]
struct ProcState {
    /// The pid the next spawn gets.
    next: u32,
    /// Every server started, by its executable.
    spawned: Vec<(u32, PathBuf)>,
    /// The environment of each server started, in the same order.
    envs: Vec<Vec<(OsString, OsString)>>,
    /// The exits the next reaps report, in order.
    exits: VecDeque<(u32, ChildExit)>,
    /// Every server sent `SIGKILL`, in order.
    killed: Vec<u32>,
}

/// Starts nothing: each spawn gets the next pid; each reap reports what the test queued.
#[derive(Clone)]
struct FakeProcs(Rc<RefCell<ProcState>>);

impl FakeProcs {
    fn new() -> Self {
        Self(Rc::new(RefCell::new(ProcState {
            next: 100,
            ..ProcState::default()
        })))
    }

    /// Queues `pid`'s exit for the next reap.
    fn exits(&self, pid: u32, exit: ChildExit) {
        self.0.borrow_mut().exits.push_back((pid, exit));
    }

    /// The next spawn gets `pid`, as if the OS reused it.
    fn next_is(&self, pid: u32) {
        self.0.borrow_mut().next = pid;
    }

    fn spawned(&self) -> Vec<(u32, PathBuf)> {
        self.0.borrow().spawned.clone()
    }

    fn envs(&self) -> Vec<Vec<(OsString, OsString)>> {
        self.0.borrow().envs.clone()
    }

    fn killed(&self) -> Vec<u32> {
        self.0.borrow().killed.clone()
    }
}

impl Processes for FakeProcs {
    fn spawn(
        &mut self,
        exe: &Path,
        _args: &[OsString],
        env: &[(OsString, OsString)],
        _log: &Path,
    ) -> io::Result<u32> {
        let mut s = self.0.borrow_mut();
        let pid = s.next;
        s.next += 1;
        s.spawned.push((pid, exe.to_path_buf()));
        s.envs.push(env.to_vec());
        Ok(pid)
    }

    fn reap(&mut self) -> io::Result<Option<(u32, ChildExit)>> {
        Ok(self.0.borrow_mut().exits.pop_front())
    }

    fn kill(&mut self, pid: u32) -> io::Result<()> {
        self.0.borrow_mut().killed.push(pid);
        Ok(())
    }
}

/// A keeper under test, the fake processes it starts and its `SIGTERM` sender.
struct Rig {
    keeper: Keeper<FakeHeld, FakeProcs>,
    procs: FakeProcs,
    term: Sender<()>,
    now: Instant,
}

/// What a connection under test receives.
struct Peer {
    conn: u64,
    out: Receiver<Out>,
    // Kept so the keeper's `flushed` stays connected, as a running writer's does.
    _flushed: Sender<()>,
}

impl Peer {
    /// Everything sent to it so far.
    fn received(&self) -> Vec<Out> {
        self.out.try_iter().collect()
    }

    /// Everything sent to it so far, without descriptors.
    fn msgs(&self) -> Vec<FromKeeper> {
        self.received().into_iter().map(|o| o.msg).collect()
    }
}

impl Rig {
    fn new() -> Self {
        let procs = FakeProcs::new();
        let (term, term_rx) = bounded(1);
        let now = Instant::now();
        Self {
            keeper: Keeper::new(procs.clone(), term_rx, now),
            procs,
            term,
            now,
        }
    }

    /// Connection `conn` from process `pid` is accepted and says `Hello` as `role`; whether it was welcomed, and the
    /// peer.
    fn hello(&mut self, conn: u64, role: Role, pid: u32) -> (bool, Peer) {
        self.hello_at(conn, role, pid, KEEPER_PROTO)
    }

    /// As [`Rig::hello`], from a peer speaking keeper protocol `proto`.
    fn hello_at(&mut self, conn: u64, role: Role, pid: u32, proto: u32) -> (bool, Peer) {
        let accepted = Event::Accepted { conn, pid };
        assert_eq!(self.keeper.on_event(accepted, self.now), Flow::Go);
        let (out_tx, out) = unbounded();
        let (flushed_tx, flushed) = bounded(0);
        let (verdict, answer) = bounded(1);
        let link = Link {
            out: out_tx,
            flushed,
        };
        let event = Event::Hello {
            conn,
            proto,
            role,
            pid,
            link,
            verdict,
        };
        assert_eq!(self.keeper.on_event(event, self.now), Flow::Go);
        let accepted = answer.try_recv().expect("a verdict");
        let peer = Peer {
            conn,
            out,
            _flushed: flushed_tx,
        };
        (accepted, peer)
    }

    fn msg(&mut self, peer: &Peer, msg: ToKeeper, fds: Vec<OwnedFd>) -> Flow {
        let event = Event::Msg {
            conn: peer.conn,
            msg,
            fds,
        };
        self.keeper.on_event(event, self.now)
    }

    /// A starter connection asks for a server; its pid.
    fn start_server(&mut self, conn: u64) -> (u32, Peer) {
        let (accepted, starter) = self.hello(conn, Role::Starter, 1);
        assert!(accepted);
        let start = ToKeeper::StartServer {
            exe: b"/bin/witty-server".to_vec(),
            args: vec![],
            env: vec![],
            log: b"/log".to_vec(),
        };
        assert_eq!(self.msg(&starter, start, vec![]), Flow::Go);
        let msgs = starter.msgs();
        let Some(FromKeeper::Started { pid }) = msgs.last() else {
            panic!("no start: {msgs:?}");
        };
        (*pid, starter)
    }

    /// `pid` exits with `exit`, and the keeper reaps it.
    fn reap(&mut self, pid: u32, exit: ChildExit) -> Flow {
        self.procs.exits(pid, exit);
        self.keeper.reap(self.now)
    }

    /// `wait` later: the exits due by then are decided, and a takeover past its bound fails, as the main loop's
    /// wake-ups do.
    fn later(&mut self, wait: Duration) -> Flow {
        self.now += wait;
        let flow = self.keeper.decide_due(self.now);
        self.keeper.expire_takeover(self.now);
        flow
    }

    /// The pids of the upgrade in progress: its old server's and its new one's.
    fn upgrade(&self) -> Option<(u32, u32)> {
        let (old, new) = self.keeper.table.takeover()?;
        Some((old.pid(), new.pid()))
    }

    /// Connection `conn` ends.
    fn gone(&mut self, conn: u64) -> Flow {
        self.keeper.on_event(Event::Gone { conn }, self.now)
    }

    /// Server `pid`, whose connection is `conn`, exits with `exit`: the keeper reaps it, then reads its
    /// connection's end, as a crash brings both.
    fn exit(&mut self, pid: u32, conn: Option<u64>, exit: ChildExit) -> Flow {
        let reaped = self.reap(pid, exit);
        match conn {
            Some(conn) if reaped == Flow::Go => self.gone(conn),
            _ => reaped,
        }
    }
}

/// How long [`Program::hung_up`] waits for a hangup.
const HANGUP_WAIT: Duration = Duration::from_secs(10);

/// A program standing in for a terminal's: [`Program::fds`] are its master and pidfd, and the master's other end
/// tells whether every copy of the master has closed (the program's hangup).
struct Program {
    /// The master's other end: reads end-of-file once every copy of the master is closed.
    slave: std::io::PipeReader,
    /// Writing here makes the pidfd say the program exited.
    exits: std::io::PipeWriter,
}

impl Program {
    /// A program, and its master and pidfd to register.
    fn new() -> (Self, Vec<OwnedFd>) {
        let (slave, master) = std::io::pipe().expect("pipe");
        let (pidfd, exits) = std::io::pipe().expect("pipe");
        let fds = vec![OwnedFd::from(master), OwnedFd::from(pidfd)];
        (Self { slave, exits }, fds)
    }

    /// Whether every copy of its master is closed: it got its hangup. It waits up to `HANGUP_WAIT` for it, and
    /// returns as soon as it arrives: a sibling test's fork (the log test re-runs the test binary) briefly holds a
    /// copy of every open descriptor until its exec closes them.
    fn hung_up(&self) -> bool {
        witty_platform::wait_readable(&self.slave, Some(HANGUP_WAIT)).unwrap_or(false)
    }

    /// Whether a copy of its master is still open: no hangup yet. It checks at once, never waiting: a sibling's
    /// fork can only make a terminal look more held, so an instant "not hung up" stays sound.
    fn held(&self) -> bool {
        !witty_platform::wait_readable(&self.slave, Some(std::time::Duration::ZERO))
            .unwrap_or(false)
    }

    /// The program exits: its pidfd says so.
    fn exit(&mut self) {
        use std::io::Write;
        self.exits.write_all(b"x").expect("write");
    }
}

#[test]
fn a_crashed_server_is_restarted_and_the_next_takes_its_terminal_over() {
    let mut rig = Rig::new();
    let (server, starter) = rig.start_server(1);
    let (accepted, s) = rig.hello(2, Role::Server, server);
    assert!(accepted);
    assert_eq!(
        s.msgs(),
        [FromKeeper::Welcome {
            proto: KEEPER_PROTO
        }]
    );
    let register = ToKeeper::Register {
        terminal: TerminalId(7),
        pid: 500,
    };
    let (_program, fds) = Program::new();
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);

    assert_eq!(rig.exit(server, Some(2), ChildExit::Signal(9)), Flow::Go);
    assert_eq!(
        starter.msgs().last(),
        Some(&FromKeeper::ServerExited { code: None })
    );
    let spawned = rig.procs.spawned();
    assert_eq!(spawned.len(), 2, "restarted: {spawned:?}");
    let restarted = spawned[1].0;

    let (accepted, s) = rig.hello(3, Role::Server, restarted);
    assert!(accepted);
    let _ = s.received();
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    let got = s.received();
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(
        got[0].msg,
        FromKeeper::Orphan {
            terminal: TerminalId(7),
            pid: 500
        }
    );
    assert_eq!(got[0].fds.len(), 2, "the orphan's copies");
    assert_eq!(got[1].msg, FromKeeper::OrphansDone);
}

/// A crashed server's two terminals held for the server restarted for them; the restarted server, connected.
fn crashed_with_two_terminals(rig: &mut Rig) -> (Peer, [Program; 2]) {
    let (server, _starter) = rig.start_server(1);
    let (accepted, s) = rig.hello(2, Role::Server, server);
    assert!(accepted);
    let (first, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(1),
        pid: 500,
    };
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    let (second, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(2),
        pid: 501,
    };
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    assert_eq!(rig.exit(server, Some(2), ChildExit::Signal(9)), Flow::Go);
    let restarted = rig.procs.spawned()[1].0;
    let (accepted, s) = rig.hello(3, Role::Server, restarted);
    assert!(accepted);
    let _ = s.received();
    (s, [first, second])
}

/// After a crash nothing would ever show a terminal held for no server, so one whose descriptors cannot be copied is
/// closed in the keeper (its program gets its hangup) and the restored layout starts a fresh shell in its place.
#[test]
fn a_terminal_whose_copies_fail_after_a_crash_is_let_go_not_moved() {
    let mut rig = Rig::new();
    let (s, [first, second]) = crashed_with_two_terminals(&mut rig);
    copies_fail_after(1);
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(
        s.msgs(),
        [
            FromKeeper::Orphan {
                terminal: TerminalId(1),
                pid: 500
            },
            FromKeeper::OrphansDone
        ]
    );
    assert_eq!(rig.msg(&s, ToKeeper::List, vec![]), Flow::Go);
    let Some(FromKeeper::Held { terminals }) = s.msgs().pop() else {
        panic!("no list");
    };
    assert_eq!(terminals.len(), 1, "{terminals:?}");
    assert_eq!(terminals[0].terminal, TerminalId(1));
    assert_eq!(terminals[0].server, rig.procs.spawned()[1].0);
    assert!(first.held(), "the copied terminal was hung up");
    assert!(second.hung_up(), "the terminal not copied was kept");

    assert_eq!(rig.reap(501, ChildExit::Code(0)), Flow::Go);
    assert!(
        s.msgs().is_empty(),
        "an exit was sent for a let-go terminal"
    );
}

#[test]
fn when_every_copy_fails_the_list_is_empty_and_ended() {
    let mut rig = Rig::new();
    let (s, [first, second]) = crashed_with_two_terminals(&mut rig);
    copies_fail_after(0);
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    assert_eq!(s.msgs(), [FromKeeper::OrphansDone]);
    assert!(first.hung_up() && second.hung_up(), "a program was kept");
    assert_eq!(rig.msg(&s, ToKeeper::List, vec![]), Flow::Go);
    let Some(FromKeeper::Held { terminals }) = s.msgs().pop() else {
        panic!("no list");
    };
    assert!(terminals.is_empty(), "{terminals:?}");
}

/// A server that closes a terminal it took over does not reap its program (it is not that server's child), so the
/// keeper answers its exit at once with no code, and the program's later exit tells it nothing more. A terminal
/// the server registered itself is its own child, whose code it reaps: its close gets no answer. A close of another
/// server's terminal does nothing.
#[test]
fn closing_a_terminal_taken_over_answers_its_exit_at_once() {
    let mut rig = Rig::new();
    let (s, [first, second]) = crashed_with_two_terminals(&mut rig);
    assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    let _ = s.received();

    let close = ToKeeper::Close {
        terminal: TerminalId(1),
    };
    assert_eq!(rig.msg(&s, close, vec![]), Flow::Go);
    assert_eq!(
        s.msgs(),
        [FromKeeper::Exited {
            terminal: TerminalId(1),
            code: None
        }]
    );
    assert!(first.hung_up(), "the closed terminal is still held");
    assert_eq!(rig.reap(500, ChildExit::Code(0)), Flow::Go);
    assert!(s.msgs().is_empty(), "a second exit for a closed terminal");

    // Its own terminal: no answer.
    let (own, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(3),
        pid: 502,
    };
    assert_eq!(rig.msg(&s, register, fds), Flow::Go);
    let close = ToKeeper::Close {
        terminal: TerminalId(3),
    };
    assert_eq!(rig.msg(&s, close, vec![]), Flow::Go);
    assert!(s.msgs().is_empty(), "an answer to closing its own terminal");
    assert!(own.hung_up(), "its own closed terminal is still held");

    // Another server's terminal: nothing, and nothing closed.
    let (other, _starter) = rig.start_server(4);
    let (accepted, o) = rig.hello(5, Role::Server, other);
    assert!(accepted);
    let (theirs, fds) = Program::new();
    let register = ToKeeper::Register {
        terminal: TerminalId(4),
        pid: 503,
    };
    assert_eq!(rig.msg(&o, register, fds), Flow::Go);
    let _ = o.received();
    let close = ToKeeper::Close {
        terminal: TerminalId(4),
    };
    assert_eq!(rig.msg(&s, close, vec![]), Flow::Go);
    assert!(
        s.msgs().is_empty(),
        "an answer to closing another's terminal"
    );
    assert!(o.msgs().is_empty(), "the owner was told of a close");
    assert!(theirs.held(), "another server's terminal was closed");
    assert!(second.held(), "an unclosed terminal was let go");
}

/// A keeper never exits on a connection's end: a starter whose connection is accepted but has not said `Hello` yet
/// would find it gone. Only the idle grace ends an empty keeper.
#[test]
fn a_starter_before_its_hello_keeps_the_keeper() {
    let mut rig = Rig::new();
    let (accepted, a) = rig.hello(1, Role::Starter, 1);
    assert!(accepted);
    let accepted = Event::Accepted { conn: 2, pid: 1 };
    assert_eq!(rig.keeper.on_event(accepted, rig.now), Flow::Go);
    assert_eq!(rig.gone(a.conn), Flow::Go);
}

#[test]
fn a_server_hello_from_a_process_the_keeper_did_not_start_is_refused() {
    let mut rig = Rig::new();
    let (accepted, s) = rig.hello(1, Role::Server, 4242);
    assert!(!accepted);
    assert!(s.msgs().is_empty(), "no welcome");
}

mod closes;
mod env;
mod exits;
mod handed_over;
mod ids;
mod list;
mod logs;
mod pending;
mod takeover;
