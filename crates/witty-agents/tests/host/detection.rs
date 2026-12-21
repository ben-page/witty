use std::fs;
use std::sync::Arc;
use std::time::Duration;

use witty_agents::{AgentCmd, AgentHostConfig, AgentService, CLAUDE_CODE_ID, GenericAdapter};
use witty_core::AgentEvent;
use witty_core::{AdapterId, ForegroundProcess};

use crate::hooks::send_line;
use crate::scripted::*;
use crate::support::*;

/// A status record claiming `claude-code` with no claude in the foreground labels the terminal
/// and nothing more. The config folder is readable and holds a pidfile for the foreground pid, a
/// transcript and no settings file, so any read the host made would show: a pidfile read as
/// `Session`, the transcript as `Activity`, the settings file as `ConsentNeeded`.
#[test]
fn spoofed_app_without_local_process_reads_nothing() {
    let fx = fixture();
    fs::write(&fx.transcript, bash_line(2) + &bash_line(3)).unwrap();
    let h = fx.start(&MemStore::default(), None, procs("bash"));
    h.claude_in(1);
    h.send(AgentCmd::StatusApp {
        terminal: t(1),
        app: "claude-code".into(),
    });
    let detected = h.expect("Detected", |e| matches!(e, AgentEvent::Detected { .. }));
    assert_eq!(
        detected,
        AgentEvent::Detected {
            terminal: t(1),
            adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
            name: "Claude Code".into(),
            icon: witty_core::AgentAdapter::icon(&fx.adapter()),
        }
    );
    // Past many ticks, when a monitor would have re-read its pidfile.
    let later = h.collect_for(Duration::from_millis(300));
    assert!(
        later
            .iter()
            .all(|e| matches!(e, AgentEvent::Detected { .. })),
        "a spoofed status app caused {later:?}"
    );
}

/// A profile's command is `exec`ed by the login shell, so the foreground pid never changes
/// while the process goes from `sh` to `claude`. The host looks the identity up again on ticks
/// until the profile's monitor sees its agent, which then follows it: its pidfile names the
/// session.
#[test]
fn profile_monitor_follows_its_agent_after_exec() {
    let fx = fixture();
    let p = procs("sh");
    let h = fx.start(&MemStore::default(), None, p.clone());
    h.send(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: Some("/w/p".into()),
        profile_adapter: Some(AdapterId::new(CLAUDE_CODE_ID).unwrap()),
    });
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(std::process::id()),
        shell: false,
    });
    h.expect("Detected", |e| matches!(e, AgentEvent::Detected { .. }));
    let before = h.collect_for(Duration::from_millis(500));
    assert!(
        !before
            .iter()
            .any(|e| matches!(e, AgentEvent::Session { .. })),
        "the login shell is no claude: {before:?}"
    );
    p.exec("claude");
    h.expect("Session s-1", |e| session(e, "s-1"));
}

#[test]
fn launch_plan_comes_from_the_named_adapter() {
    let fx = fixture();
    let h = fx.start(&MemStore::default(), None, procs("bash"));
    let req = witty_core::LaunchRequest {
        terminal: t(1),
        argv: vec!["claude".into()],
    };
    let plan = h
        .service
        .launch_plan(&AdapterId::new(CLAUDE_CODE_ID).unwrap(), &req)
        .unwrap();
    assert_eq!(plan.args[0], "--settings");
    assert_eq!(h.service.launch_plan(&AdapterId::generic(), &req), None);
    assert_eq!(
        h.service
            .launch_plan(&AdapterId::new("nobody").unwrap(), &req),
        None
    );
}

/// A zero interval is raised to a floor: the host neither spins on its timers nor stops
/// answering.
#[test]
fn zero_intervals_do_not_spin() {
    let fx = fixture();
    let zero = AgentHostConfig::new(Duration::ZERO, Duration::ZERO, Duration::ZERO);
    let mut h = fx.start_with(&MemStore::default(), None, procs("claude"), zero);
    h.claude_in(1);
    h.expect("Detected", |e| matches!(e, AgentEvent::Detected { .. }));
    // A monitor is running, so both timers are live; the host still answers.
    h.barrier();
}

