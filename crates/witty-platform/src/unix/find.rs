//! Finding a file in a folder's child folders: the agent host's answer to a monitor's "where is this file?".

use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{AtFlags, Dir, FileType, Mode, openat, statat};
use rustix::io::Errno;
use witty_core::MAX_FIND_DEPTH;

use super::files::{directory_flags, open_dir_no_follow};

/// The child folders of a folder that hold a file, as [`child_folders_holding`] found them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildFolders {
    /// The UTF-8 names of the child folders that hold a regular file of the asked name, sorted.
    pub names: Vec<String>,
    /// A cap stopped the search before `dir` was read to its end, so `names` may be incomplete. A cap counts only
    /// with an entry left: reaching `max_found` names (or `max_entries` entries) at the last entry does not set
    /// it; with another entry left it does, even if that entry would not have matched.
    pub cut: bool,
    /// A child could not be looked into and may hold the file all the same: it is a symlink or cannot be opened, its
    /// name is not UTF-8, or what it has under that name is no regular file or cannot be told.
    pub unsure: bool,
}

/// The child folders of `dir` that hold a regular file `file_name`, sorted.
///
/// `file_name` is one component. At most `max_entries` entries of `dir` are read (`.` and `..` do not count; every
/// other entry does, whether or not it qualifies), streamed and never collected first, and the search stops at
/// `max_found` names; either cap, reached with an entry left, sets `cut`. Each child is opened through `dir`
/// without following a symlink, and the file is looked up without following one, so a symlinked child folder, a
/// symlinked file, a FIFO or a folder named `file_name` is never found and nothing waits. A child that fails
/// either step, or whose name is not UTF-8, is skipped; `unsure` says that one of those may hold the file.
///
/// # Errors
/// `InvalidInput` if `file_name` is empty, holds `/` or NUL, or is `.` or `..`; any I/O error from reading `dir`
/// (`ENOTDIR` if it is not a folder).
#[allow(
    clippy::needless_pass_by_value,
    reason = "the folder is handed over: the search owns the open handle it reads"
)]
pub fn child_folders_holding(
    dir: File,
    file_name: &str,
    max_entries: usize,
    max_found: usize,
) -> io::Result<ChildFolders> {
    if file_name.is_empty()
        || file_name == "."
        || file_name == ".."
        || file_name.contains(['/', '\0'])
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a file name must be one component",
        ));
    }
    let mut names = Vec::new();
    let mut read = 0usize;
    let mut cut = false;
    let mut unsure = false;
    for entry in Dir::read_from(&dir)? {
        let entry = entry?;
        let raw = entry.file_name();
        if raw == c"." || raw == c".." {
            continue;
        }
        if read >= max_entries || names.len() >= max_found {
            cut = true;
            break;
        }
        read += 1;
        match (look_into(&dir, raw, file_name), raw.to_str()) {
            (Look::Holds, Ok(name)) => names.push(name.to_owned()),
            (Look::Lacks, _) => {}
            (Look::Holds, Err(_)) | (Look::Unsure, _) => unsure = true,
        }
    }
    names.sort();
    Ok(ChildFolders { names, cut, unsure })
}

/// What a look into a child folder for a file told.
enum Look {
    /// It holds a regular file of that name.
    Holds,
    /// It holds nothing of that name, or is no folder.
    Lacks,
    /// Something is there that was not followed, opened or told.
    Unsure,
}

/// Looks for a regular file `file_name` (not a symlink) in the child folder `child` of `dir` (not a symlink).
fn look_into(dir: &File, child: &std::ffi::CStr, file_name: &str) -> Look {
    let Ok(fd) = openat(dir, child, directory_flags(), Mode::empty()) else {
        // The open fails alike for a symlink and for a file.
        return match statat(dir, child, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => match FileType::from_raw_mode(st.st_mode) {
                FileType::Directory | FileType::Symlink | FileType::Unknown => Look::Unsure,
                _ => Look::Lacks,
            },
            Err(Errno::NOENT) => Look::Lacks,
            Err(_) => Look::Unsure,
        };
    };
    match statat(&fd, file_name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) if FileType::from_raw_mode(st.st_mode) == FileType::RegularFile => Look::Holds,
        Err(Errno::NOENT) => Look::Lacks,
        Ok(_) | Err(_) => Look::Unsure,
    }
}

