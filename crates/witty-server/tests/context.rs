//! Terminal context end to end, with a fake context service: a lookup when a
//! terminal's folder changes (start, OSC 7, a `cd` seen through `/proc`), a
//! refresh at each prompt, forgetting closed and exited terminals, and the
//! answers in workspace views.

#![allow(clippy::expect_used)]
// Tests fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]
mod common;

use std::collections::HashMap;

use common::{
    Call, FakeContext, FakeLog, LIVENESS, TestServer, attach, canonical_tempdir, leaves, osc7,
};
use witty_core::{Branch, ContextKey, GitContext, RepoId, TerminalContext};
use witty_protocol::{
    BranchView, ClientMsg, LaunchCwd, LaunchPlace, LaunchSpec, TerminalId, WorkspaceView,
};

/// A git context for the repository at `root`, on `branch`.
fn git(root: &str, branch: &str) -> TerminalContext {
    TerminalContext {
        git: Some(GitContext {
            repo: RepoId::new(format!("{root}/.git")),
            repo_name: root.rsplit('/').next().unwrap_or(root).to_owned(),
            worktree: Some(root.to_owned()),
            branch: Branch::Named(branch.to_owned()),
        }),
    }
}

/// A server whose context service is a [`FakeContext`] answering from `map`,
/// and the log of what the router asked it.
fn server(map: HashMap<String, TerminalContext>) -> (TestServer, FakeLog) {
    let (fake, log) = FakeContext::new(map);
    let server = TestServer::start_with_config(move |c| c.context = Box::new(fake));
    (server, log)
}

/// The branch a view shows for terminal `t`, if it has a context.
fn branch_of(ws: &WorkspaceView, t: u64) -> Option<BranchView> {
    ws.terminals
        .iter()
        .find(|v| v.id.0 == t)
        .and_then(|v| v.context.as_ref())
        .map(|c| c.branch.clone())
}

fn named(b: &str) -> BranchView {
    BranchView::Named(witty_protocol::WireName::cut(b))
}

fn locate(t: u64, cwd: &str) -> Call {
    Call::Locate(
        ContextKey::Terminal(witty_core::TerminalId::from(t)),
        cwd.to_owned(),
    )
}

/// Opens a second tab (so closing it keeps the window) and returns its terminal.
fn second_tab(c: &mut common::TestClient) -> u64 {
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    leaves(&ws.tabs[1])[0]
}

#[test]
fn context_reaches_the_workspace_view() {
    let (_d, dir) = canonical_tempdir();
    let (server, _log) = server(HashMap::from([(dir.clone(), git(&dir, "main"))]));
    let (mut c, _) = attach(&server);
    let mut spec = LaunchSpec::default();
    spec.cwd = LaunchCwd::Path(witty_protocol::WirePath::new(dir.clone()).expect("within the cap"));
    c.send(&ClientMsg::Launch {
        spec,
        place: LaunchPlace::NewTab,
    });
    let ws = c.wait_workspace(|w| {
        w.tabs.len() == 2 && branch_of(w, leaves(&w.tabs[1])[0]) == Some(named("main"))
    });
    let t = leaves(&ws.tabs[1])[0];
    let ctx = ws
        .terminals
        .iter()
        .find(|v| v.id.0 == t)
        .and_then(|v| v.context.clone())
        .expect("context");
    assert_eq!(ctx.repo, format!("{dir}/.git"));
    assert_eq!(ctx.worktree.as_deref(), Some(dir.as_str()));
    assert_eq!(ws.repo, None, "no repo workspace yet");
}

#[test]
fn osc7_cd_updates_the_context() {
    let (_b, b) = canonical_tempdir();
    let (_o, other) = canonical_tempdir();
    let (server, log) = server(HashMap::from([
        (b.clone(), git(&b, "topic")),
        (other.clone(), git(&other, "other")),
    ]));
    let (mut c, t) = attach(&server);
    c.type_str(t, &osc7(&b));
    assert!(
        log.wait_for(|calls| calls.contains(&locate(t, &b)), LIVENESS),
        "no locate for the reported folder: {:?}",
        log.calls()
    );
    c.wait_workspace(|w| branch_of(w, t) == Some(named("topic")));

    // The same folder again asks nothing. The router handles a terminal's
    // events in order, so once the next report's lookup is logged, the
    // repeated one has been handled.
    c.type_str(t, &osc7(&b));
    c.type_str(t, &osc7(&other));
    assert!(
        log.wait_for(|calls| calls.contains(&locate(t, &other)), LIVENESS),
        "no locate for the second folder: {:?}",
        log.calls()
    );
    assert_eq!(log.locates_of(&b), 1, "{:?}", log.calls());
    c.wait_workspace(|w| branch_of(w, t) == Some(named("other")));
}

