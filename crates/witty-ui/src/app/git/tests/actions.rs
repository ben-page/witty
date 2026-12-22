//! The window sends selections once, then only the original operation ID to confirm.
//! The `selection` tests cover Working Copy gestures and confirmation boundaries.
mod selection;
use super::*;
use witty_protocol::write::{Command, Event, Outcome, Request, Review, stage};

fn ready() -> ClientApp {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().cloned().expect("workspace");
    ws.tabs.try_push(tab(9)).expect("room");
    ws.active_tab = 1;
    app.show(ws);
    let view = app.git.views.get_mut(&TabId(9)).expect("view");
    view.receive(2, &GitQuery::Refresh, files(&["src"]));
    view.next_read(0., true);
    view.refresh_at = 30.;
    app.git.serial = 2;
    app.frame(FrameIn::idle());
    app.take_sent();
    app
}

fn action(app: &ClientApp) -> (u64, u64, Command) {
    let mut actions = app.take_sent().into_iter().filter_map(|m| match m {
        ClientMsg::GitAction {
            tab: TabId(9),
            request,
            generation,
            command,
            ..
        } => Some((request, generation, *command)),
        _ => None,
    });
    let first = actions.next().expect("one Git action");
    assert!(actions.next().is_none());
    first
}

fn stage(app: &mut ClientApp) -> u64 {
    click(app, "Stage all");
    let (request, generation, command) = action(app);
    assert_eq!(generation, 2);
    assert!(matches!(command,Command::Prepare(Request::Stage(r))
        if matches!(*r,stage::Request::Files{action:stage::Action::Stage,..})));
    request
}

fn event(app: &mut ClientApp, request: u64, event: Event) {
    app.handle(ServerMsg::GitEvent {
        workspace: app.git.workspace.expect("workspace"),
        tab: TabId(9),
        request,
        operation: 55,
        event: Box::new(event),
    });
}

#[test]
fn staging_applies_the_prepared_operation_without_a_dialog_and_refreshes_on_failure() {
    let mut app = ready();
    let request = stage(&mut app);
    event(
        &mut app,
        request,
        Event::Review(Box::new(Review {
            folder: WirePath::new("/repo").expect("path"),
            title: WireText::cut("Update index"),
            description: WireText::cut("src"),
            confirm: WireText::cut("Stage now"),
            destructive: false,
        })),
    );
    app.frame(FrameIn::idle().after(31.));
    assert_eq!(action(&app), (request, 2, Command::Confirm(55)));
    event(
        &mut app,
        request,
        Event::Finished(Box::new(Outcome {
            message: WireText::cut("The index changed."),
            refresh: true,
            ..Outcome::default()
        })),
    );
    app.frame(FrameIn::idle()); // The modal sizes itself before painting.
    let out = app.frame(FrameIn::idle());
    text(&out, "The index changed.");
    text(&out, "Git could not finish");
    assert_eq!(read_sent(&app).1, GitQuery::Refresh);
}

#[test]
fn a_successful_edit_refreshes_without_moving_the_file_list() {
    let mut app = ready();
    let top = text(&app.frame(FrameIn::idle()), "Stage all").1.top();
    let request = stage(&mut app);
    event(
        &mut app,
        request,
        Event::Finished(Box::new(Outcome {
            message: WireText::cut("Staged 1 file"),
            success: true,
            refresh: true,
            ..Outcome::default()
        })),
    );
    let frame = app.frame(FrameIn::idle());
    assert_eq!(read_sent(&app).1, GitQuery::Refresh);
    assert!(!crate::app::test_support::shapes(&frame).into_iter().any(
        |s| matches!(s, egui::Shape::Text(t) if matches!(t.galley.text(), "Dismiss" | "Staged 1 file"))
    ));
    assert!((text(&frame, "Stage all").1.top() - top).abs() < 1.);
    click(&mut app, "More");
    click(&mut app, "Last Git result…");
    text(&app.frame(FrameIn::idle()), "Staged 1 file");
}

