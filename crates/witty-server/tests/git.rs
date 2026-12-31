//! Interactive Git over the private socket, including authorization and stale selections.
#![allow(clippy::expect_used)]
#[path = "git/actions.rs"]
mod actions;
mod common;
#[path = "git/review.rs"]
mod review;
#[path = "git/sidebar.rs"]
mod sidebar;
#[path = "git/trust.rs"]
mod trust;

use common::{TestClient, TestServer, attach, flush};
use std::{fs, process::Command, sync::Arc};
use witty_protocol::{
    ClientMsg, GitAnswer, GitOpen, GitQuery, GitSnapshot, ServerMsg, TabId, WirePath, WorkspaceId,
};

fn answer(c: &mut TestClient, request: u64) -> GitAnswer {
    let received = c.wait_for_within(
        "Git reply",
        common::GIT_WAIT,
        |_, m| matches!(m, ServerMsg::GitResult { request: r, .. } if *r == request),
    );
    let ServerMsg::GitResult { answer, .. } = received.msg else {
        unreachable!()
    };
    answer
}

/// The answer to `request`, which must be a snapshot. A failure shows the answer that came instead.
fn snapshot(c: &mut TestClient, request: u64) -> Box<GitSnapshot> {
    match answer(c, request) {
        GitAnswer::Snapshot(snapshot) => snapshot,
        other => panic!("expected a Git snapshot for request {request}, got {other:?}"),
    }
}

fn ask(
    c: &TestClient,
    workspace: WorkspaceId,
    tab: TabId,
    request: u64,
    generation: u64,
    query: GitQuery,
) {
    c.send(&ClientMsg::GitRead {
        workspace,
        tab,
        request,
        generation,
        query,
    });
}

#[test]
fn only_reviewed_paths_in_the_active_approved_snapshot_can_be_read() {
    let repo = tempfile::tempdir().expect("temp");
    let path = WirePath::new(repo.path().to_str().expect("path")).expect("folder");
    let env = vec![
        ("PATH".into(), std::env::var_os("PATH").expect("path")),
        ("HOME".into(), repo.path().into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ];
    assert!(
        Command::new("git")
            .current_dir(repo.path())
            .env_clear()
            .envs(env.iter().cloned())
            .args(["init", "-q", "-b", "test"])
            .status()
            .expect("init")
            .success()
    );
    fs::write(repo.path().join("hello"), "test patch\n").expect("file");
    let (server, _) =
        TestServer::scripted_with(|cfg| cfg.git = Some(Arc::new(common::git_reader(cfg, env))));
    let (mut a, _) = attach(&server);
    let (mut other, _) = attach(&server);
    let ws = a.workspace.as_ref().expect("attached").id;
    a.send(&ClientMsg::OpenGit {
        workspace: ws,
        target: GitOpen::Folder(path.clone()),
        another: false,
    });
    let tab = a.wait_workspace(|w| w.tabs.len() == 2).tabs[1].id;
    ask(&other, ws, tab, 1, 0, GitQuery::Approve(path.clone()));
    flush(&mut other);
    ask(&a, ws, tab, 1, 0, GitQuery::Refresh);
    assert!(matches!(
        answer(&mut a, 1),
        GitAnswer::Error {
            reconnect: true,
            ..
        }
    ));
    ask(
        &a,
        ws,
        tab,
        2,
        0,
        GitQuery::Approve(WirePath::new("/different").expect("fits")),
    );
    assert!(matches!(answer(&mut a, 2), GitAnswer::Error { .. }));
    ask(&a, ws, tab, 3, 0, GitQuery::Approve(path));
    let s = snapshot(&mut a, 3);
    assert_eq!(s.branch.as_str(), "test");
    assert_eq!(s.files.len(), 1);
    let file = GitQuery::File {
        row: 0,
        staged: false,
    };
    ask(&a, ws, tab, 4, 3, file.clone());
    let GitAnswer::Preview { text, .. } = answer(&mut a, 4) else {
        panic!("preview")
    };
    assert!(text.contains("+test patch"));
    ask(&a, ws, tab, 5, 3, GitQuery::Refresh);
    snapshot(&mut a, 5);
    ask(&a, ws, tab, 6, 3, file);
    assert!(matches!(answer(&mut a, 6), GitAnswer::Error { .. }));
    ask(
        &a,
        ws,
        tab,
        7,
        5,
        GitQuery::File {
            row: 0,
            staged: true,
        },
    );
    assert!(matches!(answer(&mut a, 7), GitAnswer::Error { .. }));
}

fn env(dir: &std::path::Path) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    vec![
        ("PATH".into(), std::env::var_os("PATH").expect("path")),
        ("HOME".into(), dir.into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ]
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .env_clear()
        .envs(env(dir))
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=agent@example.org",
        ])
        .args(args)
        .status()
        .expect("run Git");
    assert!(status.success(), "{args:?}");
}

