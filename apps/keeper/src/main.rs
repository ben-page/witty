//! `jetty-keeper`: the per-user keeper (ADR-0037). It starts every server as its child, is a subreaper, and holds
//! a copy of each terminal's PTY master and a handle on its program, so a server that crashes is replaced at once
//! and the new server takes the terminals over. It never reads or writes a PTY.
//!
//! Run without arguments. One keeper runs per user: it takes `<runtime>/keeper.lock` (`<runtime>` is
//! `$XDG_RUNTIME_DIR/jetty`, where `server.sock` lives), and a second keeper finds it held and exits 0 at once.
//! It then leaves its starter's session (`setsid`), becomes a child subreaper, and listens on
//! `<runtime>/keeper.sock` (`SOCK_SEQPACKET`; the keeper protocol, `jetty_protocol::keeper`). Its stdout and
//! stderr go to `$XDG_STATE_HOME/jetty/keeper.log` (over 1 MiB at a start, it becomes `keeper.log.1`).
//!
//! Every connection must come from our own user. It says `Hello` first, within 2 s; another protocol version gets
//! `Refused`. A starter may only ask to start a server (`StartServer`); a connection may speak as a server only if
//! its process is a server the keeper started and still runs. Either may list the terminals held. A message the
//! role does not allow is logged at `warn` and closes the connection.
//!
//! A server runs with exactly its starter's environment (sent in `StartServer`), never the keeper's own, and in `/`,
//! as the keeper itself does once its starter has started it there.
//!
//! When a server exits, its starter (if still connected) is told (`ServerExited`). A server that left terminals
//! held is restarted at once, with the command line and environment it was started with, up to 3 times in 600 s;
//! past that the terminals stay held for the next server started. An orphan's exit is sent to the server that took
//! it over, and dropped (logged at `info`) before any has. `SIGTERM` (logout) stops restarts, and a pending
//! `SIGTERM` is applied before any server's exit is decided. The keeper exits, removing `keeper.sock`, once it
//! holds no terminal and runs no server: when its last server or orphan exits, on `SIGTERM`, when its last
//! connection closes, and after 6 s with no connection at all.
//!
//! Log level: `JETTY_LOG` (`error`, `warn`, `info`, `debug`, `trace`; default `info`).
//!
//! Threads: `jetty-keeper-accept`; per connection `jetty-keeper-read-<n>` (decodes, checks the role) and
//! `jetty-keeper-write-<n>` (all writes to the socket); `jetty-keeper-signals` (`SIGCHLD` and `SIGTERM`); and the
//! main thread, which owns the table and every decision. The main thread also reaps (`waitid` on any child,
//! never blocking) and starts the servers, so `Command::spawn`'s own wait for a child whose `exec` failed never
//! races a reap.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use crossbeam_channel::{Receiver, Sender, bounded, never, select, unbounded};
use jetty_keeper_app::{Decision, Table, allows};
use jetty_platform::{
    ChildExit, LockError, ProcessHandle, SeqListener, SeqStream, become_subreaper,
    create_private_dir_all, keeper_log_in, keeper_socket_in, lock_file, new_session, own_euid,
    reap_any, recv_with_fds, redirect_stdout_stderr, runtime_dir, send_with_fds, seq_listen_at,
    state_dir, wait_readable,
};
use jetty_protocol::keeper::{
    FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
};
use signal_hook::consts::{SIGCHLD, SIGTERM};

const USAGE: &str = "usage: jetty-keeper";
/// The single-instance lock, in the runtime folder.
const LOCK_NAME: &str = "keeper.lock";
/// A log over this many bytes at a start becomes `keeper.log.1`.
const LOG_MAX: u64 = 1024 * 1024;
/// How long a new connection has to say `Hello`.
const HELLO_WAIT: Duration = Duration::from_secs(2);
/// How long a keeper with nothing held and no server waits, after the last connection it saw, before it exits: a
/// keeper started for a start that never came, or whose only callers listed and left. Three hello waits, so a
/// connection accepted just before has said `Hello` (or been closed) well before it.
const IDLE_GRACE: Duration = HELLO_WAIT.saturating_mul(3);
/// How long the exiting keeper waits for its connections' last messages to be sent.
const EXIT_FLUSH: Duration = Duration::from_secs(1);
/// The pause after a failed `accept` (out of descriptors, say) before the next.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);
/// The most descriptors any message to the keeper carries (`Register`'s two).
const MAX_FDS: usize = 2;

