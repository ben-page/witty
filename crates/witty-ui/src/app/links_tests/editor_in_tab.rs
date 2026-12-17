//! `[links] editor_in_tab` (#254): a template runs in a new tab when it is set.

use witty_preview::FileKind;
use witty_protocol::LaunchPlace;

use super::{
    DesktopCall, NOTES, app_with, ctrl_click, default_app, facts, file_target, file_type, hovering,
    launch_of, launches, opened,
};

#[test]
fn ctrl_click_on_an_editor_forced_into_a_tab_launches_it() {
    let click = |editor: &str, in_tab: bool| {
        let text = facts(FileKind::Text, "text/plain");
        let (mut app, _, desktop) = app_with(&[("/r/a.rs", Some(text))]);
        let links = &mut app.settings.get_mut().links;
        links.editor = editor.into();
        links.editor_in_tab = in_tab;
        hovering(&mut app, file_target("/r/a.rs", Some(3)));
        app.take_sent();
        ctrl_click(&mut app, 5, 2);
        (launches(&app.take_sent()), opened(&desktop))
    };

    // A template the table calls a GUI editor still runs in a tab.
    let (sent, calls) = click("myed +{line} {file}", true);
    assert_eq!(
        sent,
        [(launch_of(["myed", "+3", "/r/a.rs"]), LaunchPlace::NewTab)]
    );
    assert_eq!(calls, []);

    // Off: the table decides, and an unknown program runs detached.
    let (sent, calls) = click("myed +{line} {file}", false);
    assert_eq!(sent, []);
    assert_eq!(
        calls,
        [DesktopCall::Spawn(vec![
            "myed".into(),
            "+3".into(),
            "/r/a.rs".into()
        ])]
    );

    // `auto` ignores the switch: no editor in the environment, so the desktop opener, as today.
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, _, desktop) = app_with(&[("/r/a.rs", Some(text))]);
    file_type(&desktop, "/r/a.rs", "text/rust");
    default_app(&desktop, "text/plain", NOTES);
    default_app(&desktop, "text/rust", NOTES);
    app.settings.get_mut().links.editor_in_tab = true;
    hovering(&mut app, file_target("/r/a.rs", Some(3)));
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    assert_eq!(launches(&app.take_sent()), []);
    assert_eq!(opened(&desktop), [DesktopCall::Path("/r/a.rs".into())]);
}
