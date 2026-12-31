use super::*;

#[test]
fn hook_switch_then_unchanged_pidfile_emits_nothing() {
    let mut m = watching_t1();
    // `/clear`: the hook names s-2 before the pidfile catches up.
    let outs = m.handle(hook(&format!(
        r#"{{"hook_event_name":"SessionStart","session_id":"s-2","source":"clear","transcript_path":"{T2}"}}"#
    )));
    assert_eq!(
        outs,
        vec![
            AgentOutput::ActivityReset,
            unwatch(T1),
            session("s-2"),
            watch(T2)
        ]
    );
    assert_eq!(m.handle(AgentInput::Tick), vec![read(PIDFILE), find("s-2")]);
    assert_eq!(
        m.handle(found_for(PROJECTS, "s-2", &[])),
        vec![conversation("s-2", false)]
    );
    assert_eq!(
        m.handle(file(PIDFILE, &pidfile("s-1", "fixing"))),
        Vec::new()
    );
    // When the pidfile catches up, nothing changes either.
    m.handle(AgentInput::Tick);
    assert_eq!(
        m.handle(file(PIDFILE, &pidfile("s-2", "fixing"))),
        Vec::new()
    );
}

#[test]
fn hooks_report_session_and_bash_activity() {
    let (mut m, first) = start(Detection::ByProfile, None);
    assert_eq!(first, Vec::new());
    assert_eq!(
        m.handle(hook(
            r#"{"hook_event_name":"SessionStart","session_id":"s-1","source":"startup"}"#
        )),
        vec![session("s-1")]
    );
    let key = ActivityKey::new("toolu_1").unwrap();
    assert_eq!(
        m.handle(hook(
            r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_use_id":"toolu_1","tool_input":{"command":"make"}}"#
        )),
        vec![AgentOutput::Activity(ActivityEvent::CommandStarted {
            key: key.clone(),
            command: "make".into(),
            at_unix_ms: None,
        })]
    );
    assert_eq!(
        m.handle(hook(
            r#"{"hook_event_name":"PostToolUseFailure","tool_name":"Bash","tool_use_id":"toolu_1","error":"Exit code 3"}"#
        )),
        vec![AgentOutput::Activity(ActivityEvent::CommandFinished {
            key,
            outcome: CommandOutcome::Failed { exit: Some(3) },
            output: "Exit code 3".into(),
            at_unix_ms: None,
        })]
    );
    assert!(matches!(
        m.handle(hook(
            r#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_use_id":"toolu_2"}"#
        ))[..],
        [AgentOutput::Activity(ActivityEvent::CommandFinished {
            outcome: CommandOutcome::Passed,
            ..
        })]
    ));
    assert_eq!(
        m.handle(hook(
            r#"{"hook_event_name":"PreToolUse","tool_name":"Read","tool_use_id":"toolu_3"}"#
        )),
        Vec::new()
    );
    // A new id after /clear resets the activity first.
    assert_eq!(
        m.handle(hook(
            r#"{"hook_event_name":"SessionStart","session_id":"s-2","source":"clear"}"#
        )),
        vec![AgentOutput::ActivityReset, session("s-2")]
    );
    // Once the transcript is watched it is the only activity source (it has times and output).
    assert_eq!(
        m.handle(hook(&format!(
            r#"{{"hook_event_name":"SessionStart","session_id":"s-2","source":"compact","transcript_path":"{T2}"}}"#
        ))),
        vec![watch(T2)]
    );
    assert_eq!(
        m.handle(hook(r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_use_id":"toolu_4","tool_input":{"command":"ls"}}"#)),
        Vec::new()
    );
}

#[test]
fn interrupted_bash_hook_survives_reduction() {
    let (mut monitor, _) = start(Detection::ByHook, None);
    let json = crate::claude::hooks::reduce_hook_payload(
        br#"{"hook_event_name":"PostToolUseFailure","tool_name":"Bash","tool_use_id":"wait","error":"Interrupted","is_interrupt":true}"#,
    ).unwrap();
    assert_eq!(
        monitor.handle(AgentInput::Hook {
            json,
            own_process: false
        }),
        [AgentOutput::Activity(ActivityEvent::CommandFinished {
            key: ActivityKey::new("wait").unwrap(),
            outcome: CommandOutcome::Interrupted,
            output: "Interrupted".into(),
            at_unix_ms: None,
        })]
    );
}
