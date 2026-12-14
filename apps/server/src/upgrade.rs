//! An upgrade's new server (ADR-0037), Linux only: the keeper started this build's server with `--take-over` to take
//! over from the running server, an older build's. It asks the keeper to pair it with that server (`TakeOver`), then
//! runs [`jetty_server::take_over`] on the channel it is given: the listeners and locks come from the older server, or
//! are bound and taken here once it has let go of them ([`bind_own`]).
//!
//! It takes over only with this build's client beside it ([`new_client`]), which the windows relaunch as: a bare
//! `jetty` from `PATH` could be the older build. Without one it does not ask the keeper, and starts as below.
//!
//! When there is nothing to take over from (no server runs, as when the keeper restarts a crashed server that was
//! started with `--take-over`, or the keeper did not answer), it starts as a plain server does: its own locks and
//! listeners, the terminals a crashed server left taken from the keeper. When another upgrade is in progress, it
//! exits (the starter was told so). A takeover that does not happen exits 1 at once, dropping nothing (see
//! `run_server`).
//!
//! It installs this build's shell integration scripts only once it holds the server: taking over, after the older
//! server said `Released` (the takeover thread, through [`Upgrade::install_integration`]); starting plain, once its
//! locks are taken. Until then the scripts in the runtime folder are the older server's, under its shells, and an
//! upgrade that aborts, or another in progress, leaves them so.

use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use jetty_platform::{
    Listener, PlatformError, SeqStream, connect_at, launch, listen_at, lock_server,
};
use jetty_server::{BindOwn, Listeners, Upgrade};
use jetty_server_app::{
    HOOK_SOCKET, HookSocket, Services, ShellIntegration, compose, install_integration,
};

use crate::keeper::{self, KeeperLink, TAKE_OVER_WAIT, TakeOverAnswer};
use crate::state_lock::{LOCK_WAIT, pause_until, take_lock, take_state_lock};
use crate::{Base, composition, handover_locks, run_server, serve_held, take_locks};

/// How long a socket the server binds while holding the server lock may still answer: a process forked while the
/// older server held it keeps a copy until its `exec` closes it (close-on-exec).
const SOCKET_FREE_WAIT: Duration = Duration::from_secs(2);
/// The pause between tries of such a socket.
const SOCKET_RETRY: Duration = Duration::from_millis(20);

/// Serves as an upgrade's new server (see the module docs).
///
/// # Errors
/// The services could not be composed, or, starting as a plain server, as `serve` does.
pub(crate) fn serve(base: Base) -> anyhow::Result<()> {
    // The hook socket and the shell integration scripts are the older server's until it lets go: the hook socket
    // is given to the agent host later, and the scripts are installed once this server holds the server.
    let services = compose(&composition(
        &base,
        HookSocket::Later,
        ShellIntegration::Later,
    ))
    .context("compose the server's services")?;
    let Some(link) = keeper::link(true, &base.dir, services.inbox.keeper_events()) else {
        tracing::info!("no keeper to broker an upgrade; starting as a plain server");
        return serve_plain(base, services, None);
    };
    let client = match new_client() {
        Ok(client) => client.into_os_string().into_vec(),
        Err(why) => {
            // No upgrade without it. With nothing to take over from (the keeper restarting this server after a
            // crash) it serves as a plain server; with an older one running it exits, and the starter says so.
            tracing::warn!(why, "not taking over; starting as a plain server");
            return serve_plain(base, services, Some(&link));
        }
    };
    match link.take_over(client, TAKE_OVER_WAIT) {
        TakeOverAnswer::Channel { old, channel } => take_over(base, services, &link, old, channel),
        TakeOverAnswer::Busy => {
            tracing::info!("another upgrade is in progress; exiting");
            Ok(())
        }
        TakeOverAnswer::Refused(why) => {
            tracing::info!(why, "nothing to take over from; starting as a plain server");
            serve_plain(base, services, Some(&link))
        }
    }
}

/// The client the windows relaunch as after an upgrade: the one beside this server, of its build. `Err`, a line for
/// the user, when there is none: a bare `jetty` from `PATH` could be the older build, which would meet the new server
/// and offer the upgrade again.
pub(crate) fn new_client() -> Result<PathBuf, String> {
    launch::sibling_present(launch::CLIENT_PROGRAM).ok_or_else(|| {
        let here = std::env::current_exe().unwrap_or_default();
        let folder = here.parent().unwrap_or(&here);
        format!(
            "no `{}` beside the new server in {}: the windows could not relaunch as the new build",
            launch::CLIENT_PROGRAM,
            folder.display()
        )
    })
}