/// Registration order breaks ties between detections of equal strength.
#[test]
fn detection_follows_registration_order() {
    // An adapter whose id is "generic" is no special case: only registration order counts.
    for order in [["s1", "s2"], ["s2", "s1"], ["generic", "s1"]] {
        let h = scripted_host(order.iter().map(|id| Scripted::new(id)).collect());
        h.claude_in(1);
        let detected = h.expect("Detected", is_detected);
        assert_eq!(
            detected,
            AgentEvent::Detected {
                terminal: t(1),
                adapter: AdapterId::new(order[0]).unwrap(),
                name: format!("Scripted {}", order[0]),
                icon: None,
            },
            "registered {order:?}"
        );
    }
}

/// A monitor is kept across a change to a status-app claim only when the same adapter makes it:
/// adapter A runs a terminal by process, the process exits, and adapter B claims the terminal by
/// its status app, so A's monitor is replaced by B's.
#[test]
fn a_status_app_claim_by_another_adapter_replaces_the_monitor() {
    let p = procs("scripted");
    let mut h = start_adapters(
        vec![
            Arc::new(Scripted::new("s1")),
            Arc::new(Scripted::new("s2").claiming_app("s2-app")),
            Arc::new(GenericAdapter::new()),
        ],
        &MemStore::default(),
        None,
        Box::new(p.clone()),
        SHORT,
    );
    h.claude_in(1);
    let detected = h.expect("Detected", is_detected);
    assert!(
        matches!(&detected, AgentEvent::Detected { adapter, .. } if adapter.as_str() == "s1"),
        "{detected:?}"
    );
    h.send(AgentCmd::StatusApp {
        terminal: t(1),
        app: "s2-app".into(),
    });
    p.exec("bash");
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(std::process::id()),
        shell: false,
    });
    let seen = h.barrier();
    let reset = seen
        .iter()
        .position(|e| matches!(e, AgentEvent::ActivityReset { terminal } if *terminal == t(1)));
    let by_b = seen.iter().position(|e| {
        matches!(e, AgentEvent::Detected { terminal, adapter, .. }
            if *terminal == t(1) && adapter.as_str() == "s2")
    });
    assert!(
        matches!((reset, by_b), (Some(r), Some(b)) if r < b),
        "A's monitor was kept: {seen:?}"
    );
}

pub(crate) fn reset_or_detected(e: &AgentEvent) -> bool {
    matches!(
        e,
        AgentEvent::ActivityReset { .. } | AgentEvent::Detected { .. } | AgentEvent::Ended { .. }
    )
}

/// Claude with activity shown, a status record naming it, then the process exits to a shell:
/// the status app alone still claims the terminal, so its monitor and activity stay.
pub(crate) fn exited_to_status_app() -> (Fixture, FakeProcs, Host) {
    let fx = fixture();
    let p = procs("claude");
    let mut h = fx.start(&MemStore::default(), None, p.clone());
    append(&fx.transcript, &(bash_line(2) + &bash_line(3)));
    h.claude_in(1);
    h.expect("toolu_pass started", |e| started(e, "toolu_pass"));
    h.send(AgentCmd::StatusApp {
        terminal: t(1),
        app: "claude-code".into(),
    });
    p.exec("bash");
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(std::process::id()),
        shell: false,
    });
    let seen = h.barrier();
    assert!(
        !seen.iter().any(reset_or_detected),
        "the exit changed the monitor: {seen:?}"
    );
    (fx, p, h)
}

#[test]
fn agent_exit_with_a_status_app_keeps_the_activity() {
    let (_fx, _p, mut h) = exited_to_status_app();
    let later = h.barrier();
    assert!(!later.iter().any(reset_or_detected), "{later:?}");
}

#[test]
fn agent_started_again_after_a_status_app_exit_keeps_the_activity() {
    let (fx, p, mut h) = exited_to_status_app();
    p.exec("claude");
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(std::process::id()),
        shell: false,
    });
    // Its pidfile is followed again (it now names another session); nothing restarted.
    let pid = std::process::id();
    fs::write(
        fx.config.join(format!("sessions/{pid}.json")),
        format!(r#"{{"pid":{pid},"sessionId":"s-2","cwd":"/w/p"}}"#),
    )
    .unwrap();
    fs::write(fx.config.join("projects/-w-p/s-2.jsonl"), bash_line(4)).unwrap();
    h.expect("Session s-2", |e| session(e, "s-2"));
    h.expect("toolu_fail started", |e| started(e, "toolu_fail"));
    let seen = h.barrier();
    assert!(!seen.iter().any(reset_or_detected), "{seen:?}");
}

