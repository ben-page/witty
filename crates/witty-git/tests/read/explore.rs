//! Browse and annotate actual historical objects without touching a worktree or an index.

use std::ffi::OsStr;
use std::os::unix::{ffi::OsStrExt as _, fs::symlink};

use super::{Data, Failure, Git, Identity, Path, Query, fs, git, read, repo, snapshot};
use witty_core::git::explore::{
    Anchor, Content, ContentRequest, Files, Page, Request, Tree, TreeSort, Version,
};
use witty_core::git::{Comparison, MAX_FILES};

mod lines;

struct View<'a> {
    git: &'a Git,
    path: &'a Path,
    id: Identity,
    head: String,
}

impl<'a> View<'a> {
    fn new(git: &'a Git, path: &'a Path) -> Self {
        let (id, _) = snapshot(git, path);
        Self {
            git,
            path,
            id,
            head: super::git(path, &["rev-parse", "HEAD"]),
        }
    }

    fn open(&self, request: Request) -> Result<Page, Failure> {
        let (_, Data::Explore(page)) = read(
            self.git,
            self.path,
            Some(&self.id),
            Query::Explore(Box::new(request)),
        )?
        else {
            panic!()
        };
        Ok(*page)
    }

    fn tree(&self, folder: Option<&[u8]>) -> Tree {
        let Page::Tree(t) = self
            .open(Request::Tree {
                sort: TreeSort::default(),
                at: self.head.clone(),
                folder: folder.map(<[u8]>::to_vec),
                page: 0,
            })
            .unwrap()
        else {
            panic!()
        };
        t
    }

    fn files(&self, from: Option<&str>, to: &str, merge_base: bool) -> Files {
        let Page::Files(f) = self
            .open(Request::Files {
                page: 0,
                range: Comparison {
                    from: from.map(str::to_owned),
                    to: to.into(),
                    merge_base,
                },
            })
            .unwrap()
        else {
            panic!()
        };
        f
    }

    fn content(&self, at: &str, path: &[u8], blame: bool, line: u32, expanded: bool) -> Content {
        let Page::Content(c) = self
            .open(Request::Content(ContentRequest {
                at: at.to_owned(),
                path: path.to_vec(),
                blame,
                line,
                expanded,
            }))
            .unwrap()
        else {
            panic!()
        };
        c
    }
}

fn commit(dir: &Path, subject: &str) -> String {
    git(dir, &["add", "--all"]);
    git(dir, &["commit", "-m", subject]);
    git(dir, &["rev-parse", "HEAD"])
}

#[test]
fn historical_tree_is_one_level_and_uses_literal_bytes_and_modes() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    let folder = b":(glob)*\n\xff";
    let child = [folder.as_slice(), b"/--help"].concat();
    fs::create_dir(dir.join(OsStr::from_bytes(folder))).unwrap();
    fs::write(dir.join(OsStr::from_bytes(&child)), "selected\n").unwrap();
    fs::write(dir.join("other"), "other\n").unwrap();
    fs::write(tmp.path().join("private"), "private bytes").unwrap();
    symlink("../private", dir.join("link")).unwrap();
    let root = commit(&dir, "root");
    git(&dir, &["update-index", "--chmod=+x", "other"]);
    git(
        &dir,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{root},lib"),
        ],
    );
    git(&dir, &["commit", "-m", "modes"]);
    fs::write(dir.join(OsStr::from_bytes(&child)), "dirty\n").unwrap();
    let index = fs::read(dir.join(".git/index")).unwrap();
    let view = View::new(&reader, &dir);
    let tree = view.tree(None);
    assert!(!tree.incomplete);
    assert_eq!(tree.entries.len(), 4);
    let get = |path: &[u8]| tree.entries.iter().find(|e| e.path == path).unwrap();
    assert_eq!(get(folder).mode, 0o040_000);
    assert_eq!(get(b"link").mode, 0o120_000);
    assert_eq!(get(b"lib").mode, 0o160_000);
    assert_eq!(get(b"lib").oid, root);
    assert_eq!(get(b"other").mode, 0o100_755);
    let files = view.tree(Some(folder));
    assert_eq!(files.entries.len(), 1);
    assert_eq!(files.entries[0].path, child);
    assert_eq!(files.entries[0].size, Some(9));
    let content = view.content(&view.head, &child, false, 1, false);
    assert_eq!(content.lines[0].text, "selected");
    let link = view.content(&view.head, b"link", false, 1, false);
    assert_eq!(link.lines[0].text, "../private");
    assert_eq!(fs::read(dir.join(".git/index")).unwrap(), index);
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), view.head);
}

