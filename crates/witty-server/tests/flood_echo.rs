//! #237's scenario as a number, not a gate assertion: one terminal floods events (bells, then title changes) as fast
//! as its shell prints them while a keystroke's echo is timed in another terminal of the same tab, beside the same
//! echoes with no flood. The flooding terminal is the tab's focused one and the client follows the Overview, so a
//! title change reaches the wire twice (the tab's title, the Overview). It prints the median, 90th percentile and
//! maximum of each phase, what the client read and the CPU time this process (server and client) spent, and asserts
//! no time: run it by hand, on a release build:
//!
//! `cargo test --release -p witty-server --test flood_echo -- --ignored --nocapture`
//!
//! The phase `reflow` shows whether one window waits for another's terminal (#412). A second window resizes its own
//! terminal between 80 and 160 columns without pause while the first times its echoes. That terminal holds a full
//! default history, of lines that wrap at 80 columns, and each resize reflows all of it under the terminal's lock. Run
//! by the second window's session, as it is, a resize does not hold up the first window: its echoes take what they take
//! with no flood. Run by the router, it would hold up what the first window types until it was done. A `Sync` follows
//! each resize, and the next resize waits for its `Synced`: one is in flight at a time, so none pile up, wherever the
//! server runs them. The phase prints how many ran and what one took, from its write to its `Synced`.
//!
//! On real shells (`/bin/sh` on real PTYs). The echo is `cat`'s: the tty echoes the byte as soon as the writer thread
//! writes it, so an echo's time is the server's path (write, PTY read, parse, push) plus the client's decode, as in
//! `pacing.rs`'s `idle_echo_is_pushed_without_waiting`.

#![allow(clippy::expect_used)]
mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use common::{TestServer, active_terms, attach, attach_with, leaves, subscribe_and_sync};
use witty_protocol::{AttachTo, ClientMsg, ServerMsg, SplitDir, TerminalId};

/// Echoes timed per phase.
const ECHOES: usize = 100;
/// The wait between two echoes, so each keystroke reaches an idle terminal.
const GAP: Duration = Duration::from_millis(20);
/// The longest one echo may take before the run gives up (a liveness bound, not a measurement).
const STUCK: Duration = Duration::from_secs(20);

/// The rows of history a terminal keeps by default (`witty-server`'s `DEFAULT_SCROLLBACK`); the other tests keep fewer.
const HISTORY: usize = 10_000;
/// The widths the second window resizes its terminal between, and its height.
const WIDTHS: [u16; 2] = [160, 80];
const ROWS: u16 = 24;

/// The CPU time this process (the server's threads and the client's) has used, from `/proc/self/stat` (`utime` and
/// `stime`, in the kernel's fixed 100 ticks a second).
fn cpu_time() -> Duration {
    let stat =
        std::fs::read_to_string("/proc/self/stat").expect("flood_echo needs /proc/self/stat");
    let after_name = &stat[stat.rfind(')').expect("a stat line names the process") + 2..];
    let fields: Vec<&str> = after_name.split(' ').collect();
    // Fields 14 and 15 of the line; the name was field 2, so they are the 12th and 13th after it.
    let ticks: u64 =
        fields[11].parse::<u64>().expect("utime") + fields[12].parse::<u64>().expect("stime");
    Duration::from_millis(ticks * 10)
}

/// What a phase measured.
#[derive(Default)]
struct Phase {
    name: &'static str,
    took: Vec<Duration>,
    /// Messages the client read during the phase, by kind: the flood's effect on the wire.
    workspaces: usize,
    overviews: usize,
    flood_updates: usize,
    other: usize,
    /// The CPU time this process used during the phase, and the phase's wall-clock length.
    cpu: Duration,
    wall: Duration,
}

