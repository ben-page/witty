use super::*;
use witty_core::{SavedAgent, SavedTerminal, TerminalId};

const A: &str = "01234567-89ab-7def-8012-3456789abcde";
const B: &str = "01234567-89ab-7def-8012-3456789abcdf";
const INDEX: &str = "/home/test/.codex/session_index.jsonl";

fn process() -> ForegroundProcess {
    ForegroundProcess {
        name: "codex".into(),
        argv: vec!["codex".into()],
        ..Default::default()
    }
}

fn adapter() -> CodexAdapter {
    CodexAdapter::new(Some("/home/test/.codex".into()))
}

fn context() -> MonitorContext {
    MonitorContext {
        terminal: TerminalId::from(1),
        cwd: Some("/work/project".into()),
        detection: Detection::ByProcess,
        foreground: Some(process()),
    }
}

fn row(id: &str, name: &str) -> String {
    format!("{{\"id\":\"{id}\",\"thread_name\":\"{name}\"}}\n")
}

fn append(text: &str) -> AgentInput {
    AgentInput::FileAppended {
        path: INDEX.into(),
        bytes: text.as_bytes().to_vec(),
    }
}

fn title(text: &str) -> AgentInput {
    AgentInput::TerminalTitle(text.into())
}

fn session(id: &str) -> AgentOutput {
    AgentOutput::Session(AgentSessionId::new(id).unwrap())
}

#[test]
fn launch_command_is_codex() {
    assert_eq!(adapter().launch_command(), Some(vec!["codex".into()]));
}

#[test]
fn codex_adapter_conforms_and_recognises_the_local_cli() {
    let a = adapter();
    let cx = DetectContext {
        foreground: Some(process()),
        ..Default::default()
    };
    witty_core::conformance::adapter_conformance(&a, std::slice::from_ref(&cx));
    assert_eq!(a.detect(&cx), Detection::ByProcess);
    let outputs = witty_core::conformance::monitor_conformance(
        &a,
        context(),
        [title("First | project")],
        &[(INDEX, row(A, "First").as_bytes())],
    );
    assert!(outputs.contains(&session(A)));
}

#[test]
fn codex_only_watches_its_own_local_index() {
    let a = adapter();
    assert_eq!(
        a.monitor(context()).1,
        [AgentOutput::Watch { path: INDEX.into() }]
    );
    let mut cx = context();
    cx.foreground = Some(ForegroundProcess {
        env: vec![("CODEX_HOME".into(), "/else".into())],
        ..process()
    });
    assert_eq!(a.monitor(cx.clone()).1, [] as [AgentOutput; 0]);
    cx.foreground = None;
    cx.detection = Detection::ByStatusApp;
    let (mut m, first) = a.monitor(cx);
    assert_eq!(first, [] as [AgentOutput; 0]);
    assert_eq!(m.handle(title("First | project")), [] as [AgentOutput; 0]);
    assert_eq!(m.handle(append(&row(A, "First"))), [] as [AgentOutput; 0]);
}

