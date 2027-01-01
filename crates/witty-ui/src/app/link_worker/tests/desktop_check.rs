//! The desktop check a hover's facts carry: for media always, for a text file when the window asks
//! (`Job::Facts`'s `desktop_check`), cached with the facts.

use super::*;
use witty_platform::ShellEditor;

/// A facts job for `path`, asking for a text file's desktop check when `desktop_check` is set.
fn checking(path: &str, desktop_check: bool) -> Job {
    Job::Facts {
        term: TerminalId::from(1),
        request: 7,
        path: path.into(),
        desktop_check,
    }
}

/// The desktop check `core` answers for `job` at `now`.
fn verdict(core: &mut WorkerCore, job: Job, now: Instant) -> DesktopCheck {
    let Reply::Facts { desktop, .. } = core.run(job, now) else {
        panic!("a facts reply");
    };
    desktop
}

/// How often `desktop` was asked for a file's type.
fn file_type_calls(desktop: &FakeDesktop) -> usize {
    desktop
        .calls()
        .iter()
        .filter(|c| matches!(c, DesktopCall::FileType(_)))
        .count()
}

/// How often `desktop` was asked for `mime`'s default app.
fn default_app_calls(desktop: &FakeDesktop, mime: &str) -> usize {
    desktop
        .calls()
        .iter()
        .filter(|c| matches!(c, DesktopCall::DefaultApp(m) if m == mime))
        .count()
}

/// `desktop`'s type for `path` is `file_type`.
fn typed(desktop: &FakeDesktop, path: &str, file_type: &str) {
    desktop
        .file_types
        .lock()
        .expect("file types lock")
        .push((path.into(), file_type.into()));
}

/// `desktop`'s default app for `mime` is `app`.
fn default_app(desktop: &FakeDesktop, mime: &str, app: DesktopApp) {
    desktop
        .apps
        .lock()
        .expect("apps lock")
        .push((mime.into(), app));
}

/// A text app the editor table knows.
fn kate() -> DesktopApp {
    app("org.kde.kate.desktop", "Kate")
}

/// A text app the editor table does not know: files go to the desktop.
fn viewer() -> DesktopApp {
    app("org.example.viewer.desktop", "Viewer")
}

#[test]
fn a_text_files_desktop_check_comes_with_its_facts() {
    let paths = ["/a.txt", "/run.sh", "/a.py", "/b.py", "/b.txt"];
    let entries: Vec<_> = paths.iter().map(|p| (*p, Some(text()))).collect();
    let files = FakeFiles::with(&entries);
    files.set_head("/run.sh", 0o100_644, b"#!/bin/sh\n");
    let desktop = FakeDesktop::default();
    default_app(&desktop, "text/plain", viewer());
    default_app(
        &desktop,
        "text/x-python",
        app("org.python.idle.desktop", "IDLE"),
    );
    for path in ["/a.txt", "/run.sh"] {
        typed(&desktop, path, "text/plain");
    }
    for path in ["/a.py", "/b.py"] {
        typed(&desktop, path, "text/x-python");
    }
    let mut core = WorkerCore::new(files, Arc::new(desktop.clone()), false);
    let now = Instant::now();
    for (path, want, why) in [
        (
            "/a.txt",
            DesktopCheck::Opens,
            "plain text whose type opens in the text app",
        ),
        ("/run.sh", DesktopCheck::Refused, "a shebang"),
        ("/a.py", DesktopCheck::Refused, "a type another app opens"),
        ("/b.py", DesktopCheck::Refused, "the same type again"),
        ("/b.txt", DesktopCheck::Refused, "no type known"),
    ] {
        assert_eq!(verdict(&mut core, checking(path, true), now), want, "{why}");
    }
    assert_eq!(
        default_app_calls(&desktop, "text/x-python"),
        1,
        "a type's app comes through the cache at a hover"
    );
}

#[test]
fn no_desktop_check_is_made_unless_asked() {
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let desktop = FakeDesktop::default();
    default_app(&desktop, "text/plain", viewer());
    typed(&desktop, "/a.txt", "text/plain");
    let mut core = WorkerCore::new(files, Arc::new(desktop.clone()), false);
    assert_eq!(
        verdict(&mut core, checking("/a.txt", false), Instant::now()),
        DesktopCheck::NotAsked
    );
    assert_eq!(
        file_type_calls(&desktop),
        0,
        "no xdg-mime for an editor's file"
    );
}

