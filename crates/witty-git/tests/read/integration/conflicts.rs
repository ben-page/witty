use super::*;
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;

#[test]
fn existing_external_tool_works_on_a_private_copy_and_preserves_real_index() {
    let repo = Fixture::diverged();
    repo.conflict(&["merge", "incoming"]);
    fs::write(
        repo.root.path().join(".gitconfig"),
        r#"[merge]
    tool = stub
[mergetool "stub"]
    cmd = printf edited > \"$MERGED\"
    trustExitCode = true
"#,
    )
    .unwrap();
    let before = repo.git(&["ls-files", "-u"]);
    let data = repo.inspect(b"file");
    repo.resolve(&data.guard, Resolution::Tool).unwrap();
    assert_eq!(repo.file(), "edited");
    assert_eq!(repo.git(&["ls-files", "-u"]), before);
    assert!(!repo.dir.join("file.orig").exists());
}

fn pointer_conflict(repo: &Fixture) -> [String; 3] {
    let ids = ["HEAD~1", "HEAD", "incoming"].map(|rev| repo.git(&["rev-parse", rev]));
    let mut input = String::new();
    for (i, oid) in ids.iter().enumerate() {
        writeln!(input, "160000 {oid} {}\tmodule", i + 1).unwrap();
    }
    let mut cmd = Command::new("git")
        .current_dir(&repo.dir)
        .env_clear()
        .envs(environment(&repo.dir))
        .args(["update-index", "--index-info"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    cmd.stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    assert!(cmd.wait().unwrap().success());
    ids
}

#[test]
fn continuation_after_pointer_selection_preserves_nested_worktree() {
    let repo = Fixture::diverged();
    repo.conflict(&["merge", "incoming"]);
    repo.resolve(&repo.inspect(b"file").guard, Resolution::Mark)
        .unwrap();
    fs::create_dir(repo.dir.join("module")).unwrap();
    fs::write(repo.dir.join("module/independent"), "local changes").unwrap();
    let ids = pointer_conflict(&repo);
    let state = repo.inspect(b"module");
    assert_eq!(state.working, Body::Gitlink);
    repo.resolve(&state.guard, Resolution::MarkLink(Side::Incoming))
        .unwrap();
    repo.execute(Request::Transition(Action::Continue)).unwrap();
    assert_eq!(repo.git(&["rev-parse", "HEAD:module"]), ids[2]);
    assert_eq!(
        fs::read_to_string(repo.dir.join("module/independent")).unwrap(),
        "local changes"
    );
}

#[test]
fn pointer_resolution_stages_only_the_reviewed_gitlink() {
    let repo = Fixture::diverged();
    let ids = pointer_conflict(&repo);
    let data = repo.inspect(b"module");
    assert_eq!(data.stages[2].as_ref().unwrap().body, Body::Gitlink);
    repo.resolve(&data.guard, Resolution::MarkLink(Side::Incoming))
        .unwrap();
    assert_eq!(
        repo.git(&["ls-files", "-s", "--", "module"]),
        format!("160000 {} 0\tmodule", ids[2])
    );
    assert!(!repo.dir.join("module").exists());
}

#[test]
fn terminal_conflict_save_is_separate_from_stage_and_can_reopen_elsewhere() {
    let repo = Fixture::diverged();
    repo.conflict(&["merge", "incoming"]);
    let data = repo.inspect(b"file");
    assert_eq!(data.ongoing.kind, Kind::Merge);
    assert_eq!(
        data.ongoing.target,
        Some(repo.git(&["rev-parse", "incoming"]))
    );
    for (i, expected) in ["base\n", "current\n", "incoming\n"].iter().enumerate() {
        assert_eq!(
            data.stages[i].as_ref().unwrap().body,
            Body::Text((*expected).into())
        );
    }
    let old = repo.git(&["ls-files", "-u"]);
    repo.resolve(&data.guard, Resolution::Save("current\r\nincoming".into()))
        .unwrap();
    assert_eq!(repo.file(), "current\r\nincoming");
    assert_eq!(repo.git(&["ls-files", "-u"]), old);
    assert!(repo.resolve(&data.guard, Resolution::Mark).is_err());
    let reopened = repo.inspect(b"file");
    repo.resolve(&reopened.guard, Resolution::Mark).unwrap();
    assert!(repo.git(&["ls-files", "-u"]).is_empty());
    assert_eq!(repo.git(&["show", ":file"]), "current\r\nincoming");
    repo.execute(Request::Transition(Action::Continue)).unwrap();
    assert!(repo.board().ongoing.is_none());
    assert_eq!(
        repo.git(&["rev-list", "-1", "--parents", "HEAD"])
            .split_whitespace()
            .count(),
        3
    );
}

#[test]
fn outside_edit_or_replaced_index_blocks_a_stale_save() {
    let repo = Fixture::diverged();
    repo.conflict(&["merge", "incoming"]);
    let data = repo.inspect(b"file");
    fs::write(repo.dir.join("file"), "agent change").unwrap();
    assert!(
        repo.resolve(&data.guard, Resolution::Save("replacement".into()))
            .is_err()
    );
    let current = repo.inspect(b"file");
    repo.git(&["add", "--", "file"]);
    assert!(
        repo.resolve(&current.guard, Resolution::Take(Side::Current))
            .is_err()
    );
    assert_eq!(repo.file(), "agent change");
    assert_eq!(repo.git(&["show", ":file"]), "agent change");
}

#[test]
fn deletion_requires_a_second_step_to_remove_the_index_entries() {
    let repo = Fixture::new();
    repo.commit("base");
    repo.git(&["switch", "-c", "incoming"]);
    repo.git(&["rm", "--", "file"]);
    repo.git(&["commit", "-m", "remove"]);
    repo.git(&["switch", "main"]);
    repo.commit("modify");
    repo.conflict(&["merge", "incoming"]);
    let data = repo.inspect(b"file");
    assert!(data.stages[2].is_none());
    repo.resolve(&data.guard, Resolution::Take(Side::Incoming))
        .unwrap();
    assert!(!repo.dir.join("file").exists());
    assert!(
        repo.root
            .path()
            .join(".local/share/Trash/files/file")
            .is_file()
    );
    let deleted = repo.inspect(b"file");
    assert_eq!(deleted.working, Body::Deleted);
    repo.resolve(&deleted.guard, Resolution::Mark).unwrap();
    assert!(repo.git(&["ls-files", "-s"]).is_empty());
}

#[test]
fn taking_a_binary_side_preserves_executable_mode_without_staging() {
    let repo = Fixture::new();
    repo.commit("base");
    repo.git(&["switch", "-c", "incoming"]);
    fs::write(repo.dir.join("file"), b"\x00incoming\xff").unwrap();
    fs::set_permissions(repo.dir.join("file"), fs::Permissions::from_mode(0o755)).unwrap();
    repo.git(&["add", "--", "file"]);
    repo.git(&["commit", "-m", "binary"]);
    repo.git(&["switch", "main"]);
    repo.commit("current");
    repo.conflict(&["merge", "incoming"]);
    let data = repo.inspect(b"file");
    let stage = data.stages[2].as_ref().unwrap();
    assert_eq!(stage.body, Body::Binary);
    assert_eq!(stage.mode, 0o100_755);
    repo.resolve(&data.guard, Resolution::Take(Side::Incoming))
        .unwrap();
    assert_eq!(
        fs::read(repo.dir.join("file")).unwrap(),
        b"\x00incoming\xff"
    );
    assert_ne!(
        fs::metadata(repo.dir.join("file"))
            .unwrap()
            .permissions()
            .mode()
            & 0o111,
        0
    );
    assert!(!repo.git(&["ls-files", "-u"]).is_empty());
}

#[test]
fn freshly_substituted_symlink_never_redirects_a_save() {
    let repo = Fixture::diverged();
    repo.conflict(&["merge", "incoming"]);
    let data = repo.inspect(b"file");
    let other = repo.dir.join("separate");
    fs::write(&other, "untouched").unwrap();
    fs::remove_file(repo.dir.join("file")).unwrap();
    std::os::unix::fs::symlink(&other, repo.dir.join("file")).unwrap();
    assert!(
        repo.resolve(&data.guard, Resolution::Save("replacement".into()))
            .is_err()
    );
    assert_eq!(fs::read_to_string(other).unwrap(), "untouched");
}

#[test]
fn locked_index_blocks_a_save_and_is_never_removed() {
    let repo = Fixture::diverged();
    repo.conflict(&["merge", "incoming"]);
    let current = repo.inspect(b"file");
    let before = repo.file();
    let lock = repo.dir.join(".git/index.lock");
    fs::write(&lock, b"owned by another process").unwrap();
    assert!(
        repo.resolve(&current.guard, Resolution::Save("new text".into()))
            .is_err()
    );
    assert_eq!(repo.file(), before);
    assert_eq!(fs::read(&lock).unwrap(), b"owned by another process");
}

#[test]
fn both_rename_destinations_and_the_missing_source_are_independent() {
    let repo = Fixture::new();
    repo.commit("base");
    repo.git(&["switch", "-c", "incoming"]);
    repo.git(&["mv", "file", "from topic"]);
    repo.git(&["commit", "-m", "topic rename"]);
    repo.git(&["switch", "main"]);
    repo.git(&["mv", "file", "from main"]);
    repo.git(&["commit", "-m", "main rename"]);
    repo.conflict(&["merge", "incoming"]);
    let current = repo.inspect(b"from main");
    let incoming = repo.inspect(b"from topic");
    assert!(current.stages[1].is_some() && current.stages[2].is_none());
    assert!(incoming.stages[1].is_none() && incoming.stages[2].is_some());
    repo.resolve(&current.guard, Resolution::Mark).unwrap();
    let missing = repo.inspect(b"file");
    assert_eq!(missing.working, Body::Deleted);
    repo.resolve(&missing.guard, Resolution::Mark).unwrap();
    assert!(repo.git(&["ls-files", "-u"]).ends_with("from topic"));
    assert_eq!(
        fs::read_to_string(repo.dir.join("from main")).unwrap(),
        "base\n"
    );
}

#[test]
fn tool_result_cannot_replace_an_external_edit_made_during_the_tool() {
    let repo = Fixture::diverged();
    repo.conflict(&["merge", "incoming"]);
    fs::write(
        repo.root.path().join(".gitconfig"),
        format!(
            r#"[merge]
    tool = race
[mergetool "race"]
    cmd = printf outside > '{}/file' && printf inside > \"$MERGED\"
    trustExitCode = true
"#,
            repo.dir.display()
        ),
    )
    .unwrap();
    let data = repo.inspect(b"file");
    assert!(repo.resolve(&data.guard, Resolution::Tool).is_err());
    assert_eq!(repo.file(), "outside");
    assert!(!repo.git(&["ls-files", "-u"]).is_empty());
}

#[test]
fn operation_marker_replacement_invalidates_an_unchanged_file_ticket() {
    let repo = Fixture::diverged();
    repo.conflict(&["merge", "incoming"]);
    let data = repo.inspect(b"file");
    let before = repo.file();
    fs::write(
        repo.dir.join(".git/MERGE_HEAD"),
        repo.git(&["rev-parse", "HEAD"]),
    )
    .unwrap();
    assert!(
        repo.resolve(&data.guard, Resolution::Save("new".into()))
            .is_err()
    );
    assert_eq!(repo.file(), before);
}

#[test]
fn partial_result_can_be_finished_by_a_fresh_reader_without_the_first_ticket() {
    let mut repo = Fixture::new();
    let common = (0..12).fold(String::new(), |mut text, i| {
        writeln!(text, "unchanged {i}").unwrap();
        text
    });
    repo.commit(&format!("base 1\n{common}base 2"));
    repo.git(&["switch", "-c", "incoming"]);
    repo.commit(&format!("incoming 1\n{common}incoming 2"));
    repo.git(&["switch", "main"]);
    repo.commit(&format!("current 1\n{common}current 2"));
    repo.conflict(&["merge", "incoming"]);
    let first = repo.inspect(b"file");
    let Body::Text(text) = &first.working else {
        panic!()
    };
    assert_eq!(text.matches("<<<<<<<").count(), 2);
    let (_, rest) = text.split_once(">>>>>>> incoming\n").unwrap();
    let partial = format!("current 1\n{rest}");
    repo.resolve(&first.guard, Resolution::Save(partial.clone()))
        .unwrap();
    drop(first);
    repo.reader = Git::new(environment(repo.root.path()));
    let second = repo.inspect(b"file");
    assert_eq!(second.working, Body::Text(partial));
    let finished = format!("current 1\n{common}incoming 2\n");
    repo.resolve(&second.guard, Resolution::Save(finished.clone()))
        .unwrap();
    repo.resolve(&repo.inspect(b"file").guard, Resolution::Mark)
        .unwrap();
    repo.execute(Request::Transition(Action::Continue)).unwrap();
    assert_eq!(repo.file(), finished);
    assert!(repo.board().files.is_empty());
}
