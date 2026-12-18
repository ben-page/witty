//! Two link lanes share a guard. Manual retries must obey its active limit and all live refusals.

use super::test_support::{TIMEOUT, WAIT, guard_over, stuck_canonical};
use super::*;

#[test]
fn a_running_probe_reserves_the_last_slot_and_returns_it_even_on_panic() {
    let guard = guard_over(&["/"]).with_max_active(1);
    let mut first = Prober::with_guard(WAIT, guard.clone());
    let mut other = Prober::with_guard(TIMEOUT, guard.retry_slow());
    let (start, started) = bounded(1);
    let (gate, held) = bounded::<()>(0);
    let handle = thread::spawn(move || {
        first.run("/a", move || {
            start.send(()).unwrap();
            let _ = held.recv_timeout(WAIT);
        })
    });
    started.recv_timeout(WAIT).unwrap();
    let result = other.run("/b", || ());
    drop(gate);
    handle.join().unwrap().unwrap();
    assert!(matches!(result, Err(ProbeError::Full(1))), "{result:?}");
    assert!(matches!(
        other.run("/b", || panic!("fixture")),
        Err(ProbeError::Panicked(_))
    ));
    other.run("/b", || ()).unwrap();
}

#[test]
fn a_click_bypasses_only_cooling_including_at_symlink_steps() {
    let guard = guard_over(&["/", "/m"]).with_max_active(2);
    let mut hover = Prober::with_guard(TIMEOUT, guard.clone());
    let mut click = Prober::with_guard(TIMEOUT, guard.retry_slow());
    let gate = stuck_canonical(&mut hover, "/m/slow");
    assert!(matches!(
        click.run("/m/slow", || ()),
        Err(ProbeError::Blocked(_))
    ));
    assert!(matches!(
        click.run_walk("/alias", |w| w.step("/m/other")),
        Err(ProbeError::MountBlocked(_))
    ));
    drop(gate);
    assert!(hover.settle(WAIT));
    assert!(matches!(
        hover.run("/m/slow/new", || ()),
        Err(ProbeError::Cooling(_))
    ));
    click.run_walk("/alias", |w| w.step("/m/slow/new")).unwrap();
    assert!(
        matches!(
            hover.run("/m/slow/other", || ()),
            Err(ProbeError::Cooling(_))
        ),
        "the manual retry must not clear the hover cooldown on the parent"
    );
    let gate = stuck_canonical(&mut hover, "/m/b");
    drop(gate);
    assert!(hover.settle(WAIT));
    click.run_canonical("/m/b", || ()).unwrap();
}

#[test]
fn an_expired_click_runs_no_probe_and_its_mount_read_gets_no_new_budget() {
    let guard = guard_over(&["/"]).with_max_active(2);
    let mut click = Prober::with_guard(WAIT, guard.retry_slow());
    let expired = Instant::now();
    assert!(matches!(
        click.run_walk_until("/a", expired, |_| Ok(())),
        Err(ProbeError::TimedOut(_))
    ));
    let gate = click.stall_under("/a");
    let table = click.stall_under(MOUNT_TABLE_KEY);
    let result = click.run_canonical_until("/a", Instant::now() + TIMEOUT, || ());
    assert!(matches!(result, Err(ProbeError::TimedOut(_))));
    assert_eq!(
        click.stuck(),
        1,
        "the expired call must not start a table read"
    );
    drop((gate, table));
    assert!(click.settle(WAIT));
}
