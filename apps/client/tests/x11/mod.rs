//! The X11 desk the raising test runs on: Xvfb on a free display, a window manager (Openbox or xfwm4) under a
//! private session bus (`dbus-run-session`), lavapipe as the only Vulkan driver, and a sandbox (fresh
//! `XDG_RUNTIME_DIR`, `XDG_STATE_HOME`, `XDG_CONFIG_HOME` and `HOME`, no `WAYLAND_DISPLAY`) so nothing reaches the
//! user's desktop or a live Jetty. Every process the desk starts gets an environment built from nothing
//! (`env_clear`), so no `DISPLAY`, bus or `XDG_*` variable of the shell that ran the test leaks in.
//!
//! The desk drives Jetty's windows with XTEST input on a connection of its own and reads what the window manager
//! did from the root window (`_NET_ACTIVE_WINDOW`, `_NET_CLIENT_LIST`) and from each window (`_NET_WM_PID`,
//! `WM_HINTS` urgency). A second connection listens on the root window (`SubstructureNotify`) for every
//! `_NET_ACTIVE_WINDOW` request any client sends, for the whole run. The tray's way in is a socket connection
//! attached as the tray (no `jetty-tray` runs: `JETTY_TRAY=0`), which receives the Overview and sends
//! `RaiseWorkspace`. Each window is moved into a tile of its own on a 1920x1200 screen, so a click in a window's
//! middle lands in it. xfwm4 runs with `prevent_focus_stealing` on (see [`Wm::configure`]).
//!
//! The binaries: `jetty` is cargo's (`CARGO_BIN_EXE_jetty`); `jetty-server` and `jetty-keeper` are found where
//! `jetty` finds them at run time, beside it (`scripts/check-ignored.sh x11` builds them first). A missing tool or
//! binary fails the desk's start, naming it.
//!
//! Teardown stops only what the desk started: every process whose environment holds the sandbox's
//! `XDG_RUNTIME_DIR` (the windows, the server and keeper they started, the window manager, its bus and whatever
//! the bus activated, terminals), each opened by pidfd and checked again before it is signalled, and then Xvfb,
//! the desk's own child.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use jetty_platform::{ActivationToken, ProcessHandle, Signal};
use jetty_protocol::{
    AttachTo, ClientEnv, ClientMsg, OverviewView, ServerMsg, TerminalId, WireToken, WorkspaceId,
};
use jetty_ui::latency::FrameStamps;
use jetty_ui::{ConnectRequest, Connection, Incoming, ServerStart, over_socket};
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConfigureWindowAux,
    ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Window, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// How long a window may take to appear: a debug `jetty` on lavapipe, which may first start the server.
pub const APPEAR: Duration = Duration::from_secs(30);
/// How long the window manager may take to activate a window after the request: a generous bound.
pub const ACTIVATE: Duration = Duration::from_secs(5);
/// How long a refused raise may take to set the urgency hint: the window's focus wait is 500 ms.
pub const URGENT: Duration = Duration::from_secs(2);
/// The bound of a setup step: Xvfb, the window manager, an attach, a property.
const SETUP: Duration = Duration::from_secs(20);
/// Between two looks at a property: a polling interval, never a synchronisation point.
const POLL: Duration = Duration::from_millis(20);
/// How long a process stopped with `SIGTERM` has before it is killed.
const STOP_WAIT: Duration = Duration::from_secs(3);

/// `WM_HINTS`'s urgency flag (ICCCM `XUrgencyHint`).
const URGENCY_HINT: u32 = 1 << 8;
/// The lavapipe Vulkan driver's manifest: the only driver the windows may use, so the test never touches a GPU.
const LAVAPIPE_ICD: &str = "/usr/share/vulkan/icd.d/lvp_icd.json";
/// `PATH` for every process the desk starts: the system's, never the user's (`~/.cargo/bin` holds a released
/// Jetty).
const SYSTEM_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
/// xfwm4's settings in the sandbox (xfconf's channel file): focus stealing prevention on.
const XFWM4_SETTINGS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<channel name="xfwm4" version="1.0">
  <property name="general" type="empty">
    <property name="prevent_focus_stealing" type="bool" value="true"/>
  </property>
</channel>
"#;
/// The screen's four tiles (top left corners), one per window the cases open, in order; the screen is
/// 1920x1200.
const TILES: [(i16, i16); 4] = [(0, 0), (960, 0), (0, 600), (960, 600)];
/// A tile's window size, short of the tile so a frame's border and title fit.
const TILE_WIDTH: u16 = 900;
const TILE_HEIGHT: u16 = 540;

x11rb::atom_manager! {
    /// The atoms the desk reads and writes.
    pub Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW,
        _NET_CLIENT_LIST,
        _NET_SUPPORTING_WM_CHECK,
        _NET_WM_PID,
        _NET_WM_USER_TIME,
        WM_CLASS,
        UTF8_STRING,
        _NET_WM_NAME,
    }
}

/// The window manager the desk runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wm {
    /// Openbox.
    Openbox,
    /// xfwm4, compositor off.
    Xfwm4,
}

