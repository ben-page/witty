//! The starter's half of the keeper (ADR-0037, #372), Linux only: `witty-server` without arguments asks the
//! per-user `witty-keeper` to start `witty-server --foreground` as its child, starting the keeper first when none
//! runs, so the server's terminals can outlive a server crash. A keeper started here gets a systemd scope of its own
//! where there are scopes, and every server it starts runs there too; one that already runs stays where it is.
//! On other platforms the server starts itself in the background, as `daemonize` did before the keeper.

use std::ffi::OsString;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use anyhow::{Context, anyhow, bail};
use witty_platform::{
    SeqStream, connect_at, keeper_log_in, keeper_socket_in, launch, memfd_of, own_euid,
    recv_with_fds, send_with_fds, seq_connect_at, socket_path_in, wait_readable,
};
use witty_protocol::keeper::{
    Environment, FromKeeper, KEEPER_MAX_FDS, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper,
    decode, encode, encode_env,
};

use super::scope::ServerScope;
use super::{DAEMON_POLL, ServerExit, Started, child_args, wait_for_start};
use crate::log::{KeeperArg, open_append};
use crate::state_lock::pause_until;

mod take_over;

pub(crate) use take_over::{TookOver, take_over};

/// Why a start through the keeper did not happen.
#[derive(Debug)]
pub(crate) enum KeeperStartError {
    /// No working keeper took the start, and nothing was asked of one: the keeper was not found or failed to start,
    /// did not answer its hello in time, speaks another protocol or runs as another user, or the start could not be
    /// made or sent (an environment over an older keeper's packet cap, say). No server was started through it, so
    /// the server can start without a keeper.
    NoKeeper(anyhow::Error),
    /// The start was sent, but the keeper did not say whether it started the server: the receive failed, or the
    /// keeper closed or answered nonsense before its `Started` or `StartFailed`. A server it started may still
    /// answer, so a start without the keeper waits for that first, or the two race for the state folder.
    Unanswered(anyhow::Error),
    /// The start itself failed: this executable cannot be located, or the keeper could not start it
    /// (`StartFailed`, with its text). Starting it another way would fail the same.
    Failed(anyhow::Error),
}

/// Asks the keeper (started first if none runs, [`ensure_keeper`]) to start this executable as
/// `witty-server --foreground --keeper` with [`child_args`], this process's whole environment and `log`
/// ([`start_request`]), then waits for that server as [`wait_for_start`] does: until it answers on the server socket
/// in `runtime`, or the keeper says it exited (`ServerExited`). A keeper started here runs in `scope`. The whole start,
/// the keeper's included, ends at `deadline`; a start the keeper has not answered by then is a server still starting.
/// Only a keeper started here close to `deadline` can pass it, by up to [`PLACE_LIMIT`](witty_platform::PLACE_LIMIT):
/// its placement has a limit of its own.
///
/// # Errors
/// See [`KeeperStartError`].
pub(crate) fn start_server(
    runtime: &Path,
    state: &Path,
    log: &Path,
    scope: &ServerScope,
    deadline: &mut Instant,
) -> Result<Started, KeeperStartError> {
    let exe = std::env::current_exe()
        .context("locate own executable")
        .map_err(KeeperStartError::Failed)?;
    let no_keeper = KeeperStartError::NoKeeper;
    let (keeper, proto) = ensure_keeper(runtime, state, scope, deadline).map_err(no_keeper)?;
    let (start, fds) = start_request(
        proto,
        exe.into_os_string().into_vec(),
        os_bytes(child_args(log, KeeperArg::Started)),
        own_env(),
        log.as_os_str().to_owned().into_vec(),
    )
    .map_err(no_keeper)?;
    send(&keeper, &start, &fds)
        .context("ask the keeper to start the server")
        .map_err(no_keeper)?;
    drop(fds);
    let unanswered = KeeperStartError::Unanswered;
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    let answer = recv_by(&keeper, &mut buf, *deadline)
        .context("the keeper's answer to the start")
        .map_err(unanswered)?;
    match answer {
        Waited::Msg(FromKeeper::Started { .. }) => {}
        Waited::Msg(FromKeeper::StartFailed { text }) => {
            return Err(KeeperStartError::Failed(anyhow!(
                "the keeper did not start the server: {text}"
            )));
        }
        Waited::Msg(other) => {
            return Err(unanswered(anyhow!(
                "the keeper answered the start with {}",
                other.name()
            )));
        }
        Waited::Closed => {
            return Err(unanswered(anyhow!(
                "the keeper closed the connection before it answered the start; see {}",
                keeper_log_in(state).display()
            )));
        }
        Waited::Out => return Ok(Started::StillStarting),
    }
    let socket = socket_path_in(runtime);
    let mut exits = ExitWatch {
        keeper: &keeper,
        buf,
        open: true,
    };
    Ok(wait_for_start(
        || connect_at(&socket).is_ok(),
        || exits.poll(),
        |d| pause_until(*deadline, d),
    ))
}

