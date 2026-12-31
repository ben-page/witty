use super::*;

#[test]
fn process_start_reads_pidfile_and_watches_transcript() {
    let mut m = watching_t1();
    let outs = m.handle(AgentInput::FileAppended {
        path: T1.into(),
        bytes: BASH.to_vec(),
    });
    assert_eq!(outs.len(), 8, "{outs:#?}");
    assert!(outs.iter().all(|o| matches!(o, AgentOutput::Activity(_))));
    // Appends to another file are ignored.
    let other = AgentInput::FileAppended {
        path: T2.into(),
        bytes: BASH.to_vec(),
    };
    assert_eq!(m.handle(other), Vec::new());
    assert_eq!(
        m.handle(AgentInput::FileReset { path: T1.into() }),
        vec![AgentOutput::ActivityReset]
    );
    // The transcript's custom title does not override the pidfile's name.
    let named = AgentInput::FileAppended {
        path: T1.into(),
        bytes: b"{\"type\":\"custom-title\",\"customTitle\":\"other\"}\n".to_vec(),
    };
    assert_eq!(m.handle(named), Vec::new());
}

#[test]
fn session_switch_resets_activity() {
    let mut m = watching_t1();
    assert_eq!(m.handle(AgentInput::Tick), vec![read(PIDFILE)]);
    assert_eq!(m.handle(AgentInput::Tick), Vec::new(), "one read in flight");
    // The same session: nothing new.
    assert_eq!(
        m.handle(file(PIDFILE, &pidfile("s-1", "fixing"))),
        Vec::new()
    );

    assert_eq!(m.handle(AgentInput::Tick), vec![read(PIDFILE)]);
    let mut outs = m.handle(file(PIDFILE, &pidfile("s-2", "fixing")));
    outs.extend(m.handle(found_for(PROJECTS, "s-2", &[T2])));
    let pos = |o: &AgentOutput| outs.iter().position(|x| x == o).unwrap();
    assert!(
        pos(&AgentOutput::ActivityReset) < pos(&unwatch(T1)),
        "{outs:?}"
    );
    assert!(pos(&unwatch(T1)) < pos(&watch(T2)), "{outs:?}");
    assert!(outs.contains(&session("s-2")));
    // The old transcript's appends no longer count.
    let late = AgentInput::FileAppended {
        path: T1.into(),
        bytes: BASH.to_vec(),
    };
    assert_eq!(m.handle(late), Vec::new());
}

/// A monitor that asked `find("s-1")` and has no answer yet.
fn finding_s1() -> Box<dyn AgentMonitor> {
    let (mut m, _) = start(Detection::ByProcess, Some(claude(42)));
    assert_eq!(
        m.handle(file(PIDFILE, &pidfile("s-1", ""))),
        vec![session("s-1"), find("s-1")]
    );
    m
}

/// The transcript is where the Find found it, even outside the encoded folder; a folder's read
/// or a missing path that is not the pidfile changes nothing.
#[test]
fn transcript_found_by_find() {
    let mut m = finding_s1();
    assert_eq!(m.handle(file(DIR, b"s-1.jsonl\n")), Vec::new());
    assert_eq!(
        m.handle(AgentInput::FileMissing { path: DIR.into() }),
        Vec::new()
    );
    let b = "/home/u/.claude/projects/b/s-1.jsonl";
    assert_eq!(m.handle(found(&[b])), vec![watch(b)]);
}

#[test]
fn the_encoded_folder_wins_when_two_hold_the_session() {
    let mut m = finding_s1();
    assert_eq!(
        m.handle(found(&["/home/u/.claude/projects/a/s-1.jsonl", T1])),
        vec![watch(T1)]
    );
}

/// Found nowhere: a new session's transcript appears in the encoded folder, so it is watched
/// there until it does.
#[test]
fn found_nowhere_watches_the_encoded_target() {
    let mut m = finding_s1();
    assert_eq!(
        m.handle(found(&[])),
        vec![conversation("s-1", false), watch(T1)]
    );
}

/// Claude Code writes the transcript with the first thing said, and cannot resume a session before that.
#[test]
fn a_session_has_a_conversation_from_the_first_line_of_its_transcript() {
    let line = |path: &str| AgentInput::FileAppended {
        path: path.into(),
        bytes: b"{\"type\":\"user\"}\n".to_vec(),
    };
    let mut m = finding_s1();
    m.handle(found(&[]));
    assert_eq!(m.handle(line(T1)), vec![conversation("s-1", true)]);
    assert_eq!(m.handle(line(T1)), Vec::new(), "once");

    // `/clear`: the hook names the transcript of the next session before there is one.
    let start = r#"{"hook_event_name":"SessionStart","session_id":"s-2","transcript_path":"T"}"#;
    m.handle(hook(&start.replace('T', T2)));
    m.handle(file(PIDFILE, &pidfile("s-2", "")));
    let told = m.handle(AgentInput::Tick);
    assert!(told.contains(&find("s-2")), "{told:?}");
    assert_eq!(
        m.handle(found_for(PROJECTS, "s-2", &[])),
        vec![conversation("s-2", false)]
    );
    assert_eq!(m.handle(line(T2)), vec![conversation("s-2", true)]);
}