impl Wm {
    fn program(self) -> &'static str {
        match self {
            Self::Openbox => "openbox",
            Self::Xfwm4 => "xfwm4",
        }
    }

    /// Writes the window manager's settings into the sandbox's config folder before it starts. xfwm4 gets
    /// `prevent_focus_stealing` (off by default, when it grants every `_NET_ACTIVE_WINDOW` whatever its time;
    /// `netwm.c`, `clientHandleNetActiveWindow`), so a refused raise can be seen. Openbox has no such setting: it
    /// treats every `_NET_ACTIVE_WINDOW` as the user's request and grants it (`event.c`, 3.6.1).
    fn configure(self, sandbox: &Path) -> Result<()> {
        if self == Self::Xfwm4 {
            let dir = sandbox.join("config/xfce4/xfconf/xfce-perchannel-xml");
            fs::create_dir_all(&dir).context("xfconf's folder")?;
            fs::write(dir.join("xfwm4.xml"), XFWM4_SETTINGS).context("xfwm4.xml")?;
        }
        Ok(())
    }

    /// Whether the window manager refuses an activation whose time is older than the user's last input.
    pub fn refuses_older_activations(self) -> bool {
        match self {
            Self::Openbox => false,
            Self::Xfwm4 => true,
        }
    }

    fn args(self) -> &'static [&'static str] {
        match self {
            Self::Openbox => &["--sm-disable"],
            Self::Xfwm4 => &["--compositor=off", "--sm-client-disable"],
        }
    }
}

/// A window the desk found: its X id and the pid it names (`_NET_WM_PID`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Win {
    /// The client window (what `_NET_ACTIVE_WINDOW` names).
    pub xid: Window,
    /// Its `_NET_WM_PID`.
    pub pid: u32,
}

/// One `_NET_ACTIVE_WINDOW` request the root listener saw.
#[derive(Clone, Copy, Debug)]
pub struct ActiveRequest {
    /// The window to activate.
    pub window: Window,
    /// Whose window it is, read by the listener when the request arrived.
    pub owner: Owner,
    /// The source indication (1: an application, 2: a pager).
    pub source: u32,
    /// The request's time; 0 is `CurrentTime`.
    pub time: u32,
}

/// Whose window an [`ActiveRequest`] names, by its `WM_CLASS` when the request arrived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// A `jetty` window.
    Jetty,
    /// Another program's window.
    Other,
    /// The window was gone before the listener read its `WM_CLASS`.
    Gone,
}

/// Every `_NET_ACTIVE_WINDOW` request of the run, and every window seen as a `jetty` window during it.
pub struct Requests {
    /// The requests, in order.
    pub all: Vec<ActiveRequest>,
    /// The `jetty` windows: each top-level window's `WM_CLASS` read when it was created or its `WM_CLASS` changed,
    /// each request's window read when the request arrived, and every window [`X11Desk::jetty_windows`] returned.
    pub jetty_seen: HashSet<Window>,
}

impl Requests {
    /// The requests a `jetty` window sent ([`from_jetty`]).
    pub fn jettys(&self) -> Vec<ActiveRequest> {
        self.all
            .iter()
            .filter(|r| from_jetty(r, &self.jetty_seen))
            .copied()
            .collect()
    }
}

/// Whether `r` came from a `jetty` window: by its `WM_CLASS` when it arrived, or, when its window was gone by then,
/// by whether the window was ever seen as a `jetty` window. A gone window never seen as one is not Jetty's: the
/// listener reads every top-level window's `WM_CLASS` as it is created and as it changes.
pub fn from_jetty(r: &ActiveRequest, jetty_seen: &HashSet<Window>) -> bool {
    match r.owner {
        Owner::Jetty => true,
        Owner::Other => false,
        Owner::Gone => jetty_seen.contains(&r.window),
    }
}

/// Xvfb, a window manager, a sandbox, and the connections that drive and watch them. Dropping it stops
/// everything it started.
pub struct X11Desk {
    /// `<sandbox>`: short (`/tmp/jx…`), since the server's socket path must fit `sun_path`.
    sandbox: tempfile::TempDir,
    display: String,
    bus: String,
    /// The sandbox's processes, stopped when the desk drops (and by [`Drop`] before Xvfb stops).
    sweep: SandboxSweep,
    xvfb: Reaped,
    /// `dbus-run-session` running the window manager.
    wm_process: Reaped,
    /// Our `jetty` children (windows started by other windows are reached by the sandbox sweep).
    windows: Vec<Child>,
    conn: RustConnection,
    root: Window,
    atoms: Atoms,
    /// The root listener: every `_NET_ACTIVE_WINDOW` request seen on the root window, in order.
    watch: RootWatch,
    watcher: Option<thread::JoinHandle<()>>,
    /// The tray-style connection, once the server runs.
    tray: Option<Connection>,
    /// The latest Overview the tray connection received.
    overview: Option<OverviewView>,
    /// The harness's own plain window, once made.
    plain: Option<Window>,
    /// The next free tile ([`TILES`]).
    next_tile: usize,
}

/// Stops every process in the sandbox when dropped ([`sweep`]): from the window manager's spawn on, so a setup step
/// that fails before the desk exists leaves no bus daemon (or what it activated) behind.
struct SandboxSweep(Vec<u8>);

impl Drop for SandboxSweep {
    fn drop(&mut self) {
        sweep(&self.0);
    }
}

/// A child the desk started, killed and waited for when dropped (also when a later setup step fails).
struct Reaped(Child);

impl Reaped {
    /// `SIGTERM`, so Xvfb removes its lock and socket (`/tmp/.X<N>-lock`, `/tmp/.X11-unix/X<N>`), then `SIGKILL`
    /// after [`STOP_WAIT`] if it still runs; then reaps it.
    fn stop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            match ProcessHandle::open(self.0.id()) {
                Ok(h) => {
                    let _ = h.send_signal(Signal::Term);
                    if !h.wait_exit(STOP_WAIT).unwrap_or(false) {
                        let _ = self.0.kill();
                    }
                }
                // No pidfd: killed outright, so the wait below cannot block.
                Err(_) => {
                    let _ = self.0.kill();
                }
            }
        }
        let _ = self.0.wait();
    }
}

