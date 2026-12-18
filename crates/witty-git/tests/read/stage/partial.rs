use super::*;

fn pick(action: Action, selection: Selection) -> Write {
    request(Request::Partial {
        action,
        review: 44,
        selection,
    })
}

fn lines(text: &str, wanted: &[&str]) -> Selection {
    let rows = text
        .lines()
        .enumerate()
        .filter(|(_, line)| wanted.contains(line))
        .map(|(i, _)| u32::try_from(i).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), wanted.len());
    Selection::Lines(rows)
}

#[test]
fn sparse_stage_preserves_index_worktree_and_commit_bytes_for_crlf_and_missing_newline() {
    let c = Checkout::new();
    let path = "name with spaces";
    c.file(path, b"1\r\n2\r\n3\r\n4\r\n5");
    c.call(&["add", "--", path]);
    c.call(&["commit", "-m", "initial"]);
    c.file(path, b"1\r\n2\r\n3 staged\r\n4\r\n5");
    c.call(&["add", "--", path]);
    let working = b"first\r\n2\r\n3 unstaged\r\n4\r\nlast";
    c.file(path, working);
    let mut query = file(Scope::Unstaged, path.as_bytes());
    if let Query::File { options, .. } = &mut query {
        options.context = 0;
    }
    let (id, b, text) = c.review(query);
    let changed = lines(&text, &["-1", "+first", "-5", "+last"]);
    c.execute(&id, &b, &pick(Action::Stage, changed)).unwrap();
    let expected = b"first\r\n2\r\n3 staged\r\n4\r\nlast";
    assert_eq!(c.bytes(":name with spaces"), expected);
    assert_eq!(fs::read(c.dir.join(path)).unwrap(), working);
    let (id, b) = c.base();
    let success = c
        .execute(&id, &b, &request(Request::Commit(Box::new(draft()))))
        .unwrap();
    assert_eq!(success.commit.unwrap(), c.call(&["rev-parse", "HEAD"]));
    assert_eq!(c.bytes("HEAD:name with spaces"), expected);
    assert_eq!(fs::read(c.dir.join(path)).unwrap(), working);
}

#[test]
fn partially_stage_untracked_and_unstage_one_line_on_unborn_head() {
    let c = Checkout::new();
    c.file("new", b"a\nb\nc");
    let (id, b, text) = c.review(file(Scope::Untracked, b"new"));
    c.execute(&id, &b, &pick(Action::Stage, lines(&text, &["+a", "+c"])))
        .unwrap();
    assert_eq!(c.bytes(":new"), b"a\nc");
    let (id, b, text) = c.review(file(Scope::Staged, b"new"));
    c.execute(&id, &b, &pick(Action::Unstage, lines(&text, &["+a"])))
        .unwrap();
    assert_eq!(c.bytes(":new"), b"c");
    assert_eq!(fs::read(c.dir.join("new")).unwrap(), b"a\nb\nc");
}

#[test]
fn partial_unstage_scoped_to_renamed_index_path_and_discard_keeps_other_edits() {
    let c = Checkout::new();
    c.file("old", "1\n2\n3\n4\n5\n6\n");
    c.call(&["add", "--", "old"]);
    c.call(&["commit", "-m", "initial"]);
    c.call(&["mv", "--", "old", "moved"]);
    c.file("moved", "A\n2\n3\n4\n5\nF\n");
    c.call(&["add", "--", "moved"]);
    c.file("moved", "A\n2\nC\n4\n5\nF\n");
    let (id, b, text) = c.review(Query::File {
        scope: Scope::Staged,
        path: b"moved".to_vec(),
        original: Some(b"old".to_vec()),
        options: witty_core::git::DiffOptions::default(),
    });
    c.execute(&id, &b, &pick(Action::Unstage, lines(&text, &["-6", "+F"])))
        .unwrap();
    assert_eq!(c.bytes(":moved"), b"A\n2\n3\n4\n5\n6\n");
    let (id, b, text) = c.review(file(Scope::Unstaged, b"moved"));
    c.execute(&id, &b, &pick(Action::Discard, lines(&text, &["-3", "+C"])))
        .unwrap();
    assert_eq!(
        fs::read(c.dir.join("moved")).unwrap(),
        b"A\n2\n3\n4\n5\nF\n"
    );
    assert_eq!(c.call(&["ls-files"]), "moved");
}