#[test]
fn listing_locks_shows_the_requested_report_even_when_no_files_are_locked() {
    use witty_protocol::write::extensions::{Lfs, Request};
    let mut app = ready();
    app.git_action(
        write::Intent::Extensions(Request::Lfs(WireText::cut("origin"), Lfs::Locks)).into(),
        1.,
    );
    let request = action(&app).0;
    event(
        &mut app,
        request,
        Event::Finished(Box::new(Outcome {
            message: WireText::cut("Git LFS locks: 0"),
            success: true,
            ..Outcome::default()
        })),
    );
    app.frame(FrameIn::idle());
    let frame = app.frame(FrameIn::idle());
    text(&frame, "Git completed");
    text(&frame, "Git LFS locks: 0");
}

#[test]
fn drafts_stay_with_their_worktree_and_end_with_their_tab() {
    let mut app = ready();
    let mut ws = app.mirror.workspace().cloned().expect("workspace");
    let tab = TabId(9);
    app.git.test_risks(tab, true, false);
    let old = ws.tabs[1].clone();
    let mut sibling = old.clone();
    if let TabContentView::Git { folder, .. } = &mut sibling.content {
        *folder = WirePath::new("/other");
    }
    ws.tabs = [ws.tabs[0].clone(), sibling].into();
    app.show(ws.clone());
    assert!(app.git.risks(Some(&[tab])).0);
    assert!(
        !app.git
            .edits
            .get(&(ws.id, tab, WirePath::new("/other")))
            .is_some_and(write::State::dirty)
    );
    ws.tabs = [ws.tabs[0].clone(), old].into();
    app.show(ws.clone());
    assert!(app.git.edits[&(ws.id, tab, WirePath::new("/repo"))].dirty());
    ws.active_tab = 0;
    ws.tabs = [ws.tabs[0].clone()].into();
    app.show(ws);
    assert_eq!(app.git.risks(None), (false, false));
}

#[test]
fn the_open_action_menu_keeps_the_current_rows_until_the_user_decides() {
    let mut app = ready();
    let out = app.frame(FrameIn::idle());
    let pos = crate::app::test_support::shapes(&out)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == "src" => {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .expect("staged file");
    super::sidebar::point(&mut app, pos, egui::PointerButton::Secondary);
    text(&app.frame(FrameIn::idle()), "Unstage file");
    app.take_sent();
    app.frame(FrameIn::idle().after(31.));
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::GitRead { .. }))
    );
    click(&mut app, "Unstage file");
    assert_eq!(action(&app).1, 2);
}

#[test]
fn working_buttons_name_the_whole_file_and_leave_the_heading_to_the_left() {
    let mut app = ready();
    let view = app.git.views.get_mut(&TabId(9)).expect("tab");
    view.choose(&GitQuery::File {
        row: 0,
        staged: false,
    });
    let out = app.frame(FrameIn::idle().screen(window(1280., 850.)));
    text(&out, "Stage file");
    let title = text(&out, "Index to Working tree  ·  src").1;
    let copy = text(&out, "Copy").1;
    assert!(copy.left() > title.right());
    assert!(
        (copy.center().y - title.center().y).abs() < 5.,
        "{copy:?} {title:?}"
    );
}

#[test]
fn inspecting_remotes_keeps_the_last_result() {
    let mut app = ready();
    let request = stage(&mut app);
    event(
        &mut app,
        request,
        Event::Finished(Box::new(Outcome {
            success: true,
            message: WireText::cut("Staged"),
            ..Default::default()
        })),
    );
    app.git_action(
        write::Intent::Remote(witty_protocol::write::remote::Request::Inspect).into(),
        5.,
    );
    assert!(app.git.edits.values().any(|s| {
        s.outcome
            .as_ref()
            .is_some_and(|out| out.message == "Staged")
    }));
}

#[test]
fn a_new_repo_result_is_recoverable_without_refreshing_the_empty_picker() {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().cloned().expect("workspace");
    let mut picker = tab(9);
    if let TabContentView::Git { folder, .. } = &mut picker.content {
        *folder = None;
    }
    ws.tabs.try_push(picker).expect("room");
    ws.active_tab = 1;
    let workspace = ws.id;
    app.show(ws);
    app.frame(FrameIn::idle());
    new_target(&mut app, workspace);
    let (request, _, cmd) = action(&app);
    assert_eq!(cmd, Command::Recover);
    event(
        &mut app,
        request,
        Event::Finished(Box::new(Outcome {
            open: WirePath::new("/fresh"),
            success: true,
            refresh: true,
            ..Outcome::default()
        })),
    );
    app.frame(FrameIn::idle());
    let frame = app.frame(FrameIn::idle());
    text(&frame, "Open in Next Tab");
    assert!(
        app.take_sent().is_empty(),
        "an empty picker has no repository to refresh"
    );
    assert!(app.git.views[&TabId(9)].queued.is_none());
}