fn main() -> anyhow::Result<ExitCode> {
    if std::env::args_os().len() > 1 {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    }
    let runtime = runtime_dir().context("find the runtime folder")?;
    let lock_path = runtime.join(LOCK_NAME);
    let lock = match lock_file(&lock_path, Duration::ZERO) {
        Ok(lock) => lock,
        // Another keeper runs: it is the one.
        Err(LockError::Busy) => return Ok(ExitCode::SUCCESS),
        Err(e) => return Err(e).with_context(|| format!("lock {}", lock_path.display())),
    };
    init_log(&state_dir().context("find the state folder")?)?;
    if let Err(e) = new_session() {
        // Only a process group leader cannot; it keeps its starter's session, which works all the same.
        tracing::warn!(error = %e, "the keeper stays in its starter's session");
    }
    become_subreaper().context("become a child subreaper")?;
    let socket = keeper_socket_in(&runtime);
    let listener = seq_listen_at(&socket)?;

    let (events_tx, events_rx) = unbounded();
    let (child_tx, child_rx) = bounded(1);
    let (term_tx, term_rx) = bounded(1);
    spawn_signals(child_tx, term_tx)?;
    thread::Builder::new()
        .name("jetty-keeper-accept".into())
        .spawn(move || accept_loop(&listener, &events_tx))
        .context("spawn the accept thread")?;
    tracing::info!(pid = std::process::id(), "keeper started");

    let mut keeper = Keeper::new(term_rx);
    keeper.run(events_rx, &child_rx);

    // No connection reaches this keeper from now on; the lock goes last, so a keeper started meanwhile finds it
    // held, never a socket this one is about to remove.
    if let Err(e) = std::fs::remove_file(&socket) {
        tracing::warn!(error = %e, "keeper.sock not removed");
    }
    keeper.flush(Instant::now() + EXIT_FLUSH);
    tracing::info!("keeper exits: nothing held and no server");
    drop(lock);
    Ok(ExitCode::SUCCESS)
}

/// Points stdout and stderr (so panic output too) at the keeper's log in `state` and logs there.
fn init_log(state: &Path) -> anyhow::Result<()> {
    create_private_dir_all(state).with_context(|| format!("create {}", state.display()))?;
    let path = keeper_log_in(state);
    let rotated = rotate_log(&path);
    let file = open_append(&path).with_context(|| format!("open log {}", path.display()))?;
    redirect_stdout_stderr(&file).context("point stdout and stderr at the log")?;
    let level = std::env::var("JETTY_LOG")
        .ok()
        .and_then(|v| v.parse::<tracing::Level>().ok())
        .unwrap_or(tracing::Level::INFO);
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_ansi(false)
        .with_thread_names(true)
        .with_writer(std::io::stderr)
        .init();
    if let Err(e) = rotated {
        tracing::warn!(error = %e, "keeper.log not rotated");
    }
    Ok(())
}

/// Renames a log over [`LOG_MAX`] bytes to `<path>.1`, replacing an older one. Anything that is not a regular
/// file is left alone.
fn rotate_log(path: &Path) -> std::io::Result<()> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(());
    };
    if !meta.is_file() || meta.len() <= LOG_MAX {
        return Ok(());
    }
    let mut old = path.as_os_str().to_owned();
    old.push(".1");
    std::fs::rename(path, old)
}

