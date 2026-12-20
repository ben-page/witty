use super::*;
use std::fs;
use std::os::unix::fs::symlink;

fn tempdir() -> tempfile::TempDir {
    // The search rejects symlinks even in the ancestry of its root.
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

fn touch(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, []).unwrap();
}

fn found(root: &Path, depth: u8, suffix: &str) -> Vec<String> {
    let asked = root.to_str().unwrap();
    match find_nested_at(root, asked, depth, suffix) {
        AgentInput::FoundNested {
            root,
            depth: levels,
            suffix: ending,
            paths,
        } => {
            assert_eq!(
                (root.as_str(), levels, ending.as_str()),
                (asked, depth, suffix)
            );
            paths
        }
        other => panic!("expected FoundNested, got {other:?}"),
    }
}

#[test]
fn nested_find_returns_matches_newest_folder_first() {
    let dir = tempdir();
    let root = dir.path().join("sessions");
    let older = root.join("2025/01/02/rollout-a-X.jsonl");
    let newer = root.join("2026/12/19/rollout-b-X.jsonl");
    touch(&older);
    touch(&newer);
    touch(&root.join("2026/12/19/rollout-c-Y.jsonl"));
    assert_eq!(
        found(&root, 3, "-X.jsonl"),
        [newer.to_str().unwrap(), older.to_str().unwrap()]
    );
}

#[test]
fn nested_find_matches_only_the_exact_depth() {
    let dir = tempdir();
    let root = dir.path();
    for folder in ["", "a", "a/b", "a/b/c", "a/b/c/d", "a/b/c/d/e"] {
        touch(&root.join(folder).join("x"));
    }
    for (depth, path) in [(1, "a/x"), (3, "a/b/c/x"), (4, "a/b/c/d/x")] {
        assert_eq!(found(root, depth, "x"), [root.join(path).to_str().unwrap()]);
    }
}

#[test]
fn nested_find_refuses_bad_requests() {
    let dir = tempdir();
    let root = dir.path();
    touch(&root.join("x"));
    touch(&root.join("a/x"));
    touch(&root.join("a/b/c/d/e/x"));
    for (depth, suffix) in [(0, "x"), (5, "x"), (1, "a/b"), (1, ""), (1, "x\0")] {
        assert!(found(root, depth, suffix).is_empty(), "{depth} {suffix:?}");
    }
    assert_eq!(
        find_nested_at(root, "relative", 1, "x"),
        AgentInput::FoundNested {
            root: "relative".into(),
            depth: 1,
            suffix: "x".into(),
            paths: vec![]
        }
    );
}

#[test]
fn nested_find_follows_no_symlink() {
    let dir = tempdir();
    let root = dir.path().join("sessions");
    let month = root.join("2026/12");
    let outside = dir.path().join("outside");
    touch(&outside.join("rollout-X.jsonl"));
    fs::create_dir_all(month.join("18")).unwrap();
    symlink(&outside, month.join("19")).unwrap();
    symlink(
        outside.join("rollout-X.jsonl"),
        month.join("18/link-X.jsonl"),
    )
    .unwrap();
    fs::create_dir(month.join("18/folder-X.jsonl")).unwrap();
    crate::files::tests::mkfifo(&month.join("18/fifo-X.jsonl"));
    let none: [String; 0] = [];
    assert_eq!(found(&root, 3, "-X.jsonl"), none);

    touch(&month.join("18/file-X.jsonl"));
    symlink(&root, dir.path().join("link")).unwrap();
    assert_eq!(found(&dir.path().join("link"), 3, "-X.jsonl"), none);
    assert_eq!(found(&dir.path().join("link/2026"), 2, "-X.jsonl"), none);
}

#[test]
fn nested_find_stops_at_the_entry_cap_newest_first() {
    let dir = tempdir();
    let month = dir.path().join("2026/12");
    let newest = month.join("19/new-X.jsonl");
    let last = month.join("16/last-X.jsonl");
    touch(&newest);
    touch(&last);
    touch(&month.join("15/old-X.jsonl"));
    // Year, month, five days and two matches use nine entries. Split the
    // rest across two days so a per-folder budget would reach the oldest.
    for day in ["17", "18"] {
        fs::create_dir(month.join(day)).unwrap();
    }
    for i in 0..MAX_FIND_ENTRIES - 9 {
        let day = if i % 2 == 0 { "17" } else { "18" };
        fs::write(month.join(day).join(i.to_string()), []).unwrap();
    }
    assert_eq!(
        found(dir.path(), 3, "-X.jsonl"),
        [newest.to_str().unwrap(), last.to_str().unwrap()]
    );
}

#[test]
fn nested_find_stops_at_the_path_cap_newest_first() {
    let dir = tempdir();
    let mut expected = Vec::new();
    for month in (1..=MAX_FOUND + 1).rev() {
        let path = dir.path().join(format!("2026/{month:02}/01/x"));
        touch(&path);
        expected.push(path.to_str().unwrap().to_owned());
    }
    assert_eq!(found(dir.path(), 3, "x"), expected[..MAX_FOUND]);
}

/// A process may traverse an ancestor like a 0711 /home without permission
/// to read its entries. Deny the fixture owner read access too.
#[test]
fn nested_find_traverses_a_search_only_ancestor() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir();
    let home = dir.path().join("home");
    let root = home.join("user/sessions");
    let file = root.join("day/rollout-X");
    touch(&file);
    fs::set_permissions(&home, fs::Permissions::from_mode(0o111)).unwrap();
    let paths = found(&root, 1, "-X");
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(paths, [file.to_str().unwrap()]);
}