#[test]
fn a_media_file_is_always_checked() {
    let files = FakeFiles::with(&[
        ("/a.png", Some(png())),
        ("/b.png", Some(png())),
        ("/c.png", Some(png())),
    ]);
    let desktop = FakeDesktop::default();
    typed(&desktop, "/a.png", "image/png");
    // A bare top type, as a broken `xdg-mime` could answer: not a type of its own.
    typed(&desktop, "/b.png", "image/");
    typed(&desktop, "/c.png", "image/svg+xml");
    let mut core = WorkerCore::new(files, Arc::new(desktop), false);
    let now = Instant::now();
    for (path, want) in [
        ("/a.png", DesktopCheck::Opens),
        ("/b.png", DesktopCheck::Refused),
        ("/c.png", DesktopCheck::Refused),
    ] {
        assert_eq!(
            verdict(&mut core, checking(path, false), now),
            want,
            "{path}"
        );
    }
}

#[test]
fn the_desktop_check_is_cached_with_the_facts() {
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let desktop = FakeDesktop::default();
    default_app(&desktop, "text/plain", viewer());
    typed(&desktop, "/a.txt", "text/plain");
    let mut core = WorkerCore::new(files, Arc::new(desktop.clone()), false);
    let t0 = Instant::now();
    for t in [t0, t0 + FACTS_TTL.saturating_sub(Duration::from_millis(1))] {
        assert_eq!(
            verdict(&mut core, checking("/a.txt", true), t),
            DesktopCheck::Opens
        );
    }
    assert_eq!(
        file_type_calls(&desktop),
        1,
        "checked once within FACTS_TTL"
    );
    assert_eq!(
        verdict(&mut core, checking("/a.txt", true), t0 + FACTS_TTL),
        DesktopCheck::Opens
    );
    assert_eq!(file_type_calls(&desktop), 2, "checked again once expired");
}

#[test]
fn a_check_asked_after_its_facts_were_cached_is_made() {
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let desktop = FakeDesktop::default();
    default_app(&desktop, "text/plain", viewer());
    typed(&desktop, "/a.txt", "text/plain");
    let mut core = WorkerCore::new(files.clone(), Arc::new(desktop.clone()), false);
    let now = Instant::now();
    assert_eq!(
        verdict(&mut core, checking("/a.txt", false), now),
        DesktopCheck::NotAsked
    );
    for _ in 0..2 {
        assert_eq!(
            verdict(&mut core, checking("/a.txt", true), now),
            DesktopCheck::Opens,
            "a job that asks is answered"
        );
    }
    assert_eq!(files.calls(), 1, "the facts came from the cache");
    assert_eq!(
        file_type_calls(&desktop),
        1,
        "the check is cached once made"
    );
}

#[test]
fn a_known_text_app_needs_no_desktop_check() {
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let desktop = FakeDesktop::default();
    default_app(&desktop, "text/plain", kate());
    typed(&desktop, "/a.txt", "text/plain");
    let mut core = WorkerCore::new(files, Arc::new(desktop.clone()), false);
    assert_eq!(
        verdict(&mut core, checking("/a.txt", true), Instant::now()),
        DesktopCheck::NotAsked,
        "the first hover"
    );
    assert_eq!(
        file_type_calls(&desktop),
        0,
        "no xdg-mime for an editor's file"
    );
}

#[test]
fn a_login_shell_editor_needs_no_desktop_check() {
    for (visual, editor, want, calls) in [
        (None, Some("vim"), DesktopCheck::NotAsked, 0),
        (Some("  "), None, DesktopCheck::Opens, 1),
    ] {
        let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
        let desktop = FakeDesktop::default();
        default_app(&desktop, "text/plain", viewer());
        typed(&desktop, "/a.txt", "text/plain");
        *desktop.login_editor.lock().expect("login editor lock") = Some(ShellEditor {
            visual: visual.map(Into::into),
            editor: editor.map(Into::into),
        });
        let mut core = WorkerCore::new(files, Arc::new(desktop.clone()), true);
        assert_eq!(
            verdict(&mut core, checking("/a.txt", true), Instant::now()),
            want,
            "visual {visual:?}, editor {editor:?}"
        );
        assert_eq!(
            file_type_calls(&desktop),
            calls,
            "visual {visual:?}, editor {editor:?}"
        );
    }
}

#[test]
fn a_text_app_changed_to_an_unknown_one_is_checked() {
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let desktop = FakeDesktop::default();
    default_app(&desktop, "text/plain", kate());
    typed(&desktop, "/a.txt", "text/plain");
    let mut core = WorkerCore::new(files, Arc::new(desktop.clone()), false);
    let t0 = Instant::now();
    assert_eq!(
        verdict(&mut core, checking("/a.txt", true), t0),
        DesktopCheck::NotAsked
    );
    assert_eq!(file_type_calls(&desktop), 0);
    desktop.apps.lock().expect("apps lock").clear();
    default_app(&desktop, "text/plain", viewer());
    assert_eq!(
        verdict(&mut core, checking("/a.txt", true), t0 + APPS_TTL),
        DesktopCheck::Opens,
        "the new app is seen after APPS_TTL"
    );
    assert_eq!(file_type_calls(&desktop), 1);
}

