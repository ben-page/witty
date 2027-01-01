//! `witty`: the composition root of the Witty client window.
//!
//! It loads the settings and the remembered client state (the scratch
//! terminal's height), decides how to start the server when none is running,
//! and opens a [`ClientApp`] window. The window attaches to the most
//! recently detached workspace, or a new one. When the server asks for
//! another window (Move Tab to New Window, a tab dropped outside every
//! window), this executable starts itself again with the hidden option
//! `--attach-workspace ID`; New Window starts it with the hidden
//! `--new-workspace [--cwd-from TERMINAL] [--name NAME]` (a new workspace
//! whose tab starts in that terminal's folder; New Workspace in window mode
//! passes the name the user gave it). One process per window; the two
//! options exclude each other. A single window mode handoff carries no name.
//!
//! When the launch names a missing built-in profile, `startup` asks the server
//! for the installed programs before a handoff or a new window resolves it.
//!
//! In single window mode (`[workspaces] window_mode = "single"`) a launch
//! first hands its request to a running server (`witty_ui::hand_off`): the
//! window used most recently, unless it said another mode, carries it out and
//! is raised with this process's activation token (`XDG_ACTIVATION_TOKEN`, else
//! X11's `DESKTOP_STARTUP_ID`), and this process exits 0 without showing
//! a window. With no such window, the same connection becomes this window's;
//! with no server, it starts as usual. `--overview`, and the debugging
//! options `--screenshot`, `--debug-action` and `--maximized`, open their own
//! window instead.
//!
//! `--overview` opens a window with no workspace that shows only the
//! Overview (the tray's Open Overview, and the server's `OpenOverview` when
//! no window is open, start it so); with `--confirm-quit-all` the Overview
//! opens asking to quit Witty (the tray's Close All…). It excludes the two
//! options above. If no server is running, the window starts one and still
//! shows only the Overview (Recently closed, and any restored workspaces),
//! with no new workspace: the empty window keeps the server (ADR-0035).
//! `--confirm-quit-all` with no server has nothing to quit: it starts none
//! and exits 0.
//!
//! An upgrade (ADR-0037) replaces each window of the older build with this
//! executable, run with the window's target and the hidden `--relaunched`
//! (and `--clipboard-fd N` when it carries text): such a window waits for the
//! new server instead of starting one, is never handed off, and sets the
//! carried clipboard and primary selection (the clipboard before the window
//! opens, where the compositor allows it). Read first, before any thread
//! could open a descriptor of that number.
//!
//! Debugging and GUI-check options:
//! - `--foreground-server`: if no server is running, start
//!   `witty-server --foreground` as a child of this process, so its log goes
//!   to this terminal.
//! - `--screenshot FILE MS`: save a PNG of the window `MS` milliseconds after
//!   start, then close the window (the workspace stays, as with Close Window).
//! - `--debug-action NAME` (repeatable): run a shortcut action, by its config
//!   name (`split_right`, `select_all`, ...), once the first screen arrives.
//! - `--maximized`: open the window maximized (the latency probe's `witty`
//!   preset uses it).
//! - `--grid COLSxROWS` (not in the usage line; for benchmarks): size the
//!   window at start so its first pane holds exactly that grid (for example
//!   `--grid 103x28`, the v0 spike's grid), accounting for the menu bar, tab
//!   bar, padding and the font's cell size. Afterwards the window resizes
//!   freely.
//!
//! The process exits non-zero when the window closed because its GPU device was lost (the
//! terminals stay on the server; a new window shows them), or when a `--screenshot` run saved no
//! screenshot.
//!
//! Log level: `WITTY_LOG` (`error`, `warn`, `info`, `debug`, `trace`; default
//! `warn`). Terminal content is never logged.
//!
//! `WITTY_LATENCY_TRACE=1` turns on the latency split trace's client half:
//! one `info` line on target `witty_latency` per drawn update (see
//! `scripts/latency-split.sh`), logged whatever `WITTY_LOG` says. That target
//! reaches the log only then. A server this window starts inherits the
//! variable.

mod args;
#[cfg(target_os = "linux")]
mod autostart;
mod gpu;
mod handoff;
mod logging;
mod relaunch;
mod screenshot;
mod server_start;
mod settings_port;
mod startup;
mod upgrade_port;
mod window_launch;

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::anyhow;
use witty_core::{ClientState, ClientStateStore};
use witty_persist::JsonClientStateStore;
use witty_ui::{
    AppOptions, ClientApp, Connect, OpenWindow, ProfileSource, Screenshot, SettingsFileError,
    WindowFailure, WorkspaceSource, connect_or_start_server, native_options,
};

use crate::args::{client_env, parse_args, usage};
use crate::gpu::gpu_power;
use crate::handoff::{Start, hand_off, nothing_to_quit, server_running};
use crate::logging::{init_tracing, latency_trace};
use crate::screenshot::{screenshot_exit, screenshot_saver, window_exit};
use crate::server_start::start_server;
use crate::settings_port::SettingsFilePort;
use crate::window_launch::open_window;