#[test]
fn merge_lists_both_parents_and_blame_preserves_paths_through_a_rename() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    let old = b"was \x07\x08\t\n\x0b\x0c\r\xff\\\"";
    fs::write(
        dir.join(OsStr::from_bytes(old)),
        "one\ntwo\r\nthree\nfour\nfive\nsix\n",
    )
    .unwrap();
    let base = commit(&dir, "root");
    git(&dir, &["checkout", "-b", "side"]);
    fs::rename(dir.join(OsStr::from_bytes(old)), dir.join("--help")).unwrap();
    fs::write(
        dir.join("--help"),
        "x\ny\none\nchanged\r\nthree\nfour\nfive\nsix\n",
    )
    .unwrap();
    let side = commit(&dir, "renamed and changed");
    git(&dir, &["checkout", "main"]);
    fs::write(dir.join("main"), "main\n").unwrap();
    let main = commit(&dir, "main");
    git(&dir, &["merge", "-m", "both", "side"]);
    let view = View::new(&reader, &dir);
    let root = view.files(None, &base, false);
    assert!(root.base.is_none());
    assert_eq!(root.changes[0].status, b'A');
    assert_eq!(root.changes[0].path, old);
    let first = view.files(None, &view.head, false);
    assert_eq!(first.base.as_ref(), Some(&main));
    assert_eq!(first.changes.len(), 1);
    let rename = &first.changes[0];
    assert_eq!(rename.status, b'R');
    assert_eq!(rename.path, b"--help");
    assert_eq!(rename.original.as_deref(), Some(old.as_slice()));
    let second = view.files(Some(&side), &view.head, false);
    assert_eq!(second.base.as_ref(), Some(&side));
    assert_eq!(second.changes.len(), 1);
    assert_eq!(second.changes[0].path, b"main");
    let fork = view.files(Some(&main), &side, true);
    assert_eq!(fork.base.as_ref(), Some(&base));
    assert_eq!(first.changes, fork.changes);
    let blame = view.content(&view.head, b"--help", true, 1, false);
    assert!(!blame.incomplete);
    assert_eq!(blame.lines[3].text, "changed");
    let inherited = blame.lines[2].origin.as_ref().unwrap();
    assert_eq!(inherited.at, base);
    assert_eq!(inherited.path, old);
    assert!(inherited.previous.is_none());
    let change = blame.lines[3].origin.as_ref().unwrap();
    assert_eq!(change.line, 4);
    assert_eq!(change.at, side);
    assert_eq!(change.author, "Test");
    assert_eq!(change.summary, "renamed and changed");
    let parent = change.previous.as_ref().unwrap();
    assert_eq!(parent.at, base);
    assert_eq!(parent.path, old);
    let mapped = |line| {
        let Page::Content(page) = view
            .open(Request::Parent {
                previous: parent.clone(),
                source: Version {
                    at: change.at.clone(),
                    path: change.path.clone(),
                },
                line,
                expanded: false,
            })
            .unwrap()
        else {
            panic!()
        };
        page
    };
    let earlier = mapped(change.line);
    assert_eq!(earlier.request.line, 2);
    assert_eq!(earlier.anchor, Anchor::Nearest);
    assert_eq!(earlier.lines[1].text, "two");
    let unchanged = mapped(5);
    assert_eq!(unchanged.request.line, 3);
    assert_eq!(unchanged.anchor, Anchor::Matched);
    assert_eq!(unchanged.lines[2].text, "three");
}

