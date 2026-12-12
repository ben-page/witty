//! What every target's launch shares: the command line, the children it starts and the `/proc/net/unix`
//! checks that tell a server is listening.
//!
//! Each child gets its own process group, so a Ctrl-C in the probe's terminal
//! reaches only the probe, which then stops typing before the targets go
//! away. [`Children`] kills each child's whole process group on drop, which
//! also catches processes a `--cmd` shell forked.

use std::ffi::OsString;
use std::fs::File;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};

use super::TargetError;

/// How long to wait for a server to start listening.
const READY_TIMEOUT: Duration = Duration::from_secs(5);
/// How often to look for the server's socket while waiting.
const READY_POLL: Duration = Duration::from_millis(10);

/// A program and its arguments, ready to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandLine {
    /// The program to run.
    pub program: OsString,
    /// Its arguments.
    pub args: Vec<OsString>,
}

impl CommandLine {
    pub(super) fn new(program: impl Into<OsString>, args: &[&str]) -> Self {
        Self {
            program: program.into(),
            args: args.iter().map(OsString::from).collect(),
        }
    }
}

/// True if the `/proc/net/unix` table lists abstract socket `name`.
///
/// `interprocess` maps a namespaced name to the Linux abstract namespace
/// unchanged; the table shows it as `@name` in the last (path) column.
pub(super) fn socket_listed(table: &str, name: &str) -> bool {
    table.lines().skip(1).any(|line| {
        line.split_whitespace()
            .nth(7)
            .and_then(|path| path.strip_prefix('@'))
            == Some(name)
    })
}

/// True if the `/proc/net/unix` table lists a socket bound at `path` that is
/// listening: its flags (4th column) carry `__SO_ACCEPTCON` (`00010000`, set
/// by `listen()`) and its state (6th) is unconnected (`01`). A socket that is
/// only bound has flags `00000000`.
pub(super) fn path_socket_listening(table: &str, path: &Path) -> bool {
    table.lines().skip(1).any(|line| {
        let cols: Vec<&str> = line.split_whitespace().collect();
        cols.get(3) == Some(&"00010000")
            && cols.get(5) == Some(&"01")
            && cols.get(7).map(Path::new) == Some(path)
    })
}

/// The [`Command`] for `line` with `env` set on top of the inherited
/// environment: no stdin, stdout discarded (stderr kept for diagnostics), in
/// a new process group.
pub(super) fn command(line: &CommandLine, env: &[(OsString, OsString)]) -> Command {
    let mut cmd = Command::new(&line.program);
    cmd.envs(env.iter().map(|(k, v)| (k, v)))
        .args(&line.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .process_group(0);
    cmd
}

/// The children of one launch, in start order; each leads its process group.
/// Dropping them kills and reaps every one, last started first (a client
/// before its server), with each child's whole process group.
#[derive(Default)]
pub(super) struct Children {
    /// `(name, child)` in start order.
    list: Vec<(String, Child)>,
}

impl Children {
    /// Starts `line` as one more child named `name`, with `env` added and
    /// its stderr written to `log` if given (else inherited).
    pub(super) fn start(
        &mut self,
        name: &str,
        line: &CommandLine,
        env: &[(OsString, OsString)],
        log: Option<&Path>,
    ) -> Result<(), TargetError> {
        let mut cmd = command(line, env);
        if let Some(log) = log {
            cmd.stderr(File::create(log).map_err(TargetError::io("creating a child's log"))?);
        }
        let child = cmd.spawn().map_err(|source| TargetError::Spawn {
            name: name.to_owned(),
            program: line.program.to_string_lossy().into_owned(),
            source,
        })?;
        self.list.push((name.to_owned(), child));
        Ok(())
    }

    /// Waits until `listening` accepts the `/proc/net/unix` table, failing if
    /// a child exits or [`READY_TIMEOUT`] passes; `server` names the server
    /// in the error.
    pub(super) fn wait_for_socket(
        &mut self,
        server: &str,
        listening: impl Fn(&str) -> bool,
    ) -> Result<(), TargetError> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            self.check_alive()?;
            let table = std::fs::read_to_string("/proc/net/unix")
                .map_err(TargetError::io("reading /proc/net/unix"))?;
            if listening(&table) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(TargetError::NotListening {
                    server: server.to_owned(),
                    within: READY_TIMEOUT,
                });
            }
            thread::sleep(READY_POLL);
        }
    }

    /// Checks that no child has exited (a dead target means typed keys would
    /// go to some other window).
    ///
    /// # Errors
    /// [`TargetError::Exited`] naming the child and its exit status, or
    /// [`TargetError::Io`] if querying a child failed.
    pub(super) fn check_alive(&mut self) -> Result<(), TargetError> {
        for (name, child) in &mut self.list {
            let status = child
                .try_wait()
                .map_err(TargetError::io("querying a child process"))?;
            if let Some(status) = status {
                return Err(TargetError::Exited {
                    name: name.clone(),
                    status,
                });
            }
        }
        Ok(())
    }

    /// Kills and reaps every child, last started first. Does it once: a
    /// second call, and the drop after it, find no children.
    pub(super) fn kill_all(&mut self) {
        for (_, mut child) in self.list.drain(..).rev() {
            // The child leads its own group (`process_group(0)`), so its pid
            // is the group id. The kernel doesn't reuse a pid while it is
            // still some group's id, so this can't hit an unrelated group
            // unless the whole group is gone. An error means the group is
            // gone; then fall back to the child alone. Nothing to report
            // from either.
            let group = Pid::from_child(&child);
            if kill_process_group(group, Signal::KILL).is_err() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
    }
}

