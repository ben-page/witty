//! Local settings and tools run only in disposable repositories.
use super::{apply, basis, git, prepare, repo, snapshot};
use std::{
    fs,
    os::unix::{ffi::OsStrExt as _, fs::symlink},
    path::Path,
};
use witty_core::git::{
    local::{Details, Document, Request as Action, Target},
    write::{self, Prepared, Request},
};
use witty_git::Git;

fn review(g: &Git, dir: &Path, r: Action) -> Result<Prepared, write::Problem> {
    let (id, s) = snapshot(g, dir);
    prepare(g, &id, &basis(&s), &Request::Local(Box::new(r)))
}

fn run(g: &Git, dir: &Path, r: Action) -> Result<(), write::Problem> {
    let (id, s) = snapshot(g, dir);
    let request = Request::Local(Box::new(r));
    let Prepared::Confirm(p) = prepare(g, &id, &basis(&s), &request)? else {
        panic!()
    };
    apply(g, &id, &basis(&s), &request, &p).map(|_| ())
}

fn save(doc: Document, before: Option<&str>, after: &str) -> Action {
    Action::Save {
        doc,
        before: before.map(str::to_owned),
        after: after.into(),
    }
}

#[test]
fn linked_profiles_are_shared_and_stale_forms_cannot_replace_them() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    git(&dir, &["commit", "--allow-empty", "-m", "initial"]);
    git(&dir, &["worktree", "add", "../linked"]);
    let linked = tmp.path().join("linked");
    let text = "issues\thttps://example.invalid/issues/{id}\ndefault\tAlice\talice@example.invalid";
    run(&reader, &dir, save(Document::Settings, None, text)).unwrap();
    let Prepared::Details(write::Details::Local(details)) =
        review(&reader, &linked, Action::Read(Document::Settings)).unwrap()
    else {
        panic!()
    };
    assert!(matches!(*details,Details::Document(Document::Settings,Some(ref body)) if body==text));
    assert!(review(&reader, &linked, save(Document::Settings, None, "")).is_err());
    fs::write(linked.join("file"), "data").unwrap();
    git(&linked, &["add", "file"]);
    let (id, s) = snapshot(&reader, &linked);
    let r = Request::Stage(Box::new(witty_core::git::stage::Request::Commit(Box::new(
        witty_core::git::stage::Commit {
            message: "commit".into(),
            identity: None,
            amend: false,
            sign: false,
            sign_off: false,
        },
    ))));
    let Prepared::Confirm(p) = prepare(&reader, &id, &basis(&s), &r).unwrap() else {
        panic!()
    };
    assert!(p.description.contains("Alice"));
    apply(&reader, &id, &basis(&s), &r, &p).unwrap();
    assert_eq!(
        git(&linked, &["log", "-1", "--format=%an %ce"]),
        "Alice alice@example.invalid"
    );
}

#[test]
fn root_edit_preserves_concurrent_edits_and_rejects_symlinks() {
    let (tmp, g) = repo();
    let dir = tmp.path().join("repo");
    let path = dir.join(".gitignore");
    run(&g, &dir, save(Document::Ignore, None, "*.log\n")).unwrap();
    let (id, s) = snapshot(&g, &dir);
    let r = Request::Local(Box::new(save(Document::Ignore, Some("*.log\n"), "*.bin\n")));
    let Prepared::Confirm(p) = prepare(&g, &id, &basis(&s), &r).unwrap() else {
        panic!()
    };
    fs::write(&path, "other").unwrap();
    assert!(apply(&g, &id, &basis(&s), &r, &p).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "other");
    symlink(&path, dir.join(".gitattributes")).unwrap();
    assert!(review(&g, &dir, Action::Read(Document::Attributes)).is_err());
}

