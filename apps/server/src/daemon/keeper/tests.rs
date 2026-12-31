//! The keeper starter's tests.

#![allow(clippy::expect_used)]

use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use witty_platform::{ProcessScopes, ScopeError, ScopeLabel, SeqListener, seq_listen_at};
use witty_protocol::keeper::decode_env;

use super::*;

/// A packet the starter cannot read (a newer keeper's message, say) is skipped: the answer after it is read.
#[test]
fn a_packet_the_starter_cannot_read_is_skipped() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("keeper.sock");
    let listener = seq_listen_at(&path).expect("listen");
    let starter = seq_connect_at(&path).expect("connect");
    let keeper = listener.accept().expect("accept");
    send_with_fds(&keeper, &[0x7f, 0x01], &[]).expect("send");
    let answer = encode(&FromKeeper::Started { pid: 7 }).expect("encode");
    send_with_fds(&keeper, &answer, &[]).expect("send");
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    let deadline = Instant::now() + Duration::from_secs(10);
    match recv_by(&starter, &mut buf, deadline) {
        Ok(Waited::Msg(FromKeeper::Started { pid: 7 })) => {}
        Ok(Waited::Msg(other)) => panic!("read {}", other.name()),
        Ok(_) => panic!("no message"),
        Err(e) => panic!("{e:#}"),
    }
}

/// A small environment, as the starter reads its own.
fn some_env() -> Environment {
    vec![
        (b"HOME".to_vec(), b"/home/someone".to_vec()),
        (b"EMPTY".to_vec(), Vec::new()),
    ]
}

/// The bytes of `fd` from its start, wherever the write left its offset.
fn read_from_start(fd: OwnedFd) -> Vec<u8> {
    let mut file = std::fs::File::from(fd);
    file.seek(SeekFrom::Start(0)).expect("seek");
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).expect("read");
    bytes
}

/// A v3 keeper gets `StartServerEnv` and one descriptor: a memory file that holds the environment from its start. A v2
/// keeper gets `StartServer`, the environment in the packet, and no descriptor.
#[test]
fn the_start_request_follows_the_keepers_protocol() {
    let (exe, args, log) = (
        b"/bin/witty-server".to_vec(),
        vec![b"--foreground".to_vec()],
        b"/s/server.log".to_vec(),
    );
    let (msg, fds) =
        start_request(3, exe.clone(), args.clone(), some_env(), log.clone()).expect("v3 start");
    assert_eq!(
        msg,
        ToKeeper::StartServerEnv {
            exe: exe.clone(),
            args: args.clone(),
            log: log.clone(),
        }
    );
    assert_eq!(fds.len(), msg.fd_count());
    let fd = fds.into_iter().next().expect("one descriptor");
    assert_eq!(
        decode_env(&read_from_start(fd)).expect("an environment"),
        some_env()
    );

    let (msg, fds) =
        start_request(2, exe.clone(), args.clone(), some_env(), log.clone()).expect("v2 start");
    assert_eq!(
        msg,
        ToKeeper::StartServer {
            exe,
            args,
            env: some_env(),
            log,
        }
    );
    assert!(fds.is_empty());
}

/// A memory file that cannot be made, as `memfd_create` failing for want of memory.
fn no_memfd(_: &[u8]) -> std::io::Result<OwnedFd> {
    Err(std::io::Error::from_raw_os_error(12))
}

/// With no memory file, a v3 keeper gets `StartServer` while the environment fits the packet. Over the packet, the
/// error names the memory file's failure, not only the packet's size.
#[test]
fn a_start_with_no_memory_file_names_why() {
    let (exe, args, log) = (
        b"/bin/witty-server".to_vec(),
        Vec::new(),
        b"/s/log".to_vec(),
    );
    let (msg, fds) = start_request_with(
        3,
        exe.clone(),
        args.clone(),
        some_env(),
        log.clone(),
        no_memfd,
    )
    .expect("a small start");
    assert_eq!(msg.name(), "StartServer");
    assert!(fds.is_empty());

    let big = vec![(b"BIG".to_vec(), vec![b'x'; KEEPER_MAX_PACKET])];
    let err = match start_request_with(3, exe, args, big, log, no_memfd) {
        Ok((msg, _)) => panic!("an environment over the packet went as {}", msg.name()),
        Err(e) => e,
    };
    let text = format!("{err:#}");
    assert!(text.contains("byte cap"), "{text}");
    assert!(text.contains("memory file"), "{text}");
    let errno = std::io::Error::from_raw_os_error(12).to_string();
    assert!(text.contains(&errno), "{text}");
}

