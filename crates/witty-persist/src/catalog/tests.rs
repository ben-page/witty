use super::*;
use std::fs;
use witty_core::CatalogRequest::*;

fn path(dir: &Path) -> String {
    dir.to_str().unwrap().to_owned()
}

#[test]
fn roots_scan_once_and_rescan_independently_including_nested_repositories() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let root = tmp.path().canonicalize().unwrap().join("projects");
    let module = root.join("group/module");
    let other = root.with_file_name("other");
    fs::create_dir_all(root.join(".git/internals/.git")).unwrap();
    fs::create_dir_all(&module).unwrap();
    fs::write(
        module.join(".git"),
        "gitdir: ../../.git/modules/group/module",
    )
    .unwrap();
    fs::create_dir_all(&other).unwrap();
    let run = |req| JsonWorkspaceCatalog::new(&state).apply(req).unwrap();
    let first = run(AddRoot(path(&root)));
    assert_eq!(first.folders, BTreeSet::from([path(&root), path(&module)]));
    fs::create_dir_all(root.join("new/.git")).unwrap();
    assert_eq!(run(Load).folders, first.folders);
    assert_eq!(run(AddRoot(path(&root.join(".")))).folders, first.folders);
    assert_eq!(run(AddRoot(path(&other))).folders, first.folders);
    fs::create_dir_all(other.join(".git")).unwrap();
    let second = run(Rescan(Some(path(&other))));
    assert_eq!(second.roots.len(), 2);
    assert_eq!(second.folders.len(), 3);
    assert!(second.folders.contains(&path(&other)));
    assert_eq!(run(Rescan(None)).folders.len(), 4);
    fs::remove_file(module.join(".git")).unwrap();
    assert!(!run(Rescan(None)).folders.contains(&path(&module)));
}

#[test]
fn scans_skip_linked_worktrees_but_keep_independent_repos_and_manual_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let main = root.join("main");
    let linked = root.join("topic");
    let nested = linked.join("nested");
    fs::create_dir_all(main.join(".git/worktrees/topic")).unwrap();
    fs::create_dir_all(nested.join(".git")).unwrap();
    let marker = linked.join(".git");
    fs::write(
        &marker,
        format!("gitdir: {}/.git/worktrees/topic\n", main.display()),
    )
    .unwrap();
    let catalog = JsonWorkspaceCatalog::new(&root.join("state"));
    let run = |req| catalog.apply(req).unwrap();
    let expected = BTreeSet::from([path(&main), path(&nested)]);
    assert_eq!(run(AddRoot(path(&root))).folders, expected);
    assert_eq!(run(AddRoot(path(&linked))).folders, expected);
    run(AddFolder(path(&linked)));
    assert!(run(Rescan(None)).folders.contains(&path(&linked)));
}

#[test]
fn rescan_drops_cached_worktrees_even_with_a_relative_gitdir() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let repo = root.join("checkout");
    fs::create_dir(&repo).unwrap();
    let marker = repo.join(".git");
    fs::write(&marker, "gitdir: ../metadata").unwrap();
    let catalog = JsonWorkspaceCatalog::new(&root.join("state"));
    let first = catalog.apply(AddRoot(path(&root))).unwrap();
    assert_eq!(first.folders, BTreeSet::from([path(&repo)]));
    fs::write(&marker, "gitdir: ../metadata/worktrees/checkout\n").unwrap();
    assert_eq!(catalog.apply(Load).unwrap().folders, first.folders);
    let updated = catalog.apply(Rescan(Some(path(&root)))).unwrap();
    assert!(updated.folders.is_empty());
    assert!(updated.warning.is_none());
}

#[test]
fn overlapping_roots_manual_folders_and_hidden_paths_survive_reopening() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let repo = root.join("repo");
    let plain = root.join("plain");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir(&plain).unwrap();
    fs::write(plain.join("keep"), "mine").unwrap();
    let run = |req| {
        JsonWorkspaceCatalog::new(&root.join("state"))
            .apply(req)
            .unwrap()
    };
    run(AddRoot(path(&root)));
    run(AddRoot(path(&repo)));
    let both = run(AddFolder(path(&plain)));
    assert_eq!(both.folders.len(), 2);
    run(HideFolder(path(&repo)));
    run(HideFolder(path(&plain)));
    run(Rescan(None));
    let reopened = run(Load);
    assert_eq!(reopened.hidden, both.folders);
    assert_eq!(fs::read(plain.join("keep")).unwrap(), b"mine");
    assert!(repo.join(".git").is_dir());
    run(AddFolder(path(&plain)));
    run(RestoreFolder(path(&repo)));
    let one = run(RemoveRoot(path(&root)));
    assert!(one.hidden.is_empty());
    assert_eq!(one.folders, both.folders);
    run(AddFolder(path(&repo)));
    assert_eq!(run(RemoveRoot(path(&repo))).folders, both.folders);
}

