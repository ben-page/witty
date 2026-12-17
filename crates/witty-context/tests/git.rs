//! The git provider against the real `git`.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::path::Path;
use std::process::Command;

use common::{FakeClock, canon, config, counting_git, git, given, line_count, repo_with_commit};
use witty_context::GitProvider;
use witty_core::{Branch, ContextFact, ContextProvider, GitContext};

fn ctx(p: &mut GitProvider, dir: &Path) -> GitContext {
    let cwd = canon(dir);
    match p.resolve(&given(&cwd)) {
        Ok(Some(ContextFact::Git(g))) => g,
        other => panic!("no git context for {cwd}: {other:?}"),
    }
}

fn named(b: &str) -> Branch {
    Branch::Named(b.to_owned())
}

#[test]
fn plain_repo_has_repo_worktree_and_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("myrepo");
    repo_with_commit(&root);
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    let mut p = GitProvider::new();
    let g = ctx(&mut p, &root.join("a/b"));
    assert_eq!(g.repo_name, "myrepo");
    assert_eq!(g.repo.as_str(), format!("{}/.git", canon(&root)));
    assert_eq!(g.worktree, Some(canon(&root)));
    assert_eq!(g.branch, named("main"));
}

#[test]
fn worktrees_share_one_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let main = tmp.path().join("main");
    repo_with_commit(&main);
    git(&main, &["worktree", "add", "-q", "../wt", "-b", "feat"]);
    let wt = tmp.path().join("wt");
    let mut p = GitProvider::new();
    let a = ctx(&mut p, &main);
    let b = ctx(&mut p, &wt);
    assert_eq!(a.repo, b.repo);
    assert_eq!(a.repo_name, "main");
    assert_eq!(b.repo_name, "main");
    assert_eq!(a.worktree, Some(canon(&main)));
    assert_eq!(b.worktree, Some(canon(&wt)));
    assert_eq!(a.branch, named("main"));
    assert_eq!(b.branch, named("feat"));
}

#[test]
fn submodule_is_its_own_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let other = tmp.path().join("other");
    repo_with_commit(&other);
    let sup = tmp.path().join("super");
    repo_with_commit(&sup);
    git(
        &sup,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            other.to_str().unwrap(),
            "sub",
        ],
    );
    git(&sup, &["commit", "-q", "-m", "add sub"]);
    let mut p = GitProvider::new();
    let s = ctx(&mut p, &sup);
    let g = ctx(&mut p, &sup.join("sub"));
    assert_eq!(g.repo_name, "sub");
    assert_ne!(g.repo, s.repo);
    assert_eq!(g.worktree, Some(canon(&sup.join("sub"))));
}

#[test]
fn bare_repo_has_no_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let bare = tmp.path().join("proj.git");
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare"]);
    let mut p = GitProvider::new();
    let g = ctx(&mut p, &bare);
    assert_eq!(g.repo_name, "proj");
    assert_eq!(g.worktree, None);
    assert_eq!(g.repo.as_str(), canon(&bare));

    let normal = tmp.path().join("normal");
    repo_with_commit(&normal);
    let w = ctx(&mut p, &normal);
    let inside = ctx(&mut p, &normal.join(".git"));
    assert_eq!(inside.repo, w.repo);
    assert_eq!(inside.worktree, None);
    assert_eq!(inside.branch, named("main"));
}

#[test]
fn detached_head_shows_short_id() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("r");
    repo_with_commit(&root);
    git(&root, &["checkout", "-q", "--detach"]);
    let short = git(&root, &["rev-parse", "--short=7", "HEAD"]);
    let mut p = GitProvider::new();
    let g = ctx(&mut p, &root);
    let Branch::Detached(id) = &g.branch else {
        panic!("not detached: {:?}", g.branch)
    };
    assert_eq!(id.len(), 7);
    assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(*id, short);
}

#[test]
fn unborn_branch_is_named() {
    let tmp = tempfile::tempdir().unwrap();
    git(tmp.path(), &["init", "-q"]);
    let mut p = GitProvider::new();
    assert_eq!(ctx(&mut p, tmp.path()).branch, named("main"));
}

/// Fails the test, naming the version, unless the installed git has the reftable format (2.45).
fn require_reftable_git() {
    let v = git_version();
    assert!(
        v >= (2, 45),
        "this test needs git 2.45 or newer for the reftable format; found {}.{}",
        v.0,
        v.1
    );
}

