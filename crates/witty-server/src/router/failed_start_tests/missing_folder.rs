//! A folder that is missing: a reopened or restored terminal does not start, and is never tried in another folder; any
//! other opens in the home folder.

use std::sync::Arc;

use witty_core::{Effect, Launch, SavedLayout, SplitDir, TerminalId, WindowId, WorkspaceId};
use witty_protocol::convert::session_views;
use witty_protocol::{AttachTo, ServerMsg};
use witty_pty::testing::ScriptedSpawner;
use witty_term::ports::{
    AdoptSpec, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

use super::restore::{assert_whole, folders, saved, workspace};
use super::{
    Disk, GONE, Saves, assert_every_list_saved_is, attach, config_on, launching, open_window,
    reopen, three_closed, told, turn,
};
use crate::router::test_support::router_of;
use crate::router::{Router, Wake};

/// Starts scripted terminals; [`GONE`] is not a folder, as a real spawn finds before it starts anything.
struct NoSuchFolder {
    inner: Arc<ScriptedSpawner>,
    /// The program and folder of every start asked for.
    asked: parking_lot::Mutex<Vec<(String, Option<String>)>>,
}

impl NoSuchFolder {
    /// The starts asked for since the last call: program and folder.
    fn take_asked(&self) -> Vec<(String, Option<String>)> {
        std::mem::take(&mut *self.asked.lock())
    }
}

impl TerminalSpawner for NoSuchFolder {
    fn spawn(
        &self,
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.asked
            .lock()
            .push((spec.shell[0].clone(), spec.cwd.clone()));
        if spec.cwd.as_deref() == Some(GONE) {
            return Err(PtyError::NotAFolder {
                id,
                path: GONE.into(),
            });
        }
        self.inner.spawn(id, spec, sink)
    }

    fn adopt(
        &self,
        id: TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.inner.adopt(id, spec, sink)
    }
}

/// `program` in `folder`, as [`NoSuchFolder::take_asked`] lists it.
fn start(program: &str, folder: Option<&str>) -> (String, Option<String>) {
    (program.to_owned(), folder.map(str::to_owned))
}

/// A router on `disk` with the shell `sh`, the fallback shell `zsh` and a [`NoSuchFolder`].
fn router_on(disk: Disk) -> (Router, Arc<NoSuchFolder>, Saves) {
    let spawner = Arc::new(NoSuchFolder {
        inner: ScriptedSpawner::new(),
        asked: parking_lot::Mutex::default(),
    });
    let (mut cfg, saves) = config_on(disk);
    cfg.spawner = spawner.clone();
    cfg.settings.shell = vec!["sh".into()];
    cfg.settings.fallback_shells = vec![vec!["zsh".into()]];
    (router_of(cfg), spawner, saves)
}

/// [`three_closed`] and no layout.
fn closed_only() -> Disk {
    Disk {
        sessions: three_closed(),
        layout: SavedLayout::default(),
    }
}

/// The workspace window 1 shows.
fn shown(r: &Router) -> WorkspaceId {
    r.connections
        .workspace_of(WindowId::from(1))
        .expect("a workspace")
}

/// With a shell and with a launched command.
#[test]
fn a_reopen_into_a_missing_folder_keeps_the_record() {
    for launch in [None, Some(launching(&["deploy"]))] {
        let closed = three_closed();
        let (mut r, spawner, saves) = router_on(closed_only());
        let inbox = open_window(&mut r);
        spawner.take_asked();

        reopen(&mut r, 5, launch.clone());

        assert_eq!(
            spawner.take_asked(),
            [start("sh", Some(GONE))],
            "{launch:?}: one start, in its folder"
        );
        let told = told(&inbox);
        let [ServerMsg::Notice { text }, list] = told.as_slice() else {
            panic!("not a notice, then one list: {told:?}");
        };
        assert!(text.as_str().contains("/gone is not a folder"), "{text:?}");
        assert_eq!(*list, ServerMsg::ClosedSessions(session_views(&closed)));
        assert_eq!(r.model.recently_closed(), closed);
        assert_every_list_saved_is(&saves, &mut r, &closed);
    }
}

/// A window with no workspace (the Overview) is told why as well.
#[test]
fn an_empty_window_is_told_why_its_reopen_failed() {
    let closed = three_closed();
    let (mut r, _spawner, _saves) = router_on(closed_only());
    let inbox = attach(&mut r, 1, AttachTo::Overview);
    let _ = told(&inbox);

    reopen(&mut r, 5, None);

    let told = told(&inbox);
    let [ServerMsg::Notice { text }, list] = told.as_slice() else {
        panic!("not a notice, then one list: {told:?}");
    };
    assert!(text.as_str().contains("/gone is not a folder"), "{text:?}");
    assert_eq!(*list, ServerMsg::ClosedSessions(session_views(&closed)));
    assert_eq!(r.model.recently_closed(), closed);
}

#[test]
fn a_restore_into_a_missing_folder_records_each_session_once() {
    let disk = Disk {
        sessions: Vec::new(),
        layout: SavedLayout {
            workspaces: vec![
                workspace("lost", vec![saved("a", GONE), saved("b", GONE)], None),
                workspace("kept", vec![saved("c", "/w")], None),
            ],
        },
    };
    let (mut r, _spawner, saves) = router_on(disk.clone());
    r.restore_layouts();
    assert_whole(r.model.recently_closed(), &["a", "b"], r.now.unix);
    assert_eq!(r.terminals.len(), 1, "terminals running");
    turn(&mut r, Wake::Timeout);
    let disk = saves.applied_to(disk, &mut r);
    assert_eq!(folders(&disk.layout), [Some("/w".to_owned())]);

    let (mut again, _spawner, _saves) = router_on(disk.clone());
    again.restore_layouts();
    assert_eq!(again.model.recently_closed(), disk.sessions);
}

/// The tab's failed start ends the workspace, and its scratch terminal with it, before the scratch terminal's own start:
/// no shell starts for it at home, to be killed at once.
#[test]
fn a_tab_and_a_scratch_in_a_missing_folder_start_no_shell() {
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
    let (mut r, spawner, _saves) = router_on(disk);

    r.restore_layouts();

    assert_eq!(spawner.take_asked(), [start("sh", Some(GONE))]);
    assert!(r.terminals.is_empty(), "a terminal is held");
    assert_whole(r.model.recently_closed(), &["a", "scratch"], r.now.unix);
}

/// The one fallback shell is still there for a tab whose shell really cannot start.
#[test]
fn a_missing_folder_uses_up_no_fallback_shell() {
    let (mut r, spawner, _saves) = router_on(closed_only());
    let _inbox = open_window(&mut r);
    reopen(&mut r, 5, None);
    spawner.inner.refuse("sh");
    spawner.take_asked();

    let ws = shown(&r);
    let fx = r.model.new_tab(ws, None);
    r.apply(fx);

    assert_eq!(
        spawner.take_asked(),
        [start("sh", None), start("zsh", None)]
    );
    assert_eq!(r.terminals.len(), 2, "the tab did not start");
}

/// A reopen whose shell cannot start still falls back to another shell, in its folder only.
#[test]
fn a_reopen_falls_back_to_another_shell_in_its_folder() {
    let (mut r, spawner, _saves) = router_on(closed_only());
    let _inbox = open_window(&mut r);
    spawner.inner.refuse("sh");
    spawner.take_asked();

    reopen(&mut r, 9, None);

    assert_eq!(
        spawner.take_asked(),
        [start("sh", Some("/a")), start("zsh", Some("/a"))]
    );
    assert_eq!(r.terminals.len(), 2, "the session did not start");
    assert_eq!(r.model.recently_closed(), &three_closed()[1..]);
}

/// A window with no workspace (the Overview) is told that its shell fell back; the tray is not.
#[test]
fn an_empty_window_is_told_that_its_shell_fell_back() {
    let (mut r, spawner, _saves) = router_on(closed_only());
    let inbox = attach(&mut r, 1, AttachTo::Overview);
    let tray = attach(&mut r, 2, AttachTo::Tray { launch_token: None });
    spawner.inner.refuse("sh");
    let _ = (told(&inbox), told(&tray));

    reopen(&mut r, 9, None);

    assert_eq!(r.terminals.len(), 1, "the session did not start");
    let notices = |inbox| {
        let mut told = told(inbox);
        told.retain(|m| matches!(m, ServerMsg::Notice { .. }));
        told
    };
    let sent = notices(&inbox);
    let [ServerMsg::Notice { text }] = sent.as_slice() else {
        panic!("not one notice: {sent:?}");
    };
    assert!(text.as_str().contains("using zsh instead"), "{text:?}");
    assert_eq!(notices(&tray), [], "the tray");
}

#[test]
fn a_new_tab_a_split_and_a_launch_in_a_missing_folder_open_at_home() {
    type Open = fn(&mut Router, WorkspaceId, TerminalId) -> Vec<Effect>;
    let ways: [(&str, Open); 3] = [
        ("a new tab", |r, ws, _| {
            r.model.new_tab(ws, Some(GONE.to_owned()))
        }),
        ("a split", |r, ws, t| {
            r.model.split(ws, t, SplitDir::Right, Some(GONE.to_owned()))
        }),
        ("a launch", |r, ws, _| {
            let launch = Launch {
                command: vec!["htop".into()],
                ..Launch::default()
            };
            r.model.new_tab_with(ws, Some(GONE.to_owned()), launch)
        }),
    ];
    for (what, open) in ways {
        let (mut r, spawner, _saves) = router_on(closed_only());
        let _inbox = open_window(&mut r);
        spawner.take_asked();
        let ws = shown(&r);
        let first = r.terminals.ids().next().expect("the first terminal");

        let fx = open(&mut r, ws, first);
        r.apply(fx);

        assert_eq!(
            spawner.take_asked(),
            [start("sh", Some(GONE)), start("sh", None)],
            "{what}"
        );
        assert_eq!(r.terminals.len(), 2, "{what} did not start");
    }
}

#[test]
fn missing_folder_terminal_contract() {
    let spawner = NoSuchFolder {
        inner: ScriptedSpawner::new(),
        asked: parking_lot::Mutex::default(),
    };
    witty_pty::testing::conformance::spawner(&spawner, Some(&spawner.inner));
}