impl Drop for Reaped {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Xvfb, `dbus-run-session` and `wm`'s program from the test's `PATH`.
///
/// # Errors
/// One of them is not in `PATH`, or lavapipe, `jetty-server` or `jetty-keeper` is missing: named.
fn tools(wm: Wm) -> Result<[PathBuf; 3]> {
    let find = |program: &str| {
        find_tool(program).with_context(|| format!("the desk needs {program}: not in PATH"))
    };
    let found = [
        find("Xvfb")?,
        find("dbus-run-session")?,
        find(wm.program())?,
    ];
    ensure!(
        Path::new(LAVAPIPE_ICD).is_file(),
        "the desk needs lavapipe (vulkan-swrast): no {LAVAPIPE_ICD}"
    );
    for name in ["jetty-server", "jetty-keeper"] {
        let p = sibling(name);
        ensure!(
            p.is_file(),
            "the desk needs {}: run `cargo build --workspace`",
            p.display()
        );
    }
    Ok(found)
}

/// The first display number the desk tries: high, so it never takes `:0` or a desktop's usual numbers.
const FIRST_DISPLAY: u32 = 99;
/// How many display numbers the desk tries before it gives up.
const DISPLAY_TRIES: u32 = 50;

/// Starts Xvfb on a free display the desk picks: from [`FIRST_DISPLAY`] up, skipping a number another X server
/// holds (`/tmp/.X<N>-lock` or `/tmp/.X11-unix/X<N>`), and the next one when Xvfb exits at once (lost a race for
/// it). `-displayfd 1` with the display given is the readiness signal: Xvfb writes the number once it listens.
fn start_xvfb(exe: &Path) -> Result<(Reaped, String)> {
    for n in FIRST_DISPLAY..FIRST_DISPLAY + DISPLAY_TRIES {
        if Path::new(&format!("/tmp/.X{n}-lock")).exists()
            || Path::new(&format!("/tmp/.X11-unix/X{n}")).exists()
        {
            continue;
        }
        let display = format!(":{n}");
        let mut xvfb = Reaped(
            Command::new(exe)
                .args([
                    display.as_str(),
                    "-displayfd",
                    "1",
                    "-screen",
                    "0",
                    "1920x1200x24",
                    "-nolisten",
                    "tcp",
                ])
                .env_clear()
                .env("PATH", SYSTEM_PATH)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .context("start Xvfb")?,
        );
        let stdout = xvfb.0.stdout.take().context("Xvfb's stdout")?;
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = tx.send(line);
        });
        match rx.recv_timeout(SETUP) {
            Ok(line) if line.trim() == n.to_string() => return Ok((xvfb, display)),
            // End of output with no number: Xvfb exited (the display was taken meanwhile); try the next.
            Ok(line) if line.trim().is_empty() => {}
            Ok(line) => bail!("Xvfb on {display} reported display {:?}", line.trim()),
            Err(_) => bail!("Xvfb on {display} was not ready within {SETUP:?}"),
        }
    }
    bail!(
        "no free display in :{FIRST_DISPLAY}..:{}",
        FIRST_DISPLAY + DISPLAY_TRIES - 1
    )
}

/// `token` as the wire carries it.
fn wire_token(token: Option<&ActivationToken>) -> Result<Option<WireToken>> {
    token
        .map(|t| WireToken::try_new(t.as_str()))
        .transpose()
        .map_err(|e| anyhow!("{e:?}"))
}

/// Where `program` is in the test's `PATH`, if anywhere.
fn find_tool(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|p| p.is_file())
}

/// The program beside `jetty`, where `jetty` looks for it first.
fn sibling(name: &str) -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_jetty")).with_file_name(name)
}