/// The installed git's (major, minor) version.
fn git_version() -> (u32, u32) {
    let out = Command::new("git").arg("--version").output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let ver = text.split_whitespace().nth(2).unwrap();
    let mut parts = ver.split('.').map(|n| n.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

#[test]
fn reftable_branch_is_read() {
    require_reftable_git();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("rt");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "--ref-format=reftable"]);
    git(&root, &["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&root, &["switch", "-q", "-c", "topic"]);
    let head = std::fs::read_to_string(root.join(".git/HEAD")).unwrap();
    assert_eq!(head.trim(), "ref: refs/heads/.invalid", "precondition");
    let mut p = GitProvider::new();
    assert_eq!(ctx(&mut p, &root).branch, named("topic"));
    git(&root, &["checkout", "-q", "--detach"]);
    let short = git(&root, &["rev-parse", "--short=7", "HEAD"]);
    assert_eq!(ctx(&mut p, &root).branch, Branch::Detached(short));
}

#[test]
fn branch_switch_is_seen_on_the_next_resolve() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("r");
    repo_with_commit(&root);
    let mut p = GitProvider::new();
    assert_eq!(ctx(&mut p, &root).branch, named("main"));
    git(&root, &["switch", "-q", "-c", "other"]);
    assert_eq!(ctx(&mut p, &root).branch, named("other"));
}

#[test]
fn not_a_repo_is_none() {
    let tmp = tempfile::tempdir().unwrap();
    let status = Command::new("git")
        .env_clear()
        .envs(common::clean_env())
        .arg("-C")
        .arg(tmp.path())
        .args(["rev-parse", "--git-dir"])
        .stderr(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success(), "precondition: the temp dir is in a repo");
    let mut p = GitProvider::new();
    assert_eq!(p.resolve(&given(&canon(tmp.path()))), Ok(None));
}

#[test]
fn missing_folder_is_none() {
    let tmp = tempfile::tempdir().unwrap();
    let mut p = GitProvider::new();
    let missing = format!("{}/does-not-exist", canon(tmp.path()));
    assert_eq!(p.resolve(&given(&missing)), Ok(None));
    assert_eq!(p.resolve(&given("")), Ok(None));
    assert_eq!(p.resolve(&given("relative/path")), Ok(None));
}

#[test]
fn watch_names_head() {
    let tmp = tempfile::tempdir().unwrap();
    let main = tmp.path().join("main");
    repo_with_commit(&main);
    git(&main, &["worktree", "add", "-q", "../wt", "-b", "feat"]);
    let mut p = GitProvider::new();
    let fact = p.resolve(&given(&canon(&main))).unwrap().unwrap();
    let files = p.watch(&fact);
    let head = format!("{}/.git/HEAD", canon(&main));
    assert_eq!(files, vec![head.clone()]);
    assert!(Path::new(&head).is_file());

    // A linked worktree watches its own HEAD, not the main one.
    let fact = p
        .resolve(&given(&canon(&tmp.path().join("wt"))))
        .unwrap()
        .unwrap();
    let files = p.watch(&fact);
    assert_eq!(
        files,
        vec![format!("{}/.git/worktrees/wt/HEAD", canon(&main))]
    );
    assert!(Path::new(&files[0]).is_file());
}

#[test]
fn watch_names_the_reftable_list() {
    require_reftable_git();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("rt");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "--ref-format=reftable"]);
    let mut p = GitProvider::new();
    let fact = p.resolve(&given(&canon(&root))).unwrap().unwrap();
    let git_dir = format!("{}/.git", canon(&root));
    assert_eq!(
        p.watch(&fact),
        vec![
            format!("{git_dir}/HEAD"),
            format!("{git_dir}/reftable/tables.list")
        ]
    );
}

#[test]
fn reftable_worktree_switch_is_watched() {
    require_reftable_git();
    let tmp = tempfile::tempdir().unwrap();
    let main = tmp.path().join("main");
    std::fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q", "--ref-format=reftable"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&main, &["branch", "feat"]);
    git(&main, &["branch", "other"]);
    git(&main, &["worktree", "add", "-q", "../wt", "other"]);
    let wt = tmp.path().join("wt");
    let mut p = GitProvider::new();
    assert_eq!(ctx(&mut p, &wt).branch, named("other"));
    let fact = p.resolve(&given(&canon(&wt))).unwrap().unwrap();
    let files = p.watch(&fact);
    let git_dir = format!("{}/.git/worktrees/wt", canon(&main));
    let own_stack = format!("{git_dir}/reftable/tables.list");
    assert!(files.contains(&own_stack), "{files:?}");
    let mut deduped = files.clone();
    deduped.dedup();
    assert_eq!(deduped, files);

    let before: Vec<Option<Vec<u8>>> = files.iter().map(|f| std::fs::read(f).ok()).collect();
    git(&wt, &["switch", "-q", "feat"]);
    let after: Vec<Option<Vec<u8>>> = files.iter().map(|f| std::fs::read(f).ok()).collect();
    assert_ne!(before, after, "no watched file changed: {files:?}");
    assert_eq!(ctx(&mut p, &wt).branch, named("feat"));
}

