//! A Claude Code transcript replay, step by step as the agent host runs it: these numbers set the
//! host's step budget (#282).
//!
//! A step is what the host times: one input handed to the monitor plus the acting on its outputs
//! (the file reads and the first watch poll they trigger), timed from the end of the previous step
//! to the end of this one. The driver below does that I/O as the host's `act` does, through the
//! public adapter and `std::fs`, and polls the transcript's watch again (at most 8 MiB a poll, as
//! the host does) until it is read to its end.
//!
//! - `replay/*_step`: the slowest single step of one whole replay (time per iteration = that
//!   step's time).
//! - `replay/*_total`: one whole replay, from starting the monitor to the transcript's last byte.
//!
//! `largest_fixture` replays the largest transcript fixture (`tests/fixtures/claude/bash.jsonl`);
//! `long_transcript` replays a valid transcript of 16 MiB built by repeating that fixture's lines.
//! `long_line` replays a transcript with one line just under the longest the parser keeps
//! (`MAX_LINE`, 16 MiB): a tool result carrying a base64 image, as a pasted image or a
//! screenshot is stored. Its newline falls in the third watch chunk, which then fills with the
//! fixture's lines, so one step parses the whole long line and a chunk of short ones.
//! Setup (the files) stays outside the timed region; ids are compared across plans, so do not
//! rename them.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::collections::VecDeque;
use std::fs;
use std::hint::black_box;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use jetty_agents::{ClaudeCodeAdapter, ClaudeConfig};
use jetty_core::{
    ActivityEvent, AgentAdapter, AgentInput, AgentMonitor, AgentOutput, Detection,
    ForegroundProcess, MonitorContext, TerminalId,
};

/// The largest transcript fixture.
const BASH: &str = include_str!("../tests/fixtures/claude/bash.jsonl");
/// The long transcript's size.
const LONG_BYTES: usize = 16 * 1024 * 1024;
/// The longest transcript line the parser keeps: a copy of `MAX_LINE` in
/// src/claude/transcript.rs (private to the crate), which it must equal.
const MAX_LINE: usize = 16 * 1024 * 1024;
/// Most new bytes one watch poll delivers: a copy of `WATCH_CHUNK` in src/files.rs (private to
/// the crate), which it must equal.
const WATCH_CHUNK: u64 = 8 * 1024 * 1024;

/// A Claude config folder whose pidfile names session `s-1` in `/w/p` and whose transcript holds
/// `transcript`, and the adapter and monitor context that find it.
struct Setup {
    _dir: tempfile::TempDir,
    adapter: ClaudeCodeAdapter,
    cx: MonitorContext,
    transcript_len: u64,
}

fn setup(transcript: &[u8]) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("claude");
    let pid = std::process::id();
    fs::create_dir_all(config.join("sessions")).unwrap();
    fs::write(
        config.join(format!("sessions/{pid}.json")),
        format!(r#"{{"pid":{pid},"sessionId":"s-1","cwd":"/w/p"}}"#),
    )
    .unwrap();
    fs::create_dir_all(config.join("projects/-w-p")).unwrap();
    fs::write(config.join("projects/-w-p/s-1.jsonl"), transcript).unwrap();
    let adapter = ClaudeCodeAdapter::new(ClaudeConfig {
        config_dir: config,
        hook_command: Vec::new(),
    });
    let cx = MonitorContext {
        terminal: TerminalId::from(1),
        cwd: Some("/w/p".into()),
        detection: Detection::ByProcess,
        foreground: Some(ForegroundProcess {
            pid,
            name: "claude".into(),
            argv: vec!["claude".into()],
            start_ticks: 1,
            ..ForegroundProcess::default()
        }),
    };
    let s = Setup {
        _dir: dir,
        adapter,
        cx,
        transcript_len: transcript.len() as u64,
    };
    // A replay that never reaches the transcript's end would time nothing worth reporting.
    let r = s.replay();
    assert_eq!(
        r.read, s.transcript_len,
        "the replay did not read the whole transcript"
    );
    assert!(
        r.activity > 0,
        "the replay found no activity in the transcript"
    );
    s
}

/// The fixture's lines repeated, whole, up to [`LONG_BYTES`].
fn long_transcript() -> Vec<u8> {
    let mut out = Vec::with_capacity(LONG_BYTES);
    'fill: loop {
        for line in BASH.lines() {
            if out.len() + line.len() + 1 > LONG_BYTES {
                break 'fill;
            }
            out.extend_from_slice(line.as_bytes());
            out.push(b'\n');
        }
    }
    out
}

