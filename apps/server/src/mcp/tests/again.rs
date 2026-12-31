//! Which requests are sent again, and what the agent is told when Witty is not there.

use super::*;

#[test]
fn a_request_that_was_not_taken_is_sent_again() {
    let witty = Witty::start();
    let mut client = Client::new(witty.claude());
    client.send_message(1);
    for code in ["restarting", "busy", "not_seen", "unknown_session"] {
        refuse(&witty.next(), code, "Later.");
    }
    // A question that an upgrade ended is asked again by the new server.
    let call = witty.next();
    ask(&call);
    let dialog = client.dialog();
    refuse(&call, "restarting", "Later.");
    client.withdrawn(&dialog);
    sent(&witty.next());
    assert!(!client.result(1).1);
}

#[test]
fn sending_again_ends_with_the_last_reason() {
    let witty = Witty::start();
    let mut client = Client::with(witty.claude(), Duration::from_millis(300), &json!({}));
    let started = Instant::now();
    client.send_message(1);
    let mut times = 0;
    while let Ok(call) = witty.calls.recv_timeout(Duration::from_secs(2)) {
        times += 1;
        refuse(&call, "busy", "Too busy.");
    }
    assert!((2..20).contains(&times), "sent {times} times");
    assert!(started.elapsed() >= Duration::from_millis(300));
    assert_eq!(client.failed(1), "Too busy.");
}

/// It may have been carried out, so it is never sent twice.
#[test]
fn a_message_that_got_no_answer_is_not_sent_again() {
    let witty = Witty::start();
    let mut client = Client::new(witty.claude());
    client.send_message(1);
    // Dropped without a reply: the listener says `unanswered`.
    drop(witty.next());
    let text = client.failed(1);
    assert!(text.contains("not known whether"), "{text}");
    witty.not_called();
    // The same after a yes.
    client.send_message(2);
    let call = witty.next();
    ask(&call);
    let dialog = client.dialog();
    client.answer(
        &dialog,
        &json!({"action": "accept", "content": {"continue": "Yes"}}),
    );
    drop((call, answered(&witty)));
    assert!(client.failed(2).contains("not known whether"));
    witty.not_called();
    // After a no it was certainly not sent.
    client.send_message(3);
    let call = witty.next();
    ask(&call);
    let dialog = client.dialog();
    client.answer(&dialog, &json!({"action": "decline"}));
    drop((call, answered(&witty)));
    let text = client.failed(3);
    assert!(
        text.contains("was not sent") && !text.contains("chose"),
        "{text}"
    );
    // A list changes nothing.
    client.call(4, "list_agents", &json!({}));
    drop(witty.next());
    let agents = Vec::new();
    witty
        .next()
        .reply
        .send(ControlReply::Agents { agents })
        .unwrap();
    assert!(!client.result(4).1);
}

#[test]
fn no_server_says_witty_is_not_running() {
    let mut witty = Witty::start();
    witty.stop();
    let mut client = Client::with(witty.claude(), Duration::from_millis(100), &json!({}));
    client.send_message(1);
    let text = client.failed(1);
    assert!(
        text.contains("Witty is not running") && text.contains("not sent"),
        "{text}"
    );
    client.call(2, "read_messages", &json!({}));
    assert!(client.failed(2).contains("Witty is not running"));
}

#[test]
fn a_reply_of_a_newer_witty_is_explained() {
    let witty = Witty::stopped();
    let listener = std::os::unix::net::UnixListener::bind(witty.socket()).unwrap();
    let mut client = Client::with(witty.claude(), LONG, &json!({}));
    for (id, tool) in [(1, "send_message"), (2, "list_agents")] {
        client.call(id, tool, &json!({"to": "a2", "text": "x"}));
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .write_all(b"{\"op\":\"later\",\"text\":\"secret\"}\n")
            .unwrap();
        let text = client.failed(id);
        assert!(
            text.contains("updated") && !text.contains("secret"),
            "{text}"
        );
        assert_eq!(text.contains("not known whether"), id == 1, "{text}");
    }
}
