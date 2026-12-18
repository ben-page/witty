//! Round-trip the Git write envelopes through the production frame reader.
//! Exercise private replies, overflow refusals and the largest detail packets.
#![allow(clippy::unwrap_used)]

use witty_core::git::{
    MAX_EXPANDED_PATCH,
    stage::{MAX_MESSAGE, MAX_RECENT},
};
use witty_protocol::{
    CapError, ClientMsg, FrameReader, MAX_CLIENT_FRAME, MAX_SERVER_FRAME, ServerMsg, TabId,
    WirePath, WireText, WireVec, WorkspaceId, cap_refusal, encoded_len,
    review::Oid,
    validate_client_msg, validate_server_msg,
    write::{
        Command, Details, Event, Outcome, Prompt, Request, Review, integration as conflict, manage,
        remote, stage,
    },
    write_client_msg, write_msg,
};

const PRIVATE: &str = "fixture-private-value";

fn action(command: Command) -> ClientMsg {
    ClientMsg::GitAction {
        workspace: WorkspaceId(u64::MAX),
        tab: TabId(u64::MAX),
        request: u64::MAX,
        generation: u64::MAX,
        command: Box::new(command),
    }
}

fn event(event: Event) -> ServerMsg {
    ServerMsg::GitEvent {
        workspace: WorkspaceId(u64::MAX),
        tab: TabId(u64::MAX),
        request: u64::MAX,
        operation: u64::MAX,
        event: Box::new(event),
    }
}

fn send(command: Command) -> Vec<u8> {
    let msg = action(command);
    assert_eq!(validate_client_msg(&msg), Ok(()));
    assert!(!format!("{msg:?}").contains(PRIVATE));
    let mut wire = Vec::new();
    write_client_msg(&mut wire, &msg).unwrap();
    assert!(wire.len() <= MAX_CLIENT_FRAME && wire.len() <= 6 * 1024 * 1024);
    let mut reader = FrameReader::with_limit(wire.as_slice(), MAX_CLIENT_FRAME);
    assert_eq!(reader.read_msg::<ClientMsg>().unwrap(), Some(msg));
    assert!(reader.read_msg::<ClientMsg>().unwrap().is_none());
    wire
}

fn receive(value: Event) -> Vec<u8> {
    let msg = event(value);
    assert_eq!(validate_server_msg(&msg), Ok(()));
    assert!(!format!("{msg:?}").contains(PRIVATE));
    let mut wire = Vec::new();
    write_msg(&mut wire, &msg).unwrap();
    assert_eq!(encoded_len(&msg), Some(wire.len() - 4));
    assert!(wire.len() <= MAX_SERVER_FRAME && wire.len() <= 8 * 1024 * 1024);
    let mut reader = FrameReader::with_limit(wire.as_slice(), MAX_SERVER_FRAME);
    assert_eq!(reader.read_msg::<ServerMsg>().unwrap(), Some(msg));
    assert!(reader.read_msg::<ServerMsg>().unwrap().is_none());
    wire
}

fn reply(answer: Option<&str>) -> Command {
    Command::Reply {
        operation: u64::MAX,
        challenge: u64::MAX,
        answer: answer.map(|s| WireText::try_new(s).unwrap()),
    }
}

fn prompt(kind: Prompt, text: &str) -> Event {
    Event::Prompt {
        challenge: u64::MAX,
        kind,
        text: WireText::try_new(text).unwrap(),
    }
}

fn review() -> Event {
    Event::Review(Box::new(Review {
        folder: WirePath::new("/worktree").unwrap(),
        title: WireText::cut("Review"),
        description: WireText::try_new("x".repeat(2 * 1024 * 1024)).unwrap(),
        confirm: WireText::cut("Proceed"),
        destructive: true,
        watch: Some(WireText::cut("origin")),
    }))
}

#[test]
fn controls_and_private_replies_keep_their_indices() {
    for (index, command) in [
        Command::Prepare(Request::Remote(Box::new(remote::Request::Inspect))),
        Command::Confirm(u64::MAX),
        Command::Cancel(u64::MAX),
        reply(Some(PRIVATE)),
        Command::Recover,
        Command::Watch(WireText::cut("origin")),
        Command::Tick,
        Command::Stop,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            usize::from(postcard::to_stdvec(&command).unwrap()[0]),
            index
        );
        send(command);
    }
    send(reply(None));
}