impl Drop for Children {
    fn drop(&mut self) {
        self.kill_all();
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::process::Child;

    use super::super::test_support::sleeper;
    use super::super::{Running, TargetError};
    use super::*;

    #[test]
    fn path_socket_listening_requires_listen_flag() {
        let table = "\
Num       RefCount Protocol Flags    Type St Inode Path
0000000000000000: 00000002 00000000 00010000 0001 01 4242 /t/run/jetty/server.sock
0000000000000000: 00000002 00000000 00000000 0001 01 4243 /t/bound/only.sock
0000000000000000: 00000002 00000000 00010000 0001 01 4244 /run/user/1000/bus
";
        assert!(path_socket_listening(
            table,
            Path::new("/t/run/jetty/server.sock")
        ));
        assert!(!path_socket_listening(
            table,
            Path::new("/t/bound/only.sock")
        ));
        assert!(!path_socket_listening(table, Path::new("/t/run/jetty")));
    }

    #[test]
    fn listening_abstract_socket_is_found() {
        let table = "\
Num       RefCount Protocol Flags    Type St Inode Path
0000000000000000: 00000002 00000000 00010000 0001 01 4242 @latency-probe-7-0
0000000000000000: 00000003 00000000 00000000 0001 03 4243
0000000000000000: 00000002 00000000 00010000 0001 01 4244 /run/user/1000/bus
";
        assert!(socket_listed(table, "latency-probe-7-0"));
        assert!(!socket_listed(table, "latency-probe-7"));
        assert!(!socket_listed(table, "run/user/1000/bus"));
    }

    /// A child that has exited and been reaped: `try_wait` returns its status.
    fn reaped() -> Child {
        let mut child = command(
            &CommandLine {
                program: "/bin/true".into(),
                args: Vec::new(),
            },
            &[],
        )
        .spawn()
        .unwrap();
        child.wait().unwrap();
        child
    }

    #[test]
    fn check_alive_names_the_child_that_exited() {
        let mut children = Children {
            list: vec![("live".into(), sleeper()), ("done".into(), reaped())],
        };
        let err = children.check_alive().unwrap_err();
        assert!(
            matches!(&err, TargetError::Exited { name, status } if name == "done" && status.success()),
            "{err:?}"
        );
    }

    #[test]
    fn wait_for_socket_asks_the_children_before_the_table() {
        let mut dead = Children {
            list: vec![("done".into(), reaped())],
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
                r#"printf "%s %s" "$PROBE_TEST_VAR" "${PATH:+path}" >&2"#,
            ],
        );
        let env = [(OsString::from("PROBE_TEST_VAR"), OsString::from("set"))];
        let mut children = Children::default();
        children.start("srv", &line, &env, Some(&log)).unwrap();
        children.list[0].1.wait().unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "set path");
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
            trace_copy: None,
            sample_log: None,
            private_root: None,
        };
        running.check_alive().unwrap();
        drop(running);
        for pid in pids {
            assert!(!Path::new(&format!("/proc/{pid}")).exists(), "{pid}");
        }
    }
}
