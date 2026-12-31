use super::follow::PIDFILE_MAX_BYTES;
use super::*;
use witty_core::TerminalId;
use witty_core::{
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
        max_bytes: PIDFILE_MAX_BYTES,
    }
}

/// The Find for session `id`'s transcript.
fn find(id: &str) -> AgentOutput {
    AgentOutput::Find {
        root: PROJECTS.into(),
        file_name: format!("{id}.jsonl"),
    }
}

/// The answer to `find("s-1")`.
fn found(paths: &[&str]) -> AgentInput {
    found_for(PROJECTS, "s-1", paths)
}

/// The answer to a Find of session `id`'s transcript in `root`.
fn found_for(root: &str, id: &str, paths: &[&str]) -> AgentInput {
    AgentInput::Found {
        root: root.into(),
        file_name: format!("{id}.jsonl"),
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        complete: true,
    }
}

/// The answer to a Find of session `id`'s transcript that found none and did not look everywhere.
fn not_known(id: &str) -> AgentInput {
    AgentInput::Found {
        root: PROJECTS.into(),
        file_name: format!("{id}.jsonl"),
        paths: Vec::new(),
        complete: false,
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
        own_process: false,
    }
}

/// What a monitor says of session `id`'s conversation.
fn conversation(id: &str, exists: bool) -> AgentOutput {
    AgentOutput::Conversation {
        session: AgentSessionId::new(id).unwrap(),
        exists,
    }
}

fn is_io(o: &AgentOutput) -> bool {
    matches!(
        o,
        AgentOutput::Read { .. }
            | AgentOutput::Watch { .. }
            | AgentOutput::Unwatch { .. }
            | AgentOutput::Find { .. }
    )
}

const PIDFILE: &str = "/home/u/.claude/sessions/42.json";
const PROJECTS: &str = "/home/u/.claude/projects";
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
            find("s-1")
        ]
    );
    assert_eq!(m.handle(found(&[T1])), vec![watch(T1)]);
    m
}

mod follow;
mod hooks;
mod transcript;
mod trust;
