//! The listener against real sockets, with a scripted sink in the router's place.

use super::*;
use crate::control::connection::{MAX_UNREAD_REPLIES, agent_among};
use crate::control::wire::REQUEST_LINE_MAX;
use crate::control::{
    Ancestor, Caller, ControlCall, ControlClient, ControlReply, ControlRequest, MessageRow,
};
use crossbeam_channel::select;
use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use witty_core::messaging::AgentProcess;

/// How long a test waits for what must happen before failing.
const WAIT: Duration = Duration::from_secs(60);
/// Limits no test reaches by being slow.
const PATIENT: Limits = Limits {
    first_line: Duration::from_secs(600),
    write: Duration::from_secs(600),
};

/// Hands every call to the test, which plays the router.
struct ToTest(Sender<ControlCall>);

impl ControlSink for ToTest {
    fn call(&self, c: ControlCall) {
        let _ = self.0.send(c);
    }
}

struct Server {
    dir: tempfile::TempDir,
    listener: ControlListener,
    calls: Receiver<ControlCall>,
}

fn no_ancestors() -> Ancestors {
    Arc::new(|_| Vec::new())
}

fn serve(limits: Limits) -> Server {
    serve_for(limits, no_ancestors())
}

fn serve_for(limits: Limits, ancestors: Ancestors) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let (tx, calls) = crossbeam_channel::unbounded();
    let listener = ControlListener::start_with(
        &dir.path().join("control.sock"),
        ancestors,
        Arc::new(ToTest(tx)),
        limits,
    )
    .unwrap();
    Server {
        dir,
        listener,
        calls,
    }
}

impl Server {
    fn path(&self) -> PathBuf {
        self.dir.path().join("control.sock")
    }

    fn client(&self) -> ControlClient {
        ControlClient::connect(&self.path(), Duration::ZERO).unwrap()
    }

    /// A peer that writes its own bytes.
    fn raw(&self) -> UnixStream {
        let s = UnixStream::connect(self.path()).unwrap();
        s.set_read_timeout(Some(WAIT)).unwrap();
        s
    }

    fn call(&self) -> ControlCall {
        self.calls.recv_timeout(WAIT).expect("a call")
    }

    /// A client whose `request` the sink has.
    fn asked(&self, request: &ControlRequest) -> (ControlClient, ControlCall) {
        let mut client = self.client();
        client.send(request).unwrap();
        (client, self.call())
    }
}

fn caller() -> Caller {
    Caller {
        adapter: "claude-code".to_owned(),
        terminal: Some(7),
        thread: None,
    }
}

fn list() -> ControlRequest {
    ControlRequest::List { caller: caller() }
}

fn wait() -> ControlRequest {
    ControlRequest::Wait {
        caller: caller(),
        reconnecting: false,
    }
}

fn notice(text: &str) -> ControlReply {
    ControlReply::Notice {
        text: text.to_owned(),
    }
}

/// Waits until `gone` disconnects.
fn assert_goes(gone: &Receiver<()>) {
    assert_eq!(
        gone.recv_timeout(WAIT),
        Err(RecvTimeoutError::Disconnected),
        "the connection is still open"
    );
}

/// Everything `s` receives until its end. A server that closes with unread input ends it with a reset.
fn read_all(mut s: &UnixStream) -> String {
    let mut got = Vec::new();
    match s.read_to_end(&mut got) {
        Ok(_) => {}
        Err(e) => assert_eq!(e.kind(), io::ErrorKind::ConnectionReset, "{e}"),
    }
    String::from_utf8(got).unwrap()
}

/// The next reply; a wait past [`WAIT`] ends as a closed connection does.
fn recv(client: &mut ControlClient) -> io::Result<ControlReply> {
    let closer = client.closer();
    let (_done, waiting) = crossbeam_channel::bounded::<()>(0);
    thread::spawn(move || {
        if waiting.recv_timeout(WAIT) == Err(RecvTimeoutError::Timeout) {
            closer.close();
        }
    });
    client.recv()
}

fn error_code(reply: &ControlReply) -> &str {
    match reply {
        ControlReply::Error { code, .. } => code,
        other => panic!("not an error: {other:?}"),
    }
}

