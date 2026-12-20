use std::fs;
use std::sync::Arc;

use witty_agents::{AgentCmd, CodexAdapter, GenericAdapter};
use witty_core::{ActivityEvent, AgentEvent, CommandOutcome};

use crate::support::*;

#[test]
fn codex_replays_the_named_rollout_and_follows_appends() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    fs::write(
        home.join("session_index.jsonl"),
        include_bytes!("../fixtures/parity/codex/session_index.jsonl"),
    )
    .unwrap();
    let dated = home.join("sessions/2026/12/19");
    fs::create_dir_all(&dated).unwrap();
    let id = "bbbb0002-bbbb-4bbb-8bbb-000000000002";
    let file = dated.join(format!("rollout-2026-12-19T10-00-00-{id}.jsonl"));
    let sample = include_str!(
        "../fixtures/parity/codex/sessions/2026/12/19/rollout-2026-12-19T10-00-00-bbbb0002-bbbb-4bbb-8bbb-000000000002.jsonl"
    );
    let (history, more) = sample.split_at(
        sample
            .find(r#"{"timestamp":"2026-12-19T10:00:05Z""#)
            .unwrap(),
    );
    fs::write(&file, history).unwrap();

    let h = start_adapters(
        vec![
            Arc::new(CodexAdapter::new(Some(home.into()))),
            Arc::new(GenericAdapter::new()),
        ],
        &MemStore::default(),
        None,
        Box::new(procs("codex")),
        SHORT,
    );
    let terminal = t(1);
    h.send(AgentCmd::TerminalStarted {
        terminal,
        cwd: Some("/work/project".into()),
        profile_adapter: None,
    });
    h.send(AgentCmd::Foreground {
        terminal,
        pid: Some(std::process::id()),
        shell: false,
    });
    h.send(AgentCmd::TerminalTitle {
        terminal,
        title: "parity sample | project".into(),
    });
    h.expect("named session", |ev| session(ev, id));
    let outcomes = || {
        let AgentEvent::Activity { events, .. } = h.expect("rollout activity", is_activity) else {
            unreachable!()
        };
        events
            .into_iter()
            .filter_map(|e| match e {
                ActivityEvent::CommandFinished { outcome, .. } => Some(outcome),
                ActivityEvent::CommandStarted { .. } => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        outcomes(),
        [
            CommandOutcome::Passed,
            CommandOutcome::Failed { exit: Some(2) }
        ]
    );
    append(&file, more);
    assert_eq!(outcomes(), [CommandOutcome::Interrupted]);
}

#[test]
fn codex_named_hooks_and_process_beat_an_earlier_status_without_restarting_the_watch() {
    use crate::hooks::{hook_line_for, send_line_and_wait};
    let fx = fixture();
    let home = fx.dir.path();
    let socket = home.join("hook.sock");
    let id = "bbbb0002-bbbb-4bbb-8bbb-000000000002";
    let dated = home.join("sessions/2026/12/19");
    fs::create_dir_all(&dated).unwrap();
    let file = dated.join(format!("rollout-2026-12-19T10-00-00-{id}.jsonl"));
    let sample = include_str!(
        "../fixtures/parity/codex/sessions/2026/12/19/rollout-2026-12-19T10-00-00-bbbb0002-bbbb-4bbb-8bbb-000000000002.jsonl"
    );
    fs::write(&file, sample).unwrap();
    fs::write(
        home.join("session_index.jsonl"),
        include_bytes!("../fixtures/parity/codex/session_index.jsonl"),
    )
    .unwrap();
    let mut h = start_adapters(
        vec![
            Arc::new(fx.adapter()),
            Arc::new(CodexAdapter::new(Some(home.into()))),
            Arc::new(GenericAdapter::new()),
        ],
        &MemStore::default(),
        Some(socket.clone()),
        Box::new(procs("codex")),
        SHORT,
    );
    for terminal in [t(1), t(2)] {
        h.send(AgentCmd::TerminalStarted {
            terminal,
            cwd: None,
            profile_adapter: None,
        });
        h.send(AgentCmd::StatusApp {
            terminal,
            app: "claude-code".into(),
        });
        h.barrier();
    }
    send_line_and_wait(&socket, &hook_line_for("codex", 1, id));
    let codex = |ev: &AgentEvent| matches!(ev,AgentEvent::Detected{adapter,..} if adapter.as_str()=="codex");
    let seen = h.barrier();
    assert!(seen.iter().any(codex), "{seen:?}");
    assert!(!seen.iter().any(is_activity), "{seen:?}");

    let terminal = t(2);
    h.send(AgentCmd::Foreground {
        terminal,
        pid: Some(std::process::id()),
        shell: false,
    });
    h.send(AgentCmd::TerminalTitle {
        terminal,
        title: "parity sample | project".into(),
    });
    let seen = h.barrier();
    assert!(seen.iter().any(codex), "{seen:?}");
    assert!(seen.iter().any(is_activity), "{seen:?}");
    send_line_and_wait(&socket, &hook_line_for("codex", 2, id));
    send_line_and_wait(&socket, &hook_line_for("claude-code", 2, "other"));
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");
}

#[test]
fn launch_preserves_prompt_and_existing_hooks() {
    use witty_agents::AgentService;
    use witty_core::{AgentAdapter, AgentIntegration, LaunchRequest};

    let dir = tempfile::tempdir().unwrap();
    let (host, adapter) = crate::consent::codex_host(dir.path(), &MemStore::default());
    let path = dir.path().join("hooks.json");
    let user = include_bytes!("../fixtures/parity/codex/hooks.json");
    let installed = adapter.apply_integration(Some(user)).unwrap();
    fs::write(&path, &installed).unwrap();

    let request = LaunchRequest {
        terminal: t(1),
        argv: vec![
            "codex".into(),
            "-c".into(),
            r#"hooks.PreToolUse=[{matcher="Bash",hooks=[{type="command",command="user-check"}]}]"#
                .into(),
            r#"Explain "two words" and don't change files"#.into(),
        ],
    };
    // The router only appends arguments and environment from a returned plan.
    // A second -c could replace user-check or duplicate the global handler.
    assert_eq!(host.service.launch_plan(&adapter.id(), &request), None);
    assert_eq!(fs::read(path).unwrap(), installed);
    let global: serde_json::Value = serde_json::from_slice(&installed).unwrap();
    for (event, groups) in global["hooks"].as_object().unwrap() {
        let count = groups
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group["hooks"].as_array().unwrap())
            .filter(|hook| hook["command"].as_str().unwrap().contains("hook codex"))
            .count();
        assert_eq!(count, 1, "{event}");
    }
}
