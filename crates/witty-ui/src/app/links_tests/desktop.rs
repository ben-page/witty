//! What the desktop is handed: a plain text file, a script or `.desktop` file never, media only as its own type.

use super::*;

#[test]
fn a_plain_text_file_still_opens_with_the_desktop() {
    let click = desktop_click("/home/u/notes.txt", |_, d| {
        file_type(d, "/home/u/notes.txt", "text/plain");
    });
    assert_eq!(
        click.pill.text,
        "Open in org.example.notes.desktop · ~/notes.txt"
    );
    assert_eq!(
        click.opened,
        [DesktopCall::Path("/home/u/notes.txt".into())]
    );
    assert_eq!(click.notice, None);
    // No answer from xdg-mime (missing, failed, too slow): the type is unknown, so not to the desktop.
    // The pill says so, and the click does nothing.
    let click = desktop_click("/home/u/notes.txt", |_, d| {
        d.file_types.lock().expect("file types lock").clear();
    });
    assert_eq!(
        click.pill.text,
        "Witty won't hand ~/notes.txt to the desktop; set [links] editor to open it"
    );
    assert_eq!(click.opened, []);
    assert_eq!(click.notice, None);
    assert_eq!(click.type_checks, 1, "the hover's check alone");
}

#[test]
fn a_text_file_whose_type_opens_in_the_text_app_goes_to_the_desktop() {
    for (path, filetype) in [
        ("/home/u/Cargo.toml", "application/toml"),
        ("/home/u/a.json", "application/json"),
        ("/home/u/a.py", "text/x-python"),
    ] {
        let click = desktop_click(path, |_, d| {
            file_type(d, path, filetype);
            default_app(d, filetype, NOTES);
        });
        assert_eq!(click.opened, [DesktopCall::Path(path.into())], "{filetype}");
        assert_eq!(click.notice, None, "{filetype}");
    }
}

#[test]
fn the_desktop_never_gets_a_script_or_a_desktop_file() {
    let refused = |path: &str| {
        format!(
            "Witty won't hand {} to the desktop; set [links] editor to open it",
            path.replace("/home/u", "~")
        )
    };
    let cases: Vec<(&str, &str, Box<Setup>)> = vec![
        (
            "an execute bit",
            "/home/u/notes.txt",
            Box::new(|f, _| f.set_head("/home/u/notes.txt", 0o100_754, b"plain\n")),
        ),
        (
            "a shebang",
            "/home/u/run",
            Box::new(|f, _| f.set_head("/home/u/run", 0o100_644, b"#!/bin/sh\nrm -rf ~\n")),
        ),
        (
            "a .desktop name",
            "/home/u/App.Desktop",
            Box::new(|_, _| {}),
        ),
        (
            "a [Desktop Entry] line",
            "/home/u/app.txt",
            Box::new(|f, _| {
                f.set_head("/home/u/app.txt", 0o100_644, b"[Desktop Entry]\nExec=x\n");
            }),
        ),
        (
            "a type whose default app is another app",
            "/home/u/a.py",
            Box::new(|_, d| {
                file_type(d, "/home/u/a.py", "text/x-python");
                default_app(d, "text/x-python", "org.python.idle.desktop");
            }),
        ),
        (
            "a type with no default app",
            "/home/u/a.tcl",
            Box::new(|_, d| file_type(d, "/home/u/a.tcl", "text/tcl")),
        ),
        (
            "no default text app",
            "/home/u/notes.txt",
            Box::new(|_, d| d.apps.lock().expect("apps lock").clear()),
        ),
        (
            "html",
            "/home/u/a.html",
            Box::new(|_, d| file_type(d, "/home/u/a.html", "text/html")),
        ),
    ];
    for (why, path, setup) in cases {
        let click = desktop_click(path, |f, d| setup(f, d));
        assert_eq!(click.pill.text, refused(path), "{why}: the pill says so");
        assert_eq!(click.opened, [], "{why}");
        assert_eq!(click.notice, None, "{why}: the click does nothing");
        assert_eq!(click.type_checks, 1, "{why}: nothing went to the worker");
    }
}

#[test]
fn an_editor_still_opens_a_script() {
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, files, desktop) = app_with(&[("/r/run.sh", Some(text))]);
    files.set_head("/r/run.sh", 0o100_755, b"#!/bin/sh\n");
    app.editor_env.visual = Some("nvim".into());
    hovering(&mut app, file_target("/r/run.sh", None));
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    let launched = launches(&app.take_sent());
    assert_eq!(launched.len(), 1);
    assert_eq!(
        launched[0].0.command,
        [WireText::cut("nvim"), WireText::cut("/r/run.sh")]
    );
    assert_eq!(opened(&desktop), []);
    assert_eq!(app.notice, None);
}

#[test]
fn focus_lost_after_a_consumed_press_forgets_it() {
    let (mut app, _, _) = app_with(&[]);
    app.mirror
        .term_mut(term(1))
        .expect("terminal 1")
        .modes
        .mouse = MouseMode::Click;
    hovering(
        &mut app,
        LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example/x")),
    );
    app.press_button_with(at(&app, 5, 2), PointerButton::Primary, Modifiers::CTRL);
    assert!(app.link_press, "the press was Witty's");
    app.frame(FrameIn::new(vec![egui::Event::WindowFocused(false)]));
    assert!(!app.link_press, "a lost focus ends it, as it ends a drag");
    app.take_sent();
    click_with(&mut app, 20, 2, Modifiers::NONE);
    assert_eq!(
        reports(&app.take_sent()),
        [(MouseKind::Press, 20, 2, 0), (MouseKind::Release, 20, 2, 0)]
    );
}

