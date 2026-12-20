use std::sync::Arc;

use super::{command, executable, scenario};
use crate::case::{Expect, Mark, ParityCase};
use crate::support::HOOK_COMMAND;
use witty_agents::{ClaudeCodeAdapter, ClaudeConfig};

pub fn claude() -> ParityCase {
    let session = "aaaa0001-aaaa-4aaa-8aaa-000000000001";
    let transcript = format!("/work/claude/projects/-work-project/{session}.jsonl");
    let config = ClaudeConfig {
        config_dir: "/work/claude".into(),
        hook_command: HOOK_COMMAND.map(String::from).to_vec(),
    };
    ParityCase {
        name: "Claude Code",
        adapter: Arc::new(ClaudeCodeAdapter::new(config)),
        mark: |_| Mark::Supported,
        expect: Expect {
            id: "claude-code",
            display_name: "Claude Code",
            processes: vec![
                command(&["claude"]),
                executable("/opt/claude/versions/2.1.353"),
            ],
            launched: vec![
                command(&["npx", "@anthropic-ai/claude-code"]),
                command(&["renamed"]),
            ],
            not_agents: vec![command(&["node", "unrelated.js"]), command(&["bash"])],
            files: vec![
                (
                    "/work/claude/sessions/42.json".into(),
                    include_bytes!("../../fixtures/parity/claude/pid.json").to_vec(),
                ),
                (
                    transcript.clone(),
                    include_bytes!("../../fixtures/parity/claude/transcript.jsonl").to_vec(),
                ),
            ],
            session,
            transcript: Some(transcript),
            resume: vec!["claude".into(), format!("--resume={session}")],
            settings_path: Some("/work/claude/settings.json".into()),
            settings: include_bytes!("../../fixtures/parity/claude/settings.json"),
            launch_settings: Some(|plan| {
                let [flag, settings] = &plan.args[..] else {
                    return Err("expected launch settings".into());
                };
                if flag != "--settings" {
                    return Err(format!("unexpected flag {flag}"));
                }
                serde_json::from_str(settings).map_err(|e| e.to_string())
            }),
            secrets: vec!["/work/claude/.credentials.json".into()],
            ..scenario(include_str!("../../fixtures/parity/claude/hooks.jsonl"), 8)
        },
    }
}
