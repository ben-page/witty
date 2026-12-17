use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;

use super::*;
use crate::{FileFacts, FileHead, FileReader};

/// A folder to walk in, with its own canonical path.
struct Place {
    /// Removes the folder when dropped.
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = fs::canonicalize(dir.path()).expect("the tempdir's canonical path");
        Self { _dir: dir, root }
    }

    /// `rest` in this folder, kept as written: no `Path` call, which would drop a trailing `/` or `.`.
    fn at(&self, rest: &str) -> PathBuf {
        let mut path = self.root.clone().into_os_string();
        path.push("/");
        path.push(rest);
        path.into()
    }

    fn folder(&self, name: &str) {
        fs::create_dir_all(self.at(name)).expect("mkdir");
    }

    fn file(&self, name: &str) {
        fs::write(self.at(name), "x").expect("write");
    }

    /// `name`, a link to `target` as written.
    fn link(&self, name: &str, target: impl AsRef<Path>) {
        symlink(target, self.at(name)).expect("symlink");
    }
}

/// What [`canonical`] gives for `path`, and every path it announced.
fn walk(path: &Path) -> (Result<Option<PathBuf>, PreviewError>, Vec<PathBuf>) {
    let mut told = Vec::new();
    let found = canonical(path, &mut |p| {
        told.push(p.to_path_buf());
        true
    });
    (found, told)
}

/// The canonical path of `path`, checked to be the last one announced.
fn found(path: &Path) -> Option<PathBuf> {
    let (found, told) = walk(path);
    let found = found.unwrap_or_else(|e| panic!("{e}"));
    if found.is_some() {
        assert_eq!(told.last(), found.as_ref(), "the last one announced");
    }
    found
}

/// The announced paths below `place`'s root, in order.
fn below(place: &Place, told: &[PathBuf]) -> Vec<PathBuf> {
    told.iter()
        .filter_map(|p| p.strip_prefix(&place.root).ok())
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .collect()
}

fn paths(names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(PathBuf::from).collect()
}

#[test]
fn each_step_is_announced_before_it_is_touched() {
    let place = Place::new();
    // Nothing is there until it is announced: a touch before that would find it missing.
    let target = place.at("a/b/c");
    let mut told = Vec::new();
    let made = canonical(&target, &mut |p| {
        told.push(p.to_path_buf());
        if p.starts_with(&place.root) && p != place.root {
            fs::create_dir(p).expect("mkdir");
        }
        true
    });
    assert_eq!(made.expect("walked"), Some(target.clone()));
    let mut each: Vec<_> = target.ancestors().map(Path::to_path_buf).collect();
    each.reverse();
    assert_eq!(
        told,
        each[1..],
        "each folder from the root down, then the path"
    );
}

#[test]
fn a_step_that_says_stop_ends_the_walk_with_none() {
    let place = Place::new();
    let gone = place.at("gone");
    let mut told = Vec::new();
    let found = canonical(&gone.join("x"), &mut |p| {
        told.push(p.to_path_buf());
        p != gone
    });
    assert_eq!(found.expect("not an error"), None);
    assert_eq!(told.last(), Some(&gone), "nothing is announced after it");
}

#[test]
fn a_symlink_is_resolved_in_its_place() {
    let place = Place::new();
    place.folder("real/in");
    place.file("real/in/f");
    place.link("relative", "real");
    place.link("absolute", place.at("real"));
    for link in ["relative", "absolute"] {
        let (found, told) = walk(&place.at(&format!("{link}/in/f")));
        assert_eq!(found.expect("walked"), Some(place.at("real/in/f")));
        assert_eq!(
            below(&place, &told),
            paths(&[link, "real", "real/in", "real/in/f"]),
            "the link, then where it leads"
        );
    }
}

#[test]
fn dot_dot_leaves_the_links_target() {
    let place = Place::new();
    place.folder("far/target");
    place.file("far/x");
    place.file("x");
    place.link("link", "far/target");
    assert_eq!(found(&place.at("link/../x")), Some(place.at("far/x")));
    // The folder it ends in is announced too, so the caller may touch it.
    assert_eq!(found(&place.at("link/..")), Some(place.at("far")));
}

#[test]
fn a_loop_is_an_error() {
    let place = Place::new();
    place.link("a", "b");
    place.link("b", "a");
    let (found, told) = walk(&place.at("a"));
    assert!(matches!(found, Err(PreviewError::Io { .. })), "{found:?}");
    assert_eq!(below(&place, &told).len(), 41, "the walk ends");
}

#[test]
fn forty_links_are_followed_and_no_more() {
    let place = Place::new();
    place.file("l0");
    for i in 1..=41 {
        place.link(&format!("l{i}"), format!("l{}", i - 1));
    }
    assert_eq!(found(&place.at("l40")), Some(place.at("l0")));
    walk(&place.at("l41")).0.expect_err("41 links");
    fs::canonicalize(place.at("l40")).expect("the kernel's limit");
    fs::canonicalize(place.at("l41")).expect_err("past the kernel's limit");
}

#[test]
fn a_missing_component_is_none() {
    let place = Place::new();
    place.link("dangling", "gone");
    for path in ["gone", "gone/x", "gone/..", "dangling", "dangling/x"] {
        assert_eq!(found(&place.at(path)), None, "{path}");
    }
}