#[test]
fn a_media_file_the_desktop_could_run_is_not_handed_to_it() {
    let png = facts(FileKind::Image, "image/png");
    let refused = |path: &str| format!("Witty won't hand {path} to the desktop");
    let cases: Vec<(&str, &str, Option<&str>)> = vec![
        ("a .desktop name", "/m/App.DESKTOP", Some("image/png")),
        ("a desktop type", "/m/a.png", Some("application/x-desktop")),
        (
            "a script type",
            "/m/a.png",
            Some("application/x-shellscript"),
        ),
        (
            "an executable type",
            "/m/a.png",
            Some("application/x-executable"),
        ),
        (
            "a shared library type",
            "/m/a.png",
            Some("application/x-sharedlib"),
        ),
    ];
    for (why, path, filetype) in cases {
        let (mut app, _, desktop) = app_with(&[(path, Some(png.clone()))]);
        if let Some(t) = filetype {
            file_type(&desktop, path, t);
        }
        hovering(&mut app, file_target(path, None));
        let click = click_hover(app, &desktop);
        assert_eq!(click.pill.text, refused(path), "{why}: the pill says so");
        assert_eq!(click.opened, [], "{why}");
        assert_eq!(click.notice, None, "{why}: the click does nothing");
        assert_eq!(click.type_checks, 1, "{why}: nothing went to the worker");
    }
}

#[test]
fn a_png_still_opens_with_the_desktop_even_if_executable() {
    let png = facts(FileKind::Image, "image/png");
    let (mut app, files, desktop) = app_with(&[("/mnt/usb/a.png", Some(png))]);
    // A FAT stick: every file is 0777.
    files.set_head("/mnt/usb/a.png", 0o100_777, b"\x89PNG\r\n\x1a\n");
    file_type(&desktop, "/mnt/usb/a.png", "image/png");
    hovering(&mut app, file_target("/mnt/usb/a.png", None));
    ctrl_click(&mut app, 5, 2);
    assert_eq!(
        opened(&desktop),
        [DesktopCall::Path("/mnt/usb/a.png".into())]
    );
    assert_eq!(app.notice, None);
}

#[test]
fn a_tab_for_a_terminal_closed_meanwhile_is_not_launched() {
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, _, _) = app_with(&[("/r/src/pty.rs", Some(text))]);
    app.editor_env.visual = Some("nvim".into());
    hovering(&mut app, file_target("/r/src/pty.rs", Some(42)));
    let here = at(&app, 5, 2);
    app.press_button_with(here, PointerButton::Primary, Modifiers::CTRL);
    app.release_with(here, PointerButton::Primary, Modifiers::CTRL);
    // The worker's answer waits; meanwhile the terminal closes (its workspace no longer shows it).
    let mut other = one_pane();
    other.tabs[0].content = witty_protocol::TabContentView::Terminals {
        layout: witty_protocol::LayoutView {
            nodes: [LayoutNode::Leaf(term(2))].into(),
        },
        focused: term(2),
    };
    app.inbox.push(ServerMsg::Workspace(other));
    app.drain();
    assert!(app.mirror.term(term(1)).is_none(), "terminal 1 is gone");
    app.take_sent();
    app.flush_worker();
    assert_eq!(
        launches(&app.take_sent()),
        [],
        "no tab for a closed terminal"
    );
    assert_eq!(app.notice, None);
}

#[test]
fn media_goes_to_the_desktop_only_as_its_own_type() {
    let refused = |path: &str| format!("Witty won't hand {path} to the desktop");
    let cases: Vec<(&str, &str, FileKind, &str, Option<&str>)> = vec![
        (
            "a polyglot",
            "/m/x.jar",
            FileKind::Image,
            "image/png",
            Some("application/x-java-archive"),
        ),
        (
            "audio typed video",
            "/m/a.mp4",
            FileKind::Audio,
            "audio/mpeg",
            Some("video/mp4"),
        ),
        (
            "svg",
            "/m/a.svg",
            FileKind::Image,
            "image/png",
            Some("image/svg+xml"),
        ),
        (
            "no type known",
            "/m/a.png",
            FileKind::Image,
            "image/png",
            None,
        ),
    ];
    for (why, path, kind, mime, desktop_type) in cases {
        let (mut app, _, desktop) = app_with(&[(path, Some(facts(kind, mime)))]);
        if let Some(t) = desktop_type {
            file_type(&desktop, path, t);
        }
        hovering(&mut app, file_target(path, None));
        let click = click_hover(app, &desktop);
        assert_eq!(click.pill.text, refused(path), "{why}: the pill says so");
        assert_eq!(click.opened, [], "{why}");
        assert_eq!(click.notice, None, "{why}: the click does nothing");
    }
    // A PNG xdg-mime calls a PNG opens.
    let (mut app, _, desktop) =
        app_with(&[("/m/a.png", Some(facts(FileKind::Image, "image/png")))]);
    file_type(&desktop, "/m/a.png", "image/png");
    hovering(&mut app, file_target("/m/a.png", None));
    ctrl_click(&mut app, 5, 2);
    assert_eq!(opened(&desktop), [DesktopCall::Path("/m/a.png".into())]);
}
