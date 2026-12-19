//! Disposable repositories with no inherited Git configuration.

#![allow(clippy::unwrap_used, clippy::assert_is_empty)]
use std::path::Path;
use std::process::Command;
use std::{env, ffi::OsString, fs};
use tempfile::TempDir;
use witty_core::git::{Data, Failure, Identity, Query, Reader, Scope, Snapshot};
use witty_git::Git;

fn git(dir: &Path, args: &[&str]) -> String {
    String::from_utf8(git_bytes(dir, args))
        .unwrap()
        .trim_end()
        .to_owned()
}

/// Keep the exact bytes when a trailing newline matters.
fn git_bytes(dir: &Path, args: &[&str]) -> Vec<u8> {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir).env_clear().envs(environment(dir));
    let out = cmd
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn environment(dir: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("HOME".into(), dir.into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("PATH".into(), env::var_os("PATH").unwrap()),
    ]
}

fn repo() -> (TempDir, Git) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    git(dir, &["init", "-b", "main", "repo"]);
    let reader = Git::new(environment(dir));
    (tmp, reader)
}

#[allow(clippy::needless_pass_by_value)] // Tests pass each selector directly.
fn read(
    git: &Git,
    dir: &Path,
    pinned: Option<&Identity>,
    query: Query,
) -> Result<(Identity, Data), Failure> {
    git.read(dir.to_str().unwrap(), pinned, &query, &|| false)
}

fn snapshot(git: &Git, dir: &Path) -> (Identity, Snapshot) {
    let (id, Data::Snapshot(snapshot)) = read(git, dir, None, Query::Snapshot).unwrap() else {
        panic!()
    };
    (id, *snapshot)
}

fn preview(git: &Git, dir: &Path, id: &Identity, query: Query) -> String {
    let (_, Data::Preview(patch)) = read(git, dir, Some(id), query).unwrap() else {
        panic!()
    };
    patch.text
}

fn file(scope: Scope, path: &[u8]) -> Query {
    Query::File {
        options: witty_core::git::DiffOptions::default(),
        scope,
        path: path.to_vec(),
        original: None,
    }
}

mod comparison;
mod explore;
mod history;
mod sidebar;
mod worktrees;

#[test]
fn untracked_nested_repository_has_an_informational_preview() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    git(&dir, &["commit", "--allow-empty", "-m", "base"]);
    git(&dir, &["init", "nested"]);
    fs::write(dir.join("nested/inner"), "inner contents").unwrap();

    let (id, board) = snapshot(&reader, &dir);
    assert_eq!(board.branch, "main");
    assert_eq!(board.files.len(), 1);
    let row = &board.files[0];
    assert_eq!(row.xy, *b"??");
    assert_eq!(row.path, b"nested/");
    let query = file(Scope::Untracked, &row.path);
    let (_, Data::Preview(p)) = read(&reader, &dir, Some(&id), query).unwrap() else {
        panic!()
    };
    assert!(p.text.contains("Untracked directory"));
    assert!(!p.text.contains("inner contents"));
    assert!(p.evidence.is_none());
    assert_eq!(
        read(
            &reader,
            &dir,
            Some(&id),
            file(Scope::Untracked, b"../nested/")
        ),
        Err(Failure::Invalid)
    );
}

#[test]
fn paths_round_trip_as_bytes_and_literal_pathspecs() {
    use std::os::unix::ffi::OsStrExt as _;
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    let name = b":(glob)*\n\xff";
    fs::write(dir.join(std::ffi::OsStr::from_bytes(name)), "visible\n").unwrap();
    fs::write(dir.join("other"), "unrelated\n").unwrap();
    git(&dir, &["add", "--all"]);
    let (id, s) = snapshot(&reader, &dir);
    assert!(s.files.iter().any(|f| f.path == name));
    let patch = preview(&reader, &dir, &id, file(Scope::Staged, name));
    assert!(patch.contains("+visible"));
    assert!(!patch.contains("unrelated"));
}

