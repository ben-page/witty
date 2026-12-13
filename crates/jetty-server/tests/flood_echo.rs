//! #237's scenario as a number, not a gate assertion: one terminal floods events (bells, then title changes) as fast
//! as its shell prints them while a keystroke's echo is timed in another terminal of the same tab, beside the same
//! echoes with no flood. The flooding terminal is the tab's focused one and the client follows the Overview, so a
//! title change reaches the wire twice (the tab's title, the Overview). It prints the median, 90th percentile and
//! maximum of each phase, what the client read and the CPU time this process (server and client) spent, and asserts
//! no time: run it by hand, on a release build:
//!
//! `cargo test --release -p jetty-server --test flood_echo -- --ignored --nocapture`
//!
//! On real shells (`/bin/sh` on real PTYs). The echo is `cat`'s: the tty echoes the byte as soon as the writer thread
//! writes it, so an echo's time is the server's path (write, PTY read, parse, push) plus the client's decode, as in
//! `pacing.rs`'s `idle_echo_is_pushed_without_waiting`.

#![allow(clippy::expect_used)]
mod common;

use std::time::{Duration, Instant};

use common::{TestServer, attach, leaves, subscribe_and_sync};
use jetty_protocol::{ClientMsg, ServerMsg, SplitDir, TerminalId};

/// Echoes timed per phase.
const ECHOES: usize = 100;
/// The wait between two echoes, so each keystroke reaches an idle terminal.
const GAP: Duration = Duration::from_millis(20);
/// The longest one echo may take before the run gives up (a liveness bound, not a measurement).
const STUCK: Duration = Duration::from_secs(20);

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

#[test]
#[ignore = "a timing to read by hand, not a gate assertion (#237): run with --release --ignored --nocapture"]
fn echo_beside_an_event_flood() {
    if let Ok(load) = std::fs::read_to_string("/proc/loadavg") {
        println!("flood_echo: load average at start: {}", load.trim());
    }
    let server = TestServer::start();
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
    assert_eq!(ws.tabs[0].focused.0, flood, "the new pane is focused");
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
    let mut quiet_after = b.phase("no flood");

    for p in [&mut quiet, &mut bells, &mut titles, &mut quiet_after] {
        p.report();
    }
    if let Ok(load) = std::fs::read_to_string("/proc/loadavg") {
        println!("flood_echo: load average at end: {}", load.trim());
    }
}
