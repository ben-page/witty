//! The question whether two agents may go on, from Witty to the user and back.

use super::*;

#[test]
fn an_ask_becomes_an_elicitation_and_accept_sends() {
    let witty = Witty::start();
    let mut client = Client::new(witty.claude());
    client.send_message(1);
    let call = witty.next();
    ask(&call);
    let asked = client.next();
    assert_eq!(asked["method"], "elicitation/create");
    assert_eq!(
        asked["params"],
        json!({"message": QUESTION, "requestedSchema": {
            "type": "object",
            "properties": {"continue": {
                "type": "string", "title": "Let them continue?", "enum": ["No", "Yes"], "default": "No"
            }},
            "required": ["continue"]
        }})
    );
    let yes = json!({"action": "accept", "content": {"continue": "Yes"}});
    client.answer(&asked["id"], &yes);
    let (answer, action) = answered(&witty);
    assert_eq!((answer.connection, &*action), (call.connection, "accept"));
    sent(&answer);
    assert!(!client.result(1).1);
    // Its question has ended.
    client.answer(&asked["id"], &yes);
    client.sync();
    witty.not_called();
}

#[test]
fn decline_returns_not_sent() {
    let witty = Witty::start();
    let mut client = Client::new(witty.claude());
    for (id, result, action) in [
        (1, json!({"action": "decline"}), "decline"),
        (2, json!({"action": "cancel"}), "cancel"),
        (
            3,
            json!({"action": "accept", "content": {"continue": "No"}}),
            "decline",
        ),
        (
            4,
            json!({"action": "accept", "content": {"continue": "yes"}}),
            "decline",
        ),
        (
            5,
            json!({"action": "accept", "content": {"continue": true}}),
            "decline",
        ),
        (6, json!({"action": "accept", "content": {}}), "decline"),
        (7, json!({"action": "accept"}), "decline"),
        (
            8,
            json!({"action": "decline", "content": {"continue": "Yes"}}),
            "decline",
        ),
    ] {
        client.send_message(id);
        let call = witty.next();
        ask(&call);
        let dialog = client.dialog();
        client.answer(&dialog, &result);
        let (answer, said) = answered(&witty);
        assert_eq!(said, action, "{result}");
        refuse(&answer, "declined", "The server's words.");
        assert_eq!(
            client.failed(id),
            "Not sent. The user chose to stop these messages. Don't try again until they ask you to."
        );
    }
}

/// The refusal's own words say to try again, which would ask the user again.
#[test]
fn after_a_no_a_restart_does_not_tell_the_agent_to_try_again() {
    let witty = Witty::start();
    let mut client = Client::new(witty.claude());
    for (id, code) in [(1, "restarting"), (2, "busy")] {
        client.send_message(id);
        let call = witty.next();
        ask(&call);
        let dialog = client.dialog();
        client.answer(&dialog, &json!({"action": "decline"}));
        let (answer, _) = answered(&witty);
        refuse(&answer, code, "Try again in a few seconds.");
        let text = client.failed(id);
        assert!(
            text.contains("was not sent") && text.contains("Ask the user before"),
            "{text}"
        );
        assert!(!text.contains("Try again"), "{text}");
        witty.not_called();
    }
}

/// Witty says that no person answered: the user is not said to have chosen anything.
#[test]
fn an_answer_no_person_gave_blames_no_one() {
    let witty = Witty::start();
    let mut client = Client::new(witty.claude());
    client.send_message(1);
    let call = witty.next();
    ask(&call);
    let dialog = client.dialog();
    client.answer(&dialog, &json!({"action": "cancel"}));
    let (answer, _) = answered(&witty);
    refuse(&answer, "not_shown", "Could not be asked here.");
    assert_eq!(client.failed(1), "Could not be asked here.");
}

#[test]
fn a_client_without_elicitation_is_told_to_ask_the_user() {
    let witty = Witty::start();
    for capabilities in [json!({}), json!({"elicitation": {"url": {}}}), json!(null)] {
        let mut client = Client::with(witty.claude(), LONG, &capabilities);
        client.send_message(1);
        let call = witty.next();
        ask(&call);
        let text = client.failed(1);
        assert!(
            text.contains("Tell the user") && text.contains("Enter"),
            "{text}"
        );
        assert!(!text.contains("chose"), "{text}");
        assert!(ends(&call), "the question is still open");
        witty.not_called();
    }
    // An empty object means forms, as before there was another kind.
    let mut client = Client::with(witty.claude(), LONG, &json!({"elicitation": {}}));
    client.send_message(1);
    let call = witty.next();
    ask(&call);
    client.dialog();
}

#[test]
fn a_dialog_the_client_could_not_show_is_no_answer() {
    let witty = Witty::start();
    let mut client = Client::new(witty.claude());
    for (id, answer) in [
        (1, json!({"error": {"code": -32601, "message": "no"}})),
        (2, json!({"result": {}})),
        (3, json!({"result": {"action": "maybe"}})),
    ] {
        client.send_message(id);
        let call = witty.next();
        ask(&call);
        let mut line = answer;
        line["jsonrpc"] = json!("2.0");
        line["id"] = client.dialog();
        client.send(&line);
        assert!(client.failed(id).contains("Tell the user"));
        assert!(ends(&call));
        witty.not_called();
    }
}

#[test]
fn a_ping_is_answered_while_a_dialog_is_open() {
    let witty = Witty::start();
    let mut client = Client::new(witty.claude());
    client.send_message(1);
    let call = witty.next();
    ask(&call);
    let dialog = client.dialog();
    client.sync();
    // And other tools work.
    client.call(2, "list_agents", &json!({}));
    let agents = Vec::new();
    witty
        .next()
        .reply
        .send(ControlReply::Agents { agents })
        .unwrap();
    client.result(2);
    client.answer(
        &dialog,
        &json!({"action": "accept", "content": {"continue": "Yes"}}),
    );
    sent(&answered(&witty).0);
    client.result(1);
}

