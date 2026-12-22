//! The same for a restore at start: its tabs, and a workspace's scratch terminal.

use witty_core::{
    SavedAgent, SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace, SessionRecord,
    UnixSeconds,
};

use super::{Disk, GONE, adapter, agent_session, config_on, record, router_on, turn};
use crate::router::Wake;
use crate::router::test_support::RouterHarness;

/// A saved terminal titled `title` in `cwd` with a profile, an agent session and a running command.
pub(super) fn saved(title: &str, cwd: &str) -> SavedTerminal {
    SavedTerminal {
        cwd: Some(cwd.to_owned()),
        title: title.to_owned(),
        profile: Some("Ops".into()),
        agent: Some(SavedAgent {
            adapter: adapter(),
            session: Some(agent_session()),
        }),
        running: Some(format!("make {title}")),
        ..SavedTerminal::default()
    }
}

/// A saved workspace of one tab for each of `tabs`, and `scratch`.
pub(super) fn workspace(
    name: &str,
    tabs: Vec<SavedTerminal>,
    scratch: Option<SavedTerminal>,
) -> SavedWorkspace {
    SavedWorkspace {
        id: None,
        name: name.to_owned(),
        renamed: true,
        directory: None,
        repo: None,
        tabs: tabs
            .into_iter()
            .map(|t| SavedTab {
                layers: Vec::new(),
                id: None,
                content: witty_core::TabContent::Terminals {
                    layout: SavedPane::Leaf(t),
                    focused: 0,
                },
                custom_title: None,
            })
            .collect(),
        active_tab: 0,
        scratch,
        shown: false,
    }
}

/// `records` without their ids, by title: each must be a [`saved`] terminal in [`GONE`], whole, closed at `at`.
pub(super) fn assert_whole(records: &[SessionRecord], titles: &[&str], at: UnixSeconds) {
    let mut got = records.to_vec();
    got.sort_by(|a, b| a.title.cmp(&b.title));
    let expected: Vec<SessionRecord> = got
        .iter()
        .zip(titles)
        .map(|(r, title)| SessionRecord {
            id: r.id,
            title: (*title).to_owned(),
            closed_at_unix: at,
            last_command: Some(format!("make {title}")),
            ..record(0, GONE)
        })
        .collect();
    assert_eq!(records.len(), titles.len(), "{records:?}");
    assert_eq!(got, expected);
}

/// The folders of every tab's terminals in `layout`.
pub(super) fn folders(layout: &SavedLayout) -> Vec<Option<String>> {
    layout
        .workspaces
        .iter()
        .flat_map(|w| &w.tabs)
        .flat_map(|t| t.terminals())
        .map(|t| t.cwd.clone())
        .collect()
}

/// A busy start may make the router listen before all the saved shells have
/// started. More than fit in Recently closed must survive that transition.
#[test]
fn an_elapsed_restore_budget_keeps_every_unattempted_session() {
    let disk = Disk {
        sessions: Vec::new(),
        layout: SavedLayout {
            workspaces: (0..55)
                .map(|i| workspace(&format!("saved{i}"), vec![saved("tab", "/w")], None))
                .collect(),
        },
    };
    let (mut r, _saves) = router_on(disk.clone());
    let fx = r.model.restore(disk.layout, &[], &|_, _| None, r.now.unix);
    r.starts.begin_restore(std::time::Duration::ZERO);
    r.apply(fx);
    r.starts.end_restore();
    assert!(r.terminals.is_empty());
    assert_eq!(r.model.recently_closed(), []);
    assert_eq!(folders(&r.model.saved_layout()).len(), 55);
    for started in 1..=55 {
        turn(&mut r, Wake::Timeout);
        assert_eq!(r.terminals.len(), started);
    }
    assert_eq!(r.model.recently_closed(), []);
}

/// Two saved terminals cannot start: each is recorded once, whole, and the layouts saved in the next turn no longer
/// name them, so a server started from what was saved records nothing more. The same when nothing else is saved, so no
/// terminal that did start asks for that save.
#[test]
fn a_restore_that_cannot_start_records_each_session_once() {
    for kept in [&["/w"][..], &[]] {
        let mut workspaces = vec![workspace(
            "lost",
            vec![saved("a", GONE), saved("b", GONE)],
            None,
        )];
        workspaces.extend(
            kept.iter()
                .map(|cwd| workspace("kept", vec![saved("c", cwd)], None)),
        );
        let disk = Disk {
            sessions: Vec::new(),
            layout: SavedLayout { workspaces },
        };

        let (mut r, saves) = router_on(disk.clone());
        r.restore_layouts();
        assert_whole(r.model.recently_closed(), &["a", "b"], r.now.unix);
        assert_eq!(r.terminals.len(), kept.len(), "terminals running");
        turn(&mut r, Wake::Timeout);
        let disk = saves.applied_to(disk, &mut r);
        let kept: Vec<_> = kept.iter().map(|c| Some((*c).to_owned())).collect();
        assert_eq!(folders(&disk.layout), kept, "the layouts saved");
        assert_eq!(disk.sessions, r.model.recently_closed());

        let (mut again, saves) = router_on(disk.clone());
        again.restore_layouts();
        turn(&mut again, Wake::Timeout);
        assert_eq!(again.model.recently_closed(), disk.sessions);
        let after = saves.applied_to(disk.clone(), &mut again);
        assert_eq!(after.sessions, disk.sessions, "recorded again");
    }
}