/// A regular file followed by anything, and the same through a link: the kernel finds nothing there (`ENOTDIR`).
const UNDER_A_FILE: &[&str] = &[
    "a.txt/",
    "a.txt//",
    "a.txt/.",
    "a.txt/./",
    "a.txt/..",
    "a.txt/b",
    "a.txt/./b",
    "l/",
    "l/.",
    "l/..",
    "l/b",
    "slash",
    "dot",
    "up",
];

/// [`UNDER_A_FILE`]'s file and links.
fn a_file_and_links(place: &Place) {
    place.file("a.txt");
    place.link("l", "a.txt");
    place.link("slash", "a.txt/");
    place.link("dot", "a.txt/.");
    place.link("up", "a.txt/..");
}

#[test]
fn a_component_under_a_file_is_none() {
    let place = Place::new();
    a_file_and_links(&place);
    for path in UNDER_A_FILE {
        assert_eq!(found(&place.at(path)), None, "{path}");
    }
    assert_eq!(found(&place.at("l")), Some(place.at("a.txt")));
}

#[test]
fn the_root_is_announced_and_returned() {
    for path in ["/", "//", "/.", "/..", "/../."] {
        let (found, told) = walk(Path::new(path));
        assert_eq!(found.expect("walked"), Some("/".into()), "{path}");
        assert_eq!(told, paths(&["/"]), "{path}");
    }
}

#[test]
fn a_relative_path_is_refused() {
    for path in ["", ".", "a", "../a"] {
        let (found, told) = walk(Path::new(path));
        let Err(PreviewError::Io { source, .. }) = found else {
            panic!("{path}: {found:?}");
        };
        assert_eq!(source.kind(), io::ErrorKind::InvalidInput, "{path}");
        assert!(told.is_empty(), "{path}: {told:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_link_under_proc_is_not_read() {
    let place = Place::new();
    place.link("in", "/proc/self/root/etc");
    let links = ["/proc/self/root/etc".into(), place.at("in")];
    for path in links {
        let (found, told) = walk(&path);
        assert_eq!(found.expect("walked"), Some("/proc/self/root/etc".into()));
        let under: Vec<_> = told.iter().filter(|p| p.starts_with("/proc")).collect();
        assert_eq!(under, ["/proc", "/proc/self", "/proc/self/root/etc"]);
        assert_eq!(told.last(), under.last().copied());
    }
    // The rest stays as written, so what the text alone cannot tell is left to the one who opens it.
    for path in ["/proc/self/root/../x", "/proc/self/exe/", "/proc/self"] {
        let found = found(Path::new(path)).expect("not looked at");
        assert_eq!(found.as_os_str(), path);
    }
}

/// A reader that keeps the trait's own [`FileReader::canonical`].
struct NoLinks;

impl FileReader for NoLinks {
    fn facts(&self, _: &Path) -> Result<Option<FileFacts>, PreviewError> {
        Ok(None)
    }

    fn head(&self, _: &Path) -> Result<Option<FileHead>, PreviewError> {
        Ok(None)
    }
}

#[test]
fn a_reader_with_no_symlinks_announces_the_path_and_returns_it() {
    let path = Path::new("/a/b");
    let mut told = Vec::new();
    let found = NoLinks.canonical(path, &mut |p| {
        told.push(p.to_path_buf());
        true
    });
    assert_eq!(found.expect("walked").as_deref(), Some(path));
    assert_eq!(told, [path]);
    let stopped = NoLinks.canonical(path, &mut |_| false);
    assert_eq!(stopped.expect("walked"), None);
}

#[test]
fn a_name_that_is_not_utf8_is_kept() {
    let place = Place::new();
    let name = OsStr::from_bytes(b"caf\xe9");
    fs::write(place.root.join(name), "x").expect("write");
    place.link("l", name);
    assert_eq!(found(&place.at("l")), Some(place.root.join(name)));
}

#[test]
fn it_agrees_with_std_canonicalize() {
    let place = Place::new();
    place.folder("far/target/in");
    place.file("far/x");
    a_file_and_links(&place);
    place.link("link", "far/target");
    place.link("absolute", place.at("far"));
    place.link("folder_slash", "far/target/");
    place.link("here", ".");
    place.link("above", "far/target/..");
    place.link("chain", "link/in");
    place.link("out", "../../../../../../../../..");
    place.link("dangling", "gone");
    place.link("loop", "loop");
    let good = [
        "",
        ".",
        "..",
        "far",
        "far/",
        "far/.",
        "far//x",
        "./far/./x",
        "far/../a.txt",
        "l",
        "link",
        "link/",
        "link/.",
        "link/..",
        "link/../x",
        "link/in/../../x",
        "absolute/x",
        "absolute/target",
        "folder_slash",
        "folder_slash/in",
        "here",
        "here/",
        "here/here/far",
        "above",
        "above/x",
        "chain",
        "chain/..",
        "out",
        "out/..",
    ];
    let bad = [
        "gone",
        "gone/..",
        "far/gone",
        "dangling",
        "dangling/..",
        "loop",
        "loop/x",
    ];
    for path in good {
        let std = fs::canonicalize(place.at(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert_eq!(found(&place.at(path)), Some(std), "{path}");
    }
    for path in bad.iter().chain(UNDER_A_FILE) {
        fs::canonicalize(place.at(path)).expect_err(path);
        assert!(!matches!(walk(&place.at(path)).0, Ok(Some(_))), "{path}");
    }
    let root = fs::canonicalize("/").expect("the root");
    assert_eq!(found(Path::new("/")), Some(root));
}
