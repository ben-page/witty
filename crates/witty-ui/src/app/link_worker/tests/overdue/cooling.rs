//! A file that answered late: its path cools down for longer than its facts stay fresh, and meanwhile a hover gets what
//! was last found there.

use witty_platform::probe::{COOL_DOWN_MAX, COOL_DOWN_START};

use super::*;

impl Pooled {
    /// Hovers `path`, whose check hangs at `at` past the deadline and then answers, and waits until `left` threads are
    /// stuck; the late reply.
    fn answers_late(
        &mut self,
        files: &GatedFiles,
        path: &str,
        at: &str,
        left: usize,
    ) -> Option<Reply> {
        let stuck = files.hang(at);
        self.hangs(path, 1, &stuck);
        drop(stuck.open);
        let reply = self.next_late();
        self.core.checks.as_mut().expect("checks").settle_to(left);
        reply
    }
}

#[test]
fn a_slow_file_stays_a_link_while_its_path_cools() {
    let files = files();
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    let late = p.answers_late(&files, "/hung/x", "/hung/x", 0);
    assert_eq!(late, Some(answer(1, Some(text()))));
    p.pass(FACTS_TTL);
    assert_eq!(p.answers("/hung/x", 2), answer(2, Some(text())));
    p.pass(COOL_DOWN_START.saturating_sub(FACTS_TTL + Duration::from_millis(1)));
    assert_eq!(p.answers("/hung/x", 3), answer(3, Some(text())));
    assert_eq!(files.asked("/hung/x"), 1, "the reader was not called again");
}

#[test]
fn a_slow_file_behind_a_link_stays_a_link_while_it_cools() {
    let files = files();
    files.link("/home/l", "/hung/x");
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    let late = p.answers_late(&files, "/home/l", "/hung/x", 0);
    assert_eq!(late, Some(answer(1, Some(text()))));
    let (reads, touches) = (files.inner.calls(), files.touches("/hung/x"));
    p.pass(FACTS_TTL);
    assert_eq!(p.answers("/home/l", 2), answer(2, Some(text())));
    assert_eq!(
        files.asked("/home/l"),
        2,
        "its walk ran to the refused step"
    );
    assert_eq!(files.touches("/hung/x"), touches, "and no further");
    assert_eq!(files.inner.calls(), reads);
}

#[test]
fn a_slow_file_is_checked_again_past_its_cool_down() {
    let files = files();
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    p.answers_late(&files, "/hung/x", "/hung/x", 0);
    files.inner.set("/hung/x", None);
    p.pass(COOL_DOWN_START);
    assert_eq!(
        p.answers("/hung/x", 2),
        answer(2, None),
        "deleted meanwhile"
    );
    assert_eq!(files.asked("/hung/x"), 2);
}

#[test]
fn a_file_that_turned_out_missing_late_stays_no_link() {
    let files = files();
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    assert_eq!(p.answers("/hung/x", 1), answer(1, Some(text())));
    p.pass(FACTS_TTL);
    files.inner.set("/hung/x", None);
    let late = p.answers_late(&files, "/hung/x", "/hung/x", 0);
    assert_eq!(late, Some(answer(1, None)));
    p.pass(FACTS_TTL);
    assert_eq!(p.answers("/hung/x", 2), answer(2, None));
    assert_eq!(files.asked("/hung/x"), 2, "the reader was not called again");
}

#[test]
fn old_facts_on_a_stuck_mount_are_not_used() {
    let files = files();
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    assert_eq!(p.answers("/hung/y", 1), answer(1, Some(text())));
    p.pass(FACTS_TTL);
    let stuck = files.hang("/hung/x");
    p.hangs("/hung/x", 2, &stuck);
    assert!(p.core.facts.last("/hung/y").is_some(), "still kept");
    assert_eq!(p.answers("/hung/y", 3), answer(3, None));
    assert_eq!(files.asked("/hung/y"), 1, "refused");
}

#[test]
fn a_late_walk_that_comes_to_a_cooling_path_is_answered_from_the_last_facts() {
    let files = GatedFiles::with(&[("/m2/y", Some(text()))]);
    files.link("/m1/a", "/m2/y");
    let mut p = Pooled::new(&files, no_desktop(), &["/", "/m1", "/m2"]);
    assert_eq!(p.answers("/m1/a", 1), answer(1, Some(text())));
    p.pass(FACTS_TTL);
    let at_link = files.hang("/m1/a");
    p.hangs("/m1/a", 2, &at_link);
    p.answers_late(&files, "/m2/y", "/m2/y", 1);
    assert_eq!(p.core.answer(hover("/m1/a", 3), p.now), None, "it joins");
    drop(at_link.open);
    assert_eq!(p.next_late(), Some(answer(3, Some(text()))));
}

