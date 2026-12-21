use super::*;

#[test]
fn rebase_respects_branch_protection_and_fast_forward_refuses_divergence() {
    let repo = Fixture::diverged();
    let old = repo.git(&["rev-parse", "HEAD"]);
    let rejected = repo.start(Mode::Rebase, &["incoming"]).unwrap_err();
    assert!(rejected.message.to_lowercase().contains("protected"));
    assert!(repo.start(Mode::FastForward, &["incoming"]).is_err());
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), old);
    assert!(repo.board().ongoing.is_none());
}

#[test]
fn an_external_edit_after_abort_preview_cannot_be_discarded() {
    let repo = Fixture::diverged();
    repo.conflict(&["merge", "incoming"]);
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let base = basis(&board);
    let request = wire(Request::Transition(Action::Abort));
    let Prepared::Confirm(plan) = prepare(&repo.reader, &id, &base, &request).unwrap() else {
        panic!()
    };
    assert!(plan.destructive && plan.description.contains("file"));
    fs::write(repo.dir.join("file"), "new edit").unwrap();
    assert!(apply(&repo.reader, &id, &base, &request, &plan).is_err());
    assert_eq!(repo.file(), "new edit");
    assert_eq!(repo.board().ongoing.unwrap().kind, Kind::Merge);
}

#[test]
fn squash_has_no_fake_sequencer_controls() {
    let repo = Fixture::diverged();
    let _ = repo.start(Mode::Squash, &["incoming"]);
    let state = repo.board().ongoing.unwrap();
    assert_eq!(state.kind, Kind::Squash);
    for action in [Action::Abort, Action::Skip, Action::Continue] {
        assert!(!state.permits(action));
    }
}

#[test]
fn cherry_pick_and_revert_continue_after_user_resolves_the_current_step() {
    for mode in [Mode::CherryPick, Mode::Revert] {
        let repo = Fixture::diverged();
        let _ = repo.start(mode, &["incoming"]);
        let data = repo.inspect(b"file");
        repo.resolve(&data.guard, Resolution::Save("chosen result\n".into()))
            .unwrap();
        repo.resolve(&repo.inspect(b"file").guard, Resolution::Mark)
            .unwrap();
        repo.execute(Request::Transition(Action::Continue)).unwrap();
        assert!(repo.board().ongoing.is_none());
        assert_eq!(repo.git(&["show", "HEAD:file"]), "chosen result");
    }
}

#[test]
fn external_merge_offers_abort_but_no_skip_and_refuses_early_continue() {
    let repo = Fixture::diverged();
    let head = repo.git(&["rev-parse", "HEAD"]);
    repo.conflict(&["merge", "incoming"]);
    let state = repo.board().ongoing.unwrap();
    assert_eq!(state.kind, Kind::Merge);
    assert!(!state.permits(Action::Skip));
    for action in [Action::Skip, Action::Continue] {
        assert!(repo.execute(Request::Transition(action)).is_err());
    }
    repo.execute(Request::Transition(Action::Abort)).unwrap();
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert!(repo.board().ongoing.is_none());
    assert_eq!(repo.file(), "current\n");
}

#[test]
fn rebase_reverses_the_usual_roles_and_allows_abort_or_continue() {
    for action in [Action::Abort, Action::Continue, Action::Skip] {
        let repo = Fixture::diverged();
        let head = repo.git(&["rev-parse", "HEAD"]);
        repo.conflict(&["rebase", "incoming"]);
        let state = repo.board().ongoing.unwrap();
        assert_eq!(state.kind, Kind::Rebase);
        assert_eq!(state.progress, Some((1, 1)));
        assert_eq!(state.target, Some(head.clone()));
        if action == Action::Continue {
            let details = repo.inspect(b"file");
            assert_eq!(
                details.stages[1].as_ref().unwrap().body,
                Body::Text("incoming\n".into())
            );
            assert_eq!(
                details.stages[2].as_ref().unwrap().body,
                Body::Text("current\n".into())
            );
            repo.resolve(&details.guard, Resolution::Take(Side::Incoming))
                .unwrap();
            repo.resolve(&repo.inspect(b"file").guard, Resolution::Mark)
                .unwrap();
        }
        repo.execute(Request::Transition(action)).unwrap();
        assert!(repo.board().ongoing.is_none());
        assert!(repo.board().operation.is_none());
        assert_eq!(repo.git(&["branch", "--show-current"]), "main");
        assert_eq!(
            repo.git(&["rev-parse", "HEAD"]) == head,
            action == Action::Abort
        );
        assert_eq!(
            repo.file(),
            if action == Action::Skip {
                "incoming\n"
            } else {
                "current\n"
            }
        );
    }
}