#[test]
fn remote_and_helper_argv_never_grant_reads() {
    let a = adapter();
    let launcher = "/opt/node_modules/@openai/codex/bin/codex.js";
    for (name, exe, argv) in [
        (
            "codex",
            None,
            vec!["codex", "--model", "local", "--remote", "example"],
        ),
        ("codex", None, vec!["codex", "resume", "--remote=example"]),
        (
            "codex",
            None,
            vec!["codex", "-mexample", "--remote=example"],
        ),
        ("codex", None, vec!["codex", "fork", "--cloud"]),
        ("codex", None, vec!["codex", "--cloud"]),
        ("codex", None, vec!["codex", "cloud"]),
        ("codex", None, vec!["codex", "--search", "exec"]),
        ("codex", None, vec!["codex", "-m", "local", "e"]),
        ("codex", None, vec!["codex", "--config=x=1", "app-server"]),
        ("codex", None, vec!["codex", "--image=a.png", "exec"]),
        ("codex", None, vec!["codex", "-ia.png", "exec"]),
        (
            "codex",
            None,
            vec!["codex", "--image", "a.png", "b.png", "--search", "exec"],
        ),
        ("codex", None, vec!["codex", "--search", "remote-control"]),
        (
            "codex",
            None,
            vec!["codex", "--no-alt-screen", "mcp-server"],
        ),
        ("codex", None, vec!["codex", "-h"]),
        (
            "node",
            Some("/opt/bin/node"),
            vec!["node", launcher, "--search", "--remote", "example"],
        ),
        (
            "node",
            Some("/opt/bin/node"),
            vec!["node", "/opt/other.js", launcher],
        ),
        ("node", Some("/opt/bin/node"), vec!["node", "/opt/codex.js"]),
        ("node", Some("/opt/bin/node"), vec!["node", "-e", launcher]),
        (
            "node",
            Some("/opt/bin/node"),
            vec!["node", "--eval=0;//node_modules/@openai/codex/bin/codex.js"],
        ),
        (
            "node",
            Some("/opt/bin/node"),
            vec!["node", "-r", launcher, "/opt/other.js"],
        ),
        ("codex", Some("/opt/bin/bash"), vec!["codex"]),
        ("other", None, vec!["codex"]),
        ("codex", None, vec![]),
    ] {
        let process = ForegroundProcess {
            name: name.into(),
            exe: exe.map(str::to_owned),
            argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
            ..ForegroundProcess::default()
        };
        let detect = DetectContext {
            foreground: Some(process.clone()),
            ..DetectContext::default()
        };
        assert_eq!(a.detect(&detect), Detection::No, "{process:?}");
        let (_, outputs) = a.monitor(MonitorContext {
            foreground: Some(process),
            detection: Detection::ByProfile,
            ..context()
        });
        assert!(outputs.is_empty(), "{argv:?}: {outputs:?}");
    }
}

#[test]
fn codex_uses_executable_and_script_position_and_skips_option_values() {
    let a = adapter();
    let launcher = "/opt/node_modules/@openai/codex/bin/codex.js";
    for (name, exe, argv) in [
        ("alias", Some("/opt/bin/codex"), vec!["alias"]),
        ("codex", None, vec!["codex", "--model", "exec"]),
        ("codex", None, vec!["codex", "-mapp-server"]),
        ("codex", None, vec!["codex", "--model=--remote", "resume"]),
        ("codex", None, vec!["codex", "--", "--remote"]),
        ("codex", None, vec!["codex", "resume", "exec"]),
        (
            "node",
            Some("/opt/bin/node"),
            vec!["node", launcher, "resume", "--last"],
        ),
        (
            "node",
            Some("/opt/bin/node"),
            vec!["node", "--no-warnings", "--", launcher],
        ),
    ] {
        let process = ForegroundProcess {
            name: name.into(),
            exe: exe.map(str::to_owned),
            argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
            ..ForegroundProcess::default()
        };
        let detect = DetectContext {
            foreground: Some(process.clone()),
            ..DetectContext::default()
        };
        assert_eq!(a.detect(&detect), Detection::ByProcess, "{process:?}");
        let (_, outputs) = a.monitor(MonitorContext {
            foreground: Some(process),
            ..context()
        });
        assert_eq!(
            outputs,
            [AgentOutput::Watch { path: INDEX.into() }],
            "{argv:?}"
        );
    }
}

#[test]
fn status_only_never_follows_files() {
    let a = adapter();
    let mut detect = DetectContext {
        status_app: Some("codex".into()),
        ..DetectContext::default()
    };
    assert_eq!(a.detect(&detect), Detection::ByStatusApp);
    detect.status_app = Some("other".into());
    assert_eq!(a.detect(&detect), Detection::No);
    let (mut m, mut outputs) = a.monitor(MonitorContext {
        detection: Detection::ByStatusApp,
        ..context()
    });
    outputs.extend(m.handle(title("First | project")));
    outputs.extend(m.handle(append(&row(A, "First"))));
    outputs.extend(m.handle(AgentInput::Foreground(Some(process()))));
    assert!(
        outputs.iter().all(|output| !matches!(
            output,
            AgentOutput::Read { .. }
                | AgentOutput::Find { .. }
                | AgentOutput::FindNested { .. }
                | AgentOutput::Watch { .. }
        )),
        "{outputs:?}"
    );
}