#[test]
fn clearing_the_status_app_after_an_exit_ends_the_agent() {
    let (_fx, _p, mut h) = exited_to_status_app();
    h.send(AgentCmd::StatusApp {
        terminal: t(1),
        app: String::new(),
    });
    let seen = h.barrier();
    assert!(
        seen.iter()
            .any(|e| matches!(e, AgentEvent::Ended { terminal } if *terminal == t(1))),
        "{seen:?}"
    );
}

#[test]
fn a_spoofed_app_then_a_real_process_restarts_and_reads() {
    let fx = fixture();
    fs::write(&fx.transcript, bash_line(2) + &bash_line(3)).unwrap();
    let p = procs("bash");
    let h = fx.start(&MemStore::default(), None, p.clone());
    h.claude_in(1);
    h.send(AgentCmd::StatusApp {
        terminal: t(1),
        app: "claude-code".into(),
    });
    h.expect("Detected", |e| matches!(e, AgentEvent::Detected { .. }));
    p.exec("claude");
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(std::process::id()),
        shell: false,
    });
    h.expect("ActivityReset", |e| {
        matches!(e, AgentEvent::ActivityReset { .. })
    });
    h.expect("toolu_pass started", |e| started(e, "toolu_pass"));
}

/// A hook claims the terminal first and the process is found second: read rights stay the
/// same, so the monitor and its activity stay, and the consent question is still asked once.
#[test]
fn a_hook_detected_agent_found_by_process_keeps_its_monitor() {
    let fx = fixture();
    fs::write(&fx.transcript, bash_line(2) + &bash_line(3)).unwrap();
    let socket = fx.dir.path().join("hooks.sock");
    let p = procs("bash");
    let mut h = fx.start(&MemStore::default(), Some(socket.clone()), p.clone());
    h.claude_in(1);
    let start = serde_json::json!({"terminal": 1, "event": {
        "hook_event_name": "SessionStart",
        "session_id": "s-1",
        "transcript_path": fx.transcript,
    }});
    send_line(&socket, &format!("{start}\n"));
    h.expect("Detected", |e| matches!(e, AgentEvent::Detected { .. }));
    h.expect("toolu_pass started", |e| started(e, "toolu_pass"));
    p.exec("claude");
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(std::process::id()),
        shell: false,
    });
    let seen = h.barrier();
    assert!(!seen.iter().any(reset_or_detected), "{seen:?}");
    assert!(
        !seen.iter().any(|e| started(e, "toolu_pass")),
        "read again: {seen:?}"
    );
    let asked = seen.iter().filter(|e| is_consent_needed(e)).count();
    assert_eq!(asked, 1, "{seen:?}");
    // The kept monitor still follows the transcript.
    append(&fx.transcript, &bash_line(4));
    h.expect("toolu_fail started", |e| started(e, "toolu_fail"));
}

/// claude writes its session file a moment after it starts, and a terminal its status reports
/// claimed first is taken over once the process is found.
#[test]
fn an_unrecognised_program_is_looked_at_again_and_upgrades_a_status_app_detection() {
    let fx = fixture();
    let p = procs("npm exec @anthr");
    // The real intervals: the recheck window (polls 1 to 16, about 4 s) must outlast the
    // moments between the barrier below and the process appearing.
    let mut h = fx.start_with(
        &MemStore::default(),
        None,
        p.clone(),
        AgentHostConfig::default(),
    );
    h.claude_in(1);
    h.send(AgentCmd::StatusApp {
        terminal: t(1),
        app: "claude-code".into(),
    });
    h.expect("Detected by status", |e| {
        matches!(e, AgentEvent::Detected { .. })
    });
    let seen = h.barrier();
    assert!(
        !seen.iter().any(|e| matches!(e, AgentEvent::Session { .. })),
        "a status app alone reads nothing: {seen:?}"
    );
    let pid = 4_000_003;
    fs::write(
        fx.config.join(format!("sessions/{pid}.json")),
        format!(r#"{{"pid":{pid},"procStart":"5","sessionId":"s-7","cwd":"/w/p"}}"#),
    )
    .unwrap();
    p.add(ForegroundProcess {
        pid,
        name: "2.1.341".into(),
        start_ticks: 5,
        ..ForegroundProcess::default()
    });
    h.expect("Session s-7", |e| session(e, "s-7"));
}
