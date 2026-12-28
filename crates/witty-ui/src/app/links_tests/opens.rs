//! Ctrl+click opens: a URL, a text file in an editor or the desktop, media, and the notices of a failed open.

use super::*;

#[test]
fn ctrl_click_on_a_url_opens_it() {
    let (mut app, _, desktop) = app_with(&[]);
    hovering(
        &mut app,
        LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example/x")),
    );
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    assert_eq!(
        opened(&desktop),
        [DesktopCall::Url("https://a.example/x".into())]
    );
    assert_eq!(app.notice, None);
    assert!(app.selection.current().is_none(), "no selection started");
}

#[test]
fn an_editor_argument_over_its_wire_cap_is_not_launched() {
    // Helix takes `{file}:{line}:{col}` as one argument: a path just under the cap makes it longer than an argument
    // may be. The launch is refused and says so; nothing is cut.
    let path = format!("/{}", "a".repeat(witty_protocol::MAX_ARG - 2));
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, _, desktop) = app_with(&[(path.as_str(), Some(text))]);
    app.editor_env.visual = Some("hx".into());
    hovering(&mut app, file_target(&path, Some(42)));
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    assert_eq!(launches(&app.take_sent()), []);
    assert_eq!(opened(&desktop), []);
    let (notice, _) = app.notice.expect("a notice");
    assert!(notice.starts_with("Not launched: "), "{notice:?}");
}

#[test]
fn ctrl_click_on_a_text_file_launches_the_editor_in_a_tab() {
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, _, desktop) = app_with(&[("/r/src/pty.rs", Some(text))]);
    app.editor_env.visual = Some("nvim".into());
    hovering(&mut app, file_target("/r/src/pty.rs", Some(42)));
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    let mut want = LaunchSpec::default();
    want.command = [
        WireText::cut("nvim"),
        WireText::cut("+42"),
        WireText::cut("/r/src/pty.rs"),
    ]
    .into();
    want.cwd = LaunchCwd::FromTerminal(term(1));
    assert_eq!(launches(&app.take_sent()), [(want, LaunchPlace::NewTab)]);
    assert_eq!(opened(&desktop), [], "the tab runs it, not the desktop");
}

#[test]
fn a_window_without_an_editor_takes_the_login_shells_once() {
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, files, desktop) = app_with(&[("/r/src/pty.rs", Some(text))]);
    *desktop.login_editor.lock().unwrap() = Some(ShellEditor {
        visual: Some("nvim".into()),
        editor: None,
    });
    app.link_worker = LinkWorker::inline_asking_login_shell(files, Arc::new(desktop.clone()));
    hovering(&mut app, file_target("/r/src/pty.rs", Some(42)));
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    assert_eq!(
        launches(&app.take_sent()),
        [(
            launch_of(["nvim", "+42", "/r/src/pty.rs"]),
            LaunchPlace::NewTab
        )]
    );
    // A second file link asks the shell no more.
    app.move_to(at(&app, 30, 4));
    app.take_sent();
    hovering(&mut app, file_target("/r/src/pty.rs", Some(7)));
    assert_eq!(login_shell_asks(&desktop), 1);
}

#[test]
fn the_windows_own_editor_wins_over_the_login_shells() {
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, files, desktop) = app_with(&[("/r/src/pty.rs", Some(text.clone()))]);
    *desktop.login_editor.lock().unwrap() = Some(ShellEditor {
        visual: Some("code".into()),
        editor: None,
    });
    app.editor_env.visual = Some("nvim".into());
    app.link_worker = LinkWorker::inline_asking_login_shell(files, Arc::new(desktop.clone()));
    hovering(&mut app, file_target("/r/src/pty.rs", Some(42)));
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    assert_eq!(
        launches(&app.take_sent()),
        [(
            launch_of(["nvim", "+42", "/r/src/pty.rs"]),
            LaunchPlace::NewTab
        )]
    );
    // A worker not told to ask (the window had an editor at start) never runs the shell.
    let (mut app, _, desktop) = app_with(&[("/r/src/pty.rs", Some(text))]);
    hovering(&mut app, file_target("/r/src/pty.rs", Some(42)));
    assert_eq!(login_shell_asks(&desktop), 0);
}