#[test]
fn codex_rejects_argv_samples_that_may_be_truncated() {
    let program = "codex".to_owned();
    let mut many = vec!["--search".to_owned(); 256];
    many[0].clone_from(&program);
    let long = vec![program.clone(), "x".repeat(64 * 1024 - program.len() - 2)];
    let a = adapter();
    for argv in [many, long] {
        let p = ForegroundProcess { argv, ..process() };
        assert_eq!(
            a.detect(&DetectContext {
                foreground: Some(p.clone()),
                ..DetectContext::default()
            }),
            Detection::No
        );
        assert_eq!(
            a.monitor(MonitorContext {
                foreground: Some(p),
                ..context()
            })
            .1,
            [] as [AgentOutput; 0]
        );
    }
}

#[test]
fn codex_with_no_valid_home_has_no_file_roots() {
    for home in [
        None,
        Some("relative/home"),
        Some("/../home"),
        Some("/bad\0home"),
    ] {
        let a = CodexAdapter::new(home.map(PathBuf::from));
        assert!(a.file_roots().is_empty(), "{home:?}");
        assert!(a.monitor(context()).1.is_empty(), "{home:?}");
    }
}

#[test]
fn codex_resume_tracks_the_named_thread_even_with_other_threads_in_the_same_folder() {
    let a = adapter();
    let (mut m, _) = a.monitor(context());
    assert_eq!(
        m.handle(append(&(row(A, "First") + &row(B, "Second")))),
        [] as [AgentOutput; 0]
    );
    assert_eq!(m.handle(title("⠙ First | project")), resolved(A, "First"));
    assert_eq!(
        m.handle(title("[ . ] Action Required | First | project")),
        [] as [AgentOutput; 0]
    );
    assert_eq!(
        m.handle(title("Second | project")),
        [
            vec![AgentOutput::ActivityReset],
            resolved(B, "Second").to_vec()
        ]
        .concat()
    );
    assert_eq!(m.handle(title("project")), cleared());
    let saved = SavedTerminal {
        agent: Some(SavedAgent {
            adapter: a.id(),
            session: Some(AgentSessionId::new(B).unwrap()),
        }),
        running: Some("codex".into()),
        ..Default::default()
    };
    assert_eq!(
        saved.held_command(&|_, id| a.resume_command(id)),
        Some(format!(
            "/usr/bin/env TERM_PROGRAM=witty+kitty codex resume {B}"
        ))
    );
    for bad in [
        "--last",
        "invalid",
        "01234567-89ab-7def-8012-3456789abcd;",
        "0123456789ab7def80123456789abcde",
    ] {
        assert_eq!(a.resume_command(&AgentSessionId::new(bad).unwrap()), None);
    }
}

#[test]
fn codex_follows_late_names_and_drops_ambiguous_or_replaced_matches() {
    let (mut m, _) = adapter().monitor(context());
    assert_eq!(m.handle(title("Fix | project")), [] as [AgentOutput; 0]);
    let r = row(A, "Fix");
    assert_eq!(m.handle(append(&r[..21])), [] as [AgentOutput; 0]);
    assert_eq!(m.handle(append(&r[21..])), resolved(A, "Fix"));
    assert_eq!(m.handle(append(&row(B, "Fix"))), cleared());
    assert_eq!(m.handle(append(&row(A, "Renamed"))), resolved(B, "Fix"));
    assert_eq!(
        m.handle(AgentInput::FileReset { path: INDEX.into() }),
        cleared()
    );
    assert_eq!(
        m.handle(append(&row("--last", "Fix"))),
        [] as [AgentOutput; 0]
    );
}

