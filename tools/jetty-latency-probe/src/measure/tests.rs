//! Tests for `even` and the orchestration in `run` and `compare`.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use rand::SeedableRng;
use rand::rngs::StdRng;

use super::test_support::{EvictingSource, Rig, SPOT, ms, options, parse_sample_line};
use super::*;
use crate::frame::Region;
use crate::probe::fakes::FakeClock;
use crate::probe::{Key, ProbeError};

#[test]
fn only_evictions_while_sampling_are_reported() {
    let mut rig = Rig::new();
    let (a, b) = (rig.target("a", ms(10)), rig.target("b", ms(20)));
    let evicted = Rc::new(std::cell::Cell::new(0));
    let sampling = Rc::new(std::cell::Cell::new(false));
    let during = Rc::new(std::cell::Cell::new(0));
    let mut source = EvictingSource {
        inner: rig.source,
        evicted: Rc::clone(&evicted),
        sampling: Rc::clone(&sampling),
        during_sampling: Rc::clone(&during),
    };
    let report = compare(
        &mut source,
        &mut rig.keyboard,
        &FakeClock::default(),
        (&a, &b),
        &options(4),
        &CompareOptions {
            blocks: 1,
            refresh_hz: 60.0,
        },
        &mut StdRng::seed_from_u64(1),
        &mut |p| match p {
            // Drops while launching and settling, and right before sampling.
            Progress::Launching { .. } => evicted.set(evicted.get() + 100),
            Progress::Calibrated { .. } => {
                evicted.set(evicted.get() + 1000);
                sampling.set(true);
            }
            // Drops at teardown.
            Progress::Sampled { .. } => {
                sampling.set(false);
                evicted.set(evicted.get() + 10_000);
            }
            Progress::Recalibrating { .. } | Progress::NotSaved { .. } => {}
        },
    )
    .unwrap();
    let total = during.get();
    assert!(total > 0, "sampling never read a frame");
    // `Calibrated` is reported before sampling begins and `Sampled` after
    // it ends, so their bumps and the launch bumps are outside the delta.
    assert_eq!(report.evicted_a + report.evicted_b, total);
    assert!(report.evicted_a > 0 && report.evicted_b > 0);
    assert!(report.evicted_a < 100 && report.evicted_b < 100);
}

#[test]
fn samples_are_logged_in_the_monotonic_clock() {
    // The state `only_evictions_while_sampling_are_reported` builds: A and
    // B, one block each, on the fake screen and keyboard.
    let mut rig = Rig::new();
    let (a, b) = (rig.target("a", ms(10)), rig.target("b", ms(20)));
    let start = jetty_platform::monotonic_ns();
    let report = compare(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        (&a, &b),
        &options(4),
        &CompareOptions {
            blocks: 1,
            refresh_hz: 60.0,
        },
        &mut StdRng::seed_from_u64(1),
        &mut |_| {},
    )
    .unwrap();
    let end = jetty_platform::monotonic_ns();
    let recorded = rig.recorded.borrow();
    assert_eq!(recorded.len(), 2, "one record per block: {recorded:?}");
    for (lines, samples) in recorded.iter().zip([&report.samples_a, &report.samples_b]) {
        assert_eq!(lines.len(), samples.len(), "one line per sample");
        for (line, sample) in lines.iter().zip(samples) {
            let (injected, seen) = parse_sample_line(&line.to_string());
            // The key was written during the run, on the trace's clock.
            assert!(
                start <= injected && injected <= end,
                "{start} {injected} {end}"
            );
            let logged = Duration::from_nanos(seen - injected);
            let latency = sample.unwrap();
            assert!(
                logged.abs_diff(latency) <= Duration::from_micros(100),
                "{logged:?} vs {latency:?}"
            );
        }
    }
}

#[test]
fn a_timed_out_sample_is_logged_without_a_seen_time() {
    let line = SampleTimes {
        injected: 7,
        seen: None,
    };
    assert_eq!(line.to_string(), "injected=7 seen=none");
}

#[test]
fn even_rounds_odd_counts_up() {
    assert_eq!(even(0), 0);
    assert_eq!(even(1), 2);
    assert_eq!(even(2), 2);
    assert_eq!(even(199), 200);
}

