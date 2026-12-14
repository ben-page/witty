//! The window's [`UpgradePort`] (ADR-0037): the keeper's answers about servers and their terminals, the starter
//! (`jetty-server --take-over`), and the relaunch (`relaunch`). The keeper is only asked, never started: with none
//! running, no server can hand over and the window offers Restart Now.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use jetty_platform::{
    ProcFs, ProcessHandle, SeqStream, keeper_socket_in, launch, own_euid, recv_with_fds,
    send_with_fds, seq_connect_at, wait_readable,
};
use jetty_protocol::keeper::{
    FromKeeper, KEEPER_MAX_FDS, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
};
use jetty_ui::{Relaunch, ServerSeen, TakeOver, UpgradePort};

/// How long the window waits for the starter: past its own bounds (2 s to reach or start the keeper and have it start
/// the new server, then 60 s for the upgrade to end), with room to spare. When it passes, the starter is killed and
/// the upgrade counts as failed.
const STARTER_WAIT: Duration = Duration::from_secs(75);

/// How long one question to the keeper may take, its hello included.
const KEEPER_ASK_WAIT: Duration = Duration::from_secs(2);

/// The keeper in the runtime folder `runtime` (`None`: no keeper can be reached), the starter beside this
/// executable, and the `exec`.
pub(crate) struct KeeperUpgrade {
    runtime: Option<PathBuf>,
}

impl KeeperUpgrade {
    pub(crate) fn new(runtime: Option<PathBuf>) -> Self {
        Self { runtime }
    }

    /// Asks the keeper `question`, folding its answers with `take` (see [`ask_keeper`]).
    fn ask<T: Default>(
        &self,
        question: &ToKeeper,
        take: impl Fn(&FromKeeper, &mut T) -> Option<()>,
    ) -> anyhow::Result<T> {
        let runtime = self.runtime.as_deref().context("no runtime folder")?;
        ask_keeper(&keeper_socket_in(runtime), question, take)
    }
}

impl UpgradePort for KeeperUpgrade {
    fn servers(&self) -> Vec<ServerSeen> {
        self.ask(&ToKeeper::ListServers, servers_of)
            .inspect_err(
                |e| tracing::info!(error = %format!("{e:#}"), "no servers from the keeper"),
            )
            .unwrap_or_default()
    }

    fn take_over(&self) -> TakeOver {
        let starter = launch::sibling_binary(launch::SERVER_PROGRAM);
        let mut cmd = Command::new(&starter);
        cmd.arg(launch::SERVER_TAKE_OVER);
        run_starter(cmd, STARTER_WAIT)
    }

    fn held_terminals(&self, pid: u32) -> Vec<String> {
        let held = self
            .ask(&ToKeeper::List, held_of)
            .inspect_err(
                |e| tracing::info!(error = %format!("{e:#}"), "no terminals from the keeper"),
            )
            .unwrap_or_default();
        let procs = ProcFs::system();
        held.into_iter()
            .filter(|t| t.0 == pid)
            .map(|(_, child)| {
                procs
                    .identity(child)
                    .map_or_else(|| format!("process {child}"), |id| id.command_line())
            })
            .collect()
    }

    fn relaunch(&self, relaunch: Relaunch) -> io::Error {
        crate::relaunch::relaunch(&relaunch)
    }
}

/// Runs the starter `cmd` (stdin closed, its line read from stdout, its stderr ours) and waits up to `wait` for it
/// to exit; past that, or if its exit cannot be watched, it is killed (our own child) and the upgrade has failed,
/// the reason naming which.
fn run_starter(mut cmd: Command, wait: Duration) -> TakeOver {
    let what = cmd.get_program().to_string_lossy().into_owned();
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => return TakeOver::Failed(format!("could not run {what}: {e}")),
    };
    // Unreaped until `wait` below, so the pid names this child: its pidfd waits with a deadline.
    let exited = match ProcessHandle::open(child.id()) {
        Err(e) => Err(format!("could not watch {what}: {e}")),
        Ok(pidfd) => match pidfd.wait_exit(wait) {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!("the upgrade did not end within {wait:?}")),
            Err(e) => Err(format!("could not wait for {what}: {e}")),
        },
    };
    match exited {
        Ok(()) => match child.wait_with_output() {
            Ok(out) => took_over(out.status.code(), &String::from_utf8_lossy(&out.stdout)),
            Err(e) => TakeOver::Failed(format!("could not read {what}: {e}")),
        },
        Err(why) => {
            let _ = child.kill();
            let _ = child.wait();
            TakeOver::Failed(why)
        }
    }
}