#[test]
fn ctrl_click_on_a_gui_editor_or_no_editor_goes_through_the_worker() {
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, _, desktop) = app_with(&[("/r/a.rs", Some(text))]);
    app.settings.get_mut().links.editor = "gedit +{line} {file}".into();
    hovering(&mut app, file_target("/r/a.rs", Some(3)));
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    assert_eq!(
        opened(&desktop),
        [DesktopCall::Spawn(vec![
            "gedit".into(),
            "+3".into(),
            "/r/a.rs".into()
        ])]
    );
    assert_eq!(launches(&app.take_sent()), []);

    // No editor at all (auto, no $VISUAL or $EDITOR, a desktop text app the table doesn't know): the
    // desktop opener, as the pill says.
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, _, desktop) = app_with(&[("/r/a.rs", Some(text))]);
    file_type(&desktop, "/r/a.rs", "text/rust");
    default_app(&desktop, "text/plain", NOTES);
    default_app(&desktop, "text/rust", NOTES);
    hovering(&mut app, file_target("/r/a.rs", Some(3)));
    ctrl_click(&mut app, 5, 2);
    assert_eq!(opened(&desktop), [DesktopCall::Path("/r/a.rs".into())]);
}

#[test]
fn ctrl_click_on_media_opens_with_the_desktop() {
    let folder = FileFacts {
        kind: FileKind::Folder,
        mime: None,
    };
    for (path, kind, desktop_type) in [
        (
            "/m/a.png",
            Some(facts(FileKind::Image, "image/png")),
            "image/png",
        ),
        (
            "/m/a.ogg",
            Some(facts(FileKind::Audio, "audio/ogg")),
            "audio/ogg",
        ),
        (
            "/m/a.mp4",
            Some(facts(FileKind::Video, "video/mp4")),
            "video/mp4",
        ),
        // A folder needs no type.
        ("/m/dir", Some(folder.clone()), ""),
    ] {
        let (mut app, _, desktop) = app_with(&[(path, kind)]);
        if !desktop_type.is_empty() {
            file_type(&desktop, path, desktop_type);
        }
        hovering(&mut app, file_target(path, None));
        ctrl_click(&mut app, 5, 2);
        assert_eq!(opened(&desktop), [DesktopCall::Path(path.into())], "{path}");
        assert_eq!(app.notice, None);
    }
}

#[test]
fn ctrl_click_on_other_or_refused_does_nothing() {
    let other = FileFacts {
        kind: FileKind::Other,
        mime: Some("application/x-executable".into()),
    };
    for target in [
        file_target("/bin/x", None),
        LinkTargetView::RefusedScheme(witty_protocol::WireText::cut("ssh")),
        LinkTargetView::RefusedHost(witty_protocol::WireText::cut("box")),
    ] {
        let (mut app, _, desktop) = app_with(&[("/bin/x", Some(other.clone()))]);
        app.mirror
            .term_mut(term(1))
            .expect("terminal 1")
            .modes
            .mouse = MouseMode::Click;
        hovering(&mut app, target.clone());
        app.take_sent();
        ctrl_click(&mut app, 5, 2);
        assert_eq!(opened(&desktop), [], "{target:?}");
        let sent = app.take_sent();
        assert_eq!(launches(&sent), []);
        assert_eq!(reports(&sent), [], "still Witty's click: {target:?}");
        assert_eq!(app.notice, None);
    }
}

#[test]
fn ctrl_click_on_a_link_is_not_reported() {
    let (mut app, _, desktop) = app_with(&[]);
    app.mirror
        .term_mut(term(1))
        .expect("terminal 1")
        .modes
        .mouse = MouseMode::Drag;
    hovering(
        &mut app,
        LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example/x")),
    );
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    assert_eq!(reports(&app.take_sent()), [], "neither press nor release");
    assert!(!app.pointer.holds_press());
    assert_eq!(opened(&desktop).len(), 1);
    // A program's press whose release the window lost is released when the button is pressed
    // again, as for any press; the Ctrl+click itself, press and release, stays Witty's.
    app.pointer.hold(crate::pointer::ReportedPress {
        term: term(1),
        button: 0,
        cell: Cell { row: 1, col: 3 },
    });
    ctrl_click(&mut app, 5, 2);
    assert_eq!(
        reports(&app.take_sent()),
        [(MouseKind::Release, 3, 1, 4)],
        "only the lost press's release, with the Ctrl held then"
    );
    assert!(!app.pointer.holds_press());
    // The next plain click is reported as ever.
    click_with(&mut app, 5, 2, Modifiers::NONE);
    let sent = app.take_sent();
    assert_eq!(
        reports(&sent),
        [(MouseKind::Press, 5, 2, 0), (MouseKind::Release, 5, 2, 0)]
    );
}

