use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Sender, unbounded};
use jetty_agents::{AgentCmd, AgentHost, AgentService, CLAUDE_CODE_ID, GenericAdapter};
use jetty_core::{AdapterId, ConsentChoiceCore, ForegroundProcess, LaunchRequest, ProcessLookup};
use jetty_core::{AgentEvent, AgentSink};

use crate::scripted::*;
use crate::support::*;

#[test]
fn a_panic_in_identity_leaves_the_other_adapters_working() {
    let (a, b) = (
        Scripted::new("no-id").panics_on(Call::Id, 1),
        // A payload that is not a string, and in the name rather than the id.
        Scripted::new("no-name").panics_with(Call::Name, 1, Payload::Other),
    );
    let fx = fixture();
    let mut h = start_adapters(
        vec![
            Arc::new(a),
            Arc::new(b),
            Arc::new(GenericAdapter::new()),
            Arc::new(fx.adapter()),
        ],
        &MemStore::default(),
        None,
        Box::new(procs("claude")),
        SHORT,
    );
    h.claude_in(1);
    let ev = h.expect("Detected", is_detected);
    assert_eq!(
        ev,
        AgentEvent::Detected {
            terminal: t(1),
            adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
            name: "Claude Code".into(),
        }
    );
    // The host is alive and the generic adapter still answers.
    h.barrier();
}

#[test]
fn a_panic_in_the_consent_offer_asks_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let scripted = Scripted::new("s1")
        .offering(&dir.path().join("settings.json"))
        .panics_on(Call::GlobalIntegration, 1);
    let mut h = scripted_host(vec![scripted]);
    h.claude_in(1);
    h.expect("Detected", is_detected);
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");
}

#[test]
fn a_panic_in_integration_asks_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let scripted = Scripted::new("s1")
        .offering(&dir.path().join("settings.json"))
        .panics_on(Call::Integration, 1);
    let mut h = scripted_host(vec![scripted]);
    h.claude_in(1);
    h.expect("Detected", is_detected);
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");
}

/// The second `integration` call is the one the consent answer makes: its panic is a failed Add.
#[test]
fn a_panic_in_integration_while_answering_add_is_a_failed_add() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let scripted = Scripted::new("s1")
        .offering(&path)
        .panics_on(Call::Integration, 2);
    let mut h = scripted_host(vec![scripted]);
    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new("s1").unwrap(),
        choice: ConsentChoiceCore::Add,
    });
    let AgentEvent::Notice(text) = h.expect("a Notice", is_notice) else {
        unreachable!()
    };
    assert!(text.contains("Could not add"), "{text}");
    assert!(!path.exists(), "nothing was written");
    let seen = h.barrier();
    assert!(
        seen.iter().all(|e| !is_notice(e)),
        "one Notice only: {seen:?}"
    );
}

#[test]
fn a_panic_in_integration_present_asks_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let scripted = Scripted::new("s1")
        .offering(&dir.path().join("settings.json"))
        .panics_on(Call::IntegrationPresent, 1);
    let mut h = scripted_host(vec![scripted]);
    h.claude_in(1);
    h.expect("Detected", is_detected);
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");
}

#[test]
fn a_panic_in_apply_is_a_failed_add() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let scripted = Scripted::new("s1")
        .offering(&path)
        .panics_on(Call::ApplyIntegration, 1);
    let mut h = scripted_host(vec![scripted]);
    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new("s1").unwrap(),
        choice: ConsentChoiceCore::Add,
    });
    let AgentEvent::Notice(text) = h.expect("a Notice", is_notice) else {
        unreachable!()
    };
    assert!(text.contains("Could not add"), "{text}");
    assert!(!path.exists(), "nothing was written");
    h.barrier();
}

/// The second `global_integration` call is the one the consent answer makes: its panic leaves
/// a failed Add with its Notice, not a dead host or a silent one.
#[test]
fn a_panic_on_the_second_call_only_does_not_end_the_host() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let scripted = Scripted::new("s1")
        .offering(&path)
        .panics_on(Call::GlobalIntegration, 2);
    let mut h = scripted_host(vec![scripted]);
    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new("s1").unwrap(),
        choice: ConsentChoiceCore::Add,
    });
    let AgentEvent::Notice(text) = h.expect("a Notice", is_notice) else {
        unreachable!()
    };
    assert!(text.contains("Could not add"), "{text}");
    assert!(!path.exists());
    let seen = h.barrier();
    assert!(
        seen.iter().all(|e| !is_notice(e)),
        "one Notice only: {seen:?}"
    );
}

