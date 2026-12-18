//! Revision selection, comparison controls and editor paths on disposable repositories.

use super::*;
use witty_core::git::{Comparison, DiffOptions, MAX_PATCH};

fn compare(from: Option<&str>, to: &str, merge_base: bool) -> Query {
    Query::Compare {
        range: Comparison {
            from: from.map(str::to_string),
            to: to.into(),
            merge_base,
        },
        path: None,
        original: None,
        options: DiffOptions::default(),
    }
}

#[test]
fn comparing_diverged_tips_their_base_and_both_merge_parents_preserves_the_index() {
    let (tmp, reader) = repo();
    let d = tmp.path().join("repo");
    git(&d, &["commit", "--allow-empty", "-m", "base"]);
    let root = git(&d, &["rev-parse", "HEAD"]);
    git(&d, &["checkout", "-b", "side"]);
    fs::write(d.join("child"), "chapter\n").unwrap();
    git(&d, &["add", "--", "child"]);
    git(&d, &["commit", "-m", "chapter"]);
    let side = git(&d, &["rev-parse", "HEAD"]);
    git(&d, &["checkout", "main"]);
    fs::write(d.join("guide"), "example\n").unwrap();
    git(&d, &["add", "--", "guide"]);
    git(&d, &["commit", "-m", "example"]);
    let main = git(&d, &["rev-parse", "HEAD"]);
    git(&d, &["merge", "-m", "join", "side"]);
    let merge = git(&d, &["rev-parse", "HEAD"]);
    let index = fs::read(d.join(".git/index")).unwrap();
    let (id, _) = snapshot(&reader, &d);
    let delta =
        |from: &str, to: &str, base| preview(&reader, &d, &id, compare(Some(from), to, base));
    assert_eq!(delta(&main, &side, true), delta(&root, &side, false));
    assert_eq!(delta(&main, &merge, false), delta(&root, &side, false));
    assert_eq!(delta(&side, &merge, false), delta(&root, &main, false));
    let direct = delta(&main, &side, false);
    assert!(direct.contains("-example") && direct.contains("+chapter"));
    for bad in ["HEAD", "HEAD^", "--output=bad", "123"] {
        assert_eq!(
            read(&reader, &d, Some(&id), compare(Some(bad), &merge, false)),
            Err(Failure::Invalid)
        );
    }
    assert_eq!(fs::read(d.join(".git/index")).unwrap(), index);
    assert_eq!(git(&d, &["rev-parse", "HEAD"]), merge);
}

#[test]
fn explicit_patch_options_adjust_context_whitespace_and_preview_limit() {
    let (tmp, reader) = repo();
    let d = tmp.path().join("repo");
    fs::write(d.join("text"), "zero\none\ntwo\nlast\n").unwrap();
    git(&d, &["add", "text"]);
    git(&d, &["commit", "-m", "original"]);
    fs::write(d.join("text"), "zero\n  one\ntwo\nlast\n").unwrap();
    let (id, _) = snapshot(&reader, &d);
    let patch = |context, ignore_space, expanded| {
        preview(
            &reader,
            &d,
            &id,
            Query::File {
                path: b"text".to_vec(),
                scope: Scope::Unstaged,
                original: None,
                options: DiffOptions {
                    context,
                    ignore_space,
                    expanded,
                },
            },
        )
    };
    // Git may echo the previous line in an @@ heading even at zero context.
    assert!(!patch(0, false, false).contains("\n zero\n"));
    assert!(patch(8, false, false).contains("\n zero\n"));
    assert_eq!(patch(8, true, false), "");
    fs::write(d.join("text"), "new content\n".repeat(60_000)).unwrap();
    assert!(patch(3, false, false).len() <= MAX_PATCH);
    assert!(patch(3, false, true).len() > MAX_PATCH);
}

#[test]
fn editor_requires_an_existing_regular_working_copy_file_without_symlink_components() {
    let (tmp, reader) = repo();
    let d = tmp.path().join("repo");
    fs::create_dir(d.join("src")).unwrap();
    fs::write(d.join("src/file"), "here").unwrap();
    std::os::unix::fs::symlink("src", d.join("link")).unwrap();
    std::os::unix::fs::symlink("src/file", d.join("file-link")).unwrap();
    let (id, _) = snapshot(&reader, &d);
    let open = |p: &str| read(&reader, &d, Some(&id), Query::Editor(p.as_bytes().to_vec()));
    let (_, Data::Editor(path)) = open("src/file").unwrap() else {
        panic!()
    };
    assert_eq!(Path::new(&path), d.join("src/file"));
    for bad in [
        "src",
        "link/file",
        "file-link",
        "gone",
        "../x",
        ".git/config",
        "/etc/passwd",
    ] {
        assert!(open(bad).is_err(), "{bad}");
    }
}