/// The starter's outcome from its exit `code` and what it printed (`stdout`, one line).
fn took_over(code: Option<i32>, stdout: &str) -> TakeOver {
    let line = stdout.lines().next().unwrap_or("").trim().to_owned();
    match code {
        Some(0) => TakeOver::Done(line),
        Some(c) if c == i32::from(launch::TAKE_OVER_BUSY) => TakeOver::Busy(line),
        _ if !line.is_empty() => TakeOver::Failed(line),
        Some(c) => TakeOver::Failed(format!("jetty-server --take-over exited with {c}")),
        None => TakeOver::Failed("jetty-server --take-over was killed".to_owned()),
    }
}

/// What a `ListServers` answer says: each server, until `ServersDone`. `None`: keep reading.
fn servers_of(msg: &FromKeeper, acc: &mut Vec<ServerSeen>) -> Option<()> {
    match msg {
        FromKeeper::Server {
            pid,
            takeover_proto,
            ..
        } => {
            acc.push(ServerSeen {
                pid: *pid,
                takeover_proto: *takeover_proto,
            });
            None
        }
        FromKeeper::ServersDone => Some(()),
        // Nothing else answers this question; look past it.
        _ => None,
    }
}

/// What a `List` answer says: each held terminal's server and child, in one `Held`.
fn held_of(msg: &FromKeeper, acc: &mut Vec<(u32, u32)>) -> Option<()> {
    match msg {
        FromKeeper::Held { terminals } => {
            acc.extend(terminals.iter().map(|t| (t.server, t.pid)));
            Some(())
        }
        _ => None,
    }
}

/// Asks the keeper at `socket` `question` (after a starter's hello) and folds its answers with `take` until it
/// says the answer is whole; all within [`KEEPER_ASK_WAIT`].
///
/// # Errors
/// No keeper answers there, it runs as another user, speaks no upgrades, or did not finish in time.
fn ask_keeper<T: Default>(
    socket: &Path,
    question: &ToKeeper,
    take: impl Fn(&FromKeeper, &mut T) -> Option<()>,
) -> anyhow::Result<T> {
    let deadline = Instant::now() + KEEPER_ASK_WAIT;
    let stream = seq_connect_at(socket)?;
    let uid = stream.peer_uid().context("the keeper's user")?;
    if uid != own_euid() {
        bail!("{} belongs to user {uid}", socket.display());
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
        Some(FromKeeper::Welcome { proto }) if proto >= question.since() => {}
        Some(FromKeeper::Welcome { proto }) => bail!("the keeper speaks protocol {proto}"),
        Some(other) => bail!("the keeper answered a hello with {}", other.name()),
        None => bail!("the keeper did not welcome us"),
    }
    send(&stream, question)?;
    let mut acc = T::default();
    loop {
        match recv_by(&stream, &mut buf, deadline)? {
            Some(msg) => {
                if take(&msg, &mut acc).is_some() {
                    return Ok(acc);
                }
            }
            None => bail!("the keeper did not finish its answer"),
        }
    }
}

fn send(stream: &SeqStream, msg: &ToKeeper) -> anyhow::Result<()> {
    let bytes = encode(msg)?;
    send_with_fds(stream, &bytes, &[]).context("send to the keeper")
}