/// The start of a server, as the keeper speaking `proto` (its `Welcome`) takes it, and the descriptors that go beside
/// it: the server executable `exe` with `args`, its environment `env` and its `log`, all as OS bytes. A keeper of
/// version 3 or later gets `StartServerEnv`, the environment encoded in a close-on-exec memory file, its one
/// descriptor, so an environment of any size to `KEEPER_MAX_ENV` starts; an older keeper gets `StartServer`, the
/// environment in the packet. A memory file that cannot be made falls back to `StartServer` too, logged at `warn`:
/// a small environment still starts. Both starters, the usual one and the upgrade's, send it.
///
/// # Errors
/// The environment cannot be encoded for the memory file: it is over `KEEPER_MAX_ENV`. Or no memory file could be
/// made and the start is over `KEEPER_MAX_PACKET` without one: the error names both, so the starter's line gives the
/// memory file's failure, not only the packet's size.
pub(crate) fn start_request(
    proto: u32,
    exe: Vec<u8>,
    args: Vec<Vec<u8>>,
    env: Environment,
    log: Vec<u8>,
) -> anyhow::Result<(ToKeeper, Vec<OwnedFd>)> {
    start_request_with(proto, exe, args, env, log, memfd_of)
}

/// [`start_request`], its memory file made by `memfd`.
fn start_request_with(
    proto: u32,
    exe: Vec<u8>,
    args: Vec<Vec<u8>>,
    env: Environment,
    log: Vec<u8>,
    memfd: impl FnOnce(&[u8]) -> std::io::Result<OwnedFd>,
) -> anyhow::Result<(ToKeeper, Vec<OwnedFd>)> {
    let mut no_memfd = None;
    if takes_env_file(proto) {
        let bytes = encode_env(&env).context("encode the server's environment")?;
        match memfd(&bytes) {
            Ok(fd) => return Ok((ToKeeper::StartServerEnv { exe, args, log }, vec![fd])),
            Err(e) => no_memfd = Some(e),
        }
    }
    let start = ToKeeper::StartServer {
        exe,
        args,
        env,
        log,
    };
    if let Some(memfd_err) = no_memfd {
        if let Err(too_large) = encode(&start) {
            return Err(anyhow::Error::new(memfd_err)
                .context("make a memory file for the server's environment")
                .context(format!(
                    "{too_large}, and the environment has no memory file"
                )));
        }
        tracing::warn!(
            error = %memfd_err,
            "no memory file for the server's environment: it goes in the start's packet"
        );
    }
    Ok((start, Vec::new()))
}

/// Whether a keeper speaking `proto` takes `StartServerEnv`.
fn takes_env_file(proto: u32) -> bool {
    let start = ToKeeper::StartServerEnv {
        exe: Vec::new(),
        args: Vec::new(),
        log: Vec::new(),
    };
    start.since() <= proto
}

/// This process's whole environment, as OS bytes.
fn own_env() -> Environment {
    std::env::vars_os()
        .map(|(name, value)| (name.into_vec(), value.into_vec()))
        .collect()
}

/// `args` as OS bytes.
fn os_bytes(args: Vec<OsString>) -> Vec<Vec<u8>> {
    args.into_iter().map(OsString::into_vec).collect()
}