#[test]
fn a_cached_verdict_is_not_used_when_the_plan_is_an_editor() {
    let files = FakeFiles::with(&[("/a.txt", Some(text())), ("/b.txt", Some(text()))]);
    let desktop = FakeDesktop::default();
    default_app(&desktop, "text/plain", viewer());
    typed(&desktop, "/a.txt", "text/plain");
    let mut core = WorkerCore::new(files, Arc::new(desktop.clone()), false);
    let t0 = Instant::now();
    // The text app is cached at `t0`; a's facts and `Opens` are cached later, and outlive it.
    verdict(&mut core, checking("/b.txt", true), t0);
    let t1 = t0 + APPS_TTL.saturating_sub(FACTS_TTL / 2);
    assert_eq!(
        verdict(&mut core, checking("/a.txt", true), t1),
        DesktopCheck::Opens
    );
    // The text app becomes a known editor and its cached answer expires; a's facts are still fresh.
    desktop.apps.lock().expect("apps lock").clear();
    default_app(&desktop, "text/plain", kate());
    assert_eq!(
        verdict(&mut core, checking("/a.txt", true), t0 + APPS_TTL),
        DesktopCheck::NotAsked,
        "a cached Opens is not shown for an editor's file"
    );
}

#[test]
fn a_click_cannot_authorize_a_custom_type_with_a_previous_text_app() {
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let desktop = FakeDesktop::default();
    typed(&desktop, "/a.txt", "text/custom");
    default_app(&desktop, "text/custom", viewer());
    default_app(&desktop, "text/plain", viewer());
    let mut core = WorkerCore::new(files, Arc::new(desktop.clone()), false);
    let open = || Open::Path {
        deadline: Instant::now() + OPEN_TIMEOUT,
        path: "/a.txt".into(),
        kind: FileKind::Text,
    };
    open_with(&mut core, open()).unwrap();
    desktop
        .apps
        .lock()
        .unwrap()
        .retain(|(mime, _)| mime != "text/plain");
    default_app(&desktop, "text/plain", kate());
    assert!(matches!(
        open_with(&mut core, open()),
        Err(OpenFailure::NotForDesktop { text: true })
    ));
    assert_eq!(default_app_calls(&desktop, "text/plain"), 2);
}

/// An Ogg file as the reader sniffs it. The desktop may have a narrower type for it, by what is in it.
fn ogg() -> FileFacts {
    FileFacts {
        kind: FileKind::Audio,
        mime: Some("audio/ogg".into()),
    }
}

/// The app that `core` names for a file at `path` at `now`, and what its desktop check says.
fn named(core: &mut WorkerCore, path: &str, now: Instant) -> (Option<String>, DesktopCheck) {
    let Reply::Facts { app, desktop, .. } = core.run(checking(path, false), now) else {
        panic!("a facts reply");
    };
    (app.map(|a| a.name), desktop)
}

#[test]
fn a_media_files_app_is_that_of_the_desktops_type() {
    let files = FakeFiles::with(&[("/a.ogg", Some(ogg())), ("/b.ogg", Some(ogg()))]);
    let desktop = FakeDesktop::default();
    typed(&desktop, "/a.ogg", "audio/x-vorbis+ogg");
    default_app(&desktop, "audio/ogg", app("other.desktop", "Other"));
    let mut core = WorkerCore::new(files, Arc::new(desktop.clone()), false);
    let now = Instant::now();
    // No app has the desktop's type, and that of the sniffed type would be the wrong one.
    assert_eq!(named(&mut core, "/a.ogg", now), (None, DesktopCheck::Opens));
    default_app(&desktop, "audio/x-vorbis+ogg", app("p.desktop", "Player"));
    let now = now + APPS_TTL;
    let player = (Some("Player".to_owned()), DesktopCheck::Opens);
    assert_eq!(named(&mut core, "/a.ogg", now), player);
    // The type is asked once for each look at the file, and answers the check too.
    assert_eq!(named(&mut core, "/a.ogg", now), player);
    assert_eq!(file_type_calls(&desktop), 2);
    assert_eq!(default_app_calls(&desktop, "audio/ogg"), 0);
    // The desktop has no type for it: no app is named, and it does not open.
    assert_eq!(
        named(&mut core, "/b.ogg", now),
        (None, DesktopCheck::Refused)
    );
    assert_eq!(file_type_calls(&desktop), 3);
}
