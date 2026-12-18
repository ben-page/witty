use super::*;

#[test]
fn buttons_follow_the_operation_and_conflict_state() {
    for kind in [Kind::Merge, Kind::Rebase, Kind::CherryPick, Kind::Revert] {
        let mut state = Ongoing {
            kind,
            unresolved: true,
            ..Ongoing::default()
        };
        assert!(!state.permits(Action::Continue));
        assert!(state.permits(Action::Abort));
        assert_eq!(state.permits(Action::Skip), kind != Kind::Merge);
        state.unresolved = false;
        assert!(state.permits(Action::Continue));
    }
    for kind in [Kind::Stash, Kind::Squash, Kind::Unmerged, Kind::Unsupported] {
        for action in [Action::Continue, Action::Skip, Action::Abort] {
            assert!(
                !Ongoing {
                    kind,
                    ..Ongoing::default()
                }
                .permits(action)
            );
        }
    }
}

#[test]
fn integration_targets_are_exact_and_ordered_only_for_sequences() {
    let mut start = Start {
        mode: Mode::Merge,
        targets: vec!["a".repeat(40)],
        mainline: None,
    };
    assert!(start.valid());
    start.targets.push("b".repeat(40));
    assert!(!start.valid());
    start.mode = Mode::Revert;
    assert!(start.valid());
    start.mainline = Some(0);
    assert!(!start.valid());
    start.mainline = Some(1);
    assert!(start.valid());
    start.targets[1] = "HEAD".into();
    assert!(!start.valid());
    start.targets[1] = "a".repeat(40);
    assert!(!start.valid());
    start.targets.clear();
    assert!(!start.valid());
}

#[test]
fn private_guards_and_drafts_never_format_their_contents() {
    let ticket = Ticket {
        path: b"private".to_vec(),
        proof: vec![1, 2, 3],
    };
    assert_eq!(format!("{ticket:?}"), "Ticket(..)");
    let draft = Resolution::Save("secret".into());
    assert!(!format!("{draft:?}").contains("secret"));
    let body = Body::Text("secret".into());
    assert!(!format!("{body:?}").contains("secret"));
}
