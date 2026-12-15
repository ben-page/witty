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
    outs.extend(m.handle(file(DIR, b"s-1.jsonl\ns-2.jsonl\n")));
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
