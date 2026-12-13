//! Bytes handed to the program this process `exec`s, in an inherited memory file (Linux): a window carries the
//! clipboard and primary-selection text it owns into the newer build's client that replaces it (ADR-0037).
//! [`text_memfd`] makes the file and leaves it open across `exec`; the new program takes it back by number with
//! [`take_text_memfd`]. A memory file, not an argument or a variable: `MAX_ARG_STRLEN` caps those at 128 KiB, and a
//! variable leaks into every child.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::{FromRawFd, OwnedFd};

use rustix::fs::MemfdFlags;

/// The name every such file is made with: [`take_text_memfd`] takes only a descriptor of this name.
const NAME: &str = "jetty-text";
/// How `/proc/self/fd/<n>` names a memory file called [`NAME`].
const LINK: &str = "/memfd:jetty-text (deleted)";

/// A memory file holding `bytes`, its descriptor left open across `exec` (no `FD_CLOEXEC`), so a program this
/// process `exec`s finds it under the same number (pass the number on its command line). Every other descriptor
/// Rust opens is close-on-exec, so this one alone carries over. Dropping it closes it.
///
/// # Errors
/// The file could not be made or written.
pub fn text_memfd(bytes: &[u8]) -> io::Result<OwnedFd> {
    let fd = rustix::fs::memfd_create(NAME, MemfdFlags::empty())?;
    let mut file = File::from(fd);
    file.write_all(bytes)?;
    Ok(file.into())
}

/// Takes back the memory file [`text_memfd`] made in the process that `exec`ed this one, by its descriptor number
/// `fd`, and reads it whole from its start: at most `max` bytes. The descriptor is closed once read, so no child
/// inherits it. Call it once per number, early (before anything else could open a descriptor with that number).
///
/// # Errors
/// `fd` is a standard stream, is not open, or is not such a memory file (`InvalidInput`; nothing is closed);
/// the file holds more than `max` bytes (`InvalidData`); or the read failed.
pub fn take_text_memfd(fd: i32, max: usize) -> io::Result<Vec<u8>> {
    if fd <= 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a standard stream is not a carried text",
        ));
    }
    let link = std::fs::read_link(format!("/proc/self/fd/{fd}"))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    if link.as_os_str() != LINK {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("descriptor {fd} is not a carried text"),
        ));
    }
    // SAFETY: `fd` is open, and it is the memory file `text_memfd` made in the process that exec'ed this one (its
    // `/proc` link says so, checked just above): this process inherited it, and nothing in it owns the descriptor,
    // since nothing but this call knows its number. Taking it here makes this call its one owner, which closes it.
    #[allow(unsafe_code)]
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut file = File::from(owned);
    // The writer's offset is shared across `exec`: it stands at the end.
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    let cap = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    file.take(cap).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the carried text is over {max} bytes"),
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::os::fd::{AsRawFd, IntoRawFd};

    use rustix::io::FdFlags;

    use super::*;

    #[test]
    fn a_text_memfd_stays_open_across_exec_and_is_taken_back_once() {
        let fd = text_memfd(b"copied text").unwrap();
        let flags = rustix::io::fcntl_getfd(&fd).unwrap();
        assert!(!flags.contains(FdFlags::CLOEXEC), "{flags:?}");
        let n = fd.into_raw_fd();
        assert_eq!(take_text_memfd(n, 64).unwrap(), b"copied text");
        // Taken and closed: the number names nothing now (or something else, never the text).
        assert!(take_text_memfd(n, 64).is_err());
    }

    #[test]
    fn only_a_carried_text_is_taken() {
        let file = tempfile::tempfile().unwrap();
        let err = take_text_memfd(file.as_raw_fd(), 64).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        // Refused without closing it: the file is still ours.
        assert!(file.metadata().is_ok());
        assert_eq!(
            take_text_memfd(1, 64).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn a_carried_text_over_the_cap_is_refused() {
        let n = text_memfd(b"12345").unwrap().into_raw_fd();
        assert_eq!(
            take_text_memfd(n, 4).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
