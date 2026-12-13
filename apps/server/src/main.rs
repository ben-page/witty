//! `jetty-server`: the composition root of the Jetty server.
//!
//! Without arguments it starts itself again in the background
//! (`--foreground`, in its own process group, output appended to
//! `$XDG_STATE_HOME/jetty/server.log`) and returns once that server answers
//! on the socket, or after 2 s with it still starting. On Linux the server
//! is started by the per-user `jetty-keeper`, as its child, in `/` and with
//! this process's environment (ADR-0037): the keeper is started first when
//! none runs, found beside this executable or on `PATH`, and the 2 s cover
//! the keeper too. When no working keeper takes the start (none found, none
//! answering in time, another protocol), one line on stderr says why and the
//! server starts without one, as on other platforms, waiting up to 2 s more:
//! it works the same, but its terminals do not outlive a crash. A server
//! that exits first is reported in one line on stderr and a failed exit, so
//! whoever started it can say why (#344). With `--foreground` it serves until
//! no terminals and no clients remain; refusing to start because another
//! server uses the state folder, it exits 3.
//!
//! A server the keeper started says which upgrades it can take part in, and
//! when the keeper asks it to hand itself to a newer build's server
//! (ADR-0037), it does; once handed over it exits 0 at once, before any lock,
//! listener or terminal of its own drops.
//!
//! The server the keeper starts gets a hidden `--keeper` after `--foreground`
//! (a plain start does not): it connects to the keeper as a server, registers
//! each terminal it starts there, and closes the keeper's copy whenever a
//! terminal ends, so a program gets its hangup. When that connection fails
//! the server runs without a keeper, logging it at `warn`; when the keeper
//! goes while the server runs, every window open then is told once.
//!
//! The daemonized server's log is size-capped: over 1 MiB at a start, and
//! over 8 MiB within a run (unless its path is not UTF-8), it becomes
//! `server.log.1`. A rotation within a run moves the process's stdout and
//! stderr to the new log too, so panic output and the output of a tray
//! helper started afterwards follow it; a helper already running keeps
//! writing to the log it started with.
//!
//! `SIGTERM` (also `SIGINT` and `SIGHUP`) ends every terminal and exits,
//! keeping the saved workspace layouts for the next server to restore and
//! recording nothing in Recently closed (ADR-0034). A newer client relies on
//! this to restart an older server (ADR-0015). A later `SIGINT` or `SIGTERM`
//! exits at once (130 or 143); a later `SIGHUP` is ignored.
//!
//! The workspace layouts and Recently closed live in `$XDG_STATE_HOME/jetty`.
//!
//! Log level: `JETTY_LOG` (`error`, `warn`, `info`, `debug`, `trace`;
//! default `info`). Terminal content is only ever logged at `trace`.
//!
//! `JETTY_LATENCY_TRACE=1` turns on the latency split trace's server half:
//! one `info` line on target `jetty_latency` per key (see
//! `scripts/latency-split.sh`). That target reaches the log only then.
//!
//! `jetty-server hook <adapter-id>` is the agent hook client (ADR-0019): an
//! agent runs it for each hook event with the event's JSON on stdin. The named
//! adapter reduces the event, and the client sends it as one line to the hook
//! socket named by `JETTY_HOOK_SOCKET` for the terminal named by
//! `JETTY_TERMINAL_ID`. A bare `hook` (global hooks written before hook
//! commands named their adapter) means Claude Code. It never starts a server,
//! prints nothing and always exits 0.

mod daemon;
mod hook;
#[cfg(target_os = "linux")]
mod keeper;
mod log;
mod settings;
mod signals;
mod state_lock;
mod tray_helper;

