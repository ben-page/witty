//! A PTY child whose working directory must not fall back to home.

use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::Arc;

use nix::libc;
use rustix::pty::{OpenptFlags, ioctl_tiocgptpeer};

/// Default `SHELL` when the child environment provided none. The passwd
/// lookup uses `getpwuid_r` and can run concurrently on several workers.
#[must_use]
pub fn pty_shell() -> String {
    crate::login_shell()
        .filter(|s| rustix::fs::access(s.as_str(), rustix::fs::Access::EXEC_OK).is_ok())
        .unwrap_or_else(|| "/bin/sh".into())
}

/// Configures a fresh command for the terminal at `master`, with its peer as all
/// three standard streams and its controlling terminal. The caller sets a
/// working directory on the command. A failed `chdir` then fails the spawn,
/// including when that directory disappeared since an earlier check. A
/// readable `cancelled` descriptor after chdir also prevents exec.
///
/// # Errors
/// The PTY peer could not be opened or one of its descriptors could not be copied.
/// Child-side setup failures are reported by [`Command::spawn`].
#[allow(unsafe_code)]
pub fn attach_pty(
    cmd: &mut Command,
    master: BorrowedFd<'_>,
    cancelled: Option<Arc<OwnedFd>>,
) -> io::Result<()> {
    let slave = ioctl_tiocgptpeer(
        master,
        OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC,
    )?;
    cmd.stdin(slave.try_clone()?)
        .stdout(slave.try_clone()?)
        .stderr(slave);
    // SAFETY: before exec the child touches only its own descriptors and signal
    // state. Only stack storage, raw system calls and async-signal-safe signal
    // operations are used. No allocation, locking, logging or parent callbacks.
    unsafe {
        cmd.pre_exec(move || {
            for signum in [
                libc::SIGCHLD,
                libc::SIGHUP,
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTERM,
                libc::SIGALRM,
            ] {
                if libc::signal(signum, libc::SIG_DFL) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
            }
            let mut mask = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
            if libc::sigemptyset(mask.as_mut_ptr()) < 0
                || libc::sigprocmask(libc::SIG_SETMASK, mask.as_ptr(), std::ptr::null_mut()) < 0
                || libc::setsid() < 0
                || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0
            {
                return Err(io::Error::last_os_error());
            }
            // Mark inherited descriptors without closing std's exec error pipe.
            if libc::syscall(
                libc::SYS_close_range,
                3_u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) < 0
            {
                mark_inherited()?;
            }
            if let Some(cancel) = &cancelled {
                let mut check = libc::pollfd {
                    fd: cancel.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                if libc::poll(&raw mut check, 1, 0) != 0 {
                    return Err(io::Error::from_raw_os_error(libc::ECANCELED));
                }
            }
            Ok(())
        });
    }
    Ok(())
}

/// Linux without `close_range(CLOEXEC)`. Read the child's own descriptors
/// after fork, including any inherited above a lowered file limit. `RawDir`
/// uses getdents with our stack buffer, with no libc directory stream.
#[allow(unsafe_code)]
fn mark_inherited() -> io::Result<()> {
    use rustix::fs::{Mode, OFlags, RawDir, open};
    let fds = open(
        c"/proc/self/fd",
        OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let mut buf = [std::mem::MaybeUninit::uninit(); 1024];
    let mut entries = RawDir::new(fds, &mut buf);
    while let Some(entry) = entries.next() {
        let entry = entry?;
        let Some(fd) = entry
            .file_name()
            .to_str()
            .ok()
            .and_then(|s| s.parse::<i32>().ok())
        else {
            continue;
        };
        // SAFETY: the single-threaded child owns its descriptor table. fcntl
        // checks the integer descriptor and changes its close-on-exec bit only.
        if fd > 2 && unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(unsafe_code)]
    fn fallback_cloaks_a_descriptor_and_still_reports_exec_errors() {
        let file = tempfile::tempfile().unwrap();
        let fd = file.as_raw_fd();
        for program in ["/bin/sh", "/no/such/witty-program"] {
            let mut cmd = Command::new(program);
            cmd.args(["-c", &format!("test ! -e /proc/self/fd/{fd}")]);
            // SAFETY: fcntl on a live file in the child only. mark_inherited
            // uses stack storage and system calls, as in attach_pty.
            unsafe {
                cmd.pre_exec(move || {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    mark_inherited()
                });
            }
            if program == "/bin/sh" {
                assert!(cmd.status().unwrap().success());
            } else {
                assert_eq!(cmd.status().unwrap_err().kind(), io::ErrorKind::NotFound);
            }
        }
    }
}
