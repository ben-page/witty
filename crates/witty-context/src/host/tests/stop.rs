use super::support::{Rig, Setup, WAIT, logged, term};
use crate::host::handle::Finished;
use crate::host::{ContextHost, HostConfig};
use crate::test_support::given;
use crossbeam_channel::{RecvTimeoutError, TryRecvError, unbounded};
use std::thread;
use std::time::{Duration, Instant};
use witty_core::ContextKey;

#[test]
fn drop_joins_the_thread() {
    let rig = Setup {
        folders: vec!["a"],
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/a"));
    rig.answer();
    let Rig { host, alive, .. } = rig;
    assert_eq!(alive.try_recv(), Err(TryRecvError::Empty));
    drop(host);
    // Joined: the provider was dropped before `drop` returned.
    assert_eq!(alive.try_recv(), Err(TryRecvError::Disconnected));
}

fn short_stop() -> HostConfig {
    HostConfig::default().with_stop_wait(Duration::from_millis(100))
}

#[test]
fn drop_returns_when_a_provider_never_returns() {
    let mut rig = Setup {
        folders: vec!["a"],
        gated: true,
        cfg: Some(short_stop()),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/a"));
    rig.call(); // the resolve, held at the gate
    let gate = rig.gate.take().unwrap();
    let Rig { host, alive, .. } = rig;
    let (done_tx, done) = unbounded();
    thread::spawn(move || {
        drop(host);
        let _ = done_tx.send(());
    });
    done.recv_timeout(WAIT)
        .expect("drop returns although the provider is stuck");
    assert_eq!(alive.try_recv(), Err(TryRecvError::Empty));
    drop(gate); // the stuck resolve finishes; the detached thread ends
    assert_eq!(
        alive.recv_timeout(WAIT),
        Err(RecvTimeoutError::Disconnected)
    );
}

#[test]
fn drop_joins_a_resolve_that_finishes_inside_the_wait() {
    let mut rig = Setup {
        folders: vec!["a"],
        gated: true,
        cfg: Some(HostConfig::default().with_stop_wait(WAIT)),
        ..Setup::default()
    }
    .start();
    rig.host
        .locate(ContextKey::Terminal(term(1)), given("/f/a"));
    rig.call();
    let gate = rig.gate.take().unwrap();
    let Rig { host, alive, .. } = rig;
    let opener = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        drop(gate);
    });
    drop(host);
    // Joined, not detached: the provider is already gone.
    assert_eq!(alive.try_recv(), Err(TryRecvError::Disconnected));
    opener.join().unwrap();
}

#[test]
fn drop_returns_at_once_when_the_thread_died_of_a_panic() {
    // Covers only `ContextHost::drop` on a thread that ended by a panic. The real thread catches its panics
    // (`run_guarded`) and returns normally, so this does not exercise the spawner's unwind path.
    let logs = logged(|| {
        let (tx, _rx) = unbounded();
        let (finished_tx, finished) = crossbeam_channel::bounded::<()>(0);
        let handle = thread::spawn(move || {
            let _finished = Finished(finished_tx);
            panic!("the thread dies");
        });
        assert_eq!(
            finished.recv_timeout(WAIT),
            Err(RecvTimeoutError::Disconnected)
        );
        let host = ContextHost {
            tx,
            thread: Some((handle, finished)),
            stop_wait: WAIT,
        };
        let started = Instant::now();
        drop(host);
        assert!(
            started.elapsed() < WAIT / 2,
            "drop waited out the stop time: {:?}",
            started.elapsed()
        );
    });
    assert!(logs.contains("the thread dies"), "the log: {logs}");
}

#[test]
fn drop_of_a_host_whose_thread_never_started_returns() {
    let (tx, _rx) = unbounded();
    drop(ContextHost {
        tx,
        thread: None,
        stop_wait: Duration::from_millis(100),
    });
}
