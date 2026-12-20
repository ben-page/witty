pub mod agy;
pub mod claude;
pub mod codex;

use crate::case::Expect;
use crate::support::process;
use witty_core::{CommandOutcome, ForegroundProcess};

fn scenario(hooks: &str, expected_events: usize) -> Expect {
    // Start, three pairs of tool events (an interruption also finishes a
    // command), and stop. A case may add a subagent pair.
    assert_eq!(
        hooks.lines().count(),
        expected_events,
        "incomplete hook sequence"
    );
    Expect {
        hooks: hooks.lines().map(|line| line.as_bytes().to_vec()).collect(),
        title: Some("parity sample"),
        activity: vec![
            ("pwd".into(), CommandOutcome::Passed),
            (
                "ls /witty-example-nonexistent".into(),
                CommandOutcome::Failed { exit: Some(2) },
            ),
            ("sleep 600".into(), CommandOutcome::Interrupted),
        ],
        ..Expect::default()
    }
}

fn command(argv: &[&str]) -> ForegroundProcess {
    ForegroundProcess {
        argv: argv.iter().map(|s| (*s).to_owned()).collect(),
        ..process(42, argv[0])
    }
}

fn executable(path: &str) -> ForegroundProcess {
    ForegroundProcess {
        exe: Some(path.into()),
        ..command(&["alias"])
    }
}
