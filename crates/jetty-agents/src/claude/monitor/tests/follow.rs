use super::*;

#[test]
fn transcript_found_by_listing_fallback() {
    let (mut m, _) = start(Detection::ByProcess, Some(claude(42)));
    m.handle(file(PIDFILE, &pidfile("s-1", "")));
    let projects = "/home/u/.claude/projects";
    assert_eq!(
        m.handle(AgentInput::FileMissing { path: DIR.into() }),
        vec![read(projects)]
    );
    assert_eq!(
        m.handle(file(projects, b"a\n-w-p\n..\nb\n")),
        vec![read("/home/u/.claude/projects/a")]
    );
    assert_eq!(
        m.handle(file("/home/u/.claude/projects/a", b"x.jsonl\n")),
        vec![read("/home/u/.claude/projects/b")]
    );
    assert_eq!(
        m.handle(file("/home/u/.claude/projects/b", b"s-1.jsonl\n")),
        vec![watch("/home/u/.claude/projects/b/s-1.jsonl")]
    );

    // Found nowhere: the new session's file will appear in the encoded folder.
    let (mut m, _) = start(Detection::ByProcess, Some(claude(42)));
    m.handle(file(PIDFILE, &pidfile("s-1", "")));
    m.handle(file(DIR, b""));
    assert_eq!(m.handle(file(projects, b"-w-p\n")), vec![watch(T1)]);
}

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
        vec![session("s-1"), read(DIR)]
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

/// A file left by an earlier process with the same pid names nothing.
#[test]
fn a_session_file_from_a_reused_pid_is_ignored() {
    let (mut m, _) = start(Detection::ByProcess, Some(claude(42)));
    let stale = r#"{"pid":42,"procStart":"8","sessionId":"s-1","cwd":"/w/p"}"#;
    assert_eq!(m.handle(file(PIDFILE, stale.as_bytes())), Vec::new());
}