#[test]
fn run_calibrates_samples_and_drops_target() {
    let mut rig = Rig::new();
    let target = rig.target("a", ms(12));
    let result = run(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        &target,
        &options(5),
        &mut StdRng::seed_from_u64(1),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(result.region, SPOT);
    // Rounded up to even, so sampling ends on Backspace.
    assert_eq!(result.samples, vec![ms(12); 6]);
    let keys = rig.keys();
    assert_eq!(keys.len(), 6 + 6);
    assert_eq!(keys.last(), Some(&Key::Backspace));
    assert_eq!(*rig.log.borrow(), ["launch a", "drop a"]);
}

#[test]
fn failed_calibration_types_nothing_more() {
    let mut rig = Rig::new();
    let target = rig.target("a", None);
    let err = run(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        &target,
        &options(4),
        &mut StdRng::seed_from_u64(1),
        &mut |_| {},
    )
    .unwrap_err();
    assert!(matches!(
        err,
        MeasureError::Probe {
            source: ProbeError::NothingChanged,
            ..
        }
    ));
    assert_eq!(rig.keys(), [Key::Dot]);
    assert_eq!(*rig.log.borrow(), ["launch a", "drop a"]);
}

#[test]
fn dead_target_is_never_typed_into() {
    let mut rig = Rig::new();
    let mut target = rig.target("a", ms(12));
    target.alive_checks = Some(0);
    let err = run(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        &target,
        &options(4),
        &mut StdRng::seed_from_u64(1),
        &mut |_| {},
    )
    .unwrap_err();
    assert!(matches!(err, MeasureError::TargetExited { .. }), "{err:?}");
    assert_eq!(rig.keys(), []);
    assert_eq!(*rig.log.borrow(), ["launch a", "drop a"]);
}

#[test]
fn target_exiting_mid_sampling_stops_typing() {
    // Alive for the checks before calibrating and before sampling, then
    // for 3 samples; the 4th check finds it gone (say Ctrl-C in its
    // window), so no 4th sample key is typed.
    let mut rig = Rig::new();
    let mut target = rig.target("a", ms(12));
    target.alive_checks = Some(2 + 3);
    let err = run(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        &target,
        &options(10),
        &mut StdRng::seed_from_u64(1),
        &mut |_| {},
    )
    .unwrap_err();
    match err {
        MeasureError::TargetExited { label, source } => {
            assert_eq!(label, "a");
            assert_eq!(source.to_string(), "gone exited early (exit status: 0)");
        }
        other => panic!("expected TargetExited, got {other:?}"),
    }
    assert_eq!(rig.keys().len(), 6 + 3);
    assert_eq!(*rig.log.borrow(), ["launch a", "drop a"]);
}

const FAR: Region = Region {
    x: 80,
    y: 40,
    w: 2,
    h: 3,
};

#[test]
fn calibration_is_retried_after_an_unstable_region() {
    // Pair 0 changes FAR, every later pair SPOT: attempt 1 (pairs 0-2)
    // disagrees, attempt 2 (pairs 3-5) finds SPOT.
    let mut rig = Rig::new();
    let mut spots = vec![SPOT; 50];
    spots[0] = FAR;
    rig.screen.borrow_mut().spots = spots;
    let target = rig.target("a", ms(12));
    let mut retries = Vec::new();
    let result = run(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        &target,
        &options(4),
        &mut StdRng::seed_from_u64(1),
        &mut |p| {
            if let Progress::Recalibrating {
                label,
                attempt,
                of,
                cause,
            } = p
            {
                retries.push(format!("{label} {attempt}/{of}: {cause}"));
            }
        },
    )
    .unwrap();
    assert_eq!(result.region, SPOT);
    assert_eq!(result.samples, vec![ms(12); 4]);
    assert_eq!(retries.len(), 1, "{retries:?}");
    assert!(retries[0].starts_with("a 2/3: "), "{retries:?}");
    assert!(retries[0].contains("don't overlap"), "{retries:?}");
    assert_eq!(rig.keys().len(), 6 + 6 + 4);
    assert_eq!(*rig.log.borrow(), ["launch a", "drop a"]);
}

#[test]
fn calibration_gives_up_after_three_attempts() {
    let mut rig = Rig::new();
    rig.screen.borrow_mut().spots = vec![SPOT, FAR];
    let target = rig.target("a", ms(12));
    let mut retries = 0;
    let err = run(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        &target,
        &options(4),
        &mut StdRng::seed_from_u64(1),
        &mut |p| {
            if matches!(p, Progress::Recalibrating { .. }) {
                retries += 1;
            }
        },
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            MeasureError::Probe {
                source: ProbeError::RoundsDisagree(_),
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(retries, 2);
    // Three attempts of three `.`/Backspace rounds, and no sampling.
    assert_eq!(rig.keys().len(), 3 * 6);
    assert_eq!(*rig.log.borrow(), ["launch a", "drop a"]);
}

#[test]
fn calibration_is_not_retried_after_the_target_exits() {
    // Alive for attempt 1 only: attempt 2 must not start.
    let mut rig = Rig::new();
    rig.screen.borrow_mut().spots = vec![SPOT, FAR];
    let mut target = rig.target("a", ms(12));
    target.alive_checks = Some(1);
    let err = run(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        &target,
        &options(4),
        &mut StdRng::seed_from_u64(1),
        &mut |_| {},
    )
    .unwrap_err();
    assert!(matches!(err, MeasureError::TargetExited { .. }), "{err:?}");
    assert_eq!(rig.keys().len(), 6);
}

#[test]
fn cancel_before_launch_starts_nothing() {
    let mut rig = Rig::new();
    let target = rig.target("a", ms(12));
    let mut opts = options(4);
    opts.probe.cancel = Some(Arc::new(AtomicBool::new(true)));
    let err = compare(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        (&target, &target),
        &opts,
        &CompareOptions {
            blocks: 2,
            refresh_hz: 60.0,
        },
        &mut StdRng::seed_from_u64(1),
        &mut |_| {},
    )
    .unwrap_err();
    assert!(err.is_cancelled());
    assert_eq!(*rig.log.borrow(), [] as [&str; 0]);
    assert_eq!(rig.keys(), []);
}

#[test]
fn compare_alternates_fresh_targets_per_block() {
    let mut rig = Rig::new();
    let (a, b) = (rig.target("a", ms(10)), rig.target("b", ms(20)));
    let mut launched = Vec::new();
    let report = compare(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        (&a, &b),
        &options(3),
        &CompareOptions {
            blocks: 2,
            refresh_hz: 60.0,
        },
        &mut StdRng::seed_from_u64(1),
        &mut |p| {
            if let Progress::Launching { label, block, of } = p {
                launched.push(format!("{label} {block}/{of}"));
            }
        },
    )
    .unwrap();
    assert_eq!(
        *rig.log.borrow(),
        [
            "launch a", "drop a", "launch b", "drop b", "launch a", "drop a", "launch b", "drop b"
        ]
    );
    assert_eq!(launched, ["a 1/4", "b 2/4", "a 3/4", "b 4/4"]);
    assert_eq!(report.samples_a, vec![ms(10); 8]);
    assert_eq!(report.samples_b, vec![ms(20); 8]);
    assert!((report.a.p50_ms - 10.0).abs() < 1e-9);
    assert!((report.b.p50_ms - 20.0).abs() < 1e-9);
    assert_eq!(
        report.gate,
        gate::evaluate(&report.samples_a, &report.samples_b, 60.0)
    );
    assert!((report.gate.delta_p50_ms - 10.0).abs() < 1e-9);
}

#[test]
fn compare_gate_fails_when_b_is_a_frame_slower() {
    let mut rig = Rig::new();
    let (a, b) = (rig.target("a", ms(10)), rig.target("b", ms(30)));
    let report = compare(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        (&a, &b),
        &options(2),
        &CompareOptions {
            blocks: 1,
            refresh_hz: 60.0,
        },
        &mut StdRng::seed_from_u64(1),
        &mut |_| {},
    )
    .unwrap();
    assert!((report.gate.delta_p50_ms - 20.0).abs() < 1e-9);
    assert!(
        report
            .gate
            .failures
            .iter()
            .any(|f| matches!(f, gate::GateFailure::Slower { .. })),
        "{:?}",
        report.gate.failures
    );
}

#[test]
fn compare_gate_fails_when_b_misses_a_third_of_its_keys() {
    // B is as fast as A when it responds, but every 3rd key never shows.
    let mut rig = Rig::new();
    let (a, b) = (rig.target("a", ms(12)), rig.target("b", ms(12)));
    let screen = Rc::clone(&rig.screen);
    let report = compare(
        &mut rig.source,
        &mut rig.keyboard,
        &FakeClock::default(),
        (&a, &b),
        &options(30),
        &CompareOptions {
            blocks: 1,
            refresh_hz: 60.0,
        },
        &mut StdRng::seed_from_u64(1),
        &mut |p| {
            if let Progress::Calibrated { label, .. } = p {
                screen.borrow_mut().drop_every = (label == "b").then_some(3);
            }
        },
    )
    .unwrap();
    assert_eq!(report.b.timeouts, 10);
    assert!(
        report
            .gate
            .failures
            .contains(&gate::GateFailure::TooManyTimeouts {
                side: gate::Side::B,
                timeouts: 10,
                total: 30,
            }),
        "{:?}",
        report.gate.failures
    );
}
