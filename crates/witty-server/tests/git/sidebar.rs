//! A worktree row belongs to the tab that supplied it. Moving the view keeps repository access local.
use super::*;
use witty_protocol::{TabContentView, WorkspaceView};

fn select(c: &TestClient, ws: WorkspaceId, tab: TabId, path: &WirePath, another: bool) {
    c.send(&ClientMsg::OpenGit {
        workspace: ws,
        target: GitOpen::Worktree {
            tab,
            path: path.clone(),
        },
        another,
    });
}

fn shows(ws: &WorkspaceView, at: usize, path: &WirePath) -> bool {
    ws.tabs.get(at).is_some_and(|t| {
        matches!(
            &t.content, TabContentView::Git { folder: Some(p), .. } if p == path
        )
    })
}

#[test]
fn new_tab_from_git_uses_the_selected_worktree_even_during_a_return_refresh() {
    use common::{active_terms, cwd_of};
    use witty_protocol::{LaunchPlace, LaunchSpec};

    let (_tmp, base) = common::canonical_tempdir();
    let root = std::path::Path::new(&base);
    let (api_dir, docs_dir, _) = linked_checkouts(root);
    let api = api_dir.to_str().expect("api");
    let docs = WirePath::new(docs_dir.to_str().expect("docs")).expect("path");
    let (server, spawner) = TestServer::scripted_with(|cfg| {
        cfg.git = Some(Arc::new(witty_git::Git::new(env(root))));
    });
    let (mut client, _) = attach(&server);
    let ws = client.workspace.as_ref().expect("attached").id;
    let (tab, _) = open(
        &mut client,
        ws,
        api,
        GitOpen::Folder(WirePath::new(api).expect("path")),
        1,
    );
    select(&client, ws, tab, &docs, false);
    client.wait_workspace(|w| shows(w, 1, &docs));
    ask(&client, ws, tab, 2, 0, GitQuery::Refresh);
    assert!(matches!(answer(&mut client, 2), GitAnswer::Snapshot(s) if s.root == docs));

    client.send(&ClientMsg::Launch {
        spec: LaunchSpec::default(),
        place: LaunchPlace::NewTab,
    });
    let next = client.wait_workspace(|w| w.tabs.len() == 3);
    let launched = cwd_of(&spawner, active_terms(&next)[0]);
    client.send(&ClientMsg::SelectTab { tab });
    client.wait_workspace(|w| w.active_tab == 1);
    // No new snapshot yet. A quick New Tab must still use the same checkout.
    client.send(&ClientMsg::NewTab { cwd_from: None });
    let next = client.wait_workspace(|w| w.tabs.len() == 4);
    let quick = cwd_of(&spawner, active_terms(&next)[0]);
    assert_eq!(
        (launched.as_deref(), quick.as_deref()),
        (Some(docs.as_str()), Some(docs.as_str()))
    );
}

#[test]
fn new_tab_from_git_respects_workspace_and_profile_directories() {
    use common::{active_terms, cwd_of, set_mode};
    use witty_protocol::{LaunchCwd, LaunchPlace, LaunchSpec, WindowModeView};

    let (_tmp, base) = common::canonical_tempdir();
    let root = std::path::Path::new(&base);
    let (api, docs, context) = linked_checkouts(root);
    let api = api.to_str().expect("api");
    let docs = docs.to_str().expect("docs");
    let (server, spawner) = TestServer::scripted_with(|cfg| {
        cfg.git = Some(Arc::new(witty_git::Git::new(env(root))));
        cfg.context = Box::new(context);
    });
    let (mut client, _) = attach(&server);
    set_mode(&client, WindowModeView::Switcher);
    let original = client.workspace.as_ref().expect("attached").id;
    client.send(&ClientMsg::CreateWorkspaceIn {
        directory: WirePath::new(api).expect("path"),
        name: None,
        launch: None,
    });
    let ws = client.wait_workspace(|w| w.id != original).id;
    let (tab, _) = open(
        &mut client,
        ws,
        docs,
        GitOpen::Folder(WirePath::new(docs).expect("path")),
        1,
    );
    for (cwd, expected, count) in [
        (LaunchCwd::Default, api, 3),
        (
            LaunchCwd::Path(WirePath::new(&base).expect("path")),
            base.as_str(),
            4,
        ),
    ] {
        client.send(&ClientMsg::SelectTab { tab });
        client.send(&ClientMsg::Launch {
            spec: LaunchSpec {
                cwd,
                ..LaunchSpec::default()
            },
            place: LaunchPlace::NewTab,
        });
        let next = client.wait_workspace(|w| w.tabs.len() == count);
        assert_eq!(
            cwd_of(&spawner, active_terms(&next)[0]).as_deref(),
            Some(expected)
        );
    }
}

