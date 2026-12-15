//! The desktop check a hover's facts carry: for media always, for a text file when the window asks
//! (`Job::Facts`'s `desktop_check`), cached with the facts.

use super::*;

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

fn kate() -> DesktopApp {
    app("org.kde.kate.desktop", "Kate")
}

#[test]
fn a_text_files_desktop_check_comes_with_its_facts() {
    let paths = ["/a.txt", "/run.sh", "/a.py", "/b.py", "/b.txt"];
    let entries: Vec<_> = paths.iter().map(|p| (*p, Some(text()))).collect();
    let files = FakeFiles::with(&entries);
    files.set_head("/run.sh", 0o100_644, b"#!/bin/sh\n");
    let desktop = FakeDesktop::default();
    default_app(&desktop, "text/plain", kate());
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
    default_app(&desktop, "text/plain", kate());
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
    default_app(&desktop, "text/plain", kate());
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
    default_app(&desktop, "text/plain", kate());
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