impl Phase {
    fn report(&mut self) {
        self.took.sort_unstable();
        let at = |q: usize| self.took[(self.took.len() - 1) * q / 100];
        println!(
            "flood_echo: {:<12} n={} median={:?} p90={:?} max={:?} min={:?} | read: {} workspace views, {} \
             overviews, {} flood terminal updates, {} other | process CPU {:?} in {:?}",
            self.name,
            self.took.len(),
            at(50),
            at(90),
            at(100),
            at(0),
            self.workspaces,
            self.overviews,
            self.flood_updates,
            self.other,
            self.cpu,
            self.wall,
        );
    }
}

/// The two terminals and how many `x` the echo terminal shows so far.
struct Bench {
    c: common::TestClient,
    flood: u64,
    echo: u64,
    typed: usize,
    stops: usize,
}

impl Bench {
    fn count(&self, phase: &mut Phase, msg: &ServerMsg) {
        match msg {
            ServerMsg::Workspace(_) => phase.workspaces += 1,
            ServerMsg::Overview(_) => phase.overviews += 1,
            ServerMsg::TermUpdate(u) if u.term.0 == self.flood => phase.flood_updates += 1,
            _ => phase.other += 1,
        }
    }

    /// Reads (and counts) what arrives for `d`.
    fn drain_for(&mut self, phase: &mut Phase, d: Duration) {
        let until = Instant::now() + d;
        while let Some(r) = self.c.next(until.saturating_duration_since(Instant::now())) {
            self.count(phase, &r.msg);
        }
    }

    fn xs(&self) -> usize {
        self.c.screen_text(self.echo).matches('x').count()
    }

    /// Times `ECHOES` keystrokes typed into the echo terminal, each from its write to the update that shows it.
    fn phase(&mut self, name: &'static str) -> Phase {
        let mut phase = Phase {
            name,
            took: Vec::with_capacity(ECHOES),
            ..Phase::default()
        };
        let (cpu0, wall0) = (cpu_time(), Instant::now());
        for _ in 0..ECHOES {
            self.drain_for(&mut phase, GAP);
            self.typed += 1;
            let sent = Instant::now();
            self.c.type_str(self.echo, "x");
            loop {
                let left = (sent + STUCK).saturating_duration_since(Instant::now());
                let r = self
                    .c
                    .next(left)
                    .unwrap_or_else(|| panic!("{name}: echo {} never arrived", self.typed));
                self.count(&mut phase, &r.msg);
                if matches!(&r.msg, ServerMsg::TermUpdate(u) if u.term.0 == self.echo)
                    && self.xs() >= self.typed
                {
                    phase.took.push(r.at.duration_since(sent));
                    break;
                }
            }
        }
        phase.cpu = cpu_time().saturating_sub(cpu0);
        phase.wall = wall0.elapsed();
        phase
    }

    /// Starts `command` in the flood terminal and lets it run for a moment.
    fn start_flood(&mut self, command: &str) {
        self.c.type_str(self.flood, command);
        self.drain_for(&mut Phase::default(), Duration::from_millis(300));
    }

    /// Interrupts the flood and waits for the shell to answer again.
    fn stop_flood(&mut self) {
        self.stops += 1;
        self.c.type_str(self.flood, "\x03");
        // Typed as `stop''ped-N`, shown as `stopped-N`: only the shell's output matches.
        self.c
            .type_str(self.flood, &format!("echo stop''ped-{}\n", self.stops));
        self.c
            .wait_screen(self.flood, &format!("stopped-{}", self.stops));
    }
}

/// A second window, on its own thread, which resizes its terminal without pause until told to stop.
struct Resizer {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Vec<Duration>>,
}

