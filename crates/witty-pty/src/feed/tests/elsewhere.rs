use super::*;
use Answer::{End as Eof, Output, TimedOut};

const SH: (Front, bool) = (
    Front {
        pid: 10,
        shell: true,
    },
    false,
);
const SSH: (Front, bool) = (
    Front {
        pid: 20,
        shell: false,
    },
    true,
);
const VI: (Front, bool) = (
    Front {
        pid: 30,
        shell: false,
    },
    false,
);

fn at(ms: u64, program: (Front, bool), answer: Answer) -> Step {
    Step {
        program: Some(program),
        ..step(ms, answer)
    }
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn play(steps: Vec<Step>, flags: &[bool]) -> Script {
    let f = fixture();
    let mut src = f.waits(steps);
    assert!(matches!(f.run(&mut src), End::Eof));
    src.state.with(|s| {
        for (row, flag) in (0..).zip(flags) {
            let pos = s.position_at_line(row, 0).expect("live row");
            assert_eq!(s.elsewhere_at(pos), Ok(*flag), "row {row}");
        }
    });
    src
}

#[test]
fn output_read_while_ssh_is_in_front_is_elsewhere() {
    play(
        vec![
            at(0, SH, Output(b"$ \r\n")),
            at(2, SSH, Output(b"far")),
            step(3, Eof),
        ],
        &[false, true],
    );
}

#[test]
fn what_the_program_left_unread_is_elsewhere_too() {
    // NUL padding keeps each 4 KiB read on its own row.
    let mut chunks = vec![vec![0; 4096]; 3];
    for chunk in &mut chunks {
        chunk[..5].copy_from_slice(b"far\r\n");
    }
    chunks.push(b"$ \r\n".to_vec());
    let src = play(
        vec![
            at(0, SSH, Output(b"first\r\n")),
            at(1, SH, Answer::Chunks(chunks)),
            at(2, SH, Output(b"local")),
            step(3, Eof),
        ],
        &[true, true, true, true, true, false],
    );
    assert_eq!(src.reads, 7);
}

#[test]
fn a_look_finds_ssh_before_it_prints() {
    let src = play(
        vec![
            at(0, SH, Output(b"$ \r\n")),
            at(20, SSH, TimedOut),
            at(21, SH, Output(b"far")),
            step(22, Eof),
        ],
        &[false, true],
    );
    assert_eq!(src.timeouts[..3], [None, Some(ms(20)), None]);
}

#[test]
fn a_name_read_before_exec_is_read_again() {
    let before = (SSH.0, false);
    let src = play(
        vec![
            at(0, before, Output(b"a\r\n")),
            at(5, SSH, Output(b"b\r\n")),
            at(15, SSH, Output(b"c\r\n")),
            at(30, before, Output(b"d\r\n")),
            at(50, before, Output(b"e")),
            step(51, Eof),
        ],
        &[false, false, true, true, true],
    );
    assert_eq!(src.names, 2);
}

#[test]
fn a_look_leaves_a_held_update_alone() {
    let src = play(
        vec![
            at(0, SH, Output(BEGIN)),
            at(20, SH, TimedOut),
            at(200, SH, TimedOut),
            step(1000, TimedOut),
            step(1001, Eof),
        ],
        &[],
    );
    assert_eq!(
        src.timeouts,
        [None, Some(ms(20)), Some(ms(180)), Some(ms(800)), None]
    );
    assert_eq!(src.signals, [0, 1, 1, 1, 2]);
    for last in [980, 990] {
        let mut steps = vec![
            step(0, Output(BEGIN)),
            at(last, SH, Output(b"held")),
            at(1000, SH, TimedOut),
        ];
        if last == 990 {
            steps.push(at(1010, SH, TimedOut));
        }
        steps.push(step(1011, Eof));
        let src = play(steps, &[]);
        assert_eq!(src.timeouts[2], Some(ms(1000 - last)));
        assert_eq!(src.signals[3], 3);
        assert_eq!(src.timeouts.last(), Some(&Some(ms(180))));
        assert_eq!(src.names, 2);
    }
}

#[test]
fn a_program_long_in_front_costs_no_looks() {
    let src = play(
        vec![
            at(0, VI, Output(b"vi")),
            at(20, VI, TimedOut),
            at(200, VI, TimedOut),
            at(300, VI, Output(b"vi")),
            at(301, SH, Output(b"$ ")),
            at(321, SH, TimedOut),
            at(501, SH, TimedOut),
            step(502, Output(b"?")),
            step(503, Eof),
        ],
        &[],
    );
    assert_eq!(
        src.timeouts,
        [
            None,
            Some(ms(20)),
            Some(ms(180)),
            None,
            None,
            Some(ms(20)),
            Some(ms(180)),
            None,
            None
        ]
    );
    assert_eq!(src.names, 7);
}

#[test]
fn raced_readiness_does_not_consume_the_last_remote_batch() {
    play(
        vec![
            at(0, SSH, Output(b"a\r\n")),
            at(1, SH, Answer::Spurious),
            at(2, SH, Output(b"tail\r\n")),
            at(3, SH, Output(b"local")),
            step(4, Eof),
        ],
        &[true, true, false],
    );
}

/// Park the running reader at a scripted wait. Copy the screen while it is parked, as a server upgrade
/// does. On abort the old reader processes the remaining steps itself.
fn paused_screen(old: &Fixture, mut steps: Vec<Step>, on_resume: Vec<Step>) -> Vec<u8> {
    let gate = Gate::new(false);
    let (waiting, entered) = unbounded();
    let (wake, woken) = unbounded();
    steps.push(step(30, Answer::AwaitPause(waiting, woken)));
    steps.extend(on_resume);
    steps.push(step(40, Eof));
    let mut src = old.waits(steps);
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| old.feeder.run(&mut src, &gate));
        entered.recv_timeout(PATIENCE).expect("the idle reader");
        assert!(gate.pause(PAUSE_WAIT, || wake.send(()).unwrap()));
        let screen = old.feeder.state.with(|s| s.state_as_vt());
        gate.resume();
        assert!(matches!(reader.join().unwrap(), End::Eof));
        screen
    })
}

