//! The Wayland desk the raising test runs on: headless mutter (`mutter --headless --wayland --no-x11
//! --virtual-monitor 1280x800`) under a private session bus (`dbus-run-session`), lavapipe as the windows' only Vulkan
//! driver, and a sandbox (fresh `XDG_RUNTIME_DIR`, `XDG_STATE_HOME`, `XDG_CONFIG_HOME` and `HOME`) so nothing reaches
//! the user's desktop, session bus or a live Jetty. Every process the desk starts gets an environment built from
//! nothing (`env_clear`), so no `WAYLAND_DISPLAY`, `DISPLAY`, bus or `XDG_*` variable of the shell that ran the test
//! leaks in. mutter reads its settings from `GSettings`' memory backend: its defaults (`focus-new-windows` is `smart`),
//! whatever the user's.
//!
//! Input: key presses through mutter's `RemoteDesktop` D-Bus API (`org.gnome.Mutter.RemoteDesktop`) on the private
//! bus, a keyboard session held open on a connection of the desk's own (mutter ends a session whose client leaves the
//! bus). They reach the focused window as a person's keys do, with real input serials, so a window's activation
//! token comes from the compositor as it does for a person. Keyboard input needs no screen cast, so no `PipeWire`.
//! A new session drops its first key events (seen: a whole typed line lost), so [`MutterDesk::typed_terminal`] types
//! its command again until it arrives, and says how many rounds that took.
//!
//! Focus, two ways: mutter's own focus log (`MUTTER_DEBUG=focus` writes `FOCUS: * Focus --> W<n> (<title>)` each
//! time the focus moves), and where typing goes: a command typed into the focused terminal writes that terminal's
//! id (`JETTY_TERMINAL_ID`) into the sandbox.
//!
//! The binaries: `jetty` is cargo's (`CARGO_BIN_EXE_jetty`); `jetty-server` and `jetty-keeper` are found where
//! `jetty` finds them at run time, beside it (`scripts/check-ignored.sh wayland` builds them first). A missing tool
//! or binary fails the desk's start, naming it.
//!
//! Teardown stops only what the desk started: every process whose environment holds the sandbox's
//! `XDG_RUNTIME_DIR` (the windows, the server and keeper they started, mutter, its bus and whatever the bus
//! activated, terminals), each opened by pidfd and checked again before it is signalled. A run killed before the desk
//! drops (`SIGKILL`, a timeout) leaves them running; `grep -l XDG_RUNTIME_DIR=/tmp/jw /proc/*/environ` finds them.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail, ensure};
use jetty_dbus::{Message, Signature, Value, parse_addresses};

use crate::sandbox::{
    KEYSYM_ALT_L, KEYSYM_CONTROL_L, KEYSYM_SHIFT_L, LAVAPIPE_ICD, POLL, Reaped, SYSTEM_PATH,
    SandboxSweep, find_tool, keysym, sandbox_marker, sibling, sweep,
};

/// How long a window may take to appear and take the focus: a debug `jetty` on lavapipe, which may first start the
/// server.
pub const APPEAR: Duration = Duration::from_secs(30);
/// How long typing may take to reach a window that has the focus: a generous bound.
pub const TYPED: Duration = Duration::from_secs(5);
/// The bound of a setup step: mutter's socket, its bus names.
const SETUP: Duration = Duration::from_secs(20);
/// How long one typed command has to write its file before it is typed again.
const ROUND: Duration = Duration::from_secs(1);
/// The bound of one D-Bus call to mutter.
const CALL: Duration = Duration::from_secs(5);
/// mutter's Wayland display name: a socket in the sandbox's runtime folder.
const DISPLAY: &str = "jw";
/// The virtual monitor's size.
const MONITOR: &str = "1280x800";
/// What mutter's focus log (`MUTTER_DEBUG=focus`) writes before the window that gets the focus.
const FOCUS_MARK: &str = "FOCUS: * Focus --> ";
/// What a window's debug log writes when it opens another window (`jetty_ui::app::windows`).
const OPENING_MARK: &str = "opening a window";

const REMOTE_DESKTOP: &str = "org.gnome.Mutter.RemoteDesktop";
const REMOTE_DESKTOP_PATH: &str = "/org/gnome/Mutter/RemoteDesktop";
const REMOTE_DESKTOP_SESSION: &str = "org.gnome.Mutter.RemoteDesktop.Session";
const KEYSYM_RETURN: u32 = 0xff0d;