#[test]
fn rejects_revision_expressions_non_blobs_and_parent_directory_components() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    fs::create_dir(dir.join("folder")).unwrap();
    fs::write(dir.join("folder/file"), "text").unwrap();
    commit(&dir, "root");
    let view = View::new(&reader, &dir);
    assert_eq!(view.tree(Some(b"folder")).entries[0].path, b"folder/file");
    for at in ["HEAD", "--help", "HEAD:/", "deadbeef"] {
        assert_eq!(
            view.open(Request::Tree {
                sort: TreeSort::default(),
                at: at.into(),
                folder: None,
                page: 0,
            }),
            Err(Failure::Invalid)
        );
    }
    for path in [
        "folder",
        "../outside",
        "/abs",
        "folder/../file",
        ".git/HEAD",
        "a\0b",
    ] {
        assert_eq!(
            view.open(Request::Content(ContentRequest {
                at: view.head.clone(),
                path: path.as_bytes().to_vec(),
                blame: false,
                line: 1,
                expanded: false,
            })),
            Err(Failure::Invalid)
        );
    }
}

#[test]
fn tree_and_changed_lists_mark_the_bound_and_keep_complete_rows() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("repo");
    for i in 0..=MAX_FILES {
        fs::write(dir.join(format!("name-{i:04}")), b"").unwrap();
    }
    let base = commit(&dir, "many");
    let view = View::new(&reader, &dir);
    let tree = view.tree(None);
    let files = view.files(None, &base, false);
    assert!(!tree.incomplete && tree.more);
    assert!(!files.incomplete && files.more);
    let Page::Tree(next) = view
        .open(Request::Tree {
            sort: TreeSort::default(),
            at: base.clone(),
            folder: None,
            page: 1,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(next.entries.len(), 1);
    assert!(!next.more && !next.incomplete);
    assert_eq!(next.entries[0].path, b"name-1024");
    let Page::Tree(reversed) = view
        .open(Request::Tree {
            at: base.clone(),
            folder: None,
            page: 1,
            sort: TreeSort {
                reverse: true,
                ..Default::default()
            },
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(reversed.entries.len(), 1);
    assert_eq!(reversed.entries[0].path, b"name-0000");
    let Page::Files(next_files) = view
        .open(Request::Files {
            range: files.range.clone(),
            page: 1,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(next_files.changes.len(), 1);
    assert!(!next_files.more && !next_files.incomplete);
    assert_eq!(next_files.changes[0].path, next.entries[0].path);
    assert_eq!(
        view.open(Request::Files {
            range: files.range.clone(),
            page: u16::MAX
        }),
        Err(Failure::Invalid)
    );
    assert_eq!(tree.entries.len(), MAX_FILES);
    assert_eq!(files.changes.len(), MAX_FILES);
    for (entry, change) in tree.entries.iter().zip(&files.changes) {
        assert_eq!(entry.path, change.path);
        assert_eq!(change.before, 0);
        assert_eq!(change.after, 0o100_644);
    }
}

#[test]
fn bare_sha256_tree_and_blame_do_not_require_a_worktree() {
    let (tmp, reader) = repo();
    let dir = tmp.path().join("sha");
    git(
        tmp.path(),
        &["init", "--object-format=sha256", "-b", "main", "sha"],
    );
    fs::write(dir.join("x"), "value\n").unwrap();
    let root = commit(&dir, "root");
    assert_eq!(root.len(), 64);
    git(tmp.path(), &["clone", "--bare", "sha", "bare"]);
    let bare = tmp.path().join("bare");
    let view = View::new(&reader, &bare);
    assert_eq!(view.tree(None).entries[0].oid.len(), 64);
    let blame = view.content(&root, b"x", true, 1, false);
    assert_eq!(blame.lines[0].origin.as_ref().unwrap().at, root);
}