fn resolved(id: &str, name: &str) -> [AgentOutput; 3] {
    [
        session(id),
        AgentOutput::Title(name.into()),
        AgentOutput::FindNested {
            root: ROOT.into(),
            depth: 3,
            suffix: format!("-{id}.jsonl"),
        },
    ]
}

fn cleared() -> [AgentOutput; 3] {
    [
        AgentOutput::ActivityReset,
        AgentOutput::SessionCleared,
        AgentOutput::Title(String::new()),
    ]
}

const ROOT: &str = "/home/test/.codex/sessions";

fn rollout_path(id: &str) -> String {
    format!("{ROOT}/2026/12/19/rollout-2026-12-19T10-00-00-{id}.jsonl")
}

fn found(id: &str, paths: Vec<String>) -> AgentInput {
    AgentInput::FoundNested {
        root: ROOT.into(),
        depth: 3,
        suffix: format!("-{id}.jsonl"),
        paths,
    }
}

#[test]
fn rename_invalidates_pending_rollout() {
    let (mut m, _) = adapter().monitor(context());
    m.handle(append(&(row(A, "First") + &row(B, "Second"))));
    assert_eq!(m.handle(title("First | project")), resolved(A, "First"));
    assert_eq!(m.handle(append(&row(A, "Renamed"))), cleared());
    assert_eq!(m.handle(title("Second | project")), resolved(B, "Second"));
    assert_eq!(
        m.handle(found(A, vec![rollout_path(A)])),
        [] as [AgentOutput; 0]
    );
    assert_eq!(
        m.handle(title("⠋ Second | project")),
        [] as [AgentOutput; 0]
    );

    let path = rollout_path(B);
    let reply = found(B, vec![path.clone()]);
    assert_eq!(
        m.handle(reply.clone()),
        [AgentOutput::Watch { path: path.clone() }]
    );
    assert_eq!(m.handle(reply), [] as [AgentOutput; 0]);
    assert_eq!(
        m.handle(AgentInput::FileReset { path: path.clone() }),
        [AgentOutput::ActivityReset]
    );
    let mut expected = vec![AgentOutput::Unwatch { path: path.clone() }];
    expected.extend(cleared());
    assert_eq!(m.handle(append(&row(A, "Second"))), expected);
    assert_eq!(
        m.handle(AgentInput::FileReset { path }),
        [] as [AgentOutput; 0]
    );
}

#[test]
fn only_a_unique_dated_rollout_can_be_watched() {
    let path = rollout_path(A);
    let wrong = path.replace("rollout-", "other-");
    for paths in [
        vec![],
        vec![wrong.clone()],
        vec![path.replace("/19/", "/../")],
        vec![path.replace("T10-", "T99-")],
        vec![path.replace(ROOT, "/other")],
        vec![path.replace("/19/", "/")],
        vec![rollout_path(B)],
        vec![path.clone(), path.replace("T10-", "T11-")],
    ] {
        let (mut m, _) = adapter().monitor(context());
        m.handle(append(&row(A, "First")));
        m.handle(title("First | project"));
        assert!(m.handle(found(A, paths.clone())).is_empty(), "{paths:?}");
        assert_eq!(
            m.handle(found(A, vec![path.clone()])),
            [] as [AgentOutput; 0]
        );
    }
    let (mut m, _) = adapter().monitor(context());
    m.handle(append(&row(A, "First")));
    m.handle(title("First | project"));
    for (root, depth) in [(ROOT, 2), ("/other", 3)] {
        assert_eq!(
            m.handle(AgentInput::FoundNested {
                root: root.into(),
                depth,
                suffix: format!("-{A}.jsonl"),
                paths: vec![path.clone()]
            }),
            [] as [AgentOutput; 0]
        );
    }
    assert_eq!(
        m.handle(found(A, vec![path.clone(), wrong])),
        [AgentOutput::Watch { path }]
    );
}