/// Starts the Bash call whose result carries the long line's image.
const IMAGE_CALL: &str = r#"{"type":"assistant","isSidechain":false,"timestamp":"2026-01-02T04:00:00.000Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_image","name":"Bash","input":{"command":"./screenshot.sh","description":"Take a screenshot"}}]}}"#;

/// The fixture once and [`IMAGE_CALL`]; then the call's result, a line of `line` bytes or a little
/// under (its base64 is a whole number of 4-character groups) carrying an image; then the
/// fixture's lines, whole, a little over one watch chunk of them.
fn long_line_transcript(line: usize) -> Vec<u8> {
    const HEAD: &str = r#"{"type":"user","isSidechain":false,"timestamp":"2026-01-02T04:00:09.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_image","content":[{"type":"text","text":"Saved screenshot.png"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":""#;
    const TAIL: &str = r#""}}],"is_error":false}]}}"#;
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let chunk = usize::try_from(WATCH_CHUNK).unwrap();
    let data = (line - HEAD.len() - TAIL.len()) / 4 * 4;
    let mut out = Vec::with_capacity(line + chunk + 2 * BASH.len());
    out.extend_from_slice(BASH.as_bytes());
    out.extend_from_slice(IMAGE_CALL.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(HEAD.as_bytes());
    // A fixed xorshift: the same pseudo-random image bytes every run.
    let mut x: u32 = 0x9E37_79B9;
    out.extend((0..data).map(|_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        B64[(x >> 26) as usize]
    }));
    out.extend_from_slice(TAIL.as_bytes());
    out.push(b'\n');
    let suffix = out.len();
    'fill: loop {
        for l in BASH.lines() {
            if out.len() - suffix > chunk {
                break 'fill;
            }
            out.extend_from_slice(l.as_bytes());
            out.push(b'\n');
        }
    }
    out
}

/// [`long_line_transcript`] with its line just under [`MAX_LINE`], set up and checked: its line
/// ends in the third watch chunk, and the parser keeps it (the replay finds the image call's
/// result, as it does with a small image).
fn long_line() -> Setup {
    let chunk = usize::try_from(WATCH_CHUNK).unwrap();
    let bytes = long_line_transcript(MAX_LINE - 1);
    let starts = BASH.len() + IMAGE_CALL.len() + 1;
    let end = starts + bytes[starts..].iter().position(|&b| b == b'\n').unwrap();
    assert!(
        end - starts > MAX_LINE - 8 && end - starts <= MAX_LINE,
        "the long line is {} bytes, not just under {MAX_LINE}",
        end - starts
    );
    assert!(
        end >= 2 * chunk && bytes.len() - end > chunk,
        "the long line does not end in the third watch chunk, before a full chunk of short lines"
    );
    let s = setup(&bytes);
    let small = setup(&long_line_transcript(4096));
    assert_eq!(
        s.replay().activity,
        small.replay().activity,
        "the parser did not keep the long line: its Bash result is missing"
    );
    s
}

/// What one replay took.
struct Replayed {
    total: Duration,
    slowest_step: Duration,
    /// Transcript bytes delivered.
    read: u64,
    /// Activity events found.
    activity: usize,
}

impl Setup {
    /// Starts a monitor and runs it as the host does, until its transcript is read to the end.
    fn replay(&self) -> Replayed {
        let start = Instant::now();
        let (monitor, first) = self.adapter.monitor(self.cx.clone());
        let mut d = Driver {
            monitor,
            watches: Vec::new(),
            activity: Vec::new(),
            slowest: Duration::ZERO,
            read: 0,
            found: 0,
        };
        d.drive(VecDeque::new(), first);
        loop {
            let polled = d.poll();
            if polled.is_empty() {
                break;
            }
            d.drive(polled, Vec::new());
        }
        Replayed {
            total: start.elapsed(),
            slowest_step: d.slowest,
            read: d.read,
            activity: d.found,
        }
    }
}

/// The host's drive loop and `act`, over `std::fs`.
struct Driver {
    monitor: Box<dyn AgentMonitor>,
    /// Watched paths and how far each was read.
    watches: Vec<(String, u64)>,
    activity: Vec<ActivityEvent>,
    slowest: Duration,
    read: u64,
    found: usize,
}

