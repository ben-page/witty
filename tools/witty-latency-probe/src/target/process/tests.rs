//! Tests of the launch shared by every target: the socket checks, the children and their kills.

use super::super::test_support::sleeper;
use super::super::{Running, TargetError};
use rustix::process::{WaitId, WaitIdOptions, waitid};
use std::os::unix::process::ExitStatusExt;

use super::*;

#[test]
fn path_socket_listening_requires_listen_flag() {
    let table = "\
Num       RefCount Protocol Flags    Type St Inode Path
0000000000000000: 00000002 00000000 00010000 0001 01 4242 /t/run/witty/server.sock
0000000000000000: 00000002 00000000 00000000 0001 01 4243 /t/bound/only.sock
0000000000000000: 00000002 00000000 00010000 0001 01 4244 /run/user/1000/bus
";
    assert!(path_socket_listening(
        table,
        Path::new("/t/run/witty/server.sock")
    ));
    assert!(!path_socket_listening(
        table,
        Path::new("/t/bound/only.sock")
    ));
    assert!(!path_socket_listening(table, Path::new("/t/run/witty")));
}

#[test]
fn abstract_socket_listening_requires_listen_flag() {
    let header = "Num       RefCount Protocol Flags    Type St Inode Path\n";
    let table = |row: &str| format!("{header}{row}\n");
    let bound =
        table("0000000000000000: 00000002 00000000 00000000 0001 01 4242 @latency-probe-7-0");
    let listening =
        table("0000000000000000: 00000002 00000000 00010000 0001 01 4242 @latency-probe-7-0");
    let connected =
        table("0000000000000000: 00000002 00000000 00010000 0001 03 4242 @latency-probe-7-0");
    let longer =
        table("0000000000000000: 00000002 00000000 00010000 0001 01 4242 @latency-probe-7-01");
    assert!(!abstract_socket_listening(&bound, "latency-probe-7-0"));
    assert!(abstract_socket_listening(&listening, "latency-probe-7-0"));
    assert!(!abstract_socket_listening(&connected, "latency-probe-7-0"));
    assert!(!abstract_socket_listening(&longer, "latency-probe-7-0"));
}

#[test]
fn listening_abstract_socket_is_found() {
    let table = "\
Num       RefCount Protocol Flags    Type St Inode Path
0000000000000000: 00000002 00000000 00010000 0001 01 4242 @latency-probe-7-0
0000000000000000: 00000003 00000000 00000000 0001 03 4243
0000000000000000: 00000002 00000000 00010000 0001 01 4244 /run/user/1000/bus
";
    assert!(abstract_socket_listening(table, "latency-probe-7-0"));
    assert!(!abstract_socket_listening(table, "latency-probe-7"));
    assert!(!abstract_socket_listening(table, "run/user/1000/bus"));
}

/// A child running `program` with `args` that has exited but not been
/// reaped: blocks in `waitid` with `NOWAIT` until it exits, leaving it a
/// zombie for `check_alive` to find.
fn exited_with(program: &str, args: &[&str]) -> Child {
    let child = command(&CommandLine::new(program, args), &[])
        .spawn()
        .unwrap();
    wait_exited(&child);
    child
}

/// Blocks until `child` has exited, without reaping it.
fn wait_exited(child: &Child) {
    waitid(
        WaitId::Pid(Pid::from_child(child)),
        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
    )
    .unwrap();
}

/// A child (`/bin/true`) that has exited and not been reaped.
fn exited() -> Child {
    exited_with("/bin/true", &[])
}

#[test]
fn check_alive_names_the_child_that_exited() {
    let mut children = Children {
        list: vec![("live".into(), sleeper()), ("done".into(), exited())],
    };
    let err = children.check_alive().unwrap_err();
    assert!(
        matches!(&err, TargetError::Exited { name, status } if name == "done" && status.success()),
        "{err:?}"
    );
}

#[test]
fn check_alive_leaves_an_exited_child_unreaped() {
    let child = exited();
    let pid = Pid::from_child(&child);
    let mut children = Children {
        list: vec![("done".into(), child)],
    };
    assert!(matches!(
        children.check_alive(),
        Err(TargetError::Exited { .. })
    ));
    // Still our unreaped zombie: its pid cannot have been reused.
    let still = waitid(
        WaitId::Pid(pid),
        WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
    );
    assert!(matches!(still, Ok(Some(_))), "{still:?}");
    drop(children);
    let gone = waitid(
        WaitId::Pid(pid),
        WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
    );
    assert_eq!(gone.unwrap_err(), rustix::io::Errno::CHILD);
}