#[test]
fn declining_a_review_keeps_the_form_without_a_failure_dialog() {
    let mut app = ready();
    click(&mut app, "Discard file changes…");
    let request = action(&app).0;
    event(
        &mut app,
        request,
        Event::Review(Box::new(Review {
            folder: WirePath::new("/repo").expect("path"),
            title: WireText::cut("Discard edits"),
            description: WireText::cut("src"),
            confirm: WireText::cut("Discard now"),
            destructive: true,
        })),
    );
    app.frame(FrameIn::idle());
    click(&mut app, "Cancel");
    assert_eq!(action(&app).2, Command::Cancel(55));
    event(&mut app, request, Event::Finished(Box::default()));
    assert!(
        !app.git
            .edits
            .values()
            .any(|s| s.show_details || s.outcome.is_some())
    );
}

fn hidden_with_diff() -> (ClientApp, WorkspaceView) {
    let mut app = ready();
    let ws = app.mirror.workspace().cloned().expect("workspace");
    let mut away = ws.clone();
    away.active_tab = 0;
    let view = app.git.views.get_mut(&TabId(9)).expect("view");
    view.preview = Some(diff::Patch::new(
        "diff --git a/file b/file\n@@ -1 +1 @@\n-before\n+after\n".into(),
        false,
    ));
    view.patch_id = Some(3);
    app.frame(FrameIn::idle().at(26.));
    app.show(away);
    (app, ws)
}

#[test]
fn quick_return_keeps_the_diff_and_refresh_deadline() {
    let (mut app, ws) = hidden_with_diff();
    app.frame(FrameIn::idle().at(27.));
    app.show(ws);
    let out = app.frame(FrameIn::idle().at(28.));
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::GitRead { .. }))
    );
    visible_patch(&out);
    assert_eq!(app.git.views[&TabId(9)].patch_id, Some(3));

    app.frame(FrameIn::idle().at(30.1));
    assert_eq!(read_sent(&app).1, GitQuery::Refresh);
}

#[test]
fn returning_after_two_minutes_keeps_the_diff_visible_until_replaced() {
    let (mut app, ws) = hidden_with_diff();
    app.frame(FrameIn::idle().at(146.));
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::GitRead { .. }))
    );
    let workspace = ws.id;
    let tab = TabId(9);
    app.show(ws);
    visible_patch(&app.frame(FrameIn::idle().at(146.1)));
    let (request, query) = read_sent(&app);
    assert_eq!(query, GitQuery::Refresh);
    app.handle(ServerMsg::GitResult {
        workspace,
        tab,
        request,
        answer: files(&["src"]),
    });
    visible_patch(&app.frame(FrameIn::idle().at(146.2)));
    let (request, query) = read_sent(&app);
    assert_eq!(
        query,
        GitQuery::File {
            row: 0,
            staged: false
        }
    );
    app.handle(ServerMsg::GitResult {
        workspace,
        tab,
        request,
        answer: GitAnswer::Preview {
            text: WireText::cut("diff --git a/file b/file\n@@ -1 +1 @@\n-before\n+updated\n"),
            truncated: false,
        },
    });
    visible_patch(&app.frame(FrameIn::idle().at(146.3)));
    assert_eq!(
        app.git.views[&tab].patch_id, None,
        "old diff must not target new lines"
    );
    wait_for_patch(&mut app);
    assert_eq!(app.git.views[&tab].patch_id, Some(request));
    text(
        &app.frame(FrameIn::idle().at(147.)),
        "          1   +updated",
    );
}