impl X11Desk {
    /// Starts Xvfb and `wm` in a fresh sandbox, the root listener, and the driving connection.
    ///
    /// # Errors
    /// A tool or binary is missing (named), a tool does not start, or the window manager does not announce itself
    /// within the setup bound.
    pub fn start(wm: Wm) -> Result<Self> {
        let [xvfb_exe, dbus_run, wm_exe] = tools(wm)?;
        let sandbox = tempfile::Builder::new()
            .prefix("jx")
            .tempdir_in("/tmp")
            .context("the sandbox folder")?;
        for dir in ["run", "state", "config/jetty", "home"] {
            fs::create_dir_all(sandbox.path().join(dir)).context("a sandbox folder")?;
        }
        fs::set_permissions(
            sandbox.path().join("run"),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .context("chmod the runtime folder")?;
        let (xvfb, display) = start_xvfb(&xvfb_exe)?;

        wm.configure(sandbox.path())?;
        // Declared before the window manager, so dropped after it (before Xvfb) when a later step fails.
        let sweep_guard = SandboxSweep(sandbox_marker(sandbox.path()));
        let bus_file = sandbox.path().join("bus");
        let mut wm_cmd = Command::new(dbus_run);
        wm_cmd
            .arg("--")
            .arg("sh")
            .arg("-c")
            .arg(r#"printf %s "$DBUS_SESSION_BUS_ADDRESS" > "$1"; shift; exec "$@""#)
            .arg("sh")
            .arg(&bus_file)
            .arg(wm_exe)
            .args(wm.args());
        sandbox_env(&mut wm_cmd, sandbox.path(), &display, None);
        let wm_log = fs::File::create(sandbox.path().join("wm.log")).context("wm.log")?;
        let wm_process = Reaped(
            wm_cmd
                .stdin(Stdio::null())
                .stdout(wm_log.try_clone().context("wm.log")?)
                .stderr(wm_log)
                .spawn()
                .context("start the window manager")?,
        );

        let (conn, screen) = RustConnection::connect(Some(&display)).context("connect to Xvfb")?;
        let root = conn.setup().roots[screen].root;
        let atoms = Atoms::new(&conn)?.reply()?;
        let (watch, watcher) = watch_root(&display)?;
        let watcher = Some(watcher);

        let mut desk = Self {
            sandbox,
            display,
            bus: String::new(),
            sweep: sweep_guard,
            xvfb,
            wm_process,
            windows: Vec::new(),
            conn,
            root,
            atoms,
            watch,
            watcher,
            tray: None,
            overview: None,
            plain: None,
            next_tile: 0,
        };
        let deadline = Instant::now() + SETUP;
        loop {
            let announced = desk
                .root_window_prop(desk.atoms._NET_SUPPORTING_WM_CHECK)?
                .is_some();
            let bus = fs::read_to_string(&bus_file).unwrap_or_default();
            if announced && !bus.is_empty() {
                desk.bus = bus;
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "{} did not set _NET_SUPPORTING_WM_CHECK within {SETUP:?}; its log:\n{}",
                wm.program(),
                fs::read_to_string(desk.sandbox.path().join("wm.log")).unwrap_or_default()
            );
            thread::sleep(POLL);
        }
        Ok(desk)
    }

    /// Writes `text` as the sandbox's `config.toml`, before the first window starts.
    pub fn write_config(&self, text: &str) -> Result<()> {
        fs::write(self.sandbox.path().join("config/jetty/config.toml"), text)
            .context("write config.toml")
    }

    /// Starts `jetty args…` (debug log to `<sandbox>/<log>.log`) and waits for its window.
    pub fn open(&mut self, log: &str, args: &[&str]) -> Result<Win> {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jetty"));
        cmd.args(args);
        sandbox_env(
            &mut cmd,
            self.sandbox.path(),
            &self.display,
            Some(&self.bus),
        );
        let file = fs::File::create(self.log_path(log)).context("a window log")?;
        let child = cmd
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .stderr(file)
            .spawn()
            .context("start jetty")?;
        let pid = child.id();
        self.windows.push(child);
        let xid = self.wait_for(&format!("jetty ({log}) to map its window"), APPEAR, |d| {
            d.client_list()?
                .into_iter()
                .find(|&w| d.window_pid(w).ok().flatten() == Some(pid))
                .map_or(Ok(None), |w| Ok(Some(w)))
        })?;
        self.tile(xid)?;
        Ok(Win { xid, pid })
    }

    /// Moves `w` into the next free tile of the screen (a `ConfigureRequest` the window manager carries out), so no
    /// window hides another and a click in a window's middle lands in it, and waits until it is there.
    fn tile(&mut self, w: Window) -> Result<()> {
        let (x, y) = TILES[self.next_tile % TILES.len()];
        self.next_tile += 1;
        self.conn
            .configure_window(
                w,
                &ConfigureWindowAux::new()
                    .x(i32::from(x))
                    .y(i32::from(y))
                    .width(u32::from(TILE_WIDTH))
                    .height(u32::from(TILE_HEIGHT)),
            )?
            .check()?;
        self.wait_for(&format!("window {w:#x} to fill its tile"), SETUP, |d| {
            let g = d.conn.get_geometry(w)?.reply()?;
            let at = d.conn.translate_coordinates(w, d.root, 0, 0)?.reply()?;
            let placed = (g.width, g.height) == (TILE_WIDTH, TILE_HEIGHT)
                && (at.dst_x - x).abs() < 64
                && (at.dst_y - y).abs() < 64;
            Ok(placed.then_some(()))
        })
    }

    /// The path of window log `log`.
    pub fn log_path(&self, log: &str) -> PathBuf {
        self.sandbox.path().join(format!("{log}.log"))
    }

    /// The last `lines` lines of every window log, the server's log and the window manager's, for a failure: the
    /// toolkit's and the GPU stack's debug lines left out, each line cut to 400 bytes.
    pub fn logs(&self, lines: usize) -> String {
        let mut out = String::new();
        let mut paths: Vec<PathBuf> = fs::read_dir(self.sandbox.path())
            .map_or_default(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect());
        paths.retain(|p| p.extension().is_some_and(|e| e == "log"));
        paths.sort();
        paths.push(self.sandbox.path().join("state/jetty/server.log"));
        for p in paths {
            let text = fs::read_to_string(&p).unwrap_or_default();
            // Jetty's own lines; the toolkit's and the GPU stack's debug lines drown them.
            let all: Vec<&str> = text
                .lines()
                .filter(|l| !(l.contains(" winit") || l.contains(" wgpu") || l.contains(" naga")))
                .map(|l| l.get(..400).unwrap_or(l))
                .collect();
            let from = all.len().saturating_sub(lines);
            let _ = writeln!(out, "--- {} (last {lines} lines)", p.display());
            for l in &all[from..] {
                out.push_str(l);
                out.push('\n');
            }
        }
        out
    }

    /// The `jetty` windows that are mapped, in `_NET_CLIENT_LIST` order (the harness's plain window left out).
    pub fn jetty_windows(&self) -> Result<Vec<Win>> {
        let mut out = Vec::new();
        for w in self.client_list()? {
            if Some(w) == self.plain || !self.is_jetty(w)? {
                continue;
            }
            if let Some(pid) = self.window_pid(w)? {
                out.push(Win { xid: w, pid });
            }
        }
        self.watch
            .lock()
            .jetty_seen
            .extend(out.iter().map(|w| w.xid));
        Ok(out)
    }

    /// Waits for a `jetty` window not in `known` to be mapped.
    pub fn wait_new_window(&mut self, what: &str, known: &[Win]) -> Result<Win> {
        let known: HashSet<Window> = known.iter().map(|w| w.xid).collect();
        let win = self.wait_for(what, APPEAR, |d| {
            Ok(d.jetty_windows()?
                .into_iter()
                .find(|w| !known.contains(&w.xid)))
        })?;
        self.tile(win.xid)?;
        Ok(win)
    }

    /// Whether `w` is a `jetty` window (`WM_CLASS`'s class).
    fn is_jetty(&self, w: Window) -> Result<bool> {
        let reply = self
            .conn
            .get_property(false, w, self.atoms.WM_CLASS, AtomEnum::STRING, 0, 256)?
            .reply()?;
        Ok(reply.value.split(|b| *b == 0).any(|part| part == b"jetty"))
    }

    /// `_NET_ACTIVE_WINDOW`, `None` when unset or 0.
    pub fn active(&self) -> Result<Option<Window>> {
        self.root_window_prop(self.atoms._NET_ACTIVE_WINDOW)
    }

    /// Waits up to `within` for `win` to be the active window.
    pub fn wait_active(&self, what: &str, win: Window, within: Duration) -> Result<()> {
        self.wait_for(what, within, |d| {
            Ok((d.active()? == Some(win)).then_some(()))
        })
        .with_context(|| format!("the active window is {:?}", self.active().ok().flatten()))
    }

    /// Whether `win`'s `WM_HINTS` has the urgency flag.
    pub fn urgent(&self, win: Window) -> Result<bool> {
        let reply = self
            .conn
            .get_property(false, win, AtomEnum::WM_HINTS, AtomEnum::WM_HINTS, 0, 9)?
            .reply()?;
        Ok(reply
            .value32()
            .and_then(|mut v| v.next())
            .is_some_and(|flags| flags & URGENCY_HINT != 0))
    }

    /// Waits up to `within` for `win`'s urgency hint.
    pub fn wait_urgent(&self, what: &str, win: Window, within: Duration) -> Result<()> {
        self.wait_for(what, within, |d| Ok(d.urgent(win)?.then_some(())))
    }

    /// Every `_NET_ACTIVE_WINDOW` request the listener has read so far (one still on its way may be missing; see
    /// [`Self::all_active_requests`]).
    pub fn active_requests(&self) -> Vec<ActiveRequest> {
        self.watch.lock().requests.clone()
    }

    /// Every `_NET_ACTIVE_WINDOW` request the X server delivered before this call, and every `jetty` window seen:
    /// a marker sent on the listener's own connection to the root window comes back to it after every event queued
    /// before it, and both are read once the listener has recorded the marker.
    ///
    /// # Errors
    /// The marker cannot be sent, or the listener does not record it within the setup bound.
    pub fn all_active_requests(&self) -> Result<Requests> {
        self.watch.sync()
    }

    /// Clicks the middle of `win` with XTEST and waits for the window manager to make it active (click to focus).
    pub fn click(&self, win: Window) -> Result<()> {
        let geometry = self.conn.get_geometry(win)?.reply()?;
        let at = self
            .conn
            .translate_coordinates(win, self.root, 0, 0)?
            .reply()?;
        let x = at.dst_x + i16::try_from(geometry.width / 2)?;
        let y = at.dst_y + i16::try_from(geometry.height / 2)?;
        self.fake(x11rb::protocol::xproto::MOTION_NOTIFY_EVENT, 0, x, y)?;
        self.fake(x11rb::protocol::xproto::BUTTON_PRESS_EVENT, 1, 0, 0)?;
        self.fake(x11rb::protocol::xproto::BUTTON_RELEASE_EVENT, 1, 0, 0)?;
        self.wait_active(
            &format!("window {win:#x} to be active after a click"),
            win,
            ACTIVATE,
        )
    }

    /// Presses and releases `chord` (jetty-config's: modifiers and a key name) with XTEST.
    pub fn press(&self, chord: &jetty_config::Chord) -> Result<()> {
        let mut mods = Vec::new();
        if chord.ctrl {
            mods.push(self.keycode(KEYSYM_CONTROL_L)?);
        }
        if chord.shift {
            mods.push(self.keycode(KEYSYM_SHIFT_L)?);
        }
        if chord.alt {
            mods.push(self.keycode(KEYSYM_ALT_L)?);
        }
        let key = self.keycode(keysym(&chord.key)?)?;
        for &m in &mods {
            self.fake(x11rb::protocol::xproto::KEY_PRESS_EVENT, m, 0, 0)?;
        }
        self.fake(x11rb::protocol::xproto::KEY_PRESS_EVENT, key, 0, 0)?;
        self.fake(x11rb::protocol::xproto::KEY_RELEASE_EVENT, key, 0, 0)?;
        for &m in mods.iter().rev() {
            self.fake(x11rb::protocol::xproto::KEY_RELEASE_EVENT, m, 0, 0)?;
        }
        Ok(())
    }

    /// Types `text` (lowercase letters and digits) with XTEST.
    pub fn type_text(&self, text: &str) -> Result<()> {
        for c in text.chars() {
            self.press(&jetty_config::parse_chord(&c.to_string())?)?;
        }
        Ok(())
    }

    /// One XTEST event, then a round trip so the server has handled it.
    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<()> {
        self.conn
            .xtest_fake_input(kind, detail, 0, self.root, x, y, 0)?
            .check()?;
        self.conn.get_input_focus()?.reply()?;
        Ok(())
    }

    /// The keycode that types `sym` with no modifier, else any keycode bound to it.
    fn keycode(&self, sym: u32) -> Result<u8> {
        let setup = self.conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)?
            .reply()?;
        let per = usize::from(map.keysyms_per_keycode);
        let rows: Vec<&[u32]> = map.keysyms.chunks(per).collect();
        let found = rows
            .iter()
            .position(|r| r.first() == Some(&sym))
            .or_else(|| rows.iter().position(|r| r.contains(&sym)))
            .ok_or_else(|| anyhow!("no keycode types keysym {sym:#x}"))?;
        Ok(min + u8::try_from(found)?)
    }

    /// A plain window of the harness's own (another program's window): mapped, active after a click, taking keys.
    pub fn plain_window(&mut self) -> Result<Window> {
        if let Some(w) = self.plain {
            return Ok(w);
        }
        let w = self.conn.generate_id()?;
        self.conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            w,
            self.root,
            0,
            0,
            400,
            300,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new()
                .background_pixel(self.conn.setup().roots[0].white_pixel)
                .event_mask(EventMask::KEY_PRESS | EventMask::FOCUS_CHANGE),
        )?;
        self.conn.change_property8(
            PropMode::REPLACE,
            w,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            b"another program",
        )?;
        self.conn.change_property8(
            PropMode::REPLACE,
            w,
            self.atoms.WM_CLASS,
            AtomEnum::STRING,
            b"plain\0Plain\0",
        )?;
        self.conn.map_window(w)?;
        self.conn.flush()?;
        self.plain = Some(w);
        self.wait_for("the plain window to be managed", SETUP, |d| {
            Ok(d.client_list()?.contains(&w).then_some(()))
        })?;
        self.tile(w)?;
        Ok(w)
    }

