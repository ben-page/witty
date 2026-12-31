use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use witty_agents::{AgentCmd, CodexAdapter, GenericAdapter};
use witty_core::{ActivityEvent, AgentEvent, CommandOutcome, ForegroundProcess, TerminalId};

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
    use crate::hooks::{hook_line_by, hook_line_for, send_line_and_wait};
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
    let processes = procs("codex");
    // A Codex with an option that Witty does not know.
    let newer = ForegroundProcess {
        argv: vec!["codex".into(), "--newer".into()],
        ..process(42, "codex")
    };
    processes.put(newer);
    let mut h = start_adapters(
        vec![
            Arc::new(fx.adapter()),
            Arc::new(CodexAdapter::new(Some(home.into()))),
            Arc::new(GenericAdapter::new()),
        ],
        &MemStore::default(),
        Some(socket.clone()),
        Box::new(processes),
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
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(42),
        shell: false,
    });
    h.barrier();
    send_line_and_wait(&socket, &hook_line_by(42, "codex", 1, id));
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

const FIRST: &str = "bbbb0001-bbbb-4bbb-8bbb-000000000001";
const SECOND: &str = "bbbb0002-bbbb-4bbb-8bbb-000000000002";
/// The process of the server that the Codex terminals share.
const SERVER: u32 = 99;

/// Terminals 1 and 2 with Codex processes 41 and 42 in front, and the hook socket. The index names `FIRST` "First" and
/// `SECOND` "Second".
fn two_terminals(dir: &tempfile::TempDir) -> (Host, PathBuf) {
    let index = format!(
        "{{\"id\":\"{FIRST}\",\"thread_name\":\"First\"}}\n{{\"id\":\"{SECOND}\",\"thread_name\":\"Second\"}}\n"
    );
    fs::write(dir.path().join("session_index.jsonl"), index).unwrap();
    let processes = procs("bash");
    for pid in [41, 42, SERVER] {
        processes.put(process(pid, "codex"));
    }
    let socket = dir.path().join("hook.sock");
    let mut h = start_adapters(
        vec![
            Arc::new(CodexAdapter::new(Some(dir.path().into()))),
            Arc::new(GenericAdapter::new()),
        ],
        &MemStore::default(),
        Some(socket.clone()),
        Box::new(processes),
        SHORT,
    );
    for (terminal, pid) in [(t(1), 41), (t(2), 42)] {
        h.send(AgentCmd::TerminalStarted {
            terminal,
            cwd: None,
            profile_adapter: None,
        });
        h.send(AgentCmd::Foreground {
            terminal,
            pid: Some(pid),
            shell: false,
        });
    }
    h.barrier();
    (h, socket)
}

/// What `seen` says of sessions: the terminal, and the session it has now.
fn sessions(seen: &[AgentEvent]) -> Vec<(TerminalId, Option<&str>)> {
    seen.iter()
        .filter_map(|e| match e {
            AgentEvent::Session { terminal, session } => Some((*terminal, Some(session.as_str()))),
            AgentEvent::SessionCleared { terminal } => Some((*terminal, None)),
            _ => None,
        })
        .collect()
}

fn show(h: &mut Host, terminal: TerminalId, title: &str) -> Vec<AgentEvent> {
    h.send(AgentCmd::TerminalTitle {
        terminal,
        title: format!("{title} | project"),
    });
    h.barrier()
}

/// Terminal 1 started the server, so every hook names it.
#[test]
fn a_thread_that_starts_in_another_terminal_is_not_the_servers_starters() {
    use crate::hooks::{hook_line_by, hook_line_for, send_line_and_wait};
    let dir = tempfile::tempdir().unwrap();
    let (mut h, socket) = two_terminals(&dir);
    for line in [
        hook_line_by(SERVER, "codex", 1, SECOND),
        hook_line_by(42, "codex", 1, SECOND),
        hook_line_for("codex", 1, SECOND),
    ] {
        send_line_and_wait(&socket, &line);
        assert_eq!(sessions(&h.barrier()), [], "{line}");
    }
    let seen = show(&mut h, t(2), "Second");
    assert_eq!(sessions(&seen), [(t(2), Some(SECOND))]);
    let seen = show(&mut h, t(1), "First");
    assert_eq!(sessions(&seen), [(t(1), Some(FIRST))]);
}

#[test]
fn a_codex_that_runs_its_own_hooks_gives_its_terminal_the_session() {
    use crate::hooks::{hook_line_by, send_line_and_wait};
    let dir = tempfile::tempdir().unwrap();
    let (mut h, socket) = two_terminals(&dir);
    send_line_and_wait(&socket, &hook_line_by(41, "codex", 1, FIRST));
    assert_eq!(sessions(&h.barrier()), [(t(1), Some(FIRST))]);
}

/// Whichever comes first, a session that a title gives is not also another terminal's by its hook.
#[test]
fn a_title_takes_the_session_that_another_terminal_has_from_a_hook() {
    use crate::hooks::{hook_line_by, send_line_and_wait};
    let dir = tempfile::tempdir().unwrap();
    let (mut h, socket) = two_terminals(&dir);
    let start = hook_line_by(41, "codex", 1, SECOND);
    send_line_and_wait(&socket, &start);
    h.barrier();
    let seen = show(&mut h, t(2), "Second");
    assert_eq!(sessions(&seen), [(t(2), Some(SECOND)), (t(1), None)]);
    send_line_and_wait(&socket, &start);
    let seen = h.barrier();
    assert_eq!(sessions(&seen), [(t(1), Some(SECOND)), (t(1), None)]);
    // Two that show the same thread both have it.
    let seen = show(&mut h, t(1), "Second");
    assert_eq!(sessions(&seen), [(t(1), Some(SECOND))]);
}

/// The shell of the terminal that started the server is in front again, and the server runs on.
#[test]
fn a_hook_of_the_shared_server_makes_no_agent_of_a_shell() {
    use crate::hooks::{hook_line_by, send_line_and_wait};
    let dir = tempfile::tempdir().unwrap();
    let (mut h, socket) = two_terminals(&dir);
    h.send(AgentCmd::TerminalStarted {
        terminal: t(3),
        cwd: None,
        profile_adapter: None,
    });
    h.send(AgentCmd::Foreground {
        terminal: t(3),
        pid: Some(std::process::id()),
        shell: true,
    });
    h.barrier();
    send_line_and_wait(&socket, &hook_line_by(SERVER, "codex", 3, SECOND));
    let seen = h.barrier();
    let detected = |e: &AgentEvent| matches!(e, AgentEvent::Detected { .. });
    assert!(!seen.iter().any(detected), "{seen:?}");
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