fn accept_starter(listener: &SeqListener) -> SeqStream {
    assert!(wait_readable(listener, Some(Duration::from_secs(10))).expect("wait for starter"));
    listener.accept().expect("accept")
}

fn expect_hello(listener: &SeqListener) -> SeqStream {
    let conn = accept_starter(listener);
    let hello = ToKeeper::Hello {
        proto: KEEPER_PROTO,
        role: Role::Starter,
    };
    assert_eq!(from_starter(&conn), (hello, 0));
    conn
}

fn from_starter(conn: &SeqStream) -> (ToKeeper, usize) {
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    let (n, fds) = recv_with_fds(conn, &mut buf, KEEPER_MAX_FDS).expect("receive");
    (decode::<ToKeeper>(&buf[..n]).expect("a message"), fds.len())
}

fn expect_close(conn: &SeqStream) {
    assert!(wait_readable(conn, Some(Duration::from_secs(10))).expect("wait for close"));
    let (n, fds) = recv_with_fds(conn, &mut [0], 0).expect("no packet");
    assert_eq!((n, fds.len()), (0, 0));
}

/// Keep the kernel's peer credentials and simulate a different user only on the starter's side.
#[test]
fn a_stranger_gets_no_hello() {
    let dir = tempfile::tempdir().expect("dir");
    let socket = keeper_socket_in(dir.path());
    let listener = seq_listen_at(&socket).expect("listen");
    let answer = hello(&socket, Instant::now(), || own_euid() ^ 1);
    expect_close(&accept_starter(&listener));
    assert!(matches!(answer, Ok(HelloAnswer::Stranger { uid }) if uid == own_euid()));
}

#[test]
fn a_refused_hello_names_both_protocols_and_sends_no_start() {
    let dir = tempfile::tempdir().expect("dir");
    let listener = seq_listen_at(&keeper_socket_in(dir.path())).expect("listen");
    let keeper_proto = KEEPER_PROTO + 1;
    let keeper = thread::spawn(move || {
        let conn = expect_hello(&listener);
        let refusal = encode(&FromKeeper::Refused { keeper_proto }).expect("encode");
        send_with_fds(&conn, &refusal, &[]).expect("refuse");
        expect_close(&conn);
    });
    let log = dir.path().join("server.log");
    let mut deadline = Instant::now() + Duration::from_secs(10);
    let got = start_server(
        dir.path(),
        dir.path(),
        &log,
        &ServerScope::none(),
        &mut deadline,
    );
    keeper.join().expect("refusing keeper");
    let Err(KeeperStartError::NoKeeper(error)) = got else {
        panic!("expected no keeper, got {got:?}");
    };
    let versions = format!("keeper protocol {keeper_proto}, this witty-server {KEEPER_PROTO}");
    assert!(error.to_string().contains(&versions), "{error}");
}

/// A fake keeper at `keeper_socket_in(runtime)`, for one starter: it welcomes it with `proto`, reads its start, and
/// then does `then` on the connection, which closes as `then` returns. The thread's result is the start and how
/// many descriptors came beside it.
fn fake_keeper(
    runtime: &Path,
    proto: u32,
    then: impl FnOnce(&SeqStream) + Send + 'static,
) -> thread::JoinHandle<(ToKeeper, usize)> {
    let listener = seq_listen_at(&keeper_socket_in(runtime)).expect("listen");
    thread::spawn(move || {
        let conn = expect_hello(&listener);
        let welcome = encode(&FromKeeper::Welcome { proto }).expect("encode");
        send_with_fds(&conn, &welcome, &[]).expect("send");
        let start = from_starter(&conn);
        then(&conn);
        start
    })
}

/// The keeper's `StartFailed`, sent on `conn`.
fn start_failed(conn: &SeqStream) {
    let failed = FromKeeper::StartFailed {
        text: "no such file".into(),
    };
    send_with_fds(conn, &encode(&failed).expect("encode"), &[]).expect("send");
}

/// The starter sends the start its keeper's version takes: `StartServerEnv` and its memory file to a v3 keeper,
/// `StartServer` alone to a v2 keeper. Either keeper's `StartFailed` is a failed start.
#[test]
fn each_keeper_version_gets_its_start() {
    for (proto, name, fds) in [(3, "StartServerEnv", 1), (2, "StartServer", 0)] {
        let dir = tempfile::tempdir().expect("dir");
        let keeper = fake_keeper(dir.path(), proto, start_failed);
        let log = dir.path().join("server.log");
        let mut deadline = Instant::now() + Duration::from_secs(10);
        let got = start_server(
            dir.path(),
            dir.path(),
            &log,
            &ServerScope::none(),
            &mut deadline,
        );
        assert!(
            matches!(&got, Err(KeeperStartError::Failed(e)) if format!("{e}").contains("no such file")),
            "v{proto}: {got:?}"
        );
        let (start, sent) = keeper.join().expect("the fake keeper");
        assert_eq!((start.name(), sent), (name, fds), "v{proto}");
    }
}

