//! Finding a file in a folder's child folders: the agent host's answer to a monitor's "where is this file?".

use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{AtFlags, Dir, FileType, Mode, openat, statat};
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
}

/// The child folders of `dir` that hold a regular file `file_name`, sorted.
///
/// `file_name` is one component. At most `max_entries` entries of `dir` are read (`.` and `..` do not count; every
/// other entry does, whether or not it qualifies), streamed and never collected first, and the search stops at
/// `max_found` names; either cap, reached with an entry left, sets `cut`. Each child is opened through `dir`
/// without following a symlink, and the file is looked up without following one, so a symlinked child folder, a
/// symlinked file, a FIFO or a folder named `file_name` is never found and nothing waits. A child that fails
/// either step, or whose name is not UTF-8, is skipped.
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
        let Ok(name) = raw.to_str() else { continue };
        if holds_regular_file(&dir, raw, file_name) {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(ChildFolders { names, cut })
}

/// Whether the child folder `child` of `dir` (not a symlink) holds a regular file `file_name` (not a symlink).
fn holds_regular_file(dir: &File, child: &std::ffi::CStr, file_name: &str) -> bool {
    let Ok(fd) = openat(dir, child, directory_flags(), Mode::empty()) else {
        return false;
    };
    is_regular(&fd, file_name)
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
