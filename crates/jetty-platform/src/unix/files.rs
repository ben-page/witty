//! Files: private files and folders (mode 0600 and 0700, owner checked through the open handle), no-follow and
//! non-blocking opens, file identity, and the exclusive locks on files (`flock`).

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use rustix::fs::{FlockOperation, OFlags, flock};
use rustix::io::Errno;

use crate::PlatformError;

/// Creates (or empties) `path` for writing with mode 0600. A symlink in the last component is
/// refused (`ELOOP`), never followed; an existing file owned by another user is refused; an
/// existing file of ours is set to mode 0600 and only then emptied, all through the open handle.
///
/// # Errors
/// Any I/O error from opening, checking, setting the mode of or emptying the file; a symlink
/// fails with `ELOOP` and another user's file with `PermissionDenied`, both before any change.
pub fn create_private_file(path: &Path) -> io::Result<File> {
    let file = open_private(path)?;
    file.set_len(0)?;
    Ok(file)
}

/// Opens (creating with mode 0600) `path` for writing without emptying it, as
/// [`create_private_file`] does: a symlink and another user's file are refused, and an existing
/// file is set to mode 0600.
pub(crate) fn open_private_no_truncate(path: &Path) -> io::Result<File> {
    open_private(path)
}

/// Opens `path` for writing with `O_NOFOLLOW` and without `O_TRUNC`, creating it with mode 0600;
/// then, through the opened handle (so the file checked is the file written), refuses a file
/// owned by another user (`fstat`) and resets an existing file's mode to 0600 (`fchmod`).
fn open_private(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(OFlags::NOFOLLOW.bits().cast_signed())
        .open(path)?;
    let meta = file.metadata()?;
    if meta.uid() != crate::own_euid() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the file is owned by another user",
        ));
    }
    if meta.mode() & 0o7777 != 0o600 {
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

/// Opens `path` for reading without following a symlink in its last component (`O_NOFOLLOW`)
/// and without waiting for a writer if it is a FIFO (`O_NONBLOCK`, which changes nothing for a
/// regular file). Used for files another program writes, so a planted symlink cannot redirect a
/// watch and a planted FIFO cannot stall the reader.
///
/// # Errors
/// Any I/O error from opening the file; a symlink fails with `ELOOP`.
pub fn open_read_no_follow(path: &Path) -> io::Result<File> {
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(path)
}

/// Opens `path` for reading, following symlinks, without waiting for a writer if it is a FIFO
/// (`O_NONBLOCK`, which changes nothing for a regular file or a folder). Used for a file the user
/// may keep behind a symlink, so a planted FIFO cannot stall the reader; check what was opened
/// with [`File::metadata`] (one `fstat` of the open file).
///
/// # Errors
/// Any I/O error from opening the file.
pub fn open_read_nonblocking(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(OFlags::NONBLOCK.bits().cast_signed())
        .open(path)
}

/// Opens `path` for reading, following symlinks, only if it is a regular file: opened with `O_NONBLOCK`
/// (a FIFO with no writer opens at once instead of blocking) and `O_NOCTTY` (a terminal device never
/// becomes ours), then checked with one `fstat` of the open file, so a file swapped for a FIFO or a
/// device after an earlier check is still refused. `O_NONBLOCK` stays set: it changes nothing for reads
/// of a regular file.
///
/// # Errors
/// Any I/O error from opening the file; `InvalidInput` if it is not a regular file.
pub fn open_regular(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::FileTypeExt;
    let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOCTTY;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(path)?;
    let kind = file.metadata()?.file_type();
    if kind.is_file() {
        Ok(file)
    } else {
        debug_assert!(
            kind.is_dir()
                || kind.is_fifo()
                || kind.is_char_device()
                || kind.is_block_device()
                || kind.is_socket()
                || kind.is_symlink()
        );
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ))
    }
}

/// The permission bits of `meta` (`st_mode`: the file type and the `0o7777` permissions).
#[must_use]
pub fn mode_bits(meta: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode()
}