/// A connection to the keeper listening in `runtime` that has said `Hello` as a starter and been welcomed, and the
/// keeper protocol it speaks (the lower of its `Welcome` and this build's). When the connect fails, or the keeper
/// closes before its `Welcome` (it was exiting: it had nothing left, or it had been idle), the keeper is started in
/// `scope` unless one this call started is still starting, and the hello is tried again every [`DAEMON_POLL`] until
/// `deadline`. A keeper started here that finds another holding the lock waits up to 2 s for it (an exiting keeper lets
/// go well within that) and runs; only if the other still holds it then does it exit 0, and one is started again.
///
/// # Errors
/// The keeper refuses our protocol version (naming both), its socket belongs to another user, a keeper started
/// here failed (`state`'s `keeper.log` may say why), or none answered within the wait.
pub(crate) fn ensure_keeper(
    runtime: &Path,
    state: &Path,
    scope: &ServerScope,
    deadline: &mut Instant,
) -> anyhow::Result<(SeqStream, u32)> {
    let socket = keeper_socket_in(runtime);
    let mut started: Option<Child> = None;
    loop {
        let why = match hello(&socket, *deadline, own_euid) {
            Ok(HelloAnswer::Welcome(stream, proto)) => return Ok((stream, proto)),
            Ok(HelloAnswer::Refused { keeper_proto }) => bail!(
                "the keeper speaks keeper protocol {keeper_proto}, this witty-server {KEEPER_PROTO}; \
                 stop the keeper (and its servers) to start this version's"
            ),
            Ok(HelloAnswer::Stranger { uid }) => {
                bail!("{} belongs to user {uid}, not this one", socket.display())
            }
            Err(why) => why,
        };
        let starting = match started.as_mut().map(Child::try_wait) {
            None => false,
            Some(Ok(None)) => true,
            // Another keeper held the lock; it may be exiting.
            Some(Ok(Some(status))) if status.success() => false,
            Some(Ok(Some(status))) => bail!(
                "the keeper exited at start ({status}); see {}",
                keeper_log_in(state).display()
            ),
            Some(Err(e)) => return Err(e).context("check on the keeper started"),
        };
        if !starting {
            #[cfg(feature = "test-hooks")]
            if started.is_none() {
                // Both starters have to choose to launch before either keeper listens.
                witty_server_app::test_hooks::hold_keeper(deadline)?;
            }
            let program = launch::sibling_binary(launch::KEEPER_PROGRAM);
            started = Some(spawn_keeper_at(&program, &keeper_log_in(state), scope)?);
        }
        if !pause_until(*deadline, DAEMON_POLL) {
            bail!(
                "no keeper answered in time: {why:#}; see {}",
                keeper_log_in(state).display()
            );
        }
    }
}

/// How a keeper answered a hello.
enum HelloAnswer {
    /// It welcomed us: a starter's connection, and the protocol it speaks (the lower of the keeper's and ours).
    Welcome(SeqStream, u32),
    /// It speaks another keeper protocol.
    Refused { keeper_proto: u32 },
    /// The socket's listener runs as another user.
    Stranger { uid: u32 },
}

/// Connects to the keeper at `socket` and says `Hello` as a starter, waiting for the answer until `deadline`.
///
/// # Errors
/// Nothing to connect to, the keeper closed before answering or did not answer by `deadline`, or the exchange
/// failed: every one worth another try.
fn hello(
    socket: &Path,
    deadline: Instant,
    starter_uid: impl FnOnce() -> u32,
) -> anyhow::Result<HelloAnswer> {
    let stream = seq_connect_at(socket)?;
    let uid = stream.peer_uid().context("the keeper's user")?;
    if uid != starter_uid() {
        return Ok(HelloAnswer::Stranger { uid });
    }
    send(
        &stream,
        &ToKeeper::Hello {
            proto: KEEPER_PROTO,
            role: Role::Starter,
        },
        &[],
    )?;
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    match recv_by(&stream, &mut buf, deadline)? {
        Waited::Msg(FromKeeper::Welcome { proto }) => {
            Ok(HelloAnswer::Welcome(stream, proto.min(KEEPER_PROTO)))
        }
        Waited::Msg(FromKeeper::Refused { keeper_proto }) => {
            Ok(HelloAnswer::Refused { keeper_proto })
        }
        Waited::Msg(other) => bail!("the keeper answered a hello with {}", other.name()),
        Waited::Closed => bail!("the keeper closed the connection before its welcome"),
        Waited::Out => bail!("the keeper did not answer a hello"),
    }
}

