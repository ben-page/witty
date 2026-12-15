//! The per-terminal log level.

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
/// over) is logged at `debug`, not at the default `info`. Other tests' lines may reach the log too: at `info`,
/// none of them is a per-terminal line either.
#[test]
fn per_terminal_lines_are_not_logged_at_info() {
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
}