#[test]
fn hidden_changes_wait_for_return_and_expiry_discards_only_the_matching_snapshot() {
    let mut app = ready();
    let ws = app.mirror.workspace().cloned().expect("workspace");
    let mut away = ws.clone();
    away.active_tab = 0;
    let tab = TabId(9);
    let expired = |generation| ServerMsg::GitExpired {
        workspace: ws.id,
        tab,
        generation,
    };
    app.frame(FrameIn::idle().at(26.));
    app.show(away.clone());
    app.handle(expired(1));
    app.handle(ServerMsg::GitChanged {
        workspace: ws.id,
        tab,
        generation: 2,
    });
    app.frame(FrameIn::idle().at(27.));
    assert!(app.git.views[&tab].board.is_some());
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::GitRead { .. }))
    );
    app.show(ws.clone());
    app.frame(FrameIn::idle().at(27.1));
    let (request, query) = read_sent(&app);
    assert_eq!(query, GitQuery::Refresh);
    app.handle(ServerMsg::GitResult {
        workspace: ws.id,
        tab,
        request,
        answer: files(&["new"]),
    });
    app.show(away);
    app.handle(expired(2));
    assert!(app.git.views[&tab].board.is_some());
    app.handle(expired(request));
    assert!(app.git.views[&tab].board.is_none());
    app.show(ws);
    app.frame(FrameIn::idle().at(33.));
    assert_eq!(read_sent(&app).1, GitQuery::Refresh);
}

#[test]
fn only_the_current_snapshot_schedules_an_early_read_after_external_edits() {
    let mut app = ready();
    let workspace = app.git.workspace.expect("attached");
    let changed = |generation| ServerMsg::GitChanged {
        workspace,
        tab: TabId(9),
        generation,
    };
    app.frame(FrameIn::idle().at(26.));
    app.handle(changed(1));
    app.frame(FrameIn::idle().at(27.));
    assert!(app.take_sent().is_empty(), "stale checkout");
    app.handle(changed(2));
    app.frame(FrameIn::idle().at(27.05));
    assert!(app.take_sent().is_empty(), "collect the burst");
    app.frame(FrameIn::idle().at(27.5));
    assert_eq!(read_sent(&app).1, GitQuery::Refresh);
    app.handle(changed(2));
    app.frame(FrameIn::idle().at(28.));
    assert!(app.take_sent().is_empty(), "one active read is enough");
}

#[test]
fn forgetting_a_repository_clears_the_board() {
    let mut app = ready();
    let ws = app.git.workspace.expect("attached");
    let tab = TabId(9);
    app.git
        .views
        .get_mut(&tab)
        .expect("view")
        .start(9, &GitQuery::Forget, 6.);
    app.git.result(
        ws,
        tab,
        9,
        GitAnswer::Approval(witty_protocol::WireVec::default()),
    );
    assert!(app.git.views[&tab].board.is_none());
}

#[test]
fn working_copy_keeps_both_lists_and_the_message_editor_in_reach() {
    let mut app = ready();
    for (width, height) in [
        (1280., 850.),
        (890., 650.),
        (620., 550.),
        (420., 560.),
        (340., 480.),
    ] {
        let screen = window(width, height);
        app.frame(FrameIn::idle().screen(screen));
        let out = app.frame(FrameIn::idle().screen(screen));
        let rect = |s| text(&out, s).1;
        let top = rect("Unstaged   1");
        let bottom = rect("Staged   1");
        assert!(top.bottom() + 25. < bottom.top());
        assert!(rect("Stage all").left() > top.right());
        assert!(rect("Unstage all").left() > bottom.right());
        let commit = rect("Commit (1)…");
        let stash = rect("Stash…");
        assert!(
            commit.left() > stash.right() && stash.top() > rect("Summary").bottom(),
            "{width} {commit:?} {stash:?}"
        );
        assert!(
            screen.contains_rect(commit) && screen.contains_rect(stash),
            "{width} {commit:?} {stash:?}"
        );
        if width >= 620. {
            assert!(rect("Summary").left() > bottom.right());
        } else {
            assert!(rect("Summary").top() > bottom.bottom());
        }
    }
}

#[test]
fn staging_and_stashing_have_separate_entry_points() {
    let mut app = ready();
    click(&mut app, "Stash…");
    app.frame(FrameIn::idle());
    text(&app.frame(FrameIn::idle()), "Stash changes");
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::GitAction { .. }))
    );
    let mut app = ready();
    click(&mut app, "Summary");
    app.frame(FrameIn::new(vec![crate::test_events::text(
        "Draft from Working Copy",
    )]));
    click(&mut app, "Commit (1)…");
    assert!(
        matches!(action(&app).2,Command::Prepare(Request::Stage(r)) if matches!(*r,stage::Request::Compose{..}))
    );
    app.frame(FrameIn::idle());
    text(&app.frame(FrameIn::idle()), "Draft from Working Copy");
}

