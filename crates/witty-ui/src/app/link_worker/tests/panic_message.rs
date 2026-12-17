//! How a panic's message reads in a job's answer: cut at a character, and its first line only.

use super::launch::a_launch;
use super::panics::panicked;
use super::*;

/// What a launch whose opener panics with `message` is answered with (inline).
fn launch_panic_answer(message: String) -> Option<Reply> {
    let mut worker = LinkWorker::inline(FakeFiles::with(&[]), Arc::new(FakeDesktop::default()));
    worker.send(Job::Launch {
        open: WindowOpener(Arc::new(move |_: WindowLaunch| -> io::Result<()> {
            panic!("{message}")
        })),
        launch: a_launch(),
    });
    worker.try_recv()
}

pub(super) fn launch_failed(error: String) -> Reply {
    Reply::Launched {
        shows: a_launch().target,
        result: Err(error),
    }
}

#[test]
fn a_long_panic_message_is_cut_at_a_character() {
    // 2-byte characters: a cut by bytes past the 120th would split one.
    let long = "é".repeat(200);
    assert_eq!(
        launch_panic_answer(long),
        Some(launch_failed(format!(
            "an internal error stopped it ({}…)",
            "é".repeat(120)
        )))
    );
    let fits = "é".repeat(120);
    assert_eq!(
        launch_panic_answer(fits.clone()),
        Some(launch_failed(panicked(&fits))),
        "120 characters fit uncut"
    );
}

#[test]
fn a_panic_message_of_several_lines_keeps_its_first() {
    assert_eq!(
        launch_panic_answer("assertion `left == right` failed\n  left: 1\n right: 2".into()),
        Some(launch_failed(
            "an internal error stopped it (assertion `left == right` failed…)".into()
        ))
    );
}
