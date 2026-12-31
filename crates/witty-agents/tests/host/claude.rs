use std::fs;

use witty_agents::{AgentHostConfig, CLAUDE_CODE_ID};
use witty_core::AgentEvent;
use witty_core::{ActivityEvent, AdapterId, CommandOutcome, ForegroundProcess};

use crate::support::*;

#[test]
fn detects_claude_by_process_and_streams_transcript() {
    let fx = fixture();
    let h = fx.start(&MemStore::default(), None, procs("claude"));
    h.claude_in(1);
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
    h.expect("Session s-1", |e| session(e, "s-1"));

    // Both lines arrive in one poll: one event carries both commands, in order.
    append(&fx.transcript, &(bash_line(2) + &bash_line(3)));
    let ev = h.expect("Activity", is_activity);
    let AgentEvent::Activity { terminal, events } = ev else {
        unreachable!()
    };
    assert_eq!(terminal, t(1));
    match events.as_slice() {
        [
            ActivityEvent::CommandStarted { key, command, .. },
            ActivityEvent::CommandFinished {
                key: key2, outcome, ..
            },
        ] => {
            assert_eq!(key.as_str(), "toolu_pass");
            assert_eq!(command, "make check");
            assert_eq!(key2.as_str(), "toolu_pass");
            assert_eq!(*outcome, CommandOutcome::Passed);
        }
        other => panic!("unexpected activity: {other:?}"),
    }
}

/// The largest transcript fixture, replayed whole as two monitors start, goes through the
/// host's step budget as shipped (the default intervals, the real clock): a long but valid replay
/// is not cut short (#282), and each terminal gets every command in order. The budget itself is
/// tested on a fake clock in the crate (`host::tests`).
#[test]
fn the_largest_fixture_replays_under_the_limits() {
    let fx = fixture();
    fs::write(&fx.transcript, BASH).unwrap();
    let mut h = fx.start_with(
        &MemStore::default(),
        None,
        procs("claude"),
        AgentHostConfig::default(),
    );
    h.claude_in(1);
    h.claude_in(2);
    let mut seen = Vec::new();
    let mut finished = 0;
    while finished < 2 {
        let ev = h.collect_until("both replays", |e| {
            matches!(e, AgentEvent::Activity { events, .. } if events.iter().any(|e| matches!(e,
                ActivityEvent::CommandFinished { key, .. } if key.as_str() == "toolu_int")))
        });
        finished += 1;
        seen.extend(ev);
    }
    seen.extend(h.barrier());
    assert!(
        !seen.iter().any(|e| matches!(e, AgentEvent::Ended { .. })),
        "a monitor ended during a valid replay: {seen:?}"
    );
    for n in [1, 2] {
        let commands: Vec<String> = seen
            .iter()
            .filter_map(|e| match e {
                AgentEvent::Activity { terminal, events } if *terminal == t(n) => Some(events),
                _ => None,
            })
            .flatten()
            .map(|e| match e {
                ActivityEvent::CommandStarted { key, .. } => format!("start {}", key.as_str()),
                ActivityEvent::CommandFinished { key, .. } => format!("end {}", key.as_str()),
            })
            .collect();
        let keys = ["toolu_pass", "toolu_fail", "toolu_deny", "toolu_int"];
        let want: Vec<String> = keys
            .iter()
            .flat_map(|k| [format!("start {k}"), format!("end {k}")])
            .collect();
        assert_eq!(commands, want, "terminal {n}");
    }
}

#[test]
fn transcript_truncation_resets_and_rereads() {
    let fx = fixture();
    let h = fx.start(&MemStore::default(), None, procs("claude"));
    fs::write(&fx.transcript, bash_line(2) + &bash_line(3)).unwrap();
    h.claude_in(1);
    h.expect("toolu_pass started", |e| started(e, "toolu_pass"));

    // Truncated and rewritten shorter: reset, then the new contents from the start.
    fs::write(&fx.transcript, bash_line(4)).unwrap();
    h.expect(
        "ActivityReset after truncation",
        |e| matches!(e, AgentEvent::ActivityReset { terminal } if *terminal == t(1)),
    );
    h.expect("toolu_fail started", |e| started(e, "toolu_fail"));

    // Replaced by a new file (another inode), even a longer one: reset and re-read.
    let tmp = fx.transcript.with_extension("tmp");
    fs::write(
        &tmp,
        bash_line(6) + &bash_line(2) + &bash_line(3) + &bash_line(4),
    )
    .unwrap();
    fs::rename(&tmp, &fx.transcript).unwrap();
    h.expect(
        "ActivityReset after replacement",
        |e| matches!(e, AgentEvent::ActivityReset { terminal } if *terminal == t(1)),
    );
    h.expect("toolu_deny started", |e| started(e, "toolu_deny"));
}

