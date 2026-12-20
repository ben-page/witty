use super::*;
use witty_core::TerminalId;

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