#[test]
fn ctrl_click_off_a_link_is_reported() {
    let (mut app, _, desktop) = app_with(&[]);
    app.mirror
        .term_mut(term(1))
        .expect("terminal 1")
        .modes
        .mouse = MouseMode::Drag;
    hovering(
        &mut app,
        LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example/x")),
    );
    // Off the link: the pointer leaves it, and its cell has no link.
    app.move_to(at(&app, 20, 2));
    let (id, _) = one_request(&app);
    answer(&mut app, id, None);
    app.take_sent();
    ctrl_click(&mut app, 20, 2);
    let ctrl = 4;
    assert_eq!(
        reports(&app.take_sent()),
        [
            (MouseKind::Press, 20, 2, ctrl),
            (MouseKind::Release, 20, 2, ctrl)
        ]
    );
    assert_eq!(opened(&desktop), []);
}

#[test]
fn shift_click_is_unchanged() {
    for mods in [Modifiers::SHIFT, Modifiers::SHIFT | Modifiers::CTRL] {
        let (mut app, _, desktop) = app_with(&[]);
        app.mirror
            .term_mut(term(1))
            .expect("terminal 1")
            .modes
            .mouse = MouseMode::Drag;
        hovering(
            &mut app,
            LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example/x")),
        );
        app.take_sent();
        let here = at(&app, 5, 2);
        app.press_button_with(here, PointerButton::Primary, mods);
        assert!(app.selection.is_some(), "a selection starts: {mods:?}");
        assert_eq!(app.pointer.selection_drag(), Some(term(1)));
        app.release_with(here, PointerButton::Primary, mods);
        app.flush_worker();
        assert_eq!(reports(&app.take_sent()), [], "{mods:?}");
        assert_eq!(opened(&desktop), [], "{mods:?}");
    }
}

#[test]
fn a_failed_open_shows_a_notice() {
    let (mut app, _, desktop) = app_with(&[]);
    *desktop.fail.lock().expect("fail lock") = Some("no browser".into());
    hovering(
        &mut app,
        LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example/x")),
    );
    ctrl_click(&mut app, 5, 2);
    assert_eq!(
        app.notice.map(|(text, _)| text),
        Some("Couldn't open https://a.example/x: no browser".into())
    );
}

#[test]
fn a_file_deleted_after_the_hover_shows_a_notice() {
    let png = facts(FileKind::Image, "image/png");
    let (mut app, files, desktop) = app_with(&[("/home/u/a.png", Some(png))]);
    app.profiles.home = Some("/home/u".into());
    file_type(&desktop, "/home/u/a.png", "image/png");
    hovering(&mut app, file_target("/home/u/a.png", None));
    files.set("/home/u/a.png", None);
    ctrl_click(&mut app, 5, 2);
    assert_eq!(opened(&desktop), [], "never handed to the opener");
    assert_eq!(
        app.notice.map(|(text, _)| text),
        Some("Couldn't open ~/a.png: it is no longer there".into())
    );
}

#[test]
fn a_file_that_changed_kind_after_the_hover_is_not_opened() {
    let png = facts(FileKind::Image, "image/png");
    let (mut app, files, desktop) = app_with(&[("/p/a.png", Some(png))]);
    file_type(&desktop, "/p/a.png", "image/png");
    hovering(&mut app, file_target("/p/a.png", None));
    let other = FileFacts {
        kind: FileKind::Other,
        mime: None,
    };
    files.set("/p/a.png", Some(other));
    ctrl_click(&mut app, 5, 2);
    assert_eq!(opened(&desktop), []);
    assert_eq!(
        app.notice.map(|(text, _)| text),
        Some("Couldn't open /p/a.png: it changed since Witty checked it".into())
    );
}