/// The UTF-8 entry names of the folder open as `dir`, without `.` and `..`, in no particular
/// order; a name that is not UTF-8 is skipped. Read from the open handle, so the folder listed is
/// the one that was opened and checked.
///
/// # Errors
/// Any I/O error from reading the folder (`ENOTDIR` if `dir` is not one).
pub fn utf8_entry_names(dir: File) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in rustix::fs::Dir::new(OwnedFd::from(dir))? {
        let entry = entry?;
        if let Ok(name) = entry.file_name().to_str()
            && name != "."
            && name != ".."
        {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

/// Creates `path` for writing with mode 0600, failing if anything (a symlink included) is
/// already there.
///
/// # Errors
/// `AlreadyExists`, or any other I/O error from creating the file.
pub fn create_new_private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// The device and inode of a file: two opens with the same identity reached the same file, so a
/// file replaced by a rename shows a new one.
#[must_use]
pub fn file_identity(meta: &std::fs::Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

/// The status change time of a file as (seconds, nanoseconds): an in-place rewrite moves it even
/// when the modification time was set back.
#[must_use]
pub fn file_change_time(meta: &std::fs::Metadata) -> (i64, i64) {
    use std::os::unix::fs::MetadataExt;
    (meta.ctime(), meta.ctime_nsec())
}

/// Creates `path` and any missing parents; directories created get mode 0700.
///
/// The leaf `path` is then opened and checked through that one handle (no check on the path, then
/// use). A real folder is opened without following a symlink. A leaf that is a symlink is followed
/// only if the link itself is owned by the effective user (a dotfile manager makes one); its target
/// folder is then checked through the handle like a real leaf. Either way the folder must be owned
/// by the effective user, and an existing folder with other permission bits is set to mode 0700
/// (older builds made state folders 0755). Only the leaf is checked: parent folders that already
/// existed are followed (a symlinked parent included) and left as they are.
///
/// # Errors
/// Any I/O error from creating, opening or setting the mode of the folders. `PermissionDenied`
/// when the leaf is a symlink owned by another user, or when the folder (the target, for a
/// symlink) is owned by another user. `AlreadyExists` when a file is in the leaf's place, a
/// symlink dangles or a symlink points at a file.
pub fn create_private_dir_all(path: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    let mut flags = OFlags::DIRECTORY;
    let link = std::fs::symlink_metadata(path)?;
    if link.file_type().is_symlink() {
        if link.uid() != crate::own_euid() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the symlink is owned by another user",
            ));
        }
    } else {
        flags |= OFlags::NOFOLLOW;
    }
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(path)?;
    let meta = dir.metadata()?;
    if meta.uid() != crate::own_euid() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the folder is owned by another user",
        ));
    }
    if meta.mode() & 0o7777 != 0o700 {
        dir.set_permissions(std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Exclusive single-instance lock for the server; released on drop (and by the
/// OS if the process dies).
#[derive(Debug)]
pub struct ServerLock {
    _file: File,
}

/// Takes the server lock `<runtime_dir>/server.lock` (mode 0600, never
/// truncated) without blocking.
///
/// # Errors
/// [`PlatformError::AlreadyRunning`] if another process holds it, or an I/O
/// error.
pub fn lock_server(runtime_dir: &Path) -> Result<ServerLock, PlatformError> {
    let path = runtime_dir.join("server.lock");
    lock_exclusive(&path, PlatformError::AlreadyRunning { path: path.clone() })
        .map(|file| ServerLock { _file: file })
}

/// Exclusive lock on the state folder, held by the server for its whole run so
/// two servers never write the same store files; released on drop (and by the
/// OS if the process dies).
#[derive(Debug)]
pub struct StateLock {
    _file: File,
}

/// Takes the state lock `<state_dir>/state.lock` (mode 0600, never truncated)
/// without blocking, creating `state_dir` (private) if it is missing.
///
/// # Errors
/// [`PlatformError::StateInUse`] if another process holds it, or an I/O error.
pub fn lock_state(state_dir: &Path) -> Result<StateLock, PlatformError> {
    create_private_dir_all(state_dir).map_err(|e| PlatformError::io("create", state_dir, e))?;
    let path = state_dir.join("state.lock");
    lock_exclusive(&path, PlatformError::StateInUse { path: path.clone() })
        .map(|file| StateLock { _file: file })
}

/// Opens `path` (mode 0600, never truncated) and locks it exclusively without
/// blocking; `held` is the error when another process holds the lock.
fn lock_exclusive(path: &Path, held: PlatformError) -> Result<File, PlatformError> {
    let file =
        open_private_no_truncate(path).map_err(|e| PlatformError::io("open lock", path, e))?;
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(file),
        Err(Errno::WOULDBLOCK) => Err(held),
        Err(e) => Err(PlatformError::io("lock", path, e.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    use std::time::Duration;

    #[test]
    fn open_regular_takes_files_and_refuses_fifos_devices_and_folders() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("f");
        std::fs::write(&file, b"hi").expect("write");
        assert!(open_regular(&file).is_ok());
        let fifo = dir.path().join("fifo");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .expect("mkfifo");
        for bad in [fifo.as_path(), Path::new("/dev/zero"), dir.path()] {
            let err = open_regular(bad).expect_err("not regular");
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
        }
        assert_eq!(
            open_regular(&dir.path().join("none"))
                .expect_err("missing")
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn nonblocking_open_follows_symlinks_and_lists_folders() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fifo = dir.path().join("fifo");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .expect("mkfifo");
        // With no writer, a blocking open would wait forever.
        let (tx, rx) = std::sync::mpsc::channel();
        let path = fifo.clone();
        std::thread::spawn(move || {
            let kinds = [open_read_nonblocking(&path), open_read_no_follow(&path)].map(|f| {
                f.and_then(|f| f.metadata())
                    .map(|m| m.file_type().is_fifo())
            });
            let _ = tx.send(kinds.map(Result::ok));
        });
        let kinds = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("an open waited for the FIFO's writer");
        assert_eq!(kinds, [Some(true), Some(true)]);

        std::fs::write(dir.path().join("a"), b"x").expect("write");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(dir.path().join("a"), &link).expect("symlink");
        let followed = open_read_nonblocking(&link).expect("a symlink is followed");
        assert!(followed.metadata().expect("fstat").is_file());

        let listed = open_read_nonblocking(dir.path()).expect("a folder opens");
        let mut names = utf8_entry_names(listed).expect("list");
        names.sort();
        assert_eq!(names, ["a", "fifo", "link"]);
        let file = open_read_nonblocking(&dir.path().join("a")).expect("open");
        assert!(utf8_entry_names(file).is_err(), "a file is no folder");
    }

    #[test]
    fn open_read_no_follow_refuses_symlinks_and_identity_tells_files_apart() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("a");
        std::fs::write(&file, b"x").expect("write");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&file, &link).expect("symlink");
        let opened = open_read_no_follow(&file).expect("a plain file opens");
        let first = file_identity(&opened.metadata().expect("metadata"));
        assert!(open_read_no_follow(&link).is_err(), "a symlink is refused");
        assert!(open_read_no_follow(&dir.path().join("missing")).is_err());

        let other = dir.path().join("b");
        std::fs::write(&other, b"y").expect("write");
        std::fs::rename(&other, &file).expect("rename");
        let replaced = open_read_no_follow(&file).expect("reopen");
        assert_ne!(
            file_identity(&replaced.metadata().expect("metadata")),
            first
        );

        let fresh = dir.path().join("fresh");
        create_new_private_file(&fresh).expect("a new file");
        assert_eq!(
            std::fs::metadata(&fresh)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert!(
            create_new_private_file(&fresh).is_err(),
            "never reuses a file"
        );
        assert!(
            create_new_private_file(&link).is_err(),
            "never follows a symlink"
        );
    }

    #[test]
    fn file_change_time_moves_when_the_file_is_rewritten() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("f");
        std::fs::write(&path, b"a").expect("write");
        let before = file_change_time(&std::fs::metadata(&path).expect("metadata"));
        assert_ne!(before, (0, 0));
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, b"b").expect("rewrite");
        let after = file_change_time(&std::fs::metadata(&path).expect("metadata"));
        assert!(after > before, "{before:?} then {after:?}");
    }

    /// The permission bits of `path`, without following a symlink.
    fn mode_of(path: &Path) -> u32 {
        std::fs::symlink_metadata(path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o7777
    }

    #[test]
    fn an_existing_wide_file_becomes_0600() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = dir.path().join("f");
        std::fs::write(&p, b"old").expect("write");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        drop(create_private_file(&p).expect("create"));
        assert_eq!(mode_of(&p), 0o600);
        assert_eq!(std::fs::read(&p).expect("read"), b"", "truncated");
    }

    #[test]
    fn another_users_private_file_is_refused_before_any_change() {
        // `/dev/null` belongs to root and anyone may write it; as root the check cannot be shown.
        // NOT MEASURED here: that another user's regular file keeps its content (needs root to
        // set up).
        if rustix::process::geteuid().is_root() {
            return;
        }
        let err = create_private_file(Path::new("/dev/null")).expect_err("root's file is refused");
        assert!(
            err.to_string().contains("another user"),
            "refused by the owner check, not by a failed chmod: {err}"
        );
    }

    #[test]
    fn a_symlinked_private_file_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("target");
        std::fs::write(&target, b"keep").expect("write");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        assert!(create_private_file(&link).is_err(), "a symlink is refused");
        // A dangling symlink is refused too, so nothing is created through it.
        let dangling = dir.path().join("dangling");
        std::os::unix::fs::symlink(dir.path().join("missing"), &dangling).expect("symlink");
        assert!(create_private_file(&dangling).is_err());
        assert!(!dir.path().join("missing").exists());
        // The target is neither truncated nor re-moded.
        assert_eq!(std::fs::read(&target).expect("read"), b"keep");
        assert_eq!(mode_of(&target), 0o644);
    }

    #[test]
    fn an_existing_wide_leaf_folder_becomes_0700() {
        let dir = tempfile::tempdir().expect("tempdir");
        let parent = dir.path().join("parent");
        let leaf = parent.join("leaf");
        std::fs::create_dir_all(&leaf).expect("mkdir");
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::fs::set_permissions(&leaf, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        create_private_dir_all(&leaf).expect("an existing leaf is accepted");
        assert_eq!(mode_of(&leaf), 0o700);
        // A wide parent folder is left alone: only the leaf is ours to fix.
        assert_eq!(mode_of(&parent), 0o755);
        // Missing folders are created 0700, parents included.
        let fresh = dir.path().join("a/b");
        create_private_dir_all(&fresh).expect("create");
        assert_eq!(mode_of(&fresh), 0o700);
        assert_eq!(mode_of(&dir.path().join("a")), 0o700);
    }

    #[test]
    fn a_symlink_the_user_owns_to_a_folder_the_user_owns_is_followed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let real = dir.path().join("real");
        std::fs::create_dir(&real).expect("mkdir");
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        create_private_dir_all(&link).expect("an owned symlink to an owned folder is accepted");
        assert_eq!(mode_of(&real), 0o700, "the target ends up private");
        assert!(
            std::fs::symlink_metadata(&link)
                .expect("lstat")
                .file_type()
                .is_symlink(),
            "the link itself is left in place"
        );
        // A file where the leaf should be is refused.
        let file = dir.path().join("file");
        std::fs::write(&file, b"").expect("write");
        assert!(create_private_dir_all(&file).is_err());
    }

    #[test]
    fn a_symlink_to_another_users_folder_is_refused() {
        // `/` belongs to root; as root the check cannot be shown (and must not chmod `/`).
        if rustix::process::geteuid().is_root() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink("/", &link).expect("symlink");
        let err = create_private_dir_all(&link).expect_err("root's folder is refused");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        // A symlink owned by another user cannot be made without root, so the link-owner
        // refusal (the same PermissionDenied, from the lstat uid) has no test here.
    }

    #[test]
    fn a_dangling_symlink_and_a_symlink_to_a_file_fail() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dangling = dir.path().join("dangling");
        std::os::unix::fs::symlink(dir.path().join("missing"), &dangling).expect("symlink");
        let err = create_private_dir_all(&dangling).expect_err("a dangling link fails");
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(
            !dir.path().join("missing").exists(),
            "nothing is created through it"
        );
        let file = dir.path().join("file");
        std::fs::write(&file, b"").expect("write");
        let to_file = dir.path().join("to-file");
        std::os::unix::fs::symlink(&file, &to_file).expect("symlink");
        let err = create_private_dir_all(&to_file).expect_err("a link to a file fails");
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn another_users_leaf_folder_is_refused() {
        // `/` belongs to root; as root the check cannot be shown (and must not chmod `/`).
        if rustix::process::geteuid().is_root() {
            return;
        }
        let err = create_private_dir_all(Path::new("/")).expect_err("root's folder is refused");
        assert!(
            err.to_string().contains("another user"),
            "refused by the owner check, not by a failed chmod: {err}"
        );
    }

    #[test]
    fn private_file_is_0600() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f");
        drop(create_private_file(&p).unwrap());
        let mode = std::fs::metadata(&p).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