#[test]
fn action_passes_unusual_path_as_a_single_absolute_argument_after_confirmation() {
    use std::os::unix::fs::PermissionsExt as _;
    let (tmp, g) = repo();
    let dir = tmp.path().join("repo");
    let tool = tmp.path().join("test tool");
    fs::write(
        &tool,
        "#!/bin/sh\n[ \"$#\" = 1 ] && printf %s \"$1\" > ../received\n",
    )
    .unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
    let name = std::ffi::OsStr::from_bytes(b"-'$(touch injected) \n\xff");
    fs::write(dir.join(name), "content").unwrap();
    let text = format!("file\tMy tool\t{}\t{{path}}", tool.display());
    run(&g, &dir, save(Document::Settings, None, &text)).unwrap();
    let r = Action::Run {
        settings: text,
        index: 0,
        target: Target::Working {
            row: 0,
            staged: false,
        },
    };
    assert!(matches!(
        review(&g, &dir, r.clone()),
        Ok(Prepared::Confirm(_))
    ));
    let (id, board) = snapshot(&g, &dir);
    let request = Request::Local(Box::new(r.clone()));
    let Prepared::Confirm(plan) = prepare(&g, &id, &basis(&board), &request).unwrap() else {
        panic!()
    };
    fs::write(dir.join(name), "changed after review").unwrap();
    assert!(apply(&g, &id, &basis(&board), &request, &plan).is_err());
    assert!(!tmp.path().join("received").exists());
    run(&g, &dir, r).unwrap();
    assert_eq!(
        fs::read(tmp.path().join("received")).unwrap(),
        dir.join(name).as_os_str().as_bytes()
    );
    assert!(!dir.join("injected").exists());
}

#[test]
fn export_never_overwrites_a_destination() {
    let (tmp, g) = repo();
    let dir = tmp.path().join("repo");
    fs::write(dir.join("file"), "example").unwrap();
    git(&dir, &["add", "file"]);
    git(&dir, &["commit", "-m", "commit"]);
    let path = tmp.path().join("sample.zip");
    let r = Action::Archive {
        commit: git(&dir, &["rev-parse", "HEAD"]),
        path: path.to_str().unwrap().to_owned(),
    };
    run(&g, &dir, r.clone()).unwrap();
    assert!(fs::read(path).unwrap().starts_with(b"PK"));
    assert!(review(&g, &dir, r).is_err());
}

#[test]
fn images_compare_history_index_and_working_bytes_and_bound_dimensions() {
    let (tmp, g) = repo();
    let dir = tmp.path().join("repo");
    let path = dir.join("pixel.png");
    let save_image = |w, h, c| {
        image::RgbaImage::from_pixel(w, h, image::Rgba([c, 3, 4, 255]))
            .save(&path)
            .unwrap();
    };
    save_image(3, 2, 1);
    git(&dir, &["add", "pixel.png"]);
    git(&dir, &["commit", "-m", "first"]);
    save_image(800, 400, 2);
    git(&dir, &["add", "pixel.png"]);
    save_image(1, 6, 3);
    let read = |target| {
        let Prepared::Details(write::Details::Local(d)) =
            review(&g, &dir, Action::Images(target)).unwrap()
        else {
            panic!()
        };
        let Details::Images(pair) = *d else { panic!() };
        pair.map(|side| side.map(|i| (i.size, i.thumb, i.rgba[0])))
    };
    assert_eq!(
        read(Target::Working {
            row: 0,
            staged: true
        }),
        [Some(([3, 2], [3, 2], 1)), Some(([800, 400], [512, 256], 2))]
    );
    assert_eq!(
        read(Target::Working {
            row: 0,
            staged: false
        }),
        [Some(([800, 400], [512, 256], 2)), Some(([1, 6], [1, 6], 3))]
    );
    git(&dir, &["commit", "-m", "second"]);
    let target = Target::History {
        range: witty_core::git::Comparison {
            from: None,
            to: git(&dir, &["rev-parse", "HEAD"]),
            merge_base: false,
        },
        path: b"pixel.png".to_vec(),
        original: None,
    };
    assert_eq!(read(target)[0], Some(([3, 2], [3, 2], 1)));
    save_image(8193, 1, 4);
    let err = review(
        &g,
        &dir,
        Action::Images(Target::Working {
            row: 0,
            staged: false,
        }),
    )
    .unwrap_err();
    assert!(err.message.contains("8192"));
}