/// mutter, its bus, a keyboard session, and the windows started. Dropping it stops everything it started.
pub struct MutterDesk {
    /// `<sandbox>`: short (`/tmp/jw…`), since the server's socket path must fit `sun_path`.
    sandbox: tempfile::TempDir,
    /// The sandbox's processes, stopped when the desk drops.
    sweep: SandboxSweep,
    /// `dbus-run-session` running mutter.
    mutter: Reaped,
    /// Our `jetty` children (windows started by other windows are reached by the sandbox sweep).
    windows: Vec<Child>,
    keyboard: Keyboard,
    /// How many typed commands ran, so each writes a file of its own.
    typed: u32,
}

/// mutter and `dbus-run-session` from the test's `PATH`.
///
/// # Errors
/// One of them is not in `PATH`, or lavapipe, `jetty-server` or `jetty-keeper` is missing: named.
fn tools() -> Result<[PathBuf; 2]> {
    let find = |program: &str| {
        find_tool(program).with_context(|| format!("the desk needs {program}: not in PATH"))
    };
    let found = [find("mutter")?, find("dbus-run-session")?];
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

impl MutterDesk {
    /// Starts mutter under a private bus in a fresh sandbox, and a keyboard session on it.
    ///
    /// # Errors
    /// A tool or binary is missing (named), mutter does not start or offers no `RemoteDesktop` session within the
    /// setup bound (its log quoted).
    pub fn start() -> Result<Self> {
        let [mutter_exe, dbus_run] = tools()?;
        let sandbox = tempfile::Builder::new()
            .prefix("jw")
            .tempdir_in("/tmp")
            .context("the sandbox folder")?;
        for dir in ["run", "state", "config/jetty", "home"] {
            fs::create_dir_all(sandbox.path().join(dir)).context("a sandbox folder")?;
        }
        fs::set_permissions(
            sandbox.path().join("run"),
            fs::Permissions::from_mode(0o700),
        )
        .context("chmod the runtime folder")?;
        // Declared before mutter, so dropped after it when a later step fails.
        let sweep_guard = SandboxSweep(sandbox_marker(sandbox.path()));
        let bus_file = sandbox.path().join("bus");
        let mut cmd = Command::new(dbus_run);
        cmd.arg("--")
            .arg("sh")
            .arg("-c")
            .arg(r#"printf %s "$DBUS_SESSION_BUS_ADDRESS" > "$1"; shift; exec "$@""#)
            .arg("sh")
            .arg(&bus_file)
            .arg(mutter_exe)
            .args([
                "--headless",
                "--wayland",
                "--no-x11",
                "--virtual-monitor",
                MONITOR,
                "--wayland-display",
                DISPLAY,
            ]);
        sandbox_env(&mut cmd, sandbox.path(), None);
        // mutter is the compositor here, never a client of another.
        cmd.env_remove("WAYLAND_DISPLAY")
            .env("MUTTER_DEBUG", "focus")
            .env("GSETTINGS_BACKEND", "memory");
        let log = fs::File::create(sandbox.path().join("mutter.log")).context("mutter.log")?;
        let mut mutter = Reaped(
            cmd.stdin(Stdio::null())
                .stdout(log.try_clone().context("mutter.log")?)
                .stderr(log)
                .spawn()
                .context("start mutter")?,
        );

        let socket = sandbox.path().join("run").join(DISPLAY);
        let deadline = Instant::now() + SETUP;
        let bus = loop {
            let bus = fs::read_to_string(&bus_file).unwrap_or_default();
            if socket.exists() && !bus.is_empty() {
                break bus;
            }
            let mutter_log = || fs::read_to_string(sandbox.path().join("mutter.log"));
            if let Ok(Some(status)) = mutter.0.try_wait() {
                bail!(
                    "mutter exited ({status}) before its socket was made; its log:\n{}",
                    mutter_log().unwrap_or_default()
                );
            }
            ensure!(
                Instant::now() < deadline,
                "mutter made no {} within {SETUP:?}; its log:\n{}",
                socket.display(),
                mutter_log().unwrap_or_default()
            );
            thread::sleep(POLL);
        };
        let uid = fs::metadata(sandbox.path())
            .context("the sandbox's owner")?
            .uid();
        let keyboard = Keyboard::start(&bus, uid).with_context(|| {
            format!(
                "mutter's RemoteDesktop keyboard session; its log:\n{}",
                fs::read_to_string(sandbox.path().join("mutter.log")).unwrap_or_default()
            )
        })?;
        Ok(Self {
            sandbox,
            sweep: sweep_guard,
            mutter,
            windows: Vec::new(),
            keyboard,
            typed: 0,
        })
    }

    /// Writes `text` as the sandbox's `config.toml`, before the first window starts.
    pub fn write_config(&self, text: &str) -> Result<()> {
        fs::write(self.sandbox.path().join("config/jetty/config.toml"), text)
            .context("write config.toml")
    }

    /// Starts `jetty args…` on mutter's display (debug log to `<sandbox>/<log>.log`, which the windows it opens
    /// share).
    pub fn open(&mut self, log: &str, args: &[&str]) -> Result<()> {
        let bus = fs::read_to_string(self.sandbox.path().join("bus")).context("the bus address")?;
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jetty"));
        cmd.args(args);
        sandbox_env(&mut cmd, self.sandbox.path(), Some(&bus));
        let file = fs::File::create(self.log_path(log)).context("a window log")?;
        let child = cmd
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .stderr(file)
            .spawn()
            .context("start jetty")?;
        self.windows.push(child);
        Ok(())
    }

    /// The path of window log `log`.
    pub fn log_path(&self, log: &str) -> PathBuf {
        self.sandbox.path().join(format!("{log}.log"))
    }

    /// Every line of window log `log` where a window opened another window, in order.
    pub fn openings(&self, log: &str) -> Vec<String> {
        fs::read_to_string(self.log_path(log))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains(OPENING_MARK))
            .map(str::to_owned)
            .collect()
    }

    /// Waits for window log `log` to hold more than `known` openings ([`Self::openings`]); returns the first new one.
    pub fn wait_opening(&self, what: &str, log: &str, known: usize) -> Result<String> {
        self.wait_for(what, APPEAR, |d| Ok(d.openings(log).into_iter().nth(known)))
    }

    /// Every window mutter gave the focus to, in order, by its focus log: each as mutter names it (`W3 (alpha |
    /// Jetty)`, or `NULL` for none).
    pub fn focus_history(&self) -> Vec<String> {
        focus_targets(
            &fs::read_to_string(self.sandbox.path().join("mutter.log")).unwrap_or_default(),
        )
    }

    /// The window that has the focus now, by mutter's id for it (`W3`); `None` before any had it, or when none has.
    pub fn focused(&self) -> Option<String> {
        self.focus_history().last().and_then(|t| window_id(t))
    }

    /// Waits up to `within` for a window other than `from` (a mutter id, `W3`) to have the focus; returns its id.
    pub fn wait_focus_away(
        &self,
        what: &str,
        from: Option<&str>,
        within: Duration,
    ) -> Result<String> {
        self.wait_for(what, within, |d| {
            Ok(d.focused().filter(|w| Some(w.as_str()) != from))
        })
        .with_context(|| {
            let history = self.focus_history();
            if history.is_empty() {
                format!(
                    "mutter's log has no `{FOCUS_MARK}` line: did the format of `MUTTER_DEBUG=focus` change?"
                )
            } else {
                format!("mutter's focus moves: {history:?}")
            }
        })
    }

    /// The `jetty` processes of the sandbox now (by `/proc/<pid>/comm` and the sandbox's `XDG_RUNTIME_DIR`), each
    /// with its `XDG_ACTIVATION_TOKEN` (`None` when unset or empty): what each window was started with.
    pub fn jetty_processes(&self) -> Vec<(u32, Option<String>)> {
        let Ok(entries) = fs::read_dir("/proc") else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for e in entries.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let comm = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
            let Ok(env) = fs::read(format!("/proc/{pid}/environ")) else {
                continue;
            };
            let mut vars = env.split(|b| *b == 0);
            if comm.trim_end() != "jetty" || !vars.clone().any(|v| v == self.sweep.0.as_slice()) {
                continue;
            }
            let token = vars
                .find_map(|v| v.strip_prefix(b"XDG_ACTIVATION_TOKEN="))
                .filter(|t| !t.is_empty())
                .map(|t| String::from_utf8_lossy(t).into_owned());
            out.push((pid, token));
        }
        out
    }

    /// Presses `chord` (each modifier down, the key down and up, the modifiers up).
    pub fn press(&self, chord: &jetty_config::Chord) -> Result<()> {
        self.keyboard.press(chord)
    }

    /// Types a command that writes its terminal's id (`JETTY_TERMINAL_ID`) into a file of the sandbox, and returns
    /// that id: the terminal the keyboard focus is in. The command goes again (after Ctrl+U clears the line), each
    /// round given a second, until an id arrives within `within`; returns the id and the rounds it took. Each call
    /// writes a file of its own, so a command of an earlier call that runs late cannot answer this one.
    pub fn typed_terminal(&mut self, within: Duration) -> Result<(u64, u32)> {
        self.typed += 1;
        let file = self.sandbox.path().join(format!("typed-{}", self.typed));
        let line = format!("echo T$JETTY_TERMINAL_ID > {}", file.display());
        let deadline = Instant::now() + within;
        let mut rounds = 0;
        loop {
            rounds += 1;
            self.keyboard.press(&jetty_config::parse_chord("ctrl+u")?)?;
            self.keyboard.type_line(&line)?;
            let round_end = Instant::now() + ROUND;
            while Instant::now() < round_end.min(deadline) {
                let text = fs::read_to_string(&file).unwrap_or_default();
                if let Some(id) = text
                    .strip_suffix('\n')
                    .and_then(|t| t.strip_prefix('T'))
                    .and_then(|t| t.parse().ok())
                {
                    return Ok((id, rounds));
                }
                thread::sleep(POLL);
            }
            ensure!(
                Instant::now() < deadline,
                "no terminal wrote its id after {rounds} rounds of typing within {within:?} (the focus: {:?})",
                self.focused()
            );
        }
    }

    /// Polls `f` until it gives a value or `within` passes (then an error naming `what`).
    fn wait_for<T>(
        &self,
        what: &str,
        within: Duration,
        mut f: impl FnMut(&Self) -> Result<Option<T>>,
    ) -> Result<T> {
        let deadline = Instant::now() + within;
        loop {
            if let Some(v) = f(self)? {
                return Ok(v);
            }
            ensure!(
                Instant::now() < deadline,
                "timed out after {within:?} waiting for {what}"
            );
            thread::sleep(POLL);
        }
    }

    /// The last `lines` lines of every window log, the server's log and mutter's, for a failure: the toolkit's and
    /// the GPU stack's debug lines left out, each line cut to 400 bytes.
    pub fn logs(&self, lines: usize) -> String {
        let mut out = String::new();
        let mut paths: Vec<PathBuf> = fs::read_dir(self.sandbox.path())
            .map_or_default(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect());
        paths.retain(|p| p.extension().is_some_and(|e| e == "log"));
        paths.sort();
        paths.push(self.sandbox.path().join("state/jetty/server.log"));
        for p in paths {
            let text = fs::read_to_string(&p).unwrap_or_default();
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
}

impl Drop for MutterDesk {
    fn drop(&mut self) {
        self.keyboard.conn.close();
        let clean = sweep(&self.sweep.0);
        for c in &mut self.windows {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.mutter.stop();
        if !clean && !thread::panicking() {
            let _ = writeln!(
                std::io::stderr(),
                "mutter desk: a sandbox process survived SIGKILL"
            );
        }
    }
}

/// The windows `log` (mutter's, with `MUTTER_DEBUG=focus`) says got the focus, in order: what follows
/// [`FOCUS_MARK`] on each line.
fn focus_targets(log: &str) -> Vec<String> {
    log.lines()
        .filter_map(|l| l.split_once(FOCUS_MARK).map(|(_, t)| t.trim().to_owned()))
        .collect()
}

/// mutter's id of the window a focus target names (`W3` of `W3 (alpha | Jetty)`); `None` for `NULL`.
fn window_id(target: &str) -> Option<String> {
    let id = target.split_whitespace().next()?;
    (id.starts_with('W') && id.len() > 1 && id[1..].bytes().all(|b| b.is_ascii_digit()))
        .then(|| id.to_owned())
}

/// A `RemoteDesktop` session of mutter's that presses keys: open as long as its connection is.
struct Keyboard {
    conn: jetty_dbus::Connection,
    session: String,
}

impl Keyboard {
    /// Connects to the bus at `bus` (as `uid`), and creates and starts a session (mutter owns its bus names a moment
    /// after its Wayland socket, so `CreateSession` goes again until the setup bound).
    fn start(bus: &str, uid: u32) -> Result<Self> {
        let conn = jetty_dbus::Connection::open(&parse_addresses(bus.trim())?, uid)
            .context("connect to the private bus")?;
        let deadline = Instant::now() + SETUP;
        let reply = loop {
            match conn.call(
                method(REMOTE_DESKTOP_PATH, REMOTE_DESKTOP, "CreateSession", &[])?,
                CALL,
            ) {
                Ok(r) => break r,
                Err(e) if Instant::now() >= deadline => {
                    return Err(e).context("RemoteDesktop.CreateSession");
                }
                Err(_) => thread::sleep(POLL),
            }
        };
        let session = match reply.body.first() {
            Some(Value::Path(p)) => p.clone(),
            other => bail!("CreateSession answered {other:?}, not a session path"),
        };
        conn.call(
            method(&session, REMOTE_DESKTOP_SESSION, "Start", &[])?,
            CALL,
        )
        .context("RemoteDesktop.Session.Start")?;
        Ok(Self { conn, session })
    }

    /// Presses (`down`) or releases the key that types keysym `sym`.
    fn key(&self, sym: u32, down: bool) -> Result<()> {
        self.conn
            .call(
                method(
                    &self.session,
                    REMOTE_DESKTOP_SESSION,
                    "NotifyKeyboardKeysym",
                    &[Value::U32(sym), Value::Bool(down)],
                )?,
                CALL,
            )
            .with_context(|| format!("NotifyKeyboardKeysym {sym:#x} {down}"))?;
        Ok(())
    }

    fn tap(&self, sym: u32) -> Result<()> {
        self.key(sym, true)?;
        self.key(sym, false)
    }

    fn press(&self, chord: &jetty_config::Chord) -> Result<()> {
        let mut mods = Vec::new();
        if chord.ctrl {
            mods.push(KEYSYM_CONTROL_L);
        }
        if chord.shift {
            mods.push(KEYSYM_SHIFT_L);
        }
        if chord.alt {
            mods.push(KEYSYM_ALT_L);
        }
        for &m in &mods {
            self.key(m, true)?;
        }
        self.tap(keysym(&chord.key)?)?;
        for &m in mods.iter().rev() {
            self.key(m, false)?;
        }
        Ok(())
    }

    /// Types `line` (printable ASCII: each character's keysym is its code; mutter adds Shift where the layout needs
    /// it), then Return.
    fn type_line(&self, line: &str) -> Result<()> {
        for c in line.chars() {
            ensure!(
                c.is_ascii_graphic() || c == ' ',
                "cannot type {c:?}: printable ASCII only"
            );
            self.tap(u32::from(c))?;
        }
        self.tap(KEYSYM_RETURN)
    }
}

/// A call of `interface.member` on mutter's `path` with `args`.
fn method(path: &str, interface: &str, member: &str, args: &[Value]) -> Result<Message> {
    let mut m = Message::method_call(path, member);
    m.destination = Some(REMOTE_DESKTOP.to_owned());
    m.interface = Some(interface.to_owned());
    let mut sig = String::new();
    for a in args {
        sig.push_str(a.signature()?.as_str());
    }
    m.signature = Signature::parse(&sig)?;
    m.body = args.to_vec();
    Ok(m)
}

/// The environment of a process the desk starts, built from nothing: the sandbox's folders, mutter's display, the
/// private bus once known, lavapipe, no tray helper, and the window's debug log.
fn sandbox_env(cmd: &mut Command, sandbox: &Path, bus: Option<&str>) {
    let vars: [(&str, OsString); 11] = [
        ("PATH", SYSTEM_PATH.into()),
        ("HOME", sandbox.join("home").into()),
        ("SHELL", "/bin/sh".into()),
        ("WAYLAND_DISPLAY", DISPLAY.into()),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_focus_log_gives_each_target_and_its_window_id() {
        let log = "libmutter-Message: 17:05:11.757: FOCUS: Setting input focus to window W0 (Jetty)\n\
                   libmutter-Message: 17:05:11.757: FOCUS: * Focus --> W0 (Jetty)\n\
                   libmutter-Message: 17:05:25.276: FOCUS: * Focus --> W12 (great-harbor | Jetty)\n\
                   libmutter-Message: 17:05:38.093: FOCUS: * Focus --> NULL\n";
        let targets = focus_targets(log);
        assert_eq!(
            targets,
            ["W0 (Jetty)", "W12 (great-harbor | Jetty)", "NULL"]
        );
        let ids: Vec<Option<String>> = targets.iter().map(|t| window_id(t)).collect();
        assert_eq!(ids, [Some("W0".into()), Some("W12".into()), None]);
    }
}
