//! A slow check may finish on its worker after the lane has answered. It can never open anything.

use std::path::Path;

use super::hung::{WAIT, hover};
use super::open_lane::{desktop_with_a_text_app, opened_ok};
use super::panics::open_url_job;
use super::*;
use witty_preview::{FileHead, PreviewError};

const URL: &str = "https://a.example/";
const BOUND: Duration = Duration::from_secs(5);

struct Held {
    files: Arc<FakeFiles>,
    head: bool,
    entered: Sender<()>,
    blocked: Receiver<()>,
    finished: Sender<()>,
}

impl Held {
    fn wait(&self) {
        self.entered.send(()).unwrap();
        let _ = self.blocked.recv_timeout(WAIT);
        let _ = self.finished.send(());
    }
}

impl FileReader for Held {
    fn facts(&self, path: &Path) -> Result<Option<FileFacts>, PreviewError> {
        if !self.head {
            self.wait();
        }
        self.files.facts(path)
    }
    fn head(&self, path: &Path) -> Result<Option<FileHead>, PreviewError> {
        if self.head {
            self.wait();
        }
        self.files.head(path)
    }
}

fn click() -> Job {
    Job::Open {
        open: Open::Path {
            deadline: Instant::now() + OPEN_TIMEOUT,
            path: "/a.txt".into(),
            kind: FileKind::Text,
        },
        origin: Origin::Link,
    }
}

fn failed_then_url(worker: &LinkWorker) {
    let first = worker.recv_timeout(BOUND);
    assert!(
        matches!(
            first,
            Some(Reply::Opened {
                result: Err(OpenFailure::Failed(_)),
                ..
            })
        ),
        "{first:?}"
    );
    assert_eq!(
        worker.recv_timeout(BOUND),
        Some(opened_ok(Open::Url(URL.into())))
    );
}

#[test]
fn a_stalled_file_or_head_cannot_open_after_the_next_url() {
    for head in [false, true] {
        let (entered, ready) = unbounded();
        let (gate, blocked) = unbounded();
        let (finished, done) = unbounded();
        let files = Arc::new(Held {
            files: FakeFiles::with(&[("/a.txt", Some(text()))]),
            head,
            entered,
            blocked,
            finished,
        });
        let desktop = desktop_with_a_text_app();
        let mut worker = LinkWorker::spawn(
            files,
            Arc::new(desktop.clone()),
            Arc::new(witty_platform::NoMountTable),
            false,
            || {},
        );
        worker.send(click());
        ready.recv_timeout(WAIT).unwrap();
        worker.send(open_url_job(URL));
        failed_then_url(&worker);
        drop(gate);
        done.recv_timeout(WAIT).unwrap();
        worker.send(open_url_job(URL));
        assert_eq!(
            worker.recv_timeout(WAIT),
            Some(opened_ok(Open::Url(URL.into())))
        );
        assert_eq!(
            desktop.calls(),
            [DesktopCall::Url(URL.into()), DesktopCall::Url(URL.into())]
        );
    }
}

#[test]
fn a_stalled_file_type_cannot_open_after_the_next_url() {
    let desktop = desktop_with_a_text_app();
    let gate = desktop.file_types.lock().unwrap();
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let mut worker = LinkWorker::spawn(
        files,
        Arc::new(desktop.clone()),
        Arc::new(witty_platform::NoMountTable),
        false,
        || {},
    );
    worker.send(click());
    worker.send(open_url_job(URL));
    failed_then_url(&worker);
    drop(gate);
    worker.send(open_url_job(URL));
    assert_eq!(
        worker.recv_timeout(WAIT),
        Some(opened_ok(Open::Url(URL.into())))
    );
    assert!(
        !desktop
            .calls()
            .iter()
            .any(|c| matches!(c, DesktopCall::Path(_)))
    );
}

#[test]
fn a_stalled_app_cannot_delay_the_next_hover_or_cache_an_unknown_answer() {
    let desktop = desktop_with_a_text_app();
    let gate = desktop.apps.lock().unwrap();
    let files = FakeFiles::with(&[
        ("/a.txt", Some(text())),
        (
            "/folder",
            Some(FileFacts {
                kind: FileKind::Folder,
                mime: None,
            }),
        ),
    ]);
    let mut worker = LinkWorker::spawn(
        files,
        Arc::new(desktop.clone()),
        Arc::new(witty_platform::NoMountTable),
        false,
        || {},
    );
    worker.send(hover("/a.txt", 1));
    assert!(matches!(
        worker.recv_timeout(BOUND),
        Some(Reply::Facts {
            request: 1,
            app: None,
            facts: Some(_),
            desktop: DesktopCheck::NotAsked,
            ..
        })
    ));
    worker.send(hover("/folder", 2));
    assert!(matches!(
        worker.recv_timeout(BOUND),
        Some(Reply::Facts {
            request: 2,
            facts: Some(_),
            ..
        })
    ));
    drop(gate);
    worker.send(hover("/a.txt", 3));
    assert!(matches!(
        worker.recv_timeout(WAIT),
        Some(Reply::Facts {
            request: 3,
            app: Some(_),
            ..
        })
    ));
}