fn is_regular(dir: &OwnedFd, name: &str) -> bool {
    statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)
        .is_ok_and(|st| FileType::from_raw_mode(st.st_mode) == FileType::RegularFile)
}

/// Regular files ending in `suffix` exactly `depth` folders below a normalised
/// absolute `root`. Visits child folders in descending name order, never follows
/// symlinks and skips unreadable children and non-UTF-8 paths. At most `max_entries`
/// entries besides `.` and `..` are read across all folders, including nonmatches.
/// Stops as soon as `max_found` paths have been found.
///
/// # Errors
/// `InvalidInput` for a relative root, a parent component, a depth outside
/// `1..=MAX_FIND_DEPTH` or an empty suffix or one containing `/` or NUL.
/// Also returns errors from opening or reading the root.
pub fn nested_files(
    root: &Path,
    depth: u8,
    suffix: &str,
    max_entries: usize,
    max_found: usize,
) -> io::Result<Vec<String>> {
    if !(1..=MAX_FIND_DEPTH).contains(&depth) || suffix.is_empty() || suffix.contains(['/', '\0']) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let dir = open_dir_no_follow(root)?;
    let mut search = NestedSearch {
        entries_left: max_entries,
        max_found,
        suffix,
        paths: Vec::new(),
    };
    search.visit(&dir, root, depth)?;
    Ok(search.paths)
}

struct NestedSearch<'a> {
    entries_left: usize,
    max_found: usize,
    suffix: &'a str,
    paths: Vec<String>,
}

