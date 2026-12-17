//! Bytes handed to the program this process `exec`s, in an inherited memory file (Linux): a window carries the
//! clipboard and primary-selection text it owns into the newer build's client that replaces it (ADR-0037).
//! [`text_memfd`] makes the file and leaves it open across `exec`; the new program reads it, by number, with
//! [`take_text_memfd`]. A memory file, not an argument or a variable: `MAX_ARG_STRLEN` caps those at 128 KiB, and a
//! variable leaks into every child. [`memfd_of`] makes a close-on-exec one instead, for bytes passed on explicitly
//! (the keeper starter's environment, over its socket).

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{BorrowedFd, OwnedFd};

use rustix::fs::MemfdFlags;
use rustix::io::FdFlags;

/// The name every such file is made with: [`take_text_memfd`] takes only a descriptor of this name.
const NAME: &str = "witty-text";
/// How `/proc/self/fd/<n>` names a memory file called [`NAME`].
const LINK: &str = "/memfd:witty-text (deleted)";
/// The name of a file [`memfd_of`] makes, which no reader checks.
const BYTES_NAME: &str = "witty-bytes";

/// A memory file holding `bytes`, its descriptor left open across `exec` (no `FD_CLOEXEC`), so a program this
/// process `exec`s finds it under the same number (pass the number on its command line). Every other descriptor
/// Rust opens is close-on-exec, so this one alone carries over. Dropping it closes it.
///
/// # Errors
/// The file could not be made or written.
pub fn text_memfd(bytes: &[u8]) -> io::Result<OwnedFd> {
    memfd_with(NAME, MemfdFlags::empty(), bytes)
}

/// A memory file holding `bytes`, close-on-exec: no program this process `exec`s inherits it. The holder passes it
/// on explicitly (over a socket, or by `dup2` in a child), or reads it by `/proc/self/fd/<n>`. Dropping it closes it.
///
/// # Errors
/// The file could not be made or written.
pub fn memfd_of(bytes: &[u8]) -> io::Result<OwnedFd> {
    memfd_with(BYTES_NAME, MemfdFlags::CLOEXEC, bytes)
}

/// A memory file called `name`, made with `flags`, holding `bytes` (the offset left at their end).
fn memfd_with(name: &str, flags: MemfdFlags, bytes: &[u8]) -> io::Result<OwnedFd> {
    let fd = rustix::fs::memfd_create(name, flags)?;
    let mut file = File::from(fd);
    file.write_all(bytes)?;
    Ok(file.into())
}

/// Reads the memory file [`text_memfd`] made in the process that `exec`ed this one, by its descriptor number `fd`:
/// at most `max` bytes, from its start, then empties it. The file is read through its `/proc/self/fd` link, a new
/// open of the same file: the inherited descriptor itself is never taken over (nothing here can tell which
/// descriptor this process owns, and closing one another part owns would be a double close), so it stays open,
/// holding nothing and close-on-exec, for the life of the process. Call it early, once.
///
/// # Errors
/// `fd` is a standard stream, is not open, or is not such a memory file (`InvalidInput`); the file holds more than
/// `max` bytes (`InvalidData`, and it is emptied all the same); or the read failed.
pub fn take_text_memfd(fd: i32, max: usize) -> io::Result<Vec<u8>> {
    if fd <= 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a standard stream is not a carried text",
        ));
    }
    let link = format!("/proc/self/fd/{fd}");
    let name =
        std::fs::read_link(&link).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    if name.as_os_str() != LINK {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("descriptor {fd} is not a carried text"),
        ));
    }
    // The inherited descriptor does not outlive an `exec` of this process: it was left open for the program that
    // read it, and holds nothing now.
    mark_close_on_exec(fd)?;
    // Close-on-exec, as every open in Rust.
    let mut file = OpenOptions::new().read(true).write(true).open(&link)?;
    let mut bytes = Vec::new();
    let cap = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    let read = (&mut file).take(cap).read_to_end(&mut bytes);
    // Nothing of it outlives the read: the inherited descriptor stays open, holding nothing.
    file.set_len(0)?;
    read?;
    if bytes.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the carried text is over {max} bytes"),
        ));
    }
    Ok(bytes)
}

/// Sets `FD_CLOEXEC` on the open descriptor `fd`, without taking it over.
fn mark_close_on_exec(fd: i32) -> io::Result<()> {
    #[allow(unsafe_code)]
    // SAFETY: `fd` was read as a symlink under `/proc/self/fd` a moment ago, so it was open; it is only borrowed for
    // these two calls and never closed here. Were it closed meanwhile, the calls fail with `EBADF`.
    let borrowed = unsafe { BorrowedFd::borrow_raw(fd) };
    let flags = rustix::io::fcntl_getfd(borrowed)?;
    rustix::io::fcntl_setfd(borrowed, flags | FdFlags::CLOEXEC)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsRawFd;

    use super::*;

    #[test]
    fn a_text_memfd_stays_open_across_exec_and_is_read_once() {
        let fd = text_memfd(b"copied text").unwrap();
        let flags = rustix::io::fcntl_getfd(&fd).unwrap();
        assert!(!flags.contains(FdFlags::CLOEXEC), "{flags:?}");
        assert_eq!(take_text_memfd(fd.as_raw_fd(), 64).unwrap(), b"copied text");
        // Emptied by the read; the descriptor is still the caller's.
        assert_eq!(rustix::fs::fstat(&fd).unwrap().st_size, 0);
    }

    #[test]
    fn a_memfd_of_round_trips_and_does_not_survive_exec() {
        use std::os::unix::fs::FileExt;
        let fd = memfd_of(b"the environment").unwrap();
        let flags = rustix::io::fcntl_getfd(&fd).unwrap();
        assert!(flags.contains(FdFlags::CLOEXEC), "{flags:?}");
        let file = File::from(fd);
        let mut buf = [0u8; 15];
        file.read_exact_at(&mut buf, 0).unwrap();
        assert_eq!(&buf, b"the environment");
        // A child that execs does not see it.
        let status = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("test ! -e /proc/self/fd/{}", file.as_raw_fd()))
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn the_inherited_descriptor_is_close_on_exec_once_read() {
        let fd = text_memfd(b"x").unwrap();
        take_text_memfd(fd.as_raw_fd(), 64).unwrap();
        let flags = rustix::io::fcntl_getfd(&fd).unwrap();
        assert!(flags.contains(FdFlags::CLOEXEC), "{flags:?}");
    }

    #[test]
    fn only_a_carried_text_is_read() {
        let file = tempfile::tempfile().unwrap();
        let err = take_text_memfd(file.as_raw_fd(), 64).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(file.metadata().is_ok());
        assert_eq!(
            take_text_memfd(1, 64).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn a_carried_text_over_the_cap_is_refused_and_emptied() {
        let fd = text_memfd(b"12345").unwrap();
        assert_eq!(
            take_text_memfd(fd.as_raw_fd(), 4).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(rustix::fs::fstat(&fd).unwrap().st_size, 0);
    }
}