#[test]
fn expired_clicks_do_not_even_check_the_file() {
    let desktop = desktop_with_a_text_app();
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    let mut core = WorkerCore::new(files.clone(), Arc::new(desktop.clone()), false);
    let deadline = Instant::now();
    for open in [
        Open::Path {
            path: "/a.txt".into(),
            kind: FileKind::Text,
            deadline,
        },
        Open::InTab {
            file: "/a.txt".into(),
            argv: vec!["vi".into()],
            source: crate::app::links::Source::Terminal(TerminalId::from(1)),
            deadline,
        },
        Open::Editor {
            file: "/a.txt".into(),
            argv: vec!["gedit".into()],
            deadline,
        },
    ] {
        assert!(matches!(
            open_with(&mut core, open),
            Err(OpenFailure::Failed(_))
        ));
    }
    assert_eq!(files.calls(), 0);
    assert_eq!(desktop.calls(), []);
}

#[test]
fn an_expired_tab_reply_cannot_launch_an_editor() {
    use crate::app::test_support::{term, term_view};
    let mut app = crate::app::ClientApp::for_test();
    app.add_term(term(1), term_view(80, 24, 10, 0));
    app.take_sent();
    app.link_worker = LinkWorker::new(
        Box::new(|_| None),
        Box::new(|_| None),
        Box::new(|tx| {
            tx.send(Reply::Opened {
                open: Open::InTab {
                    file: "/a.txt".into(),
                    argv: vec!["vi".into(), "/a.txt".into()],
                    source: crate::app::links::Source::Terminal(term(1)),
                    deadline: Instant::now(),
                },
                origin: Origin::Link,
                result: Ok(()),
            })
            .unwrap();
            None
        }),
    );
    app.drain_link_worker();
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, witty_protocol::ClientMsg::Launch { .. }))
    );
    assert!(app.notice.unwrap().0.contains("expired"));
}

#[test]
fn a_click_refuses_a_live_mount_at_a_symlink_step_but_retries_after_the_stall() {
    use super::gated_files::GatedFiles;
    use super::hung::{MOUNTS, fixed};
    use witty_platform::probe::test_support::TIMEOUT;

    let files = GatedFiles::with(&[("/hung/x", Some(text())), ("/hung/y", Some(text()))]);
    files.link("/alias", "/hung/y");
    let mut checks = HoverChecks::new(files.clone(), ProbeGuard::new(fixed(MOUNTS)), TIMEOUT);
    let gate = files.hang("/hung/x");
    assert!(matches!(
        checks.check("/hung/x"),
        super::super::checks::Checked::Late(_)
    ));
    let desktop = FakeDesktop::default();
    let mut core = WorkerCore::new(files.clone(), Arc::new(desktop.clone()), false);
    core.clicks = Some(checks.click_prober());
    let editor = |path: &str| Open::Editor {
        deadline: Instant::now() + OPEN_TIMEOUT,
        file: path.into(),
        argv: vec!["editor".into(), path.into()],
    };
    assert!(open_with(&mut core, editor("/alias")).is_err());
    assert_eq!(files.touches("/hung/y"), 0);
    assert_eq!(desktop.calls(), []);
    drop(gate);
    checks.settle_to(0);
    open_with(&mut core, editor("/hung/x")).unwrap();
    assert_eq!(
        desktop.calls(),
        [DesktopCall::Spawn(vec!["editor".into(), "/hung/x".into()])]
    );
}

#[test]
fn a_known_unsafe_file_stays_refused_when_desktop_metadata_times_out() {
    use super::super::{checks::Found, desktop_check::TypeApp};
    let files = FakeFiles::with(&[("/a.txt", Some(text()))]);
    files.set_head("/a.txt", 0o755, b"plain");
    let mut core = WorkerCore::new(files, Arc::new(FakeDesktop::default()), false);
    let expired = Instant::now();
    let found = Found {
        facts: text(),
        canonical: "/a.txt".into(),
    };
    assert!(matches!(
        core.refusal("/a.txt", &found, TypeApp::Cached(expired), expired),
        Ok(Some(witty_preview::DesktopRefusal::Executable))
    ));
}