#[test]
fn ambiguous_name_clears_session() {
    let (mut m, _) = adapter().monitor(context());
    m.handle(title("Same | project"));
    assert_eq!(m.handle(append(&row(A, "Same"))), resolved(A, "Same"));
    assert_eq!(m.handle(append(&row(B, "Same"))), cleared());
    assert_eq!(m.handle(append(&row(B, "Same"))), [] as [AgentOutput; 0]);
    assert_eq!(m.handle(append(&row(B, "Other"))), resolved(A, "Same"));
}

#[test]
fn renamed_thread_republishes_its_title_and_rejects_shortened_names() {
    let (mut m, _) = adapter().monitor(context());
    m.handle(append(&row(A, "First")));
    assert_eq!(m.handle(title("First | project")), resolved(A, "First"));
    assert_eq!(m.handle(title("Renamed | project")), cleared());
    assert_eq!(m.handle(append(&row(A, "Renamed"))), resolved(A, "Renamed"));
    m.handle(append(&row(B, "Renam...")));
    assert_eq!(m.handle(title("Renam... | project")), cleared());
}

#[test]
fn oversized_index_stays_unresolved_until_reset() {
    let (mut m, _) = adapter().monitor(context());
    m.handle(title("First | project"));
    assert_eq!(m.handle(append(&row(A, "First"))), resolved(A, "First"));
    assert_eq!(
        m.handle(AgentInput::FileAppended {
            path: INDEX.into(),
            bytes: vec![b' '; 4 * 1024 * 1024],
        }),
        cleared()
    );
    assert_eq!(m.handle(append(&row(A, "First"))), [] as [AgentOutput; 0]);
    m.handle(AgentInput::FileReset { path: INDEX.into() });
    assert_eq!(m.handle(append(&row(A, "First"))), resolved(A, "First"));
}

/// A hook that this terminal's own Codex ran.
fn hook(id: &str, name: &str, key: usize) -> AgentInput {
    hook_of(true, id, name, key)
}

/// One that ran elsewhere, or nobody knows where.
fn hook_elsewhere(id: &str, name: &str, key: usize) -> AgentInput {
    hook_of(false, id, name, key)
}

fn hook_of(own_process: bool, id: &str, name: &str, key: usize) -> AgentInput {
    AgentInput::Hook {
        own_process,
        json: serde_json::json!({
            "hook_event_name":name, "session_id":id, "turn_id":"turn1",
            "tool_name":"Bash", "tool_use_id":format!("call{key}"),
            "tool_input":{"command":"pwd"}
        })
        .to_string()
        .into_bytes(),
    }
}

/// The server that several terminals share runs the hooks of all their threads with the environment of the terminal that
/// started it.
#[test]
fn a_session_that_starts_elsewhere_is_not_this_terminals() {
    let (mut m, _) = adapter().monitor(context());
    // Before this one has a thread, as with a name that another thread has too.
    assert_eq!(
        m.handle(hook_elsewhere(B, "SessionStart", 0)),
        [] as [AgentOutput; 0]
    );
    m.handle(append(&(row(A, "First") + &row(B, "Second"))));
    assert_eq!(m.handle(title("First | project")), resolved(A, "First"));
    m.handle(found(A, vec![]));
    // After `/new`, whose thread has no name yet.
    assert_eq!(m.handle(title("project")), cleared());
    for (name, key) in [("SessionStart", 0), ("PreToolUse", 1), ("Stop", 1)] {
        let out = m.handle(hook_elsewhere(B, name, key));
        assert_eq!(out, [] as [AgentOutput; 0], "{name}");
    }
    assert_eq!(m.handle(title("Second | project")), resolved(B, "Second"));
}