#[test]
fn a_call_reaches_the_sink_and_its_reply_the_peer() {
    let server = serve(PATIENT);
    let (mut client, first) = server.asked(&list());
    assert_eq!(first.request, list());
    let sent = ControlReply::Messages {
        messages: vec![MessageRow {
            id: "m1".to_owned(),
            from: "Encounters".to_owned(),
            agent: "Codex".to_owned(),
            from_user: false,
            sent_at: "now".to_owned(),
            text: "line\nline \u{1f600}".to_owned(),
        }],
    };
    first.reply.send(sent.clone()).unwrap();
    assert_eq!(recv(&mut client).unwrap(), sent);
    let (_other, other) = server.asked(&list());
    assert_ne!(other.connection, first.connection);
}

/// A question, its answer and the late reply share one connection.
#[test]
fn a_question_is_answered_on_its_connection() {
    let server = serve(PATIENT);
    let (mut client, held) = server.asked(&ControlRequest::Send {
        caller: caller(),
        to: "a2".to_owned(),
        text: "hi".to_owned(),
    });
    let ask = ControlReply::Ask {
        question: "Go on?".to_owned(),
    };
    held.reply.send(ask.clone()).unwrap();
    assert_eq!(recv(&mut client).unwrap(), ask);
    let answer = ControlRequest::Answer {
        action: "accept".to_owned(),
    };
    client.send(&answer).unwrap();
    let answered = server.call();
    assert_eq!(answered.request, answer);
    assert_eq!(answered.connection, held.connection);
    let sent = ControlReply::Sent {
        id: "m1".to_owned(),
        state: "sent".to_owned(),
    };
    held.reply.send(sent.clone()).unwrap();
    assert_eq!(recv(&mut client).unwrap(), sent);
}

#[test]
fn an_unknown_field_is_ignored_and_an_unknown_op_is_an_error_reply() {
    let server = serve(PATIENT);
    let mut peer = server.raw();
    peer.write_all(
        b"{\"op\":\"list\",\"later\":true,\"caller\":{\"adapter\":\"codex\",\"thread\":\"t\",\"later\":0}}\n",
    )
    .unwrap();
    let call = server.call();
    assert_eq!(
        call.request,
        ControlRequest::List {
            caller: Caller {
                adapter: "codex".to_owned(),
                terminal: None,
                thread: Some("t".to_owned()),
            }
        }
    );
    // The reply already given comes before the error, and the error before the end.
    call.reply.send(ControlReply::Replaced).unwrap();
    peer.write_all(b"{\"op\":\"start\"}\n").unwrap();
    let got = read_all(&peer);
    let lines: Vec<ControlReply> = got
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines[0], ControlReply::Replaced);
    assert_eq!(error_code(&lines[1]), "unknown_op");
    assert_eq!(lines.len(), 2);
    assert_goes(&call.gone);
}

#[test]
fn a_line_that_is_not_json_is_an_error_reply() {
    let server = serve(PATIENT);
    let mut peer = server.raw();
    peer.write_all(b"hello\n").unwrap();
    let got = read_all(&peer);
    assert_eq!(
        error_code(&serde_json::from_str(got.trim_end()).unwrap()),
        "bad_request"
    );
    assert!(server.calls.is_empty());
}

#[test]
fn a_line_over_the_limit_closes_the_connection() {
    let server = serve(PATIENT);
    let line = |len: usize| {
        let empty = r#"{"op":"answer","action":""}"#.len();
        format!(
            "{{\"op\":\"answer\",\"action\":\"{}\"}}\n",
            "x".repeat(len - empty)
        )
    };
    let mut at = server.raw();
    at.write_all(line(REQUEST_LINE_MAX).as_bytes()).unwrap();
    assert!(matches!(
        server.call().request,
        ControlRequest::Answer { .. }
    ));
    let mut over = server.raw();
    // The server can close before it has all of it.
    let _ = over.write_all(line(REQUEST_LINE_MAX + 1).as_bytes());
    let got = read_all(&over);
    assert_eq!(
        error_code(&serde_json::from_str(got.trim_end()).unwrap()),
        "too_long"
    );
    // A line that never ends is not collected either.
    let endless = server.raw();
    let junk = vec![b'x'; 64 * 1024];
    while (&endless).write_all(&junk).is_ok() {}
    assert!(server.calls.is_empty());
}

#[test]
fn a_peer_that_sends_no_line_in_time_is_closed_and_one_that_waits_is_not() {
    let server = serve(Limits {
        first_line: Duration::from_secs(3),
        ..PATIENT
    });
    let (mut waiter, waiting) = server.asked(&wait());
    let silent = server.raw();
    assert_eq!(read_all(&silent), "");
    // The waiter has now been idle for longer than a first line may take.
    assert_eq!(
        waiting.gone.try_recv(),
        Err(crossbeam_channel::TryRecvError::Empty)
    );
    waiting.reply.send(notice("mail")).unwrap();
    assert_eq!(recv(&mut waiter).unwrap(), notice("mail"));
}

