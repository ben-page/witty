//! `witty-server hook [<adapter-id>]`, the agent hook client (ADR-0019), and the agent adapters it and the server
//! run.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use witty_agents::{
    CLAUDE_CODE_ID, ClaudeConfig, CodexAdapter, agent_among, hook_line, system_ancestors,
};
use witty_core::messaging::AgentProcess;
use witty_core::{AdapterId, AgentAdapter, AgentError, MAX_HOOK_PAYLOAD};
use witty_platform::{connect_at, peer_is_us};
use witty_server_app::{hook_command, registered_adapters};

/// Most bytes of a hook payload read from stdin.
const HOOK_STDIN_MAX: u64 = MAX_HOOK_PAYLOAD as u64;
/// The hook client gives up after this long in total.
const HOOK_TIMEOUT: Duration = Duration::from_secs(1);

/// The adapter a bare `witty-server hook` is for: the global hooks Witty wrote
/// before hook commands named their adapter were Claude Code's.
fn bare_hook_adapter() -> Result<AdapterId, AgentError> {
    AdapterId::new(CLAUDE_CODE_ID)
}

/// `witty-server hook [<adapter-id>]`: reads a hook payload from `stdin` (at
/// most 16 MiB), has the adapter named `adapter` among those `adapters`
/// builds reduce it, and sends that as one line ([`hook_line`]) to the hook socket
/// after checking the server runs as this user. The line says that the agent
/// process `ran_by` finds ran the hook. Runs
/// before tracing is set up and prints nothing. Always exits 0, so a hook can
/// never fail its agent: missing variables, an unknown or invalid adapter id, a
/// bad payload, a panicking adapter, no server, or more than [`HOOK_TIMEOUT`]
/// in total all end it silently.
pub(crate) fn hook_client(
    stdin: impl Read + Send + 'static,
    adapter: Option<&str>,
    adapters: impl FnOnce() -> Vec<Arc<dyn AgentAdapter>> + Send + 'static,
    ran_by: impl FnOnce() -> Option<AgentProcess> + Send + 'static,
    terminal: Option<OsString>,
    socket: Option<OsString>,
) -> ExitCode {
    let (Some(terminal), Some(socket)) = (terminal, socket) else {
        return ExitCode::SUCCESS;
    };
    let Some(terminal) = terminal.to_str().and_then(|t| t.parse::<u64>().ok()) else {
        return ExitCode::SUCCESS;
    };
    let Ok(id) = adapter.map_or_else(bare_hook_adapter, AdapterId::new) else {
        return ExitCode::SUCCESS;
    };
    let (done_tx, done) = crossbeam_channel::bounded(1);
    let worker = std::thread::Builder::new()
        .name("hook".to_owned())
        .spawn(move || {
            send_hook(stdin, adapters, ran_by, &id, terminal, Path::new(&socket));
            let _ = done_tx.send(());
        });
    if worker.is_ok() {
        // Returning ends the process, and with it a worker stuck on stdin or the socket.
        let _ = done.recv_timeout(HOOK_TIMEOUT);
    }
    ExitCode::SUCCESS
}

/// The hook client's work; `None` wherever it gives up.
fn send_hook(
    stdin: impl Read,
    adapters: impl FnOnce() -> Vec<Arc<dyn AgentAdapter>>,
    ran_by: impl FnOnce() -> Option<AgentProcess>,
    id: &AdapterId,
    terminal: u64,
    socket: &Path,
) -> Option<()> {
    let mut payload = Vec::new();
    stdin
        .take(HOOK_STDIN_MAX + 1)
        .read_to_end(&mut payload)
        .ok()?;
    if payload.len() as u64 > HOOK_STDIN_MAX {
        return None;
    }
    let event = reduce_hook(adapters, id, &payload)?;
    let line = hook_line(terminal, id, ran_by(), &event)?;
    let stream = connect_at(socket).ok()?;
    if !peer_is_us(&stream) {
        return None;
    }
    (&stream).write_all(&line).ok()
}

/// What the adapter `id` among those `adapters` builds makes of a hook
/// `payload`; `None` for an unknown adapter, one with no integration, or a
/// panic while building the list or in an adapter.
fn reduce_hook(
    adapters: impl FnOnce() -> Vec<Arc<dyn AgentAdapter>>,
    id: &AdapterId,
    payload: &[u8],
) -> Option<Vec<u8>> {
    catch_unwind(AssertUnwindSafe(|| {
        let adapters = adapters();
        let adapter = adapters.iter().find(|a| a.id() == *id)?;
        adapter.integration()?.reduce_hook(payload)
    }))
    .ok()
    .flatten()
}

/// Both adapters use this executable's hook client. A missing Claude config
/// directory must not disable hooks in an explicit `CODEX_HOME`.
pub(crate) fn agent_configs() -> (Option<ClaudeConfig>, CodexAdapter) {
    let command = hook_command(std::env::current_exe().ok().as_deref());
    (
        ClaudeConfig::from_env(command.clone()),
        CodexAdapter::from_env().with_hook_command(command),
    )
}

/// The agent process that runs this hook client: its nearest ancestor that is not a shell. `None` where that cannot be
/// read.
pub(crate) fn agent_process() -> Option<AgentProcess> {
    agent_among(&system_ancestors()(std::process::id()))
}

/// The [`registered_adapters`] from this process's environment: the list the
/// agent host runs, so a hook names only an adapter the host runs.
pub(crate) fn agent_adapters() -> Vec<Arc<dyn AgentAdapter>> {
    let (claude, codex) = agent_configs();
    registered_adapters(claude, codex)
}

#[cfg(test)]
mod tests;
