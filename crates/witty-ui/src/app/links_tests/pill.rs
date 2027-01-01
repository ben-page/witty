//! The pill: when it shows, where it sits, and its text for each target.

use super::*;

#[test]
fn the_pill_shows_only_while_armed() {
    let mut app = app();
    crate::chrome::install_fonts(&app.ctx);
    hovering_url(&mut app, 3, 2, 2, 10);
    let mut drawn = Some(Rect::NOTHING);
    let t = next(&app);
    app.pass_in(AREA, t, Vec::new(), |app, ui| {
        drawn = app.draw_link_pill(ui);
    });
    assert_eq!(drawn, None, "plain hover only underlines");
}

#[test]
fn the_pill_goes_while_a_menu_is_open() {
    let mut app = app();
    crate::chrome::install_fonts(&app.ctx);
    hovering_url(&mut app, 3, 2, 2, 10);
    let here = at(&app, 3, 2);
    app.hover_with(next(&app), here, Modifiers::CTRL);
    let pill = |app: &ClientApp| {
        app.ctx.memory(|m| {
            let pill =
                egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("witty-link-pill"));
            m.areas().visible_last_frame(&pill)
        })
    };
    assert!(pill(&app), "the pill shows");
    app.toggle_menu_mode();
    let press = crate::test_events::key_event(egui::Key::E, true, false, Modifiers::NONE);
    let soon = next(&app);
    app.frame(FrameIn::new(vec![press]).at(soon));
    assert!(app.links.hover().is_some_and(|h| h.armed), "still armed");
    assert!(!pill(&app), "the pill stays by a menu");
}

/// The pill's rect and the cell's for a hover held with Ctrl at terminal 1's cell (`col`, `row`),
/// its grid its pane's size (as a window sizes it); `row` is given the grid's height.
fn armed_pill(col: u16, row: impl FnOnce(u16) -> u16) -> (Rect, Rect) {
    let mut app = app();
    let (cols, rows) = app.cells_in(app.pane_rects(term(1)).0);
    app.add_term(term(1), term_view(cols, rows, 10, 0));
    let row = row(rows);
    crate::chrome::install_fonts(&app.ctx);
    hovering_url(&mut app, col, row, col, col + 8);
    let here = at(&app, col, row);
    app.hover_with(next(&app), here, Modifiers::CTRL);
    let mut rect = None;
    for _ in 0..3 {
        let t = next(&app);
        app.pass_in(AREA, t, Vec::new(), |app, ui| rect = app.draw_link_pill(ui));
    }
    (rect.expect("the pill is drawn"), cell_rect(&app, col, row))
}

#[test]
fn the_pill_flips_above_at_the_bottom_row() {
    let (pill, cell) = armed_pill(2, |_| 3);
    assert!(
        pill.top() >= cell.bottom(),
        "under the link: {pill:?} {cell:?}"
    );
    assert!((pill.left() - cell.left()).abs() < 1.0, "at its first cell");
    let (pill, cell) = armed_pill(2, |rows| rows - 1);
    assert!(
        pill.bottom() <= cell.top(),
        "above the link: {pill:?} {cell:?}"
    );
    let (_, outer) = app().pane_rects(term(1));
    assert!(outer.contains_rect(pill), "inside the pane");
}

/// `text` with `bold` as the bold part.
fn pill(text: &str, bold: Option<&str>) -> PillText {
    PillText {
        text: text.into(),
        bold: bold.map(|b| {
            let at = text.find(b).expect("the bold part is in the text");
            at..at + b.len()
        }),
    }
}

