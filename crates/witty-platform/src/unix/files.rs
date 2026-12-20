//! Files: private files and folders (mode 0600 and 0700, owner checked through the open handle), no-follow and
//! non-blocking opens, file identity, and the exclusive locks on files (`flock`).

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use rustix::fs::{FlockOperation, OFlags, flock};
use rustix::io::Errno;

use crate::PlatformError;

/// Creates (or empties) `path` for writing with mode 0600. A symlink in the last component is
/// refused (`ELOOP`), never followed; an existing file owned by another user is refused; anything
/// that is not a regular file (a FIFO, a device, a socket) is refused without waiting for a
/// reader; an existing file of ours is set to mode 0600 and only then emptied, all through the
/// open handle.
///
/// # Errors
/// Any I/O error from opening, checking, setting the mode of or emptying the file; a symlink
/// fails with `ELOOP`, another user's file with `PermissionDenied` and anything but a regular file
/// with `InvalidInput`, all before any change.
#[cfg(test)]
pub(crate) fn create_private_file(path: &Path) -> io::Result<File> {
    let file = open_private(path)?;
    file.set_len(0)?;
    Ok(file)
}

/// Opens (creating with mode 0600) `path` for writing without emptying it, as
/// [`create_private_file`] does: a symlink, another user's file and anything but a regular file
/// are refused, and an existing file is set to mode 0600.
pub(crate) fn open_private_no_truncate(path: &Path) -> io::Result<File> {
    open_private(path)
}

/// Opens `path` for writing with `O_NOFOLLOW` and without `O_TRUNC`, creating it with mode 0600;
/// then, through the opened handle (so the file checked is the file written), refuses a file
/// owned by another user and anything but a regular file (`fstat`), and resets an existing file's
/// mode to 0600 (`fchmod`).
///
/// The open has `O_NONBLOCK`, so a FIFO never stalls it: with no reader the open fails at once
/// (`ENXIO`), with one it opens and the type check refuses it. `O_NOCTTY` keeps a terminal device
/// from becoming ours. `O_NONBLOCK` is cleared on the regular file handed back.
fn open_private(path: &Path) -> io::Result<File> {
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    let file = match OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(flags.bits().cast_signed())
        .open(path)
    {
        Ok(file) => file,
        // A FIFO with no reader (or a socket, or a device with no driver) refuses a non-blocking
        // open for writing.
        Err(e) if e.raw_os_error() == Some(Errno::NXIO.raw_os_error()) => {
            return Err(not_a_regular_file());
        }
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if meta.uid() != crate::own_euid() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the file is owned by another user",
        ));
    }
    if !meta.is_file() {
        return Err(not_a_regular_file());
    }
    if meta.mode() & 0o7777 != 0o600 {
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    let status = rustix::fs::fcntl_getfl(&file)?;
    rustix::fs::fcntl_setfl(&file, status - OFlags::NONBLOCK)?;
    Ok(file)
}

/// The refusal of a FIFO, a device, a socket or a folder where a regular file was expected.
fn not_a_regular_file() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "not a regular file")
}

/// Flags for a directory opened one component at a time. Even a FIFO swapped
/// in for the directory must never block the caller.
pub(super) fn directory_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC
}