#[test]
fn folders_collapse_independently_and_keep_the_original_status_row() {
    let mut app = ready();
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    view.receive(3, &GitQuery::Refresh, files(&["plain", "src/lib.rs"]));
    view.next_read(0., true);
    view.refresh_at = 60.;
    app.git.serial = 3;
    let out = app.frame(FrameIn::idle());
    let staged = text(&out, "Staged   2").1.top();
    assert!(text(&out, "lib.rs").1.top() < staged);
    click(&mut app, "src");
    let out = app.frame(FrameIn::idle());
    assert!(text(&out, "lib.rs").1.top() > staged);
    click(&mut app, "lib.rs");
    assert_eq!(
        read_sent(&app).1,
        GitQuery::File {
            row: 1,
            staged: true
        }
    );
}

#[test]
fn conflicted_file_explains_rebase_sides_and_resolves_the_selected_row() {
    use witty_protocol::write::integration::{Kind, Ongoing, Request as Integration};
    let mut app = ready();
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    let GitAnswer::Snapshot(mut data) = files(&["first", "second"]) else {
        panic!()
    };
    for file in &mut data.files {
        file.conflict = true;
        file.xy = *b"UU";
    }
    data.ongoing = Some(Ongoing {
        kind: Kind::Rebase,
        target: None,
        progress: Some((1, 3)),
        remaining: None,
        unresolved: true,
    });
    view.receive(3, &GitQuery::Refresh, GitAnswer::Snapshot(data));
    view.choose(&GitQuery::File {
        row: 1,
        staged: false,
    });
    view.next_read(0., true);
    view.refresh_at = 60.;
    app.git.serial = 3;
    app.frame(FrameIn::idle());
    let out = app.frame(FrameIn::idle());
    text(&out, "Current · rebased work");
    text(&out, "Incoming · replayed commit");
    text(&out, "2 conflicts");
    text(&out, "Abort…");
    click(&mut app, "Resolve…");
    assert!(
        matches!(action(&app).2,Command::Prepare(Request::Integration(r)) if matches!(*r,Integration::Open(path) if path.index==1 && path.request==3))
    );
}

#[test]
fn compact_file_rows_and_flat_list_keep_the_original_file_identity() {
    let mut app = ready();
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    view.receive(
        3,
        &GitQuery::Refresh,
        files(&["lib/first.rs", "lib/next.rs"]),
    );
    view.next_read(0., true);
    view.refresh_at = 60.;
    app.git.serial = 3;
    let out = app.frame(FrameIn::idle());
    let step = text(&out, "next.rs").1.top() - text(&out, "first.rs").1.top();
    assert!((step - 22.).abs() < 0.5, "row pitch {step}");
    click(&mut app, "List");
    click(&mut app, "lib/next.rs");
    assert_eq!(
        read_sent(&app).1,
        GitQuery::File {
            row: 1,
            staged: false
        }
    );
}

#[test]
fn rejected_publication_offers_a_reviewed_fetch_before_comparing() {
    use witty_protocol::write::remote::{Mode, Request as Remote};
    let mut app = ready();
    app.git_action(
        write::Intent::Remote(Remote::Push {
            name: WireText::cut("team"),
            source: WireText::cut("main"),
            destination: WireText::cut("topic"),
            mode: Mode::Publish,
            tag: false,
            track: false,
        })
        .into(),
        1.,
    );
    let request = action(&app).0;
    event(
        &mut app,
        request,
        Event::Finished(Box::new(Outcome {
            message: WireText::cut("Fetch and compare first."),
            ..Outcome::default()
        })),
    );
    app.frame(FrameIn::idle());
    click(&mut app, "Fetch and compare");
    let (fetch, _, command) = action(&app);
    assert!(
        matches!(command,Command::Prepare(Request::Remote(r)) if matches!(*r,Remote::Fetch{ref name,prune:false} if name=="team"))
    );

    event(
        &mut app,
        fetch,
        Event::Finished(Box::new(Outcome {
            success: true,
            refresh: true,
            ..Outcome::default()
        })),
    );
    app.frame(FrameIn::idle());
    let (read, query) = read_sent(&app);
    assert_eq!(query, GitQuery::Refresh);
    let mut data = GitSnapshot::default();
    for (kind, name, ch) in [
        (witty_protocol::GitRefKind::Branch, "main", "a"),
        (witty_protocol::GitRefKind::RemoteBranch, "team/topic", "b"),
    ] {
        data.references
            .try_push(witty_protocol::GitReference {
                kind,
                name: WireText::cut(name),
                oid: Some(WireText::cut(ch.repeat(40))),
            })
            .unwrap();
    }
    app.handle(ServerMsg::GitResult {
        workspace: app.git.workspace.unwrap(),
        tab: TabId(9),
        request: read,
        answer: GitAnswer::Snapshot(Box::new(data)),
    });
    app.frame(FrameIn::idle());
    app.frame(FrameIn::idle()); // History loads the selected comparison on entry.
    let GitQuery::Compare(range) = read_sent(&app).1 else {
        panic!()
    };
    assert_eq!(range.range.from.as_deref(), Some("a".repeat(40).as_str()));
    assert_eq!(range.range.to.as_str(), "b".repeat(40));
}

