//! The window sends selections once, then only the original operation ID to confirm.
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
    click(app, "Commit (1)");
    click(app, "Stage all (1)");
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
fn one_confirmation_applies_only_the_shown_plan_then_refreshes_on_failure() {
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
            watch: None,
        })),
    );
    app.frame(FrameIn::idle().after(31.));
    assert!(
        app.take_sent().is_empty(),
        "automatic refresh must wait for review"
    );
    click(&mut app, "Stage now");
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
    let out = app.frame(FrameIn::idle());
    text(&out, "The index changed.");
    assert_eq!(read_sent(&app).1, GitQuery::Refresh);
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
    click(&mut app, "Commit (1)");
    app.take_sent();
    app.frame(FrameIn::idle().after(31.));
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::GitRead { .. }))
    );
    click(&mut app, "Stage all (1)");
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
    let title = text(&out, "Index → Working tree  ·  src").1;
    let copy = text(&out, "Copy").1;
    assert!(copy.left() > title.right());
    assert!(
        (copy.center().y - title.center().y).abs() < 5.,
        "{copy:?} {title:?}"
    );
}

#[test]
fn background_fetch_waits_five_minutes_after_consent_and_skips_an_unfocused_tab() {
    let mut app = ready();
    app.git.views.get_mut(&TabId(9)).expect("tab").refresh_at = 800.;
    let origin = WireText::cut("origin");
    app.git_action(write::Intent::Background(Some(origin.clone())).into(), 5.);
    let (request, _, cmd) = action(&app);
    assert_eq!(cmd, Command::Watch(origin.clone()));
    app.frame(FrameIn::idle().at(80.));
    event(
        &mut app,
        request,
        Event::Finished(Box::new(Outcome {
            watch: Some(origin),
            success: true,
            ..Outcome::default()
        })),
    );
    app.frame(FrameIn::idle().at(82.));
    app.frame(FrameIn::idle().at(320.));
    assert!(
        app.take_sent().is_empty(),
        "no early tick after a long review"
    );
    app.frame(FrameIn::idle().at(400.).focused(false));
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::GitAction { .. }))
    );
    app.frame(FrameIn::idle().at(410.));
    let (tick, _, cmd) = action(&app);
    assert_eq!(cmd, Command::Tick);
    event(
        &mut app,
        tick,
        Event::Finished(Box::new(Outcome {
            success: true,
            ..Outcome::default()
        })),
    );
    app.git_action(write::Intent::Background(None).into(), 411.);
    assert_eq!(action(&app).2, Command::Stop);
    app.frame(FrameIn::idle().at(730.));
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::GitAction { .. }))
    );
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
            watch: None,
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

#[test]
fn only_the_visible_snapshot_schedules_an_early_read_after_external_edits() {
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
fn forgetting_a_repository_stops_the_watch_even_if_the_same_path_is_approved_again() {
    let mut app = ready();
    let ws = app.git.workspace.expect("attached");
    let tab = TabId(9);
    let key = (ws, tab, WirePath::new("/repo"));
    app.git.edits.entry(key.clone()).or_default().background = Some(WireText::cut("origin"));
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
    assert!(app.git.edits[&key].background.is_none());
}