/// The keeper's next message by `deadline`; `None` when it closed or said nothing by then. A packet that is not one
/// message without descriptors is looked past.
fn recv_by(
    stream: &SeqStream,
    buf: &mut [u8],
    deadline: Instant,
) -> anyhow::Result<Option<FromKeeper>> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if !wait_readable(stream, Some(left)).context("wait for the keeper")? {
            return Ok(None);
        }
        let (n, fds) = match recv_with_fds(stream, buf, KEEPER_MAX_FDS) {
            Ok(got) => got,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => continue,
            Err(e) => return Err(e).context("receive from the keeper"),
        };
        if n == 0 && fds.is_empty() {
            return Ok(None);
        }
        if let Ok(msg) = decode::<FromKeeper>(&buf[..n])
            && fds.len() == msg.fd_count()
        {
            return Ok(Some(msg));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use jetty_platform::seq_listen_at;
    use jetty_protocol::TerminalId;
    use jetty_protocol::keeper::HeldTerminal;

    use super::*;

    /// A keeper at `socket` that welcomes one starter, checks its question is `expect`, and answers `answers`.
    fn keeper_once(
        socket: &Path,
        expect: ToKeeper,
        answers: Vec<FromKeeper>,
    ) -> thread::JoinHandle<()> {
        let listener = seq_listen_at(socket).expect("listen");
        thread::spawn(move || {
            let conn = listener.accept().expect("accept");
            let mut buf = vec![0u8; KEEPER_MAX_PACKET];
            let (n, _) = recv_with_fds(&conn, &mut buf, 0).expect("hello");
            assert_eq!(
                decode::<ToKeeper>(&buf[..n]).expect("a message"),
                ToKeeper::Hello {
                    proto: KEEPER_PROTO,
                    role: Role::Starter
                }
            );
            send_with_fds(
                &conn,
                &encode(&FromKeeper::Welcome {
                    proto: KEEPER_PROTO,
                })
                .expect("encode"),
                &[],
            )
            .expect("welcome");
            let (n, _) = recv_with_fds(&conn, &mut buf, 0).expect("question");
            assert_eq!(decode::<ToKeeper>(&buf[..n]).expect("a message"), expect);
            for a in answers {
                send_with_fds(&conn, &encode(&a).expect("encode"), &[]).expect("answer");
            }
        })
    }

    #[test]
    fn the_servers_are_read_until_the_list_ends() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("keeper.sock");
        let keeper = keeper_once(
            &socket,
            ToKeeper::ListServers,
            vec![
                FromKeeper::Server {
                    pid: 10,
                    takeover_proto: 0,
                    build: "0.1.0".into(),
                },
                FromKeeper::Server {
                    pid: 11,
                    takeover_proto: 1,
                    build: "0.2.0".into(),
                },
                FromKeeper::ServersDone,
            ],
        );
        let got = ask_keeper(&socket, &ToKeeper::ListServers, servers_of).expect("an answer");
        keeper.join().expect("the keeper");
        assert_eq!(
            got,
            [
                ServerSeen {
                    pid: 10,
                    takeover_proto: 0
                },
                ServerSeen {
                    pid: 11,
                    takeover_proto: 1
                },
            ]
        );
        // No keeper: no servers, and none is started.
        let port = KeeperUpgrade::new(Some(dir.path().join("none")));
        assert_eq!(port.servers(), Vec::new());
        assert_eq!(KeeperUpgrade::new(None).servers(), Vec::new());
    }

    #[test]
    fn the_held_terminals_are_those_of_the_server_asked_about() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = keeper_socket_in(dir.path());
        let me = std::process::id();
        let held = |terminal, server, pid| HeldTerminal {
            terminal: TerminalId::from(terminal),
            server,
            pid,
        };
        let keeper = keeper_once(
            &socket,
            ToKeeper::List,
            vec![FromKeeper::Held {
                terminals: vec![held(1, 40, me), held(2, 41, me)],
            }],
        );
        let port = KeeperUpgrade::new(Some(dir.path().to_owned()));
        let got = port.held_terminals(40);
        keeper.join().expect("the keeper");
        assert_eq!(got.len(), 1, "{got:?}");
        // This test process stands in for the terminal's program: its command line names it.
        let argv0 = std::env::args().next().expect("argv[0]");
        assert!(got[0].starts_with(&argv0), "{got:?}");
    }

    #[test]
    fn a_starter_is_run_and_killed_past_its_wait() {
        let mut said = Command::new("sh");
        said.args(["-c", "echo 'an upgrade is already in progress'; exit 75"]);
        assert_eq!(
            run_starter(said, Duration::from_secs(10)),
            TakeOver::Busy("an upgrade is already in progress".into())
        );
        // A starter that never ends: killed once the wait passes (and reaped), and the upgrade failed.
        let dir = tempfile::tempdir().expect("tempdir");
        let pid_file = dir.path().join("pid");
        let mut silent = Command::new("sh");
        silent.args([
            "-c",
            &format!("echo $$ > {}; exec sleep 600", pid_file.display()),
        ]);
        let started = Instant::now();
        assert_eq!(
            run_starter(silent, Duration::from_millis(500)),
            TakeOver::Failed("the upgrade did not end within 500ms".into())
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "it did not wait for the sleep"
        );
        let pid = std::fs::read_to_string(&pid_file).expect("the stand-in wrote its pid");
        assert!(
            !Path::new(&format!("/proc/{}", pid.trim())).exists(),
            "the stand-in was killed and reaped"
        );
        assert_eq!(
            run_starter(
                Command::new("/nonexistent/jetty-server"),
                Duration::from_secs(1)
            ),
            TakeOver::Failed(
                "could not run /nonexistent/jetty-server: No such file or directory (os error 2)"
                    .into()
            )
        );
    }

    #[test]
    fn the_starters_exit_says_how_the_upgrade_went() {
        assert_eq!(
            took_over(Some(0), "The new build took over 2 terminal(s).\n"),
            TakeOver::Done("The new build took over 2 terminal(s).".into())
        );
        assert_eq!(
            took_over(Some(75), "an upgrade is already in progress\n"),
            TakeOver::Busy("an upgrade is already in progress".into())
        );
        assert_eq!(
            took_over(Some(1), "no running server can hand its terminals over\n"),
            TakeOver::Failed("no running server can hand its terminals over".into())
        );
        assert_eq!(
            took_over(Some(2), ""),
            TakeOver::Failed("jetty-server --take-over exited with 2".into())
        );
        assert_eq!(
            took_over(None, ""),
            TakeOver::Failed("jetty-server --take-over was killed".into())
        );
    }
}