#[test]
fn stale_working_content_and_stale_index_both_refuse_even_if_status_letters_match() {
    let c = Checkout::new();
    c.file("file", "base\n");
    c.call(&["add", "--", "file"]);
    c.file("file", "user\n");
    let (id, b, text) = c.review(file(Scope::Unstaged, b"file"));
    let change = pick(Action::Stage, lines(&text, &["+user", "-base"]));
    let plan = c.plan(&id, &b, &change);
    c.file("file", "edit\n");
    assert!(apply(&c.reader, &id, &b, &change, &plan).is_err());
    assert_eq!(c.bytes(":file"), b"base\n");
    let (id, b) = c.base();
    let stage = files(Action::Stage);
    let plan = c.plan(&id, &b, &stage);
    c.file("file", "other\n");
    c.call(&["add", "--", "file"]);
    c.file("file", "edit\n");
    assert!(apply(&c.reader, &id, &b, &stage, &plan).is_err());
    assert_eq!(c.bytes(":file"), b"other\n");
}

#[test]
fn hunk_uses_display_context_and_bad_line_never_stages_everything() {
    let c = Checkout::new();
    c.file("x", "a\nb\nc\n");
    c.call(&["add", "--", "x"]);
    c.file("x", "A\nb\nC\n");
    let mut query = file(Scope::Unstaged, b"x");
    if let Query::File { options, .. } = &mut query {
        options.context = 0;
    }
    let (id, b, text) = c.review(query);
    let bad = pick(Action::Stage, Selection::Lines(vec![0]));
    assert!(prepare(&c.reader, &id, &b, &bad).is_err());
    assert_eq!(c.bytes(":x"), b"a\nb\nc\n");
    let hunk = text
        .lines()
        .position(|line| line.starts_with("@@"))
        .unwrap();
    c.execute(
        &id,
        &b,
        &pick(Action::Stage, Selection::Hunk(u32::try_from(hunk).unwrap())),
    )
    .unwrap();
    assert_eq!(c.bytes(":x"), b"A\nb\nc\n");
}

#[test]
fn sparse_paired_edits_in_one_replacement_keep_their_positions_in_both_directions() {
    let c = Checkout::new();
    c.file("file", "a\nb\nc\n");
    c.call(&["add", "--", "file"]);
    c.call(&["commit", "-m", "initial"]);
    c.file("file", "A\nB\nC\n");
    let selected = |text: &str| lines(text, &["-a", "-c", "+A", "+C"]);
    let (id, b, text) = c.review(file(Scope::Unstaged, b"file"));
    c.execute(&id, &b, &pick(Action::Stage, selected(&text)))
        .unwrap();
    assert_eq!(c.bytes(":file"), b"A\nb\nC\n");
    c.call(&["add", "--", "file"]);
    let (id, b, text) = c.review(file(Scope::Staged, b"file"));
    c.execute(&id, &b, &pick(Action::Unstage, selected(&text)))
        .unwrap();
    assert_eq!(c.bytes(":file"), b"a\nB\nc\n");
    assert_eq!(fs::read(c.dir.join("file")).unwrap(), b"A\nB\nC\n");
    let (id, b, text) = c.review(file(Scope::Unstaged, b"file"));
    c.execute(&id, &b, &pick(Action::Discard, selected(&text)))
        .unwrap();
    assert_eq!(fs::read(c.dir.join("file")).unwrap(), b"a\nB\nc\n");
}

#[test]
fn partial_stage_rejects_an_untracked_symlink_before_looking_up_its_target() {
    let c = Checkout::new();
    std::os::unix::fs::symlink("../nonexistent", c.dir.join("link")).unwrap();
    let (id, b, text) = c.review(file(Scope::Untracked, b"link"));
    let intent = pick(Action::Stage, lines(&text, &["+../nonexistent"]));
    let Err(error) = prepare(&c.reader, &id, &b, &intent) else {
        panic!()
    };
    assert!(error.message.contains("regular"), "{}", error.message);
    assert!(c.call(&["ls-files"]).is_empty());
}