/// Opens `path` for appending, creating it private to the user.
fn open_append(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

/// Starts `jetty-keeper-signals`: each `SIGCHLD` and `SIGTERM` becomes a wake-up on its channel (`bounded(1)`, so
/// any number of signals before the main thread looks cost one).
fn spawn_signals(child: Sender<()>, term: Sender<()>) -> anyhow::Result<()> {
    let mut signals = signal_hook::iterator::Signals::new([SIGCHLD, SIGTERM])
        .context("register signal handlers")?;
    thread::Builder::new()
        .name("jetty-keeper-signals".into())
        .spawn(move || {
            for sig in signals.forever() {
                let wake = if sig == SIGCHLD { &child } else { &term };
                let _ = wake.try_send(());
            }
        })
        .context("spawn the signals thread")?;
    Ok(())
}

/// Accepts connections for good: each from our own user gets its reader and writer threads.
fn accept_loop(listener: &SeqListener, events: &Sender<Event>) {
    let euid = own_euid();
    let mut next = 0u64;
    loop {
        let stream = match listener.accept() {
            Ok(stream) => stream,
            Err(e) => {
                tracing::warn!(error = %e, "accept failed");
                thread::sleep(ACCEPT_RETRY);
                continue;
            }
        };
        match stream.peer_uid() {
            Ok(uid) if uid == euid => {}
            Ok(uid) => {
                tracing::warn!(uid, "refused a connection from another user");
                continue;
            }
            Err(e) => {
                tracing::warn!(error = %e, "refused a connection whose user is unknown");
                continue;
            }
        }
        let pid = match stream.peer_pid() {
            Ok(pid) => pid,
            Err(e) => {
                tracing::warn!(error = %e, "refused a connection whose process is unknown");
                continue;
            }
        };
        next += 1;
        if let Err(e) = start_connection(next, stream, pid, events.clone()) {
            tracing::warn!(conn = next, error = %e, "no threads for a connection");
        }
        // Restarts the idle grace, so a keeper never exits under a connection still saying `Hello`.
        let _ = events.send(Event::Accepted);
    }
}

/// Starts connection `conn`'s writer, then its reader.
fn start_connection(
    conn: u64,
    stream: SeqStream,
    pid: u32,
    events: Sender<Event>,
) -> std::io::Result<()> {
    let stream = Arc::new(stream);
    let (out_tx, out_rx) = unbounded();
    let (flushed_tx, flushed_rx) = bounded(0);
    let writes = Arc::clone(&stream);
    thread::Builder::new()
        .name(format!("jetty-keeper-write-{conn}"))
        .spawn(move || write_loop(&writes, &out_rx, flushed_tx))?;
    let link = Link {
        out: out_tx,
        flushed: flushed_rx,
    };
    thread::Builder::new()
        .name(format!("jetty-keeper-read-{conn}"))
        .spawn(move || read_loop(conn, &stream, pid, link, &events))?;
    Ok(())
}

/// One message to send, with the descriptors that travel beside it (closed here once sent).
struct Out {
    msg: FromKeeper,
    fds: Vec<OwnedFd>,
}

impl Out {
    fn plain(msg: FromKeeper) -> Self {
        Self {
            msg,
            fds: Vec::new(),
        }
    }
}

/// The main thread's end of a connection's writer: sending on `out` queues a message; `flushed` disconnects once
/// the writer has stopped.
struct Link {
    out: Sender<Out>,
    flushed: Receiver<()>,
}

/// Sends every queued message until the last sender is dropped or the peer is gone. `_flushed` drops on return.
#[allow(clippy::needless_pass_by_value)] // owned so that it drops when the writer stops
fn write_loop(stream: &SeqStream, out: &Receiver<Out>, _flushed: Sender<()>) {
    for Out { msg, fds } in out {
        let bytes = match encode(&msg) {
            Ok(bytes) => bytes,
            Err(e) => {
                tracing::error!(error = %e, ?msg, "a message to send cannot be encoded");
                continue;
            }
        };
        let borrowed: Vec<BorrowedFd<'_>> = fds.iter().map(AsFd::as_fd).collect();
        if let Err(e) = send_with_fds(stream, &bytes, &borrowed) {
            tracing::debug!(error = %e, "the peer is gone");
            return;
        }
    }
}

/// What a connection's reader (or the accept thread) tells the main thread.
enum Event {
    /// The accept thread took a connection.
    Accepted,
    /// The connection said `Hello` in our protocol. The main thread answers `verdict` (`false`: the reader closes
    /// the connection) and, when it accepts, keeps `link` and sends `Welcome`.
    Hello {
        conn: u64,
        role: Role,
        pid: u32,
        link: Link,
        verdict: Sender<bool>,
    },
    /// A message the connection's role allows, with its descriptors.
    Msg {
        conn: u64,
        msg: ToKeeper,
        fds: Vec<OwnedFd>,
    },
    /// The connection is closed.
    Gone { conn: u64 },
}

/// Reads connection `conn` (from process `pid`): the `Hello` within [`HELLO_WAIT`], then each message its role
/// allows, until it closes or breaks a rule.
fn read_loop(conn: u64, stream: &SeqStream, pid: u32, link: Link, events: &Sender<Event>) {
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    match wait_readable(stream, Some(HELLO_WAIT)) {
        Ok(true) => {}
        Ok(false) => {
            tracing::info!(conn, pid, "no hello in time; closing");
            return;
        }
        Err(e) => {
            tracing::warn!(conn, pid, error = %e, "closing");
            return;
        }
    }
    let role = match read_msg(stream, &mut buf) {
        Ok(Some((ToKeeper::Hello { proto, role }, _))) if proto == KEEPER_PROTO => role,
        Ok(Some((ToKeeper::Hello { proto, .. }, _))) => {
            tracing::info!(conn, pid, proto, "refused a hello in another protocol");
            let _ = link.out.send(Out::plain(FromKeeper::Refused {
                keeper_proto: KEEPER_PROTO,
            }));
            return;
        }
        Ok(Some((msg, _))) => {
            tracing::warn!(
                conn,
                pid,
                ?msg,
                "the first message was not a hello; closing"
            );
            return;
        }
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(conn, pid, error = %e, "closing");
            return;
        }
    };
    let (verdict_tx, verdict_rx) = bounded(1);
    let hello = Event::Hello {
        conn,
        role,
        pid,
        link,
        verdict: verdict_tx,
    };
    if events.send(hello).is_err() || verdict_rx.recv() != Ok(true) {
        return;
    }
    loop {
        match read_msg(stream, &mut buf) {
            Ok(Some((msg, fds))) => {
                if !allows(role, &msg) {
                    tracing::warn!(
                        conn,
                        pid,
                        ?role,
                        ?msg,
                        "a message this role may not send; closing"
                    );
                    break;
                }
                if events.send(Event::Msg { conn, msg, fds }).is_err() {
                    break;
                }
            }
            Ok(None) => break,
            Err(e) => {
                tracing::warn!(conn, pid, error = %e, "closing");
                break;
            }
        }
    }
    let _ = events.send(Event::Gone { conn });
}

