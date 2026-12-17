//! The process itself: its scheduling priority, its standard streams, its user and its machine's name.

use std::fs::File;
use std::io;
use std::path::PathBuf;

use nix::unistd::{Uid, User};

/// Lowers the calling thread's scheduling priority to nice value `nice`.
///
/// On Linux the nice value belongs to the thread, so only the calling thread
/// changes, and every process it spawns from then on inherits the value. A
/// thread that already runs at `nice` or lower priority is left alone: this
/// never raises a priority (which would need privileges). Other platforms have
/// no implementation yet and do nothing.
///
/// # Errors
/// Reading or setting the priority failed.
#[cfg(target_os = "linux")]
pub fn lower_thread_priority(nice: i32) -> io::Result<()> {
    use rustix::process::{getpriority_process, setpriority_process};
    if getpriority_process(None)? >= nice {
        return Ok(());
    }
    Ok(setpriority_process(None, nice)?)
}

/// Lowers the calling thread's scheduling priority to nice value `nice`.
///
/// Not implemented on this platform yet: it does nothing.
///
/// # Errors
/// Never.
#[cfg(not(target_os = "linux"))]
pub fn lower_thread_priority(_nice: i32) -> io::Result<()> {
    Ok(())
}

/// The current user's login shell from the user database (`getpwuid`, so
/// `/etc/passwd` and NSS sources such as LDAP alike). `None` when there is no
/// entry, the lookup fails, or the shell field is empty or not valid UTF-8.
#[must_use]
pub fn login_shell() -> Option<String> {
    let user = User::from_uid(Uid::current()).ok()??;
    let shell = user.shell.into_os_string().into_string().ok()?;
    (!shell.is_empty()).then_some(shell)
}

/// The current user's home folder from the user database (`getpwuid`). `None` when there is no
/// entry, the lookup fails, or the home field is empty or not absolute.
#[must_use]
pub fn passwd_home() -> Option<PathBuf> {
    let user = User::from_uid(Uid::current()).ok()??;
    user.dir.is_absolute().then_some(user.dir)
}

/// Points the process's stdout and stderr (file descriptors 1 and 2) at `file`, so later
/// writes to either, including the panic hook's and inherited by children spawned afterwards,
/// go there. Each is replaced atomically; writes already under way finish where they began.
///
/// # Errors
/// `dup2` fails for either stream. Stdout is moved first: if only stderr fails, stdout stays
/// moved.
pub fn redirect_stdout_stderr(file: &File) -> io::Result<()> {
    rustix::stdio::dup2_stdout(file)?;
    rustix::stdio::dup2_stderr(file)?;
    Ok(())
}

/// Makes this process the leader of a new session and of a new process group (`setsid`), with no
/// controlling terminal: a terminal closing or a group signal aimed at the parent's group no longer reaches it.
///
/// # Errors
/// `EPERM` when this process already leads a process group.
pub fn new_session() -> io::Result<()> {
    rustix::process::setsid()?;
    Ok(())
}

/// The machine's host name (`uname`'s node name, what `gethostname` returns and shells put in
/// `$HOSTNAME`); `None` when it is empty or not UTF-8.
#[must_use]
pub fn host_name() -> Option<String> {
    let name = rustix::system::uname().nodename().to_str().ok()?.to_owned();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::path::Path;
    use std::process::{Command, Stdio};

    #[test]
    fn lower_thread_priority_affects_only_this_thread() {
        use rustix::process::getpriority_process;
        let main_before = getpriority_process(None).unwrap();
        let in_thread = std::thread::spawn(|| {
            lower_thread_priority(10).unwrap();
            getpriority_process(None).unwrap()
        })
        .join()
        .unwrap();
        // Never raises the priority of a thread that already runs lower.
        assert_eq!(in_thread, main_before.max(10));
        assert_eq!(getpriority_process(None).unwrap(), main_before);
    }

    /// The `index`th field of `getent passwd <uid>`, empty or not, if `getent` is available and
    /// the entry has that field.
    fn getent_field(index: usize) -> Option<String> {
        let uid = Uid::current().as_raw().to_string();
        let out = Command::new("getent")
            .args(["passwd", &uid])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let line = String::from_utf8(out.stdout).ok()?;
        Some(line.trim_end().split(':').nth(index)?.to_owned())
    }

    /// The shell field (the last, seventh), if it is not empty.
    fn getent_shell() -> Option<String> {
        getent_field(6).filter(|shell| !shell.is_empty())
    }

    /// The home field (the sixth), empty included, so the test sees an empty home refused.
    fn getent_home() -> Option<String> {
        getent_field(5)
    }

    #[test]
    fn login_shell_matches_the_user_database() {
        let Some(expected) = getent_shell() else {
            // No getent or no entry (some containers): the lookup must then
            // not invent a shell either way, and must not panic.
            let _ = login_shell();
            return;
        };
        assert_eq!(login_shell(), Some(expected));
    }

    #[test]
    fn passwd_home_matches_the_user_database() {
        let Some(expected) = getent_home() else {
            // No getent or no entry: the lookup must not invent a home, and must not panic.
            let _ = passwd_home();
            return;
        };
        // An empty or relative database value is refused, so the lookup reports no home.
        let expected = Path::new(&expected)
            .is_absolute()
            .then(|| PathBuf::from(&expected));
        assert_eq!(passwd_home(), expected);
    }

    /// Set in the child run of [`both_streams_go_to_the_file`] to the file it redirects to.
    const CHILD: &str = "WITTY_PLATFORM_REDIRECT_CHILD";

    #[test]
    fn both_streams_go_to_the_file() {
        if let Some(path) = std::env::var_os(CHILD) {
            // The child: redirect, then write to each stream's descriptor (not through the
            // test harness's captured `println!`).
            let file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            redirect_stdout_stderr(&file).unwrap();
            io::stdout().write_all(b"to stdout\n").unwrap();
            io::stdout().flush().unwrap();
            io::stderr().write_all(b"to stderr\n").unwrap();
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.log");
        std::fs::write(&path, b"").unwrap();
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "unix::process::tests::both_streams_go_to_the_file",
                "--nocapture",
            ])
            .env(CHILD, &path)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        // Read first: a child that panics after the redirect leaves its message in the file.
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(out.status.success(), "child failed: {written:?} / {out:?}");
        assert!(written.contains("to stdout\n"), "{written:?} / {out:?}");
        assert!(written.contains("to stderr\n"), "{written:?} / {out:?}");
        let leaked = String::from_utf8_lossy(&out.stderr);
        assert!(!leaked.contains("to stderr"), "{leaked:?}");
    }

    #[test]
    fn host_name_matches_the_kernel() {
        let kernel = std::fs::read_to_string("/proc/sys/kernel/hostname")
            .map(|s| s.trim_end().to_owned())
            .ok()
            .filter(|s| !s.is_empty());
        assert_eq!(host_name(), kernel);
    }
}