    /// Clicks the plain window, types a key into it, and sets its `_NET_WM_USER_TIME` to that key's time (as a
    /// program does on user input). Returns the time.
    pub fn type_into_plain(&mut self) -> Result<u32> {
        let w = self.plain_window()?;
        self.click(w)?;
        // Drop what queued before the key.
        while self.conn.poll_for_event()?.is_some() {}
        self.press(&jetty_config::parse_chord("x")?)?;
        let time = self.wait_for("the plain window's key press", SETUP, |d| {
            while let Some(event) = d.conn.poll_for_event()? {
                if let Event::KeyPress(k) = event
                    && k.event == w
                {
                    return Ok(Some(k.time));
                }
            }
            Ok(None)
        })?;
        self.conn
            .change_property32(
                PropMode::REPLACE,
                w,
                self.atoms._NET_WM_USER_TIME,
                AtomEnum::CARDINAL,
                &[time],
            )?
            .check()?;
        Ok(time)
    }

    /// A token as the tray makes one for a click the host gave none for: the X server's time now.
    pub fn click_token(&self) -> Result<ActivationToken> {
        Ok(jetty_platform::click_token(Some(&self.display), "jetty")?)
    }

    /// The tray-style connection to the sandbox's server (attached as the tray), made once the server runs.
    fn tray(&mut self) -> Result<&Connection> {
        if self.tray.is_none() {
            let base = self.sandbox.path().join("run");
            let socket = jetty_platform::socket_path_in(&jetty_platform::runtime_dir_in(&base)?);
            let stream = jetty_platform::connect_at(&socket)?;
            let conn = over_socket(
                stream,
                ConnectRequest {
                    attach: AttachTo::Tray,
                    launch: None,
                    env: ClientEnv::default(),
                    repaint: Box::new(|| {}),
                    trace: Arc::new(FrameStamps::new(false)),
                    // The desk started the server; this connection never starts one.
                    start: ServerStart::Never,
                },
            )?;
            self.tray = Some(conn);
        }
        self.tray.as_ref().context("the tray connection")
    }

