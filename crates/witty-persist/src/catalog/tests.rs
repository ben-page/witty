use super::*;
use std::fs;
use witty_core::CatalogRequest::*;

fn path(dir: &Path) -> String {
    dir.to_str().unwrap().to_owned()
}

#[test]
fn roots_scan_once_and_rescan_independently_including_nested_worktrees() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("state");
    let root = tmp.path().canonicalize().unwrap().join("projects");
    let linked = root.join("group/linked");
    let other = root.with_file_name("other");
    fs::create_dir_all(root.join(".git/internals/.git")).unwrap();
    fs::create_dir_all(&linked).unwrap();
    fs::write(linked.join(".git"), "gitdir: elsewhere").unwrap();
    fs::create_dir_all(&other).unwrap();
    let run = |req| JsonWorkspaceCatalog::new(&state).apply(req).unwrap();
    let first = run(AddRoot(path(&root)));
    assert_eq!(first.folders, BTreeSet::from([path(&root), path(&linked)]));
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
    fs::remove_file(linked.join(".git")).unwrap();
    assert!(!run(Rescan(None)).folders.contains(&path(&linked)));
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
