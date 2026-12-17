//! The link worker's launch jobs: through the window opener, with no worker, and on the launch thread.

use super::*;

/// A window opener that fails with `error` (or succeeds, with `None`), recording each launch and the name of the
/// thread it ran on.
#[derive(Clone)]
pub(super) struct OpenRecorder {
    calls: Calls<WindowLaunch>,
    error: Option<&'static str>,
}

impl OpenRecorder {
    pub(super) fn failing(error: &'static str) -> Self {
        Self {
            calls: Arc::default(),
            error: Some(error),
        }
    }

    pub(super) fn working() -> Self {
        Self {
            calls: Arc::default(),
            error: None,
        }
    }

    pub(super) fn opener(&self) -> WindowOpener {
        let me = self.clone();
        WindowOpener(Arc::new(move |l: WindowLaunch| {
            me.calls
                .lock()
                .expect("open calls lock")
                .push((std::thread::current().name().map(str::to_owned), l));
            me.error.map_or(Ok(()), |e| Err(io::Error::other(e)))
        }))
    }

    pub(super) fn calls(&self) -> Vec<(Option<String>, WindowLaunch)> {
        self.calls.lock().expect("open calls lock").clone()
    }
}

pub(super) fn a_launch() -> WindowLaunch {
    WindowLaunch {
        target: WindowTarget::Workspace(witty_protocol::WorkspaceId::from(3)),
        activation_token: witty_platform::ActivationToken::new("tok"),
    }
}

pub(super) fn launch_job(open: &OpenRecorder) -> Job {
    Job::Launch {
        open: open.opener(),
        launch: a_launch(),
    }
}

#[test]
fn a_launch_runs_through_the_window_opener_and_answers_its_outcome() {
    let mut core = WorkerCore::new(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
    );
    let failing = OpenRecorder::failing("no display");
    assert_eq!(
        core.run(launch_job(&failing), Instant::now()),
        Reply::Launched {
            shows: a_launch().target,
            result: Err("no display".into()),
        }
    );
    let opened: Vec<_> = failing.calls().into_iter().map(|(_, l)| l).collect();
    assert_eq!(opened, [a_launch()], "once, with its target and token");
    let working = OpenRecorder::working();
    assert_eq!(
        core.run(launch_job(&working), Instant::now()),
        Reply::Launched {
            shows: a_launch().target,
            result: Ok(()),
        }
    );
    assert_eq!(working.calls().len(), 1);
}

#[test]
fn a_launch_with_no_worker_fails_at_once() {
    let open = OpenRecorder::working();
    let not_running = Some(Reply::Launched {
        shows: a_launch().target,
        result: Err("Witty's link worker is not running".into()),
    });
    let mut off = LinkWorker::off();
    off.send(launch_job(&open));
    assert_eq!(off.try_recv(), not_running);
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut gives_back = giving_back(&calls);
    gives_back.send(launch_job(&open));
    assert_eq!(gives_back.try_recv(), not_running);
    assert!(open.calls().is_empty(), "the port is never called");
}

#[test]
fn the_thread_runs_a_launch_off_the_callers_thread() {
    let open = OpenRecorder::working();
    let (woke_tx, woke) = unbounded();
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        Arc::new(witty_platform::NoMountTable),
        false,
        move || {
            let _ = woke_tx.send(());
        },
    );
    worker.send(launch_job(&open));
    woke.recv_timeout(Duration::from_secs(10))
        .expect("the worker woke the window");
    assert_eq!(
        worker.try_recv(),
        Some(Reply::Launched {
            shows: a_launch().target,
            result: Ok(()),
        })
    );
    let calls = open.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].0.as_deref(),
        Some("witty-launch"),
        "the launch ran on the worker's `witty-launch` thread"
    );
}
