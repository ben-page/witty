use super::*;

#[test]
fn spoofed_status_app_emits_no_reads() {
    let (mut m, first) = start(Detection::ByStatusApp, Some(claude(42)));
    assert!(!first.iter().any(is_io), "{first:?}");
    for input in [
        AgentInput::Tick,
        AgentInput::Foreground(Some(claude(43))),
        file(PIDFILE, &pidfile("s-1", "x")),
        file(DIR, b"s-1.jsonl\n"),
        AgentInput::Tick,
        hook(&format!(
            r#"{{"hook_event_name":"SessionStart","session_id":"s-1","transcript_path":"{T1}"}}"#
        )),
    ] {
        let outs = m.handle(input);
        assert!(!outs.iter().any(is_io), "{outs:?}");
    }
}

#[test]
fn hook_transcript_outside_config_dir_is_ignored() {
    for path in [
        "/etc/passwd",
        "/home/u/.claude/projects/../../x",
        "/home/u/.claude/projects/../sessions/1.jsonl",
        "/home/u/.claude/projectsX/a.jsonl",
        "/home/u/.claude/projects-evil/a.jsonl",
        "/home/u/.claude/projects",
        "//etc/x.jsonl",
        "home/u/.claude/projects/-w/s.jsonl",
    ] {
        let (mut m, _) = start(Detection::ByProfile, None);
        let outs = m.handle(hook(&format!(
            r#"{{"hook_event_name":"SessionStart","session_id":"s-1","source":"startup","transcript_path":"{path}"}}"#
        )));
        assert_eq!(outs, vec![session("s-1")], "{path}");
    }
    let (mut m, _) = start(Detection::ByProfile, None);
    let outs = m.handle(hook(
        r#"{"hook_event_name":"SessionStart","session_id":"s-1","transcript_path":"/home/u/.claude/projects/-w/./x/../s-1.jsonl"}"#,
    ));
    assert_eq!(
        outs,
        vec![
            session("s-1"),
            watch("/home/u/.claude/projects/-w/s-1.jsonl")
        ]
    );
    let (mut m, _) = start(Detection::ByProfile, None);
    let outs = m.handle(hook(
        r#"{"hook_event_name":"SessionStart","session_id":"s-1","transcript_path":"/home/u/.claude//projects//-w/s-1.jsonl"}"#,
    ));
    assert_eq!(
        outs,
        vec![
            session("s-1"),
            watch("/home/u/.claude/projects/-w/s-1.jsonl")
        ]
    );
}

#[test]
fn traversal_session_id_is_refused() {
    let evil = "../../../../etc/x";
    // From the pidfile: no session, no listing, and no watch once a search would end.
    let (mut m, _) = start(Detection::ByProcess, Some(claude(42)));
    let mut outs = m.handle(file(PIDFILE, &pidfile(evil, "")));
    outs.extend(m.handle(AgentInput::FileMissing { path: DIR.into() }));
    outs.extend(m.handle(file("/home/u/.claude/projects", b"")));
    assert_eq!(outs, Vec::new());
    for id in ["-rf", "a/b", "a.b", ".."] {
        let (mut m, _) = start(Detection::ByProcess, Some(claude(42)));
        assert_eq!(
            m.handle(file(PIDFILE, &pidfile(id, ""))),
            Vec::new(),
            "{id}"
        );
    }
    // From a hook, even with a transcript path inside the projects folder.
    let (mut m, _) = start(Detection::ByProfile, None);
    let outs = m.handle(hook(&format!(
        r#"{{"hook_event_name":"SessionStart","session_id":"{evil}","transcript_path":"{T1}"}}"#
    )));
    assert_eq!(outs, Vec::new());
}

#[test]
fn every_watch_is_contained() {
    let cx = MonitorContext {
        terminal: TerminalId::from(1),
        cwd: None,
        detection: Detection::ByProcess,
        foreground: None,
    };
    let (mut m, _) = ClaudeMonitor::new(Path::new(CFG), cx);
    let mut out = Vec::new();
    m.watch_transcript(&format!("{DIR}/../../../../etc/x.jsonl"), &mut out);
    m.watch_transcript("/etc/x.jsonl", &mut out);
    assert_eq!(out, Vec::new());
    assert_eq!(m.watched, None);
    m.watch_transcript(T1, &mut out);
    assert_eq!(out, vec![watch(T1)]);
}

/// Hooks reach Jetty only from a local process of the user: a monitor started by one reads
/// files as one started by process does.
#[test]
fn a_hook_detected_monitor_may_read() {
    let (mut m, first) = start(Detection::ByHook, None);
    assert_eq!(first, Vec::new());
    assert_eq!(
        m.handle(hook(&format!(
            r#"{{"hook_event_name":"SessionStart","session_id":"s-1","transcript_path":"{T1}"}}"#
        ))),
        vec![session("s-1"), watch(T1)]
    );
}
