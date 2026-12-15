//! Finding a file in a folder's child folders: the agent host's answer to a monitor's "where is this file?".

use std::fs::File;
use std::io;

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, openat, statat};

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
    let Ok(fd) = openat(
        dir,
        child,
        // `NONBLOCK` as well: should a FIFO ever pass `DIRECTORY`, its open still does not wait.
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    statat(&fd, file_name, AtFlags::SYMLINK_NOFOLLOW)
        .is_ok_and(|st| FileType::from_raw_mode(st.st_mode) == FileType::RegularFile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::time::Duration;

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, b"").expect("write");
    }

    fn open(path: &Path) -> File {
        File::open(path).expect("open dir")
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