fn main() -> anyhow::Result<ExitCode> {
    let latency_trace = latency_trace(std::env::var("WITTY_LATENCY_TRACE").ok().as_deref());
    init_tracing(latency_trace);
    let args = parse_args(std::env::args().skip(1))?;
    if args.help {
        println!("{}", usage());
        return Ok(ExitCode::SUCCESS);
    }
    let handed = relaunch::handed(args.relaunched.as_ref().and_then(|r| r.clipboard_fd));
    let settings_path = witty_platform::config_path()?;
    let state_dir = witty_platform::state_dir()?;
    // Where the keeper listens; without it no server can hand over, and the window offers Restart Now.
    let runtime_dir = witty_platform::runtime_dir()
        .inspect_err(|e| tracing::warn!(error = %e, "no runtime folder: upgrades are off"))
        .ok();
    let foreground = args.foreground_server;
    // The window's connector: the server's socket, starting the server when none answers.
    let connect: Connect =
        Arc::new(move |req| connect_or_start_server(|| start_server(foreground), req));
    let loaded = startup::launch_settings(&settings_path, &args, &connect);
    for e in &loaded.errors {
        tracing::warn!(key = e.key().unwrap_or("(whole file)"), error = %e, "settings file error");
    }
    let settings_errors = loaded.errors.iter().map(SettingsFileError::from).collect();
    let settings = loaded.settings;
    // The one read of the home folder: where a profile's `~` goes and what the Overview shows as `~`.
    let home = witty_platform::home_dir().and_then(|p| p.into_os_string().into_string().ok());
    let env = client_env(|name| std::env::var(name).ok());
    if nothing_to_quit(args.overview, server_running) {
        tracing::info!("no server is running: nothing to quit");
        return Ok(ExitCode::SUCCESS);
    }
    let Start::Window(connection) =
        hand_off(&args, &settings, home.as_deref(), &env, latency_trace)
    else {
        return Ok(ExitCode::SUCCESS);
    };
    // The window is created transparent only when opacity is below 1.0 at start.
    let transparent = settings.window.opacity < 1.0;
    let catalog = witty_persist::JsonWorkspaceCatalog::new(&state_dir);
    let client_state_store = Arc::new(JsonClientStateStore::new(&state_dir));
    let client_state = client_state_store.load().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "could not load the client state; using defaults");
        ClientState::default()
    });
    let open_window: OpenWindow = Arc::new(|launch| open_window(&launch));
    let screenshot_asked = args.screenshot.is_some();
    let screenshot_taken = Arc::new(AtomicBool::new(false));
    let screenshot = args.screenshot.map(|(path, after)| Screenshot {
        after,
        save: screenshot_saver(path, screenshot_taken.clone()),
    });
    let failure = WindowFailure::default();
    let gpu_power = gpu_power(&settings);
    let settings_port = SettingsFilePort::start(&settings_path, state_dir, settings.clone());
    let options = AppOptions {
        settings_path,
        settings,
        settings_port: Box::new(settings_port),
        home,
        login_shell: witty_platform::login_shell(),
        settings_errors,
        connect,
        screenshot,
        debug_actions: args.debug_actions,
        grid: args.grid,
        attach: args.attach,
        // After the built-in actions: "New Tab: <profile>" entries.
        palette_sources: vec![Box::new(ProfileSource), Box::new(WorkspaceSource)],
        client_state,
        client_state_store,
        catalog: Arc::new(move |request| catalog.apply(request)),
        open_window,
        desktop: Arc::new(xdg_desktop()),
        files: Arc::new(witty_preview::LocalFiles),
        mounts: mounts(),
        editor_env: witty_ui::EditorVars {
            visual: std::env::var("VISUAL").ok(),
            editor: std::env::var("EDITOR").ok(),
        },
        first_profile: args.profile,
        overview: args.overview,
        latency_trace,
        connection,
        env,
        failure: failure.clone(),
        gpu_power,
        upgrade: Arc::new(upgrade_port::KeeperUpgrade::new(runtime_dir)),
        relaunched: args.relaunched.is_some(),
        handed,
    };
    let mut native = native_options(transparent, gpu_power);
    if args.maximized {
        native.viewport = native.viewport.with_maximized(true);
    }
    eframe::run_native(
        "witty",
        native,
        Box::new(move |cc| Ok(Box::new(ClientApp::new(cc, options)?))),
    )
    .map_err(|e| anyhow!("window: {e}"))?;
    Ok(window_exit(
        failure.failed(),
        screenshot_exit(screenshot_asked, &screenshot_taken),
    ))
}

/// The mounts this process sees; none where Witty has no way to read them.
#[cfg(target_os = "linux")]
fn mounts() -> Arc<dyn witty_platform::MountTable> {
    witty_platform::mount_table()
}

/// The mounts this process sees; none where Witty has no way to read them.
#[cfg(not(target_os = "linux"))]
fn mounts() -> Arc<dyn witty_platform::MountTable> {
    Arc::new(witty_platform::NoMountTable)
}

/// The freedesktop desktop, its data dirs from this process's `XDG_DATA_HOME`, `XDG_DATA_DIRS` and home.
fn xdg_desktop() -> witty_platform::XdgDesktop {
    witty_platform::XdgDesktop::new(
        std::env::var_os("XDG_DATA_HOME"),
        std::env::var_os("XDG_DATA_DIRS"),
        witty_platform::home_dir(),
    )
}
