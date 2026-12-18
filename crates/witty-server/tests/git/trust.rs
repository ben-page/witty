//! The private state survives a new adapter and server, without trusting workspace strings.
use super::*;
use std::path::Path;

fn start(root: &Path, path: &WirePath) -> (TestServer, TestClient, WorkspaceId, TabId) {
    let (server, _) = TestServer::scripted_with(|cfg| {
        let store = witty_persist::JsonGitTrust::new(&root.join("state"));
        cfg.git = Some(Arc::new(
            witty_git::Git::new(env(root)).with_trust(Box::new(store)),
        ));
    });
    let (mut c, _) = attach(&server);
    let ws = c.workspace.as_ref().expect("workspace").id;
    c.send(&ClientMsg::OpenGit {
        workspace: ws,
        target: GitOpen::Folder(path.clone()),
        another: false,
    });
    let tab = c.wait_workspace(|w| w.tabs.len() == 2).tabs[1].id;
    (server, c, ws, tab)
}

fn first(root: &Path, path: &WirePath) {
    let (_server, mut c, ws, tab) = start(root, path);
    ask(&c, ws, tab, 1, 0, GitQuery::Recall);
    assert!(matches!(answer(&mut c,1),GitAnswer::Approval(paths) if paths.is_empty()));
    ask(&c, ws, tab, 2, 0, GitQuery::Approve(path.clone()));
    assert!(matches!(answer(&mut c, 2), GitAnswer::Snapshot(_)));
}

#[test]
fn remember_repository_across_restarts_and_forget_it_from_a_linked_worktree() {
    let (_tmp, base) = common::canonical_tempdir();
    let root = Path::new(&base);
    let (api, docs, _) = linked_checkouts(root);
    let path = WirePath::new(api.to_str().expect("api")).expect("fits");
    let linked = WirePath::new(docs.to_str().expect("docs")).expect("fits");
    first(root, &path);
    for folder in [&path, &linked] {
        let (_server, mut c, ws, tab) = start(root, folder);
        ask(&c, ws, tab, 1, 0, GitQuery::Recall);
        assert!(matches!(answer(&mut c,1),GitAnswer::Snapshot(s) if &s.root==folder));
        if folder == &linked {
            ask(&c, ws, tab, 2, 1, GitQuery::Forget);
            assert!(matches!(answer(&mut c,2),GitAnswer::Approval(paths) if paths.is_empty()));
            ask(&c, ws, tab, 3, 1, GitQuery::Refresh);
            assert!(matches!(
                answer(&mut c, 3),
                GitAnswer::Error {
                    reconnect: true,
                    ..
                }
            ));
        }
    }
    let (_server, mut c, ws, tab) = start(root, &path);
    ask(&c, ws, tab, 1, 0, GitQuery::Recall);
    assert!(matches!(answer(&mut c, 1), GitAnswer::Approval(_)));
}

#[test]
fn a_restored_path_does_not_authorize_the_replacement_repository() {
    let (_tmp, base) = common::canonical_tempdir();
    let root = Path::new(&base);
    let (api, _, _) = linked_checkouts(root);
    let path = WirePath::new(api.to_str().expect("api")).expect("fits");
    first(root, &path);
    fs::rename(&api, root.join("old")).expect("rename");
    git(root, &["init", "-q", path.as_str()]);
    let (_server, mut c, ws, tab) = start(root, &path);
    ask(&c, ws, tab, 1, 0, GitQuery::Recall);
    assert!(matches!(answer(&mut c, 1), GitAnswer::Approval(_)));
}

#[test]
fn explicitly_approved_aliases_survive_sibling_approval_and_restart() {
    let (_tmp, base) = common::canonical_tempdir();
    let root = Path::new(&base);
    let (api, docs, _) = linked_checkouts(root);
    let alias = root.join("open-repo");
    std::os::unix::fs::symlink(&api, &alias).expect("alias");
    let path = WirePath::new(alias.to_str().expect("alias")).expect("fits");
    let sibling = WirePath::new(docs.to_str().expect("sibling")).expect("fits");
    first(root, &path);
    {
        let (_server, mut c, ws, tab) = start(root, &sibling);
        ask(&c, ws, tab, 1, 0, GitQuery::Approve(sibling));
        assert!(matches!(answer(&mut c, 1), GitAnswer::Snapshot(_)));
    }
    {
        let (_server, mut c, ws, tab) = start(root, &path);
        ask(&c, ws, tab, 1, 0, GitQuery::Recall);
        assert!(
            matches!(answer(&mut c,1),GitAnswer::Snapshot(s) if s.root.as_str()==api.to_str().expect("api"))
        );
    }
    fs::rename(&alias, root.join("before")).expect("rename");
    git(root, &["init", "-q", "another"]);
    std::os::unix::fs::symlink(root.join("another"), &alias).expect("new target");
    let (_server, mut c, ws, tab) = start(root, &path);
    ask(&c, ws, tab, 1, 0, GitQuery::Recall);
    assert!(matches!(answer(&mut c, 1), GitAnswer::Approval(_)));
}

#[test]
fn late_worktrees_inherit_an_approval_even_after_it_leaves_the_recent_list() {
    use witty_core::git::{Reader, trust::RECENT};
    let (_tmp, base) = common::canonical_tempdir();
    let root = Path::new(&base);
    let (api, _, _) = linked_checkouts(root);
    let path = WirePath::new(api.to_str().expect("path")).expect("fits");
    first(root, &path);
    // Approve other repositories in a separate process lifetime. The picker
    // should show the new paths without evicting the first repository's grant.
    {
        let reader = witty_git::Git::new(env(root)).with_trust(Box::new(
            witty_persist::JsonGitTrust::new(&root.join("state")),
        ));
        for index in 0..RECENT {
            let name = format!("checkout-{index}");
            git(root, &["init", "-q", "-b", "main", &name]);
            let dir = root.join(name);
            reader
                .read(
                    dir.to_str().expect("path"),
                    None,
                    &witty_core::git::Query::Snapshot,
                    &|| false,
                )
                .expect("approval");
        }
        let picker = reader.access("", None).expect("recent");
        assert_eq!(picker.recent.len(), RECENT);
        assert!(!picker.recent.iter().any(|entry| entry == path.as_str()));
    }
    let branch = root.join("new-worktree");
    let later = WirePath::new(branch.to_str().expect("late")).expect("fits");
    git(
        &api,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "new-worktree",
            later.as_str(),
        ],
    );
    for folder in [&path, &later] {
        let (_server, mut c, ws, tab) = start(root, folder);
        ask(&c, ws, tab, 1, 0, GitQuery::Recall);
        assert!(matches!(answer(&mut c,1),GitAnswer::Snapshot(s) if &s.root==folder));
    }
}
