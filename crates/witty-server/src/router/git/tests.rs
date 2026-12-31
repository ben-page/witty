//! Shutdown is bounded even while a filesystem call ignores cancellation.

use super::*;
use crate::router::test_support::LIVENESS;
use crossbeam_channel::{Receiver, bounded, unbounded};
use witty_core::git::Data;
use witty_protocol::WirePath;

struct Probe {
    entered: Sender<()>,
    exited: Sender<()>,
    stall: Option<Receiver<()>>,
}
impl Reader for Probe {
    fn read(
        &self,
        _: &str,
        _: Option<&Identity>,
        _: &Query,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Identity, Data), Failure> {
        self.entered.send(()).expect("started");
        if let Some(gate) = &self.stall {
            let _ = gate.recv_timeout(LIVENESS);
        }
        let deadline = Instant::now() + LIVENESS;
        while !cancelled() {
            assert!(Instant::now() < deadline, "read never cancelled");
            std::thread::sleep(Duration::from_millis(1));
        }
        // The child needs time to be reaped after seeing the cancellation.
        std::thread::sleep(Duration::from_millis(20));
        self.exited.send(()).expect("finished");
        Err(Failure::Cancelled)
    }
}

const LIMIT: Duration = Duration::from_secs(90);

fn started(stall: Option<Receiver<()>>) -> (Reads, Receiver<()>, Instant) {
    let (entered, began) = bounded(1);
    let (exited, finished) = bounded(1);
    let fake: Arc<dyn Reader> = Arc::new(Probe {
        entered,
        exited,
        stall,
    });
    let (tx, _) = unbounded();
    let mut reads = Reads::new(Some(&fake), &tx, LIMIT).expect("workers");
    let tag = Tag {
        window: WindowId::from(1),
        workspace: WorkspaceId::from(2),
        tab: TabId::from(3),
        request: 1,
    };
    let now = Instant::now();
    reads
        .submit(
            tag,
            "/repo",
            0,
            GitQuery::Approve(WirePath::new("/repo").expect("path")),
            now,
        )
        .expect("accepted");
    began.recv_timeout(LIVENESS).expect("entered");
    (reads, finished, now)
}

#[test]
fn a_read_is_given_the_configured_time() {
    let (mut reads, _finished, now) = started(None);
    assert_eq!(reads.deadline(), Some(now + LIMIT));
    reads.shutdown();
}

#[test]
fn shutdown_lets_a_cancelled_read_reap_its_child() {
    let (mut reads, finished, _) = started(None);
    reads.shutdown();
    finished.try_recv().expect("child reaped before exit");
}

#[test]
fn shutdown_releases_the_server_even_when_a_worker_is_stuck() {
    let (release, gate) = bounded(1);
    let (mut reads, finished, _) = started(Some(gate));
    let (stopped, done) = bounded(1);
    let thread = std::thread::spawn(move || {
        reads.shutdown();
        stopped.send(()).expect("ack");
    });
    done.recv_timeout(LIVENESS / 2).expect("bounded wait");
    assert!(finished.try_recv().is_err());
    release.send(()).expect("release");
    finished
        .recv_timeout(LIVENESS)
        .expect("worker saw cancellation");
    thread.join().expect("joined");
}

#[test]
fn hidden_snapshot_expires_after_three_minutes_away() {
    const GRACE_MS: u64 = 180_000;
    use crate::router::test_support::{RouterHarness, config};
    use witty_protocol::{AttachTo, ClientMsg, GitOpen};
    let at = RouterHarness::at;
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    let window = WindowId::from(1);
    let ws = h.r.connections.workspace_of(window).expect("workspace");
    let terminal = h.r.model.workspace(ws).expect("workspace").tabs[0].id;
    h.from(
        1,
        ClientMsg::OpenGit {
            workspace: ws.into(),
            target: GitOpen::Folder(WirePath::new("/repo").expect("folder")),
            another: false,
        },
        at(0),
    );
    let tab = h.r.model.workspace(ws).expect("workspace").tabs[1].id;
    let w = h.r.git.windows.entry(window).or_default();
    w.workspace = Some(ws);
    w.rows = Some(Box::new(Rows::new(
        tab,
        7,
        witty_core::git::Snapshot::default(),
    )));
    let select = |id: TabId| ClientMsg::SelectTab { tab: id.into() };
    h.from(1, select(terminal), at(100));
    assert!(h.r.git.windows[&window].rows.is_none());
    h.tick(at(60_000));
    h.from(1, select(tab), at(100 + GRACE_MS - 1));
    assert_eq!(
        h.r.git.windows[&window].rows.as_ref().map(|r| r.generation),
        Some(7)
    );
    assert_eq!(h.r.git.deadline(), None);
    let hidden_again = 100 + GRACE_MS;
    let expiry = hidden_again + GRACE_MS;
    h.from(1, select(terminal), at(hidden_again));
    assert_eq!(h.r.git.deadline(), Some(at(expiry).at));
    h.tick(at(expiry));
    assert!(h.sent(1).contains(&witty_protocol::ServerMsg::GitExpired {
        workspace: ws.into(),
        tab: tab.into(),
        generation: 7,
    }));
    assert_eq!(h.r.git.deadline(), None);
    h.from(1, select(tab), at(expiry + 1));
    assert!(h.r.git.windows[&window].rows.is_none());
}

#[test]
fn switching_between_git_tabs_swaps_rows_and_keeps_only_one_hidden_tab() {
    let now = Instant::now();
    let rows = |id: u64| {
        Box::new(Rows::new(
            TabId::from(id),
            id,
            witty_core::git::Snapshot::default(),
        ))
    };
    let mut window = Window {
        rows: Some(rows(1)),
        ..Window::default()
    };
    assert!(window.switch_rows(Some(TabId::from(2)), now).is_none());
    window.rows = Some(rows(2));
    assert!(window.switch_rows(Some(TabId::from(1)), now).is_none());
    assert_eq!(window.rows.as_ref().expect("first").generation, 1);
    let discarded = window
        .switch_rows(Some(TabId::from(3)), now)
        .expect("eviction");
    assert_eq!(discarded.generation, 2);
    assert!(window.rows.is_none());
    assert!(
        window
            .switch_rows(Some(TabId::from(1)), now + TAB_GRACE)
            .is_some()
    );
    assert!(
        window.rows.is_none(),
        "the return itself can be the first turn at expiry"
    );
}
