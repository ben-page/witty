//! Decisions are bound to nonzero operation and prompt IDs. Their text must
//! stay private even when the validator rejects a malformed reply.

use crate::{
    CapError, ClientMsg, ServerMsg, TabId, WirePath, WireText, WorkspaceId, validate_client_msg,
    validate_server_msg,
    write::{Command, Event, Prompt, Request, Review, manage, remote},
};

fn client(command: Command) -> Result<(), CapError> {
    validate_client_msg(&ClientMsg::GitAction {
        workspace: WorkspaceId(1),
        tab: TabId(2),
        request: 3,
        generation: 4,
        command: Box::new(command),
    })
}

fn server(operation: u64, event: Event) -> Result<(), CapError> {
    validate_server_msg(&ServerMsg::GitEvent {
        workspace: WorkspaceId(1),
        tab: TabId(2),
        request: 3,
        operation,
        event: Box::new(event),
    })
}

fn reply(operation: u64, challenge: u64, answer: Option<&str>) -> Command {
    Command::Reply {
        operation,
        challenge,
        answer: answer.map(WireText::cut),
    }
}

fn question(challenge: u64, text: &str) -> Event {
    Event::Prompt {
        challenge,
        kind: Prompt::Secret,
        text: WireText::cut(text),
    }
}

#[test]
fn a_decline_differs_from_an_empty_or_multiline_answer() {
    assert_eq!(client(reply(1, 2, None)), Ok(()));
    assert_eq!(client(reply(1, 2, Some(&"x".repeat(4096)))), Ok(()));
    for text in ["", "private\0", "private\n", "private\rline"] {
        let err = client(reply(1, 2, Some(text))).unwrap_err();
        assert!(matches!(err, CapError::BadText { .. }));
        assert!(!err.to_string().contains("private"));
    }
}

#[test]
fn zero_cannot_select_or_answer_an_operation() {
    for command in [
        Command::Confirm(0),
        Command::Cancel(0),
        reply(0, 2, None),
        reply(1, 0, Some("private")),
    ] {
        assert!(matches!(client(command), Err(CapError::BadNumber { .. })));
    }
    for event in [
        question(1, "Token"),
        Event::Progress(WireText::cut("Running")),
    ] {
        assert!(matches!(server(0, event), Err(CapError::BadNumber { .. })));
    }
    assert!(server(1, question(0, "Token")).is_err());
    assert_eq!(server(0, Event::Idle), Ok(()));
    assert_eq!(server(0, Event::Finished(Box::default())), Ok(()));
}

#[test]
fn review_and_prompt_controls_are_nonempty_and_legible() {
    for bad in [
        "",
        "  ",
        "token\0",
        "token\r",
        "control\u{202e}",
        "escape\u{1b}",
    ] {
        assert!(server(5, question(8, bad)).is_err());
        let review = Review {
            folder: WirePath::new("/work").unwrap(),
            title: WireText::cut("Title"),
            description: WireText::cut("Changes\nacross files"),
            confirm: WireText::cut(bad),
            destructive: true,
        };
        assert!(server(5, Event::Review(Box::new(review))).is_err());
    }
    assert!(server(5, question(8, "Question\nAdditional context")).is_ok());
}

#[test]
fn arbitrary_destination_text_never_becomes_a_git_folder() {
    for bad in [
        "relative",
        "/work/../other",
        "/work/\u{202e}other",
        "/work/\nother",
    ] {
        let path = WirePath::new(bad).unwrap();
        for request in [
            Request::Manage(Box::new(manage::Request::Add {
                row: 0,
                path: path.clone(),
                local: None,
            })),
            Request::Manage(Box::new(manage::Request::Tree {
                row: 0,
                action: manage::Tree::Move(path.clone()),
            })),
            Request::Remote(Box::new(remote::Request::New {
                path,
                source: None,
                branch: WireText::default(),
            })),
        ] {
            assert!(matches!(
                client(Command::Prepare(request)),
                Err(CapError::BadText { .. })
            ));
        }
    }
}

#[test]
fn peer_names_and_addresses_are_checked_without_echoing_them() {
    for bad in ["", "-option", "name\nother"] {
        assert!(
            client(Command::Prepare(Request::Remote(Box::new(
                remote::Request::Fetch {
                    name: WireText::cut(bad),
                    prune: true
                }
            ))))
            .is_err()
        );
    }
    for bad in [
        "https://id:private@host.invalid/repo",
        "https://host.invalid/repo?private",
        "ext::private",
    ] {
        let command = Command::Prepare(Request::Remote(Box::new(remote::Request::Add {
            name: WireText::cut("origin"),
            url: WireText::cut(bad),
        })));
        let error = client(command).unwrap_err();
        assert!(!error.to_string().contains("private"));
    }
}

#[test]
fn both_automatic_fetch_intervals_must_be_bounded() {
    let mut prefs = remote::Preferences::default();
    for (n, valid) in [(0, false), (1, true), (1440, true), (1441, false)] {
        prefs.global.minutes = n;
        let check = |p| {
            client(Command::Prepare(Request::Remote(Box::new(
                remote::Request::Preferences(p),
            ))))
            .is_ok()
        };
        assert_eq!(check(prefs), valid);
        prefs.global.minutes = 5;
        prefs.local.minutes = n;
        assert_eq!(check(prefs), valid);
        prefs.local.minutes = 5;
    }
}
