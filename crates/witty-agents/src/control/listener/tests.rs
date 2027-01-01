//! The listener against real sockets, with a scripted sink in the router's place.

use super::*;
use crate::control::connection::agent_among;
use crate::control::wire::{REPLY_LINE_MAX, REQUEST_LINE_MAX};
use crate::control::{
    Ancestor, Caller, ConnectionId, ControlCall, ControlClient, ControlReply, ControlRequest,
    MessageRow,
};
use crossbeam_channel::TryRecvError;
use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::time::Instant;
use witty_core::messaging::AgentProcess;

/// How long a test waits for what must happen before failing.
const WAIT: Duration = Duration::from_secs(60);
/// Limits no test reaches by being slow.
const PATIENT: Limits = Limits {
    first_line: Duration::from_secs(600),
    write: Duration::from_secs(600),
};

/// Hands every call to the test, which plays the router, and tells it of each lost reply.
struct ToTest {
    calls: Sender<ControlCall>,
    lost: Sender<ConnectionId>,
}

impl ControlSink for ToTest {
    fn call(&self, c: ControlCall) {
        let _ = self.calls.send(c);
    }

    fn undelivered(&self, connection: ConnectionId) {
        let _ = self.lost.send(connection);
    }
}

/// A sink nobody listens to.
fn deaf() -> Arc<ToTest> {
    Arc::new(ToTest {
        calls: crossbeam_channel::unbounded().0,
        lost: crossbeam_channel::unbounded().0,
    })
}

struct Server {
    dir: tempfile::TempDir,
    listener: ControlListener,
    calls: Receiver<ControlCall>,
    /// Disconnects once the sink is let go of.
    lost: Receiver<ConnectionId>,
}

fn no_ancestors() -> Ancestors {
    Arc::new(|_| Vec::new())
}

fn serve(limits: Limits) -> Server {
    serve_for(limits, no_ancestors())
}