#[test]
fn a_switch_shares_repository_trust_but_forgets_the_previous_rows() {
    let (_tmp, base) = common::canonical_tempdir();
    let root = std::path::Path::new(&base);
    let (api_dir, docs_dir, _) = linked_checkouts(root);
    let api = api_dir.to_str().expect("api");
    let api_path = WirePath::new(api).expect("path");
    let docs = WirePath::new(docs_dir.to_str().expect("docs")).expect("path");
    let (server, _) = TestServer::scripted_with(|cfg| {
        cfg.git = Some(Arc::new(witty_git::Git::new(env(root))));
    });
    let (mut client, _) = attach(&server);
    let ws = client.workspace.as_ref().expect("attached").id;
    let (first, _) = open(&mut client, ws, api, GitOpen::Folder(api_path.clone()), 1);
    select(
        &client,
        ws,
        first,
        &WirePath::new("/not-listed").expect("fits"),
        false,
    );
    client.sync();
    assert!(shows(
        client.workspace.as_ref().expect("workspace"),
        1,
        &api_path
    ));

    select(&client, ws, first, &docs, false);
    let view = client.wait_workspace(|w| shows(w, 1, &docs));
    assert_eq!(
        (view.tabs.len(), view.active_tab, view.tabs[1].id),
        (2, 1, first)
    );
    ask(&client, ws, first, 2, 1, GitQuery::Refresh);
    assert!(matches!(
        answer(&mut client, 2),
        GitAnswer::Error {
            reconnect: true,
            ..
        }
    ));
    ask(&client, ws, first, 3, 0, GitQuery::Refresh);
    assert!(matches!(answer(&mut client,3), GitAnswer::Snapshot(s) if s.branch.as_str() == "docs"));
    ask(&client, ws, first, 4, 1, GitQuery::Commit(0));
    assert!(matches!(answer(&mut client, 4), GitAnswer::Error { .. }));
    select(&client, ws, first, &api_path, false);
    client.wait_workspace(|w| shows(w, 1, &api_path));
    ask(&client, ws, first, 5, 0, GitQuery::Refresh);
    assert!(matches!(answer(&mut client,5), GitAnswer::Snapshot(s) if s.branch.as_str() == "main"));

    // Open beside the source even when a tab for that worktree already exists.
    select(&client, ws, first, &docs, true);
    let next = client.wait_workspace(|w| w.tabs.len() == 3 && shows(w, 2, &docs));
    let second = next.tabs[2].id;
    assert_eq!(next.active_tab, 2);
    assert_ne!(first, second);
    assert!(shows(&next, 1, &api_path));
    ask(&client, ws, second, 6, 0, GitQuery::Refresh);
    assert!(matches!(answer(&mut client, 6), GitAnswer::Snapshot(s) if s.root==docs));
    select(&client, ws, first, &api_path, false);
    client.sync();
    assert!(shows(
        client.workspace.as_ref().expect("workspace"),
        2,
        &docs
    ));
    select(&client, ws, second, &api_path, true);
    let third = client.wait_workspace(|w| w.tabs.len() == 4 && shows(w, 3, &api_path));
    assert_eq!(third.active_tab, 3);
    assert!(shows(&third, 2, &docs));
    assert_ne!(third.tabs[3].id, first);
}