impl Resizer {
    /// Opens the window and fills its terminal's history, then starts the resizes.
    fn start(server: &TestServer) -> Self {
        let new = AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        };
        let mut c = attach_with(server, new);
        let ws = c.wait_workspace(|w| !w.tabs.is_empty());
        let t = active_terms(&ws)[0];
        let resize = move |c: &mut common::TestClient, cols: u16| {
            c.send(&ClientMsg::Resize {
                term: TerminalId::from(t),
                cols,
                rows: ROWS,
                cell_px: None,
            });
            c.sync();
        };
        resize(&mut c, WIDTHS[1]);
        // Lines of 120 columns: two rows each at 80 columns, one at 160. Typed as `fil''led`, shown as `filled`.
        c.type_str(
            t,
            "yes \"$(printf '%0120d' 7)\" | head -n 12000; echo fil''led\n",
        );
        let mut history = 0;
        c.wait_for("a full history", |c, m| {
            if let ServerMsg::TermUpdate(u) = m
                && u.term.0 == t
            {
                history = u.history as usize;
            }
            history == HISTORY && c.screen_text(t).contains("filled")
        });
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let mut took = Vec::new();
            for cols in WIDTHS.into_iter().cycle() {
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                let sent = Instant::now();
                resize(&mut c, cols);
                took.push(sent.elapsed());
            }
            took
        });
        Self { stop, thread }
    }

    /// Stops the resizes and says what each took.
    fn stop(self) -> Vec<Duration> {
        self.stop.store(true, Ordering::Relaxed);
        let mut took = self.thread.join().expect("the resizing window");
        took.sort_unstable();
        took
    }
}

#[test]
#[ignore = "a timing to read by hand, not a gate assertion (#237): run with --release --ignored --nocapture"]
fn echo_beside_an_event_flood() {
    if let Ok(load) = std::fs::read_to_string("/proc/loadavg") {
        println!("flood_echo: load average at start: {}", load.trim());
    }
    let server = TestServer::start_with_config(|cfg| cfg.settings.emulator.scrollback = HISTORY);
    let (mut c, echo) = attach(&server);
    c.send(&ClientMsg::Split {
        term: TerminalId::from(echo),
        dir: SplitDir::Right,
    });
    let ws = c.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    // The new pane takes the focus: its title is the tab's.
    let flood = leaves(&ws.tabs[0])
        .into_iter()
        .find(|t| *t != echo)
        .expect("the new pane");
    assert_eq!(
        ws.tabs[0].focused().expect("terminal tab").0,
        flood,
        "the new pane is focused"
    );
    subscribe_and_sync(&mut c);
    c.type_str(echo, "cat\n");
    c.wait_until("cat in the foreground", |c| {
        c.busy.get(&echo) == Some(&true)
    });
    c.wait_screen(echo, "cat");
    let mut b = Bench {
        c,
        flood,
        echo,
        typed: 0,
        stops: 0,
    };

    let mut quiet = b.phase("no flood");
    b.start_flood("while :; do printf '\\a\\a\\a\\a\\a\\a\\a\\a'; done\n");
    let mut bells = b.phase("bell flood");
    b.stop_flood();
    b.start_flood("i=0; while :; do i=$((i+1)); printf '\\033]0;flood %d\\007' \"$i\"; done\n");
    let mut titles = b.phase("title flood");
    // Not a time: a flood that sent no title would time a quiet machine.
    assert!(
        titles.workspaces > 0 && titles.overviews > 0,
        "the title flood reached no view: it did not run"
    );
    b.stop_flood();
    let second = Resizer::start(&server);
    let mut reflow = b.phase("reflow");
    let resizes = second.stop();
    // Not a time: with no resize beside them, the echoes were a quiet machine's.
    assert!(!resizes.is_empty(), "the second window resized nothing");
    let mut quiet_after = b.phase("no flood");

    for p in [
        &mut quiet,
        &mut bells,
        &mut titles,
        &mut reflow,
        &mut quiet_after,
    ] {
        p.report();
    }
    println!(
        "flood_echo: reflow: {} resizes beside the echoes, each from its write to its Synced: median={:?} max={:?}",
        resizes.len(),
        resizes[resizes.len() / 2],
        resizes[resizes.len() - 1],
    );
    if let Ok(load) = std::fs::read_to_string("/proc/loadavg") {
        println!("flood_echo: load average at end: {}", load.trim());
    }
}