/// Reads one message and its descriptors; `None` when the peer has closed.
///
/// # Errors
/// The read failed, the packet is not one message, or it carries another number of descriptors than the
/// message says.
fn read_msg(
    stream: &SeqStream,
    buf: &mut [u8],
) -> anyhow::Result<Option<(ToKeeper, Vec<OwnedFd>)>> {
    let (n, fds) = recv_with_fds(stream, buf, MAX_FDS).context("receive")?;
    if n == 0 && fds.is_empty() {
        return Ok(None);
    }
    let msg: ToKeeper = decode(&buf[..n])?;
    if fds.len() != msg.fd_count() {
        bail!(
            "{msg:?} carried {} descriptors, not {}",
            fds.len(),
            msg.fd_count()
        );
    }
    Ok(Some((msg, fds)))
}

/// What the keeper holds for a terminal: its PTY master copy and a handle on its program.
#[derive(Debug)]
struct Held {
    master: OwnedFd,
    process: ProcessHandle,
}

/// A connection that said `Hello` and was accepted.
struct Conn {
    role: Role,
    pid: u32,
    link: Link,
}

/// Whether the main loop goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Go,
    Exit,
}

/// The main thread's state: the table and the connections.
struct Keeper {
    table: Table<Held>,
    /// `SIGTERM`'s wake-ups.
    term: Receiver<()>,
    /// When the last event from a connection arrived (or the keeper started): the idle grace counts from it.
    last_seen: Instant,
    conns: HashMap<u64, Conn>,
    /// The latest server connection of each running server, by pid.
    server_conns: HashMap<u32, u64>,
    /// The starter connection that asked for each running server, by the server's pid.
    starters: HashMap<u32, u64>,
}

impl Keeper {
    fn new(term: Receiver<()>) -> Self {
        Self {
            table: Table::new(),
            term,
            last_seen: Instant::now(),
            conns: HashMap::new(),
            server_conns: HashMap::new(),
            starters: HashMap::new(),
        }
    }

