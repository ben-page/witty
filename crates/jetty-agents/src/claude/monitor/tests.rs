use super::*;
use jetty_core::TerminalId;
use jetty_core::{
    ActivityEvent, ActivityKey, AgentSessionId, CommandOutcome, Detection, ForegroundProcess,
};

const CFG: &str = "/home/u/.claude";
const BASH: &[u8] = include_bytes!("../../../tests/fixtures/claude/bash.jsonl");

fn claude(pid: u32) -> ForegroundProcess {
    ForegroundProcess {
        pid,
        name: "claude".into(),
        argv: vec!["claude".into()],
        start_ticks: 9,
        ..ForegroundProcess::default()
    }
}

/// A claude its name does not reveal (found by its session file), or any other program.
fn unnamed(pid: u32) -> ForegroundProcess {
    ForegroundProcess {
        name: "cc".into(),
        argv: vec!["cc".into()],
        ..claude(pid)
    }
}

fn start(
    detection: Detection,
    foreground: Option<ForegroundProcess>,
) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
    ClaudeMonitor::start(
        Path::new(CFG),
        MonitorContext {
            terminal: TerminalId::from(1),
            cwd: Some("/w/p".into()),
            detection,
            foreground,
        },
    )
}

fn read(path: &str) -> AgentOutput {
    AgentOutput::Read {
        path: path.into(),
        max_bytes: if path == PIDFILE {
            PIDFILE_MAX_BYTES
        } else {
            LISTING_MAX_BYTES
        },
    }
}

fn watch(path: &str) -> AgentOutput {
    AgentOutput::Watch { path: path.into() }
}

fn unwatch(path: &str) -> AgentOutput {
    AgentOutput::Unwatch { path: path.into() }
}

fn session(id: &str) -> AgentOutput {
    AgentOutput::Session(AgentSessionId::new(id).unwrap())
}

fn file(path: &str, bytes: &[u8]) -> AgentInput {
    AgentInput::FileRead {
        path: path.into(),
        bytes: bytes.to_vec(),
    }
}

fn pidfile(id: &str, name: &str) -> Vec<u8> {
    format!(r#"{{"pid":42,"sessionId":"{id}","cwd":"/w/p","name":"{name}","status":"busy"}}"#)
        .into_bytes()
}

fn hook(json: &str) -> AgentInput {
    AgentInput::Hook {
        json: json.as_bytes().to_vec(),
    }
}

fn is_io(o: &AgentOutput) -> bool {
    matches!(
        o,
        AgentOutput::Read { .. } | AgentOutput::Watch { .. } | AgentOutput::Unwatch { .. }
    )
}

const PIDFILE: &str = "/home/u/.claude/sessions/42.json";
const DIR: &str = "/home/u/.claude/projects/-w-p";
const T1: &str = "/home/u/.claude/projects/-w-p/s-1.jsonl";
const T2: &str = "/home/u/.claude/projects/-w-p/s-2.jsonl";

/// A `ByProcess` monitor watching `T1`.
fn watching_t1() -> Box<dyn AgentMonitor> {
    let (mut m, first) = start(Detection::ByProcess, Some(claude(42)));
    assert_eq!(first, vec![read(PIDFILE)]);
    assert_eq!(
        m.handle(file(PIDFILE, &pidfile("s-1", "fixing"))),
        vec![
            session("s-1"),
            AgentOutput::Title("fixing".into()),
            read(DIR)
        ]
    );
    assert_eq!(
        m.handle(file(DIR, b"other.jsonl\ns-1.jsonl\n")),
        vec![watch(T1)]
    );
    m
}

mod follow;
mod hooks;
mod transcript;
mod trust;