/// A claude no name gives away (`cc`, a renamed link), started by `npx`: the group's leader is
/// the package runner. Its session file, whose pid and start match it, names it.
#[test]
fn a_claude_below_the_group_leader_is_found_by_its_session_file() {
    let fx = fixture();
    let pid = 4_000_001;
    fs::write(
        fx.config.join(format!("sessions/{pid}.json")),
        format!(r#"{{"pid":{pid},"procStart":"77","sessionId":"s-9","cwd":"/w/p"}}"#),
    )
    .unwrap();
    let p = procs("npm exec @anthr");
    p.add(ForegroundProcess {
        pid,
        name: "cc".into(),
        argv: vec!["cc".into()],
        start_ticks: 77,
        ..ForegroundProcess::default()
    });
    let h = fx.start(&MemStore::default(), None, p);
    h.claude_in(1);
    h.expect("Detected", |e| matches!(e, AgentEvent::Detected { .. }));
    h.expect("Session s-9", |e| session(e, "s-9"));
}

/// A process's own `CLAUDE_CONFIG_DIR` names where its session file is, but the host reads it
/// only inside the adapter's file roots (ADR-0019): one elsewhere identifies nothing.
#[test]
fn a_session_file_outside_the_file_roots_is_not_read() {
    let fx = fixture();
    let own = fx.dir.path().join("own-config");
    let pid = 4_000_004;
    fs::create_dir_all(own.join("sessions")).unwrap();
    fs::write(
        own.join(format!("sessions/{pid}.json")),
        format!(r#"{{"pid":{pid},"procStart":"77","sessionId":"s-9"}}"#),
    )
    .unwrap();
    let p = procs("npm exec @anthr");
    p.add(ForegroundProcess {
        pid,
        name: "cc".into(),
        start_ticks: 77,
        env: vec![("CLAUDE_CONFIG_DIR".into(), own.to_str().unwrap().into())],
        ..ForegroundProcess::default()
    });
    let mut h = fx.start(&MemStore::default(), None, p);
    h.claude_in(1);
    let seen = h.barrier();
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, AgentEvent::Detected { .. })),
        "{seen:?}"
    );
}

/// The same process with a session file of another start (a reused pid) is no claude.
#[test]
fn a_session_file_of_a_reused_pid_identifies_nothing() {
    let fx = fixture();
    let pid = 4_000_002;
    fs::write(
        fx.config.join(format!("sessions/{pid}.json")),
        format!(r#"{{"pid":{pid},"procStart":"76","sessionId":"s-9"}}"#),
    )
    .unwrap();
    let p = procs("npm exec @anthr");
    p.add(ForegroundProcess {
        pid,
        name: "cc".into(),
        start_ticks: 77,
        ..ForegroundProcess::default()
    });
    let mut h = fx.start(&MemStore::default(), None, p);
    h.claude_in(1);
    let seen = h.barrier();
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, AgentEvent::Detected { .. })),
        "{seen:?}"
    );
}

/// A search that finds no transcript says "nothing was said" only if it could look into every project folder.
#[test]
fn a_linked_project_folder_leaves_open_whether_a_session_has_a_conversation() {
    for linked in [false, true] {
        let fx = fixture();
        fs::remove_file(&fx.transcript).ok();
        let projects = fx.transcript.ancestors().nth(2).unwrap();
        let elsewhere = projects.with_file_name("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        if linked {
            fs::write(elsewhere.join("s-1.jsonl"), bash_line(2)).unwrap();
            std::os::unix::fs::symlink(&elsewhere, projects.join("-another")).unwrap();
        }
        let mut h = fx.start(&MemStore::default(), None, procs("claude"));
        h.claude_in(1);
        let mut seen = h.collect_until("Session s-1", |e| session(e, "s-1"));
        seen.extend(h.barrier());
        let none = seen
            .iter()
            .any(|e| matches!(e, AgentEvent::Conversation { exists: false, .. }));
        assert_eq!(none, !linked, "{seen:?}");
    }
}
