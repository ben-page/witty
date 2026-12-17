//! `witty-keeper`: the per-user keeper (ADR-0037). It starts every server as its child, is a subreaper, and holds
//! a copy of each terminal's PTY master and a handle on its program, so a server that crashes is replaced at once
//! and the new server takes the terminals over. It never reads or writes a PTY.
//!
//! Run without arguments. Its first act is to close every descriptor above 2 it inherited (listed from
//! `/proc/self/fd`): a pipe or socket its starter left open across `exec` would otherwise stay open for the
//! keeper's whole life, and reach every server it starts. How many it closed is logged once its log is up.
//!
//! One keeper runs per user: it takes `<runtime>/keeper.lock` (`<runtime>` is `$XDG_RUNTIME_DIR/witty`, where
//! `server.sock` lives). A keeper that finds the lock held waits up to 2 s for it, since a keeper on its way out
//! holds it through its last 1 s of sending; if the lock is still held then, the other keeper is the one, and this
//! one exits 0. It then leaves its starter's session (`setsid`), becomes a child subreaper, and listens on
//! `<runtime>/keeper.sock` (`SOCK_SEQPACKET`; the keeper protocol, `witty_protocol::keeper`). Its stdout and
//! stderr go to `$XDG_STATE_HOME/witty/keeper.log` (over 1 MiB at a start, it becomes `keeper.log.1`); a starter
//! gives it that log as its stdout and stderr already, so an error before then is kept too.
//!
//! Every connection must come from our own user. It says `Hello` first, within 2 s, and is welcomed in the lower
//! of its keeper protocol version and the keeper's, which it speaks from then on (only version 0 gets `Refused`):
//! a server the keeper restarts after an install may be a newer build. A starter may only ask to start a server
//! (`StartServer`, or `StartServerEnv`); a connection may speak as a server only if its process is a server the
//! keeper started and still runs. Either may list the terminals held (`List`) and the servers running
//! (`ListServers`: each with the takeover protocol and build it said in `ServerInfo`, 0 and empty if it said none,
//! in start order). A `List` is answered in parts that each fit a packet: from version 3, `HeldMore` parts of 2048
//! terminals and a final `Held` with the rest; a peer of an older version, which cannot read parts, gets one `Held`
//! of the first 2048 (logged at `warn` when it is cut). A message the role does not allow is logged at `warn` and
//! closes the connection; a packet that is not one message the keeper knows is skipped (logged at `warn`), and the
//! connection goes on. A message is never sent on a connection whose version is older than the message.
//!
//! An upgrade: a new server sends `TakeOver`. The keeper pairs it with the running server started first that said in
//! `ServerInfo` it can hand over (a takeover protocol above 0) and is not on its way out, creates a `SOCK_SEQPACKET`
//! socketpair, and sends the old server `HandoffRequested` (with the new client's path) and one end, the new server
//! `HandoffChannel` (with the old server's pid) and the other. One upgrade runs at a time: another `TakeOver` meanwhile
//! is answered `Busy`, as is the starter that started its server, which retries after it; a repeat from the upgrade's
//! own new server is ignored. With no server to pair (or one not connected in protocol 2, or no socketpair), the new
//! server and its starter get `TakeOverDone` saying it failed, and neither server is marked on its way out. The new
//! server takes the old one's terminals (`TakeTerminals`: an `Orphan` item for each, then `OrphansDone`, left out when
//! a copy failed so that the new server aborts; only the upgrade's new server, from its old one) and reports the end
//! (`TakeOverResult`), which its starter gets as `TakeOverDone`. If the old server exits meanwhile, nothing is
//! restarted: its terminals go to the new server. If the new server exits before it reports, the old server keeps
//! everything and the starter gets `TakeOverDone` saying it failed. However the upgrade fails, two kinds of terminals
//! moved from the old server are let go instead, the counts logged: those it closed meanwhile (it never closes them
//! again), and all of them if it exited with code 0 (it stopped, and nobody wants them). The keeper waits on no peer:
//! an upgrade whose new server never reports ends when that server exits, or `TAKEOVER_BOUND` after its `TakeOver`,
//! when it fails as above and the keeper sends the new server `SIGKILL`.
//!
//! Every server is known by its pid and its place in start order, never its pid alone, since a pid is free once its
//! process is reaped: a server started with a dead one's pid is no part of that one's upgrade, owns none of its
//! terminals (they are orphans, for it to take as any server may), and is untouched when that one's exit is decided. A
//! connection belongs to the server its process was when it was accepted.
//!
//! On a request for orphans the keeper first reaps any children that have already exited. The answer waits
//! for the exit decisions pending then, within each exit's original deadline. The first live, connected
//! requester takes each program once. A reply near the server's
//! own two-second wait may arrive late, putting that program in "Recovered" outside its saved layout.
//!
//! After a crash, the restarted server takes the terminals held (`TakeOrphans`: an `Orphan` item for each, then an
//! `Ended` item for each exit kept for it, then `OrphansDone`). A terminal whose descriptors cannot be copied (the
//! keeper is at its descriptor limit) is let go, not moved: nothing would ever show a terminal held for no server,
//! so it is closed here (its program gets its hangup), left out of the list, and its place in the layout restores
//! with a fresh shell.
//!
//! A server's `Close` lets go of a terminal it owns. A close of a terminal it does not own does nothing, but one by the
//! old server of an upgrade, of a terminal moved from it, counts if that upgrade fails (above). A terminal it took over
//! (after a crash or in an upgrade) is not its child, so it can never reap the program's exit code: its close is
//! answered at once with `Exited` and no code. A terminal it registered itself gets no answer: it reaps that code
//! itself.
//!
//! `End` is retired: no build sends it, and the keeper ignores one an older build's server does.
//!
//! A server runs with exactly its starter's environment, never the keeper's own, and in `/`, as the keeper itself
//! does once its starter has started it there. `StartServer` carries the environment in its packet, so it is capped
//! by the packet's size; `StartServerEnv` (version 3) carries it in a memory file beside the packet, read from its
//! start (the starter's write left the file's shared offset at its end) and refused over 16 MiB. An environment that
//! cannot be read is a failed start (`StartFailed`).
//!
//! When a server exits, its starter (if still connected) is told (`ServerExited`). What then happens to its
//! terminals is decided once every message it sent before dying has been handled: once each of its connections has
//! ended (at most 2 s), or, if it never had one accepted, 500 ms later. Then every terminal held whose program has
//! exited (one the dead server reaped but never closed) is dropped, its end kept for the next server with no code.
//! A server that exits with code 0 meant to: it is never restarted, and every terminal it still owns is let go (its
//! program gets its hangup), the count logged. One that exits with code 4 (`SERVER_HANDED_OVER`) handed itself over in
//! an upgrade: it normally owns nothing by then, and if the upgrade failed after that, what it was given back is kept,
//! as after a crash. A server that crashed (any other exit) or handed over, and left terminals held or exits kept for
//! the next server with no other server running, is restarted at once, with the command line and environment it was
//! started with, up to 3 times in 600 s; past that the terminals stay held for the next server started. An orphan's
//! exit is sent to the server that took it over (`Exited`); one that exits while no running server owns it has its
//! exit kept (the last 64) and told to the next server that takes the orphans (`Ended`; a server of an older version
//! cannot be told, and the count is logged). `SIGTERM` (logout) stops restarts, and a pending `SIGTERM` is applied
//! before any server's exit is decided; once it has come and no server runs (then, or when the last one exits),
//! nothing can take the terminals over, so every one is let go (its program gets its hangup) and the kept exits are
//! forgotten.
//!
//! The keeper exits 0, removing `keeper.sock`, once it holds no terminal, keeps no exit and runs no server: when its
//! last server or orphan exits, when a start fails, on `SIGTERM` with no server running, and after its idle grace:
//! 6 s with no event from any connection (its arrival, a message or its end; or since the keeper started). A
//! connection's end never ends the keeper by itself: a starter connected but not yet welcomed would find it gone, so
//! the grace counts from the last connection's end instead. Before it exits it gives its connections up to 1 s to
//! send what is queued, and only then lets go of the lock, so a keeper started meanwhile finds it held, never a
//! socket about to be removed.
//!
//! Log level: `WITTY_LOG` (`error`, `warn`, `info`, `debug`, `trace`; default `info`).
//!
//! Threads: `witty-keeper-accept`; per connection `witty-keeper-read-<n>` (decodes, checks the role) and
//! `witty-keeper-write-<n>` (all writes to the socket); `witty-keeper-signals` (`SIGCHLD` and `SIGTERM`); and the
//! main thread, which owns the table and every decision. The main thread also reaps (`waitid` on any child,
//! never blocking) and starts the servers, so `Command::spawn`'s own wait for a child whose `exec` failed never
//! races a reap.

