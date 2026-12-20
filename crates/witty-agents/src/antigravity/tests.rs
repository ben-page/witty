use super::*;
use witty_core::{AgentInput, TerminalId};

const A: &str = "cccc0004-cccc-4ccc-8ccc-000000000004";
const DIR: &str = "/work/gemini/antigravity-cli/presence";

fn adapter() -> AntigravityAdapter {
    AntigravityAdapter::new(Some("/work/gemini".into()), vec![])
}

fn process(name: &str, locks: &[&str]) -> ForegroundProcess {
    ForegroundProcess {
        pid: 42,
        start_ticks: 1,
        name: name.into(),
        argv: vec![name.into()],
        open_files: locks.iter().map(|id| format!("{DIR}/{id}.lock")).collect(),
        ..Default::default()
    }
}

fn context(detection: Detection, foreground: Option<ForegroundProcess>) -> MonitorContext {
    MonitorContext {
        terminal: TerminalId::from(1),
        cwd: None,
        detection,
        foreground,
    }
}

fn detect(p: ForegroundProcess) -> Detection {
    adapter().detect(&DetectContext {
        foreground: Some(p),
        ..Default::default()
    })
}

#[test]
fn print_server_and_unrelated_wrappers_are_excluded() {
    assert_eq!(detect(process("agy", &[])), Detection::ByProcess);
    for flag in [
        "-p",
        "--print=x",
        "--prompt",
        "server",
        "acp",
        "--hub",
        "--remote-agent",
        "models",
    ] {
        let mut p = process("agy", &[A]);
        p.argv.push(flag.into());
        assert_eq!(detect(p), Detection::No, "{flag}");
    }
    let mut p = process("wrapper", &[]);
    p.argv.push("agy".into());
    assert_eq!(detect(p), Detection::No);
}

#[test]
fn deleted_and_reused_locks_are_ignored() {
    let mut p = process("renamed", &[A]);
    assert_eq!(detect(p.clone()), Detection::ByProcess);
    p.open_files[0].push_str(" (deleted)");
    assert_eq!(detect(p.clone()), Detection::No);
    p.start_ticks += 1;
    p.open_files.clear();
    assert_eq!(detect(p), Detection::No);
    assert_eq!(
        detect(process("wrapper", &["bad", &format!("sub/{A}")])),
        Detection::No
    );
}

#[test]
fn remote_status_requests_nothing() {
    let a = adapter();
    assert_eq!(
        a.detect(&DetectContext {
            status_app: Some("other".into()),
            ..Default::default()
        }),
        Detection::No
    );
    assert_eq!(a.file_roots(), [DIR]);
    assert_eq!(a.open_file_dirs(), [DIR]);
    let p = process("agy", &[A]);
    let cx = DetectContext {
        foreground: Some(p.clone()),
        ..Default::default()
    };
    witty_core::conformance::adapter_conformance(&a, &[cx]);
    let outputs = witty_core::conformance::monitor_conformance(
        &a,
        context(Detection::ByStatusApp, Some(p.clone())),
        [AgentInput::Foreground(Some(p))],
        &[],
    );
    assert_eq!(outputs, []);
}

const B: &str = "cccc0005-cccc-4ccc-8ccc-000000000005";

fn start(id: &str) -> AgentInput {
    let raw = serde_json::json!({"hookEventName":"SessionStart", "conversationId":id,
        "rootConversationId":id,"lastUserInput":"unrelated field"});
    let json = adapter()
        .integration()
        .unwrap()
        .reduce_hook(raw.to_string().as_bytes())
        .unwrap();
    assert!(!String::from_utf8_lossy(&json).contains("unrelated field"));
    AgentInput::Hook { json }
}

fn session(id: &str) -> AgentOutput {
    AgentOutput::Session(witty_core::AgentSessionId::new(id).unwrap())
}

fn locked() -> Box<dyn AgentMonitor> {
    let (m, first) = adapter().monitor(context(Detection::ByProcess, Some(process("agy", &[A]))));
    assert_eq!(first, [session(A)]);
    m
}

#[test]
fn conflicting_ids_clear_resume() {
    let mut m = locked();
    assert_eq!(m.handle(start(A)), []);
    assert_eq!(
        m.handle(start(B)),
        [AgentOutput::ActivityReset, AgentOutput::SessionCleared]
    );
    assert_eq!(
        m.handle(AgentInput::Foreground(Some(process("agy", &[A])))),
        []
    );
    assert_eq!(
        m.handle(AgentInput::Foreground(Some(process("agy", &[B])))),
        [session(B)]
    );
}

#[test]
fn second_lock_is_ambiguous() {
    let mut m = locked();
    assert_eq!(
        m.handle(AgentInput::Foreground(Some(process("agy", &[A, B])))),
        [AgentOutput::ActivityReset, AgentOutput::SessionCleared]
    );
    assert_eq!(m.handle(start(B)), []);
    assert_eq!(
        m.handle(AgentInput::Foreground(Some(process("agy", &[B])))),
        [session(B)]
    );
}

#[test]
fn hook_identifies_session_without_open_files() {
    let (mut m, _) = adapter().monitor(context(Detection::ByHook, Some(process("agy", &[]))));
    assert_eq!(m.handle(start(A)), [session(A)]);
    assert_eq!(
        m.handle(AgentInput::Foreground(Some(process("agy", &[])))),
        []
    );
    assert_eq!(m.handle(start(B)), [AgentOutput::ActivityReset, session(B)]);
    let mut next = process("agy", &[]);
    next.start_ticks += 1;
    assert_eq!(
        m.handle(AgentInput::Foreground(Some(next))),
        [AgentOutput::ActivityReset, AgentOutput::SessionCleared]
    );
}

#[test]
fn brief_status_preserves_session_id() {
    let mut m = locked();
    for title in ["renamed", "", B] {
        assert_eq!(m.handle(AgentInput::TerminalTitle(title.into())), []);
    }
    assert_eq!(
        m.handle(AgentInput::Foreground(Some(process("agy", &[B])))),
        [AgentOutput::ActivityReset, session(B)]
    );
    assert_eq!(
        m.handle(AgentInput::Foreground(Some(process("agy", &[])))),
        [AgentOutput::ActivityReset, AgentOutput::SessionCleared]
    );
}

#[test]
fn only_uuid_sessions_resume() {
    let resume = |id| adapter().resume_command(&witty_core::AgentSessionId::new(id).unwrap());
    assert_eq!(resume(A).unwrap(), ["agy", "--conversation", A]);
    for id in [
        "--help",
        "x/y",
        "arbitrary",
        "cccc0004-cccc-4ccc-8ccc-00000000000g",
    ] {
        assert!(resume(id).is_none());
    }
}
