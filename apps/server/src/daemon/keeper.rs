//! The starter's half of the keeper (ADR-0037, #372), Linux only: `jetty-server` without arguments asks the
//! per-user `jetty-keeper` to start `jetty-server --foreground` as its child, starting the keeper first when none
//! runs, so the server's terminals can outlive a server crash. Elsewhere the server starts itself in the
//! background, as `daemonize` did before the keeper.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use jetty_platform::{
    SeqStream, connect_at, keeper_log_in, keeper_socket_in, launch, own_euid, recv_with_fds,
    send_with_fds, seq_connect_at, socket_path_in, wait_readable,
};
use jetty_protocol::keeper::{
    FromKeeper, KEEPER_MAX_FDS, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
};

use super::{DAEMON_POLL, ServerExit, Started, child_args, take_over_args, wait_for_start};
use crate::state_lock::pause_until;

/// Why a start through the keeper did not happen.
#[derive(Debug)]
pub(crate) enum KeeperStartError {
    /// No working keeper took the start, so no server was started through it: the keeper was not found or failed
    /// to start, did not answer in time, speaks another protocol or runs as another user, the start could not be
    /// sent (an environment over the packet cap, say), or the keeper closed or answered nonsense before saying
    /// whether it started the server. The server can start without a keeper.
    NoKeeper(anyhow::Error),
    /// The start itself failed: this executable cannot be located, or the keeper could not start it
    /// (`StartFailed`, with its text). Starting it another way would fail the same.
    Failed(anyhow::Error),
}

