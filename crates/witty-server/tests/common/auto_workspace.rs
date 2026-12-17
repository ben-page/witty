//! The auto workspace per repo tests' server and windows: a fake context service mapping two folders to repos `a` and
//! `b`, on scripted terminals.
//!
//! The fake context service answers on the router's thread, into the inbox a
//! `Sync` goes through: [`settle`] waits for one round of answers.

// Wire structs are filled from `Default`, then the fields a case needs are set.
#![allow(clippy::field_reassign_with_default)]

use std::collections::HashMap;
use std::sync::Arc;

use witty_core::{Branch, GitContext, RepoId, TerminalContext};
use witty_protocol::{
    ClientMsg, ClientPrefs, LaunchCwd, LaunchPlace, LaunchSpec, SplitDir, TerminalId,
    WindowModeView, WorkspaceId, WorkspaceSummary, WorkspaceView,
};
use witty_pty::testing::ScriptedSpawner;
use tempfile::TempDir;

use super::{
    ClientOptions, FakeContext, FakeGate, FakeLog, FakeMap, TestClient, TestServer, active_terms,
    canonical_tempdir, leaves,
};

/// Waits until the router has handled everything `c` sent and the context
/// answers that caused: the fake answers into the router's inbox while the
/// router handles a lookup, so an answer to a lookup made before the first
/// `Sync` is handled before the second.
pub fn settle(c: &mut TestClient) {
    c.sync();
    c.sync();
}

/// A git context for the repository named `name` rooted at `root`.
pub fn git(root: &str, name: &str, branch: &str) -> TerminalContext {
    TerminalContext {
        git: Some(GitContext {
            repo: RepoId::new(repo_id(root)),
            repo_name: name.to_owned(),
            worktree: Some(root.to_owned()),
            branch: Branch::Named(branch.to_owned()),
        }),
    }
}

/// The repo id the fake gives the repository rooted at `root`.
pub fn repo_id(root: &str) -> String {
    format!("{root}/.git")
}

/// A server whose fake context service maps folder `a` to repo `a` and
/// folder `b` to repo `b`; `c` is in no repository.
pub struct Rig {
    pub server: TestServer,
    pub spawner: Arc<ScriptedSpawner>,
    pub log: FakeLog,
    pub map: FakeMap,
    pub gate: FakeGate,
    pub a: String,
    pub b: String,
    pub c: String,
    _dirs: [TempDir; 3],
}

pub fn rig(answer_probes: bool) -> Rig {
    rig_with(answer_probes, false)
}

/// Like [`rig`]; with `hold`, answers about terminals wait until the test
/// opens the gate.
pub fn rig_with(answer_probes: bool, hold: bool) -> Rig {
    let (da, a) = canonical_tempdir();
    let (db, b) = canonical_tempdir();
    let (dc, c) = canonical_tempdir();
    let (mut fake, log) = FakeContext::new(HashMap::from([
        (a.clone(), git(&a, "a", "main")),
        (b.clone(), git(&b, "b", "main")),
    ]));
    fake.answer_probes = answer_probes;
    let map = fake.map();
    let gate = fake.gate();
    if hold {
        gate.close();
    }
    let (server, spawner) = TestServer::scripted_with(move |cfg| cfg.context = Box::new(fake));
    Rig {
        server,
        spawner,
        log,
        map,
        gate,
        a,
        b,
        c,
        _dirs: [da, db, dc],
    }
}

pub fn spec_in(dir: &str) -> LaunchSpec {
    let mut spec = LaunchSpec::default();
    spec.cwd =
        LaunchCwd::Path(witty_protocol::WirePath::new(dir.to_owned()).expect("within the cap"));
    spec
}

/// Connects a window whose first terminal starts in `dir`; returns it and
/// that terminal.
pub fn connect_in(server: &TestServer, dir: &str) -> (TestClient, u64) {
    let mut c = server.connect_with(ClientOptions {
        launch: Some(spec_in(dir)),
        ..ClientOptions::default()
    });
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let t = active_terms(&ws)[0];
    (c, t)
}

pub fn set_prefs(c: &TestClient, mode: WindowModeView, auto: bool) {
    let mut p = ClientPrefs::default();
    p.window_mode = mode;
    p.auto_workspace_per_repo = auto;
    c.send(&ClientMsg::SetPrefs(p));
}

/// A window with auto workspace per repo on, started in `a`, once its
/// workspace adopted repo `a`; returns it, its terminal and that view.
pub fn adopted_window(rig: &Rig, mode: WindowModeView) -> (TestClient, u64, WorkspaceView) {
    let (mut c, t) = connect_in(&rig.server, &rig.a);
    set_prefs(&c, mode, true);
    let a_repo = repo_id(&rig.a);
    let view = c.wait_workspace(|w| w.repo.as_deref() == Some(a_repo.as_str()));
    (c, t, view)
}

pub fn launch_tab_in(c: &TestClient, dir: &str) {
    c.send(&ClientMsg::Launch {
        spec: spec_in(dir),
        place: LaunchPlace::NewTab,
    });
}

/// Client `c`'s latest list entry for workspace `id`.
pub fn entry(c: &TestClient, id: WorkspaceId) -> Option<WorkspaceSummary> {
    c.workspaces
        .as_ref()
        .and_then(|l| l.iter().find(|s| s.id == id).cloned())
}

/// Waits until `c`'s list holds an entry for `id` satisfying `cond`.
pub fn wait_entry(c: &mut TestClient, id: WorkspaceId, cond: impl Fn(&WorkspaceSummary) -> bool) {
    c.wait_until("workspace list entry", |c| {
        entry(c, id).as_ref().is_some_and(&cond)
    });
}

/// The repo a view shows for terminal `t`, if it has a git context.
pub fn repo_of(ws: &WorkspaceView, t: u64) -> Option<String> {
    ws.terminals
        .iter()
        .find(|v| v.id.0 == t)
        .and_then(|v| v.context.as_ref())
        .map(|c| c.repo.to_string())
}

/// Splits terminal `t` (shown by `c`) with a new pane starting in `dir`;
/// returns the new pane once `c`'s view shows it.
pub fn split_in(c: &mut TestClient, t: u64, dir: &str) -> u64 {
    c.send(&ClientMsg::Launch {
        spec: spec_in(dir),
        place: LaunchPlace::Split {
            term: TerminalId::from(t),
            dir: SplitDir::Right,
        },
    });
    let view = c.wait_workspace(|w| w.tabs.iter().any(|tab| leaves(tab).len() == 2));
    view.tabs
        .iter()
        .flat_map(leaves)
        .find(|p| *p != t)
        .expect("the new pane")
}
