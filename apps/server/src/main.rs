//! `witty-server`: the composition root of the Witty server.
//!
//! Without arguments it starts itself again in the background
//! (`--foreground`, in its own process group, output appended to
//! `$XDG_STATE_HOME/witty/server.log`) and returns once that server answers
//! on the socket, or after 2 s with it still starting. On Linux the server
//! is started by the per-user `witty-keeper`, as its child, in `/` and with
//! this process's environment (ADR-0037): the keeper is started first when
//! none runs, found beside this executable or on `PATH`, and the 2 s cover
//! the keeper too. When no working keeper takes the start (none found, none
//! answering in time, another protocol), one line on stderr says why and the
//! server starts without one, as on other platforms, waiting up to 2 s more:
//! it works the same, but its terminals do not outlive a crash, and it tells
//! its windows so (below). A server that exits first is reported in one line
//! on stderr and a failed exit, so whoever started it can say why (#344).
//! With `--foreground` it serves until no terminals and no clients remain.
//!
//! A server the keeper started says which upgrades it can take part in, and
//! when the keeper asks it to hand itself to a newer build's server
//! (ADR-0037), it does; once handed over it exits at once, before any lock,
//! listener or terminal of its own drops.
//!
//! `witty-server --take-over` is how a newer build's window upgrades: it has
//! the keeper start this executable as `--foreground --keeper --take-over`,
//! which takes over from the running server (its terminals, screens,
//! workspaces, listeners and locks; see `upgrade`), and waits for the
//! upgrade to end. It prints one line on stdout and exits 0 when the new
//! server took over, 75 when another upgrade is in progress (ask again after
//! it), and 1 when it did not happen: the running server serves on, or, when
//! none ran, the new server started as a plain one. A server that did not
//! take over exits at once, dropping nothing.
//!
//! What a server's exit code says:
//! - 0: it stopped, or stepped aside for a server already running;
//! - 1: an error, or an upgrade's new server that did not take over;
//! - 2: usage;
//! - 3: it refused to start, as another server uses the state folder;
//! - 4: it handed itself over to a newer build's server
//!   (`witty_protocol::keeper::SERVER_HANDED_OVER`); the keeper keeps what
//!   an upgrade that fails afterwards gives back to it, where after a 0 it
//!   lets go;
//! - 130 and 143: a second `SIGINT` or `SIGTERM`.
//!
//! The server the keeper starts gets a hidden `--keeper` after `--foreground`
//! (a plain start does not): it connects to the keeper as a server, registers
//! each terminal it starts there, and closes the keeper's copy whenever a
//! terminal ends, so a program gets its hangup. When that connection fails
//! the server runs without a keeper, logging it at `warn`.
//!
//! A server started for want of a working keeper gets a hidden
//! `--no-keeper <why>` there instead, and logs the cause at `warn`. The flag
//! describes that one start: it is not stored, and neither an upgrade nor a
//! restart carries it.
//!
//! A server that should have a keeper and has none (started with
//! `--no-keeper`, or with `--keeper` and not connected) tells the first
//! window that crash protection is off; when the keeper goes while the server
//! runs, it tells every window open then, or the next to open when none is.
//! The Overview says so for as long as it lasts (ADR-0050). A server run by
//! hand with `--foreground` alone, or on a platform with no keeper, says
//! nothing.
//!
//! On Linux, below the user's systemd manager, the keeper and the servers it
//! starts share a systemd scope of their own, and each terminal's program
//! gets one, so that a memory kill in one terminal, or the end of the unit
//! Witty was started from, does not end the others. The process that starts
//! the keeper places it, or the server when it starts without one; the 2 s
//! above cover that. A process that cannot be placed starts in the unit of
//! the one that starts it, as every process does elsewhere; the server logs
//! the unit it runs in at start. A server run by hand with `--foreground`
//! stays where it is, and so does a keeper that already runs.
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
//! The workspace layouts and Recently closed live in `$XDG_STATE_HOME/witty`.
//!
//! Log level: `WITTY_LOG` (`error`, `warn`, `info`, `debug`, `trace`;
//! default `info`). Terminal content is only ever logged at `trace`.
//!
//! `WITTY_LATENCY_TRACE=1` turns on the latency split trace's server half:
//! one `info` line on target `witty_latency` per key (see
//! `scripts/latency-split.sh`). That target reaches the log only then.
//!
//! `witty-server hook <adapter-id>` is the agent hook client (ADR-0019): an
//! agent runs it for each hook event with the event's JSON on stdin. The named
//! adapter reduces the event, and the client sends it as one line to the hook
//! socket named by `WITTY_HOOK_SOCKET` for the terminal named by
//! `WITTY_TERMINAL_ID`. A bare `hook` (global hooks written before hook
//! commands named their adapter) means Claude Code. It never starts a server,
//! prints nothing and always exits 0.
//!
//! `witty-server hook <adapter-id> --wait` is the second hook client
//! (ADR-0022): it waits until a message from another agent arrives, prints a
//! fixed notice to stderr and exits 2, which wakes the agent. Every other end
//! is silent with exit code 0; see `wait`.
//!
//! `witty-server mcp <adapter-id>` is the MCP server through which an agent
//! lists, messages and answers the others (ADR-0022), on stdin and stdout
//! until stdin closes; see `mcp`. An adapter without messages exits 2.