fn ancestor(pid: u32, name: &str) -> Ancestor {
    Ancestor {
        process: AgentProcess {
            pid,
            start_ticks: u64::from(pid) * 10,
        },
        name: name.to_owned(),
    }
}

#[test]
fn the_agent_process_is_the_first_ancestor_that_is_not_a_shell() {
    let agent = |above: &[(u32, &str)]| {
        let above: Vec<_> = above.iter().map(|&(p, n)| ancestor(p, n)).collect();
        agent_among(&above).map(|a| a.pid)
    };
    assert_eq!(agent(&[(9, "claude"), (8, "fish")]), Some(9));
    let shells = [
        (9, "sh"),
        (8, "bash"),
        (7, "dash"),
        (6, "zsh"),
        (5, "fish"),
        (4, "claude"),
    ];
    assert_eq!(agent(&shells), Some(4));
    // `claude -p` run by an agent through a shell: the inner one calls.
    assert_eq!(
        agent(&[(9, "sh"), (8, "claude"), (7, "zsh"), (6, "claude")]),
        Some(8)
    );
    // A name that only starts like a shell is none.
    assert_eq!(agent(&[(9, "shfmt"), (8, "claude")]), Some(9));
    assert_eq!(agent(&[(9, "sh"), (8, "fish")]), None);
    assert_eq!(agent(&[]), None);
}

#[test]
fn a_call_names_the_agent_of_the_process_that_connected() {
    let above: Ancestors = Arc::new(|pid| {
        assert_eq!(pid, std::process::id());
        vec![ancestor(9, "sh"), ancestor(8, "claude")]
    });
    let server = serve_for(PATIENT, above);
    let (_client, call) = server.asked(&list());
    assert_eq!(
        call.agent_process,
        Some(AgentProcess {
            pid: 8,
            start_ticks: 80
        })
    );
    let nobody = serve(PATIENT);
    let (_client, call) = nobody.asked(&list());
    assert_eq!(call.agent_process, None);
}

#[test]
fn gone_closes_when_the_peer_leaves() {
    let server = serve(PATIENT);
    // While the call is worked on.
    let (client, working) = server.asked(&list());
    // While a question is open.
    let (mut asker, asking) = server.asked(&list());
    asking
        .reply
        .send(ControlReply::Ask {
            question: "Go on?".to_owned(),
        })
        .unwrap();
    recv(&mut asker).unwrap();
    assert_eq!(
        working.gone.try_recv(),
        Err(crossbeam_channel::TryRecvError::Empty)
    );
    drop(client);
    assert_goes(&working.gone);
    asker.closer().close();
    assert_goes(&asking.gone);
}

#[test]
fn waiters_do_not_use_up_the_call_slots() {
    let server = serve(PATIENT);
    let waiters: Vec<_> = (0..100).map(|_| server.asked(&wait())).collect();
    let (mut client, call) = server.asked(&list());
    let reply = ControlReply::Agents { agents: Vec::new() };
    call.reply.send(reply.clone()).unwrap();
    assert_eq!(recv(&mut client).unwrap(), reply);
    drop(waiters);
}