fn adopt(screen: &[u8]) -> Fixture {
    let mut new = fixture();
    new.feeder.state = SharedTerm::new(TermState::from_vt(
        80,
        24,
        witty_term::ports::EmulatorSettings {
            scrollback: 100,
            kitty_keyboard: false,
            ..witty_term::ports::EmulatorSettings::default()
        },
        screen,
        Instant::now(),
    ));
    new
}

// The job wrote its last line and exited while paused. Only the shell is visible by the next read.
// A raced readiness must not spend the pending verdict.
fn queued() -> Vec<Step> {
    vec![
        at(31, SH, Answer::Spurious),
        at(32, SH, Output(b"/etc/hosts\r\n")),
        at(33, SH, Output(b"/etc/passwd\r\n")),
    ]
}

fn read_queued(new: &Fixture) {
    let mut steps = queued();
    steps.push(step(40, Eof));
    assert!(matches!(new.run(&mut new.waits(steps)), End::Eof));
}

fn flags(f: &Fixture) -> [bool; 3] {
    f.feeder
        .state
        .with(|s| [0, 1, 2].map(|row| s.elsewhere_at(s.position_at_line(row, 0).unwrap()).unwrap()))
}

#[test]
fn handoff_protects_only_the_first_nonempty_batch_after_a_remote_job() {
    for job in [VI, SSH] {
        let screen = paused_screen(
            &fixture(),
            vec![at(0, job, Output(b"/etc/group\r\n"))],
            vec![],
        );
        let new = adopt(&screen);
        read_queued(&new);
        assert_eq!(flags(&new), [job.1, job.1, false]);
    }
}

#[test]
fn handoff_keeps_an_idle_observation_through_another_upgrade_before_output() {
    let screen = paused_screen(
        &fixture(),
        vec![at(0, SH, Output(b"$\r\n")), at(20, SSH, TimedOut)],
        vec![],
    );
    let again = paused_screen(&adopt(&screen), vec![at(1, SH, Answer::Spurious)], vec![]);
    let new = adopt(&again);
    read_queued(&new);
    assert_eq!(flags(&new), [false, true, false]);
}

#[test]
fn handoff_abort_keeps_the_verdict_with_the_old_reader() {
    let old = fixture();
    let screen = paused_screen(&old, vec![at(0, SSH, Output(b"/etc/group\r\n"))], queued());
    assert_eq!(flags(&old), [true, true, false]);
    // Taking a snapshot did not move the pending verdict out of the old reader.
    let new = adopt(&screen);
    read_queued(&new);
    assert_eq!(flags(&new), flags(&old));
}
