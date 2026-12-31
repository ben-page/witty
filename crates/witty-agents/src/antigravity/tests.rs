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
    AgentInput::Hook {
        json,
        own_process: false,
    }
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

use serde_json::{Value, json};
use witty_core::{ActivityEvent, CommandOutcome};

fn sample(n: usize) -> Value {
    serde_json::from_str(
        include_str!("../../tests/fixtures/parity/agy/hooks.jsonl")
            .lines()
            .nth(n)
            .unwrap(),
    )
    .unwrap()
}

fn hook(v: &Value) -> AgentInput {
    let json = adapter()
        .integration()
        .unwrap()
        .reduce_hook(v.to_string().as_bytes())
        .unwrap();
    AgentInput::Hook {
        json,
        own_process: false,
    }
}

#[test]
fn foreign_child_is_ignored() {
    let mut m = locked();
    assert_eq!(m.handle(hook(&sample(6))), []);
    assert_eq!(m.handle(hook(&sample(7))), []);
    let mut foreign = sample(1);
    foreign["conversationId"] = json!(B);
    foreign["rootConversationId"] = json!(B);
    assert_eq!(m.handle(hook(&foreign)), []);
    assert_eq!(m.handle(hook(&sample(1))).len(), 1);
}

#[test]
fn duplicate_finish_is_idempotent() {
    let mut m = locked();
    assert_eq!(m.handle(hook(&sample(1))).len(), 1);
    assert_eq!(m.handle(hook(&sample(1))), []);
    let out = m.handle(hook(&sample(2)));
    assert!(
        matches!(&out[..],[AgentOutput::Activity(ActivityEvent::CommandFinished{outcome:CommandOutcome::Passed,output,..})] if output.contains("/work/project"))
    );
    assert_eq!(m.handle(hook(&sample(2))), []);
    assert_eq!(m.handle(hook(&sample(1))), []);
}

#[test]
fn late_finish_cannot_cross_sessions() {
    let (mut m, _) = adapter().monitor(context(Detection::ByHook, None));
    m.handle(start(A));
    assert_eq!(m.handle(hook(&sample(1))).len(), 1);
    m.handle(start(B));
    let changed = |n| {
        let mut v = sample(n);
        v["conversationId"] = json!(B);
        v["rootConversationId"] = json!(B);
        hook(&v)
    };
    assert_eq!(m.handle(changed(1)).len(), 1);
    assert_eq!(m.handle(hook(&sample(2))), []);
    assert_eq!(m.handle(changed(2)).len(), 1);
}

#[test]
fn malformed_result_cannot_report_success() {
    for (result, error) in [
        ("noise\nCommand exited with code 0.", ""),
        ("Command exited with code 0.extra", ""),
        ("Command exited with code 0.", "failed"),
        ("", ""),
    ] {
        let mut m = locked();
        m.handle(hook(&sample(1)));
        let mut post = sample(2);
        post["result"] = json!(result);
        post["error"] = json!(error);
        assert!(matches!(
            &m.handle(hook(&post))[..],
            [AgentOutput::Activity(ActivityEvent::CommandFinished {
                outcome: CommandOutcome::Failed { exit: None },
                ..
            })]
        ));
    }
}

#[test]
fn a_stop_waits_for_background_commands_and_closes_missing_posts() {
    let mut m = locked();
    m.handle(hook(&sample(1)));
    let mut stop = sample(8);
    stop["fullyIdle"] = json!(false);
    assert_eq!(m.handle(hook(&stop)), []);
    stop["fullyIdle"] = json!(true);
    assert!(matches!(
        &m.handle(hook(&stop))[..],
        [AgentOutput::Activity(ActivityEvent::CommandFinished {
            outcome: CommandOutcome::Interrupted,
            ..
        })]
    ));
    assert_eq!(m.handle(hook(&sample(2))), []);
}

#[test]
fn tool_hooks_are_bounded_and_exclude_other_tools() {
    let mut v = sample(1);
    v["toolCall"]["args"]["CommandLine"] = json!("\0".repeat(100_000));
    v["lastUserInput"] = json!("discard me");
    let AgentInput::Hook { json, .. } = hook(&v) else {
        unreachable!()
    };
    assert!(json.len() < crate::HOOK_LINE_MAX - 256);
    assert!(!String::from_utf8_lossy(&json).contains("discard me"));
    let rejected = |v: &Value| {
        adapter()
            .integration()
            .unwrap()
            .reduce_hook(v.to_string().as_bytes())
            .is_none()
    };
    v["toolCall"]["name"] = json!("edit_file");
    assert!(rejected(&v));
    v["toolCall"]["name"] = json!("run_command");
    v["toolCall"]["id"] = json!("a".repeat(129));
    assert!(rejected(&v));
}

#[test]
fn a_user_command_printing_the_marker_is_left_alone() {
    let a = AntigravityAdapter::new(
        Some("/gemini".into()),
        vec!["/opt/witty-server".into(), "hook".into()],
    );
    let current = json!({"witty":{"Stop":[{"command":"echo 'witty-server hook'"}]}});
    let next = a
        .apply_integration(Some(current.to_string().as_bytes()))
        .unwrap();
    let result: Value = serde_json::from_slice(&next).unwrap();
    assert_eq!(result["witty"]["Stop"][0], current["witty"]["Stop"][0]);
}

#[test]
fn a_session_start_can_precede_the_first_foreground_poll() {
    for initial in [None, Some(process("sh", &[]))] {
        for detection in [Detection::ByHook, Detection::ByProfile] {
            let (mut m, _) = adapter().monitor(context(detection, initial.clone()));
            assert_eq!(m.handle(start(A)), [session(A)]);
            assert_eq!(
                m.handle(AgentInput::Foreground(Some(process("agy", &[])))),
                []
            );
            assert_eq!(m.handle(hook(&sample(1))).len(), 1);
            let mut reused = process("agy", &[]);
            reused.start_ticks += 1;
            assert_eq!(
                m.handle(AgentInput::Foreground(Some(reused))),
                [AgentOutput::ActivityReset, AgentOutput::SessionCleared]
            );
        }
    }
}

#[test]
fn hooks_do_not_override_excluded_cli_modes() {
    let mut p = process("agy", &[]);
    p.argv.push("--print".into());
    let cx = DetectContext {
        foreground: Some(p.clone()),
        hook_seen: true,
        ..Default::default()
    };
    assert_eq!(adapter().detect(&cx), Detection::No);
    let (mut m, _) = adapter().monitor(context(Detection::ByProfile, Some(process("agy", &[]))));
    assert_eq!(m.handle(start(A)), [session(A)]);
    assert_eq!(
        m.handle(AgentInput::Foreground(Some(p))),
        [AgentOutput::ActivityReset, AgentOutput::SessionCleared]
    );
    assert_eq!(m.handle(start(B)), []);
    assert_eq!(m.handle(hook(&sample(1))), []);
}