    /// Handles events, children's exits and `SIGTERM` until the keeper has nothing left.
    fn run(&mut self, events: Receiver<Event>, child: &Receiver<()>) {
        let mut events = events;
        let term = self.term.clone();
        loop {
            // With nothing held and no server, the keeper exits once no connection has come for the grace.
            let idle = if self.table.is_empty() {
                crossbeam_channel::at(self.last_seen + IDLE_GRACE)
            } else {
                never()
            };
            let flow = select! {
                recv(events) -> event => if let Ok(event) = event {
                    self.on_event(event)
                } else {
                    // Only the accept thread's end: it never returns, so it panicked.
                    tracing::error!("the accept thread has stopped; no new connections");
                    events = never();
                    Flow::Go
                },
                recv(child) -> _ => self.reap(),
                recv(term) -> _ => {
                    tracing::info!("SIGTERM: a server that exits from now on is not restarted");
                    self.table.stop_restarts();
                    self.exit_if_empty()
                },
                recv(idle) -> _ => {
                    tracing::info!("idle: nothing held, no server and no connection");
                    Flow::Exit
                },
            };
            if flow == Flow::Exit {
                return;
            }
        }
    }

    /// Lets every writer send what is queued, waiting for them until `deadline`.
    fn flush(self, deadline: Instant) {
        for (_, conn) in self.conns {
            let Link { out, flushed } = conn.link;
            drop(out);
            // Disconnected once the writer stops; a peer that does not read is left at the deadline.
            let _ = flushed.recv_deadline(deadline);
        }
    }

    fn send(&self, conn: u64, msg: FromKeeper) {
        if let Some(c) = self.conns.get(&conn) {
            let _ = c.link.out.send(Out::plain(msg));
        }
    }

    fn on_event(&mut self, event: Event) -> Flow {
        self.last_seen = Instant::now();
        match event {
            Event::Accepted => Flow::Go,
            Event::Hello {
                conn,
                role,
                pid,
                link,
                verdict,
            } => {
                let accepted = role == Role::Starter || self.table.is_server(pid);
                if accepted {
                    let _ = link.out.send(Out::plain(FromKeeper::Welcome {
                        proto: KEEPER_PROTO,
                    }));
                    if role == Role::Server {
                        self.server_conns.insert(pid, conn);
                    }
                    self.conns.insert(conn, Conn { role, pid, link });
                    tracing::info!(conn, pid, ?role, "connected");
                } else {
                    tracing::warn!(
                        conn,
                        pid,
                        "a server hello from a process the keeper did not start; closing"
                    );
                }
                let _ = verdict.send(accepted);
                Flow::Go
            }
            Event::Msg { conn, msg, fds } => self.on_msg(conn, msg, fds),
            Event::Gone { conn } => {
                if let Some(c) = self.conns.remove(&conn) {
                    tracing::info!(conn, pid = c.pid, role = ?c.role, "disconnected");
                    if self.server_conns.get(&c.pid) == Some(&conn) {
                        self.server_conns.remove(&c.pid);
                    }
                    self.starters.retain(|_, &mut starter| starter != conn);
                }
                // The last caller of a keeper with nothing to do has gone.
                if self.conns.is_empty() {
                    self.exit_if_empty()
                } else {
                    Flow::Go
                }
            }
        }
    }

