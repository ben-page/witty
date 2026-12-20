use super::*;
use witty_core::{SavedAgent, SavedTerminal, TerminalId};

const A: &str = "01234567-89ab-7def-8012-3456789abcde";
const B: &str = "01234567-89ab-7def-8012-3456789abcdf";
const INDEX: &str = "/home/test/.codex/session_index.jsonl";

fn process() -> ForegroundProcess {
    ForegroundProcess {
        name: "codex".into(),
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
fn codex_resume_tracks_the_named_thread_even_with_other_threads_in_the_same_folder() {
    let a = adapter();
    let (mut m, _) = a.monitor(context());
    assert_eq!(
        m.handle(append(&(row(A, "First") + &row(B, "Second")))),
        [] as [AgentOutput; 0]
    );
    assert_eq!(m.handle(title("⠙ First | project")), [session(A)]);
    assert_eq!(
        m.handle(title("[ . ] Action Required | First | project")),
        [] as [AgentOutput; 0]
    );
    assert_eq!(m.handle(title("Second | project")), [session(B)]);
    assert_eq!(m.handle(title("project")), [AgentOutput::SessionCleared]);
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
        Some(format!("codex resume {B}"))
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
    assert_eq!(m.handle(append(&r[21..])), [session(A)]);
    assert_eq!(
        m.handle(append(&row(B, "Fix"))),
        [AgentOutput::SessionCleared]
    );
    assert_eq!(m.handle(append(&row(A, "Renamed"))), [session(B)]);
    assert_eq!(
        m.handle(AgentInput::FileReset { path: INDEX.into() }),
        [AgentOutput::SessionCleared]
    );
    assert_eq!(
        m.handle(append(&row("--last", "Fix"))),
        [] as [AgentOutput; 0]
    );
}