/// The folder read when a terminal starts and the one its shell then reports are one question.
#[test]
fn a_new_terminal_is_located_once() {
    let (_d, dir) = canonical_tempdir();
    let (_o, other) = canonical_tempdir();
    let (server, log) = server(HashMap::new());
    let (mut c, _) = attach(&server);
    let mut spec = LaunchSpec::default();
    spec.cwd = LaunchCwd::Path(witty_protocol::WirePath::new(dir.clone()).expect("within the cap"));
    c.send(&ClientMsg::Launch {
        spec,
        place: LaunchPlace::NewTab,
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let t = leaves(&ws.tabs[1])[0];
    // With a prompt in the same output, so its refresh tells that the report is handled.
    c.type_str(
        t,
        &format!("printf '\\033]7;file://localhost{dir}\\007\\033]133;A\\007'\n"),
    );
    let refresh = Call::Refresh(witty_core::TerminalId::from(t));
    assert!(
        log.wait_for(|calls| calls.contains(&refresh), LIVENESS),
        "no refresh: {:?}",
        log.calls()
    );
    c.type_str(t, &osc7(&other));
    assert!(
        log.wait_for(|calls| calls.contains(&locate(t, &other)), LIVENESS),
        "no locate for the next folder: {:?}",
        log.calls()
    );
    assert_eq!(log.locates_of(&dir), 1, "{:?}", log.calls());
}

#[test]
fn proc_observed_cd_is_located() {
    let (_d, dir) = canonical_tempdir();
    let (server, log) = server(HashMap::from([(dir.clone(), git(&dir, "main"))]));
    let (mut c, t) = attach(&server);
    // `/bin/sh` without integration reports no folder: only `/proc` sees it.
    c.type_str(t, &format!("cd '{dir}'; echo CD-$((1+1))\n"));
    c.wait_screen(t, "CD-2");
    assert!(
        log.wait_for(|calls| calls.contains(&locate(t, &dir)), LIVENESS),
        "no locate within {LIVENESS:?}: {:?}",
        log.calls()
    );
    c.wait_workspace(|w| branch_of(w, t) == Some(named("main")));
}

#[test]
fn detached_terminal_cd_is_located() {
    let (_d, dir) = canonical_tempdir();
    let (_f, flag_dir) = canonical_tempdir();
    let flag = format!("{flag_dir}/go");
    let (server, log) = server(HashMap::from([(dir.clone(), git(&dir, "main"))]));
    let (mut c, t) = attach(&server);
    let ws = c.wait_workspace(|w| !w.tabs.is_empty()).id;
    // The shell waits for the flag, then `cd`s: it reports no folder, so
    // only `/proc` sees it, and by then no window shows the terminal.
    c.type_str(
        t,
        &format!("while [ ! -e '{flag}' ]; do sleep 0.1; done; cd '{dir}'\n"),
    );
    c.send(&ClientMsg::Detach);
    c.wait_eof();
    std::fs::write(&flag, "").expect("flag");
    assert!(
        log.wait_for(|calls| calls.contains(&locate(t, &dir)), LIVENESS),
        "no locate within {LIVENESS:?}: {:?}",
        log.calls()
    );
    // The workspace shows the new repo when a window attaches again.
    let mut again = server.connect_with(common::ClientOptions {
        attach: witty_protocol::AttachTo::Workspace(ws),
        ..common::ClientOptions::default()
    });
    again.wait_workspace(|w| branch_of(w, t) == Some(named("main")));
}

#[test]
fn prompt_requests_a_refresh() {
    let (server, log) = server(HashMap::new());
    let (c, t) = attach(&server);
    // Unauthenticated marks still produce a prompt event.
    c.type_str(t, "printf '\\033]133;A\\007'\n");
    let refresh = Call::Refresh(witty_core::TerminalId::from(t));
    assert!(
        log.wait_for(|calls| calls.contains(&refresh), LIVENESS),
        "no refresh: {:?}",
        log.calls()
    );
}

#[test]
fn closing_a_terminal_forgets_its_context() {
    let (server, log) = server(HashMap::new());
    let (mut c, _) = attach(&server);
    let t = second_tab(&mut c);
    c.send(&ClientMsg::CloseTerminal {
        term: TerminalId::from(t),
    });
    let forget = Call::Forget(witty_core::TerminalId::from(t));
    assert!(
        log.wait_for(|calls| calls.contains(&forget), LIVENESS),
        "no forget: {:?}",
        log.calls()
    );
}

#[test]
fn an_exited_terminal_is_forgotten() {
    let (server, log) = server(HashMap::new());
    let (mut c, _) = attach(&server);
    let t = second_tab(&mut c);
    c.type_str(t, "exit\n");
    c.wait_workspace(|w| w.tabs.len() == 1);
    let forget = Call::Forget(witty_core::TerminalId::from(t));
    assert!(
        log.wait_for(|calls| calls.contains(&forget), LIVENESS),
        "no forget: {:?}",
        log.calls()
    );
}

#[test]
fn the_mapped_fake_meets_the_context_service_contract() {
    use std::sync::Arc;
    use witty_core::{ContextAnswer, ContextSink, ContextSpawner};

    struct Answers(crossbeam_channel::Sender<ContextAnswer>);
    impl ContextSink for Answers {
        fn context(&self, answer: ContextAnswer) {
            self.0.send(answer).expect("sink connected");
        }
    }

    let (fake, _) = FakeContext::new(HashMap::new());
    let map = fake.map();
    let (tx, answers) = crossbeam_channel::unbounded();
    let service = Box::new(fake).start(Arc::new(Answers(tx)));
    witty_core::conformance::context_service_conformance(
        &*service,
        || answers.try_recv().expect("immediate answer"),
        |path| {
            let changed = git("/repo", "topic");
            map.insert(path, changed.clone());
            changed
        },
    );
    assert!(answers.is_empty());
}