mod daemon;
mod hook;
#[cfg(target_os = "linux")]
mod keeper;
mod log;
mod mcp;
mod settings;
mod signals;
mod state_lock;
#[cfg(test)]
mod test_witty;
mod tray_helper;
#[cfg(target_os = "linux")]
mod upgrade;
mod wait;

use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Context;
use crossbeam_channel::Receiver;
use witty_persist::{JsonLayoutCodec, JsonLayoutStore, JsonMailboxStore, JsonSessionStore};
use witty_platform::{
    Listener, PlatformError, ServerLock, StateLock, config_path, listen_at, lock_server,
    lock_state, runtime_dir, socket_path_in, state_dir,
};
use witty_protocol::keeper::SERVER_HANDED_OVER;
use witty_pty::PtySpawner;
use witty_server::{Served, ServerConfig, ServerError, ServerLocks, run_with_shutdown};
use witty_server_app::{Composition, HookSocket, OnFailure, Services, ShellIntegration, compose};
use witty_term::ports::TerminalSpawner;

use crate::daemon::{daemonize, serve_exit};
use crate::hook::{agent_adapters, agent_configs, agent_process, hook_client};
use crate::log::{
    Foreground, KeeperArg, TAKE_OVER_ARG, init_tracing, latency_trace, parse_foreground,
};
use crate::mcp::mcp_server;
use crate::settings::{forward_reloads, live_settings, load_at_start, warn_settings_errors};
use crate::signals::spawn_signal_thread;
use crate::state_lock::{
    LOCK_WAIT, pause_until, server_runs, state_lock_or_without, take_lock, while_held,
};
use crate::tray_helper::tray_launcher;
use crate::wait::waiting_hook;

const USAGE: &str =
    "usage: witty-server [--foreground | hook [<adapter-id> [--wait]] | mcp <adapter-id>]";
/// Makes `hook` wait for a message instead of reporting an event.
const WAIT_ARG: &str = "--wait";

