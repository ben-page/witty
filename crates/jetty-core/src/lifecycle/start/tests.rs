use super::*;
use crate::agent::{AdapterId, AgentSessionId};
use crate::ids::{SessionId, WorkspaceId};
use crate::layout::SplitDir;
use crate::lifecycle::test_support::{ctx, first_terminal, two_windows, w};
use crate::model::Launch;
use crate::saved::{SavedAgent, SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace};
use crate::session::{AgentSessionRef, RECENTLY_CLOSED_CAP, SessionRecord};

const NOW: UnixSeconds = UnixSeconds(90);

fn count(fx: &[Effect], e: &Effect) -> usize {
    fx.iter().filter(|x| *x == e).count()
}

fn spawned(fx: &[Effect]) -> crate::ids::TerminalId {
    fx.iter()
        .find_map(|e| match e {
            Effect::SpawnTerminal { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap()
}

fn adapter() -> AdapterId {
    AdapterId::new("claude-code").expect("adapter id")
}

fn agent_session() -> AgentSessionId {
    AgentSessionId::new("s-1").expect("session id")
}

fn record(id: u64) -> SessionRecord {
    SessionRecord {
        id: SessionId::from(id),
        cwd: Some("/r/b".into()),
        title: format!("t{id}"),
        closed_at_unix: UnixSeconds(id),
        last_command: None,
        agent: None,
        profile: None,
    }
}

/// Records 9, 5 and 2, newest first; 5 has everything a record can have.
fn records() -> Vec<SessionRecord> {
    let whole = SessionRecord {
        title: "deploy".into(),
        last_command: Some("make deploy".into()),
        agent: Some(AgentSessionRef {
            adapter: adapter(),
            session: agent_session(),
        }),
        profile: Some("Ops".into()),
        ..record(5)
    };
    vec![record(9), whole, record(2)]
}

/// A model with `records` closed, and a workspace in window 1.
fn with_closed(records: Vec<SessionRecord>) -> (Model, WorkspaceId) {
    let mut m = Model::new(records);
    let (ws, _) = m.attach_window(w(1)).unwrap();
    (m, ws)
}

/// Reopens closed `id` in `ws` with a shell; returns its terminal.
fn reopen(m: &mut Model, ws: WorkspaceId, id: u64) -> TerminalId {
    let t = spawned(&m.reopen_closed(ws, SessionId::from(id), true, None));
    assert!(!closed_ids(m).contains(&id), "{id} is taken");
    t
}

/// Opens a tab in `ws` and closes it; returns the id of its record.
fn close_another(m: &mut Model, ws: WorkspaceId) -> u64 {
    let t = spawned(&m.new_tab(ws, None));
    m.close_terminal(t, UnixSeconds(60));
    closed_ids(m)[0]
}

fn closed_ids(m: &Model) -> Vec<u64> {
    m.recently_closed().iter().map(|r| r.id.get()).collect()
}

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
fn a_terminal_that_never_started_leaves_no_session() {
    let (mut m, a, _) = two_windows();
    let before = m.recently_closed().len();
    let tabs = m.workspace(a).unwrap().tabs.len();
    let active = m.workspace(a).unwrap().active_tab;
    let id = spawned(&m.new_tab(a, None));
    assert_eq!(m.workspace(a).unwrap().tabs.len(), tabs + 1);
    let fx = m.drop_unstarted(id, UnixSeconds(9));
    assert_eq!(m.recently_closed().len(), before);
    assert!(m.terminal(id).is_none());
    let wk = m.workspace(a).unwrap();
    assert_eq!(wk.tabs.len(), tabs);
    assert_eq!(wk.active_tab, active);
    assert!(fx.contains(&Effect::WorkspaceChanged(a)));
    assert!(!fx.contains(&Effect::PersistRecentlyClosed));
    assert!(!fx.iter().any(|e| matches!(e, Effect::KillTerminal(_))));
}

#[test]
fn the_unstarted_half_of_a_split_leaves_the_first_terminal_focused() {
    let (mut m, a, _) = two_windows();
    let t0 = first_terminal(&m, a);
    let id = spawned(&m.split(a, t0, SplitDir::Right, None));
    m.drop_unstarted(id, UnixSeconds(9));
    let tab = &m.workspace(a).unwrap().tabs[0];
    assert_eq!(tab.layout.terminals(), vec![t0]);
    assert_eq!(tab.focused, t0);
    assert_eq!(m.recently_closed().len(), 0);
}

#[test]
fn dropping_an_unknown_terminal_does_nothing() {
    let (mut m, a, _) = two_windows();
    let id = spawned(&m.new_tab(a, None));
    m.drop_unstarted(id, UnixSeconds(9));
    let before = m.saved_layout();
    assert_eq!(m.drop_unstarted(id, UnixSeconds(10)), vec![]);
    assert_eq!(m.saved_layout(), before);
}

#[test]
fn dropping_the_only_terminal_retires_the_workspace_without_a_record() {
    let (mut m, _, b) = two_windows();
    let t = first_terminal(&m, b);
    let fx = m.drop_unstarted(t, UnixSeconds(9));
    assert!(m.workspace(b).is_none());
    assert_eq!(
        count(
            &fx,
            &Effect::WorkspaceEnded {
                workspace: b,
                window: w(2)
            }
        ),
        1
    );
    assert_eq!(m.recently_closed().len(), 0);
    assert!(!fx.contains(&Effect::PersistRecentlyClosed));
    assert!(!fx.iter().any(|e| matches!(e, Effect::KillTerminal(_))));
}

#[test]
fn retiring_with_a_scratch_records_only_the_scratch() {
    let (mut m, _, b) = two_windows();
    m.toggle_scratch(b, None);
    let scratch = m.workspace(b).unwrap().scratch.unwrap().terminal;
    let t = first_terminal(&m, b);
    let fx = m.drop_unstarted(t, UnixSeconds(9));
    assert!(m.workspace(b).is_none());
    assert_eq!(m.recently_closed().len(), 1);
    assert_eq!(count(&fx, &Effect::PersistRecentlyClosed), 1);
    assert_eq!(count(&fx, &Effect::KillTerminal(scratch)), 1);
    assert_eq!(count(&fx, &Effect::KillTerminal(t)), 0);
}

#[test]
fn a_failed_reopen_puts_its_record_back_whole_and_in_place() {
    type Reopen = fn(&mut Model, WorkspaceId) -> Vec<Effect>;
    let ways: [(&str, Reopen); 3] = [
        ("reopen_closed", |m, ws| {
            m.reopen_closed(ws, SessionId::from(5), true, None)
        }),
        ("reopen_closed_in_repo", |m, _| {
            let git = ctx("/r/a").git.unwrap();
            m.reopen_closed_in_repo(&git, SessionId::from(5), true, None, NOW)
                .unwrap()
                .1
        }),
        ("reopen_closed_detached", |m, _| {
            m.reopen_closed_detached(SessionId::from(5), true, None, NOW)
                .unwrap()
                .1
        }),
    ];
    for (name, reopen) in ways {
        let (mut m, ws) = with_closed(records());
        let (terminals, workspaces) = (m.terminals.len(), m.workspaces().count());
        for round in 1..=3 {
            let case = format!("{name}, round {round}");
            let id = spawned(&reopen(&mut m, ws));
            assert_eq!(closed_ids(&m), [9, 2], "{case}");
            let fx = m.drop_unstarted(id, NOW);
            assert_eq!(m.recently_closed(), records(), "{case}");
            assert_eq!(m.terminals.len(), terminals, "{case}");
            assert_eq!(m.workspaces().count(), workspaces, "{case}");
            assert_eq!(count(&fx, &Effect::PersistRecentlyClosed), 1, "{case}");
            assert_eq!(count(&fx, &Effect::ServerMayExit), 0, "{case}");
        }
    }
}

#[test]
fn a_record_goes_back_to_its_place_though_another_session_closed() {
    let (mut m, ws) = with_closed(records());
    let t = reopen(&mut m, ws, 5);
    let new = close_another(&mut m, ws);
    m.drop_unstarted(t, NOW);
    assert_eq!(closed_ids(&m), [new, 9, 5, 2]);
}

#[test]
fn a_record_put_back_at_the_cap_evicts_the_oldest() {
    let full = || -> Vec<SessionRecord> { (1..=50).rev().map(record).collect() };
    assert_eq!(full().len(), RECENTLY_CLOSED_CAP);

    let (mut m, ws) = with_closed(full());
    let t = reopen(&mut m, ws, 25);
    m.drop_unstarted(t, NOW);
    assert_eq!(m.recently_closed(), full());

    // 25 is put back among newer and older ones; 1 is itself the oldest.
    for reopened in [25, 1] {
        let (mut m, ws) = with_closed(full());
        let t = reopen(&mut m, ws, reopened);
        let new = close_another(&mut m, ws);
        m.drop_unstarted(t, NOW);
        let expected: Vec<u64> = std::iter::once(new).chain((2..=50).rev()).collect();
        assert_eq!(closed_ids(&m), expected, "reopened {reopened}");
    }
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

#[test]
fn once_the_start_is_known_nothing_is_put_back() {
    let (mut m, ws) = with_closed(records());
    let t = reopen(&mut m, ws, 5);
    m.start_known(t);
    let fx = m.drop_unstarted(t, NOW);
    assert_eq!(closed_ids(&m), [9, 2]);
    assert_eq!(count(&fx, &Effect::PersistRecentlyClosed), 0);
    m.start_known(t);
    assert!(m.terminal(t).is_none(), "an unknown terminal is ignored");
}

#[test]
fn a_program_that_failed_at_start_puts_the_original_back_once() {
    let launch = || Launch {
        command: vec!["gone".into()],
        profile: Some("Ops".into()),
        ..Launch::default()
    };
    let (mut m, ws) = with_closed(records());
    let t = spawned(&m.reopen_closed(ws, SessionId::from(5), true, Some(launch())));
    let fx = m.failed_at_start(t, NOW);
    assert_eq!(m.recently_closed(), records());
    assert_eq!(count(&fx, &Effect::PersistRecentlyClosed), 1);

    // A terminal that was not reopened: two equal models, one told of an ordinary exit.
    let fresh = || {
        let (mut m, ws) = with_closed(records());
        let t = spawned(&m.new_tab_with(ws, Some("/a".into()), launch()));
        (m, t)
    };
    let ((mut failed, t), (mut exited, same)) = (fresh(), fresh());
    assert_eq!(t, same);
    assert_eq!(
        failed.failed_at_start(t, NOW),
        exited.terminal_exited(t, NOW)
    );
    assert_eq!(failed.recently_closed(), exited.recently_closed());
    assert_eq!(failed.recently_closed().len(), records().len() + 1);
}

#[test]
fn closing_a_reopened_terminal_records_it_as_any_close() {
    type End = fn(&mut Model, TerminalId) -> Vec<Effect>;
    let ways: [(&str, End); 3] = [
        ("close_terminal", |m, t| m.close_terminal(t, NOW)),
        ("terminal_exited", |m, t| m.terminal_exited(t, NOW)),
        ("quit_all", |m, _| m.quit_all(NOW)),
    ];
    for (name, end) in ways {
        let (mut m, ws) = with_closed(records());
        let t = reopen(&mut m, ws, 5);
        m.set_title(t, "renamed".into());
        end(&mut m, t);
        let new = m
            .recently_closed()
            .iter()
            .find(|r| r.title == "renamed")
            .expect(name);
        assert!(new.id.get() > 9, "{name}: a new record");
        assert_eq!(new.closed_at_unix, NOW, "{name}");
        assert!(!closed_ids(&m).contains(&5), "{name}");
    }
}
