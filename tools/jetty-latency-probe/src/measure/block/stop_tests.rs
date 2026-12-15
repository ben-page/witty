//! Tests for a block that stops before its samples are all taken: a target
//! that stops answering, and a cancel in the middle of sampling.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::measure::test_support::{Rig, ms, options};
use crate::measure::{MeasureError, Progress, run};
use crate::probe::ProbeError;
use crate::probe::fakes::FakeClock;

#[test]
fn an_unresponsive_target_keeps_its_partial_block() {
    let mut rig = Rig::new();
    let target = rig.target("t", ms(5));
    // 6 calibration taps, then 4 answered samples (taps 6..10), then taps
    // 10..15 show nothing: 5 timeouts in a row, the default limit.
    rig.screen.borrow_mut().dead_after = Some(10);
    let mut sampled = Vec::new();
    let err = run(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        &target,
        &options(20),
        &mut StdRng::seed_from_u64(1),
        &mut |p| {
            if let Progress::Sampled { samples, .. } = p {
                sampled.push(samples.len());
            }
        },
    )
    .unwrap_err();
    let MeasureError::Probe {
        source: ProbeError::TargetUnresponsive { timeouts, samples },
        ..
    } = err
    else {
        panic!("expected TargetUnresponsive, got {err:?}");
    };
    assert_eq!(timeouts, 5);
    assert_eq!(samples.len(), 9);
    assert_eq!(samples.iter().filter(|s| s.seen.is_some()).count(), 4);
    assert_eq!(samples.iter().filter(|s| s.seen.is_none()).count(), 5);
    let recorded = rig.recorded.borrow();
    assert_eq!(recorded.len(), 1, "one block recorded: {recorded:?}");
    assert_eq!(recorded[0].len(), 9);
    assert_eq!(sampled, [9]);
    assert_eq!(rig.keys().len(), 15);
    assert_eq!(rig.log.borrow().last().map(String::as_str), Some("drop t"));
}

#[test]
fn a_cancel_mid_block_stops_typing_and_the_target() {
    let mut rig = Rig::new();
    let target = rig.target("t", ms(5));
    let flag = Arc::new(AtomicBool::new(false));
    rig.screen.borrow_mut().cancel_at_tap = Some((8, Arc::clone(&flag)));
    let mut opts = options(20);
    opts.probe.cancel = Some(flag);
    let err = run(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        &target,
        &opts,
        &mut StdRng::seed_from_u64(1),
        &mut |_| {},
    )
    .unwrap_err();
    assert!(matches!(err, MeasureError::Cancelled), "{err:?}");
    assert_eq!(rig.keys().len(), 9);
    assert_eq!(*rig.log.borrow(), ["launch t", "drop t"]);
    assert!(rig.recorded.borrow().is_empty());
}