#[test]
fn renamed_paths_conflicts_and_first_parent_merges_are_distinct() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    fs::write(dir.join("was here"), "base\n").unwrap();
    git(&dir, &["add", "--all"]);
    git(&dir, &["commit", "-m", "base"]);
    git(&dir, &["mv", "was here", "now here\n"]);
    fs::write(dir.join("now here\n"), "edited\n").unwrap();
    let (id, snap) = snapshot(&reader, &dir);
    assert_eq!(snap.files.len(), 1);
    let f = &snap.files[0];
    assert_eq!(f.xy, *b"RM");
    assert_eq!(f.path, b"now here\n");
    assert_eq!(f.original.as_deref(), Some(b"was here".as_slice()));
    let patch = preview(
        &reader,
        &dir,
        &id,
        Query::File {
            options: witty_core::git::DiffOptions::default(),
            scope: Scope::Staged,
            path: f.path.clone(),
            original: f.original.clone(),
        },
    );
    assert!(patch.contains("rename from was here"), "{patch}");
    let patch = preview(&reader, &dir, &id, file(Scope::Unstaged, &f.path));
    assert!(patch.contains("-base\n+edited"), "{patch}");
    git(&dir, &["commit", "-am", "rename"]);
    git(&dir, &["checkout", "-b", "other"]);
    fs::write(dir.join("now here\n"), "their edit\n").unwrap();
    git(&dir, &["commit", "-am", "other"]);
    git(&dir, &["checkout", "main"]);
    fs::write(dir.join("now here\n"), "our edit\n").unwrap();
    git(&dir, &["commit", "-am", "ours"]);
    let merge = Command::new("git")
        .env_clear()
        .envs(environment(&dir))
        .current_dir(&dir)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "merge",
            "other",
        ])
        .output()
        .unwrap();
    assert_eq!(merge.status.code(), Some(1));
    let (_, snap) = snapshot(&reader, &dir);
    assert!(snap.files[0].conflict);
    assert_eq!(snap.files[0].path, b"now here\n");
    let patch = preview(
        &reader,
        &dir,
        &id,
        file(Scope::Conflict, &snap.files[0].path),
    );
    assert!(
        patch.contains("our edit") && patch.contains("their edit"),
        "{patch}"
    );
    fs::write(dir.join("now here\n"), "resolved\n").unwrap();
    git(&dir, &["add", "--all"]);
    git(&dir, &["commit", "-m", "resolved"]);
    let (_, snap) = snapshot(&reader, &dir);
    assert_eq!(snap.commits[0].parents.len(), 2);
    let patch = preview(
        &reader,
        &dir,
        &id,
        Query::Commit(snap.commits[0].oid.clone()),
    );
    assert!(patch.contains("-our edit\n+resolved"), "{patch}");
    assert!(!patch.contains("-their edit"));
}

#[test]
fn reads_do_not_update_the_index_run_external_diffs_or_follow_a_symlink() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    fs::write(dir.join("text"), "before\n").unwrap();
    fs::write(dir.join("binary"), b"before\0").unwrap();
    git(&dir, &["add", "--all"]);
    git(&dir, &["commit", "-m", "files"]);
    git(
        &dir,
        &["config", "diff.external", "touch should-not-run; false"],
    );
    git(
        &dir,
        &[
            "config",
            "diff.runner.textconv",
            "touch should-not-run; false",
        ],
    );
    fs::write(dir.join(".gitattributes"), "text diff=runner\n").unwrap();
    fs::write(dir.join("text"), "after\n").unwrap();
    fs::write(dir.join("binary"), b"after\0").unwrap();
    fs::write(tmp.path().join("outside"), "private content\n").unwrap();
    std::os::unix::fs::symlink("../outside", dir.join("shortcut")).unwrap();
    let index = dir.join(".git/index");
    let before = fs::read(&index).unwrap();
    let modified = fs::metadata(&index).unwrap().modified().unwrap();
    let (id, _) = snapshot(&reader, &dir);
    let patch = preview(&reader, &dir, &id, file(Scope::Unstaged, b"text"));
    assert!(patch.contains("+after"));
    let binary = preview(&reader, &dir, &id, file(Scope::Unstaged, b"binary"));
    assert!(binary.contains("Binary files"));
    let link = preview(&reader, &dir, &id, file(Scope::Untracked, b"shortcut"));
    assert!(link.contains("+../outside"));
    assert!(!link.contains("private content"));
    assert!(!dir.join("should-not-run").exists());
    assert_eq!(fs::read(&index).unwrap(), before);
    assert_eq!(fs::metadata(index).unwrap().modified().unwrap(), modified);
    fs::write(dir.join(".gitignore"), "shortcut\n").unwrap();
    assert_eq!(
        read(
            &reader,
            &dir,
            Some(&id),
            file(Scope::Untracked, b"shortcut")
        ),
        Err(Failure::Read)
    );
}

#[test]
fn a_preview_and_status_tell_the_reader_when_they_are_partial() {
    use witty_core::git::{MAX_FILES, MAX_PATCH};
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    fs::write(dir.join("a"), "line\n".repeat(MAX_PATCH / 4)).unwrap();
    for n in 0..MAX_FILES {
        fs::write(dir.join(format!("z{n}")), "").unwrap();
    }
    let (id, snap) = snapshot(&reader, &dir);
    assert_eq!(snap.files.len(), MAX_FILES);
    assert!(snap.incomplete);
    let (_, Data::Preview(p)) =
        read(&reader, &dir, Some(&id), file(Scope::Untracked, b"a")).unwrap()
    else {
        panic!()
    };
    assert!(p.truncated);
    assert!(p.text.len() <= MAX_PATCH);
}
mod remote;

mod extensions;
mod integration;
mod local;
mod manage;
mod recovery;
mod rewrite;
mod stage;

fn basis(s: &Snapshot) -> witty_core::git::write::Basis {
    witty_core::git::write::Basis {
        generation: 1,
        board: std::sync::Arc::new(s.clone()),
        ..Default::default()
    }
}

fn prepare(
    git: &Git,
    id: &Identity,
    base: &witty_core::git::write::Basis,
    request: &witty_core::git::write::Request,
) -> Result<witty_core::git::write::Prepared, witty_core::git::write::Problem> {
    git.writer().unwrap().prepare(Some(id), base, request, &())
}

fn apply(
    git: &Git,
    id: &Identity,
    base: &witty_core::git::write::Basis,
    request: &witty_core::git::write::Request,
    plan: &witty_core::git::write::Preview,
) -> Result<witty_core::git::write::Success, witty_core::git::write::Problem> {
    git.writer()
        .unwrap()
        .apply(Some(id), base, request, plan, &())
}
