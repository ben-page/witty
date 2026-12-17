//! What the raising tests' desks share: the sandbox's processes and how they stop, where the tools and Witty's
//! binaries are, and the keysyms of witty-config's key names.
//!
//! A desk's processes run with a sandbox's `XDG_RUNTIME_DIR` (`<sandbox>/run`), which marks them: teardown stops
//! every process whose environment holds it, each opened by pidfd and checked again before it is signalled, and
//! nothing else.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::Duration;

use anyhow::{Result, bail};
use witty_platform::{ProcessHandle, Signal};

/// Between two looks at a desk's state: a polling interval, never a synchronisation point.
pub const POLL: Duration = Duration::from_millis(20);
/// How long a process stopped with `SIGTERM` has before it is killed.
pub const STOP_WAIT: Duration = Duration::from_secs(3);
/// The lavapipe Vulkan driver's manifest: the only driver the windows may use, so they never touch a GPU.
pub const LAVAPIPE_ICD: &str = "/usr/share/vulkan/icd.d/lvp_icd.json";
/// `PATH` for every process a desk starts: the system's, never the user's (`~/.cargo/bin` holds a released Witty).
pub const SYSTEM_PATH: &str = "/usr/local/bin:/usr/bin:/bin";

/// Stops every process in the sandbox when dropped ([`sweep`]): from the desk's first spawn on, so a setup step that
/// fails before the desk exists leaves no bus daemon (or what it activated) behind.
pub struct SandboxSweep(pub Vec<u8>);

impl Drop for SandboxSweep {
    fn drop(&mut self) {
        sweep(&self.0);
    }
}

/// A child the desk started, killed and waited for when dropped (also when a later setup step fails).
pub struct Reaped(pub Child);

impl Reaped {
    /// `SIGTERM` (so Xvfb removes its lock and socket, `/tmp/.X<N>-lock` and `/tmp/.X11-unix/X<N>`), then `SIGKILL`
    /// after [`STOP_WAIT`] if it still runs; then reaps it.
    pub fn stop(&mut self) {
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

/// Where `program` is in the test's `PATH`, if anywhere.
pub fn find_tool(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|p| p.is_file())
}

/// The program beside `witty`, where `witty` looks for it first.
pub fn sibling(name: &str) -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_witty")).with_file_name(name)
}

/// Stops every process whose environment holds `marker` (`SIGTERM`, then `SIGKILL` after [`STOP_WAIT`]); `true`
/// when none is left.
pub fn sweep(marker: &[u8]) -> bool {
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
pub fn sandbox_marker(sandbox: &Path) -> Vec<u8> {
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

pub const KEYSYM_CONTROL_L: u32 = 0xffe3;
pub const KEYSYM_SHIFT_L: u32 = 0xffe1;
pub const KEYSYM_ALT_L: u32 = 0xffe9;

/// The X keysym of a witty-config key name.
pub fn keysym(key: &str) -> Result<u32> {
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