#[test]
fn fast_forward_squash_and_rebase_are_explicit_and_different() {
    for mode in [Mode::FastForward, Mode::Squash, Mode::Rebase, Mode::Merge] {
        let repo = Fixture::new();
        repo.commit("base");
        repo.git(&["switch", "-c", "incoming"]);
        repo.commit("incoming");
        repo.git(&["switch", "main"]);
        let old = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["switch", "-c", "review"]);
        repo.start(mode, &["incoming"]).unwrap();
        assert_eq!(repo.file(), "incoming\n");
        let same = repo.git(&["rev-parse", "HEAD"]) == old;
        assert_eq!(same, mode == Mode::Squash);
    }
}

#[test]
fn sequenced_revert_or_pick_can_pause_skip_and_abort() {
    for mode in [Mode::CherryPick, Mode::Revert] {
        let repo = Fixture::diverged();
        repo.git(&["switch", "incoming"]);
        repo.commit("second");
        repo.git(&["switch", "main"]);
        let old = repo.git(&["rev-parse", "HEAD"]);
        let refs = if mode == Mode::CherryPick {
            ["incoming~1", "incoming"]
        } else {
            ["incoming", "incoming~1"]
        };
        let _ = repo.start(mode, &refs);
        let state = repo.board().ongoing.unwrap();
        assert_eq!(state.remaining, Some(2));
        assert_eq!(
            state.kind,
            if mode == Mode::Revert {
                Kind::Revert
            } else {
                Kind::CherryPick
            }
        );
        let _ = repo.execute(Request::Transition(Action::Skip));
        assert_eq!(repo.board().ongoing.unwrap().remaining, Some(1));
        repo.execute(Request::Transition(Action::Abort)).unwrap();
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), old);
        assert!(repo.board().ongoing.is_none());
    }
}

#[test]
fn malformed_state_and_old_squash_messages_never_offer_git_transitions() {
    let repo = Fixture::new();
    repo.commit("base");
    fs::write(repo.dir.join(".git/SQUASH_MSG"), "old message").unwrap();
    assert!(repo.board().ongoing.is_none());
    fs::create_dir(repo.dir.join(".git/rebase-merge")).unwrap();
    let pending = repo.board().ongoing.unwrap();
    assert_eq!(pending.kind, Kind::Unsupported);
    assert!(!pending.permits(Action::Abort));
}

#[test]
fn selected_commits_are_picked_and_reverted_in_the_requested_order() {
    let repo = Fixture::new();
    repo.commit("base");
    repo.git(&["switch", "-c", "incoming"]);
    repo.commit("first");
    repo.commit("second");
    repo.git(&["switch", "main"]);
    repo.start(Mode::CherryPick, &["incoming~1", "incoming"])
        .unwrap();
    assert_eq!(repo.file(), "second\n");
    assert_eq!(repo.git(&["log", "--format=%s", "-2"]), "second\nfirst");
    repo.start(Mode::Revert, &["HEAD", "HEAD~1"]).unwrap();
    assert_eq!(repo.file(), "base\n");
}

#[test]
fn git_apply_mail_is_distinct_from_an_ordinary_apply_rebase() {
    let repo = Fixture::diverged();
    repo.conflict(&["rebase", "--apply", "incoming"]);
    let state = repo.board().ongoing.unwrap();
    assert_eq!(state.kind, Kind::Rebase);
    assert_eq!(state.progress, Some((1, 1)));
    repo.execute(Request::Transition(Action::Abort)).unwrap();
    let paused = repo.dir.join(".git/rebase-apply");
    fs::create_dir(&paused).unwrap();
    fs::write(paused.join("applying"), "").unwrap();
    assert_eq!(repo.board().ongoing.unwrap().kind, Kind::Unsupported);
}

#[test]
fn review_exposes_original_rebased_tip_and_refuses_external_branch_changes() {
    let repo = Fixture::diverged();
    let original = repo.git(&["rev-parse", "HEAD"]);
    let onto = repo.git(&["rev-parse", "incoming"]);
    repo.conflict(&["rebase", "incoming"]);
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let request = wire(Request::Transition(Action::Abort));
    let Prepared::Confirm(plan) = prepare(&repo.reader, &id, &basis(&board), &request).unwrap()
    else {
        panic!()
    };
    assert!(plan.destructive && plan.description.contains("refs/heads/main"));
    assert!(plan.description.contains(&original) && plan.description.contains(&onto));
    repo.git(&["update-ref", "refs/heads/main", &onto, &original]);
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    assert!(prepare(&repo.reader, &id, &basis(&board), &request).is_err());
    assert_eq!(repo.git(&["rev-parse", "refs/heads/main"]), onto);
    assert_eq!(repo.board().ongoing.unwrap().kind, Kind::Rebase);
}
