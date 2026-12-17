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
