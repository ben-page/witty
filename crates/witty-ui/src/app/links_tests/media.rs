//! A media path shown in the terminal. Only the armed card starts preview work.
use super::super::test_support::{button, shapes};
use super::*;
use egui::{Event, Key};

const PATH: &str = "/tmp/screenshot.png";

fn media() -> (ClientApp, Arc<FakeFiles>, FakeDesktop) {
    let (mut app, files, desktop) = app_with(&[(PATH, Some(facts(FileKind::Image, "image/png")))]);
    app.files = files.clone();
    file_type(&desktop, PATH, "image/png");
    hovering(&mut app, file_target(PATH, None));
    (app, files, desktop)
}

fn arm(app: &mut ClientApp) {
    let here = at(app, 3, 2);
    app.hover_with(next(app), here, Modifiers::CTRL);
    app.hover_with(next(app), here, Modifiers::NONE);
}

fn card_button(app: &mut ClientApp) -> Pos2 {
    let out = app.frame(FrameIn::idle());
    let labels = shapes(&out);
    assert!(
        labels.iter().any(
            |l| matches!(l,egui::Shape::Text(t) if t.galley.text().contains("screenshot.png"))
        ),
        "missing path"
    );
    button(&out, "Open").center()
}

#[test]
fn card_survives_ctrl_release_and_opens_after_crossing_to_button() {
    let (mut app, _, desktop) = media();
    assert!(
        !shapes(&app.frame(FrameIn::idle())).iter().any(
            |l| matches!(l,egui::Shape::Text(t) if t.galley.text().contains("screenshot.png"))
        )
    );
    arm(&mut app);
    let pos = card_button(&mut app);
    app.move_to(pos);
    assert!(app.links.hover().is_some());
    for pressed in [true, false] {
        app.frame(FrameIn::new(vec![crate::test_events::primary(pos, pressed)]).after(0.1));
    }
    app.flush_worker();
    assert_eq!(opened(&desktop), [DesktopCall::Path(PATH.into())]);
}

#[test]
fn card_rechecks_deleted_file_on_click() {
    let (mut app, files, desktop) = media();
    arm(&mut app);
    let pos = card_button(&mut app);
    files.set(PATH, None);
    app.move_to(pos);
    for pressed in [true, false] {
        app.frame(FrameIn::new(vec![crate::test_events::primary(pos, pressed)]).after(0.1));
    }
    app.flush_worker();
    assert_eq!(opened(&desktop), Vec::<DesktopCall>::new());
    assert!(app.notice.is_some());
}

fn key(key: Key, modifiers: Modifiers, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers,
    }
}

#[test]
fn card_keys_stay_out_of_the_terminal() {
    for (key_name, mods) in [
        (Key::Escape, Modifiers::NONE),
        (Key::Enter, Modifiers::NONE),
    ] {
        let (mut app, _, desktop) = media();
        arm(&mut app);
        app.take_sent();
        if key_name == Key::Enter {
            app.frame(vec![key(Key::Tab, mods, true), key(Key::Tab, mods, false)]);
        }
        app.frame(vec![key(key_name, mods, true), key(key_name, mods, false)]);
        app.flush_worker();
        assert!(app.links.hover().is_none());
        assert_eq!(opened(&desktop).len(), usize::from(key_name == Key::Enter));
        assert!(
            !app.take_sent()
                .iter()
                .any(|m| matches!(m, ClientMsg::Key { .. } | ClientMsg::Text { .. }))
        );
    }
}

#[test]
fn preview_stays_off_a_redrawn_row() {
    let (mut app, _, _) = media();
    app.frame(FrameIn::idle());
    assert!(!app.over_media_card(at(&app, 4, 5)));
    arm(&mut app);
    let center = card_button(&mut app);
    assert!(app.over_media_card(center));
    write_rows(&mut app, &[(2, REDRAWN)]);
    assert!(!app.over_media_card(center));
}

#[test]
fn media_card_displays_safe_metadata_and_skips_late_results() {
    let (mut app, _, _) = media();
    arm(&mut app);
    let version = app.links.generation();
    let mut info =
        witty_preview::MediaPreview::new(facts(FileKind::Image, "image/png"), 1254, None);
    info.dimensions = Some((320, 200));
    info.title = Some("title\n\u{202e}tag".into());
    let info = Arc::new(info);
    app.media
        .receive(&app.ctx, version, Some(Arc::clone(&info)), next(&app) - 1.);
    let out = app.frame(FrameIn::idle());
    let lines: Vec<_> = shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.galley.text()),
            _ => None,
        })
        .collect();
    assert!(lines.iter().any(|l| l.contains("320 × 200")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("title��tag")), "{lines:?}");
    app.move_to(at(&app, 63, 20));
    assert!(app.links.hover().is_none());
    app.media.receive(&app.ctx, version, Some(info), next(&app));
    let out = app.frame(FrameIn::idle());
    assert!(
        !shapes(&out)
            .iter()
            .any(|l| matches!(l,egui::Shape::Text(t) if t.galley.text().contains("title")))
    );
}