#[test]
fn a_reference_row_previews_the_exact_snapshot_commit_only_in_its_generation() {
    let (_tmp, base) = common::canonical_tempdir();
    let root = std::path::Path::new(&base);
    let (api_dir, _, _) = linked_checkouts(root);
    let api = api_dir.to_str().expect("api");
    git(&api_dir, &["tag", "v1"]);
    let (server, _) = TestServer::scripted_with(|cfg| {
        cfg.git = Some(Arc::new(witty_git::Git::new(env(root))));
    });
    let (mut client, _) = attach(&server);
    let ws = client.workspace.as_ref().expect("attached").id;
    let (tab, s) = open(
        &mut client,
        ws,
        api,
        GitOpen::Folder(WirePath::new(api).expect("path")),
        1,
    );
    let (tag, _) = (0_u32..)
        .zip(s.references.iter())
        .find(|(_, r)| r.name.as_str() == "v1")
        .expect("tag");
    // The name moves after the snapshot. The original tip still owns this row.
    git(&api_dir, &["commit", "--allow-empty", "-m", "Later"]);
    git(&api_dir, &["tag", "-f", "v1"]);
    ask(&client, ws, tab, 2, 1, GitQuery::Reference(tag));
    assert!(
        matches!(answer(&mut client,2),GitAnswer::Preview{text,..} if text.contains("Shared base") && !text.contains("Later"))
    );
    ask(&client, ws, tab, 3, 1, GitQuery::Reference(u32::MAX));
    assert!(matches!(answer(&mut client, 3), GitAnswer::Error { .. }));
    ask(&client, ws, tab, 4, 1, GitQuery::Refresh);
    assert!(matches!(answer(&mut client, 4), GitAnswer::Snapshot(_)));
    ask(&client, ws, tab, 5, 1, GitQuery::Reference(tag));
    assert!(matches!(answer(&mut client, 5), GitAnswer::Error { .. }));
}

#[test]
fn switching_back_from_the_prompt_does_not_require_approving_a_new_folder() {
    let (_tmp, base) = common::canonical_tempdir();
    let root = std::path::Path::new(&base);
    let (api_dir, docs_dir, _) = linked_checkouts(root);
    let api = api_dir.to_str().expect("api");
    let original = WirePath::new(api).expect("path");
    let docs = WirePath::new(docs_dir.to_str().expect("docs")).expect("path");
    let (server, _) = TestServer::scripted_with(|cfg| {
        cfg.git = Some(Arc::new(witty_git::Git::new(env(root))));
    });
    let (mut client, _) = attach(&server);
    let ws = client.workspace.as_ref().expect("attached").id;
    let (tab, _) = open(&mut client, ws, api, GitOpen::Folder(original.clone()), 1);
    select(&client, ws, tab, &docs, false);
    client.wait_workspace(|w| shows(w, 1, &docs));
    select(&client, ws, tab, &original, true);
    select(
        &client,
        ws,
        tab,
        &WirePath::new("/unlisted").expect("path"),
        false,
    );
    client.sync();
    let view = client.workspace.as_ref().expect("attached");
    assert!(shows(view, 1, &docs));
    assert_eq!(view.tabs.len(), 2);
    select(&client, ws, tab, &original, false);
    client.sync();
    assert!(shows(
        client.workspace.as_ref().expect("view"),
        1,
        &original
    ));
    ask(&client, ws, tab, 2, 0, GitQuery::Refresh);
    assert!(matches!(answer(&mut client,2),GitAnswer::Snapshot(s) if s.root==original));
}

#[test]
fn changing_a_listed_gitfile_in_place_cannot_redirect_inherited_trust() {
    let (_tmp, base) = common::canonical_tempdir();
    let root = std::path::Path::new(&base);
    let (api_dir, docs_dir, _) = linked_checkouts(root);
    let api = api_dir.to_str().expect("api");
    let docs = WirePath::new(docs_dir.to_str().expect("docs")).expect("path");
    let (server, _) = TestServer::scripted_with(|cfg| {
        cfg.git = Some(Arc::new(witty_git::Git::new(env(root))));
    });
    let (mut client, _) = attach(&server);
    let ws = client.workspace.as_ref().expect("attached").id;
    let (tab, _) = open(
        &mut client,
        ws,
        api,
        GitOpen::Folder(WirePath::new(api).expect("api")),
        1,
    );
    let other = root.join("unrelated");
    git(root, &["init", "-q", "unrelated"]);
    fs::write(
        docs_dir.join(".git"),
        format!("gitdir: {}/.git\n", other.display()),
    )
    .expect("redirect");
    select(&client, ws, tab, &docs, false);
    client.wait_workspace(|w| shows(w, 1, &docs));
    ask(&client, ws, tab, 2, 0, GitQuery::Refresh);
    assert!(matches!(
        answer(&mut client, 2),
        GitAnswer::Error {
            reconnect: true,
            ..
        }
    ));
}