impl Driver {
    fn drive(&mut self, mut queue: VecDeque<AgentInput>, outputs: Vec<AgentOutput>) {
        let mut mark = Instant::now();
        if !outputs.is_empty() {
            for o in outputs {
                self.act(o, &mut queue);
            }
            mark = self.step_ended(mark);
        }
        while let Some(input) = queue.pop_front() {
            for o in self.monitor.handle(input) {
                self.act(o, &mut queue);
            }
            mark = self.step_ended(mark);
        }
        self.found += self.activity.len();
        black_box(std::mem::take(&mut self.activity));
    }

    fn step_ended(&mut self, started: Instant) -> Instant {
        let now = Instant::now();
        self.slowest = self.slowest.max(now.duration_since(started));
        now
    }

    fn act(&mut self, o: AgentOutput, queue: &mut VecDeque<AgentInput>) {
        match o {
            AgentOutput::Title(t) => {
                black_box(t);
            }
            AgentOutput::Session(s) => {
                black_box(s);
            }
            AgentOutput::Activity(e) => self.activity.push(e),
            AgentOutput::ActivityReset => self.activity.clear(),
            AgentOutput::Read { path, max_bytes } => queue.push_back(read(&path, max_bytes)),
            AgentOutput::Watch { path } => {
                self.watches.retain(|(p, _)| *p != path);
                self.watches.push((path, 0));
                let last = self.watches.len() - 1;
                queue.extend(self.poll_one(last));
            }
            AgentOutput::Unwatch { path } => self.watches.retain(|(p, _)| *p != path),
        }
    }

    /// Every watch polled once.
    fn poll(&mut self) -> VecDeque<AgentInput> {
        (0..self.watches.len())
            .filter_map(|i| self.poll_one(i))
            .collect()
    }

    /// Watch `i` polled once: its next bytes, at most [`WATCH_CHUNK`].
    fn poll_one(&mut self, i: usize) -> Option<AgentInput> {
        let (path, offset) = &mut self.watches[i];
        let mut file = fs::File::open(&*path).ok()?;
        file.seek(SeekFrom::Start(*offset)).ok()?;
        let mut bytes = Vec::new();
        file.take(WATCH_CHUNK).read_to_end(&mut bytes).ok()?;
        if bytes.is_empty() {
            return None;
        }
        *offset += bytes.len() as u64;
        self.read += bytes.len() as u64;
        Some(AgentInput::FileAppended {
            path: path.clone(),
            bytes,
        })
    }
}

/// A `Read`'s answer: a file's bytes (`FileMissing` past `max_bytes`) or a folder's sorted entry
/// names, one per line.
fn read(path: &str, max_bytes: usize) -> AgentInput {
    let p = Path::new(path);
    let missing = || AgentInput::FileMissing {
        path: path.to_owned(),
    };
    let Ok(meta) = fs::metadata(p) else {
        return missing();
    };
    let bytes = if meta.is_dir() {
        let mut names: Vec<String> = fs::read_dir(p)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        names.sort_unstable();
        names.join("\n").into_bytes()
    } else {
        let Ok(bytes) = fs::read(p) else {
            return missing();
        };
        if bytes.len() > max_bytes {
            return missing();
        }
        bytes
    };
    AgentInput::FileRead {
        path: path.to_owned(),
        bytes,
    }
}

/// Times `iters` replays: their slowest steps summed, or their totals summed.
fn timed(s: &Setup, iters: u64, pick: fn(&Replayed) -> Duration) -> Duration {
    (0..iters).map(|_| pick(&black_box(s.replay()))).sum()
}

fn replay(c: &mut Criterion) {
    let fixture = setup(BASH.as_bytes());
    let long = setup(&long_transcript());
    let long_line = long_line();
    let mut g = c.benchmark_group("replay");
    g.bench_function("largest_fixture_step", |b| {
        b.iter_custom(|iters| timed(&fixture, iters, |r| r.slowest_step));
    });
    g.bench_function("largest_fixture_total", |b| {
        b.iter_custom(|iters| timed(&fixture, iters, |r| r.total));
    });
    g.sample_size(10);
    g.bench_function("long_transcript_step", |b| {
        b.iter_custom(|iters| timed(&long, iters, |r| r.slowest_step));
    });
    g.bench_function("long_transcript_total", |b| {
        b.iter_custom(|iters| timed(&long, iters, |r| r.total));
    });
    g.bench_function("long_line_step", |b| {
        b.iter_custom(|iters| timed(&long_line, iters, |r| r.slowest_step));
    });
    g.bench_function("long_line_total", |b| {
        b.iter_custom(|iters| timed(&long_line, iters, |r| r.total));
    });
    g.finish();
}

criterion_group!(benches, replay);
criterion_main!(benches);
