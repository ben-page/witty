//! The server process's stop: only a server is signalled, TERM first, then KILL.

use super::*;

/// A child process killed and reaped on drop, so a failing test leaves
/// nothing running. Its standard input stays open, so a `read` in its
/// script waits until it is signalled.
struct ChildGuard(std::process::Child);

impl ChildGuard {
    fn id(&self) -> u32 {
        self.0.id()
    }

    /// Waits for the process to end and returns the signal that ended it.
    fn ended_by(&mut self) -> Option<i32> {
        self.0.wait().expect("wait for the child").signal()
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `sh -c script` and waits for its first output line, so the
/// script's traps are set before the test signals it.
fn ready_child(script: &str) -> (ChildGuard, ServerProcess) {
    use std::io::BufRead;
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg(script)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn sh");
    let out = child.stdout.take().expect("stdout");
    let child = ChildGuard(child);
    let mut line = String::new();
    std::io::BufReader::new(out)
        .read_line(&mut line)
        .expect("ready line");
    assert_eq!(line.trim(), "ready");
    let proc = ServerProcess::open(child.id()).expect("pidfd");
    (child, proc)
}

/// `SIGTERM` and `SIGKILL` on Linux.
const SIGTERM: i32 = 15;
const SIGKILL: i32 = 9;

#[test]
fn stop_refuses_a_process_that_is_not_the_server() {
    let (_child, proc) = ready_child("echo ready; read x");
    assert!(matches!(
        stop_process(&proc, SERVER_NAME, Duration::from_millis(10)),
        Err(StopError::NotOurServer)
    ));
    assert!(!proc.pidfd.has_exited(), "a refused stop sends no signal");
}

#[test]
fn stop_sends_term_then_kill() {
    // Exits on SIGTERM.
    let (mut child, proc) = ready_child("echo ready; read x");
    let name = jetty_platform::process_name(child.id()).expect("name");
    stop_process(&proc, &name, Duration::from_secs(5)).expect("stopped by TERM");
    assert_eq!(child.ended_by(), Some(SIGTERM), "TERM alone stopped it");

    // Ignores SIGTERM: SIGKILL after the grace period.
    let (mut child, proc) = ready_child("trap '' TERM; echo ready; read x");
    let name = jetty_platform::process_name(child.id()).expect("name");
    stop_process(&proc, &name, Duration::from_millis(200)).expect("stopped by KILL");
    assert_eq!(
        child.ended_by(),
        Some(SIGKILL),
        "it outlived TERM and the grace period"
    );
    assert!(proc.pidfd.has_exited());
}