/// Takes over from the older server `old` on `channel`.
fn take_over(
    base: Base,
    services: Services,
    link: &Arc<KeeperLink>,
    old: u32,
    channel: OwnedFd,
) -> anyhow::Result<()> {
    let upgrade = Upgrade {
        channel: SeqStream::from(channel),
        old,
        bind_own: bind_own(base.dir.clone(), base.socket.clone(), base.state.clone()),
        install_integration: {
            let runtime = base.dir.clone();
            Box::new(move || install_integration(&runtime))
        },
        fail_at: fail_at(),
        speaks: speaks(),
    };
    run_server(base, services, None, Some(link), |cfg, shutdown| {
        jetty_server::take_over(cfg, upgrade, shutdown)
    })
}

/// Where the abort tests give up on purpose (`JETTY_TAKEOVER_FAIL`).
#[cfg(feature = "takeover-faults")]
fn fail_at() -> Option<jetty_server::TakeoverStage> {
    jetty_server_app::takeover_faults::fail_at()
}

/// Nowhere: a shipped build never gives up on purpose.
#[cfg(not(feature = "takeover-faults"))]
fn fail_at() -> Option<jetty_server::TakeoverStage> {
    None
}

/// The takeover version the step-3 tests have this server speak (`JETTY_TAKEOVER_PROTO`).
#[cfg(feature = "takeover-faults")]
fn speaks() -> u32 {
    jetty_server_app::takeover_faults::speaks()
}

/// This build's: a shipped server always speaks `TAKEOVER_PROTO`.
#[cfg(not(feature = "takeover-faults"))]
fn speaks() -> u32 {
    jetty_protocol::handoff::TAKEOVER_PROTO
}

/// Starts as a plain server, with `services` composed for an upgrade: its own locks and listeners, then its own
/// shell integration scripts and hook socket. The router takes the terminals a crashed server left from the keeper,
/// as at any start.
fn serve_plain(
    base: Base,
    mut services: Services,
    link: Option<&Arc<KeeperLink>>,
) -> anyhow::Result<()> {
    let Some(held) = take_locks(&base)? else {
        return Ok(());
    };
    services.integration_dir = install_integration(&base.dir);
    match listen_at(&base.dir.join(HOOK_SOCKET)) {
        Ok(hooks) => {
            if !services.agents.listen_hooks(hooks) {
                tracing::warn!("no hook socket; agents are followed without hooks");
            }
        }
        Err(e) => tracing::warn!(error = %e, "no hook socket; agents are followed without hooks"),
    }
    serve_held(base, held, services, link)
}

/// Binds this server's own listeners in `dir` (the server socket at `socket`) and takes its locks (the state
/// folder's in `state`), for an upgrade whose older server handed none over. It has exited, or is about to: the
/// server lock is waited for as at any start ([`LOCK_WAIT`]), and a socket that still answers once the lock is held
/// is tried again for [`SOCKET_FREE_WAIT`]. Without a hook socket the server runs on, its agents' hooks silent.
fn bind_own(dir: PathBuf, socket: PathBuf, state: PathBuf) -> BindOwn {
    Box::new(move || bind(&dir, &socket, &state).map_err(|e| format!("{e:#}")))
}

fn bind(dir: &Path, socket: &Path, state: &Path) -> anyhow::Result<Listeners> {
    let deadline = Instant::now() + LOCK_WAIT;
    let server_lock = take_lock(
        || lock_server(dir),
        || connect_at(socket).is_ok(),
        |d| pause_until(deadline, d),
    )
    .context("take the server lock")?
    .context("another server holds the server lock")?;
    let state_lock = take_state_lock(state)?;
    let server = listen_freed(socket).context("listen")?;
    let hooks = listen_freed(&dir.join(HOOK_SOCKET))
        .inspect_err(
            |e| tracing::warn!(error = %e, "no hook socket; agents are followed without hooks"),
        )
        .ok();
    let locks = handover_locks(&server_lock, state_lock.as_ref());
    // Invariant: held until the process exits, as a plain start holds them until it returns; `locks` holds copies
    // to hand over (a copy holds the lock as the original does).
    std::mem::forget((server_lock, state_lock));
    Ok(Listeners {
        server,
        hooks,
        locks,
    })
}

/// `listen_at(path)`, tried again for [`SOCKET_FREE_WAIT`] while the socket still answers.
fn listen_freed(path: &Path) -> Result<Listener, PlatformError> {
    let deadline = Instant::now() + SOCKET_FREE_WAIT;
    loop {
        match listen_at(path) {
            Err(PlatformError::AlreadyRunning { .. }) if pause_until(deadline, SOCKET_RETRY) => {}
            other => return other,
        }
    }
}