#[test]
fn retry_a_profile_rechecks_the_checkout_without_repeating_the_git_write() {
    use witty_protocol::{GitRefKind, GitReference, GitWorktree, write::manage};
    let mut app = ready();
    let tab = TabId(9);
    let workspace = app.git.workspace.unwrap();
    let path = WirePath::new("/agent").unwrap();
    let mut profile = witty_config::Profile::default();
    profile.name = "Editor".into();
    app.settings.get_mut().profiles = vec![profile.clone()];
    let view = app.git.views.get_mut(&tab).unwrap();
    let data = &mut view.board.as_mut().unwrap().data;
    data.references = [GitReference {
        kind: GitRefKind::Branch,
        name: WireText::cut("feature"),
        oid: Some(WireText::cut("a".repeat(40))),
    }]
    .into();
    let mut checked = data.clone();
    checked.worktrees = [GitWorktree {
        path: path.clone(),
        branch: WireText::cut("feature"),
        locked: false,
        prunable: false,
    }]
    .into();
    let state = app
        .git
        .edits
        .get_mut(&(workspace, tab, view.folder.clone()))
        .unwrap();
    state.manage.draft.choose(&profile, None);
    app.git_action(
        write::Intent::Manage(manage::Request::Add {
            row: 0,
            path: path.clone(),
            local: None,
        })
        .into(),
        1.,
    );
    let request = action(&app).0;
    event(
        &mut app,
        request,
        Event::Review(Box::new(Review {
            folder: WirePath::new("/repo").unwrap(),
            title: WireText::cut("Create linked worktree"),
            description: WireText::cut("/agent"),
            confirm: WireText::cut("Create"),
            destructive: false,
        })),
    );
    app.frame(FrameIn::idle());
    click(&mut app, "Create");
    assert_eq!(action(&app).2, Command::Confirm(55));
    event(
        &mut app,
        request,
        Event::Finished(Box::new(Outcome {
            success: true,
            refresh: true,
            open: Some(path.clone()),
            ..Outcome::default()
        })),
    );
    app.frame(FrameIn::idle());
    for attempt in 0..2 {
        if attempt == 1 {
            click(&mut app, "Retry Editor");
        }
        let (refresh, query) = read_sent(&app);
        assert_eq!(query, GitQuery::Refresh);
        app.handle(ServerMsg::GitResult {
            workspace,
            tab,
            request: refresh,
            answer: GitAnswer::Snapshot(checked.clone()),
        });
        app.frame(FrameIn::idle());
        app.frame(FrameIn::idle());
        let sent = app.take_sent();
        assert!(
            !sent
                .iter()
                .any(|m| matches!(m, ClientMsg::GitAction { .. }))
        );
        let launches: Vec<_> = sent
            .iter()
            .filter_map(|m| match m {
                ClientMsg::Launch { spec, .. } => Some(spec),
                _ => None,
            })
            .collect();
        assert_eq!(launches.len(), 1, "{sent:?}");
        assert_eq!(launches[0].profile.as_str(), "Editor");
        assert_eq!(launches[0].cwd, LaunchCwd::Path(path.clone()));
    }
}
