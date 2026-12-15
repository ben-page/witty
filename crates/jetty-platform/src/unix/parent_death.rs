//! A child that dies with its parent (Linux): `PR_SET_PDEATHSIG` set in the child between `fork` and `exec`.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;

use rustix::io::Errno;
use rustix::process::{Signal, getpid, getppid, set_parent_process_death_signal};

/// Makes the child `cmd` starts receive `SIGKILL` when its parent ends, so a crash or a kill of the parent
/// orphans nothing.
///
/// The parent's pid is read when this function is called, so call it in the process that will spawn: a `Command`
/// prepared before a fork and spawned after it fails with `ESRCH`.
///
/// The hook runs in the child before `exec`. If the parent has already ended by then, the spawn fails (`ESRCH`)
/// rather than leaving an orphan, because the kernel only signals a parent that dies after the setting.
///
/// Limits:
/// - The parent is the *thread* that spawns, not the process: the signal comes when that thread ends. Spawn from
///   a thread that outlives the child (the main thread, or one that lives as long as the process).
/// - Only this child is covered; its own children are not.
/// - The kernel clears the setting when the child execs a set-user-ID or set-group-ID binary.
#[allow(unsafe_code)]
pub fn die_with_parent(cmd: &mut Command) -> &mut Command {
    let parent = getpid();
    // SAFETY: the hook runs between `fork` and `exec` in a possibly multi-threaded program, so it may only call
    // async-signal-safe functions. It makes two system calls (`prctl` and `getppid`), allocates nothing and
    // takes no lock; the `io::Error`s it returns hold only an OS error code.
    unsafe {
        cmd.pre_exec(move || {
            set_parent_process_death_signal(Some(Signal::KILL))?;
            // The parent may have died before the setting took hold: its death then signalled no one.
            if getppid() != Some(parent) {
                return Err(io::Error::from(Errno::SRCH));
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read};
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;
    use std::time::Duration;

    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::process::{Pid, PidfdFlags, pidfd_open, pidfd_send_signal};

    use super::*;

    /// Set in the child run of [`a_child_dies_with_the_process_that_started_it`].
    const CHILD: &str = "JETTY_PLATFORM_PARENT_DEATH_CHILD";

    #[test]
    fn a_child_dies_with_the_thread_that_started_it() {
        let mut child = std::thread::spawn(|| {
            let mut cmd = Command::new("sleep");
            cmd.arg("30");
            die_with_parent(&mut cmd).spawn().unwrap()
        })
        .join()
        .unwrap();
        let status = child.wait().unwrap();
        assert_eq!(status.signal(), Some(9), "{status:?}");
    }

    #[test]
    fn a_child_dies_with_the_process_that_started_it() {
        if std::env::var_os(CHILD).is_some() {
            // The child run: start a sleep tied to this thread, report its pid, then wait to be killed.
            let mut cmd = Command::new("sleep");
            cmd.arg("30");
            let mut sleep = die_with_parent(&mut cmd).spawn().unwrap();
            println!("pid={}", sleep.id());
            let mut hold = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut hold);
            // Only reached if stdin closed without a kill: leave nothing behind.
            let _ = sleep.kill();
            let _ = sleep.wait();
            return;
        }
        let mut run = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "unix::parent_death::tests::a_child_dies_with_the_process_that_started_it",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // A reader thread finds the pid, so a run that never prints it fails the test instead of hanging it.
        // The pid may follow libtest's unfinished "test ... " text on the same line.
        let out = run.stdout.take().unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if let Some((_, rest)) = line.split_once("pid=") {
                    let _ = sender.send(rest.trim().parse::<i32>());
                    break;
                }
            }
        });
        let pid = receiver
            .recv_timeout(Duration::from_secs(30))
            .ok()
            .and_then(Result::ok);
        let Some(pid) = pid else {
            let _ = run.kill();
            let _ = run.wait();
            let _ = reader.join();
            panic!("the child run reported no pid");
        };
        let pidfd = pidfd_open(Pid::from_raw(pid).unwrap(), PidfdFlags::empty()).unwrap();
        let alive = {
            let mut fds = [PollFd::new(&pidfd, PollFlags::IN)];
            poll(
                &mut fds,
                Some(&Timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                }),
            )
            .unwrap()
                == 0
        };
        run.kill().unwrap();
        run.wait().unwrap();
        reader.join().unwrap();
        let gone = {
            let mut fds = [PollFd::new(&pidfd, PollFlags::IN)];
            let timeout = Timespec {
                tv_sec: 5,
                tv_nsec: 0,
            };
            poll(&mut fds, Some(&timeout)).unwrap() == 1
        };
        if !gone {
            let _ = pidfd_send_signal(&pidfd, Signal::KILL);
        }
        assert!(alive, "the sleep was not running before the kill");
        assert!(gone, "the sleep outlived the process that started it");
    }
}