#[test]
fn diff_receives_copies_and_never_executes_a_changed_definition() {
    use std::os::unix::fs::PermissionsExt as _;
    let (tmp, g) = repo();
    let dir = tmp.path().join("repo");
    fs::write(dir.join("file"), "index").unwrap();
    git(&dir, &["add", "file"]);
    fs::write(dir.join("file"), "working").unwrap();
    let tool = tmp.path().join("compare");
    fs::write(
        &tool,
        "#!/bin/sh\ncat \"$1\" \"$2\" > ../result\nprintf %s \"$1\" > ../temp\n",
    )
    .unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
    let text = format!("diff\tCompare\t{}\t{{old}}\t{{new}}", tool.display());
    run(&g, &dir, save(Document::Settings, None, &text)).unwrap();
    let r = Action::Run {
        settings: text.clone(),
        index: 0,
        target: Target::Working {
            row: 0,
            staged: false,
        },
    };
    let (id, s) = snapshot(&g, &dir);
    let request = Request::Local(Box::new(r.clone()));
    let Prepared::Confirm(p) = prepare(&g, &id, &basis(&s), &request).unwrap() else {
        panic!()
    };
    fs::write(dir.join("file"), "new").unwrap();
    assert!(apply(&g, &id, &basis(&s), &request, &p).is_err());
    assert!(!tmp.path().join("result").exists());
    run(&g, &dir, r.clone()).unwrap();
    assert_eq!(
        fs::read_to_string(tmp.path().join("result")).unwrap(),
        "indexnew"
    );
    assert!(!Path::new(&fs::read_to_string(tmp.path().join("temp")).unwrap()).exists());
    run(&g, &dir, save(Document::Settings, Some(&text), "")).unwrap();
    assert!(review(&g, &dir, r).is_err());
}

#[test]
fn ignore_proposals_quote_patterns_and_folder_lookup_rejects_replaced_parents() {
    use witty_core::git::local::Ignore;
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    fs::create_dir(dir.join("out")).unwrap();
    fs::write(dir.join(".gitignore"), "existing").unwrap();
    fs::write(dir.join("out/[abc]*.log"), "x").unwrap();
    let (id, s) = snapshot(&reader, &dir);
    let base = basis(&s);
    let row = u32::try_from(
        s.files
            .iter()
            .position(|f| f.path == b"out/[abc]*.log")
            .unwrap(),
    )
    .unwrap();
    let query = |r| prepare(&reader, &id, &base, &Request::Local(Box::new(r)));
    let Prepared::Details(write::Details::Local(d)) = query(Action::Folder(row)).unwrap() else {
        panic!()
    };
    assert!(matches!(*d, Details::Folder(ref name) if Path::new(name)==dir.join("out")));
    for (kind, rule) in [
        (Ignore::Paths, r"/out/\[abc\]\*.log"),
        (Ignore::Folders, "/out/"),
        (Ignore::Extensions, "*.log"),
    ] {
        let Prepared::Details(write::Details::Local(d)) = query(Action::Ignore {
            kind,
            rows: vec![row],
        })
        .unwrap() else {
            panic!()
        };
        assert!(
            matches!(*d, Details::Ignore(Some(ref before), ref after) if before=="existing" && after==&format!("existing\n{rule}\n"))
        );
    }
    assert_eq!(
        fs::read_to_string(dir.join(".gitignore")).unwrap(),
        "existing"
    );
    fs::rename(dir.join("out"), dir.join("other")).unwrap();
    symlink("other", dir.join("out")).unwrap();
    assert!(query(Action::Folder(row)).is_err());
}