#[test]
fn a_known_folder_refreshes_without_spawning() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("r");
    repo_with_commit(&root);
    let count = tmp.path().join("count");
    let program = counting_git(tmp.path(), &count);
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    assert_eq!(ctx(&mut p, &root).branch, named("main"));
    let first = line_count(&count);
    assert_eq!(first, 1);
    assert_eq!(ctx(&mut p, &root).branch, named("main"));
    git(&root, &["switch", "-q", "-c", "other"]);
    assert_eq!(ctx(&mut p, &root).branch, named("other"));
    assert_eq!(line_count(&count), first);
}

#[test]
fn a_new_repo_inside_a_known_folder_is_seen() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("r");
    repo_with_commit(&root);
    let deep = root.join("a/b");
    std::fs::create_dir_all(&deep).unwrap();
    let mut p = GitProvider::new();
    assert_eq!(
        ctx(&mut p, &deep).repo.as_str(),
        format!("{}/.git", canon(&root))
    );
    // The new repo is in the middle folder, not the cwd.
    git(&root.join("a"), &["init", "-q"]);
    let g = ctx(&mut p, &deep);
    assert_eq!(g.repo.as_str(), format!("{}/a/.git", canon(&root)));
    assert_eq!(g.worktree, Some(format!("{}/a", canon(&root))));
}

#[test]
fn a_worktree_added_inside_a_known_folder_is_seen() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("r");
    repo_with_commit(&root);
    let wt = root.join("wt");
    std::fs::create_dir_all(&wt).unwrap();
    let mut p = GitProvider::new();
    assert_eq!(ctx(&mut p, &wt).worktree, Some(canon(&root)));
    // `.git` here is a file, not a folder.
    git(&root, &["worktree", "add", "-q", "wt", "-b", "x"]);
    let g = ctx(&mut p, &wt);
    assert_eq!(g.repo.as_str(), format!("{}/.git", canon(&root)));
    assert_eq!(g.worktree, Some(canon(&wt)));
    assert_eq!(g.branch, named("x"));
}

#[test]
fn a_new_repo_inside_a_known_folder_reached_through_a_symlink_is_seen() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("r");
    repo_with_commit(&root);
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    std::os::unix::fs::symlink(&root, tmp.path().join("link")).unwrap();
    // Not canonical: it goes through the link.
    let cwd = format!("{}/link/a/b", tmp.path().display());
    let mut p = GitProvider::new();
    let Ok(Some(ContextFact::Git(g))) = p.resolve(&given(&cwd)) else {
        panic!("no context for {cwd}");
    };
    assert_eq!(g.repo.as_str(), format!("{}/.git", canon(&root)));
    git(&root.join("a"), &["init", "-q"]);
    let Ok(Some(ContextFact::Git(g))) = p.resolve(&given(&cwd)) else {
        panic!("no context for {cwd}");
    };
    assert_eq!(g.repo.as_str(), format!("{}/a/.git", canon(&root)));
}

#[test]
fn a_known_subfolder_refreshes_without_spawning() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("r");
    repo_with_commit(&root);
    let deep = root.join("a/b");
    std::fs::create_dir_all(&deep).unwrap();
    let count = tmp.path().join("count");
    let program = counting_git(tmp.path(), &count);
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    assert_eq!(ctx(&mut p, &deep).branch, named("main"));
    assert_eq!(line_count(&count), 1);
    assert_eq!(ctx(&mut p, &deep).branch, named("main"));
    assert_eq!(line_count(&count), 1);
}

#[test]
fn watch_names_only_the_git_dir_of_the_last_resolve() {
    let tmp = tempfile::tempdir().unwrap();
    let main = tmp.path().join("main");
    repo_with_commit(&main);
    git(&main, &["worktree", "add", "-q", "../wt", "-b", "feat"]);
    let mut p = GitProvider::new();
    let git_dir = format!("{}/.git", canon(&main));
    let f1 = p.resolve(&given(&git_dir)).unwrap().unwrap();
    assert_eq!(p.watch(&f1), vec![format!("{git_dir}/HEAD")]);
    let linked = format!("{git_dir}/worktrees/wt");
    let f2 = p.resolve(&given(&linked)).unwrap().unwrap();
    let ContextFact::Git(g2) = &f2 else {
        panic!("not git")
    };
    assert_eq!(
        (g2.worktree.clone(), g2.branch.clone()),
        (None, named("feat"))
    );
    assert_eq!(p.watch(&f2), vec![format!("{linked}/HEAD")]);
    assert!(!p.watch(&f1).iter().any(|f| f.contains("worktrees/wt/HEAD")));
}

/// Sets `path`'s modification time one hour back.
fn back_date(path: &Path) {
    back_date_by(path, 3600);
}

/// Sets `path`'s modification time `secs` seconds back.
fn back_date_by(path: &Path, secs: u64) {
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
    std::fs::File::open(path)
        .unwrap()
        .set_modified(then)
        .unwrap();
}