/// A project folder can be a link, which the search does not follow. The session keeps its command to resume.
#[test]
fn a_session_whose_transcript_may_be_elsewhere_counts_as_having_one() {
    let mut m = finding_s1();
    assert_eq!(m.handle(not_known("s-1")), vec![watch(T1)]);
    for _ in 0..3 {
        assert_eq!(m.handle(AgentInput::Tick), vec![read(PIDFILE)]);
        m.handle(file(PIDFILE, &pidfile("s-1", "")));
    }

    // The same for one that a hook named, whose transcript gives nothing to read.
    let start = |transcript: &str| {
        hook(&format!(
            r#"{{"hook_event_name":"SessionStart","session_id":"s-2","transcript_path":"{transcript}"}}"#
        ))
    };
    m.handle(start(T2));
    m.handle(file(PIDFILE, &pidfile("s-2", "")));
    assert_eq!(m.handle(AgentInput::Tick), vec![read(PIDFILE), find("s-2")]);
    assert_eq!(m.handle(not_known("s-2")), Vec::new());
    m.handle(file(PIDFILE, &pidfile("s-2", "")));
    assert_eq!(m.handle(AgentInput::Tick), vec![read(PIDFILE)], "once");
}

/// Where the search does not look, a transcript can be all the same.
#[test]
fn a_transcript_that_a_hook_names_out_of_the_searchs_reach_counts_as_there() {
    for transcript in [
        "/home/u/.other/projects/-w-p/s-1.jsonl",
        "/home/u/.claude/projects/-w-p/deeper/s-1.jsonl",
        "/home/u/.claude/projects/-w-p/another.jsonl",
    ] {
        let (mut m, _) = start(Detection::ByProcess, Some(claude(42)));
        m.handle(hook(&format!(
            r#"{{"hook_event_name":"SessionStart","session_id":"s-1","transcript_path":"{transcript}"}}"#
        )));
        let mut told = m.handle(file(PIDFILE, &pidfile("s-1", "")));
        told.extend(m.handle(AgentInput::Tick));
        told.extend(m.handle(found(&[])));
        told.extend(m.handle(AgentInput::Tick));
        told.retain(|o| matches!(o, AgentOutput::Conversation { .. }));
        assert_eq!(told, [], "{transcript}");
    }
}

/// A cwd too long to encode has no target to wait at: the Find is asked again after 15 pidfile
/// reads (about 30 s).
#[test]
fn found_nowhere_with_a_long_cwd_finds_again_after_15_pidfile_reads() {
    let cwd = format!("/{}", "a".repeat(249));
    assert_eq!(cwd.len(), 250);
    let pidfile = format!(r#"{{"pid":42,"sessionId":"s-1","cwd":"{cwd}"}}"#).into_bytes();
    let (mut m, _) = start(Detection::ByProcess, Some(claude(42)));
    assert_eq!(
        m.handle(file(PIDFILE, &pidfile)),
        vec![session("s-1"), find("s-1")]
    );
    assert_eq!(m.handle(found(&[])), vec![conversation("s-1", false)]);
    for n in 1..=14 {
        assert_eq!(m.handle(AgentInput::Tick), vec![read(PIDFILE)], "{n}");
        assert_eq!(m.handle(file(PIDFILE, &pidfile)), Vec::new(), "read {n}");
    }
    m.handle(AgentInput::Tick);
    assert_eq!(m.handle(file(PIDFILE, &pidfile)), vec![find("s-1")]);
}

/// An answer for the session before a switch, or for another root, is not this Find's.
#[test]
fn a_stale_found_is_ignored() {
    let mut m = finding_s1();
    m.handle(AgentInput::Tick);
    assert_eq!(
        m.handle(file(PIDFILE, &pidfile("s-2", ""))),
        vec![AgentOutput::ActivityReset, session("s-2"), find("s-2")]
    );
    assert_eq!(m.handle(found(&[T1])), Vec::new(), "the old session's");
    assert_eq!(
        m.handle(found_for("/home/u/.other/projects", "s-2", &[T2])),
        Vec::new(),
        "another root's"
    );
    assert_eq!(m.handle(found_for(PROJECTS, "s-2", &[T2])), vec![watch(T2)]);
}

/// The host's paths are checked as a hook's are: outside the projects folder they count as none.
#[test]
fn a_found_path_outside_projects_is_not_watched() {
    let mut m = finding_s1();
    assert_eq!(
        m.handle(found(&[
            "/etc/s-1.jsonl",
            "/home/u/.claude/projects/../x/s-1.jsonl"
        ])),
        vec![watch(T1)]
    );
}