use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use crossbeam_channel::{Sender, bounded, unbounded};
use signal_hook::consts::{SIGCHLD, SIGTERM};
use witty_keeper_app::{Held, Keeper, OsProcesses, accept_loop, open_append};
use witty_platform::{
    LockError, become_subreaper, close_inherited_fds, create_private_dir_all, keeper_log_in,
    keeper_socket_in, lock_file, new_session, redirect_stdout_stderr, runtime_dir, seq_listen_at,
    state_dir,
};

const USAGE: &str = "usage: witty-keeper";
/// The single-instance lock, in the runtime folder.
const LOCK_NAME: &str = "keeper.lock";
/// A log over this many bytes at a start becomes `keeper.log.1`.
const LOG_MAX: u64 = 1024 * 1024;
/// How long the exiting keeper waits for its connections' last messages to be sent.
const EXIT_FLUSH: Duration = Duration::from_secs(1);
/// How long a keeper waits for `keeper.lock` while another keeper holds it: a keeper on its way out holds it
/// through its [`EXIT_FLUSH`], well inside this.
const KEEPER_LOCK_WAIT: Duration = Duration::from_secs(2);

fn main() -> anyhow::Result<ExitCode> {
    // First: nothing is open yet that is worth keeping, and no thread has started.
    let inherited = close_inherited_fds();
    if std::env::args_os().len() > 1 {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    }
    let runtime = runtime_dir().context("find the runtime folder")?;
    let lock_path = runtime.join(LOCK_NAME);
    let lock = match lock_file(&lock_path, KEEPER_LOCK_WAIT) {
        Ok(lock) => lock,
        // Another keeper runs, and kept running through the wait: it is the one.
        Err(LockError::Busy) => return Ok(ExitCode::SUCCESS),
        Err(e) => return Err(e).with_context(|| format!("lock {}", lock_path.display())),
    };
    init_log(&state_dir().context("find the state folder")?)?;
    match inherited {
        Ok(closed) => tracing::info!(closed, "closed the descriptors the keeper inherited"),
        Err(e) => tracing::warn!(error = %e, "the inherited descriptors were not closed"),
    }
    if let Err(e) = new_session() {
        // Only a process group leader cannot; it keeps its starter's session, which works all the same.
        tracing::warn!(error = %e, "the keeper stays in its starter's session");
    }
    become_subreaper().context("become a child subreaper")?;
    // The handlers come before the socket: a starter may signal the keeper as soon as it can connect, and a
    // `SIGTERM` before them would end it by the default action, leaving `keeper.sock` behind.
    let (child_tx, child_rx) = bounded(1);
    let (term_tx, term_rx) = bounded(1);
    spawn_signals(child_tx, term_tx)?;
    let socket = keeper_socket_in(&runtime);
    let listener = seq_listen_at(&socket)?;

    let (events_tx, events_rx) = unbounded();
    thread::Builder::new()
        .name("witty-keeper-accept".into())
        .spawn(move || accept_loop(&listener, &events_tx))
        .context("spawn the accept thread")?;
    tracing::info!(pid = std::process::id(), "keeper started");

    let mut keeper: Keeper<Held, _> = Keeper::new(OsProcesses, term_rx, Instant::now());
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
    let level = std::env::var("WITTY_LOG")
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

/// Starts `witty-keeper-signals`: each `SIGCHLD` and `SIGTERM` becomes a wake-up on its channel (`bounded(1)`, so
/// any number of signals before the main thread looks cost one).
fn spawn_signals(child: Sender<()>, term: Sender<()>) -> anyhow::Result<()> {
    let mut signals = signal_hook::iterator::Signals::new([SIGCHLD, SIGTERM])
        .context("register signal handlers")?;
    thread::Builder::new()
        .name("witty-keeper-signals".into())
        .spawn(move || {
            for sig in signals.forever() {
                let wake = if sig == SIGCHLD { &child } else { &term };
                let _ = wake.try_send(());
            }
        })
        .context("spawn the signals thread")?;
    Ok(())
}
