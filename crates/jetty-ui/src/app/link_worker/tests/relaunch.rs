//! The link worker's relaunch jobs: through the upgrade port, with no worker, and on the launch thread.

use super::*;

/// An upgrade port whose relaunch fails, recording each relaunch and the name of the thread it ran on.
#[derive(Clone, Default)]
pub(super) struct RelaunchRecorder(Calls<Relaunch>);

impl RelaunchRecorder {
    pub(super) fn calls(&self) -> Vec<(Option<String>, Relaunch)> {
        self.0.lock().expect("relaunch calls lock").clone()
    }
}

impl crate::upgrade::UpgradePort for RelaunchRecorder {
    fn servers(&self) -> Vec<crate::upgrade::ServerSeen> {
        Vec::new()
    }

    fn take_over(&self) -> crate::upgrade::TakeOver {
        crate::upgrade::TakeOver::Failed("not in this test".into())
    }

    fn held_terminals(&self, _pid: u32) -> Vec<String> {
        Vec::new()
    }

    fn relaunch(&self, relaunch: Relaunch) -> io::Error {
        self.0
            .lock()
            .expect("relaunch calls lock")
            .push((std::thread::current().name().map(str::to_owned), relaunch));
        io::Error::other("no exec in a test")
    }
}

pub(super) fn a_relaunch() -> Relaunch {
    Relaunch {
        exe: "/opt/jetty-new/jetty".into(),
        args: vec!["--overview".into()],
        activation_token: None,
        carried: crate::upgrade::CarriedText::default(),
    }
}

pub(super) fn relaunch_job(port: &RelaunchRecorder, ticket: &RelaunchTicket) -> Job {
    Job::Relaunch {
        port: UpgradeHandle(Arc::new(port.clone())),
        relaunch: Box::new(a_relaunch()),
        ticket: ticket.clone(),
    }
}

/// The worker's answer to the relaunch of `ticket` that failed with `error`.
pub(super) fn relaunch_failed(ticket: &RelaunchTicket, error: &str) -> Reply {
    Reply::RelaunchFailed {
        ticket: ticket.clone(),
        error: error.into(),
    }
}

#[test]
fn a_relaunch_runs_through_the_port_and_answers_its_failure() {
    let port = RelaunchRecorder::default();
    let ticket = RelaunchTicket::default();
    let mut core = WorkerCore::new(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
    );
    assert_eq!(
        core.run(relaunch_job(&port, &ticket), Instant::now()),
        relaunch_failed(&ticket, "no exec in a test")
    );
    let relaunched: Vec<_> = port.calls().into_iter().map(|(_, r)| r).collect();
    assert_eq!(relaunched, [a_relaunch()]);
}

#[test]
fn a_relaunch_the_window_gave_up_on_never_reaches_the_port() {
    let port = RelaunchRecorder::default();
    let ticket = RelaunchTicket::default();
    let mut core = WorkerCore::new(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        false,
    );
    ticket.cancel();
    assert_eq!(
        core.run(relaunch_job(&port, &ticket), Instant::now()),
        relaunch_failed(&ticket, "the window gave up on it")
    );
    assert!(port.calls().is_empty(), "no `exec`");
}

#[test]
fn a_relaunch_with_no_worker_fails_at_once() {
    let port = RelaunchRecorder::default();
    let ticket = RelaunchTicket::default();
    let mut off = LinkWorker::off();
    off.send(relaunch_job(&port, &ticket));
    assert_eq!(
        off.try_recv(),
        Some(relaunch_failed(
            &ticket,
            "Jetty's link worker is not running"
        ))
    );
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut gives_back = giving_back(&calls);
    gives_back.send(relaunch_job(&port, &ticket));
    assert_eq!(
        gives_back.try_recv(),
        Some(relaunch_failed(
            &ticket,
            "Jetty's link worker is not running"
        ))
    );
    assert!(port.calls().is_empty(), "the port is never called");
}

#[test]
fn the_thread_runs_a_relaunch_off_the_callers_thread() {
    let port = RelaunchRecorder::default();
    let (woke_tx, woke) = unbounded();
    let mut worker = LinkWorker::spawn(
        FakeFiles::with(&[]),
        Arc::new(FakeDesktop::default()),
        Arc::new(jetty_platform::NoMountTable),
        false,
        move || {
            let _ = woke_tx.send(());
        },
    );
    let ticket = RelaunchTicket::default();
    worker.send(relaunch_job(&port, &ticket));
    woke.recv_timeout(Duration::from_secs(10))
        .expect("the worker woke the window");
    assert_eq!(
        worker.try_recv(),
        Some(relaunch_failed(&ticket, "no exec in a test"))
    );
    let calls = port.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].0.as_deref(),
        Some("jetty-launch"),
        "the relaunch ran on the worker's `jetty-launch` thread"
    );
}
