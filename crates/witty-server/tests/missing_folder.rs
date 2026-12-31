//! Missing folders on a real PTY, and blocked starts on scripted terminals.

#![allow(clippy::expect_used)]

mod common;

use common::{
    LIVENESS, TestServer, attach, canonical_tempdir, flush, poll_until, script, type_reaches,
};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::sync::Arc;
use witty_core::{SessionId, SessionRecord, SessionStore, UnixSeconds};
use witty_persist::JsonSessionStore;
use witty_protocol::ClientMsg;
use witty_protocol::{LaunchCwd, LaunchPlace, LaunchSpec, WirePath};
use witty_pty::testing::ScriptedSpawner;
use witty_server::Intervals;
use witty_term::ports::{
    AdoptSpec, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

#[test]
fn a_reopen_into_a_removed_folder_keeps_the_entry() {
    let removed = tempfile::tempdir().expect("a folder");
    let folder = removed.path().to_string_lossy().into_owned();
    removed.close().expect("remove the folder");
    let state = tempfile::tempdir().expect("state dir");
    JsonSessionStore::new(state.path())
        .save(&[SessionRecord {
            id: SessionId::from(1),
            cwd: Some(folder.clone()),
            title: "deploy".into(),
            closed_at_unix: UnixSeconds(1),
            last_command: Some("make deploy".into()),
            agent: None,
            profile: None,
        }])
        .expect("save the closed session");
    let server = TestServer::start_with_state(state.path());
    let (mut c, _) = attach(&server);
    c.wait_until("the closed session", |c| {
        c.closed.as_ref().is_some_and(|v| v.len() == 1)
    });
    let entry = c.closed.clone().expect("the list");

    c.send(&ClientMsg::ReopenClosed {
        session: entry[0].id,
        rerun: true,
        launch: None,
    });
    flush(&mut c);

    let expected = format!("{folder} is not a folder");
    assert!(
        c.notices.iter().any(|n| n.contains(&expected)),
        "{:?}",
        c.notices
    );
    assert_eq!(c.closed, Some(entry), "the entry is gone or changed");
    assert_eq!(c.workspace.as_ref().map(|w| w.tabs.len()), Some(1));
}

/// Stop just before the selected folder is checked, or once it has been
/// checked but the call to spawn has not returned a handle to the router.
struct StalledStart {
    scripts: Arc<ScriptedSpawner>,
    folder: String,
    after_check: bool,
    entered: Sender<witty_core::TerminalId>,
    release: Receiver<()>,
}

impl TerminalSpawner for StalledStart {
    fn spawn(
        &self,
        id: witty_core::TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        if spec.cwd.as_deref() == Some(self.folder.as_str()) {
            if self.after_check {
                assert!(std::path::Path::new(&self.folder).is_dir());
            }
            self.entered.send(id).expect("the test is waiting");
            let _ = self.release.recv();
        }
        self.scripts.spawn(id, spec, sink)
    }

    fn adopt(
        &self,
        id: witty_core::TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.scripts.adopt(id, spec, sink)
    }
}

#[derive(Clone, Copy)]
enum WhileHeld {
    Type,
    Timeout,
    Quit,
}

fn check_other_window(after_check: bool, action: WhileHeld) {
    let (_dir, folder) = canonical_tempdir();
    let (entered, waiting) = bounded(1);
    let (gate, release) = bounded(0);
    let scripts = ScriptedSpawner::new();
    let (server, _) = TestServer::scripted_with(|cfg| {
        cfg.spawner = Arc::new(StalledStart {
            scripts: scripts.clone(),
            folder: folder.clone(),
            after_check,
            entered,
            release,
        });
        if matches!(action, WhileHeld::Timeout) {
            // Production's: the limit is what is checked.
            cfg.intervals.start_wait = Intervals::default().start_wait;
        }
    });
    // Unblock the spawn before server shutdown even when Sync fails.
    let unblock = gate;
    let (mut first, _) = attach(&server);
    let (mut second, other) = attach(&server);
    first.send(&ClientMsg::Launch {
        spec: LaunchSpec {
            cwd: LaunchCwd::Path(WirePath::new(folder).expect("short path")),
            ..LaunchSpec::default()
        },
        place: LaunchPlace::NewTab,
    });
    let id = waiting.recv_timeout(LIVENESS).expect("the start is held");
    match action {
        WhileHeld::Type => {
            script(&scripts, other).output(b"\x1b]2;alive\x07");
            second.wait_workspace(|ws| ws.tabs[0].title.as_str() == "alive");
            script(&scripts, other).output(b"\x1b]2;still alive\x07");
            second.wait_workspace(|ws| ws.tabs[0].title.as_str() == "still alive");
            type_reaches(&mut second, &scripts, other, "working");
            drop(unblock);
            first.wait_workspace(|w| w.tabs.len() == 2);
            first.sync();
            assert_eq!(scripts.terminal(id).expect("started").kills(), 0);
            return;
        }
        WhileHeld::Timeout => {
            first.sync();
            assert_eq!(first.workspace.as_ref().map(|ws| ws.tabs.len()), Some(1));
            assert!(first.notices.iter().any(|n| n.contains("timed out")));
            type_reaches(&mut second, &scripts, other, "working");
        }
        WhileHeld::Quit => {
            second.send(&ClientMsg::QuitAll);
            second.wait_eof();
        }
    }
    drop(unblock);
    poll_until("the late result was killed", || {
        scripts.terminal(id).is_some_and(|t| t.kills() == 1)
    });
    assert_eq!(
        scripts.specs().iter().filter(|(t, _)| *t == id).count(),
        1,
        "a late launch must never be retried at home or in another shell"
    );
}

#[test]
fn a_stuck_folder_check_does_not_stop_another_window() {
    check_other_window(false, WhileHeld::Type);
}

#[test]
fn a_stuck_spawn_after_a_successful_folder_check_does_not_stop_another_window() {
    check_other_window(true, WhileHeld::Type);
}

#[test]
fn a_timed_out_start_never_retries_and_kills_a_late_success() {
    check_other_window(true, WhileHeld::Timeout);
}

#[test]
fn quitting_abandons_an_unfinished_start_and_kills_a_late_success() {
    check_other_window(false, WhileHeld::Quit);
}

#[test]
fn stalled_start_terminal_contract() {
    let spawner = StalledStart {
        scripts: ScriptedSpawner::new(),
        folder: "/held".into(),
        after_check: false,
        entered: bounded(1).0,
        release: bounded(0).1,
    };
    witty_pty::testing::conformance::spawner(&spawner, Some(&spawner.scripts));
}
