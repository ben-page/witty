//! The adapters meet the `AgentAdapter` contract.
#![allow(clippy::expect_used)]

use std::path::PathBuf;

use witty_agents::{
    AntigravityAdapter, ClaudeCodeAdapter, ClaudeConfig, CodexAdapter, GenericAdapter,
};
use witty_core::conformance::{adapter_conformance, monitor_conformance};
use witty_core::{
    AdapterId, AgentAdapter, AgentInput, AgentOutput, AgentSessionId, DetectContext, Detection,
    ForegroundProcess, MonitorContext, TerminalId,
};

fn samples() -> Vec<DetectContext> {
    let fg = |name: &str, argv: &[&str]| ForegroundProcess {
        pid: 1,
        name: name.into(),
        argv: argv.iter().map(|s| (*s).to_owned()).collect(),
        start_ticks: 0,
        ..ForegroundProcess::default()
    };
    vec![
        DetectContext {
            profile_adapter: Some(AdapterId::generic()),
            ..DetectContext::default()
        },
        DetectContext {
            profile_adapter: Some(
                AdapterId::new(witty_agents::CLAUDE_CODE_ID).expect("adapter id"),
            ),
            ..DetectContext::default()
        },
        DetectContext {
            foreground: Some(fg("claude", &["claude"])),
            ..DetectContext::default()
        },
        DetectContext {
            foreground: Some(fg("node", &[])),
            ..DetectContext::default()
        },
        DetectContext {
            foreground: Some(fg("", &["", ""])),
            status_app: Some("\u{0}".into()),
            ..DetectContext::default()
        },
        DetectContext {
            status_app: Some("claude-code".into()),
            ..DetectContext::default()
        },
        DetectContext {
            foreground: Some(ForegroundProcess {
                exe: Some("\u{0}".into()),
                env: vec![("CLAUDE_CONFIG_DIR".into(), "\u{0}".into())],
                ..fg("x", &[])
            }),
            identity_files: vec![("/no/such/.claude/sessions/1.json".into(), b"\xff".to_vec())],
            hook_seen: true,
            ..DetectContext::default()
        },
    ]
}

#[test]
fn generic_adapter_conforms() {
    let adapter = GenericAdapter::new();
    adapter_conformance(&adapter, &samples());
    let outputs = monitor_conformance(
        &adapter,
        context(Detection::ByProfile),
        [session_start()],
        &[],
    );
    assert!(outputs.is_empty(), "{outputs:?}");
}

#[test]
fn claude_code_adapter_conforms() {
    let adapter = ClaudeCodeAdapter::new(ClaudeConfig {
        config_dir: PathBuf::from("/no/such/.claude"),
        hook_command: vec!["/no/such/witty-server".into(), "hook".into()],
    });
    claude_conformance(&adapter);
}

#[test]
fn claude_code_adapter_without_a_hook_command_conforms() {
    let adapter = ClaudeCodeAdapter::new(ClaudeConfig {
        config_dir: PathBuf::from("/no/such/.claude"),
        hook_command: Vec::new(),
    });
    claude_conformance(&adapter);
}

const PIDFILE: &str = "/no/such/.claude/sessions/42.json";
const PROJECTS: &str = "/no/such/.claude/projects";
const TRANSCRIPT: &[u8] = br#"{"type":"custom-title","customTitle":"review"}
"#;

fn context(detection: Detection) -> MonitorContext {
    MonitorContext {
        terminal: TerminalId::from(1),
        cwd: Some("/work/repo".into()),
        detection,
        foreground: None,
    }
}

fn session_start() -> AgentInput {
    let path = format!("{PROJECTS}/-work-repo/s-1.jsonl");
    AgentInput::Hook {
        json: format!(
            r#"{{"hook_event_name":"SessionStart","session_id":"s-1","transcript_path":"{path}"}}"#
        )
        .into_bytes(),
        own_process: false,
    }
}

fn claude_conformance(adapter: &ClaudeCodeAdapter) {
    adapter_conformance(adapter, &samples());
    let pidfile = br#"{"pid":42,"sessionId":"s-1","cwd":"/work/repo","status":"busy"}"#;
    let session = AgentOutput::Session(AgentSessionId::new("s-1").expect("session id"));
    let title = AgentOutput::Title("review".into());
    let mut process = context(Detection::ByProcess);
    process.foreground = Some(ForegroundProcess {
        pid: 42,
        name: "claude".into(),
        argv: vec!["claude".into()],
        start_ticks: 9,
        ..ForegroundProcess::default()
    });
    // The one valid path in the suite's Found answer differs from the cwd fallback.
    let found = format!("{PROJECTS}/no-such/s-1.jsonl");
    let outputs = monitor_conformance(
        adapter,
        process,
        [],
        &[(PIDFILE, pidfile), (&found, TRANSCRIPT)],
    );
    let [AgentOutput::Read { path, max_bytes }, rest @ ..] = outputs.as_slice() else {
        panic!("expected the foreground process's pidfile read, got {outputs:?}");
    };
    assert_eq!(path, PIDFILE);
    assert!(*max_bytes >= pidfile.len());
    assert_eq!(
        rest,
        [
            session.clone(),
            AgentOutput::Find {
                root: PROJECTS.into(),
                file_name: "s-1.jsonl".into()
            },
            AgentOutput::Watch { path: found },
            title.clone(),
            AgentOutput::ActivityReset,
        ]
    );

    let path = format!("{PROJECTS}/-work-repo/s-1.jsonl");
    let outputs = monitor_conformance(
        adapter,
        context(Detection::ByHook),
        [session_start()],
        &[(&path, TRANSCRIPT)],
    );
    assert_eq!(
        outputs,
        [
            session,
            AgentOutput::Watch { path },
            title,
            AgentOutput::ActivityReset,
        ]
    );
}

/// A wake can appear where the user's own prompts do. The suite holds every adapter that has one to a command with the
/// notice alone in it; an adapter is never given a message, nor a name.
#[test]
fn no_wake_text_contains_the_message_or_a_name() {
    let claude = ClaudeCodeAdapter::new(ClaudeConfig {
        config_dir: PathBuf::from("/no/such/.claude"),
        hook_command: Vec::new(),
    });
    let adapters: [&dyn AgentAdapter; 4] = [
        &claude,
        &CodexAdapter::new(None),
        &AntigravityAdapter::new(None, Vec::new()),
        &GenericAdapter::new(),
    ];
    let mut messaging = Vec::new();
    for a in adapters {
        adapter_conformance(a, &[]);
        if let Some(m) = a.messaging() {
            messaging.push((a.display_name(), m.waits()));
        }
    }
    let expected = [
        ("Claude Code".to_owned(), true),
        ("Codex".to_owned(), false),
    ];
    assert_eq!(messaging, expected);
}