/// Asks the keeper (started first if none runs, [`ensure_keeper`]) to start this executable as
/// `jetty-server --foreground --keeper` with [`child_args`], this process's whole environment and `log`, then waits
/// for that server as [`wait_for_start`] does: until it answers on the server socket in `runtime`, or the keeper says
/// it exited (`ServerExited`). The whole start, the keeper's included, ends at `deadline`; a start the keeper has
/// not answered by then is a server still starting.
///
/// # Errors
/// See [`KeeperStartError`].
pub(crate) fn start_server(
    runtime: &Path,
    state: &Path,
    log: &Path,
    deadline: Instant,
) -> Result<Started, KeeperStartError> {
    let exe = std::env::current_exe()
        .context("locate own executable")
        .map_err(KeeperStartError::Failed)?;
    let no_keeper = KeeperStartError::NoKeeper;
    let keeper = ensure_keeper(runtime, state, deadline).map_err(no_keeper)?;
    let start = ToKeeper::StartServer {
        exe: exe.into_os_string().into_vec(),
        args: child_args(log, true)
            .into_iter()
            .map(OsString::into_vec)
            .collect(),
        env: std::env::vars_os()
            .map(|(name, value)| (name.into_vec(), value.into_vec()))
            .collect(),
        log: log.as_os_str().to_owned().into_vec(),
    };
    send(&keeper, &start)
        .context("ask the keeper to start the server")
        .map_err(no_keeper)?;
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    let answer = recv_by(&keeper, &mut buf, deadline)
        .context("the keeper's answer to the start")
        .map_err(no_keeper)?;
    match answer {
        Waited::Msg(FromKeeper::Started { .. }) => {}
        Waited::Msg(FromKeeper::StartFailed { text }) => {
            return Err(KeeperStartError::Failed(anyhow!(
                "the keeper did not start the server: {text}"
            )));
        }
        Waited::Msg(other) => {
            return Err(no_keeper(anyhow!(
                "the keeper answered the start with {}",
                other.name()
            )));
        }
        Waited::Closed => {
            return Err(no_keeper(anyhow!(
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
        |d| pause_until(deadline, d),
    ))
}

/// The starter's exit code when another upgrade is in progress (`EX_TEMPFAIL`): the window asks again after it.
pub(crate) const EXIT_BUSY: u8 = launch::TAKE_OVER_BUSY;
/// How long the starter waits for the upgrade it asked for to end, once the keeper started the newer server. The
/// servers bound every step themselves (the state part and `Released` 10 s each, the terminals from the keeper 2 s,
/// the older server's exit 5 s and its locks 10 s): this only keeps the starter from waiting forever on a keeper
/// that never answers.
const TAKE_OVER_WAIT: Duration = Duration::from_secs(60);

/// How an upgrade a starter asked for ended (`jetty-server --take-over`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TookOver {
    /// The newer build's server took over; the keeper's line saying so.
    Done(String),
    /// Another upgrade is in progress: ask again after it.
    Busy,
    /// It did not happen, and why. A server may run all the same: the older one, which serves on, or the newer
    /// one, when there was none to take over from.
    Failed(String),
}

impl TookOver {
    /// The starter's exit code: 0, [`EXIT_BUSY`], or 1.
    pub(crate) fn exit_code(&self) -> u8 {
        match self {
            Self::Done(_) => 0,
            Self::Busy => EXIT_BUSY,
            Self::Failed(_) => 1,
        }
    }

    /// The one line the starter prints on stdout.
    pub(crate) fn line(&self) -> String {
        match self {
            Self::Done(text) | Self::Failed(text) => text.clone(),
            Self::Busy => "an upgrade is already in progress".to_owned(),
        }
    }
}

/// Asks the keeper (started first if none runs) to start this executable as an upgrade's newer server
/// ([`take_over_args`], with this process's whole environment and `log`), then waits, up to [`TAKE_OVER_WAIT`], for
/// the upgrade to end ([`wait_took_over`]).
pub(crate) fn take_over(runtime: &Path, state: &Path, log: &Path) -> TookOver {
    // The windows relaunch as the client beside the new server (`upgrade::new_client`): without it nothing is asked.
    if let Err(line) = crate::upgrade::new_client() {
        return TookOver::Failed(line);
    }
    let deadline = Instant::now() + super::DAEMON_WAIT;
    let started = std::env::current_exe()
        .context("locate own executable")
        .and_then(|exe| {
            let keeper = ensure_keeper(runtime, state, deadline)?;
            let start = ToKeeper::StartServer {
                exe: exe.into_os_string().into_vec(),
                args: take_over_args(log)
                    .into_iter()
                    .map(OsString::into_vec)
                    .collect(),
                env: std::env::vars_os()
                    .map(|(name, value)| (name.into_vec(), value.into_vec()))
                    .collect(),
                log: log.as_os_str().to_owned().into_vec(),
            };
            send(&keeper, &start).context("ask the keeper to start the new server")?;
            Ok(keeper)
        });
    let keeper = match started {
        Ok(keeper) => keeper,
        Err(e) => return TookOver::Failed(format!("{e:#}")),
    };
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    match recv_by(&keeper, &mut buf, deadline) {
        Ok(Waited::Msg(FromKeeper::Started { .. })) => {}
        Ok(Waited::Msg(FromKeeper::StartFailed { text })) => {
            return TookOver::Failed(format!("the keeper did not start the new server: {text}"));
        }
        Ok(Waited::Msg(other)) => {
            return TookOver::Failed(format!(
                "the keeper answered the start with {}",
                other.name()
            ));
        }
        Ok(Waited::Closed) => {
            return TookOver::Failed("the keeper closed the connection".to_owned());
        }
        Ok(Waited::Out) => {
            return TookOver::Failed("the keeper did not answer the start".to_owned());
        }
        Err(e) => return TookOver::Failed(format!("{e:#}")),
    }
    let deadline = Instant::now() + TAKE_OVER_WAIT;
    wait_took_over(|| recv_by(&keeper, &mut buf, deadline))
}

/// What the keeper's messages to the starter of an upgrade, read by `next`, come to: its `TakeOverDone` either way,
/// or `Busy`; the new server exiting before either (`ServerExited`, which the keeper sends before its
/// `TakeOverDone`) is a failure, and so are the keeper closing and the wait running out. Anything else is looked
/// past.
fn wait_took_over(mut next: impl FnMut() -> anyhow::Result<Waited>) -> TookOver {
    loop {
        return match next() {
            Ok(Waited::Msg(FromKeeper::TakeOverDone { ok: true, text })) => TookOver::Done(text),
            Ok(Waited::Msg(FromKeeper::TakeOverDone { ok: false, text })) => TookOver::Failed(text),
            Ok(Waited::Msg(FromKeeper::Busy)) => TookOver::Busy,
            Ok(Waited::Msg(FromKeeper::ServerExited { code })) => TookOver::Failed(format!(
                "the new server exited before it took over ({})",
                ServerExit { code }
            )),
            Ok(Waited::Msg(_)) => continue,
            Ok(Waited::Closed) => TookOver::Failed("the keeper closed the connection".to_owned()),
            Ok(Waited::Out) => {
                TookOver::Failed(format!("the upgrade did not end within {TAKE_OVER_WAIT:?}"))
            }
            Err(e) => TookOver::Failed(format!("{e:#}")),
        };
    }
}

/// A connection to the keeper listening in `runtime` that has said `Hello` as a starter and been welcomed. When
/// the connect fails, or the keeper closes before its `Welcome` (it was exiting: its last connection had gone, or
/// it had been idle), the keeper is started unless one this call started is still starting, and the hello is tried
/// again every [`DAEMON_POLL`] until `deadline`. A keeper started here that finds another holding the lock exits
/// 0 at once, so one is started again while the other finishes exiting.
///
/// # Errors
/// The keeper refuses our protocol version (naming both), its socket belongs to another user, a keeper started
/// here failed (`state`'s `keeper.log` may say why), or none answered within the wait.
pub(crate) fn ensure_keeper(
    runtime: &Path,
    state: &Path,
    deadline: Instant,
) -> anyhow::Result<SeqStream> {
    let socket = keeper_socket_in(runtime);
    let mut started: Option<Child> = None;
    loop {
        let why = match hello(&socket, deadline) {
            Ok(HelloAnswer::Welcome(stream)) => return Ok(stream),
            Ok(HelloAnswer::Refused { keeper_proto }) => bail!(
                "the keeper speaks keeper protocol {keeper_proto}, this jetty-server {KEEPER_PROTO}; \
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
            started = Some(spawn_keeper()?);
        }
        if !pause_until(deadline, DAEMON_POLL) {
            bail!(
                "no keeper answered in time: {why:#}; see {}",
                keeper_log_in(state).display()
            );
        }
    }
}

/// How a keeper answered a hello.
enum HelloAnswer {
    /// It welcomed us: a starter's connection.
    Welcome(SeqStream),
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
fn hello(socket: &Path, deadline: Instant) -> anyhow::Result<HelloAnswer> {
    let stream = seq_connect_at(socket)?;
    let uid = stream.peer_uid().context("the keeper's user")?;
    if uid != own_euid() {
        return Ok(HelloAnswer::Stranger { uid });
    }
    send(
        &stream,
        &ToKeeper::Hello {
            proto: KEEPER_PROTO,
            role: Role::Starter,
        },
    )?;
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    match recv_by(&stream, &mut buf, deadline)? {
        Waited::Msg(FromKeeper::Welcome { .. }) => Ok(HelloAnswer::Welcome(stream)),
        Waited::Msg(FromKeeper::Refused { keeper_proto }) => {
            Ok(HelloAnswer::Refused { keeper_proto })
        }
        Waited::Msg(other) => bail!("the keeper answered a hello with {}", other.name()),
        Waited::Closed => bail!("the keeper closed the connection before its welcome"),
        Waited::Out => bail!("the keeper did not answer a hello"),
    }
}

/// Starts `jetty-keeper`, beside this executable if it is there, else from `PATH` (as the client finds
/// `jetty-server`). Its stdin, stdout and stderr are `/dev/null`, so it holds none of this process's pipes open (a
/// client reading this process's stderr to its end would otherwise wait for the keeper); every other descriptor
/// here is close-on-exec. It is not put in a process group: it leaves this session itself (`setsid`), which a group
/// leader cannot. It runs in `/`, so it pins no folder of this process for its whole life. It outlives this process,
/// which only checks whether it has exited ([`Child::try_wait`]).
fn spawn_keeper() -> anyhow::Result<Child> {
    let program = launch::sibling_binary(launch::KEEPER_PROGRAM);
    Command::new(&program)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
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

/// Sends `msg` to the keeper as one packet.
///
/// # Errors
/// The message is over the packet cap, or the send failed.
fn send(stream: &SeqStream, msg: &ToKeeper) -> anyhow::Result<()> {
    let bytes = encode(msg)?;
    send_with_fds(stream, &bytes, &[]).context("send to the keeper")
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
mod tests {
    #![allow(clippy::expect_used)]

    use std::time::Duration;

    use jetty_platform::seq_listen_at;

    use super::*;

    /// What the starter makes of the keeper's messages after `Started`, given in order.
    fn outcome(said: Vec<Waited>) -> TookOver {
        let mut said = said.into_iter();
        wait_took_over(|| Ok(said.next().unwrap_or(Waited::Out)))
    }

    /// The starter's outcome: the keeper's `TakeOverDone` either way, `Busy`, and the new server exiting before a
    /// success (the keeper says so before its `TakeOverDone`) are each told apart; anything else is looked past.
    #[test]
    fn the_starter_tells_each_end_of_an_upgrade_apart() {
        let done = |ok, text: &str| {
            Waited::Msg(FromKeeper::TakeOverDone {
                ok,
                text: text.into(),
            })
        };
        assert_eq!(
            outcome(vec![
                Waited::Msg(FromKeeper::ServersDone),
                done(true, "took over 3 terminals")
            ]),
            TookOver::Done("took over 3 terminals".into())
        );
        assert_eq!(outcome(vec![Waited::Msg(FromKeeper::Busy)]), TookOver::Busy);
        assert_eq!(
            outcome(vec![done(false, "no running server")]),
            TookOver::Failed("no running server".into())
        );
        let exited = outcome(vec![
            Waited::Msg(FromKeeper::ServerExited { code: Some(1) }),
            done(true, "too late"),
        ]);
        assert!(
            matches!(&exited, TookOver::Failed(why) if why.contains("exit status: 1")),
            "{exited:?}"
        );
        assert!(matches!(outcome(vec![Waited::Closed]), TookOver::Failed(_)));
        assert!(matches!(outcome(vec![]), TookOver::Failed(_)));
        // Each its own exit code, for the window that runs the starter.
        let codes = [
            TookOver::Done(String::new()).exit_code(),
            TookOver::Busy.exit_code(),
            TookOver::Failed(String::new()).exit_code(),
        ];
        assert_eq!(codes, [0, EXIT_BUSY, 1]);
    }

    /// A packet the starter cannot read (a newer keeper's message, say) is skipped: the answer after it is read.
    #[test]
    fn a_packet_the_starter_cannot_read_is_skipped() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("keeper.sock");
        let listener = seq_listen_at(&path).expect("listen");
        let starter = seq_connect_at(&path).expect("connect");
        let keeper = listener.accept().expect("accept");
        send_with_fds(&keeper, &[0x7f, 0x01], &[]).expect("send");
        let answer = encode(&FromKeeper::Started { pid: 7 }).expect("encode");
        send_with_fds(&keeper, &answer, &[]).expect("send");
        let mut buf = vec![0u8; KEEPER_MAX_PACKET];
        let deadline = Instant::now() + Duration::from_secs(10);
        match recv_by(&starter, &mut buf, deadline) {
            Ok(Waited::Msg(FromKeeper::Started { pid: 7 })) => {}
            Ok(Waited::Msg(other)) => panic!("read {}", other.name()),
            Ok(_) => panic!("no message"),
            Err(e) => panic!("{e:#}"),
        }
    }
}