fn main() -> anyhow::Result<ExitCode> {
    // Git starts this helper with one prompt argument. Never enter logging or service
    // startup, and return the answer only to the pipe inherited from Git.
    if let Some((ok, answer)) = witty_git::askpass::handle() {
        use std::io::Write as _;
        return Ok(
            if ok && writeln!(std::io::stdout().lock(), "{answer}").is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            },
        );
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => daemonize(),
        #[cfg(target_os = "linux")]
        [flag] if flag == TAKE_OVER_ARG => Ok(daemon::take_over()),
        _ if let Some(run) = parse_foreground(&args) => serve_exit(serve(&run)),
        [cmd, adapter @ ..] if cmd == "hook" && adapter.len() <= 1 => {
            // The client prints nothing, not even an adapter's panic.
            std::panic::set_hook(Box::new(|_| {}));
            Ok(hook_client(
                std::io::stdin(),
                adapter.first().map(String::as_str),
                agent_adapters,
                agent_process,
                std::env::var_os("WITTY_TERMINAL_ID"),
                std::env::var_os("WITTY_HOOK_SOCKET"),
            ))
        }
        [cmd, adapter, flag] if cmd == "hook" && flag == WAIT_ARG => Ok(waiting_hook(adapter)),
        [cmd, adapter] if cmd == "mcp" => Ok(mcp_server(adapter)),
        _ => {
            eprintln!("{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}

/// What every start of the server shares, read before it takes its locks or listens.
struct Base<'a> {
    /// `config.toml`'s path, watched while the server runs.
    config: PathBuf,
    /// The state folder.
    state: PathBuf,
    /// The runtime folder: the sockets and the server lock.
    dir: PathBuf,
    /// The server socket's path.
    socket: PathBuf,
    /// The settings read at start.
    settings: witty_config::Settings,
    latency_trace: bool,
    /// What the command line says of the keeper.
    keeper: KeeperArg<'a>,
    /// A message here (`SIGTERM`) ends everything.
    shutdown: Receiver<()>,
}

fn serve(run: &Foreground<'_>) -> anyhow::Result<()> {
    // Before the log or anything else opens: with no home folder the server exits here.
    let config = config_path()?;
    let state = state_dir()?;
    let latency_trace = latency_trace(std::env::var("WITTY_LATENCY_TRACE").ok().as_deref());
    init_tracing(latency_trace, &run.log);
    if let KeeperArg::Missing(why) = run.keeper {
        tracing::warn!(
            why,
            "started without the keeper: terminals will not outlive a crash of this server"
        );
    }
    #[cfg(feature = "test-hooks")]
    witty_server_app::test_hooks::hold_start();
    // Installed before the socket exists, so any client that can reach this
    // server can rely on SIGTERM being a graceful quit. The signals thread
    // only sends: the router ends everything on its own thread. A second
    // SIGINT or SIGTERM exits at once, so a wedged router cannot make the
    // server unstoppable; SIGHUP never counts as that second signal.
    let (shutdown_tx, shutdown) = crossbeam_channel::bounded(1);
    if let Err(e) = spawn_signal_thread(shutdown_tx) {
        tracing::warn!(error = %e, "SIGTERM will kill the server at once; the last saved layouts still restore");
    }
    let loaded = load_at_start(&config);
    warn_settings_errors(&loaded.errors);
    let dir = runtime_dir().context("runtime directory")?;
    let base = Base {
        config,
        state,
        socket: socket_path_in(&dir),
        dir,
        settings: loaded.settings,
        latency_trace,
        keeper: run.keeper,
        shutdown,
    };
    // An upgrade's new server (ADR-0037): it takes over from the running server, or starts as below when there is
    // none to take over from.
    #[cfg(target_os = "linux")]
    if run.take_over {
        return upgrade::serve(base);
    }
    let Some(held) = take_locks(&base)? else {
        return Ok(());
    };
    // After the lock and the main socket: a second server has exited by now,
    // so it never takes the hook socket. The router holds the agent host; it
    // stops when the last handle goes, after the router.
    let services = compose(&composition(&base, HookSocket::Bind, ShellIntegration::Now))
        .context("compose the server's services")?;
    // A server the keeper started registers its terminals with it (ADR-0037). After the lock: a second server
    // that steps aside never connects.
    #[cfg(target_os = "linux")]
    let keeper = keeper::link(
        base.keeper == KeeperArg::Started,
        &base.dir,
        services.inbox.keeper_events(),
    );
    serve_held(
        base,
        held,
        services,
        #[cfg(target_os = "linux")]
        keeper.as_ref(),
    )
}

/// The locks and the server socket of a server that starts on its own (not taking over).
struct Held {
    server_lock: ServerLock,
    state_lock: Option<StateLock>,
    listener: Listener,
}

/// Takes the server lock, the state folder's lock and the server socket, in that order; `None` when another
/// server runs (logged), so this one exits.
///
/// # Errors
/// A lock or the socket failed other than for another server.
fn take_locks(base: &Base<'_>) -> anyhow::Result<Option<Held>> {
    // The lock comes first: bind and listen are separate steps, so a second
    // server starting at the same moment could otherwise take the socket.
    let lock_deadline = Instant::now() + LOCK_WAIT;
    let mut pause = |d| pause_until(lock_deadline, d);
    let mut was_held = false;
    let lock = take_lock(
        || lock_server(&base.dir),
        || {
            was_held = true;
            server_runs(&base.socket)
        },
        &mut pause,
    )
    .context("take the server lock")?;
    let Some(server_lock) = lock else {
        return Ok(None);
    };
    // Before the listener, so no client reaches a server that will not run. Taken after the server
    // lock, so dropped before it: a server waiting for a finishing one's server lock finds the
    // state folder free. What lets go of a killed server's locks and socket closes them one by one, so after a wait
    // for the first the others are waited for too.
    let state_lock = state_lock_or_without(if was_held {
        while_held(|| lock_state(&base.state), &mut pause)
    } else {
        lock_state(&base.state)
    })?;
    let listener = if was_held {
        while_held(|| listen_at(&base.socket), &mut pause)
    } else {
        listen_at(&base.socket)
    };
    let listener = match listener {
        Ok(l) => l,
        Err(PlatformError::AlreadyRunning { .. }) => {
            tracing::info!("a server is already listening; exiting");
            return Ok(None);
        }
        Err(e) => return Err(e).context("listen"),
    };
    Ok(Some(Held {
        server_lock,
        state_lock,
        listener,
    }))
}

/// Serves on `held` with `services` until the server ends (see [`run_server`]).
fn serve_held(
    base: Base<'_>,
    held: Held,
    services: Services,
    #[cfg(target_os = "linux")] keeper: Option<&Arc<keeper::KeeperLink>>,
) -> anyhow::Result<()> {
    let Held {
        server_lock,
        state_lock,
        listener,
    } = held;
    let locks = handover_locks(&server_lock, state_lock.as_ref());
    // The locks are held until the server returns: the state lock drops before the server lock.
    let served = run_server(
        base,
        services,
        locks,
        #[cfg(target_os = "linux")]
        keeper,
        |cfg, shutdown| run_with_shutdown(listener, cfg, shutdown),
    );
    drop((state_lock, server_lock));
    served
}

/// The services' composition for `base`, the hook socket bound as `hook_socket` says and the shell integration
/// installed as `shell_integration` says.
fn composition(
    base: &Base<'_>,
    hook_socket: HookSocket,
    shell_integration: ShellIntegration,
) -> Composition {
    let (claude, codex) = agent_configs();
    Composition {
        runtime: base.dir.clone(),
        state: base.state.clone(),
        claude,
        codex,
        on_failure: OnFailure::RunWithout,
        hook_socket,
        shell_integration,
    }
}

/// Git with this process's environment and program (which answers its password prompts), its settings and what the user
/// trusts kept in the folder `state`.
fn git(state: &Path) -> witty_git::Git {
    witty_git::Git::new(std::env::vars_os())
        .with_askpass(std::env::current_exe().ok())
        .with_settings(Box::new(witty_persist::JsonGitSettings::new(state)))
        .with_trust(Box::new(witty_persist::JsonGitTrust::new(state)))
}

/// Configures the server on `services` and `locks` (copies to hand over in an upgrade), runs it with `serve` until
/// it ends, and ends as it did: a server handed over exits with [`SERVER_HANDED_OVER`] at once, and one that did not
/// take over (an upgrade's new server) exits 1 at once, once the keeper has handled its report; neither drops anything
/// more.
fn run_server(
    base: Base<'_>,
    services: Services,
    locks: Option<ServerLocks>,
    #[cfg(target_os = "linux")] keeper: Option<&Arc<keeper::KeeperLink>>,
    serve: impl FnOnce(ServerConfig, Receiver<()>) -> Result<Served, ServerError>,
) -> anyhow::Result<()> {
    let Services {
        context,
        programs,
        agents,
        discovery,
        inbox,
        hook_socket,
        integration_dir,
    } = services;
    let at_start = live_settings(&base.settings);
    // A second server has exited before it watches. Kept until the server returns; without it the server runs on
    // the settings it started with.
    let (live_tx, live) = crossbeam_channel::unbounded();
    let _watcher = witty_config::watch(
        &base.config,
        base.settings.clone(),
        forward_reloads(live_tx),
    )
    .inspect_err(|e| tracing::warn!(error = %e, "settings will not follow the file"))
    .ok();
    tracing::info!(
        shell = ?at_start.shell,
        pid = std::process::id(),
        unit = daemon::own_unit(),
        "server starting"
    );
    let spawner = terminal_spawner();
    #[cfg(feature = "test-hooks")]
    let spawner = witty_server_app::test_hooks::spawner(spawner);
    let mut cfg = ServerConfig::new(
        Box::new(JsonSessionStore::new(&base.state)),
        spawner,
        at_start,
    );
    #[cfg(feature = "test-hooks")]
    witty_server_app::test_hooks::patience(&mut cfg);
    cfg.layouts = Box::new(JsonLayoutStore::new(&base.state));
    cfg.layout_codec = Some(Arc::new(JsonLayoutCodec));
    cfg.mailbox = Box::new(JsonMailboxStore::new(&base.state));
    cfg.integration_dir = integration_dir;
    cfg.host_name = witty_platform::host_name();
    cfg.context = context;
    cfg.programs = programs;
    cfg.git = Some(Arc::new(git(&base.state)));
    cfg.hosting_providers = vec![
        Arc::new(witty_hosting::GitHubCli::new()),
        Arc::new(witty_hosting::GitLabCli::new()),
    ];
    cfg.hosting_prefs = Some(Arc::new(witty_persist::JsonHostingPrefs::new(&base.state)));
    cfg.agents = agents;
    cfg.discovery = Some(discovery);
    cfg.inbox = inbox;
    // Agents and their tools derive its path from the hook socket's, which their terminal names.
    cfg.control_socket = hook_socket
        .as_deref()
        .map(|hooks| witty_agents::control_socket_beside(Path::new(hooks)));
    cfg.hook_socket = hook_socket;
    cfg.helper = tray_launcher(std::env::var("WITTY_TRAY").ok().as_deref());
    #[cfg(target_os = "linux")]
    if let Some(link) = keeper {
        cfg.keeper = Arc::clone(link) as Arc<dyn witty_server::TerminalKeeper>;
    }
    #[cfg(target_os = "linux")]
    let linked = keeper.is_some();
    #[cfg(not(target_os = "linux"))]
    let linked = false;
    cfg.crash_protection_off = base.keeper.off(linked);
    cfg.latency_trace = base.latency_trace;
    cfg.live = live;
    cfg.locks = locks;
    #[cfg(feature = "takeover-faults")]
    {
        cfg.takeover_hold = witty_server_app::takeover_faults::hold();
    }
    let served = serve(cfg, base.shutdown);
    match served {
        Ok(Served::HandedOver) => {
            // The newer build's server holds the terminals, the listeners and the locks now (ADR-0037): nothing
            // else runs or drops here (no keeper finish, no lock or listener drop). The exit closes this process's
            // copies.
            tracing::info!("handed over to a newer build's server; exiting");
            std::process::exit(SERVER_HANDED_OVER);
        }
        Ok(Served::Aborted) => {
            // The terminals built are the older server's again, or the keeper's: nothing here may drop them. The
            // keeper handles the report first (`TakeOverResult`), so it knows this server holds nothing.
            #[cfg(target_os = "linux")]
            if let Some(link) = keeper {
                link.finish(keeper::FINISH_WAIT);
            }
            tracing::info!("did not take over; exiting");
            std::process::exit(1);
        }
        Ok(Served::Stopped) | Err(_) => {}
    }
    // Every terminal is closed in the keeper by now: once it has handled that, it holds nothing for this server,
    // so it does not restart it when it exits. Not after a panic that left the terminals to the keeper: the
    // process exits at once, non-zero (the error below), and the keeper restarts the server, which takes them over.
    // Before it exits, the link's backlog is written out (bounded by `FLUSH_WAIT`), so no queued `Register` is lost; a
    // backlog not all written (the link lost, or the wait passed) is logged.
    #[cfg(target_os = "linux")]
    if let Some(link) = keeper {
        if matches!(served, Err(ServerError::TerminalsLeftToKeeper)) {
            link.flush_before_exit();
        } else {
            link.finish(keeper::FINISH_WAIT);
        }
    }
    let _stopped = served.context("server")?;
    tracing::info!("server stopped");
    Ok(())
}

/// The spawner of real terminals: each program in a systemd scope of its own where this process can ask for one
/// ([`SystemdScopes::for_this_process`](witty_platform::SystemdScopes::for_this_process)). Logs which.
fn terminal_spawner() -> Arc<dyn TerminalSpawner> {
    #[cfg(target_os = "linux")]
    if let Some(scopes) = witty_platform::SystemdScopes::for_this_process() {
        tracing::info!("asking systemd for a scope of its own for each new terminal");
        return Arc::new(witty_pty::ScopedPtySpawner::new(Arc::new(scopes)));
    }
    tracing::info!(
        "terminals get no systemd scopes: this server is not below a systemd user manager, or has no absolute \
         XDG_RUNTIME_DIR"
    );
    Arc::new(PtySpawner)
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