#[test]
fn unfocused_open_button_leaves_terminal_shortcuts_alone() {
    for (k, mods) in [
        (Key::Enter, Modifiers::CTRL),
        (Key::Escape, Modifiers::ALT),
        (Key::Enter, Modifiers::NONE),
    ] {
        let (mut app, _, desktop) = media();
        arm(&mut app);
        app.take_sent();
        app.frame(vec![key(k, mods, true), key(k, mods, false)]);
        app.flush_worker();
        assert_eq!(opened(&desktop), Vec::<DesktopCall>::new());
        assert!(
            app.take_sent()
                .iter()
                .any(|m| matches!(m, ClientMsg::Key { .. }))
        );
    }
}

#[test]
fn late_thumbnail_leaves_file_details() {
    let (mut app, _, _) = media();
    arm(&mut app);
    let mut info =
        witty_preview::MediaPreview::new(facts(FileKind::Image, "image/png"), 12345, None);
    info.thumbnail = Some(witty_preview::Thumbnail {
        size: [2, 1],
        rgba: vec![255; 8],
    });
    app.media.receive(
        &app.ctx,
        app.links.generation(),
        Some(Arc::new(info)),
        next(&app) + 5.,
    );
    let out = app.frame(FrameIn::idle());
    assert!(
        shapes(&out)
            .iter()
            .any(|l| matches!(l,egui::Shape::Text(t) if t.galley.text().contains("12345 bytes")))
    );
    assert_eq!(app.media.thumbnail_size(), None);
}

#[test]
fn preview_must_match_hover_and_be_in_budget() {
    for (kind, mime, w, expected) in [
        (FileKind::Image, "image/png", 240, true),
        (FileKind::Image, "image/png", 241, false),
        (FileKind::Audio, "audio/mpeg", 2, false),
    ] {
        let (mut app, _, _) = media();
        arm(&mut app);
        let mut info = witty_preview::MediaPreview::new(facts(kind, mime), 12345, None);
        info.thumbnail = Some(witty_preview::Thumbnail {
            size: [w, 1],
            rgba: vec![255; w * 4],
        });
        app.media.receive(
            &app.ctx,
            app.links.generation(),
            Some(Arc::new(info)),
            next(&app) - 1.,
        );
        let output = app.frame(FrameIn::idle());
        assert_eq!(app.media.thumbnail_size(), expected.then_some([w, 1]));
        if expected {
            let actual = shapes(&output).into_iter().find_map(|shape| match shape {
                egui::Shape::Rect(m) if m.brush.is_some() => Some(m.rect.size()),
                _ => None,
            });
            assert_eq!(actual, Some(vec2(240., 1.)));
        }
    }
}

#[test]
fn refused_open_button_skips_tab() {
    let (mut app, files, desktop) = app_with(&[(PATH, Some(facts(FileKind::Image, "image/png")))]);
    app.files = files;
    file_type(&desktop, PATH, "text/plain");
    hovering(&mut app, file_target(PATH, None));
    arm(&mut app);
    app.take_sent();
    for k in [Key::Tab, Key::Enter] {
        app.frame(vec![
            key(k, Modifiers::NONE, true),
            key(k, Modifiers::NONE, false),
        ]);
    }
    app.flush_worker();
    assert_eq!(opened(&desktop), Vec::<DesktopCall>::new());
    assert!(
        app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Key { .. }))
    );
}

#[test]
fn a_stuck_preview_needs_ctrl_and_never_delays_open_or_shutdown() {
    use crossbeam_channel::bounded;
    use std::time::Duration;
    let (mut app, files, desktop) = media();
    let (read, called) = bounded(1);
    let (finish, block) = bounded::<()>(1);
    *files.on_preview.lock().unwrap() = Some(Box::new(move |path| {
        read.send(path.to_owned()).unwrap();
        let _ = block.recv_timeout(Duration::from_secs(5));
    }));
    app.frame(FrameIn::idle());
    assert!(called.try_recv().is_err());
    arm(&mut app);
    assert_eq!(
        called
            .recv_timeout(Duration::from_secs(2))
            .expect("no preview"),
        std::path::Path::new(PATH)
    );
    let pos = card_button(&mut app);
    app.move_to(pos);
    for pressed in [true, false] {
        app.frame(FrameIn::new(vec![crate::test_events::primary(pos, pressed)]).after(0.1));
    }
    app.flush_worker();
    assert_eq!(opened(&desktop), [DesktopCall::Path(PATH.into())]);
    drop(app);
    assert!(called.try_recv().is_err());
    finish.send(()).expect("worker hasn't timed out");
}
