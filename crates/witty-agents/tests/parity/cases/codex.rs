use std::sync::Arc;

use super::{command, executable, scenario};
use crate::case::{Expect, Mark, ParityCase, Row};
use witty_agents::CodexAdapter;

const MAIN: &[u8] = include_bytes!(
    "../../fixtures/parity/codex/sessions/2026/12/19/rollout-2026-12-19T10-00-00-bbbb0002-bbbb-4bbb-8bbb-000000000002.jsonl"
);

const CHILD: &[u8] = include_bytes!(
    "../../fixtures/parity/codex/sessions/2026/12/19/rollout-2026-12-19T10-00-07-bbbb0003-bbbb-4bbb-8bbb-000000000003.jsonl"
);

pub fn codex() -> ParityCase {
    let home = "/work/codex-home";
    let session = "bbbb0002-bbbb-4bbb-8bbb-000000000002";
    let folder = format!("{home}/sessions/2026/12/19");
    let transcript = format!("{folder}/rollout-2026-12-19T10-00-00-{session}.jsonl");
    let child = "bbbb0003-bbbb-4bbb-8bbb-000000000003";
    ParityCase {
        name: "Codex",
        adapter: Arc::new(
            CodexAdapter::new(Some(home.into()))
                .with_hook_command(vec!["/opt/witty/witty-server".into(), "hook".into()]),
        ),
        mark: |row| match row {
            Row::DetectByProcess
            | Row::BehindShell
            | Row::SessionAndTitle
            | Row::Resume
            | Row::BuiltinProfile
            | Row::UserDocs
            | Row::DetectByProfile
            | Row::DetectHoweverLaunched
            | Row::DetectByHook
            | Row::DetectByStatus
            | Row::GlobalHooks
            | Row::ActivityFromFiles
            | Row::FileRoots => Mark::Supported,
            Row::LaunchHooks => Mark::KnownGap(743),
            Row::ActivityFromHooks => Mark::KnownGap(709),
        },
        expect: Expect {
            id: "codex",
            display_name: "Codex",
            processes: vec![
                command(&["codex"]),
                executable(
                    "/opt/@openai/codex-linux-x64/vendor/x86_64-unknown-linux-musl/bin/codex",
                ),
            ],
            launched: vec![
                command(&["node", "/opt/node_modules/@openai/codex/bin/codex.js"]),
                executable("/opt/bin/codex"), // The process argv names the alias, exe its target.
            ],
            not_agents: vec![
                command(&["codex", "exec"]),
                command(&["codex", "app-server"]),
                command(&["codex", "--remote", "example"]),
            ],
            files: vec![
                (
                    format!("{home}/session_index.jsonl"),
                    include_bytes!("../../fixtures/parity/codex/session_index.jsonl").to_vec(),
                ),
                (transcript.clone(), MAIN.to_vec()),
                (
                    format!("{folder}/rollout-2026-12-19T10-00-07-{child}.jsonl"),
                    CHILD.to_vec(),
                ),
            ],
            session,
            terminal_title: Some("parity sample | project"),
            transcript: Some(transcript),
            resume: vec![
                "/usr/bin/env".into(),
                "TERM_PROGRAM=witty+kitty".into(),
                "codex".into(),
                "resume".into(),
                session.into(),
            ],
            settings_path: Some(format!("{home}/hooks.json")),
            settings: include_bytes!("../../fixtures/parity/codex/hooks.json"),
            secrets: vec![format!("{home}/auth.json")],
            ..scenario(include_str!("../../fixtures/parity/codex/hooks.jsonl"), 8)
        },
    }
}

#[test]
fn named_thread_resolves_from_the_index() {
    let sample = codex();
    let session = witty_core::AgentSessionId::new(sample.expect.session).unwrap();
    let outputs = crate::rows::from_files(&sample, false);
    assert!(outputs.contains(&witty_core::AgentOutput::Session(session)));
    assert!(outputs.contains(&witty_core::AgentOutput::Title("parity sample".into())));
}

#[test]
fn codex_first_command_waits_for_the_verified_rollout() {
    use witty_core::{ActivityEvent, AgentInput, AgentOutput, Detection, MonitorContext};

    let sample = codex();
    let path = sample.expect.transcript.unwrap();
    let integration = sample.adapter.integration().unwrap();
    let header = MAIN.split_inclusive(|b| *b == b'\n').next().unwrap();
    // SessionStart discovers an empty file. A tool can run before the next file poll.
    let starts = |hooks: &[usize], chunk: &[u8]| {
        let mut inputs = hooks
            .iter()
            .map(|&n| AgentInput::Hook {
                json: integration.reduce_hook(&sample.expect.hooks[n]).unwrap(),
                own_process: true,
            })
            .collect::<Vec<_>>();
        inputs.push(AgentInput::FileAppended {
            path: path.clone(),
            bytes: chunk.to_vec(),
        });
        let cx = MonitorContext {
            terminal: crate::support::t(1),
            cwd: None,
            detection: Detection::ByProcess,
            foreground: Some(sample.expect.processes[0].clone()),
        };
        crate::sim::drive(&*sample.adapter, cx, inputs, &[(path.clone(), vec![])])
            .into_iter()
            .filter_map(|output| match output {
                AgentOutput::Activity(ActivityEvent::CommandStarted {
                    command,
                    at_unix_ms: None,
                    ..
                }) => Some(command),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(starts(&[0, 1], CHILD), Vec::<String>::new());
    assert_eq!(starts(&[0, 1, 2], header), Vec::<String>::new());
    assert_eq!(starts(&[0, 1], MAIN), Vec::<String>::new());
    assert_eq!(starts(&[0, 1, 1], header), ["pwd"]);
}
