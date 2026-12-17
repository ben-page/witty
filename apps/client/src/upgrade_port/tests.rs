use std::thread;

use witty_platform::seq_listen_at;
use witty_protocol::TerminalId;
use witty_protocol::keeper::HeldTerminal;

use super::*;

/// A keeper at `socket` that welcomes one starter, checks its question is `expect`, and answers `answers`.
fn keeper_once(
    socket: &Path,
    expect: ToKeeper,
    answers: Vec<FromKeeper>,
) -> thread::JoinHandle<()> {
    let listener = seq_listen_at(socket).expect("listen");
    thread::spawn(move || {
        let conn = listener.accept().expect("accept");
        let mut buf = vec![0u8; KEEPER_MAX_PACKET];
        let (n, _) = recv_with_fds(&conn, &mut buf, 0).expect("hello");
        assert_eq!(
            decode::<ToKeeper>(&buf[..n]).expect("a message"),
            ToKeeper::Hello {
                proto: KEEPER_PROTO,
                role: Role::Starter
            }
        );
        send_with_fds(
            &conn,
            &encode(&FromKeeper::Welcome {
                proto: KEEPER_PROTO,
            })
            .expect("encode"),
            &[],
        )
        .expect("welcome");
        let (n, _) = recv_with_fds(&conn, &mut buf, 0).expect("question");
        assert_eq!(decode::<ToKeeper>(&buf[..n]).expect("a message"), expect);
        for a in answers {
            send_with_fds(&conn, &encode(&a).expect("encode"), &[]).expect("answer");
        }
    })
}

#[test]
fn the_servers_are_read_until_the_list_ends() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("keeper.sock");
    let keeper = keeper_once(
        &socket,
        ToKeeper::ListServers,
        vec![
            FromKeeper::Server {
                pid: 10,
                takeover_proto: 0,
                build: "0.1.0".into(),
            },
            FromKeeper::Server {
                pid: 11,
                takeover_proto: 1,
                build: "0.2.0".into(),
            },
            FromKeeper::ServersDone,
        ],
    );
    let got = ask_keeper(&socket, &ToKeeper::ListServers, servers_of).expect("an answer");
    keeper.join().expect("the keeper");
    assert_eq!(
        got,
        [
            ServerSeen {
                pid: 10,
                takeover_proto: 0
            },
            ServerSeen {
                pid: 11,
                takeover_proto: 1
            },
        ]
    );
    // No keeper: no servers, and none is started.
    let port = KeeperUpgrade::new(Some(dir.path().join("none")));
    assert_eq!(port.servers(), Vec::new());
    assert_eq!(KeeperUpgrade::new(None).servers(), Vec::new());
}

#[test]
fn the_held_terminals_are_those_of_the_server_asked_about() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = keeper_socket_in(dir.path());
    let me = std::process::id();
    let held = |terminal, server, pid| HeldTerminal {
        terminal: TerminalId::from(terminal),
        server,
        pid,
    };
    let keeper = keeper_once(
        &socket,
        ToKeeper::List,
        vec![FromKeeper::Held {
            terminals: vec![held(1, 40, me), held(2, 41, me)],
        }],
    );
    let port = KeeperUpgrade::new(Some(dir.path().to_owned()));
    let got = port.held_terminals(40);
    keeper.join().expect("the keeper");
    assert_eq!(got.len(), 1, "{got:?}");
    // This test process stands in for the terminal's program: its command line names it.
    let argv0 = std::env::args().next().expect("argv[0]");
    assert!(got[0].starts_with(&argv0), "{got:?}");
}

/// A list too long for one packet comes in parts: the terminals of each `HeldMore` and the final `Held` all count.
#[test]
fn a_held_list_in_parts_is_read_whole() {
    let held = |terminal, pid| HeldTerminal {
        terminal: TerminalId::from(terminal),
        server: 40,
        pid,
    };
    let mut acc = Vec::new();
    let more = FromKeeper::HeldMore {
        terminals: vec![held(1, 500)],
    };
    assert_eq!(held_of(&more, &mut acc), None, "a part is not the end");
    let last = FromKeeper::Held {
        terminals: vec![held(2, 501)],
    };
    assert_eq!(held_of(&last, &mut acc), Some(()));
    assert_eq!(acc, [(40, 500), (40, 501)]);

    // Through the socket: the answer is read past the part to the final `Held`.
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("keeper.sock");
    let keeper = keeper_once(&socket, ToKeeper::List, vec![more, last]);
    let got = ask_keeper(&socket, &ToKeeper::List, held_of).expect("an answer");
    keeper.join().expect("the keeper");
    assert_eq!(got, [(40, 500), (40, 501)]);
}

#[test]
fn a_starter_is_run_and_killed_past_its_wait() {
    let mut said = Command::new("sh");
    said.args(["-c", "echo 'an upgrade is already in progress'; exit 75"]);
    assert_eq!(
        run_starter(said, Duration::from_secs(10)),
        TakeOver::Busy("an upgrade is already in progress".into())
    );
    // A starter that never ends: killed once the wait passes (and reaped), and the upgrade failed.
    let dir = tempfile::tempdir().expect("tempdir");
    let pid_file = dir.path().join("pid");
    let mut silent = Command::new("sh");
    silent.args([
        "-c",
        &format!("echo $$ > {}; exec sleep 600", pid_file.display()),
    ]);
    let started = Instant::now();
    assert_eq!(
        run_starter(silent, Duration::from_millis(500)),
        TakeOver::Failed("the upgrade did not end within 500ms".into())
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "it did not wait for the sleep"
    );
    let pid = std::fs::read_to_string(&pid_file).expect("the stand-in wrote its pid");
    assert!(
        !Path::new(&format!("/proc/{}", pid.trim())).exists(),
        "the stand-in was killed and reaped"
    );
    assert_eq!(
        run_starter(
            Command::new("/nonexistent/witty-server"),
            Duration::from_secs(1)
        ),
        TakeOver::Failed(
            "could not run /nonexistent/witty-server: No such file or directory (os error 2)"
                .into()
        )
    );
}

#[test]
fn the_starters_exit_says_how_the_upgrade_went() {
    assert_eq!(
        took_over(Some(0), "The new build took over 2 terminal(s).\n"),
        TakeOver::Done("The new build took over 2 terminal(s).".into())
    );
    assert_eq!(
        took_over(Some(75), "an upgrade is already in progress\n"),
        TakeOver::Busy("an upgrade is already in progress".into())
    );
    assert_eq!(
        took_over(Some(1), "no running server can hand its terminals over\n"),
        TakeOver::Failed("no running server can hand its terminals over".into())
    );
    assert_eq!(
        took_over(Some(2), ""),
        TakeOver::Failed("witty-server --take-over exited with 2".into())
    );
    assert_eq!(
        took_over(None, ""),
        TakeOver::Failed("witty-server --take-over was killed".into())
    );
}
