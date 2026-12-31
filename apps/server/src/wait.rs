//! `witty-server hook <adapter-id> --wait`: the hook that waits until a message for its agent arrives and then wakes it
//! (ADR-0022).
//!
//! The agent starts it in the background at its start and after each turn. It holds one connection to the running
//! server's control socket. A notice goes to stderr with exit code 2, which wakes the agent and shows it that text.
//! Every other end is quiet, with exit code 0: another waiter took its place, the server refuses it, or none runs for a
//! minute. It outlives upgrades of the server, connecting to the next one.
//!
//! It can wait for days, and many do at once, so nothing here looks at anything in turn while it is connected: its
//! threads are parked on the connection, the agent's process and the hook's stdin.

#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use witty_agents::{
    Caller, ControlClient, ControlReply, ControlRequest, agent_among, control_socket_beside,
    system_ancestors,
};
use witty_core::AdapterId;
use witty_platform::ProcessHandle;

/// The exit code that wakes the agent.
const WAKE: u8 = 2;
/// The exit code of every other end.
const QUIET: u8 = 0;

/// The pause before it connects again to a server that answers but does not keep it.
const PAUSE: Duration = Duration::from_millis(250);

/// The times a test shortens.
#[derive(Clone, Copy)]
struct Limits {
    /// How long it goes on without a server that keeps it.
    no_server: Duration,
    /// A wait of this length shows that the server did keep it.
    settled: Duration,
    /// How long the agent may take to finish the hook's stdin once the wait has ended.
    stdin: Duration,
}

const LIMITS: Limits = Limits {
    no_server: Duration::from_secs(60),
    settled: Duration::from_secs(10),
    stdin: Duration::from_secs(1),
};

/// Runs the waiting hook of the adapter `id`.
pub(crate) fn waiting_hook(id: &str) -> ExitCode {
    // What it prints wakes the agent, so not even a panic may print.
    std::panic::set_hook(Box::new(|_| {}));
    let run = || {
        let Some(waiter) = Waiter::new(id, |name| std::env::var_os(name)) else {
            return QUIET;
        };
        end_with_the_agent();
        waiter.run(io::stdin(), &mut io::stderr(), LIMITS)
    };
    ExitCode::from(catch_unwind(run).unwrap_or(QUIET))
}

/// Ends this process once the agent it belongs to has ended. Neither the hook's stdin nor the server tells that for
/// certain: another process can hold the pipe open, and no server may run.
fn end_with_the_agent() {
    let ancestors = system_ancestors();
    let find = || agent_among(&ancestors(std::process::id()));
    let Some(agent) = find() else {
        return;
    };
    let handle = ProcessHandle::open(agent.pid);
    if find() != Some(agent) {
        // It ended just now, and the handle can be another process's.
        std::process::exit(QUIET.into());
    }
    // Without a handle or a thread the server ends the wait when it sees the agent go.
    let Ok(handle) = handle else {
        return;
    };
    let _ = thread::Builder::new()
        .name("witty-wait-agent".to_owned())
        .spawn(move || {
            // The longest time there is means no limit.
            if handle.wait_exit(Duration::MAX).unwrap_or(false) {
                std::process::exit(QUIET.into());
            }
        });
}

/// Who waits, and where.
#[derive(Debug)]
struct Waiter {
    caller: Caller,
    socket: PathBuf,
}

impl Waiter {
    /// The waiter for the agent of kind `adapter` in the terminal that the environment, read through `var`, names.
    /// `None` outside Witty.
    fn new(adapter: &str, var: impl Fn(&str) -> Option<OsString>) -> Option<Self> {
        let adapter = AdapterId::new(adapter).ok()?.as_str().to_owned();
        let terminal = var("WITTY_TERMINAL_ID")?.to_str()?.parse().ok()?;
        let hooks = var("WITTY_HOOK_SOCKET").filter(|path| !path.is_empty())?;
        Some(Self {
            caller: Caller {
                adapter,
                terminal: Some(terminal),
                thread: None,
            },
            socket: control_socket_beside(Path::new(&hooks)),
        })
    }

    /// Waits for a notice and prints it to `stderr`. Returns the exit code.
    fn run(
        &self,
        mut stdin: impl Read + Send + 'static,
        stderr: &mut impl Write,
        limits: Limits,
    ) -> u8 {
        // The agent writes the hook's payload there. Nothing in it is needed, but the agent must not get stuck on a full
        // pipe or fail on a closed one.
        let (taking, taken) = crossbeam_channel::bounded::<()>(0);
        let _ = thread::Builder::new()
            .name("witty-wait-stdin".to_owned())
            .spawn(move || {
                let _ = io::copy(&mut stdin, &mut io::sink());
                drop(taking);
            });
        let notice = self.wait(limits);
        let _ = taken.recv_timeout(limits.stdin);
        let Some(notice) = notice else {
            return QUIET;
        };
        // The exit code wakes the agent even without the text.
        let _ = writeln!(stderr, "{notice}");
        WAKE
    }

    /// Waits for a notice, for as long as it takes. `None` when there is nothing to wait for any more.
    fn wait(&self, limits: Limits) -> Option<String> {
        // Whether a wait was cut off that a server may have taken: that one's notice may have been lost. Without a refusal
        // nothing tells whether it was taken, and to say no wrongly would lose a notice. To say yes wrongly repeats one.
        let mut reconnecting = false;
        let mut alone_since = Instant::now();
        loop {
            let left = limits.no_server.saturating_sub(alone_since.elapsed());
            let mut client = ControlClient::connect(&self.socket, left).ok()?;
            let connected = Instant::now();
            let request = ControlRequest::Wait {
                caller: self.caller.clone(),
                reconnecting,
            };
            // A server that did not take the whole line has not taken the wait.
            if client.send(&request).is_ok() {
                match client.recv() {
                    Ok(ControlReply::Notice { text }) => return Some(text),
                    Ok(reply) if reply.is_not_taken() => {}
                    Ok(reply) if reply.is_unanswered() => {
                        reconnecting = true;
                    }
                    // Replaced, or refused for good.
                    Ok(_) => return None,
                    // A newer server's reply. The agent's next turn starts a waiter that can read it.
                    Err(e) if e.kind() == io::ErrorKind::InvalidData => return None,
                    Err(_) => reconnecting = true,
                }
            }
            if connected.elapsed() >= limits.settled {
                alone_since = Instant::now();
            }
            let left = limits.no_server.saturating_sub(alone_since.elapsed());
            if left.is_zero() {
                return None;
            }
            thread::sleep(PAUSE.min(left));
        }
    }
}