#[test]
fn a_connection_past_the_slots_is_told_so() {
    let server = serve(PATIENT);
    for (request, slots) in [(list(), CALL_SLOTS), (wait(), WAITER_SLOTS)] {
        let mut held: Vec<_> = (0..slots).map(|_| server.asked(&request)).collect();
        let mut refused = server.client();
        refused.send(&request).unwrap();
        assert_eq!(error_code(&recv(&mut refused).unwrap()), "busy");
        assert_eq!(
            recv(&mut refused).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert!(server.calls.is_empty());
        // One leaves, and its slot is free soon after.
        held.pop();
        let deadline = std::time::Instant::now() + WAIT;
        loop {
            let mut client = server.client();
            client.send(&request).unwrap();
            select! {
                recv(server.calls) -> call => {
                    held.push((client, call.unwrap()));
                    break;
                }
                default(Duration::from_millis(20)) => {}
            }
            assert!(std::time::Instant::now() < deadline, "no slot came free");
        }
    }
}

#[test]
fn a_connection_past_those_that_have_said_nothing_yet_is_told_so() {
    let server = serve(PATIENT);
    let _silent: Vec<_> = (0..OPENING_SLOTS).map(|_| server.raw()).collect();
    let got = read_all(&server.raw());
    assert_eq!(
        error_code(&serde_json::from_str(got.trim_end()).unwrap()),
        "busy"
    );
}

/// A connection counts for what it asked last, so one that waited and then calls does not stay a waiter.
#[test]
fn a_connection_takes_the_slot_of_its_last_request() {
    let server = serve(PATIENT);
    let (mut client, _waiting) = server.asked(&wait());
    let _held: Vec<_> = (0..CALL_SLOTS).map(|_| server.asked(&list())).collect();
    client.send(&list()).unwrap();
    assert_eq!(error_code(&recv(&mut client).unwrap()), "busy");
}

#[test]
fn a_peer_that_stops_reading_is_cut_off() {
    let server = serve(Limits {
        write: Duration::from_millis(200),
        ..PATIENT
    });
    let (_client, call) = server.asked(&list());
    // Far more than a socket buffers.
    let _ = call.reply.send(notice(&"x".repeat(3 << 20)));
    assert_goes(&call.gone);
}

#[test]
fn a_peer_that_asks_on_without_reading_is_cut_off() {
    let server = serve(PATIENT);
    let (mut client, first) = server.asked(&list());
    let long = "x".repeat(1 << 20);
    let mut reply = first.reply;
    for _ in 0..MAX_UNREAD_REPLIES + 10 {
        let _ = reply.send(notice(&long));
        client.send(&list()).unwrap();
        select! {
            recv(server.calls) -> call => reply = call.unwrap().reply,
            recv(first.gone) -> _ => return,
            default(WAIT) => panic!("neither served nor cut off"),
        }
    }
    panic!("still served");
}

#[test]
fn a_release_lets_the_next_server_bind_and_the_waiter_reconnect() {
    let server = serve(PATIENT);
    let (mut waiter, waiting) = server.asked(&wait());
    // One that has said nothing yet must not hold the release up.
    let silent = server.raw();
    let path = server.path();
    let Server {
        dir,
        listener,
        calls,
    } = server;
    listener.release();
    let (tx, next_calls) = crossbeam_channel::unbounded();
    let _next = ControlListener::start(&path, no_ancestors(), Arc::new(ToTest(tx))).unwrap();
    assert_goes(&waiting.gone);
    assert_eq!(
        recv(&mut waiter).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
    assert_eq!(read_all(&silent), "");
    // The old sink is let go of: nothing can call it any more.
    assert!(matches!(
        calls.recv_timeout(WAIT),
        Err(RecvTimeoutError::Disconnected)
    ));
    let mut again = ControlClient::connect(&path, WAIT).unwrap();
    again.send(&wait()).unwrap();
    assert_eq!(next_calls.recv_timeout(WAIT).unwrap().request, wait());
    drop(dir);
}

/// A reply the router gave just before an upgrade is not lost: without it the agent would send its message again.
/// These are more than a socket buffers, so most are still in the channel when the release comes.
#[test]
fn replies_given_before_a_release_still_arrive() {
    let server = serve(PATIENT);
    let (mut client, call) = server.asked(&list());
    let reply = notice(&"x".repeat(50_000));
    for _ in 0..50 {
        call.reply.send(reply.clone()).unwrap();
    }
    server.listener.release();
    for n in 0..50 {
        assert_eq!(recv(&mut client).unwrap(), reply, "reply {n}");
    }
    assert_eq!(
        recv(&mut client).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
}

#[test]
fn a_release_does_not_wait_for_a_peer_that_does_not_read() {
    let server = serve(PATIENT);
    let (_client, call) = server.asked(&list());
    call.reply.send(notice(&"x".repeat(3 << 20))).unwrap();
    let path = server.path();
    let (done, released) = crossbeam_channel::bounded(1);
    let listener = server.listener;
    thread::spawn(move || {
        listener.release();
        done.send(()).unwrap();
    });
    released.recv_timeout(WAIT).expect("released");
    let _next = ControlListener::start(
        &path,
        no_ancestors(),
        Arc::new(ToTest(crossbeam_channel::unbounded().0)),
    )
    .unwrap();
}

#[test]
fn a_dropped_listener_removes_its_file_and_a_running_one_is_not_replaced() {
    let server = serve(PATIENT);
    let path = server.path();
    let sink = || Arc::new(ToTest(crossbeam_channel::unbounded().0));
    assert!(matches!(
        ControlListener::start(&path, no_ancestors(), sink()),
        Err(ControlListenError::Listen {
            source: PlatformError::AlreadyRunning { .. },
            ..
        })
    ));
    drop(server.listener);
    assert!(!path.exists());
}