#[test]
fn pill_text_for_each_target() {
    let home = Some("/home/u");
    let text = facts(FileKind::Text, "text/plain");
    let src = file_target("/home/u/src/main.rs", Some(12));
    assert_eq!(
        pill_text(&src, Some(&text), Opener::Editor("Kate"), home),
        pill("Open in Kate · ~/src/main.rs, line 12", Some("Kate")),
        "a text file at a line"
    );
    assert_eq!(
        pill_text(
            &file_target("/home/u/src/main.rs", None),
            Some(&text),
            Opener::Editor("Kate"),
            home
        ),
        pill("Open in Kate · ~/src/main.rs", Some("Kate")),
        "a text file with no line"
    );
    assert_eq!(
        pill_text(&src, Some(&text), Opener::Desktop, home),
        pill("Open · ~/src/main.rs", None),
        "a text file for the desktop opener, which cannot open at a line"
    );
    let png = facts(FileKind::Image, "image/png");
    let shot = file_target("/home/u/shot.png", None);
    assert_eq!(
        pill_text(&shot, Some(&png), Opener::App("Gwenview"), home),
        pill("Open in Gwenview · ~/shot.png", Some("Gwenview")),
        "media"
    );
    assert_eq!(
        pill_text(&shot, Some(&png), Opener::Desktop, home),
        pill("Open · ~/shot.png", None),
        "media with no known app"
    );
    let dir = facts(FileKind::Folder, "inode/directory");
    let folder =
        |path: &str| pill_text(&file_target(path, None), Some(&dir), Opener::Desktop, home);
    assert_eq!(
        folder("/tmp/out"),
        pill("Open folder · /tmp/out", None),
        "a folder"
    );
    assert_eq!(
        folder("/home/u"),
        pill("Open folder · ~", None),
        "home itself"
    );
    assert_eq!(
        folder("/home/uv/x"),
        pill("Open folder · /home/uv/x", None),
        "a sibling of home is not under it"
    );
    let plain = |target: &LinkTargetView, facts: Option<&FileFacts>| {
        pill_text(target, facts, Opener::Desktop, home)
    };
    assert_eq!(
        plain(
            &LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example/x")),
            None
        ),
        pill("Open https://a.example/x", Some("https://a.example/x")),
        "a URL"
    );
    let bin = facts(FileKind::Other, "application/x-executable");
    assert_eq!(
        plain(&file_target("/home/u/bin/tool", None), Some(&bin)),
        pill("~/bin/tool · Witty opens text, PDFs and media only", None),
        "another file type"
    );
    assert_eq!(
        plain(
            &LinkTargetView::RefusedScheme(witty_protocol::WireText::cut("ssh")),
            None
        ),
        pill("Witty doesn't open ssh: links", None),
        "another scheme"
    );
    assert_eq!(
        plain(
            &LinkTargetView::RefusedHost(witty_protocol::WireText::cut("box")),
            None
        ),
        pill("File on box, not this computer", None),
        "another machine's file"
    );
}

#[test]
fn pill_text_for_a_file_the_desktop_wont_take() {
    let home = Some("/home/u");
    let text = facts(FileKind::Text, "text/plain");
    let src = file_target("/home/u/src/main.rs", Some(12));
    let png = facts(FileKind::Image, "image/png");
    let shot = file_target("/home/u/shot.png", None);
    assert_eq!(
        pill_text(
            &src,
            Some(&text),
            Opener::NotForDesktop { text: true },
            home
        ),
        pill(
            "Witty won't hand ~/src/main.rs to the desktop; set [links] editor to open it",
            None
        ),
        "a text file the desktop won't take, which an editor may open"
    );
    assert_eq!(
        pill_text(
            &shot,
            Some(&png),
            Opener::NotForDesktop { text: false },
            home
        ),
        pill("Witty won't hand ~/shot.png to the desktop", None),
        "media the desktop won't take"
    );
}

