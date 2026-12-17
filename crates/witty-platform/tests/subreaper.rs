//! Tests that change the whole test process: the subreaper flag and the session belong to the process, so they
//! live in this binary of their own. A subreaper reaps every orphan below it, so no other test here spawns (`reap_any` would take its child).
#![cfg(target_os = "linux")]

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use witty_platform::{ChildExit, become_subreaper, new_session, reap_any};
use rustix::io::Errno;
use rustix::process::{getpgrp, getpid, getsid};

#[test]
fn an_orphaned_grandchild_is_reaped_by_us() -> anyhow::Result<()> {
    become_subreaper()?;
    // The shell starts a background `sleep`, prints its pid and exits: the `sleep` is orphaned, and as a
    // subreaper we become its parent. `output` waits for (reaps) the shell itself.
    let out = Command::new("sh")
        .args(["-c", "sleep 0.2 >/dev/null 2>&1 & echo $!; exit 0"])
        .stdin(Stdio::null())
        .output()?;
    assert!(out.status.success(), "{out:?}");
    let sleep_pid: u32 = String::from_utf8(out.stdout)?.trim().parse()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some((pid, exit)) = reap_any()?
            && pid == sleep_pid
        {
            assert_eq!(exit, ChildExit::Code(0));
            // No child is left (ECHILD): that is `None`, not an error.
            assert_eq!(reap_any()?, None);
            return Ok(());
        }
        assert!(
            Instant::now() < deadline,
            "the orphaned sleep ({sleep_pid}) was never reaped here"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn new_session_makes_us_a_session_leader() {
    let pid = getpid();
    if getpgrp() == pid {
        // A process group leader may not start a session (the runner made us one).
        let err = new_session().unwrap_err();
        assert_eq!(err.raw_os_error(), Some(Errno::PERM.raw_os_error()));
    } else {
        new_session().unwrap();
        assert_eq!(getsid(None).unwrap(), pid);
    }
}