impl NestedSearch<'_> {
    fn done(&self) -> bool {
        self.entries_left == 0 || self.paths.len() >= self.max_found
    }

    fn visit(&mut self, dir: &OwnedFd, path: &Path, depth: u8) -> io::Result<()> {
        // Only the intermediate levels need sorting. Stream the leaves so a full
        // answer stops the search even in the middle of a large day folder.
        let mut children = Vec::new();
        let mut entries = Dir::read_from(dir)?;
        while !self.done() {
            let Some(entry) = entries.next() else { break };
            let entry = entry?;
            let raw = entry.file_name();
            if raw == c"." || raw == c".." {
                continue;
            }
            self.entries_left -= 1;
            let Ok(name) = raw.to_str() else { continue };
            if depth > 0 {
                if matches!(entry.file_type(), FileType::Directory | FileType::Unknown) {
                    children.push(name.to_owned());
                }
            } else if name.ends_with(self.suffix)
                && is_regular(dir, name)
                && let Some(file) = path.join(name).to_str()
            {
                self.paths.push(file.to_owned());
            }
        }
        children.sort_unstable();
        for name in children.into_iter().rev() {
            if self.done() {
                break;
            }
            if let Ok(child) = openat(dir, &name, directory_flags(), Mode::empty()) {
                // An unreadable child does not hide the rest of this folder.
                let _ = self.visit(&child, &path.join(name), depth - 1);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::time::Duration;

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, b"").expect("write");
    }

    fn open(path: &Path) -> File {
        File::open(path).expect("open dir")
    }

    #[test]
    fn nested_find_spends_no_more_entries_after_the_last_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = &dir.path().canonicalize().expect("absolute tempdir");
        touch(&base.join("b/first.x"));
        touch(&base.join("b/second.x"));
        touch(&base.join("a/third.x"));
        let mut search = NestedSearch {
            entries_left: 9,
            max_found: 1,
            suffix: ".x",
            paths: Vec::new(),
        };
        let root = open_dir_no_follow(base).expect("open");
        search.visit(&root, base, 1).expect("visit");
        assert_eq!(search.paths.len(), 1);
        assert_eq!(search.entries_left, 6, "two folders and just one match");
    }

    #[test]
    fn the_child_folders_holding_the_file_are_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        touch(&dir.path().join("a/x"));
        touch(&dir.path().join("b/y"));
        touch(&dir.path().join("c/x"));
        let found = child_folders_holding(open(dir.path()), "x", 100, 100).expect("find");
        assert_eq!(found.names, ["a", "c"]);
        assert!(!found.cut);
    }

    #[test]
    fn symlinks_fifos_and_folders_are_not_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        // The folder searched is `dir/root`; the real `x` files live outside it.
        let p = &dir.path().join("root");
        std::fs::create_dir(p).expect("mkdir");
        let fifo = |path: &Path| {
            rustix::fs::mknodat(
                rustix::fs::CWD,
                path,
                FileType::Fifo,
                Mode::from_raw_mode(0o644),
                0,
            )
            .expect("mkfifo");
        };
        let outside = dir.path().join("outside");
        touch(&outside.join("x"));
        touch(&p.join("x"));
        std::os::unix::fs::symlink(&outside, p.join("l")).expect("symlink");
        std::fs::create_dir(p.join("d")).expect("mkdir");
        std::os::unix::fs::symlink(outside.join("x"), p.join("d/x")).expect("symlink");
        std::fs::create_dir(p.join("f")).expect("mkdir");
        fifo(&p.join("f/x"));
        // A FIFO child, and a symlinked child naming a FIFO outside: neither is opened as a folder.
        fifo(&p.join("q"));
        fifo(&outside.join("q"));
        std::os::unix::fs::symlink(outside.join("q"), p.join("lq")).expect("symlink");
        std::fs::create_dir_all(p.join("g/x")).expect("mkdir");
        touch(&p.join(OsStr::from_bytes(b"bad\xff")).join("x"));
        let root = open(p);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(child_folders_holding(root, "x", 100, 100));
        });
        let found = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("hung on a FIFO")
            .expect("find");
        assert_eq!(found.names, Vec::<String>::new());
        assert!(!found.cut);
    }

    /// Whoever takes "nowhere" for an answer has to know of every place that was not looked at.
    #[test]
    fn a_child_that_cannot_be_looked_into_leaves_the_search_unsure() {
        type Make = fn(&Path);
        let cases: [(&str, bool, Make); 9] = [
            ("nothing", false, |_| {}),
            ("a file beside the folders", false, |p| {
                touch(&p.join("notes.txt"));
            }),
            ("a folder without it", false, |p| touch(&p.join("a/y"))),
            ("a linked folder", true, |p| {
                touch(&p.join("../elsewhere/x"));
                std::os::unix::fs::symlink("../elsewhere", p.join("l")).expect("symlink");
            }),
            ("a link to nothing", true, |p| {
                std::os::unix::fs::symlink("../gone", p.join("l")).expect("symlink");
            }),
            ("a linked file", true, |p| {
                touch(&p.join("a/y"));
                std::os::unix::fs::symlink("y", p.join("a/x")).expect("symlink");
            }),
            ("a folder of that name", true, |p| {
                std::fs::create_dir_all(p.join("a/x")).expect("mkdir");
            }),
            ("a name that is not UTF-8", true, |p| {
                touch(&p.join(OsStr::from_bytes(b"bad\xff")).join("x"));
            }),
            ("a folder that cannot be read", true, |p| {
                use std::os::unix::fs::PermissionsExt as _;
                touch(&p.join("a/x"));
                let none = std::fs::Permissions::from_mode(0o000);
                std::fs::set_permissions(p.join("a"), none).expect("chmod");
            }),
        ];
        for (what, unsure, make) in cases {
            let dir = tempfile::tempdir().expect("tempdir");
            let root = dir.path().join("root");
            std::fs::create_dir(&root).expect("mkdir");
            make(&root);
            let found = child_folders_holding(open(&root), "x", 100, 100).expect("find");
            if let Ok(a) = std::fs::metadata(root.join("a")) {
                // So that the folder can be removed.
                use std::os::unix::fs::PermissionsExt as _;
                let mut all = a.permissions();
                all.set_mode(0o700);
                std::fs::set_permissions(root.join("a"), all).expect("chmod");
            }
            assert_eq!(found.names, Vec::<String>::new(), "{what}");
            assert_eq!((found.unsure, found.cut), (unsure, false), "{what}");
        }
    }

    #[test]
    fn child_folders_stop_at_their_caps() {
        let dir = tempfile::tempdir().expect("tempdir");
        for i in 0..10 {
            touch(&dir.path().join(format!("p{i}/x")));
        }
        let found = child_folders_holding(open(dir.path()), "x", 4, 100).expect("find");
        assert_eq!(found.names.len(), 4, "{found:?}");
        assert!(found.cut);
        let found = child_folders_holding(open(dir.path()), "x", 100, 2).expect("find");
        assert_eq!(found.names.len(), 2);
        assert!(found.cut);
    }

    #[test]
    fn a_file_name_that_is_not_one_component_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        for bad in ["", "a/b", ".", "..", "a\0"] {
            let err = child_folders_holding(open(dir.path()), bad, 10, 10).expect_err(bad);
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
        }
    }
}