/// The last tab's failed start ends the workspace before the scratch terminal's own start is known.
#[test]
fn a_tab_and_a_scratch_that_cannot_start_are_each_recorded_once() {
    let disk = Disk {
        sessions: Vec::new(),
        layout: SavedLayout {
            workspaces: vec![workspace(
                "lost",
                vec![saved("a", GONE)],
                Some(saved("scratch", GONE)),
            )],
        },
    };
    let (mut r, saves) = router_on(disk.clone());

    r.restore_layouts();
    turn(&mut r, Wake::Timeout);

    assert_eq!(r.model.workspaces().count(), 0, "a workspace came back");
    assert!(r.terminals.is_empty(), "a terminal is held");
    assert_whole(r.model.recently_closed(), &["a", "scratch"], r.now.unix);
    let disk = saves.applied_to(disk, &mut r);
    assert_whole(&disk.sessions, &["a", "scratch"], r.now.unix);
    assert!(disk.layout.workspaces.is_empty(), "{:?}", disk.layout);
}

/// Once a restored scratch terminal started, it is recorded as it is when it ends, not as it was saved.
#[test]
fn a_restored_scratch_that_started_is_recorded_as_it_is_now() {
    let (cfg, _saves) = config_on(Disk {
        sessions: Vec::new(),
        layout: SavedLayout {
            workspaces: vec![workspace(
                "both",
                vec![saved("a", "/w")],
                Some(saved("as saved", "/w")),
            )],
        },
    });
    let mut h = RouterHarness::new(cfg);
    h.r.restore_layouts();
    let (tab, scratch) = {
        let ws = h.r.model.workspaces().next().expect("the workspace");
        let scratch = ws.scratch.as_ref().expect("its scratch").terminal;
        (ws.tabs[0].terminals()[0], scratch)
    };

    h.terminal(scratch).output(b"\x1b]2;as it is now\x07");
    h.tick(RouterHarness::at(1));
    h.terminal(tab).exit(Some(0));
    h.tick(RouterHarness::at(2));

    let titles: Vec<&str> =
        h.r.model
            .recently_closed()
            .iter()
            .map(|r| r.title.as_str())
            .collect();
    assert_eq!(titles.len(), 2, "{titles:?}");
    assert!(titles.contains(&"as it is now"), "{titles:?}");
}

/// A transient failure of the first Recently closed write must not remove the only copy of a
/// session that failed to start. A second restart must not add the same record again.
#[test]
fn a_failed_recent_write_keeps_a_restored_session_recoverable() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use witty_core::{SessionStore, StoreError};

    struct FailOnce {
        store: Box<dyn SessionStore>,
        failed: AtomicBool,
    }

    impl SessionStore for FailOnce {
        fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
            self.store.load()
        }

        fn save(&self, records: &[SessionRecord]) -> Result<(), StoreError> {
            if !self.failed.swap(true, Ordering::Relaxed) {
                return Err(StoreError::Io {
                    action: "write",
                    path: "recently-closed.json".into(),
                    source: Box::new(std::io::Error::other("injected failure")),
                });
            }
            self.store.save(records)
        }
    }

    let disk = Disk {
        sessions: Vec::new(),
        layout: SavedLayout {
            workspaces: vec![workspace("lost", vec![saved("a", GONE)], None)],
        },
    };
    let (mut cfg, saves) = config_on(disk.clone());
    cfg.store = Box::new(FailOnce {
        store: cfg.store,
        failed: AtomicBool::new(false),
    });
    cfg.spawner = super::NeverStarts::new();
    let mut r = super::router_of(cfg);
    r.restore_layouts();
    turn(&mut r, Wake::Timeout);
    assert_whole(r.model.recently_closed(), &["a"], r.now.unix);
    let disk = saves.applied_to(disk, &mut r);
    assert!(
        !disk.sessions.is_empty() || !disk.layout.workspaces.is_empty(),
        "session missing from both stores"
    );

    let (mut again, saves) = router_on(disk.clone());
    again.restore_layouts();
    turn(&mut again, Wake::Timeout);
    let disk = saves.applied_to(disk, &mut again);
    assert_eq!(disk.sessions, r.model.recently_closed());
    assert!(
        disk.layout.workspaces.is_empty(),
        "removed from the layouts after recovery"
    );
    let (mut twice, _) = router_on(disk.clone());
    twice.restore_layouts();
    turn(&mut twice, Wake::Timeout);
    assert_eq!(twice.model.recently_closed(), disk.sessions);
}