/// A repo `r` with a stray `.git` made by `make_stray` at `r/a`, and the
/// folder `r/a/b`.
fn repo_with_stray(
    tmp: &Path,
    make_stray: impl FnOnce(&Path),
) -> (std::path::PathBuf, std::path::PathBuf) {
    let root = tmp.join("r");
    repo_with_commit(&root);
    let deep = root.join("a/b");
    std::fs::create_dir_all(&deep).unwrap();
    make_stray(&root.join("a"));
    (root, deep)
}

#[test]
fn a_folder_under_an_empty_git_folder_is_served_from_the_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, deep) = repo_with_stray(tmp.path(), |a| {
        std::fs::create_dir(a.join(".git")).unwrap();
        back_date(&a.join(".git"));
    });
    let count = tmp.path().join("count");
    let program = counting_git(tmp.path(), &count);
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    assert_eq!(
        ctx(&mut p, &deep).repo.as_str(),
        format!("{}/.git", canon(&root))
    );
    assert_eq!(line_count(&count), 1);
    assert_eq!(
        ctx(&mut p, &deep).repo.as_str(),
        format!("{}/.git", canon(&root))
    );
    assert_eq!(line_count(&count), 1, "the second resolve starts no git");
}

#[test]
fn a_stray_git_folder_with_a_bad_head_is_served_from_the_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, deep) = repo_with_stray(tmp.path(), |a| {
        let stray = a.join(".git");
        std::fs::create_dir(&stray).unwrap();
        std::fs::write(stray.join("HEAD"), "junk\n").unwrap();
        back_date(&stray.join("HEAD"));
        back_date(&stray);
    });
    let count = tmp.path().join("count");
    let program = counting_git(tmp.path(), &count);
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    let outer = format!("{}/.git", canon(&root));
    assert_eq!(ctx(&mut p, &deep).repo.as_str(), outer);
    assert_eq!(ctx(&mut p, &deep).repo.as_str(), outer);
    assert_eq!(line_count(&count), 1, "the second resolve starts no git");
}

#[test]
fn a_stray_head_made_valid_in_place_is_seen() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, deep) = repo_with_stray(tmp.path(), |a| {
        let stray = a.join(".git");
        std::fs::create_dir_all(stray.join("objects")).unwrap();
        std::fs::create_dir_all(stray.join("refs")).unwrap();
        // The same length as the valid `HEAD` written later.
        std::fs::write(stray.join("HEAD"), "junkjunkjunkjunkjunk\n").unwrap();
        back_date(&stray.join("HEAD"));
        back_date(&stray);
    });
    let count = tmp.path().join("count");
    let program = counting_git(tmp.path(), &count);
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    let outer = format!("{}/.git", canon(&root));
    assert_eq!(ctx(&mut p, &deep).repo.as_str(), outer);
    // In place: the stray folder's own length and modification time stay.
    let head = root.join("a/.git/HEAD");
    std::fs::write(&head, "ref: refs/heads/main\n").unwrap();
    back_date_by(&head, 7200);
    assert_eq!(
        ctx(&mut p, &deep).repo.as_str(),
        format!("{}/a/.git", canon(&root))
    );
}

#[test]
fn git_init_in_a_stray_git_folder_is_seen() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, deep) = repo_with_stray(tmp.path(), |a| {
        std::fs::create_dir(a.join(".git")).unwrap();
        back_date(&a.join(".git"));
    });
    let count = tmp.path().join("count");
    let program = counting_git(tmp.path(), &count);
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    assert_eq!(
        ctx(&mut p, &deep).repo.as_str(),
        format!("{}/.git", canon(&root))
    );
    ctx(&mut p, &deep);
    git(&root.join("a"), &["init", "-q"]);
    git(
        &root.join("a"),
        &["commit", "-q", "--allow-empty", "-m", "inner"],
    );
    // Old enough to be trusted, and not the stamps recorded at discovery.
    back_date_by(&root.join("a/.git/HEAD"), 7200);
    back_date_by(&root.join("a/.git"), 7200);
    assert_eq!(
        ctx(&mut p, &deep).repo.as_str(),
        format!("{}/a/.git", canon(&root))
    );
}

#[test]
fn a_stray_git_modified_just_now_is_not_trusted() {
    let tmp = tempfile::tempdir().unwrap();
    let (_root, deep) = repo_with_stray(tmp.path(), |a| {
        std::fs::create_dir(a.join(".git")).unwrap();
    });
    let count = tmp.path().join("count");
    let program = counting_git(tmp.path(), &count);
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    ctx(&mut p, &deep);
    ctx(&mut p, &deep);
    assert_eq!(line_count(&count), 2, "a fresh stray is asked about again");
}