#[test]
fn the_failure_notice_escapes_what_it_shows() {
    let (mut app, _, desktop) = app_with(&[]);
    *desktop.fail.lock().expect("fail lock") = Some("bad\u{1b}[2J".into());
    hovering(
        &mut app,
        LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example/\u{202e}x")),
    );
    ctrl_click(&mut app, 5, 2);
    assert_eq!(
        app.notice.map(|(text, _)| text),
        Some("Couldn't open https://a.example/\u{fffd}x: bad\u{fffd}[2J".into())
    );
}

#[test]
fn a_ctrl_click_on_a_link_ends_a_click_count() {
    let (mut app, _, _) = app_with(&[]);
    let t = next(&app);
    // A click on the link's cell just before.
    assert_eq!(app.pointer.click(t, p(5, 2)), 1);
    hovering(
        &mut app,
        LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example/x")),
    );
    ctrl_click(&mut app, 5, 2);
    assert_eq!(
        app.pointer.click(t, p(5, 2)),
        1,
        "the next click there is a single click"
    );
}

#[test]
fn ctrl_click_on_a_deleted_text_file_in_a_tab_shows_a_notice() {
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, files, desktop) = app_with(&[("/r/src/pty.rs", Some(text))]);
    app.editor_env.visual = Some("nvim".into());
    hovering(&mut app, file_target("/r/src/pty.rs", Some(42)));
    files.set("/r/src/pty.rs", None);
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    assert_eq!(launches(&app.take_sent()), [], "no tab for a missing file");
    assert_eq!(opened(&desktop), []);
    assert_eq!(
        app.notice.map(|(text, _)| text),
        Some("Couldn't open /r/src/pty.rs: it is no longer there".into())
    );
}

#[test]
fn quick_shift_open_rechecks_the_range_and_declines_refused_targets() {
    use crate::{
        command::Command,
        test_events::{press_with, text},
    };
    use witty_protocol::QuickMatchView;
    for (link, expect) in [
        (url(2, 2, 10), true),
        (url(2, 2, 11), false),
        (
            link(
                2,
                2,
                10,
                LinkTargetView::RefusedHost(WireText::cut("remote")),
            ),
            false,
        ),
    ] {
        let (mut app, _, desktop) = app_with(&[]);
        app.run(Command::QuickSelect(term(1)));
        let sent = app.take_sent();
        let [ClientMsg::QuickSelect { request, .. }] = &sent[..] else {
            panic!("{sent:?}")
        };
        let range = PosRange::new(p(2, 2), p(10, 2));
        app.handle(ServerMsg::QuickMatches {
            term: term(1),
            request: *request,
            matches: [QuickMatchView { range, link: true }].into(),
        });
        app.frame(vec![press_with(egui::Key::A, Modifiers::SHIFT), text("A")]);
        let (request, at) = one_request(&app);
        assert_eq!(at, range.start);
        answer(&mut app, request, Some(link));
        app.flush_worker();
        assert_eq!(opened(&desktop).len(), usize::from(expect));
    }
}

#[test]
fn pdf_links_require_the_desktop_pdf_type_and_a_safe_document() {
    for (path, mime, mode, opens) in [
        ("/a.pdf", "application/pdf", 0o644, true),
        ("/a.pdf", "application/pdf", 0o755, false),
        ("/a.pdf", "application/postscript", 0o644, false),
        ("/a.desktop", "application/pdf", 0o644, false),
        ("/a.pdf", "", 0o644, false),
    ] {
        let pdf = facts(FileKind::Pdf, "application/pdf");
        let (mut app, files, desktop) = app_with(&[(path, Some(pdf))]);
        files.set_head(path, mode, b"%PDF-1.7\n");
        if !mime.is_empty() {
            file_type(&desktop, path, mime);
        }
        default_app(&desktop, "application/pdf", NOTES);
        hovering(&mut app, file_target(path, None));
        let pill = app.hover_pill_text(app.links.hover().unwrap());
        assert_eq!(pill.text.starts_with("Open in "), opens, "{pill:?}");
        ctrl_click(&mut app, 5, 2);
        let want: Vec<_> = opens
            .then(|| DesktopCall::Path(path.into()))
            .into_iter()
            .collect();
        assert_eq!(opened(&desktop), want);
    }
}

