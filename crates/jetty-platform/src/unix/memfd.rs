//! Bytes handed to the program this process `exec`s, in an inherited memory file (Linux): a window carries the
//! clipboard and primary-selection text it owns into the newer build's client that replaces it (ADR-0037).
//! [`text_memfd`] makes the file and leaves it open across `exec`; the new program reads it, by number, with
//! [`take_text_memfd`]. A memory file, not an argument or a variable: `MAX_ARG_STRLEN` caps those at 128 KiB, and a
//! variable leaks into every child.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;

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

/// Reads the memory file [`text_memfd`] made in the process that `exec`ed this one, by its descriptor number `fd`:
/// at most `max` bytes, from its start, then empties it. The file is read through its `/proc/self/fd` link, a new
/// open of the same file: the inherited descriptor itself is never taken over (nothing here can tell which
/// descriptor this process owns, and closing one another part owns would be a double close), so it stays open,
/// holding nothing, for the life of the process. Call it early, once.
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

#[cfg(test)]
mod tests {
    use std::os::fd::AsRawFd;

    use rustix::io::FdFlags;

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