#[test]
fn a_cancelled_call_closes_its_control_connection() {
    let witty = Witty::start();
    let mut client = Client::new(witty.claude());
    let cancel = |id: i64| json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id}});
    // Before a reply.
    client.send_message(1);
    let call = witty.next();
    client.send(&cancel(2));
    client.sync();
    client.send(&cancel(1));
    assert!(ends(&call));
    // With a dialog open, which a late yes no longer answers.
    client.send_message(3);
    let call = witty.next();
    ask(&call);
    let dialog = client.dialog();
    client.send(&cancel(3));
    client.withdrawn(&dialog);
    assert!(ends(&call));
    client.answer(
        &dialog,
        &json!({"action": "accept", "content": {"continue": "Yes"}}),
    );
    client.sync();
    witty.not_called();
    // A cancelled call has no result, so the next line is another call's.
    client.send_message(4);
    sent(&witty.next());
    client.result(4);
}

/// Where [`HoldsDialog`] stops.
#[derive(Clone, Copy, Debug)]
enum Hold {
    BeforeTheDialog,
    AfterTheDialog,
}

/// Stops the thread that writes a dialog, right before or after the client has it, until the test lets it go on.
struct HoldsDialog {
    pipe: PipeWriter,
    hold: Hold,
    held: Sender<()>,
    go_on: Receiver<()>,
}

impl Write for HoldsDialog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let stop = || {
            self.held.send(()).unwrap();
            self.go_on.recv_timeout(WAIT).unwrap();
        };
        let dialog = String::from_utf8_lossy(bytes).contains("elicitation/create");
        if dialog && matches!(self.hold, Hold::BeforeTheDialog) {
            stop();
        }
        self.pipe.write_all(bytes)?;
        if dialog && matches!(self.hold, Hold::AfterTheDialog) {
            stop();
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.pipe.flush()
    }
}

#[test]
fn a_question_cancelled_while_it_is_sent_is_taken_back_once() {
    let witty = Witty::start();
    for hold in [Hold::BeforeTheDialog, Hold::AfterTheDialog] {
        let (held, stopped) = unbounded();
        let (release, go_on) = unbounded();
        let holds = |pipe| HoldsDialog {
            pipe,
            hold,
            held,
            go_on,
        };
        let mut client = Client::through(holds, witty.claude(), LONG);
        client.request(
            0,
            "initialize",
            &json!({"capabilities": {"elicitation": {}}}),
        );
        assert_eq!(client.next()["id"], 0);
        client.send_message(1);
        let call = witty.next();
        ask(&call);
        stopped.recv_timeout(WAIT).unwrap();
        client.send(&json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 1}}));
        // The cancel has been carried out.
        assert!(ends(&call));
        release.send(()).unwrap();
        let dialog = client.dialog();
        client.withdrawn(&dialog);
        client.sync();
        client.close();
        let more: Vec<Value> = client.lines.iter().collect();
        assert_eq!(more, [json!(null); 0], "{hold:?}");
    }
}

/// The three orders in which a question's sender and a cancel can meet, and an answer that comes first.
#[test]
fn a_question_has_one_take_back() {
    let begin = |calls: &OpenCalls| {
        let Ok((key, _)) = calls.begin(&json!(1)) else {
            panic!("the call did not begin");
        };
        key
    };
    let cancel = |calls: &OpenCalls| calls.cancel(&json!(1));

    let calls = OpenCalls::default();
    let key = begin(&calls);
    assert_eq!(cancel(&calls), None);
    assert_eq!(calls.ask(key), None, "cancelled before it was asked");

    let key = begin(&calls);
    let question = calls.ask(key).unwrap();
    assert_eq!(cancel(&calls), None, "still being sent");
    assert!(!calls.sent(key, &question), "its sender takes it back");

    let key = begin(&calls);
    let question = calls.ask(key).unwrap();
    assert!(calls.sent(key, &question));
    assert_eq!(cancel(&calls), Some(question));

    // The end of stdin cancels as a client does.
    let key = begin(&calls);
    let question = calls.ask(key).unwrap();
    assert_eq!(calls.cancel_all(), [""; 0]);
    assert!(!calls.sent(key, &question));

    let key = begin(&calls);
    let question = calls.ask(key).unwrap();
    calls.answer(&question, Some("decline"));
    assert_eq!(cancel(&calls), None);
    assert!(calls.sent(key, &question), "an answered question has ended");
}

#[test]
fn a_call_that_waits_to_be_sent_again_can_be_cancelled() {
    let witty = Witty::start();
    let mut client = Client::new(witty.claude());
    client.send_message(1);
    refuse(&witty.next(), "busy", "Later.");
    client.send(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 1}}),
    );
    client.close();
}

/// The dialog must not stay on screen without the question it is about.
#[test]
fn a_question_that_witty_ends_is_taken_back() {
    let mut witty = Witty::start();
    let mut client = Client::new(witty.claude());
    client.send_message(1);
    let call = witty.next();
    ask(&call);
    let dialog = client.dialog();
    refuse(&call, "exited", "The agent has exited.");
    client.withdrawn(&dialog);
    assert_eq!(client.failed(1), "The agent has exited.");

    client.send_message(2);
    let call = witty.next();
    ask(&call);
    let dialog = client.dialog();
    witty.stop();
    client.withdrawn(&dialog);
    let text = client.failed(2);
    assert!(
        text.contains("was not sent") && text.contains("again"),
        "{text}"
    );
}
