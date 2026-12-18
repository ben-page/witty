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

fn started(stall: Option<Receiver<()>>) -> (Reads, Receiver<()>) {
    let (entered, began) = bounded(1);
    let (exited, finished) = bounded(1);
    let fake: Arc<dyn Reader> = Arc::new(Probe {
        entered,
        exited,
        stall,
    });
    let (tx, _) = unbounded();
    let mut reads = Reads::new(Some(&fake), &tx).expect("workers");
    let tag = Tag {
        window: WindowId::from(1),
        workspace: WorkspaceId::from(2),
        tab: TabId::from(3),
        request: 1,
    };
    reads
        .submit(
            tag,
            "/repo",
            0,
            GitQuery::Approve(WirePath::new("/repo").expect("path")),
            Instant::now(),
        )
        .expect("accepted");
    began.recv_timeout(LIVENESS).expect("entered");
    (reads, finished)
}

#[test]
fn shutdown_lets_a_cancelled_read_reap_its_child() {
    let (mut reads, finished) = started(None);
    reads.shutdown();
    finished.try_recv().expect("child reaped before exit");
}

#[test]
fn shutdown_releases_the_server_even_when_a_worker_is_stuck() {
    let (release, gate) = bounded(1);
    let (mut reads, finished) = started(Some(gate));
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