    fn on_msg(&mut self, conn: u64, msg: ToKeeper, fds: Vec<OwnedFd>) -> Flow {
        let Some(c) = self.conns.get(&conn) else {
            return Flow::Go;
        };
        let peer = c.pid;
        let out = c.link.out.clone();
        let from_server = matches!(
            msg,
            ToKeeper::Register { .. } | ToKeeper::Close { .. } | ToKeeper::TakeOrphans
        );
        if from_server && !self.table.is_server(peer) {
            // The server exited after sending it: what it held is already the next server's.
            tracing::warn!(
                conn,
                pid = peer,
                ?msg,
                "from a server that has exited; ignored"
            );
            return Flow::Go;
        }
        match msg {
            ToKeeper::StartServer {
                exe,
                args,
                env,
                log,
            } => {
                return self.start_server(conn, exe, args, env, log);
            }
            ToKeeper::Register { terminal, pid } => {
                let Ok([master, pidfd]) = <[OwnedFd; 2]>::try_from(fds) else {
                    // The reader checked the count.
                    tracing::error!(conn, "a register without its two descriptors");
                    return Flow::Go;
                };
                let held = Held {
                    master,
                    process: ProcessHandle::from_owned(pidfd),
                };
                tracing::info!(
                    server = peer,
                    terminal = terminal.0,
                    pid,
                    "holding a terminal"
                );
                self.table.register(peer, terminal, pid, held);
            }
            ToKeeper::Close { terminal } => {
                if self.table.close(peer, terminal).is_some() {
                    tracing::info!(server = peer, terminal = terminal.0, "closed a terminal");
                } else {
                    tracing::debug!(
                        server = peer,
                        terminal = terminal.0,
                        "close of a terminal not held for it"
                    );
                }
            }
            ToKeeper::TakeOrphans => {
                for (terminal, pid, held) in self.table.take_orphans(peer) {
                    match (held.master.try_clone(), held.process.try_clone()) {
                        (Ok(master), Ok(pidfd)) => {
                            tracing::info!(
                                server = peer,
                                terminal = terminal.0,
                                pid,
                                "handed over an orphan"
                            );
                            let _ = out.send(Out {
                                msg: FromKeeper::Orphan { terminal, pid },
                                fds: vec![master, pidfd],
                            });
                        }
                        (Err(e), _) | (_, Err(e)) => {
                            tracing::error!(terminal = terminal.0, error = %e, "an orphan's descriptors cannot be copied");
                        }
                    }
                }
                let _ = out.send(Out::plain(FromKeeper::OrphansDone));
            }
            ToKeeper::List => {
                let _ = out.send(Out::plain(FromKeeper::Held {
                    terminals: self.table.held(),
                }));
            }
            // The reader lets no second hello through.
            ToKeeper::Hello { .. } => {}
        }
        Flow::Go
    }

    /// Starts a server for starter `conn`, with the starter's environment `env`, and answers it.
    fn start_server(
        &mut self,
        conn: u64,
        exe: Vec<u8>,
        args: Vec<Vec<u8>>,
        env: Vec<(Vec<u8>, Vec<u8>)>,
        log: Vec<u8>,
    ) -> Flow {
        let exe = PathBuf::from(OsString::from_vec(exe));
        let args: Vec<OsString> = args.into_iter().map(OsString::from_vec).collect();
        let env: Vec<(OsString, OsString)> = env
            .into_iter()
            .map(|(k, v)| (OsString::from_vec(k), OsString::from_vec(v)))
            .collect();
        let log = PathBuf::from(OsString::from_vec(log));
        match spawn_server(&exe, &args, &env, &log) {
            Ok(pid) => {
                tracing::info!(pid, exe = %exe.display(), "started a server");
                self.table.server_started(pid, exe, args, env, log);
                self.starters.insert(pid, conn);
                self.send(conn, FromKeeper::Started { pid });
                Flow::Go
            }
            Err(e) => {
                let text = format!("start {}: {e}", exe.display());
                tracing::warn!(%text, "a server did not start");
                self.send(conn, FromKeeper::StartFailed { text });
                self.exit_if_empty()
            }
        }
    }

    /// Reaps every child that has exited (never waiting) and acts on each.
    fn reap(&mut self) -> Flow {
        loop {
            match reap_any() {
                Ok(Some((pid, exit))) => {
                    if self.on_exit(pid, exit) == Flow::Exit {
                        return Flow::Exit;
                    }
                }
                Ok(None) => return Flow::Go,
                Err(e) => {
                    tracing::error!(error = %e, "reaping failed");
                    return Flow::Go;
                }
            }
        }
    }