/// Starts the keeper `program` (`witty-keeper`, beside this executable if it is there, else from `PATH`, as the client
/// finds `witty-server`) in `scope`. Its stdout and stderr are `log` (`keeper.log`, opened to append, private to the
/// user), so what it says before it sets up its own log is kept; when `log` cannot be opened, they are `/dev/null` and
/// it starts all the same. Its stdin is `/dev/null`. It holds none of this process's pipes open (a client reading this
/// process's stderr to its end would otherwise wait for the keeper); every other descriptor here is close-on-exec. It
/// is not put in a process group: it leaves this session itself (`setsid`), which a group leader cannot. It runs in
/// `/`, so it pins no folder of this process for its whole life. It outlives this process, which only checks whether it
/// has exited ([`Child::try_wait`]).
fn spawn_keeper_at(program: &Path, log: &Path, scope: &ServerScope) -> anyhow::Result<Child> {
    let (out, err) = match open_append(log).and_then(|file| Ok((file.try_clone()?, file))) {
        Ok((out, err)) => (Stdio::from(out), Stdio::from(err)),
        Err(_) => (Stdio::null(), Stdio::null()),
    };
    let mut keeper = Command::new(program);
    keeper
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    scope
        .spawn(&mut keeper)
        .with_context(|| format!("start {}", program.display()))
}

/// The server's exit as the keeper reports it (`ServerExited`), read without waiting.
struct ExitWatch<'a> {
    keeper: &'a SeqStream,
    buf: Vec<u8>,
    /// Whether the keeper may still say something: after it closed the connection, or sent what cannot be read,
    /// it is not asked again, and the server socket alone tells how the start went.
    open: bool,
}

impl ExitWatch<'_> {
    /// The server's exit, once the keeper has said it.
    fn poll(&mut self) -> Option<ServerExit> {
        while self.open {
            match recv_by(self.keeper, &mut self.buf, Instant::now()) {
                Ok(Waited::Msg(FromKeeper::ServerExited { code })) => {
                    return Some(ServerExit { code });
                }
                // Nothing else is sent to a starter; whatever it is, look past it.
                Ok(Waited::Msg(_)) => {}
                Ok(Waited::Out) => return None,
                Ok(Waited::Closed) | Err(_) => self.open = false,
            }
        }
        None
    }
}

/// What the keeper said, if anything, by a deadline.
enum Waited {
    Msg(FromKeeper),
    /// It closed the connection.
    Closed,
    /// It said nothing by the deadline.
    Out,
}

/// Sends `msg` to the keeper as one packet, with `fds` beside it.
///
/// # Errors
/// The message is over the packet cap, or the send failed.
fn send(stream: &SeqStream, msg: &ToKeeper, fds: &[OwnedFd]) -> anyhow::Result<()> {
    let bytes = encode(msg)?;
    let fds: Vec<_> = fds.iter().map(AsFd::as_fd).collect();
    send_with_fds(stream, &bytes, &fds).context("send to the keeper")
}

/// The keeper's next message, waiting until `deadline` (a deadline passed checks once, without waiting). A packet
/// that is not one message without descriptors (a newer keeper's message, say) is skipped, logged at `warn`.
///
/// # Errors
/// The wait or the receive failed.
fn recv_by(stream: &SeqStream, buf: &mut [u8], deadline: Instant) -> anyhow::Result<Waited> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if !wait_readable(stream, Some(left)).context("wait for the keeper")? {
            return Ok(Waited::Out);
        }
        let (n, fds) = match recv_with_fds(stream, buf, KEEPER_MAX_FDS) {
            Ok(got) => got,
            // Too long or too many descriptors: the packet is consumed and its descriptors closed.
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                tracing::warn!(error = %e, "skipped a packet from the keeper that cannot be read");
                continue;
            }
            Err(e) => return Err(e).context("receive from the keeper"),
        };
        if n == 0 && fds.is_empty() {
            return Ok(Waited::Closed);
        }
        match decode::<FromKeeper>(&buf[..n]) {
            Ok(msg) if fds.len() == msg.fd_count() => return Ok(Waited::Msg(msg)),
            Ok(msg) => tracing::warn!(
                msg = msg.name(),
                fds = fds.len(),
                "skipped a message from the keeper with the wrong descriptors"
            ),
            Err(e) => {
                tracing::warn!(error = %e, "skipped a packet from the keeper that cannot be read");
            }
        }
    }
}

#[cfg(test)]
mod tests;