fn serve_for(limits: Limits, ancestors: Ancestors) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let (calls_tx, calls) = crossbeam_channel::unbounded();
    let (lost_tx, lost) = crossbeam_channel::unbounded();
    let listener = ControlListener::start_with(
        &dir.path().join("control.sock"),
        ancestors,
        Arc::new(ToTest {
            calls: calls_tx,
            lost: lost_tx,
        }),
        limits,
    )
    .unwrap();
    Server {
        dir,
        listener,
        calls,
        lost,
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

fn ask() -> ControlReply {
    ControlReply::Ask {
        question: "Go on?".to_owned(),
    }
}

fn answer() -> ControlRequest {
    ControlRequest::Answer {
        action: "accept".to_owned(),
    }
}

fn agents() -> ControlReply {
    ControlReply::Agents { agents: Vec::new() }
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

/// The replies `s` receives until its end.
fn read_replies(s: &UnixStream) -> Vec<ControlReply> {
    read_all(s)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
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

/// Asserts that the connection has ended, with no reply before the end.
fn assert_ended(client: &mut ControlClient) {
    assert_eq!(
        recv(client).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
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
        more: false,
        messages: vec![MessageRow {
            id: "m1".to_owned(),
            from: "Dashboards".to_owned(),
            agent: "Codex".to_owned(),
            from_user: false,
            sent_at: "now".to_owned(),
            text: "line\nline \u{1f600}".to_owned(),
        }],
    };
    first.reply.send(sent.clone()).unwrap();
    assert_eq!(recv(&mut client).unwrap(), sent);
    // Answered, the connection has no more use.
    assert_ended(&mut client);
    assert_goes(&first.gone);
    let (_other, other) = server.asked(&list());
    assert_ne!(other.connection, first.connection);
}

/// A question, its answer and the late reply share one connection. The reply may come through either request.
#[test]
fn a_question_is_answered_on_its_connection() {
    let server = serve(PATIENT);
    for through_the_answer in [false, true] {
        let (mut client, held) = server.asked(&ControlRequest::Send {
            caller: caller(),
            to: "a2".to_owned(),
            text: "hi".to_owned(),
        });
        held.reply.send(ask()).unwrap();
        assert_eq!(recv(&mut client).unwrap(), ask());
        client.send(&answer()).unwrap();
        let answered = server.call();
        assert_eq!(answered.request, answer());
        assert_eq!(answered.connection, held.connection);
        let sent = ControlReply::Sent {
            id: "m1".to_owned(),
            state: "sent".to_owned(),
        };
        let (with, without) = if through_the_answer {
            (answered.reply, held.reply)
        } else {
            (held.reply, answered.reply)
        };
        drop(without);
        with.send(sent.clone()).unwrap();
        assert_eq!(recv(&mut client).unwrap(), sent);
        assert_ended(&mut client);
    }
    assert!(server.lost.is_empty());
}

/// The sink can be slow on both sides of a question: the time is the connection's.
#[test]
fn an_answer_says_how_long_its_question_was_out() {
    let server = serve(PATIENT);
    let (mut client, call) = server.asked(&list());
    assert_eq!(call.answered_after, None);
    // The second question is timed for itself.
    for _ in 0..2 {
        let before = Instant::now();
        call.reply.send(ask()).unwrap();
        client.recv().unwrap();
        let shown = Instant::now();
        let least = shown.elapsed();
        let action = "accept".to_owned();
        client.send(&ControlRequest::Answer { action }).unwrap();
        let answer = server.call();
        let most = before.elapsed();
        let after = answer.answered_after.expect("the time of an answer");
        assert!(
            (least..=most).contains(&after),
            "{least:?} {after:?} {most:?}"
        );
    }
}

#[test]
fn an_answer_without_a_question_is_refused() {
    let server = serve(PATIENT);
    // As the first request.
    let mut client = server.client();
    client.send(&answer()).unwrap();
    assert_eq!(error_code(&recv(&mut client).unwrap()), "bad_request");
    // Before the question.
    let (mut client, call) = server.asked(&list());
    client.send(&answer()).unwrap();
    assert_eq!(error_code(&recv(&mut client).unwrap()), "bad_request");
    assert_goes(&call.gone);
    // A second time.
    let (mut client, call) = server.asked(&list());
    call.reply.send(ask()).unwrap();
    assert_eq!(recv(&mut client).unwrap(), ask());
    client.send(&answer()).unwrap();
    let _answered = server.call();
    client.send(&answer()).unwrap();
    assert_eq!(error_code(&recv(&mut client).unwrap()), "bad_request");
    assert!(server.calls.is_empty());
}

/// The router let go of a request without a reply: its peer must not wait for ever.
#[test]
fn a_request_nobody_can_answer_any_more_ends_with_an_error() {
    let server = serve(PATIENT);
    let (mut client, call) = server.asked(&list());
    let gone = call.gone.clone();
    drop(call);
    assert_eq!(error_code(&recv(&mut client).unwrap()), "unanswered");
    assert_ended(&mut client);
    assert_goes(&gone);
    // Also while a question is open, and once it was answered.
    for answered in [false, true] {
        let (mut client, call) = server.asked(&list());
        call.reply.send(ask()).unwrap();
        assert_eq!(recv(&mut client).unwrap(), ask());
        if answered {
            client.send(&answer()).unwrap();
            drop(server.call());
        }
        drop(call);
        assert_eq!(error_code(&recv(&mut client).unwrap()), "unanswered");
    }
    assert!(server.lost.is_empty());
}

#[test]
fn a_connection_with_an_open_request_takes_no_other() {
    let server = serve(PATIENT);
    // A waiter that also calls, and calls that would move to the waiters' slots.
    for (first, second) in [(wait(), list()), (list(), wait()), (list(), list())] {
        let (mut client, call) = server.asked(&first);
        client.send(&second).unwrap();
        assert_eq!(error_code(&recv(&mut client).unwrap()), "bad_request");
        assert_ended(&mut client);
        assert_goes(&call.gone);
    }
    assert!(server.calls.is_empty());
}

#[test]
fn requests_sent_ahead_do_not_pile_up_at_the_sink() {
    let server = serve(PATIENT);
    let mut client = server.client();
    for _ in 0..10_000 {
        client.send(&list()).unwrap();
    }
    let call = server.call();
    assert_goes(&call.gone);
    assert!(server.calls.is_empty());
}

#[test]
fn answered_peers_that_stay_do_not_use_up_the_slots() {
    let server = serve(PATIENT);
    let mut stay = Vec::new();
    for _ in 0..CALL_SLOTS + 10 {
        let (mut client, call) = server.asked(&list());
        call.reply.send(agents()).unwrap();
        assert_eq!(recv(&mut client).unwrap(), agents());
        // Its slot is free before `gone` tells of it.
        assert_goes(&call.gone);
        stay.push(client);
    }
}

/// The sink answers once the waiter has closed, before the listener has seen that: its thread is in the sink.
#[test]
fn a_notice_for_a_waiter_that_closed_is_reported_as_undelivered() {
    struct Late {
        closed: Receiver<()>,
        called: Sender<ConnectionId>,
        lost: Sender<ConnectionId>,
    }
    impl ControlSink for Late {
        fn call(&self, c: ControlCall) {
            self.closed.recv().unwrap();
            c.reply.send(notice("mail")).unwrap();
            c.reply.send(notice("mail")).unwrap();
            self.called.send(c.connection).unwrap();
        }
        fn undelivered(&self, connection: ConnectionId) {
            self.lost.send(connection).unwrap();
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("control.sock");
    let (closed_tx, closed) = crossbeam_channel::unbounded();
    let (called_tx, called) = crossbeam_channel::unbounded();
    let (lost_tx, lost) = crossbeam_channel::unbounded();
    let sink = Late {
        closed,
        called: called_tx,
        lost: lost_tx,
    };
    let listener =
        ControlListener::start_with(&path, no_ancestors(), Arc::new(sink), PATIENT).unwrap();
    let mut waiter = ControlClient::connect(&path, Duration::ZERO).unwrap();
    waiter.send(&wait()).unwrap();
    drop(waiter);
    closed_tx.send(()).unwrap();
    assert_eq!(
        lost.recv_timeout(WAIT),
        Ok(called.recv_timeout(WAIT).unwrap())
    );
    // Once, though two replies were lost.
    listener.release();
    assert_eq!(lost.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}

/// The peer sent two requests at once, and the first has its last reply before the second is looked at: here the
/// connection's thread is still in the sink.
#[test]
fn nothing_follows_the_last_reply() {
    struct Slow(Receiver<()>);
    impl ControlSink for Slow {
        fn call(&self, c: ControlCall) {
            c.reply.send(agents()).unwrap();
            self.0.recv().unwrap();
        }
        fn undelivered(&self, _: ConnectionId) {}
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("control.sock");
    let (return_tx, returns) = crossbeam_channel::unbounded();
    let _listener =
        ControlListener::start_with(&path, no_ancestors(), Arc::new(Slow(returns)), PATIENT)
            .unwrap();
    let mut client = ControlClient::connect(&path, Duration::ZERO).unwrap();
    client.send(&list()).unwrap();
    client.send(&list()).unwrap();
    assert_eq!(recv(&mut client).unwrap(), agents());
    return_tx.send(()).unwrap();
    assert_ended(&mut client);
}

/// However a last reply races with the end of its connection, it is written, refused or reported, and only one of them.
/// The router lets go of the request right after it. The peer only stops sending, which ends the connection, and so
/// still sees what was written.
#[test]
fn a_reply_that_races_with_the_end_is_written_refused_or_reported() {
    let server = serve(PATIENT);
    let line = serde_json::to_string(&wait()).unwrap() + "\n";
    for round in 0..600 {
        let mut peer = server.raw();
        peer.write_all(line.as_bytes()).unwrap();
        let ControlCall {
            connection,
            reply,
            gone,
            ..
        } = server.call();
        let sending = peer.try_clone().unwrap();
        let leaves = thread::spawn(move || sending.shutdown(std::net::Shutdown::Write).unwrap());
        if round % 2 == 0 {
            // Just after the end began, at varying distances.
            assert_goes(&gone);
            for _ in 0..round * 5 {
                std::hint::spin_loop();
            }
        }
        let refused = reply.send(notice("mail")).is_err();
        drop(reply);
        leaves.join().unwrap();
        // The listener reports before it closes.
        let written = read_replies(&peer) == [notice("mail")];
        let reported = server.lost.try_recv() == Ok(connection);
        assert_eq!(
            [written, refused, reported].iter().filter(|&&x| x).count(),
            1,
            "written {written}, refused {refused}, reported {reported}"
        );
        assert!(server.lost.is_empty());
    }
}

#[test]
fn a_reply_over_the_limit_is_an_error_reply() {
    let server = serve(PATIENT);
    let (mut client, call) = server.asked(&list());
    call.reply
        .send(notice(&"x".repeat(REPLY_LINE_MAX)))
        .unwrap();
    assert_eq!(error_code(&recv(&mut client).unwrap()), "reply_too_long");
    assert_ended(&mut client);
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
    // The question already asked comes before the error, and the error before the end.
    call.reply.send(ask()).unwrap();
    peer.write_all(b"{\"op\":\"start\"}\n").unwrap();
    let got = read_replies(&peer);
    assert_eq!(got[0], ask());
    assert_eq!(error_code(&got[1]), "unknown_op");
    assert_eq!(got.len(), 2);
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
        let empty = r#"{"op":"list","caller":{"adapter":""}}"#.len();
        format!(
            "{{\"op\":\"list\",\"caller\":{{\"adapter\":\"{}\"}}}}\n",
            "x".repeat(len - empty)
        )
    };
    let mut at = server.raw();
    at.write_all(line(REQUEST_LINE_MAX).as_bytes()).unwrap();
    assert!(matches!(server.call().request, ControlRequest::List { .. }));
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
    assert_eq!(waiting.gone.try_recv(), Err(TryRecvError::Empty));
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
    asking.reply.send(ask()).unwrap();
    recv(&mut asker).unwrap();
    assert_eq!(working.gone.try_recv(), Err(TryRecvError::Empty));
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
    call.reply.send(agents()).unwrap();
    assert_eq!(recv(&mut client).unwrap(), agents());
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
        // One leaves, and its slot is free before `gone` tells of it.
        let (client, call) = held.pop().unwrap();
        drop(client);
        assert_goes(&call.gone);
        held.push(server.asked(&request));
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

#[test]
fn a_peer_that_stops_reading_is_cut_off() {
    let server = serve(Limits {
        write: Duration::from_millis(200),
        ..PATIENT
    });
    let (_client, call) = server.asked(&list());
    // Far more than a socket buffers.
    call.reply.send(notice(&"x".repeat(3 << 20))).unwrap();
    assert_goes(&call.gone);
    assert_eq!(server.lost.recv_timeout(WAIT), Ok(call.connection));
}

#[test]
fn a_release_lets_the_next_server_bind_and_the_waiter_reconnect() {
    let server = serve(PATIENT);
    let (mut waiter, waiting) = server.asked(&wait());
    // Those that have said nothing yet must not hold the release up. Some may not even be accepted.
    let silent: Vec<_> = (0..50).map(|_| server.raw()).collect();
    let path = server.path();
    let Server {
        dir,
        listener,
        calls,
        lost: _lost,
    } = server;
    listener.release();
    let (next_tx, next_calls) = crossbeam_channel::unbounded();
    let next = ToTest {
        calls: next_tx,
        lost: crossbeam_channel::unbounded().0,
    };
    let _next = ControlListener::start(&path, no_ancestors(), Arc::new(next)).unwrap();
    assert_goes(&waiting.gone);
    assert_eq!(
        recv(&mut waiter).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
    // Nothing of theirs was taken, so they may ask again.
    for peer in &silent {
        let got = read_replies(peer);
        assert_eq!(
            got.iter().map(error_code).collect::<Vec<_>>(),
            ["restarting"]
        );
    }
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
    let reply = ControlReply::Ask {
        question: "x".repeat(50_000),
    };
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

/// The listener stops while a request is on its way: it was sent, but nothing took it, so it may be sent again. An
/// open one gets no such promise.
#[test]
fn a_request_that_a_release_left_untaken_is_told_so() {
    let (entered_tx, entered) = crossbeam_channel::unbounded();
    let (go_tx, go) = crossbeam_channel::unbounded::<()>();
    // Holds each connection before it reads its request.
    let ancestors: Ancestors = Arc::new(move |_| {
        entered_tx.send(()).unwrap();
        let _ = go.recv();
        Vec::new()
    });
    let server = serve_for(PATIENT, ancestors);
    let mut open = server.client();
    open.send(&list()).unwrap();
    entered.recv_timeout(WAIT).unwrap();
    go_tx.send(()).unwrap();
    let call = server.call();
    let mut late = server.client();
    late.send(&list()).unwrap();
    entered.recv_timeout(WAIT).unwrap();
    let (calls, listener) = (server.calls, server.listener);
    let released = thread::spawn(move || listener.release());
    assert_goes(&call.gone);
    drop(go_tx);
    assert_eq!(error_code(&recv(&mut late).unwrap()), "restarting");
    assert_ended(&mut late);
    assert_ended(&mut open);
    released.join().unwrap();
    assert!(calls.is_empty());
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
    let _next = ControlListener::start(&path, no_ancestors(), deaf()).unwrap();
}

#[test]
fn a_dropped_listener_removes_its_file_and_a_running_one_is_not_replaced() {
    let server = serve(PATIENT);
    let path = server.path();
    assert!(matches!(
        ControlListener::start(&path, no_ancestors(), deaf()),
        Err(ControlListenError::Listen {
            source: PlatformError::AlreadyRunning { .. },
            ..
        })
    ));
    drop(server.listener);
    assert!(!path.exists());
}