/// A keeper that welcomed a v3 starter and took its start, then closed before saying whether the server started,
/// leaves the start unanswered: a server may run all the same.
#[test]
fn a_start_the_keeper_closes_on_is_unanswered() {
    let dir = tempfile::tempdir().expect("dir");
    let keeper = fake_keeper(dir.path(), 3, |_| {});
    let log = dir.path().join("server.log");
    let mut deadline = Instant::now() + Duration::from_secs(10);
    let got = start_server(
        dir.path(),
        dir.path(),
        &log,
        &ServerScope::none(),
        &mut deadline,
    );
    assert!(
        matches!(&got, Err(KeeperStartError::Unanswered(_))),
        "{got:?}"
    );
    let (start, _) = keeper.join().expect("the fake keeper");
    assert_eq!(start.name(), "StartServerEnv");
}

/// A script at `dir/keeper` that says `line` on its stderr and exits 3, as a keeper failing before its log would.
fn failing_keeper(dir: &Path, line: &str) -> PathBuf {
    let path = dir.join("keeper");
    std::fs::write(&path, format!("#!/bin/sh\necho '{line}' >&2\nexit 3\n")).expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

/// [`spawn_keeper_at`], tried again while the kernel calls the script busy: another test thread that forked while
/// it was open for writing holds it until its child execs.
fn spawn_retrying(program: &Path, log: &Path, scope: &ServerScope) -> Child {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match spawn_keeper_at(program, log, scope) {
            Ok(child) => return child,
            Err(e)
                if Instant::now() < deadline
                    && e.root_cause()
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::ExecutableFileBusy) =>
            {
                thread::yield_now();
            }
            Err(e) => panic!("spawn {}: {e:#}", program.display()),
        }
    }
}

/// What a keeper says on its stderr before its own log is set up lands in `keeper.log`.
#[test]
fn a_keeper_failing_early_says_why_in_its_log() {
    let dir = tempfile::tempdir().expect("dir");
    let program = failing_keeper(dir.path(), "no keeper today");
    let log = dir.path().join("keeper.log");
    let status = spawn_retrying(&program, &log, &ServerScope::none())
        .wait()
        .expect("wait");
    assert_eq!(status.code(), Some(3));
    let text = std::fs::read_to_string(&log).expect("read keeper.log");
    assert!(text.contains("no keeper today"), "keeper.log: {text:?}");
}

/// A log that cannot be opened (a folder stands there) does not stop the keeper's start.
#[test]
fn a_keeper_log_that_cannot_be_opened_does_not_stop_the_start() {
    let dir = tempfile::tempdir().expect("dir");
    let program = failing_keeper(dir.path(), "said to nobody");
    let log = dir.path().join("keeper.log");
    std::fs::create_dir(&log).expect("a folder as the log");
    let status = spawn_retrying(&program, &log, &ServerScope::none())
        .wait()
        .expect("wait");
    assert_eq!(status.code(), Some(3), "the keeper ran");
}

/// Scopes that place nothing and keep what they were asked for.
#[derive(Clone, Default)]
struct Asked(Arc<Mutex<Vec<(u32, ScopeLabel)>>>);

impl ProcessScopes for Asked {
    fn place(&self, pid: u32, label: ScopeLabel, _deadline: Instant) -> Result<(), ScopeError> {
        self.0.lock().expect("asked").push((pid, label));
        Err(ScopeError::Refused)
    }
}

/// The keeper is placed in the server's scope, and runs all the same where that fails.
#[test]
fn a_keeper_is_started_in_the_servers_scope() {
    let dir = tempfile::tempdir().expect("dir");
    let program = failing_keeper(dir.path(), "ran");
    let log = dir.path().join("keeper.log");
    let asked = Asked::default();
    let mut keeper = spawn_retrying(&program, &log, &ServerScope::from(asked.clone()));
    let status = keeper.wait().expect("wait");
    assert_eq!(status.code(), Some(3), "the keeper ran");
    let asked = asked.0.lock().expect("asked");
    assert_eq!(asked.last(), Some(&(keeper.id(), ScopeLabel::Server)));
}
