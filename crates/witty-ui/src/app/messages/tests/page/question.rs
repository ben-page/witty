//! The question whether two agents may go on, as the page shows it, and the way to the terminal that asks it.

use super::*;

#[test]
fn it_works_in_a_window_with_no_workspace() {
    let mut app = ClientApp::for_test();
    crate::chrome::install_fonts(&app.ctx);
    app.settle();
    app.empty = EmptyWindow::new(&AttachTo::Overview);
    app.open_overview(witty_protocol::OverviewRequest::Show);
    let mut app = opened(app, talks(), vec![asking(1, 2, 1)]);
    let mut view = all_on(&app);
    view.workspaces
        .iter_mut()
        .for_each(|w| w.window = Some(WindowId::from(7)));
    app.overview_view(view);
    assert_eq!(listed(&mut app, WIDE), [FIRST, SECOND, THIRD]);
    let closes = |out: &FullOutput| {
        out.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::Close)
    };
    // The window that shows the terminal comes to the front, and this one has nothing more to show.
    let mut out = click_on(&mut app, WIDE, "Go to Dashboards");
    let reveals = |m: &ClientMsg| matches!(m, ClientMsg::Reveal { term: t, .. } if *t == term(1));
    // It waits a moment for the token that lets it raise the other window.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !changes(&app).iter().any(reveals) {
        assert!(!closes(&out), "not before it asked for the terminal");
        assert!(std::time::Instant::now() < until, "never asked");
        std::thread::sleep(std::time::Duration::from_millis(20));
        out = events(&mut app, WIDE, Vec::new());
    }
    assert!(closes(&out));

    let mut app = ClientApp::for_test();
    app.settle();
    app.empty = EmptyWindow::new(&AttachTo::Overview);
    app.open_overview(witty_protocol::OverviewRequest::Show);
    let mut app = opened(app, talks(), Vec::new());
    let out = events(&mut app, WIDE, vec![press(Key::Escape)]);
    assert!(closes(&out), "as the Overview does there");
}

#[test]
fn an_open_question_says_how_many_messages_and_leads_to_its_terminal() {
    let mut app = open(talks(), vec![asking(1, 2, 1)]);
    assert!(has(
        &mut app,
        WIDE,
        "6 messages without you. Dashboards is asking whether to continue."
    ));
    let with = |count| PairView {
        without_user: count,
        ..asking(1, 2, 12)
    };
    for (count, says) in [
        (
            Some(1),
            "1 message without you. Price API is asking whether to continue.",
        ),
        (
            None,
            "Witty may have lost your last answer. Price API is asking whether to continue.",
        ),
    ] {
        app.deliver(told(false, Vec::new(), vec![with(count)], &kinds()));
        assert!(has(&mut app, WIDE, says), "{says}");
    }
    click_on(&mut app, WIDE, "Go to Price API");
    let reveals = |m: &ClientMsg| matches!(m, ClientMsg::Reveal { term: t, .. } if *t == term(12));
    assert!(changes(&app).iter().any(reveals));
    assert!(!app.dialog.is_open() && app.overview.is_none());
}