#[test]
fn pill_text_escapes_controls_and_bidi() {
    let target = LinkTargetView::Url(WireText::cut(
        "https://a.example/\u{202E}x\x1b[2J\u{85}\u{2067}y\u{200E}\u{200F}\u{61C}\u{2028}\u{2029}z",
    ));
    let shown = "https://a.example/\u{FFFD}x\u{FFFD}[2J\u{FFFD}\u{FFFD}y\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}z";
    assert_eq!(
        pill_text(&target, None, Opener::Desktop, None),
        pill(&format!("Open {shown}"), Some(shown))
    );
    let host = LinkTargetView::RefusedHost(witty_protocol::WireText::cut("evil\u{202D}\u{7f}"));
    assert_eq!(
        pill_text(&host, None, Opener::Desktop, None).text,
        "File on evil\u{FFFD}\u{FFFD}, not this computer"
    );
    let text = facts(FileKind::Text, "text/plain");
    assert_eq!(
        pill_text(
            &file_target("/a\u{9b}b", None),
            Some(&text),
            Opener::Editor("Ka\u{1b}te"),
            None
        ),
        pill("Open in Ka\u{FFFD}te · /a\u{FFFD}b", Some("Ka\u{FFFD}te"))
    );
}

#[test]
fn a_long_path_keeps_its_file_name() {
    let dir = facts(FileKind::Folder, "inode/directory");
    // 400 characters, two bytes each in the middle: the cut must fall between characters.
    let path = format!(
        "/start/{}/end-name.rs",
        "é".repeat(400 - "/start//end-name.rs".len())
    );
    assert_eq!(path.chars().count(), 400);
    let shown = pill_text(&file_target(&path, None), Some(&dir), Opener::Desktop, None).text;
    let shown = shown
        .strip_prefix("Open folder · ")
        .expect("the folder pill");
    assert_eq!(shown.chars().count(), 300, "{shown}");
    assert!(shown.starts_with("/start/é"), "{shown}");
    assert!(
        shown.ends_with("é/end-name.rs"),
        "the file name stays: {shown}"
    );
    assert_eq!(
        shown.matches('…').count(),
        1,
        "elided once in the middle: {shown}"
    );
    let short = "/a/b.rs";
    assert_eq!(
        pill_text(&file_target(short, None), Some(&dir), Opener::Desktop, None).text,
        "Open folder · /a/b.rs",
        "short text is whole"
    );
}

#[test]
fn a_text_file_pill_names_the_editor_plan_open_chose() {
    let mut app = app();
    app.editor_env.visual = Some("nvim".into());
    app.profiles.home = Some("/home/u".into());
    let text = facts(FileKind::Text, "text/plain");
    let files = FakeFiles::with(&[("/home/u/a.rs", Some(text))]);
    let desktop = FakeDesktop::default();
    desktop.apps.lock().expect("apps lock").push((
        "text/plain".into(),
        DesktopApp {
            id: "org.kde.kate.desktop".into(),
            name: "Kate".into(),
        },
    ));
    app.link_worker = LinkWorker::inline(files, Arc::new(desktop));
    app.move_to(at(&app, 3, 2));
    let (a, _) = one_request(&app);
    let target = LinkTargetView::File {
        path: witty_protocol::WireText::cut("/home/u/a.rs"),
        line: Some(4),
        col: None,
    };
    answer(&mut app, a, Some(link(2, 2, 10, target)));
    app.flush_worker();
    let mut hover = app.links.hover().expect("hovering").clone();
    assert_eq!(hover.app.as_ref().map(|a| a.name.as_str()), Some("Kate"));
    let shown = app.hover_pill_text(&hover);
    assert!(
        shown.text.starts_with("Open in ") && shown.text.ends_with(" · ~/a.rs, line 4"),
        "{shown:?}"
    );
    assert_ne!(shown.bold, None, "$VISUAL names the editor");
    // With no $VISUAL or $EDITOR, the desktop's text app.
    app.editor_env.visual = None;
    let shown = app.hover_pill_text(&hover);
    assert_eq!(shown, pill("Open in Kate · ~/a.rs, line 4", Some("Kate")));
    // No editor known at all: the desktop opener, which cannot open at a line.
    hover.app = None;
    assert_eq!(app.hover_pill_text(&hover), pill("Open · ~/a.rs", None));
}
