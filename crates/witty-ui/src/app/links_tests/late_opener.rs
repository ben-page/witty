//! An opener that fails after it started: a link's and the user guides' notices, and a tab that leaves no opener.

use super::*;

#[test]
fn an_opener_that_fails_after_starting_shows_a_notice() {
    let (mut app, _, desktop) = app_with(&[]);
    hovering(
        &mut app,
        LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example/x")),
    );
    ctrl_click(&mut app, 5, 2);
    assert_eq!(app.notice, None, "the opener started");
    assert!(desktop.fail_opener("the desktop could not open it (exit status 4)"));
    app.flush_worker();
    assert_eq!(
        app.notice.map(|(text, _)| text),
        Some(
            "Couldn't open https://a.example/x: the desktop could not open it (exit status 4)"
                .into()
        )
    );
}

#[test]
fn the_guides_opener_that_fails_after_starting_shows_the_guides_notice() {
    let (mut app, _, desktop) = app_with(&[]);
    app.open_user_guides();
    app.flush_worker();
    assert_eq!(app.notice, None, "the opener started");
    assert!(desktop.fail_opener("the desktop could not open it (exit status 4)"));
    app.flush_worker();
    assert_eq!(
        app.notice.map(|(text, _)| text),
        Some(format!(
            "Could not open the user guides: the desktop could not open it (exit status 4). They are at {}.",
            crate::help::USER_GUIDES_URL
        ))
    );
}

#[test]
fn a_text_file_opened_in_a_tab_leaves_no_opener_to_fail() {
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, _, desktop) = app_with(&[("/r/src/pty.rs", Some(text))]);
    app.editor_env.visual = Some("nvim".into());
    hovering(&mut app, file_target("/r/src/pty.rs", Some(42)));
    ctrl_click(&mut app, 5, 2);
    assert_eq!(opened(&desktop), [], "the tab runs it, not the desktop");
    assert!(!desktop.fail_opener("x"), "no opener was started");
    app.flush_worker();
    assert_eq!(app.notice, None);
}
