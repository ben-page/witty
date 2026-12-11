use super::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;

fn taken() -> PlatformError {
    PlatformError::AlreadyRunning {
        path: PathBuf::from("server.lock"),
    }
}

#[test]
fn a_running_server_is_left_alone_at_once() {
    let tries = Cell::new(0);
    let got = take_lock(
        || {
            tries.set(tries.get() + 1);
            Err::<(), _>(taken())
        },
        || true,
        |_| panic!("no wait while a server answers"),
    )
    .unwrap();
    assert_eq!(got, None);
    assert_eq!(tries.get(), 1);
}

#[test]
fn a_finishing_server_is_waited_for_with_backoff() {
    let tries = Cell::new(0);
    let pauses = RefCell::new(Vec::new());
    let got = take_lock(
        || {
            tries.set(tries.get() + 1);
            if tries.get() < 4 { Err(taken()) } else { Ok(7) }
        },
        || false,
        |d| {
            pauses.borrow_mut().push(d);
            true
        },
    )
    .unwrap();
    assert_eq!(got, Some(7));
    assert_eq!(
        *pauses.borrow(),
        vec![LOCK_BACKOFF, LOCK_BACKOFF * 2, LOCK_BACKOFF * 4]
    );
}

#[test]
fn a_server_that_never_finishes_is_given_up_on() {
    let pauses = RefCell::new(Vec::new());
    let got = take_lock(
        || Err::<(), _>(taken()),
        || false,
        |d| {
            pauses.borrow_mut().push(d);
            pauses.borrow().len() < 20
        },
    )
    .unwrap();
    assert_eq!(got, None);
    let pauses = pauses.borrow();
    assert_eq!(pauses.len(), 20, "tried until the wait was over");
    assert_eq!(pauses.iter().max(), Some(&LOCK_BACKOFF_MAX));
}

#[test]
fn a_server_that_starts_answering_is_left_alone() {
    let asked = Cell::new(0);
    let got = take_lock(
        || Err::<(), _>(taken()),
        || {
            asked.set(asked.get() + 1);
            asked.get() > 2
        },
        |_| true,
    )
    .unwrap();
    assert_eq!(got, None);
    assert_eq!(asked.get(), 3);
}

#[test]
fn a_lock_that_fails_otherwise_is_an_error() {
    let got = take_lock(
        || {
            Err::<(), _>(PlatformError::Io {
                context: "lock",
                path: PathBuf::from("server.lock"),
                source: std::io::Error::other("injected"),
            })
        },
        || panic!("no probe after a failed lock"),
        |_| panic!("no wait after a failed lock"),
    );
    assert!(matches!(got, Err(PlatformError::Io { .. })));
}
