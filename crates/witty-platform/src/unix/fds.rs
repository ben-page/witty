//! Descriptors this process inherited, and how many it may open.

#[cfg(target_os = "linux")]
use std::ffi::OsString;
#[cfg(target_os = "linux")]
use std::io;
#[cfg(target_os = "linux")]
use std::os::fd::RawFd;

/// The descriptor numbers above 2 among `names`, the entries of `/proc/self/fd`, in the order given. A name that is
/// not a number is skipped.
#[cfg(target_os = "linux")]
fn inherited(names: impl Iterator<Item = OsString>) -> Vec<RawFd> {
    names
        .filter_map(|name| name.to_str()?.parse::<RawFd>().ok())
        .filter(|&fd| fd > 2)
        .collect()
}

/// Closes every descriptor above 2 this process holds, and returns how many it closed (Linux). Call it first in
/// `main`, before any thread starts or anything is opened: nothing open yet is worth keeping, and a descriptor the
/// caller leaked into this process (a pipe, a socket) would otherwise stay open for its whole life. The numbers are
/// listed from `/proc/self/fd` first, then closed. The listing's own descriptor is closed by then and answers
/// `EBADF` and is skipped, not counted.
///
/// # Errors
/// `/proc/self/fd` could not be read.
#[cfg(target_os = "linux")]
pub fn close_inherited_fds() -> io::Result<usize> {
    let names = std::fs::read_dir("/proc/self/fd")?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    let mut closed = 0;
    for fd in inherited(names.into_iter()) {
        #[allow(unsafe_code)]
        // SAFETY: only borrowed for this one probe, never closed through the borrow; a closed number answers `EBADF`.
        let open =
            rustix::io::fcntl_getfd(unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) }).is_ok();
        if !open {
            // The listing's own descriptor, closed when the listing ended.
            continue;
        }
        #[allow(unsafe_code)]
        // SAFETY: `fd` is above 2, so it is no standard stream, and it is open. This runs first in `main`, before
        // any part of the process owns a descriptor, so closing it is no double close.
        unsafe {
            rustix::io::close(fd);
        }
        closed += 1;
    }
    Ok(closed)
}

/// The soft limit on open descriptors (`RLIMIT_NOFILE`), `None` when it is unlimited.
#[must_use]
pub fn open_file_limit() -> Option<u64> {
    rustix::process::getrlimit(rustix::process::Resource::Nofile).current
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn only_numbers_above_the_standard_streams_are_inherited() {
        let names = ["0", "1", "2", "3", "17", "x"].map(OsString::from);
        assert_eq!(inherited(names.into_iter()), vec![3, 17]);
    }

    #[test]
    fn the_open_file_limit_is_unlimited_or_room_for_the_standard_streams() {
        assert!(open_file_limit().is_none_or(|n| n >= 3));
    }
}