#[test]
fn exited_status_keeps_the_code_and_the_signal() {
    let status_of = |script: &str| {
        let mut children = Children {
            list: vec![("done".into(), exited_with("/bin/sh", &["-c", script]))],
        };
        match children.check_alive() {
            Err(TargetError::Exited { status, .. }) => status,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(status_of("exit 3").code(), Some(3));
    assert_eq!(status_of("kill -9 $$").signal(), Some(9));
}

#[test]
fn wait_for_socket_asks_the_children_before_the_table() {
    let mut dead = Children {
        list: vec![("done".into(), exited())],
    };
    let err = dead.wait_for_socket("srv", |_| true).unwrap_err();
    assert!(matches!(err, TargetError::Exited { .. }), "{err:?}");
    let mut none = Children::default();
    none.wait_for_socket("srv", |_| true).unwrap();
}

#[test]
fn start_sends_stderr_to_the_log_with_the_env_added() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("child.log");
    let line = CommandLine::new(
        "sh",
        &[
            "-c",
            r#"printf "%s %s" "$PROBE_TEST_VAR" "${CARGO_MANIFEST_DIR:+inherited}" >&2"#,
        ],
    );
    let env = [(OsString::from("PROBE_TEST_VAR"), OsString::from("set"))];
    let mut children = Children::default();
    children.start("srv", &line, &env, Some(&log)).unwrap();
    wait_exited(&children.list[0].1);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "set inherited");
}

#[test]
fn start_names_the_child_and_program_that_failed() {
    let mut children = Children::default();
    let line = CommandLine::new("/nonexistent/x", &[]);
    let err = children.start("srv", &line, &[], None).unwrap_err();
    assert!(
        matches!(&err, TargetError::Spawn { name, program, .. }
            if name == "srv" && program == "/nonexistent/x"),
        "{err:?}"
    );
    assert!(children.list.is_empty());
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("missing").join("child.log");
    let line = CommandLine::new("/bin/true", &[]);
    let err = children.start("srv", &line, &[], Some(&log)).unwrap_err();
    assert!(
        matches!(&err, TargetError::Io { context, .. } if *context == "creating a child's log"),
        "{err:?}"
    );
    assert!(children.list.is_empty());
}

#[test]
fn running_drop_kills_and_reaps_children() {
    let (a, b) = (sleeper(), sleeper());
    let pids = [a.id(), b.id()];
    let mut running = Running {
        children: Children {
            list: vec![("a".into(), a), ("b".into(), b)],
        },
        trace: None,
    };
    running.check_alive().unwrap();
    drop(running);
    for pid in pids {
        assert!(!Path::new(&format!("/proc/{pid}")).exists(), "{pid}");
    }
}

#[test]
fn children_are_killed_last_started_first() {
    let mut children = Children {
        list: vec![
            ("server".to_owned(), sleeper()),
            ("client".to_owned(), sleeper()),
        ],
    };
    let mut killed = Vec::new();
    children.kill_each(|name, child| {
        killed.push(name.to_owned());
        kill_and_reap(name, child);
    });
    assert_eq!(killed, ["client", "server"]);
    assert!(children.list.is_empty());

    children.kill_each(|name, _| killed.push(name.to_owned()));
    assert_eq!(killed, ["client", "server"]);
}

#[test]
fn a_group_kill_takes_the_grandchildren_too() {
    use std::io::{BufRead, BufReader};

    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::process::{PidfdFlags, pidfd_open};

    let child = command(
        &CommandLine::new("sh", &["-c", "sleep 30 & echo $!; wait"]),
        &[],
    )
    .stdout(Stdio::piped())
    .spawn()
    .unwrap();
    // Owned by `Children` at once: a panic below still kills the group.
    let mut children = Children {
        list: vec![("sh".to_owned(), child)],
    };
    let stdout = children.list[0].1.stdout.take().unwrap();
    // The sleep holds the pipe open too: read one line, never to EOF.
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line).unwrap();
    let pid = Pid::from_raw(line.trim().parse().unwrap()).unwrap();
    let pidfd = pidfd_open(pid, PidfdFlags::empty()).unwrap();

    let mut fds = [PollFd::new(&pidfd, PollFlags::IN)];
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(poll(&mut fds, Some(&now)).unwrap(), 0, "alive before");

    children.kill_all();

    let bound = Timespec {
        tv_sec: 5,
        tv_nsec: 0,
    };
    assert_eq!(poll(&mut fds, Some(&bound)).unwrap(), 1, "exited after");
    assert!(fds[0].revents().contains(PollFlags::IN));
}

#[test]
fn a_child_dies_with_the_thread_that_started_it() {
    // The death signal follows the spawning thread: once it ends, the child is killed.
    let mut child = thread::spawn(sleeper).join().unwrap();
    let status = child.wait().unwrap();
    assert_eq!(status.signal(), Some(9), "{status:?}");
}