#[test]
fn ctrl_click_previews_text_and_the_editor_button_preserves_the_line() {
    use super::super::test_support::button;
    let (mut app, files, desktop) =
        app_with(&[("/a.md", Some(facts(FileKind::Text, "text/plain")))]);
    app.settings.get_mut().links = witty_config::LinksSettings::default();
    app.files = files;
    app.editor_env.visual = Some("nvim".into());
    hovering(&mut app, file_target("/a.md", Some(4)));
    let width = app.pane_rects(term(1)).0.width();
    assert_eq!(shown_pill(&app).text, "Preview in Witty · /a.md, line 4");
    app.take_sent();
    ctrl_click(&mut app, 5, 2);
    let out = app.frame(FrameIn::idle());
    assert!(app.pane_rects(term(1)).0.width() < width);
    assert_eq!(launches(&app.take_sent()), []);
    assert_eq!(opened(&desktop), []);
    let pos = button(&out, "Open in nvim").center();
    app.move_to(pos);
    for pressed in [true, false] {
        app.frame(FrameIn::new(vec![crate::test_events::primary(pos, pressed)]).after(0.1));
    }
    app.flush_worker();
    assert_eq!(
        launches(&app.take_sent()),
        [(launch_of(["nvim", "+4", "/a.md"]), LaunchPlace::NewTab)]
    );
}

#[test]
fn agent_panels_leave_plain_file_links_to_codex_and_ctrl_click_to_witty() {
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, _, _) = app_with(&[("/r/main.rs", Some(text))]);
    app.settings.get_mut().links.open_text_file_previews = true;
    app.mirror.insert_status(witty_protocol::TerminalView {
        id: term(1),
        agent: Some(witty_protocol::AgentView {
            adapter: WireText::cut("codex"),
            ..Default::default()
        }),
        ..Default::default()
    });
    app.mirror.term_mut(term(1)).unwrap().modes.mouse = MouseMode::Drag;
    hovering(&mut app, file_target("/r/main.rs", Some(42)));
    assert!(
        grid_link(&mut app).is_none(),
        "leave the native link decoration alone"
    );
    app.take_sent();
    click_with(&mut app, 5, 2, Modifiers::NONE);
    assert_eq!(
        reports(&app.take_sent()),
        [(MouseKind::Press, 5, 2, 0), (MouseKind::Release, 5, 2, 0)]
    );
    let here = at(&app, 5, 2);
    app.hover_with(next(&app), here, Modifiers::CTRL);
    assert_eq!(grid_link(&mut app).unwrap().1, LinkLook::Armed);
    let before = app.pane_rects(term(1)).0.width();
    ctrl_click(&mut app, 5, 2);
    app.frame(FrameIn::idle());
    assert_eq!(reports(&app.take_sent()), []);
    assert!(app.pane_rects(term(1)).0.width() < before);
}

#[test]
fn image_previews_route_png_and_jpeg_only() {
    for (path, mime, preview) in [
        ("/a.png", "image/png", true),
        ("/a.jpg", "image/jpeg", true),
        ("/a.gif", "image/gif", false),
    ] {
        let (mut app, files, desktop) = app_with(&[(path, Some(facts(FileKind::Image, mime)))]);
        app.settings.get_mut().links = witty_config::LinksSettings::default();
        app.files = files;
        file_type(&desktop, path, mime);
        hovering(&mut app, file_target(path, None));
        let width = app.pane_rects(term(1)).0.width();
        assert_eq!(
            shown_pill(&app).text.starts_with("Preview in Witty"),
            preview
        );
        ctrl_click(&mut app, 5, 2);
        app.frame(FrameIn::idle());
        assert_eq!(app.pane_rects(term(1)).0.width() < width, preview);
        assert_eq!(opened(&desktop).is_empty(), preview);
    }
}