    fn on_exit(&mut self, pid: u32, exit: ChildExit) -> Flow {
        let code = match exit {
            ChildExit::Code(code) => Some(code),
            ChildExit::Signal(_) => None,
        };
        if !self.table.is_server(pid) {
            if let Some((server, terminal)) = self.table.orphan_exited(pid) {
                if let Some(&conn) = self.server_conns.get(&server) {
                    self.send(conn, FromKeeper::Exited { terminal, code });
                } else {
                    tracing::info!(
                        terminal = terminal.0,
                        ?exit,
                        "an orphan exited; its server is not connected"
                    );
                }
            } else {
                tracing::info!(pid, ?exit, "reaped an orphan no server is told about");
            }
            return self.exit_if_empty();
        }
        tracing::info!(pid, ?exit, "a server exited");
        self.server_conns.remove(&pid);
        if let Some(conn) = self.starters.remove(&pid) {
            self.send(conn, FromKeeper::ServerExited { code });
        }
        match decide_server_exit(&mut self.table, &self.term, pid, Instant::now()) {
            Decision::Restart {
                exe,
                args,
                env,
                log,
            } => {
                match spawn_server(&exe, &args, &env, &log) {
                    Ok(new) => {
                        tracing::warn!(
                            crashed = pid,
                            pid = new,
                            "restarted the server: it left terminals"
                        );
                        self.table.server_started(new, exe, args, env, log);
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "the server did not restart; its terminals stay held");
                    }
                }
                Flow::Go
            }
            Decision::Wait => {
                tracing::info!("no restart; what is held stays held");
                Flow::Go
            }
            Decision::Exit => Flow::Exit,
        }
    }

    fn exit_if_empty(&self) -> Flow {
        if self.table.is_empty() {
            Flow::Exit
        } else {
            Flow::Go
        }
    }
}

/// Starts a server: its own process group, exactly the environment `env` (its starter's, none of the keeper's),
/// in `/` (it uses no relative path, and a shell starts in its own folder or the home folder, so a server long-lived
/// as the keeper pins no folder of a starter), stdin from `/dev/null`, stdout and stderr appended to `log`. Only its pid is kept: the `Child` is dropped (that
/// neither kills nor waits), and the server is reaped through `reap_any`, which a `Child::wait` would race.
fn spawn_server(
    exe: &Path,
    args: &[OsString],
    env: &[(OsString, OsString)],
    log: &Path,
) -> std::io::Result<u32> {
    let (out, err) = log_stdio(log);
    let child = Command::new(exe)
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .current_dir("/")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()?;
    Ok(child.id())
}

/// A server's stdout and stderr: the log at `path`, or `/dev/null` (with a warning) when it cannot be opened, so
/// a bad log never stops a start.
fn log_stdio(path: &Path) -> (Stdio, Stdio) {
    match open_append(path).and_then(|log| Ok((log.try_clone()?, log))) {
        Ok((out, err)) => (out.into(), err.into()),
        Err(e) => {
            tracing::warn!(log = %path.display(), error = %e, "no server log; its output is discarded");
            (Stdio::null(), Stdio::null())
        }
    }
}

/// Server `pid` has exited at `now`: what to do. A `SIGTERM` waiting on `term` is applied first: `select!` picks
/// among ready arms at random, so at logout the server's exit may be handled before the keeper's own `SIGTERM`, and
/// that server must not be restarted.
fn decide_server_exit<H>(
    table: &mut Table<H>,
    term: &Receiver<()>,
    pid: u32,
    now: Instant,
) -> Decision {
    if term.try_recv().is_ok() {
        tracing::info!("SIGTERM: a server that exits from now on is not restarted");
        table.stop_restarts();
    }
    table.server_exited(pid, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crashed_with_a_terminal() -> Table<&'static str> {
        let mut table = Table::new();
        table.server_started(10, "/bin/server".into(), vec![], vec![], "/log".into());
        table.register(10, jetty_protocol::TerminalId(1), 100, "t1");
        table
    }

    #[test]
    fn a_pending_sigterm_is_applied_before_a_server_exit_is_decided() {
        // `select!` picks a ready arm at random: at logout the server's exit may be handled before the keeper's
        // own SIGTERM. The pending SIGTERM must still stop the restart.
        let (term_tx, term_rx) = bounded(1);
        term_tx.try_send(()).unwrap();
        let mut table = crashed_with_a_terminal();
        assert_eq!(
            decide_server_exit(&mut table, &term_rx, 10, Instant::now()),
            Decision::Wait
        );
        assert!(term_rx.try_recv().is_err(), "the SIGTERM was taken");

        // No SIGTERM: the crash restarts the server.
        let mut table = crashed_with_a_terminal();
        assert!(matches!(
            decide_server_exit(&mut table, &term_rx, 10, Instant::now()),
            Decision::Restart { .. }
        ));
    }
}