/// A searchable ancestor (for example a 0711 /home) need not permit listing.
/// Use a search-only handle where available, still refusing symlinks.
fn ancestor_flags() -> OFlags {
    #[cfg(target_os = "linux")]
    let access = OFlags::PATH;
    #[cfg(target_os = "macos")]
    let access = OFlags::from_bits_retain(nix::libc::O_SEARCH.cast_unsigned());
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let access = OFlags::RDONLY | OFlags::NONBLOCK;

    access | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

/// Opens a normalised absolute folder for listing, refusing symlinks in every component.
pub(super) fn open_dir_no_follow(path: &Path) -> io::Result<OwnedFd> {
    walk_dir_no_follow(path, directory_flags())
}

/// As [`open_dir_no_follow`], for looking up a known name without permission to list the folder.
#[cfg(target_os = "linux")]
pub(super) fn open_search_dir_no_follow(path: &Path) -> io::Result<OwnedFd> {
    walk_dir_no_follow(path, ancestor_flags())
}

/// Each lookup starts from the handle opened at the previous step.
fn walk_dir_no_follow(path: &Path, last_flags: OFlags) -> io::Result<OwnedFd> {
    use rustix::fs::{Mode, open, openat};
    use std::path::Component;

    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let flags = |remaining: &Path| {
        if remaining.as_os_str().is_empty() {
            last_flags
        } else {
            ancestor_flags()
        }
    };
    let mut dir = open("/", flags(parts.as_path()), Mode::empty())?;
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        dir = openat(&dir, name, flags(parts.as_path()), Mode::empty())?;
    }
    Ok(dir)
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

/// Opens `path` for writing with `O_NOCTTY`: a terminal device opened this way never becomes this process's
/// controlling terminal, whichever architecture's value the flag has.
///
/// # Errors
/// Any I/O error from opening the file.
pub fn open_write_no_ctty(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .custom_flags(OFlags::NOCTTY.bits().cast_signed())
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
    let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOCTTY;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(path)?;
    let kind = file.metadata()?.file_type();
    if kind.is_file() {
        Ok(file)
    } else {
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

/// Whether `meta`'s file belongs to our effective user.
#[must_use]
pub fn owned_by_us(meta: &std::fs::Metadata) -> bool {
    meta.uid() == rustix::process::geteuid().as_raw()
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
    file: File,
}

/// The lock file's descriptor: a copy (`try_clone_to_owned`) passed to another process keeps the lock held while
/// either is open, since an `flock` belongs to the open file, which every copy shares. An upgrade hands it to the new
/// server this way (ADR-0037).
impl AsFd for ServerLock {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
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
        .map(|file| ServerLock { file })
}

/// Exclusive lock on the state folder, held by the server for its whole run so
/// two servers never write the same store files; released on drop (and by the
/// OS if the process dies).
#[derive(Debug)]
pub struct StateLock {
    file: File,
}

/// The lock file's descriptor, as for [`ServerLock`].
impl AsFd for StateLock {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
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
        .map(|file| StateLock { file })
}

/// Opens `path` (mode 0600, never truncated) and locks it exclusively without
/// blocking; `held` is the error when another process holds the lock.
fn lock_exclusive(path: &Path, held: PlatformError) -> Result<File, PlatformError> {
    let file =
        open_private_no_truncate(path).map_err(|e| PlatformError::io("open lock", path, e))?;
    match try_lock_exclusive(&file) {
        Ok(true) => Ok(file),
        Ok(false) => Err(held),
        Err(e) => Err(PlatformError::io("lock", path, e)),
    }
}

/// Takes `file`'s exclusive `flock` without blocking: `false` when another open file holds it.
fn try_lock_exclusive(file: &File) -> io::Result<bool> {
    match flock(file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(true),
        Err(Errno::WOULDBLOCK) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// An exclusive lock on a lock file, taken with [`lock_file`]; released on drop (and by the OS if
/// the process dies). The lock file itself stays.
#[derive(Debug)]
#[must_use = "the lock is released when it is dropped"]
pub struct FileLock {
    _file: File,
}

/// Why [`lock_file`] did not take the lock.
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    /// Another holder kept the lock for the whole wait (or every try in it was interrupted).
    #[error("another process held the lock for the whole wait")]
    Busy,
    /// The lock cannot be taken for another reason: the lock file cannot be opened or created
    /// (a missing folder, a folder, a symlink or another user's file at its name), or the file
    /// system has no locks (`ENOLCK`, `EOPNOTSUPP`).
    #[error("the lock cannot be taken: {0}")]
    Unavailable(#[source] io::Error),
}

/// How often [`lock_file`] tries a held lock again: short against a hold of milliseconds.
const LOCK_POLL: Duration = Duration::from_millis(10);

/// Takes the exclusive lock (`flock`) on the lock file at `path`, waiting up to `wait` for another
/// holder to let go; held until the returned [`FileLock`] is dropped. The lock file is opened as a
/// private file (created with mode 0600 and never truncated; a symlink, another user's file or
/// anything but a regular file at the path is refused, without waiting on a FIFO). The folder is
/// not created. A held lock is tried again every 10 ms, sleeping in between; a try a signal
/// interrupted (`EINTR`) is tried again at once. It blocks the calling thread for up to `wait`.
///
/// # Errors
/// [`LockError::Busy`] when another holder keeps the lock past `wait`; [`LockError::Unavailable`]
/// for any other failure to open the lock file or to lock it.
pub fn lock_file(path: &Path, wait: Duration) -> Result<FileLock, LockError> {
    let file = open_private_no_truncate(path).map_err(LockError::Unavailable)?;
    lock_open_file(file, wait, try_lock_exclusive, std::thread::sleep)
}

/// [`lock_file`]'s wait on the opened `file`, with the one try (`try_lock`) and the sleep between
/// tries of a held lock (`sleep`) as the tests' seams.
fn lock_open_file(
    file: File,
    wait: Duration,
    mut try_lock: impl FnMut(&File) -> io::Result<bool>,
    mut sleep: impl FnMut(Duration),
) -> Result<FileLock, LockError> {
    let deadline = Instant::now() + wait;
    loop {
        // Every way round checks the deadline: a held lock, and a storm of signals, end in
        // `Busy` once the wait is over.
        match try_lock(&file) {
            Ok(true) => return Ok(FileLock { _file: file }),
            // Held elsewhere: sleep a poll (or what is left of the wait), then try again.
            Ok(false) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(LockError::Busy);
                }
                sleep(LOCK_POLL.min(left));
            }
            // A signal interrupted the call (`EINTR`): not a held lock, so tried again at once.
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                if Instant::now() >= deadline {
                    return Err(LockError::Busy);
                }
            }
            Err(e) => return Err(LockError::Unavailable(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};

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
    fn nonblocking_open_never_waits_and_follows_symlinks() {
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
    fn our_files_are_ours() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("f");
        std::fs::write(&file, b"").expect("write");
        assert!(owned_by_us(&std::fs::metadata(&file).expect("meta")));
        // `/` belongs to root; as root it is ours.
        if !rustix::process::geteuid().is_root() {
            assert!(!owned_by_us(&std::fs::metadata("/").expect("meta")));
        }
    }

    /// Makes a FIFO at `path` with permission bits `mode`.
    fn mkfifo(path: &Path, mode: u32) {
        rustix::fs::mknodat(
            rustix::fs::CWD,
            path,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(mode),
            0,
        )
        .expect("mkfifo");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
    }

    /// `f()` on another thread; panics if it has not returned within 5 s (it hung).
    fn within_5s<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(Duration::from_secs(5))
            .expect("hung: an open for writing waited on a FIFO")
    }

    #[test]
    fn a_fifo_at_a_private_path_is_refused_without_waiting() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fifo = dir.path().join("fifo");
        mkfifo(&fifo, 0o644);
        for with_reader in [false, true] {
            // A reader holds the FIFO open (opened without waiting for a writer), or none does.
            let reader = with_reader.then(|| open_read_nonblocking(&fifo).expect("a reader"));
            let path = fifo.clone();
            let kinds = within_5s(move || {
                [
                    create_private_file(&path).map(drop),
                    open_private_no_truncate(&path).map(drop),
                    create_new_private_file(&path).map(drop),
                ]
                .map(|r| r.map_err(|e| e.kind()))
            });
            assert_eq!(
                kinds,
                [
                    Err(io::ErrorKind::InvalidInput),
                    Err(io::ErrorKind::InvalidInput),
                    Err(io::ErrorKind::AlreadyExists),
                ],
                "with a reader: {with_reader}"
            );
            // Refused before any change: still a FIFO, its mode untouched.
            let meta = std::fs::symlink_metadata(&fifo).expect("lstat");
            assert!(meta.file_type().is_fifo(), "with a reader: {with_reader}");
            assert_eq!(mode_of(&fifo), 0o644, "with a reader: {with_reader}");
            drop(reader);
        }
        // A regular file is handed back as an ordinary blocking handle.
        let file = dir.path().join("file");
        for opened in [
            create_private_file(&file).expect("create"),
            open_private_no_truncate(&file).expect("open"),
        ] {
            let status = rustix::fs::fcntl_getfl(&opened).expect("fcntl");
            assert!(!status.contains(OFlags::NONBLOCK), "{status:?}");
        }
    }

    #[test]
    fn a_file_lock_is_exclusive_waits_its_bound_and_is_released_on_drop() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(".config.toml.witty-lock");
        let held = lock_file(&path, Duration::ZERO).expect("a free lock is taken");
        assert_eq!(mode_of(&path), 0o600);

        // Held elsewhere for longer than the wait: busy, after the wait.
        let wait = Duration::from_millis(100);
        let start = std::time::Instant::now();
        let busy = lock_file(&path, wait);
        assert!(matches!(busy, Err(LockError::Busy)), "{busy:?}");
        assert!(start.elapsed() >= wait);

        // Let go inside the wait: the waiting lock is taken.
        let start = std::time::Instant::now();
        let holder = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(held);
        });
        let taken = lock_file(&path, Duration::from_secs(5)).expect("taken once let go");
        assert!(start.elapsed() >= Duration::from_millis(50));
        holder.join().expect("holder");
        drop(taken);
        // The lock file stays.
        assert!(path.is_file());
    }

    #[test]
    fn an_interrupted_lock_is_tried_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let open = || open_private_no_truncate(&dir.path().join("lock")).expect("open");
        // EINTR twice, then the lock: taken at once, without a sleep, not `Unavailable`.
        let mut tries = 0;
        let mut slept = Vec::new();
        let taken = lock_open_file(
            open(),
            Duration::from_secs(5),
            |_| {
                tries += 1;
                if tries <= 2 {
                    Err(io::Error::from(Errno::INTR))
                } else {
                    Ok(true)
                }
            },
            |d| slept.push(d),
        );
        assert!(taken.is_ok(), "{taken:?}");
        assert_eq!(tries, 3);
        assert_eq!(slept, []);
        // Interrupted for the whole wait: busy, never `Unavailable`; the deadline is checked
        // after every interrupted try, so a storm of signals cannot outlast the wait.
        let mut tries = 0;
        let r = lock_open_file(
            open(),
            Duration::ZERO,
            |_| {
                tries += 1;
                Err(io::Error::from(Errno::INTR))
            },
            |d| slept.push(d),
        );
        assert!(matches!(r, Err(LockError::Busy)), "{r:?}");
        assert_eq!(tries, 1);
        assert_eq!(slept, []);
    }

    #[test]
    fn a_held_lock_is_tried_again_after_a_poll() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = open_private_no_truncate(&dir.path().join("lock")).expect("open");
        // Held once, then free: one sleep of `LOCK_POLL` in between.
        let mut tries = 0;
        let mut slept = Vec::new();
        let taken = lock_open_file(
            file,
            Duration::from_secs(5),
            |_| {
                tries += 1;
                Ok(tries > 1)
            },
            |d| slept.push(d),
        );
        assert!(taken.is_ok(), "{taken:?}");
        assert_eq!(tries, 2);
        assert_eq!(slept, [LOCK_POLL]);
    }

    #[test]
    fn a_file_lock_that_cannot_be_taken_is_unavailable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let unavailable = |path: &Path| {
            let r = lock_file(path, Duration::from_millis(100));
            match r {
                Err(LockError::Unavailable(e)) => e.kind(),
                other => panic!("{}: {other:?}", path.display()),
            }
        };
        // A folder at the lock file's name.
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).expect("mkdir");
        assert_eq!(unavailable(&folder), io::ErrorKind::IsADirectory);
        // A missing folder: nothing is created.
        let missing = dir.path().join("missing").join("lock");
        assert_eq!(unavailable(&missing), io::ErrorKind::NotFound);
        assert!(!dir.path().join("missing").exists());
        // A symlink is never followed: its target is not created.
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(dir.path().join("target"), &link).expect("symlink");
        unavailable(&link);
        assert!(!dir.path().join("target").exists());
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