#[test]
fn file_browser_picker_stays_separate_from_open_git_for_the_same_root() {
    let (server, _) = TestServer::scripted();
    let (mut client, _) = attach(&server);
    let ws = client.workspace.as_ref().expect("attached").id;
    let path = WirePath::new("/repo").expect("path");
    let open = |target, another| ClientMsg::OpenGit {
        workspace: ws,
        target,
        another,
    };
    client.send(&open(GitOpen::Browser(None), true));
    let picker = client.wait_workspace(|w| w.tabs.len() == 2).tabs[1].id;
    client.send(&open(GitOpen::BrowserFolder(path.clone()), false));
    let browser = client.wait_workspace(|w| shows(w, 1, &path));
    assert_eq!(browser.tabs[1].id, picker);
    assert_eq!(browser.tabs[1].title.as_str(), "File Browser · repo");
    assert!(matches!(
        browser.tabs[1].content,
        TabContentView::Git {
            page: witty_protocol::GitPageView::Browser,
            ..
        }
    ));
    client.send(&open(GitOpen::Folder(path.clone()), false));
    let git = client.wait_workspace(|w| shows(w, 2, &path));
    assert_eq!(git.tabs[2].title.as_str(), "Git · repo");
}

#[test]
fn linked_profiles_survive_a_failed_launch_retry_and_reattach() {
    use common::{active_terms, args, cwd_of, script};
    use witty_protocol::{LaunchCwd, LaunchPlace, LaunchSpec, WireName};

    let (_tmp, base) = common::canonical_tempdir();
    let (api, docs, context) = linked_checkouts(std::path::Path::new(&base));
    let (server, spawner) = TestServer::scripted_with(|cfg| cfg.context = Box::new(context));
    let (mut client, _) = attach(&server);
    let launch = |client: &mut TestClient, path: &std::path::Path, profile: &str| {
        let cwd = WirePath::new(path.to_str().expect("path")).expect("fits");
        let tabs = client.workspace.as_ref().expect("workspace").tabs.len();
        client.send(&ClientMsg::Launch {
            spec: LaunchSpec {
                cwd: LaunchCwd::Path(cwd),
                command: args(&[profile]),
                profile: WireName::cut(profile),
                ..LaunchSpec::default()
            },
            place: LaunchPlace::NewTab,
        });
        let next = client.wait_workspace(|ws| ws.tabs.len() == tabs + 1);
        active_terms(&next)[0]
    };
    let first = launch(&mut client, &api, "Implement");
    let failed = launch(&mut client, &docs, "Missing");
    script(&spawner, failed).exit(Some(127));
    client.wait_workspace(|ws| ws.tabs.len() == 2);
    assert_eq!(
        fs::read_to_string(docs.join("file")).expect("staged file"),
        "docs change\n"
    );
    let second = launch(&mut client, &docs, "Document");
    let id = client.workspace.as_ref().expect("workspace").id;
    client.send(&ClientMsg::Detach);
    client.wait_eof();
    let mut returned = server.connect();
    let view = returned.wait_workspace(|ws| ws.id == id);
    assert_eq!(view.tabs.len(), 3);
    assert_eq!(active_terms(&view), [second]);
    for (id, profile, folder) in [(first, "Implement", &api), (second, "Document", &docs)] {
        let terminal = view
            .terminals
            .iter()
            .find(|t| t.id.0 == id)
            .expect("same terminal");
        assert_eq!(
            terminal.profile.as_ref().map(WireName::as_str),
            Some(profile)
        );
        assert_eq!(cwd_of(&spawner, id).as_deref(), folder.to_str());
    }
    assert_eq!(spawner.specs().len(), 4, "no extra launch on reattach");
}
