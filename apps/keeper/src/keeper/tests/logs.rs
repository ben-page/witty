//! The per-terminal log level. The check installs a process-wide subscriber, and it runs alone, in a child process
//! with one test thread: `tracing::subscriber::set_global_default` builds its `Dispatch` (`Dispatch::new`, which
//! rebuilds every callsite's interest) before it stores the global, and a callsite another test thread registers in
//! that window computes its interest against no subscriber and caches `never` for good. In this binary other
//! tests restart servers, so the "restarted the server" line could be lost. With one thread, nothing else registers
//! a callsite.

use super::*;

/// What a subscriber at `info`, as the keeper's default level, writes.
#[derive(Clone, Default)]
struct LogBuf(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for LogBuf {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("log").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A long-lived keeper's log rotates only at its start, so what happens per terminal (held, closed, handed
/// over) is logged at `debug`, not at the default `info`. It runs the check in a child process, alone (see the
/// module's doc).
#[test]
fn per_terminal_lines_are_not_logged_at_info() {
    let exe = std::env::current_exe().expect("the test binary");
    let list = std::process::Command::new(&exe)
        .args(["--list", "--ignored"])
        .output()
        .expect("list the tests");
    let list = String::from_utf8_lossy(&list.stdout);
    let name = list
        .lines()
        .filter_map(|l| l.strip_suffix(": test"))
        .find(|n| n.ends_with("per_terminal_log_lines_alone"))
        .unwrap_or_else(|| panic!("the child test is not listed:\n{list}"));
    let out = std::process::Command::new(&exe)
        .args([
            name,
            "--exact",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .env("JETTY_TEST_LOG_ALONE", "1")
        .output()
        .expect("run the child test");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && stdout.contains("log levels: checked"),
        "the child test did not pass ({}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
        out.status
    );
}

/// The check itself: run by [`per_terminal_lines_are_not_logged_at_info`] with `JETTY_TEST_LOG_ALONE` set.
#[test]
#[ignore = "run alone by per_terminal_lines_are_not_logged_at_info"]
fn per_terminal_log_lines_alone() {
    if std::env::var_os("JETTY_TEST_LOG_ALONE").is_none() {
        return;
    }
    let buf = LogBuf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    // The process-wide default, which no other test sets: a thread's own default can miss events whose callsite
    // another test's thread has already found disabled.
    tracing::subscriber::set_global_default(subscriber).expect("the only global subscriber");
    {
        let mut rig = Rig::new();
        let (server, _starter) = rig.start_server(1);
        let (accepted, s) = rig.hello(2, Role::Server, server);
        assert!(accepted);
        let mut programs = Vec::new();
        for n in 1..=2 {
            let (program, fds) = Program::new();
            programs.push(program);
            let register = ToKeeper::Register {
                terminal: TerminalId(n),
                pid: 500,
            };
            assert_eq!(rig.msg(&s, register, fds), Flow::Go);
        }
        let close = ToKeeper::Close {
            terminal: TerminalId(1),
        };
        assert_eq!(rig.msg(&s, close, vec![]), Flow::Go);
        assert_eq!(rig.exit(server, Some(2), ChildExit::Signal(9)), Flow::Go);
        let restarted = rig.procs.spawned()[1].0;
        let (accepted, s) = rig.hello(3, Role::Server, restarted);
        assert!(accepted);
        assert_eq!(rig.msg(&s, ToKeeper::TakeOrphans, vec![]), Flow::Go);
    }
    let log = String::from_utf8(buf.0.lock().expect("log").clone()).expect("utf-8");
    for line in [
        "holding a terminal",
        "closed a terminal",
        "handed over a terminal",
    ] {
        assert!(!log.contains(line), "{line:?} at info:\n{log}");
    }
    assert!(
        log.contains("restarted the server"),
        "the log is not captured:\n{log}"
    );
    println!("log levels: checked");
}
