//! Which polls read the front program: `Look`, with no router.

use super::*;

fn at(ms: u64) -> Instant {
    RouterHarness::at(ms).at
}

fn program(pid: u32) -> Front {
    Front { pid, shell: false }
}

const READ: Step = Step {
    left: false,
    read: true,
};
const NOTHING: Step = Step {
    left: false,
    read: false,
};

#[test]
fn a_shell_at_its_prompt_is_not_read() {
    let mut look = Look::default();
    let shell = Some(Front {
        pid: 7,
        shell: true,
    });
    assert_eq!(look.poll(shell, START_WINDOW, at(0)), NOTHING);
    assert_eq!(look.poll(shell, START_WINDOW, at(500)), NOTHING);
    assert_eq!(look.poll(None, START_WINDOW, at(1000)), NOTHING);
    assert_eq!(look.found_pid(), None);
}

#[test]
fn a_program_is_read_until_the_window_ends() {
    let mut look = Look::default();
    for ms in [0, 500, 1000] {
        assert_eq!(
            look.poll(Some(program(8)), START_WINDOW, at(ms)),
            READ,
            "{ms} ms"
        );
    }
    for ms in [1001, 1500, 60_000] {
        assert_eq!(
            look.poll(Some(program(8)), START_WINDOW, at(ms)),
            NOTHING,
            "{ms} ms"
        );
    }
}

#[test]
fn a_found_program_is_not_read_again() {
    let mut look = Look::default();
    assert_eq!(look.poll(Some(program(8)), START_WINDOW, at(0)), READ);
    look.found();
    assert_eq!(look.found_pid(), Some(8));
    assert_eq!(look.poll(Some(program(8)), START_WINDOW, at(500)), NOTHING);
    assert_eq!(look.found_pid(), Some(8));
}

#[test]
fn a_change_in_front_ends_the_find_and_starts_afresh() {
    let shell = Some(Front {
        pid: 8,
        shell: true,
    });
    for (what, next, read) in [
        ("another program", Some(program(9)), true),
        ("the shell with the same pid", shell, false),
        ("nothing", None, false),
    ] {
        let mut look = Look::default();
        look.poll(Some(program(8)), START_WINDOW, at(0));
        look.found();
        let step = look.poll(next, START_WINDOW, at(5000));
        assert_eq!(step, Step { left: true, read }, "{what}");
        assert_eq!(look.found_pid(), None, "{what}");
        assert!(!look.poll(next, START_WINDOW, at(5500)).left, "{what}");
    }
    // Nothing was found, so nothing leaves.
    let mut look = Look::default();
    look.poll(Some(program(8)), START_WINDOW, at(0));
    assert_eq!(look.poll(Some(program(9)), START_WINDOW, at(5000)), READ);
}

#[test]
fn a_shell_that_becomes_a_program_is_read() {
    let mut look = Look::default();
    let shell = Some(Front {
        pid: 8,
        shell: true,
    });
    look.poll(shell, START_WINDOW, at(0));
    assert_eq!(look.poll(Some(program(8)), START_WINDOW, at(5000)), READ);
}