use std::os::fd::{AsFd, BorrowedFd};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Context;
use jetty_persist::{JsonLayoutCodec, JsonLayoutStore, JsonSessionStore};
use jetty_platform::{
    PlatformError, ServerLock, StateLock, config_path, connect_at, listen_at, lock_server,
    runtime_dir, socket_path_in, state_dir,
};
use jetty_pty::PtySpawner;
use jetty_server::{Served, ServerConfig, ServerError, ServerLocks, run_with_shutdown};
use jetty_server_app::{Composition, OnFailure, Services, compose};

use crate::daemon::{daemonize, serve_exit};
use crate::hook::{agent_adapters, claude_config, hook_client};
use crate::log::{Foreground, init_tracing, latency_trace, parse_foreground};
use crate::settings::{forward_reloads, live_settings, warn_settings_errors};
use crate::signals::spawn_signal_thread;
use crate::state_lock::{LOCK_WAIT, pause_until, take_lock, take_state_lock};
use crate::tray_helper::tray_launcher;

const USAGE: &str = "usage: jetty-server [--foreground | hook [<adapter-id>]]";

fn main() -> anyhow::Result<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => daemonize(),
        _ if let Some(run) = parse_foreground(&args) => serve_exit(serve(&run)),
        [cmd, adapter @ ..] if cmd == "hook" && adapter.len() <= 1 => {
            // The client prints nothing, not even an adapter's panic.
            std::panic::set_hook(Box::new(|_| {}));
            Ok(hook_client(
                std::io::stdin(),
                adapter.first().map(String::as_str),
                agent_adapters,
                std::env::var_os("JETTY_TERMINAL_ID"),
                std::env::var_os("JETTY_HOOK_SOCKET"),
            ))
        }
        _ => {
            eprintln!("{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}

fn serve(run: &Foreground<'_>) -> anyhow::Result<()> {
    // Before the log or anything else opens: with no home folder the server exits here.
    let config = config_path()?;
    let state = state_dir()?;
    let latency_trace = latency_trace(std::env::var("JETTY_LATENCY_TRACE").ok().as_deref());
    init_tracing(latency_trace, &run.log);
    // Installed before the socket exists, so any client that can reach this
    // server can rely on SIGTERM being a graceful quit. The signals thread
    // only sends: the router ends everything on its own thread. A second
    // SIGINT or SIGTERM exits at once, so a wedged router cannot make the
    // server unstoppable; SIGHUP never counts as that second signal.
    let (shutdown_tx, shutdown) = crossbeam_channel::bounded(1);
    if let Err(e) = spawn_signal_thread(shutdown_tx) {
        tracing::warn!(error = %e, "SIGTERM will kill the server at once; the last saved layouts still restore");
    }
    let loaded = jetty_config::load(&config, &jetty_config::Settings::default());
    warn_settings_errors(&loaded.errors);
    let settings = loaded.settings;
    let at_start = live_settings(&settings);
    let dir = runtime_dir().context("runtime directory")?;
    // The lock comes first: bind and listen are separate steps, so a second
    // server starting at the same moment could otherwise take the socket.
    let socket = socket_path_in(&dir);
    let lock_deadline = Instant::now() + LOCK_WAIT;
    let lock = take_lock(
        || lock_server(&dir),
        || connect_at(&socket).is_ok(),
        |d| pause_until(lock_deadline, d),
    )
    .context("take the server lock")?;
    let Some(server_lock) = lock else {
        return Ok(());
    };
    // Before the listener, so no client reaches a server that will not run. Taken after the server
    // lock, so dropped before it: a server waiting for a finishing one's server lock finds the
    // state folder free.
    let state_lock = take_state_lock(&state)?;
    let listener = match listen_at(&socket) {
        Ok(l) => l,
        Err(PlatformError::AlreadyRunning { .. }) => {
            tracing::info!("a server is already listening; exiting");
            return Ok(());
        }
        Err(e) => return Err(e).context("listen"),
    };
    // After the lock and the main socket: a second server has exited by now,
    // so it never takes the hook socket. The router holds the agent host; it
    // stops when the last handle goes, after the router.
    let Services {
        context,
        agents,
        inbox,
        hook_socket,
        integration_dir,
    } = compose(&Composition {
        runtime: dir.clone(),
        state: state.clone(),
        claude: claude_config(),
        on_failure: OnFailure::RunWithout,
    })
    .context("compose the server's services")?;
    // A server the keeper started registers its terminals with it (ADR-0037). After the lock: a second server
    // that steps aside never connects.
    #[cfg(target_os = "linux")]
    let keeper = keeper::link(run.keeper, &dir, inbox.keeper_events());
    // After the lock and the listener: a second server has exited before it watches. Kept until the
    // server returns; without it the server runs on the settings it started with.
    let (live_tx, live) = crossbeam_channel::unbounded();
    let _watcher = jetty_config::watch(&config, settings.clone(), forward_reloads(live_tx))
        .inspect_err(|e| tracing::warn!(error = %e, "settings will not follow the file"))
        .ok();
    tracing::info!(shell = ?at_start.shell, pid = std::process::id(), "server starting");
    let spawner: Arc<dyn jetty_term::ports::TerminalSpawner> = Arc::new(PtySpawner);
    #[cfg(feature = "test-hooks")]
    let spawner = jetty_server_app::test_hooks::spawner(spawner);
    let mut cfg = ServerConfig::new(Box::new(JsonSessionStore::new(&state)), spawner, at_start);
    cfg.layouts = Box::new(JsonLayoutStore::new(&state));
    cfg.layout_codec = Some(Arc::new(JsonLayoutCodec));
    cfg.integration_dir = integration_dir;
    cfg.host_name = jetty_platform::host_name();
    cfg.context = context;
    cfg.agents = agents;
    cfg.inbox = inbox;
    cfg.hook_socket = hook_socket;
    cfg.helper = tray_launcher(std::env::var("JETTY_TRAY").ok().as_deref());
    #[cfg(target_os = "linux")]
    if let Some(link) = &keeper {
        cfg.keeper = Arc::clone(link) as Arc<dyn jetty_server::TerminalKeeper>;
    }
    cfg.latency_trace = latency_trace;
    cfg.live = live;
    cfg.locks = handover_locks(&server_lock, state_lock.as_ref());
    let served = run_with_shutdown(listener, cfg, shutdown);
    if matches!(served, Ok(Served::HandedOver)) {
        // The newer build's server holds the terminals, the listeners and the locks now (ADR-0037): nothing else
        // runs or drops here (no keeper finish, no lock or listener drop). The exit closes this process's copies.
        tracing::info!("handed over to a newer build's server; exiting");
        std::process::exit(0);
    }
    // Every terminal is closed in the keeper by now: once it has handled that, it holds nothing for this server,
    // so it does not restart it when it exits. Not after a panic that left the terminals to the keeper: the
    // process exits at once, non-zero (the error below), and the keeper restarts the server, which takes them over.
    #[cfg(target_os = "linux")]
    if let Some(link) = &keeper
        && !matches!(served, Err(ServerError::TerminalsLeftToKeeper))
    {
        link.finish(keeper::FINISH_WAIT);
    }
    let _stopped = served.context("server")?;
    tracing::info!("server stopped");
    Ok(())
}

/// Copies of the locks' descriptors for an upgrade to hand over (`ServerConfig::locks`); `None`, so the server
/// refuses an upgrade, without the state lock or when a copy fails (logged).
fn handover_locks(server: &ServerLock, state: Option<&StateLock>) -> Option<ServerLocks> {
    let copy = |fd: BorrowedFd<'_>| {
        fd.try_clone_to_owned()
            .inspect_err(|e| tracing::warn!(error = %e, "an upgrade cannot hand over the locks"))
            .ok()
    };
    Some(ServerLocks {
        server: copy(server.as_fd())?,
        state: copy(state?.as_fd())?,
    })
}