#[test]
fn launch_plan_panic_gives_no_plan() {
    let host = scripted_host(vec![Scripted::new("s1").panics_on(Call::LaunchPlan, 1)]);
    let req = LaunchRequest {
        terminal: t(1),
        argv: vec!["x".into()],
    };
    let id = AdapterId::new("s1").unwrap();
    assert_eq!(host.service.launch_plan(&id, &req), None);
    // Only the first call panicked.
    assert_eq!(
        host.service.launch_plan(&id, &req).map(|p| p.args),
        Some(vec!["--scripted".to_owned()])
    );
}

/// A processes lookup that panics: a call the host does not guard, so the host thread ends.
pub(crate) struct PanicProcs;

impl ProcessLookup for PanicProcs {
    fn foreground(&self, _pid: u32) -> Option<ForegroundProcess> {
        panic!("scripted panic in the process lookup");
    }
}

#[test]
fn a_dead_host_thread_sends_one_notice() {
    let fx = fixture();
    let h = start_adapters(
        vec![Arc::new(GenericAdapter::new()), Arc::new(fx.adapter())],
        &MemStore::default(),
        None,
        Box::new(PanicProcs),
        SHORT,
    );
    h.claude_in(1);
    let AgentEvent::Notice(text) = h.expect("a Notice", is_notice) else {
        unreachable!()
    };
    assert!(text.contains("stopped"), "{text}");
    assert!(text.contains("restarts"), "{text}");
    // Later calls return at once and never panic; no second notice.
    for n in 2..50 {
        h.claude_in(n);
    }
    h.send(AgentCmd::TerminalEnded { terminal: t(1) });
    let plan = h.service.launch_plan(
        &AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        &LaunchRequest {
            terminal: t(1),
            argv: vec!["claude".into()],
        },
    );
    assert!(plan.is_some(), "launch plans do not need the thread");
    let seen = h.collect_for(Duration::from_millis(200));
    assert!(seen.iter().all(|e| !is_notice(e)), "{seen:?}");
}

/// A sink that panics on a notice: the host thread ends; the process lives.
pub(crate) struct PanicOnNotice(pub(crate) Sender<()>);

impl AgentSink for PanicOnNotice {
    fn event(&self, ev: AgentEvent) {
        if is_notice(&ev) {
            let _ = self.0.send(());
            panic!("scripted panic in the sink");
        }
    }
}

#[test]
fn a_sink_that_panics_on_the_notice_does_not_abort_the_process() {
    let (tx, rx) = unbounded();
    let host = AgentHost::start(
        vec![Arc::new(GenericAdapter::new())],
        Box::new(MemStore::default()),
        None,
        Arc::new(PanicOnNotice(tx)),
        Box::new(PanicProcs),
        SHORT,
    )
    .unwrap();
    host.send(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: None,
        profile_adapter: None,
    });
    host.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(std::process::id()),
        shell: false,
    });
    rx.recv_timeout(WAIT).unwrap();
    host.send(AgentCmd::TerminalEnded { terminal: t(1) });
}

#[test]
fn a_healthy_monitor_keeps_streaming_when_another_terminal_adapter_panics() {
    let fx = fixture();
    let scripted = Scripted::new("s1").panics_on(Call::Monitor, 1);
    let ps = procs("claude");
    ps.0.lock().unwrap().insert(
        424_242,
        ForegroundProcess {
            pid: 424_242,
            name: "scripted".into(),
            argv: vec!["scripted".into()],
            start_ticks: 1,
            ..ForegroundProcess::default()
        },
    );
    let mut h = start_adapters(
        vec![
            Arc::new(GenericAdapter::new()),
            Arc::new(scripted),
            Arc::new(fx.adapter()),
        ],
        &MemStore::default(),
        None,
        Box::new(ps),
        SHORT,
    );
    h.claude_in(1);
    h.expect("Detected", is_detected);
    h.expect("Session s-1", |e| session(e, "s-1"));
    h.send(AgentCmd::TerminalStarted {
        terminal: t(2),
        cwd: None,
        profile_adapter: None,
    });
    h.send(AgentCmd::Foreground {
        terminal: t(2),
        pid: Some(424_242),
        shell: false,
    });
    h.barrier();
    append(&fx.transcript, &(bash_line(2) + &bash_line(3)));
    h.expect("Activity", is_activity);
}
