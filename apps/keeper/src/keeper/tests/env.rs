//! A start with the environment in a file (`StartServerEnv`).

use std::cell::RefCell;

use super::*;
use jetty_protocol::keeper::Environment;

thread_local! {
    /// What this test thread's fake `read_env` answers once.
    static ENV_FILE: RefCell<Option<io::Result<Environment>>> = const { RefCell::new(None) };
}

/// Stands in for [`crate::os::read_env`]: the answer the test set, once; an error when it set none.
fn fake_read_env(_file: OwnedFd) -> io::Result<Environment> {
    ENV_FILE
        .with(|e| e.borrow_mut().take())
        .unwrap_or_else(|| Err(io::Error::other("no environment set")))
}

/// A starter connection, and a keeper whose `read_env` answers `env`.
fn starter_reading(env: io::Result<Environment>) -> (Rig, Peer) {
    let mut rig = Rig::new();
    rig.keeper.read_env = fake_read_env;
    ENV_FILE.with(|e| *e.borrow_mut() = Some(env));
    let (accepted, starter) = rig.hello(1, Role::Starter, 1);
    assert!(accepted);
    (rig, starter)
}

/// Any descriptor: the fake reads none of it.
fn a_file() -> Vec<OwnedFd> {
    let (r, _w) = std::io::pipe().expect("pipe");
    vec![OwnedFd::from(r)]
}

fn start_env() -> ToKeeper {
    ToKeeper::StartServerEnv {
        exe: b"/bin/jetty-server".to_vec(),
        args: vec![b"--serve".to_vec()],
        log: b"/log".to_vec(),
    }
}

#[test]
fn a_starter_starts_a_server_with_an_environment_in_a_file() {
    let env = vec![
        (b"HOME".to_vec(), b"/home/u".to_vec()),
        (b"DISPLAY".to_vec(), b":1".to_vec()),
    ];
    let (mut rig, starter) = starter_reading(Ok(env));
    assert_eq!(rig.msg(&starter, start_env(), a_file()), Flow::Go);
    let spawned = rig.procs.spawned();
    assert_eq!(spawned.len(), 1, "{spawned:?}");
    assert_eq!(
        rig.procs.envs(),
        [vec![
            (OsString::from("HOME"), OsString::from("/home/u")),
            (OsString::from("DISPLAY"), OsString::from(":1")),
        ]]
    );
    assert_eq!(
        starter.msgs(),
        [
            FromKeeper::Welcome {
                proto: KEEPER_PROTO
            },
            FromKeeper::Started { pid: spawned[0].0 }
        ]
    );
}

/// An environment that cannot be read fails the start: nothing is spawned, and a keeper with nothing else exits.
#[test]
fn an_environment_that_cannot_be_read_fails_the_start() {
    let (mut rig, starter) = starter_reading(Err(io::Error::from(io::ErrorKind::InvalidData)));
    assert_eq!(rig.msg(&starter, start_env(), a_file()), Flow::Exit);
    assert!(rig.procs.spawned().is_empty(), "spawned");
    let msgs = starter.msgs();
    let Some(FromKeeper::StartFailed { text }) = msgs.last() else {
        panic!("no failure: {msgs:?}");
    };
    assert!(text.contains("environment"), "{text}");
}

/// Without its descriptor the message cannot start anything (the reader skips such a packet; this is the
/// keeper's own guard).
#[test]
fn a_start_without_its_file_fails() {
    let (mut rig, starter) = starter_reading(Ok(vec![]));
    assert_eq!(rig.msg(&starter, start_env(), vec![]), Flow::Exit);
    assert!(rig.procs.spawned().is_empty(), "spawned");
    assert!(matches!(
        starter.msgs().last(),
        Some(FromKeeper::StartFailed { .. })
    ));
}
