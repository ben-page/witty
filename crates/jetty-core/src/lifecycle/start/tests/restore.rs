//! Restored terminals whose start fails.

use super::*;
use crate::saved::{SavedAgent, SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace};

fn saved_workspace(name: &str, leaves: Vec<SavedTerminal>) -> SavedWorkspace {
    SavedWorkspace {
        id: None,
        name: name.into(),
        renamed: false,
        repo: None,
        tabs: leaves
            .into_iter()
            .map(|t| SavedTab {
                id: None,
                tree: SavedPane::Leaf(t),
                focused: 0,
                custom_title: None,
            })
            .collect(),
        active_tab: 0,
        scratch: None,
        shown: false,
    }
}

fn titled(title: &str) -> SavedTerminal {
    SavedTerminal {
        title: title.into(),
        ..SavedTerminal::default()
    }
}

/// Restores `workspaces` into an empty model; returns the terminals to spawn, in order. An agent's resume command
/// is known, so a test sees that no record takes it for the command that ran.
fn restored(workspaces: Vec<SavedWorkspace>) -> (Model, Vec<TerminalId>) {
    let mut m = Model::new(Vec::new());
    let resume = |_: &AdapterId, _: &AgentSessionId| Some(vec!["claude".into(), "--resume".into()]);
    let fx = m.restore(SavedLayout { workspaces }, &[], &resume, UnixSeconds(50));
    (m, crate::lifecycle::test_support::spawned(&fx))
}

#[test]
fn a_failed_restore_records_the_saved_terminal_whole() {
    let agent = |session| {
        Some(SavedAgent {
            adapter: adapter(),
            session,
        })
    };
    let whole = SavedTerminal {
        id: Some(TerminalId::from(70)),
        cwd: Some("/w".into()),
        title: "build".into(),
        profile: Some("Ops".into()),
        agent: agent(Some(agent_session())),
        running: Some("make".into()),
        ..SavedTerminal::default()
    };
    let (mut m, ts) = restored(vec![saved_workspace("api", vec![whole, titled("ok")])]);
    m.start_known(ts[1]);
    let fx = m.drop_unstarted(ts[0], NOW);
    let [rec] = m.recently_closed() else {
        panic!("one record: {:?}", m.recently_closed());
    };
    let expected = SessionRecord {
        id: rec.id,
        cwd: Some("/w".into()),
        title: "build".into(),
        closed_at_unix: NOW,
        last_command: Some("make".into()),
        agent: Some(AgentSessionRef {
            adapter: adapter(),
            session: agent_session(),
        }),
        profile: Some("Ops".into()),
    };
    assert_eq!(*rec, expected);
    assert_eq!(count(&fx, &Effect::PersistRecentlyClosed), 1);
    let ws = m.detached()[0];
    assert_eq!(m.workspace(ws).unwrap().terminals(), [ts[1]]);

    // A lone leaf that fails: its record.
    let failed = |t: SavedTerminal| {
        let (mut m, ts) = restored(vec![saved_workspace("api", vec![t])]);
        m.drop_unstarted(ts[0], NOW);
        assert_eq!(m.recently_closed().len(), 1);
        m.recently_closed()[0].clone()
    };
    let htop = SavedTerminal {
        command: vec!["htop".into()],
        ..titled("top")
    };
    let commands = [
        (
            "held wins over running",
            SavedTerminal {
                held: Some("make watch".into()),
                running: Some("make".into()),
                ..titled("a")
            },
            Some("make watch"),
        ),
        (
            "the launch command, without a profile",
            htop.clone(),
            Some("htop"),
        ),
        (
            "no launch command with a profile",
            SavedTerminal {
                profile: Some("Top".into()),
                ..htop
            },
            None,
        ),
        (
            "held with an escape character is skipped",
            SavedTerminal {
                held: Some("rm\u{1b}[2J".into()),
                running: Some("make".into()),
                ..titled("b")
            },
            Some("make"),
        ),
    ];
    for (case, t, command) in commands {
        assert_eq!(failed(t).last_command.as_deref(), command, "{case}");
    }
    let sessionless = SavedTerminal {
        agent: agent(None),
        ..titled("c")
    };
    assert_eq!(failed(sessionless).agent, None);
}

#[test]
fn a_failed_scratch_terminal_of_a_restore_is_recorded() {
    let ws = SavedWorkspace {
        scratch: Some(titled("scratch")),
        ..saved_workspace("api", vec![titled("tab")])
    };
    let (mut m, ts) = restored(vec![ws]);
    m.drop_unstarted(ts[1], NOW);
    assert_eq!(m.recently_closed().len(), 1);
    assert_eq!(m.recently_closed()[0].title, "scratch");
    let wk = m.workspace(m.detached()[0]).unwrap();
    assert_eq!(wk.terminals(), [ts[0]]);
    assert!(wk.scratch.is_none());
}

#[test]
fn failed_terminals_of_a_restore_are_listed_most_recently_used_first() {
    let (mut m, ts) = restored(vec![
        saved_workspace("old", vec![titled("old-1"), titled("old-2")]),
        saved_workspace("recent", vec![titled("recent-1")]),
    ]);
    let mut last = Vec::new();
    for t in ts {
        last = m.drop_unstarted(t, NOW);
    }
    let titles: Vec<&str> = m
        .recently_closed()
        .iter()
        .map(|r| r.title.as_str())
        .collect();
    assert_eq!(titles, ["recent-1", "old-2", "old-1"]);
    assert_eq!(m.workspaces().count(), 0);
    assert_eq!(count(&last, &Effect::ServerMayExit), 1);
}

#[test]
fn only_a_restored_terminal_that_is_started_again_has_a_session_to_put_back() {
    let leaf = |id: u64, title: &str| SavedTerminal {
        id: Some(TerminalId::from(id)),
        ..titled(title)
    };
    let saved = SavedLayout {
        workspaces: vec![saved_workspace(
            "api",
            vec![leaf(70, "taken over"), leaf(71, "fresh"), leaf(72, "ok")],
        )],
    };
    let mut m = Model::new(Vec::new());
    let adopted = TerminalId::from(70);
    // Reserving: the fresh shells get new ids, and their sessions go back all the same.
    let fx = m.restore_reserving(saved, &[adopted], &|_, _| None, UnixSeconds(50));
    let fresh = spawned(&fx);
    assert_ne!(fresh, TerminalId::from(71));
    m.drop_unstarted(adopted, NOW);
    assert_eq!(m.recently_closed(), []);
    m.drop_unstarted(fresh, NOW);
    assert_eq!(m.recently_closed().len(), 1);
    assert_eq!(m.recently_closed()[0].title, "fresh");
}