#[test]
fn progress_review_prompts_and_outcomes_keep_their_indices() {
    for (index, value) in [
        Event::Progress(WireText::cut("Running")),
        review(),
        prompt(Prompt::Secret, PRIVATE),
        Event::Details(Details::Remote(Box::default())),
        Event::Finished(Box::new(Outcome {
            success: true,
            refresh: true,
            open: WirePath::new("/new"),
            commit: Some(Oid::cut("b".repeat(64))),
            message: WireText::cut("Finished"),
            detail: WireText::cut(PRIVATE),
            watch: Some(WireText::cut("origin")),
            ..Outcome::default()
        })),
        Event::Idle,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(usize::from(postcard::to_stdvec(&value).unwrap()[0]), index);
        receive(value);
    }
    receive(prompt(Prompt::Username, "Username"));
    receive(prompt(
        Prompt::Host,
        "Verify host.invalid\nED25519 SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    ));
}

fn conflict_details() -> conflict::Details {
    let pane = conflict::Body::Text(conflict::Draft(
        WireText::try_new("a".repeat(conflict::MAX_RESULT)).unwrap(),
    ));
    conflict::Details {
        label: WireText::cut("f".repeat(16_384)),
        head: Some(Oid::cut("a".repeat(64))),
        ongoing: conflict::Ongoing {
            kind: conflict::Kind::Rebase,
            unresolved: true,
            ..conflict::Ongoing::default()
        },
        stages: std::array::from_fn(|_| {
            Some(conflict::Source {
                oid: Oid::cut("b".repeat(64)),
                mode: 0o100_644,
                body: pane.clone(),
            })
        }),
        working: pane,
    }
}

#[test]
fn typed_previews_and_responses_fit_the_operation_budgets() {
    let message = WireText::<MAX_MESSAGE>::try_new("m".repeat(MAX_MESSAGE)).unwrap();
    let requests = [
        Request::Stage(Box::new(stage::Request::Commit(Box::new(stage::Commit {
            message: message.clone(),
            sign: true,
            ..stage::Commit::default()
        })))),
        Request::Manage(Box::new(manage::Request::Stash {
            row: u32::MAX,
            action: manage::Stash::Pop(true),
        })),
        Request::Integration(Box::new(conflict::Request::Resolve {
            ticket: u64::MAX,
            resolution: conflict::Resolution::Save(conflict::Draft(
                WireText::try_new("z".repeat(conflict::MAX_RESULT)).unwrap(),
            )),
        })),
        Request::Remote(Box::new(remote::Request::Push {
            name: WireText::cut("origin"),
            source: WireText::cut("topic"),
            destination: WireText::cut("topic"),
            tag: false,
            mode: remote::Mode::Lease,
            track: false,
        })),
    ];
    let details = [
        Details::Stage(Box::new(stage::Details {
            previous_message: Some(message.clone()),
            loaded: Some(message.clone()),
            recent: WireVec::try_new(vec![message; MAX_RECENT]).unwrap(),
            ..stage::Details::default()
        })),
        Details::Manage(Box::new(manage::Details::Stash {
            at: Oid::cut("a".repeat(64)),
            text: WireText::try_new("s".repeat(MAX_EXPANDED_PATCH)).unwrap(),
            truncated: true,
        })),
        Details::Integration(Box::new(conflict_details())),
        Details::Remote(Box::default()),
    ];
    for (index, (request, value)) in requests.into_iter().zip(details).enumerate() {
        assert_eq!(
            usize::from(postcard::to_stdvec(&request).unwrap()[0]),
            index
        );
        assert_eq!(usize::from(postcard::to_stdvec(&value).unwrap()[0]), index);
        send(Command::Prepare(request));
        receive(Event::Details(value));
    }
}

// Replace the final text field with the standard postcard encoding of an
// over-limit string. The enclosing frame remains syntactically complete.
fn over_limit(mut wire: Vec<u8>, text: &str) -> Vec<u8> {
    let old = postcard::to_stdvec(text).unwrap();
    assert!(wire.ends_with(&old));
    wire.truncate(wire.len() - old.len());
    wire.extend(postcard::to_stdvec(&format!("{text}x")).unwrap());
    let len = u32::try_from(wire.len() - 4).unwrap();
    wire[..4].copy_from_slice(&len.to_le_bytes());
    wire
}

#[test]
fn a_too_long_reply_never_becomes_a_truncated_answer_or_desynchronizes_the_stream() {
    let text = "é".repeat(2048);
    let mut both = over_limit(send(reply(Some(&text))), &text);
    both.extend(send(reply(None)));
    let mut reader = FrameReader::with_limit(both.as_slice(), MAX_CLIENT_FRAME);
    let err = reader.read_msg::<ClientMsg>().unwrap_err();
    assert!(matches!(
        cap_refusal(&err),
        Some(CapError::TooLarge {
            limit: 4096,
            actual: 4097,
            ..
        })
    ));
    assert!(!err.to_string().contains('é'));
    assert_eq!(
        reader.read_msg::<ClientMsg>().unwrap(),
        Some(action(reply(None)))
    );
}

#[test]
fn an_oversized_question_cannot_be_shown_as_a_partial_prompt() {
    let text = "q".repeat(2048);
    let mut both = over_limit(receive(prompt(Prompt::Secret, &text)), &text);
    both.extend(receive(Event::Idle));
    let mut reader = FrameReader::with_limit(both.as_slice(), MAX_SERVER_FRAME);
    let err = reader.read_msg::<ServerMsg>().unwrap_err();
    assert!(matches!(
        cap_refusal(&err),
        Some(CapError::TooLarge {
            limit: 2048,
            actual: 2049,
            ..
        })
    ));
    assert_eq!(
        reader.read_msg::<ServerMsg>().unwrap(),
        Some(event(Event::Idle))
    );
}