    /// Waits up to the setup bound for an Overview for which `pick` returns a value.
    pub fn wait_overview<T>(
        &mut self,
        what: &str,
        mut pick: impl FnMut(&OverviewView) -> Option<T>,
    ) -> Result<T> {
        let deadline = Instant::now() + SETUP;
        loop {
            let mut latest = None;
            for item in self.tray()?.try_iter() {
                match item {
                    Incoming::Msg(ServerMsg::Overview(view)) => latest = Some(view),
                    Incoming::Msg(_) => {}
                    Incoming::End(state) => bail!("{what}: the tray connection ended ({state:?})"),
                }
            }
            if latest.is_some() {
                self.overview = latest;
            }
            if let Some(found) = self.overview.as_ref().and_then(&mut pick) {
                return Ok(found);
            }
            ensure!(Instant::now() < deadline, "{what}: not within {SETUP:?}");
            thread::sleep(POLL);
        }
    }

    /// Sends `RaiseWorkspace` for `workspace` with `token` from the tray-style connection.
    pub fn raise_workspace(
        &mut self,
        workspace: WorkspaceId,
        token: Option<&ActivationToken>,
    ) -> Result<()> {
        let activation_token = wire_token(token)?;
        self.tray()?.send(ClientMsg::RaiseWorkspace {
            workspace,
            activation_token,
        });
        Ok(())
    }

    /// Sends `Reveal` for terminal `term` with `token` from the tray-style connection.
    pub fn reveal(&mut self, term: TerminalId, token: Option<&ActivationToken>) -> Result<()> {
        let activation_token = wire_token(token)?;
        self.tray()?.send(ClientMsg::Reveal {
            term,
            activation_token,
        });
        Ok(())
    }

    /// Polls `look` until it gives a value, for at most `within`.
    pub fn wait_for<T>(
        &self,
        what: &str,
        within: Duration,
        mut look: impl FnMut(&Self) -> Result<Option<T>>,
    ) -> Result<T> {
        let deadline = Instant::now() + within;
        loop {
            if let Some(found) = look(self)? {
                return Ok(found);
            }
            ensure!(Instant::now() < deadline, "{what}: not within {within:?}");
            thread::sleep(POLL);
        }
    }

    fn client_list(&self) -> Result<Vec<Window>> {
        let reply = self
            .conn
            .get_property(
                false,
                self.root,
                self.atoms._NET_CLIENT_LIST,
                AtomEnum::WINDOW,
                0,
                1024,
            )?
            .reply()?;
        Ok(reply.value32().map_or_default(Iterator::collect))
    }

    fn window_pid(&self, w: Window) -> Result<Option<u32>> {
        let reply = self
            .conn
            .get_property(false, w, self.atoms._NET_WM_PID, AtomEnum::CARDINAL, 0, 1)?
            .reply()?;
        Ok(reply.value32().and_then(|mut v| v.next()))
    }