/// Without the shared server, Codex runs its hooks itself: the terminal knows a new thread before it has a name.
#[test]
fn a_session_that_its_own_process_starts_is_this_terminals() {
    let find = |id| resolved(id, "").into_iter().last().unwrap();
    let (mut m, _) = adapter().monitor(context());
    let start = |id| hook(id, "SessionStart", 0);
    assert_eq!(m.handle(start(A)), [session(A), find(A)]);
    m.handle(found(A, vec![]));
    assert_eq!(m.handle(start(A)), [] as [AgentOutput; 0], "the same again");
    // `/new`, also before the first had a name.
    assert_eq!(
        m.handle(start(B)),
        [AgentOutput::ActivityReset, session(B), find(B)]
    );
    m.handle(found(B, vec![]));
    // The title decides once it names a thread.
    m.handle(append(&row(A, "First")));
    let [reset, ..] = cleared();
    let [named, title_output, find] = resolved(A, "First");
    assert_eq!(
        m.handle(title("First | project")),
        [reset, named, title_output, find]
    );
    assert_eq!(m.handle(start(B)), [] as [AgentOutput; 0]);
}

/// A foreground program that is not a Codex CLI on this machine, or nobody knows what, can serve other terminals.
#[test]
fn only_a_codex_cli_in_front_starts_its_own_session() {
    let server = ForegroundProcess {
        argv: vec!["codex".into(), "app-server".into()],
        ..process()
    };
    for foreground in [Some(server), None] {
        let (mut m, _) = adapter().monitor(MonitorContext {
            detection: Detection::ByHook,
            foreground,
            ..context()
        });
        assert_eq!(m.handle(hook(A, "SessionStart", 0)), [] as [AgentOutput; 0]);
    }
}

#[test]
fn a_hooks_session_gives_way_to_another_terminals() {
    let elsewhere = |id| AgentInput::SessionElsewhere(AgentSessionId::new(id).unwrap());
    let (mut m, _) = adapter().monitor(context());
    m.handle(hook(A, "SessionStart", 0));
    m.handle(found(A, vec![]));
    assert_eq!(m.handle(elsewhere(B)), [] as [AgentOutput; 0]);
    assert_eq!(m.handle(elsewhere(A)), cleared());
    assert_eq!(m.handle(elsewhere(A)), [] as [AgentOutput; 0]);
    // One that the title gave stays: both terminals may show the thread.
    m.handle(append(&row(A, "First")));
    assert_eq!(m.handle(title("First | project")), resolved(A, "First"));
    assert_eq!(m.handle(elsewhere(A)), [] as [AgentOutput; 0]);
}

#[test]
fn codex_confirmation_retries_a_missing_rollout() {
    let (mut m, _) = adapter().monitor(context());
    m.handle(hook(A, "SessionStart", 0));
    m.handle(found(A, vec![]));
    m.handle(append(&row(A, "First")));
    let [_, title_output, find] = resolved(A, "First");
    assert_eq!(m.handle(title("First | project")), [title_output, find]);
    assert_eq!(m.handle(hook(A, "PreToolUse", 1)), [] as [AgentOutput; 0]);
    let path = rollout_path(A);
    assert_eq!(
        m.handle(found(A, vec![path.clone()])),
        [AgentOutput::Watch { path }]
    );
}

#[test]
fn codex_tool_retries_only_empty_results_with_a_bound() {
    for paths in [
        vec![],
        vec![rollout_path(B)],
        vec![rollout_path(A), rollout_path(A)],
    ] {
        let (mut m, _) = adapter().monitor(context());
        m.handle(hook(A, "SessionStart", 0));
        m.handle(found(A, paths.clone()));
        assert_eq!(m.handle(hook(B, "PreToolUse", 0)), [] as [AgentOutput; 0]);
        for n in 0..10 {
            let out = m.handle(hook(A, "PreToolUse", n));
            if paths.is_empty() && n < 2 {
                assert_eq!(out, [resolved(A, "First")[2].clone()]);
            } else {
                assert_eq!(out, [] as [AgentOutput; 0]);
            }
            m.handle(found(A, vec![]));
        }
    }
}
