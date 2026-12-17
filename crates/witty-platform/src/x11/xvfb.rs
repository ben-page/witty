//! A private Xvfb for the ignored X11 tests, and the X tools they run against it. Never the owner's display: Xvfb
//! picks a free display (`-displayfd`), the display goes to every program by value, and no child sees `DISPLAY` or
//! `WAYLAND_DISPLAY`.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// How long Xvfb may take to report its display.
const START: Duration = Duration::from_secs(10);

/// A private Xvfb, stopped (by its own pid) when dropped.
pub(super) struct Xvfb {
    child: Child,
    /// Its display, `:N`.
    pub(super) display: String,
}

impl Xvfb {
    /// Starts Xvfb on a display it picks (`-displayfd`), with no TCP listener and no reset when the last client
    /// leaves (a reset would restore the default keymap).
    ///
    /// Xvfb gets `SIGKILL` when the thread that started it ends ([`crate::die_with_parent`]), so a test that is still
    /// running at its time limit leaves no Xvfb behind once the test process ends.
    pub(super) fn start() -> Self {
        let mut command = Command::new("Xvfb");
        crate::die_with_parent(&mut command);
        let mut child = command
            .args(["-displayfd", "1", "-nolisten", "tcp", "-noreset"])
            .args(["-screen", "0", "640x480x24"])
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb starts (is it installed?)");
        let stdout = child.stdout.take().expect("Xvfb's stdout");
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = tx.send(line);
        });
        let mut xvfb = Self {
            child,
            display: String::new(),
        };
        let line = rx.recv_timeout(START).expect("Xvfb reports its display");
        let number: u32 = line.trim().parse().expect("Xvfb's display number");
        xvfb.display = format!(":{number}");
        xvfb
    }

    /// Stops Xvfb now and waits for it to end.
    pub(super) fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Xvfb {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Runs `program` with `args` (which name the display), and returns its standard output.
pub(super) fn run(program: &str, args: &[&str]) -> Vec<u8> {
    let out = Command::new(program)
        .args(args)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("{program} runs (is it installed?): {e}"));
    assert!(
        out.status.success(),
        "{program} {args:?}: {}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