#[test]
fn a_blocked_read_never_blocks_terminal_input_or_follows_a_tab_across_windows() {
    use common::{LIVENESS, type_reaches};
    use std::{
        os::unix::fs::PermissionsExt as _,
        time::{Duration, Instant},
    };
    use witty_protocol::WorkspaceTarget;
    let root = tempfile::tempdir().expect("temporary root");
    let folder = root.path();
    git(folder, &["init", "-q", "-b", "main"]);
    let shim = folder.join("git");
    let started = folder.join("started");
    fs::write(
        &shim,
        "#!/bin/sh\nprintf 'in progress' > \"$HOME/started\"\nexec /bin/sleep 60\n",
    )
    .expect("write shim");
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o700)).expect("chmod");
    let mut vars = env(folder);
    vars[0].1 = folder.into();
    let (server, spawner) =
        TestServer::scripted_with(|c| c.git = Some(Arc::new(common::git_reader(c, vars))));
    let (mut a, _) = attach(&server);
    let (mut b, t) = attach(&server);
    let from = a.workspace.as_ref().expect("attached").id;
    let to = b.workspace.as_ref().expect("attached").id;
    let path = WirePath::new(folder.to_str().expect("path")).expect("fits");
    a.send(&ClientMsg::OpenGit {
        workspace: from,
        target: GitOpen::Folder(path.clone()),
        another: false,
    });
    let tab = a.wait_workspace(|w| w.tabs.len() == 2).tabs[1].id;
    ask(&b, from, tab, 1, 0, GitQuery::Approve(path.clone()));
    b.sync();
    assert!(!started.exists());
    ask(&a, from, tab, 1, 0, GitQuery::Approve(path));
    let deadline = Instant::now() + LIVENESS;
    while !started.exists() {
        assert!(Instant::now() < deadline, "worker did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    type_reaches(&mut b, &spawner, t, "while git is blocked\n");
    a.send(&ClientMsg::MoveTabToWorkspace {
        tab,
        to: WorkspaceTarget::Existing(to),
    });
    b.wait_workspace(|w| w.tabs.len() == 2 && w.tabs[w.active_tab as usize].id == tab);
    ask(&b, to, tab, 2, 1, GitQuery::Refresh);
    assert!(matches!(
        answer(&mut b, 2),
        GitAnswer::Error {
            reconnect: true,
            ..
        }
    ));
}

fn agent_context(root: &str, dir: &str, branch: &str) -> witty_core::TerminalContext {
    use witty_core::{Branch, GitContext, RepoId, TerminalContext};
    TerminalContext {
        git: Some(GitContext {
            repo: RepoId::new(format!("{root}/.git")),
            repo_name: "demo".into(),
            worktree: Some(dir.into()),
            branch: Branch::Named(branch.into()),
        }),
    }
}

fn open(
    c: &mut TestClient,
    ws: WorkspaceId,
    root: &str,
    source: GitOpen,
    request: u64,
) -> (TabId, Box<GitSnapshot>) {
    let path = WirePath::new(root).expect("root");
    c.send(&ClientMsg::OpenGit {
        workspace: ws,
        target: source,
        another: false,
    });
    let view = c.wait_workspace(|w| {
        matches!(
            &w.tabs[w.active_tab as usize].content,
            witty_protocol::TabContentView::Git { folder: Some(f), .. } if *f == path
        )
    });
    let tab = view.tabs[view.active_tab as usize].id;
    ask(c, ws, tab, request, 0, GitQuery::Approve(path));
    (tab, snapshot(c, request))
}

fn linked_checkouts(
    root: &std::path::Path,
) -> (std::path::PathBuf, std::path::PathBuf, common::FakeContext) {
    let api_dir = root.join("api");
    let docs_dir = root.join("docs");
    let api = api_dir.to_str().expect("api");
    let docs = docs_dir.to_str().expect("docs");
    git(root, &["init", "-q", "-b", "main", "api"]);
    fs::write(api_dir.join("file"), "base\n").expect("write");
    git(&api_dir, &["add", "file"]);
    git(&api_dir, &["commit", "-q", "-m", "Shared base"]);
    git(&api_dir, &["worktree", "add", "-q", "-b", "docs", docs]);
    fs::write(api_dir.join("file"), "api change\n").expect("edit");
    fs::write(docs_dir.join("file"), "docs change\n").expect("edit");
    git(&docs_dir, &["add", "file"]);
    let (fake, _) = common::FakeContext::new(
        [
            (api.into(), agent_context(api, api, "main")),
            (docs.into(), agent_context(api, docs, "docs")),
        ]
        .into(),
    );
    (api_dir, docs_dir, fake)
}

#[test]
fn two_agent_terminals_review_separate_linked_worktrees_and_keep_their_directories() {
    use common::{active_terms, osc7_report, script, type_reaches};
    use witty_protocol::TerminalId;
    let (_tmp, base) = common::canonical_tempdir();
    let root = std::path::Path::new(&base);
    let (api_dir, docs_dir, fake) = linked_checkouts(root);
    let api = api_dir.to_str().expect("api");
    let docs = docs_dir.to_str().expect("docs");
    let (server, spawner) = TestServer::scripted_with(|cfg| {
        cfg.git = Some(Arc::new(common::git_reader(cfg, env(root))));
        cfg.context = Box::new(fake);
    });
    let (mut client, t1) = attach(&server);
    script(&spawner, t1).output(&osc7_report(api));
    client.send(&ClientMsg::NewTab { cwd_from: None });
    let second = client.wait_workspace(|v| v.tabs.len() == 2);
    let ws = second.id;
    let t2 = active_terms(&second)[0];
    script(&spawner, t2).output(&osc7_report(docs));
    client.wait_workspace(|workspace| {
        workspace
            .terminals
            .iter()
            .filter(|terminal| terminal.context.is_some())
            .count()
            == 2
    });
    let (first, board) = open(&mut client, ws, api, GitOpen::Terminal(TerminalId(t1)), 1);
    assert_eq!(board.files[0].xy, *b".M");
    ask(
        &client,
        ws,
        first,
        2,
        1,
        GitQuery::File {
            row: 0,
            staged: false,
        },
    );
    assert!(matches!(
        answer(&mut client, 2),
        GitAnswer::Preview { text, .. } if text.contains("+api change")
    ));
    ask(&client, ws, first, 3, 1, GitQuery::Commit(0));
    assert!(matches!(
        answer(&mut client, 3),
        GitAnswer::Preview { text, .. } if text.contains("Shared base")
    ));
    client.send(&ClientMsg::Focus {
        term: TerminalId(t1),
    });
    client.wait_workspace(|workspace| active_terms(workspace) == [t1]);
    type_reaches(&mut client, &spawner, t1, "back with api\n");
    client.send(&ClientMsg::SelectTab { tab: first });
    client.wait_workspace(|workspace| workspace.tabs[workspace.active_tab as usize].id == first);
    let folder = board
        .worktrees
        .iter()
        .find(|workspace| workspace.path.as_str() == docs)
        .expect("linked")
        .path
        .clone();
    let (other, board) = open(&mut client, ws, docs, GitOpen::Folder(folder), 4);
    assert_eq!(board.files[0].xy, *b"M.");
    assert_eq!(board.branch.as_str(), "docs");
    ask(
        &client,
        ws,
        other,
        5,
        4,
        GitQuery::File {
            row: 0,
            staged: true,
        },
    );
    assert!(matches!(
        answer(&mut client, 5),
        GitAnswer::Preview { text, .. } if text.contains("+docs change")
    ));
    fs::write(docs_dir.join("file"), "external edit\n").expect("edit");
    ask(&client, ws, other, 6, 4, GitQuery::Refresh);
    assert_eq!(snapshot(&mut client, 6).files[0].xy, *b"MM");
    let workspace = client.workspace.as_ref().expect("shown");
    for (id, folder) in [(t1, api), (t2, docs)] {
        let terminal = workspace
            .terminals
            .iter()
            .find(|terminal| terminal.id == TerminalId(id))
            .expect("agent");
        assert_eq!(
            terminal
                .context
                .as_ref()
                .expect("context")
                .worktree
                .as_deref(),
            Some(folder)
        );
    }
}

#[test]
fn a_remote_shell_report_never_preselects_a_local_checkout() {
    use common::{FakeContext, osc7_report, script};
    let (_tmp, folder) = common::canonical_tempdir();
    let (fake, _) =
        FakeContext::new([(folder.clone(), agent_context(&folder, &folder, "local"))].into());
    let (server, spawner) = TestServer::scripted_with(|cfg| cfg.context = Box::new(fake));
    let (mut client, terminal) = attach(&server);
    script(&spawner, terminal).output(&osc7_report(&folder));
    let ws = client.wait_workspace(|ws| ws.terminals.iter().any(|t| t.context.is_some()));
    let remote = format!("\x1b]7;file://elsewhere{folder}\x1b\\remote-report\r\n");
    script(&spawner, terminal).output(remote.as_bytes());
    client.wait_screen(terminal, "remote-report");
    client.send(&ClientMsg::OpenGit {
        workspace: ws.id,
        target: GitOpen::Terminal(witty_protocol::TerminalId(terminal)),
        another: false,
    });
    let opened = client.wait_workspace(|ws| ws.tabs.len() == 2);
    assert!(matches!(
        &opened.tabs[1].content,
        witty_protocol::TabContentView::Git { folder: None, .. }
    ));
}
