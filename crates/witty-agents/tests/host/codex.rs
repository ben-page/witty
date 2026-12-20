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