#[test]
fn a_late_answer_outlives_a_prune() {
    let files = files();
    let mut p = Pooled::new(&files, no_desktop(), MOUNTS);
    p.answers_late(&files, "/hung/x", "/hung/x", 0);
    assert_eq!(p.answers("/a.txt", 2), answer(2, Some(text())));
    p.pass(FACTS_TTL);
    let fill = |p: &mut Pooled| {
        for n in 0..100 {
            p.core.facts.insert(format!("/f{n}"), None, p.now);
        }
    };
    fill(&mut p);
    assert!(!p.core.facts.holds("/a.txt"), "the others were pruned");
    assert_eq!(p.answers("/hung/x", 3), answer(3, Some(text())));
    assert_eq!(files.asked("/hung/x"), 1);
    // No cool-down is longer, so after it the entry is pruned like any other.
    p.pass(COOL_DOWN_MAX.saturating_sub(FACTS_TTL));
    fill(&mut p);
    assert!(!p.core.facts.holds("/hung/x"));
}

/// Asking for a file's type reads the file.
#[test]
fn a_cooling_file_has_the_app_of_the_type_kept() {
    let desktop = FakeDesktop::default();
    desktop
        .file_types
        .lock()
        .expect("file types lock")
        .push(("/hung/x".into(), "image/png".into()));
    desktop
        .apps
        .lock()
        .expect("apps lock")
        .push(("image/png".into(), app("viewer.desktop", "Viewer")));
    let named = |reply: Reply| match reply {
        Reply::Facts { app, .. } => app.map(|a| a.name),
        other => panic!("a facts reply, not {other:?}"),
    };
    for (waited, expected) in [(true, Some("Viewer".to_owned())), (false, None)] {
        let files = files();
        files.inner.set("/hung/x", Some(png()));
        let mut p = Pooled::new(&files, Arc::new(desktop.clone()), MOUNTS);
        if waited {
            let late = p.answers_late(&files, "/hung/x", "/hung/x", 0);
            assert_eq!(late.and_then(named), expected);
        } else {
            let stuck = files.hang("/hung/x");
            p.hangs("/hung/x", 1, &stuck);
            p.answers("/a.txt", 2);
            drop(stuck.open);
            assert_eq!(p.next_late(), None);
            p.core.checks.as_mut().expect("checks").settle_to(0);
        }
        p.pass(FACTS_TTL);
        let before = desktop.calls().len();
        assert_eq!(named(p.answers("/hung/x", 3)), expected, "{waited}");
        let asked = desktop.calls().split_off(before);
        assert!(
            !asked.iter().any(|c| matches!(c, DesktopCall::FileType(_))),
            "{asked:?}"
        );
    }
}

#[test]
fn a_cooling_files_desktop_check_is_the_one_kept() {
    let png_at = |files: &GatedFiles| files.inner.set("/hung/x", Some(png()));
    let desktop = FakeDesktop::default();
    desktop
        .file_types
        .lock()
        .expect("file types lock")
        .push(("/hung/x".into(), "image/png".into()));
    let asked = || {
        let calls = desktop.calls();
        let types = calls
            .iter()
            .filter(|c| matches!(c, DesktopCall::FileType(_)));
        types.count()
    };
    let desktop_of = |reply: Reply| match reply {
        Reply::Facts { facts, desktop, .. } => {
            assert_eq!(facts, Some(png()));
            desktop
        }
        other => panic!("a facts reply, not {other:?}"),
    };
    // The late answer's own hover made the check.
    let files = files();
    png_at(&files);
    let mut p = Pooled::new(&files, Arc::new(desktop.clone()), MOUNTS);
    let late = p.answers_late(&files, "/hung/x", "/hung/x", 0);
    assert_eq!(late.map(desktop_of), Some(DesktopCheck::Opens));
    p.pass(FACTS_TTL);
    assert_eq!(desktop_of(p.answers("/hung/x", 2)), DesktopCheck::Opens);
    assert_eq!(asked(), 1);
    // No hover waited for the late answer, so none was made, and none is while the path cools.
    let files = super::files();
    png_at(&files);
    let mut p = Pooled::new(&files, Arc::new(desktop.clone()), MOUNTS);
    let stuck = files.hang("/hung/x");
    p.hangs("/hung/x", 1, &stuck);
    p.answers("/a.txt", 2);
    drop(stuck.open);
    assert_eq!(p.next_late(), None);
    p.core.checks.as_mut().expect("checks").settle_to(0);
    p.pass(FACTS_TTL);
    assert_eq!(desktop_of(p.answers("/hung/x", 3)), DesktopCheck::NotAsked);
    assert_eq!(asked(), 1);
}

#[test]
fn a_refusal_kept_for_a_cooling_file_leaves_the_decision_to_the_click() {
    let files = files();
    files.inner.set("/hung/x", Some(png()));
    // `xdg-mime` gives no type, as when the slow disk holds it past its deadline, so the check refuses.
    let desktop = FakeDesktop::default();
    let mut p = Pooled::new(&files, Arc::new(desktop.clone()), MOUNTS);
    let desktop_of = |reply: Reply| match reply {
        Reply::Facts { facts, desktop, .. } => {
            assert_eq!(facts, Some(png()));
            desktop
        }
        other => panic!("a facts reply, not {other:?}"),
    };
    let late = p.answers_late(&files, "/hung/x", "/hung/x", 0);
    assert_eq!(late.map(desktop_of), Some(DesktopCheck::Refused));
    let asked = desktop.calls().len();
    p.pass(FACTS_TTL);
    assert_eq!(desktop_of(p.answers("/hung/x", 2)), DesktopCheck::NotAsked);
    assert_eq!(desktop.calls().len(), asked, "and no check was made");
}
