//! The pill says when the desktop won't take a file, and Ctrl+click on it then does nothing; an editor
//! still wins, and the click still checks a file that changed after its hover.

use super::*;

/// `path`'s head is a shell script's.
fn script(files: &FakeFiles, path: &str) {
    files.set_head(path, 0o100_644, b"#!/bin/sh\n");
}

#[test]
fn a_script_pill_says_the_desktop_wont_take_it() {
    let click = desktop_click("/home/u/run.sh", |f, _| script(f, "/home/u/run.sh"));
    assert_eq!(
        click.pill,
        PillText {
            text: "Witty won't hand ~/run.sh to the desktop; set [links] editor to open it".into(),
            bold: None,
        }
    );
    assert_eq!(click.opened, [], "no Path call");
    assert_eq!(click.notice, None, "the pill already said why");
    assert_eq!(click.type_checks, 1, "nothing went to the worker");
}

#[test]
fn an_editor_wins_over_a_refused_verdict() {
    let (mut app, _, desktop) = desktop_hover("/home/u/run.sh", |f, _| script(f, "/home/u/run.sh"));
    let hover = app.links.hover().expect("hovering");
    assert_eq!(hover.desktop, DesktopCheck::Refused);
    // The login shell's editor, adopted after the hover's check.
    app.editor_env.editor = Some("vim".into());
    assert_eq!(shown_pill(&app).text, "Open in vim · ~/run.sh");
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    let launched = launches(&app.take_sent());
    assert_eq!(launched.len(), 1, "{launched:?}");
    assert_eq!(launched[0].0, launch_of(["vim", "/home/u/run.sh"]));
    assert_eq!(launched[0].1, LaunchPlace::NewTab);
    assert_eq!(opened(&desktop), []);
    assert_eq!(app.notice, None);
}

#[test]
fn with_an_editor_no_desktop_check_runs() {
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, _, desktop) = app_with(&[("/home/u/a.txt", Some(text))]);
    app.editor_env.editor = Some("vim".into());
    hovering(&mut app, file_target("/home/u/a.txt", None));
    assert_eq!(
        app.links.hover().expect("hovering").desktop,
        DesktopCheck::NotAsked
    );
    let type_checks = desktop
        .calls()
        .iter()
        .filter(|c| matches!(c, DesktopCall::FileType(_)))
        .count();
    assert_eq!(type_checks, 0, "no xdg-mime for an editor's file");
}

#[test]
fn a_file_that_became_a_script_after_the_hover_is_refused_on_click() {
    let (app, files, desktop) = desktop_hover("/home/u/notes.txt", |_, _| {});
    assert_eq!(
        app.links.hover().expect("hovering").desktop,
        DesktopCheck::Opens
    );
    script(&files, "/home/u/notes.txt");
    let click = click_hover(app, &desktop);
    assert_eq!(
        click.pill.text, "Open in org.example.notes.desktop · ~/notes.txt",
        "as the hover found it"
    );
    assert_eq!(click.opened, [], "no Path call");
    assert_eq!(
        click.notice.as_deref(),
        Some("Witty won't hand ~/notes.txt to the desktop; set [links] editor to open it"),
        "the click's own check refuses it"
    );
}

#[test]
fn a_media_pill_says_the_desktop_wont_take_it() {
    let png = facts(FileKind::Image, "image/png");
    let (mut app, _, desktop) = app_with(&[("/home/u/x.png", Some(png))]);
    app.profiles.home = Some("/home/u".into());
    file_type(&desktop, "/home/u/x.png", "application/x-java-archive");
    hovering(&mut app, file_target("/home/u/x.png", None));
    let click = click_hover(app, &desktop);
    assert_eq!(
        click.pill,
        PillText {
            text: "Witty won't hand ~/x.png to the desktop".into(),
            bold: None,
        }
    );
    assert_eq!(click.opened, [], "no Path call");
    assert_eq!(click.notice, None, "the pill already said why");
    assert_eq!(click.type_checks, 1, "nothing went to the worker");
}
