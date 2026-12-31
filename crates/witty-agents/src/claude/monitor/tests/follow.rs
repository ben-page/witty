use super::*;

#[test]
fn foreground_claude_starts_pidfile_reads() {
    let (mut m, first) = start(Detection::ByProfile, None);
    assert_eq!(first, Vec::new());
    assert_eq!(m.handle(AgentInput::Tick), Vec::new());
    assert_eq!(
        m.handle(AgentInput::Foreground(Some(claude(42)))),
        vec![read(PIDFILE)]
    );
    m.handle(AgentInput::FileMissing {
        path: PIDFILE.into(),
    });
    // claude left the foreground: no more pidfile reads.
    m.handle(AgentInput::Foreground(None));
    assert_eq!(m.handle(AgentInput::Tick), Vec::new());
}

/// A process its name does not reveal is followed through its session file: kept while the
/// file exists, dropped (no more reads) once it is missing.
#[test]
fn an_unnamed_process_is_followed_while_its_session_file_exists() {
    let (mut m, first) = start(Detection::ByProcess, Some(unnamed(42)));
    assert_eq!(first, vec![read(PIDFILE)]);
    let named = r#"{"pid":42,"procStart":"9","sessionId":"s-1","cwd":"/w/p"}"#;
    assert_eq!(
        m.handle(file(PIDFILE, named.as_bytes())),
        vec![session("s-1"), find("s-1")]
    );
    assert_eq!(m.handle(AgentInput::Tick), vec![read(PIDFILE)]);

    // A shell (or any program) without one: one read, then none.
    let (mut m, _) = start(Detection::ByProfile, None);
    assert_eq!(
        m.handle(AgentInput::Foreground(Some(unnamed(42)))),
        vec![read(PIDFILE)]
    );
    m.handle(AgentInput::FileMissing {
        path: PIDFILE.into(),
    });
    assert_eq!(m.handle(AgentInput::Tick), Vec::new());
    // A named claude keeps being read until its file appears.
    let (mut m, _) = start(Detection::ByProcess, Some(claude(42)));
    m.handle(AgentInput::FileMissing {
        path: PIDFILE.into(),
    });
    assert_eq!(m.handle(AgentInput::Tick), vec![read(PIDFILE)]);
}

/// The session file says what the agent does. A version that doesn't is never taken for an idle one.
#[test]
fn the_session_file_says_whether_the_agent_is_idle() {
    let (mut m, _) = start(Detection::ByProcess, Some(claude(42)));
    let mut told = |status: &str| {
        m.handle(AgentInput::Tick);
        let json = format!(r#"{{"pid":42,"sessionId":"s-1"{status}}}"#);
        let mut outs = m.handle(file(PIDFILE, json.as_bytes()));
        outs.retain(|o| matches!(o, AgentOutput::Idle(_)));
        outs
    };
    let (yes, no) = (
        vec![AgentOutput::Idle(true)],
        vec![AgentOutput::Idle(false)],
    );
    assert_eq!(told(""), []);
    assert_eq!(told(r#","status":"idle""#), yes);
    assert_eq!(told(r#","status":"idle""#), [], "once");
    for busy in ["busy", "waiting", "another"] {
        assert_eq!(told(&format!(r#","status":"{busy}""#)), no, "{busy}");
        assert_eq!(told(r#","status":"idle""#), yes);
    }
    assert_eq!(told(""), no);
}

/// A file left by an earlier process with the same pid names nothing.
#[test]
fn a_session_file_from_a_reused_pid_is_ignored() {
    let (mut m, _) = start(Detection::ByProcess, Some(claude(42)));
    let stale = r#"{"pid":42,"procStart":"8","sessionId":"s-1","cwd":"/w/p"}"#;
    assert_eq!(m.handle(file(PIDFILE, stale.as_bytes())), Vec::new());
}

/// The same claude followed again (it left the foreground and came back) keeps the pidfile's
/// edge: a pidfile still naming the old session does not undo the session a hook reported.
#[test]
fn refollowing_the_same_process_keeps_a_hooks_newer_session() {
    let mut m = watching_t1();
    m.handle(hook(&format!(
        r#"{{"hook_event_name":"SessionStart","session_id":"s-2","source":"clear","transcript_path":"{T2}"}}"#
    )));
    let mut outs = m.handle(AgentInput::Foreground(None));
    outs.extend(m.handle(AgentInput::Foreground(Some(claude(42)))));
    outs.extend(m.handle(file(PIDFILE, &pidfile("s-1", "fixing"))));
    assert!(
        !outs.contains(&session("s-1")) && !outs.contains(&AgentOutput::ActivityReset),
        "{outs:?}"
    );
}

/// A reused pid is another process: the edge resets, and the pidfile's session is acted on.
#[test]
fn a_reused_pid_resets_the_edge() {
    let mut m = watching_t1();
    m.handle(hook(&format!(
        r#"{{"hook_event_name":"SessionStart","session_id":"s-2","source":"clear","transcript_path":"{T2}"}}"#
    )));
    m.handle(AgentInput::Foreground(None));
    let reused = ForegroundProcess {
        start_ticks: 10,
        ..claude(42)
    };
    m.handle(AgentInput::Foreground(Some(reused)));
    let outs = m.handle(file(PIDFILE, &pidfile("s-1", "fixing")));
    assert!(outs.contains(&session("s-1")), "{outs:?}");
}

/// Another program in front between two runs of the same claude is not that claude: the edge
/// stays, and the claude's stale pidfile does not undo the session a hook reported.
#[test]
fn another_program_between_two_runs_of_the_same_claude_keeps_the_edge() {
    let mut m = watching_t1();
    m.handle(hook(&format!(
        r#"{{"hook_event_name":"SessionStart","session_id":"s-2","source":"clear","transcript_path":"{T2}"}}"#
    )));
    let bash = ForegroundProcess {
        name: "bash".into(),
        argv: vec!["bash".into()],
        ..claude(7)
    };
    let mut outs = m.handle(AgentInput::Foreground(Some(bash)));
    assert!(
        outs.contains(&read("/home/u/.claude/sessions/7.json")),
        "{outs:?}"
    );
    outs.extend(m.handle(AgentInput::FileMissing {
        path: "/home/u/.claude/sessions/7.json".into(),
    }));
    outs.extend(m.handle(AgentInput::Foreground(Some(claude(42)))));
    outs.extend(m.handle(file(PIDFILE, &pidfile("s-1", "fixing"))));
    assert!(
        !outs.contains(&session("s-1")) && !outs.contains(&AgentOutput::ActivityReset),
        "{outs:?}"
    );
}