#[test]
fn missing_root_preserves_results_and_does_not_block_other_roots() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let store = JsonWorkspaceCatalog::new(&root.join("state"));
    let repo = root.join("project");
    fs::create_dir_all(repo.join(".git")).unwrap();
    assert!(store.apply(AddFolder(path(&repo.join("missing")))).is_err());
    assert!(store.apply(AddRoot("relative".into())).is_err());
    store.apply(AddRoot(path(&repo))).unwrap();
    store.apply(AddRoot(path(&root))).unwrap();
    let moved = root.join("moved");
    fs::rename(&repo, &moved).unwrap();
    let result = store.apply(Rescan(None)).unwrap();
    assert!(result.warning.is_some());
    assert_eq!(result.folders, BTreeSet::from([path(&repo), path(&moved)]));
}

#[cfg(unix)]
#[test]
fn scan_does_not_follow_directory_links_or_duplicate_an_explicit_alias() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let store = JsonWorkspaceCatalog::new(&root.join("state"));
    let project = root.join("project");
    fs::create_dir_all(project.join(".git")).unwrap();
    std::os::unix::fs::symlink(&root, project.join("cycle")).unwrap();
    let alias = root.join("alias");
    std::os::unix::fs::symlink(&project, &alias).unwrap();
    store.apply(AddRoot(path(&root))).unwrap();
    let result = store.apply(AddFolder(path(&alias))).unwrap();
    assert_eq!(result.folders, BTreeSet::from([path(&project)]));
}

#[test]
#[cfg(unix)]
fn rescanning_a_root_replaced_by_a_symlink_keeps_the_previous_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let store = JsonWorkspaceCatalog::new(&root.join("state"));
    let project = root.join("project");
    let elsewhere = root.join("elsewhere");
    fs::create_dir_all(project.join(".git")).unwrap();
    fs::create_dir_all(elsewhere.join("other/.git")).unwrap();
    let original = store.apply(AddRoot(path(&project))).unwrap();
    fs::rename(&project, root.join("moved")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &project).unwrap();
    let later = store.apply(Rescan(None)).unwrap();
    assert_eq!(later.folders, original.folders);
    assert!(later.warning.is_some());
}

#[test]
fn templates_merge_by_name_and_remain_independent_of_live_sessions() {
    use witty_core::{SplitDir, TemplateNode::*};
    let tmp = tempfile::tempdir().unwrap();
    let a = JsonWorkspaceCatalog::new(tmp.path());
    let b = JsonWorkspaceCatalog::new(tmp.path());
    let pane = Pane {
        layer: None,
        profile: Some("Shell".into()),
        folder: Some("/project".into()),
        activity: true,
    };
    let tree = vec![
        Split {
            dir: SplitDir::Down,
            ratio: 0.6,
        },
        pane.clone(),
        pane.clone(),
    ];
    a.apply(SaveLayout("Build".into(), tree.clone())).unwrap();
    b.apply(SaveLayout("Logs".into(), vec![pane.clone()]))
        .unwrap();
    let snapshot = a.apply(Load).unwrap();
    assert_eq!(snapshot.layouts["Build"], tree);
    assert_eq!(snapshot.layouts["Logs"], std::slice::from_ref(&pane));
    assert!(a.apply(SaveLayout("Build".into(), vec![pane])).is_err());
    assert_eq!(a.apply(Load).unwrap().layouts["Build"], tree);
    let saved = fs::read_to_string(tmp.path().join("workspace-manager.json")).unwrap();
    for forbidden in [
        "command",
        "terminal",
        "session",
        "agent",
        "history",
        "transcript",
    ] {
        assert!(!saved.contains(forbidden));
    }
}