    fn root_window_prop(&self, atom: u32) -> Result<Option<Window>> {
        let reply = self
            .conn
            .get_property(false, self.root, atom, AtomEnum::WINDOW, 0, 1)?
            .reply()?;
        Ok(reply
            .value32()
            .and_then(|mut v| v.next())
            .filter(|&w| w != 0))
    }
}

impl Drop for X11Desk {
    fn drop(&mut self) {
        drop(self.tray.take());
        let clean = sweep(&self.sweep.0);
        for c in &mut self.windows {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.wm_process.stop();
        self.xvfb.stop();
        if let Some(t) = self.watcher.take() {
            // Xvfb is gone, so the listener's connection has ended.
            let _ = t.join();
        }
        if !clean && !thread::panicking() {
            let _ = writeln!(
                std::io::stderr(),
                "x11 desk: a sandbox process survived SIGKILL"
            );
        }
    }
}

/// Stops every process whose environment holds `marker` (`SIGTERM`, then `SIGKILL` after [`STOP_WAIT`]); `true`
/// when none is left.
fn sweep(marker: &[u8]) -> bool {
    let opened = sandbox_processes(marker);
    for (_, h) in &opened {
        let _ = h.send_signal(Signal::Term);
    }
    for (_, h) in &opened {
        if !h.wait_exit(STOP_WAIT).unwrap_or(false) {
            let _ = h.send_signal(Signal::Kill);
            let _ = h.wait_exit(STOP_WAIT);
        }
    }
    // A process the first sweep raced with (started while it ran).
    for (_, h) in &sandbox_processes(marker) {
        let _ = h.send_signal(Signal::Kill);
        let _ = h.wait_exit(STOP_WAIT);
    }
    sandbox_processes(marker).is_empty()
}

/// The environment variable whose value marks a process as the sandbox's.
fn sandbox_marker(sandbox: &Path) -> Vec<u8> {
    let mut m = b"XDG_RUNTIME_DIR=".to_vec();
    m.extend_from_slice(sandbox.join("run").as_os_str().as_encoded_bytes());
    m
}

/// The processes whose environment holds `marker`, each opened by pidfd and checked again after the open (a pid
/// read from `/proc` may have exited and been reused).
fn sandbox_processes(marker: &[u8]) -> Vec<(u32, ProcessHandle)> {
    let me = std::process::id();
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if pid == me || !holds(pid, marker) {
            continue;
        }
        if let Ok(h) = ProcessHandle::open(pid)
            && holds(pid, marker)
            && !h.has_exited()
        {
            out.push((pid, h));
        }
    }
    out
}

fn holds(pid: u32, marker: &[u8]) -> bool {
    fs::read(format!("/proc/{pid}/environ"))
        .is_ok_and(|env| env.split(|b| *b == 0).any(|var| var == marker))
}

/// The environment of a process the desk starts, built from nothing: the sandbox's folders, `display`, the
/// private bus once known, lavapipe, no tray helper, and the window's debug log.
fn sandbox_env(cmd: &mut Command, sandbox: &Path, display: &str, bus: Option<&str>) {
    let vars: [(&str, OsString); 11] = [
        ("PATH", SYSTEM_PATH.into()),
        ("HOME", sandbox.join("home").into()),
        ("SHELL", "/bin/sh".into()),
        ("DISPLAY", display.into()),
        ("XDG_RUNTIME_DIR", sandbox.join("run").into()),
        ("XDG_STATE_HOME", sandbox.join("state").into()),
        ("XDG_CONFIG_HOME", sandbox.join("config").into()),
        ("VK_DRIVER_FILES", LAVAPIPE_ICD.into()),
        ("JETTY_TRAY", "0".into()),
        ("JETTY_LOG", "debug".into()),
        ("LANG", "C.UTF-8".into()),
    ];
    cmd.env_clear().envs(vars);
    if let Some(bus) = bus {
        cmd.env("DBUS_SESSION_BUS_ADDRESS", bus);
    }
}

/// The root listener's shared side: its connection (for the marker) and what its thread recorded.
struct RootWatch {
    conn: Arc<RustConnection>,
    root: Window,
    /// The marker's message type.
    marker: u32,
    state: Arc<(Mutex<Watched>, Condvar)>,
}

/// What the listener thread recorded.
#[derive(Default)]
struct Watched {
    /// Every `_NET_ACTIVE_WINDOW` request, in order.
    requests: Vec<ActiveRequest>,
    /// Every window seen as a `jetty` window ([`Requests::jetty_seen`]).
    jetty_seen: HashSet<Window>,
    /// The number of the newest marker the thread read.
    marker: u32,
    /// The number of the newest marker sent.
    sent: u32,
}

impl RootWatch {
    fn lock(&self) -> std::sync::MutexGuard<'_, Watched> {
        self.state.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends a numbered marker to the root window on the listener's connection and waits for the thread to read
    /// it; then every request queued before it has been recorded.
    fn sync(&self) -> Result<Requests> {
        let n = {
            let mut w = self.lock();
            w.sent += 1;
            w.sent
        };
        let event = ClientMessageEvent::new(32, self.root, self.marker, [n, 0, 0, 0, 0]);
        self.conn
            .send_event(false, self.root, EventMask::SUBSTRUCTURE_NOTIFY, event)?
            .check()
            .context("send the listener's marker")?;
        let (lock, cvar) = &*self.state;
        let (w, timeout) = cvar
            .wait_timeout_while(
                lock.lock().unwrap_or_else(PoisonError::into_inner),
                SETUP,
                |w| w.marker < n,
            )
            .unwrap_or_else(PoisonError::into_inner);
        ensure!(
            !timeout.timed_out(),
            "the root listener did not read its marker {n} within {SETUP:?}"
        );
        Ok(Requests {
            all: w.requests.clone(),
            jetty_seen: w.jetty_seen.clone(),
        })
    }
}

/// Listens on `display`'s root window (`SubstructureNotify`) until the connection ends (Xvfb stops), and records
/// every `_NET_ACTIVE_WINDOW` client message with whose window it names, every [`RootWatch::sync`] marker, and every
/// `jetty` window: each top-level window's `WM_CLASS` is read when the window is created and whenever it changes
/// (the listener selects `PropertyChange` on it first, so a `WM_CLASS` set before or after the selection is seen).
fn watch_root(display: &str) -> Result<(RootWatch, thread::JoinHandle<()>)> {
    let (conn, screen) = RustConnection::connect(Some(display)).context("the root listener")?;
    let root = conn.setup().roots[screen].root;
    let active = conn
        .intern_atom(false, b"_NET_ACTIVE_WINDOW")?
        .reply()?
        .atom;
    let marker = conn
        .intern_atom(false, b"_JETTY_TEST_LISTENER_MARKER")?
        .reply()?
        .atom;
    let wm_class: u32 = AtomEnum::WM_CLASS.into();
    conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY),
    )?
    .check()?;
    let conn = Arc::new(conn);
    let state = Arc::new((Mutex::new(Watched::default()), Condvar::new()));
    let watch = RootWatch {
        conn: Arc::clone(&conn),
        root,
        marker,
        state: Arc::clone(&state),
    };
    let thread = thread::Builder::new()
        .name("x11-root-watch".into())
        .spawn(move || {
            let (lock, cvar) = &*state;
            let seen = |w: Window, owner: Owner| {
                if owner == Owner::Jetty {
                    lock.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .jetty_seen
                        .insert(w);
                }
            };
            while let Ok(event) = conn.wait_for_event() {
                let m = match event {
                    Event::CreateNotify(c) => {
                        // Unchecked: a window already gone reports an error event, which the loop passes over.
                        let _ = conn.change_window_attributes(
                            c.window,
                            &ChangeWindowAttributesAux::new()
                                .event_mask(EventMask::PROPERTY_CHANGE),
                        );
                        seen(c.window, window_owner(&conn, c.window, wm_class));
                        continue;
                    }
                    Event::PropertyNotify(p) if p.atom == wm_class => {
                        seen(p.window, window_owner(&conn, p.window, wm_class));
                        continue;
                    }
                    Event::ClientMessage(m) if m.format == 32 => m,
                    _ => continue,
                };
                let d = m.data.as_data32();
                if m.type_ == marker {
                    lock.lock().unwrap_or_else(PoisonError::into_inner).marker = d[0];
                    cvar.notify_all();
                } else if m.type_ == active {
                    let owner = window_owner(&conn, m.window, wm_class);
                    seen(m.window, owner);
                    lock.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .requests
                        .push(ActiveRequest {
                            window: m.window,
                            owner,
                            source: d[0],
                            time: d[1],
                        });
                }
            }
        })?;
    Ok((watch, thread))
}

/// Whose window `w` is, by its `WM_CLASS`'s class; [`Owner::Gone`] when the window no longer exists.
fn window_owner(conn: &RustConnection, w: Window, wm_class: u32) -> Owner {
    match conn
        .get_property(false, w, wm_class, AtomEnum::STRING, 0, 256)
        .map(x11rb::cookie::Cookie::reply)
    {
        Ok(Ok(reply)) if reply.value.split(|b| *b == 0).any(|part| part == b"jetty") => {
            Owner::Jetty
        }
        Ok(Ok(_)) => Owner::Other,
        _ => Owner::Gone,
    }
}

const KEYSYM_CONTROL_L: u32 = 0xffe3;
const KEYSYM_SHIFT_L: u32 = 0xffe1;
const KEYSYM_ALT_L: u32 = 0xffe9;

/// The X keysym of a jetty-config key name.
fn keysym(key: &str) -> Result<u32> {
    let named = match key {
        "enter" => 0xff0d,
        "escape" => 0xff1b,
        "tab" => 0xff09,
        "backspace" => 0xff08,
        "space" => 0x20,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "home" => 0xff50,
        "end" => 0xff57,
        "insert" => 0xff63,
        "delete" => 0xffff,
        "comma" => 0x2c,
        "minus" => 0x2d,
        "equals" => 0x3d,
        _ => 0,
    };
    if named != 0 {
        return Ok(named);
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u32>().ok())
        && (1..=12).contains(&n)
    {
        return Ok(0xffbe + n - 1);
    }
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_lowercase() || c.is_ascii_digit() => Ok(u32::from(c)),
        _ => bail!("no keysym for key {key:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(window: Window, owner: Owner) -> ActiveRequest {
        ActiveRequest {
            window,
            owner,
            source: 1,
            time: 0,
        }
    }

    #[test]
    fn a_request_counts_as_jettys_by_its_owner_or_for_a_gone_window_by_the_windows_seen() {
        let seen: HashSet<Window> = [0x80_0002].into_iter().collect();
        // Read when the request arrived: that decides, whatever was seen.
        assert!(from_jetty(&request(0x99, Owner::Jetty), &seen));
        assert!(!from_jetty(&request(0x80_0002, Owner::Other), &seen));
        // Gone before its WM_CLASS was read: Jetty's only if seen as a jetty window.
        assert!(from_jetty(&request(0x80_0002, Owner::Gone), &seen));
        assert!(!from_jetty(&request(0x99, Owner::Gone), &seen));
    }

    #[test]
    fn requests_keep_only_jettys_in_order() {
        let r = Requests {
            all: vec![
                request(1, Owner::Jetty),
                request(2, Owner::Gone),
                request(3, Owner::Other),
                request(4, Owner::Gone),
            ],
            jetty_seen: [2].into_iter().collect(),
        };
        let windows: Vec<Window> = r.jettys().iter().map(|r| r.window).collect();
        assert_eq!(windows, [1, 2]);
    }
}
