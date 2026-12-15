//! Tests for `even` and the `compare` orchestration.

use std::rc::Rc;

use rand::SeedableRng;
use rand::rngs::StdRng;

use super::test_support::{EvictingSource, Rig, ms, options};
use super::*;
use crate::probe::fakes::FakeClock;

#[test]
fn even_rounds_odd_counts_up() {
    assert_eq!(even(0), 0);
    assert_eq!(even(1), 2);
    assert_eq!(even(2), 2);
    assert_eq!(even(199), 200);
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
        gate::evaluate(
            gate::Measured {
                samples: &report.samples_a,
                evicted: report.evicted_a
            },
            gate::Measured {
                samples: &report.samples_b,
                evicted: report.evicted_b
            },
            60.0
        )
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

#[test]
fn compare_gate_fails_when_a_side_drops_frames() {
    // The `EvictingSource` setup of `only_evictions_while_sampling_are_reported`:
    // every frame read while sampling counts as an eviction, so a side's
    // evictions follow how many frames its block reads.
    let mut rig = Rig::new();
    let (a, b) = (rig.target("a", ms(10)), rig.target("b", ms(10)));
    let evicted = Rc::new(std::cell::Cell::new(0));
    let sampling = Rc::new(std::cell::Cell::new(false));
    let mut source = EvictingSource {
        inner: rig.source,
        evicted: Rc::clone(&evicted),
        sampling: Rc::clone(&sampling),
        during_sampling: Rc::new(std::cell::Cell::new(0)),
    };
    let report = compare(
        &mut source,
        &mut rig.keyboard,
        &FakeClock::default(),
        (&a, &b),
        &options(20),
        &CompareOptions {
            blocks: 1,
            refresh_hz: 60.0,
        },
        &mut StdRng::seed_from_u64(1),
        &mut |p| match p {
            // Only B's sampling counts its frames as evictions.
            Progress::Calibrated { label, .. } => sampling.set(label == "b"),
            Progress::Sampled { .. } => sampling.set(false),
            _ => {}
        },
    )
    .unwrap();
    assert_eq!(report.evicted_a, 0);
    assert!(report.evicted_b > 0);
    // The fake screen's latencies are constant, so spread failures come too;
    // only the dropped-frames failures are of interest.
    let dropped: Vec<_> = report
        .gate
        .failures
        .iter()
        .filter(|f| matches!(f, gate::GateFailure::FramesDropped { .. }))
        .collect();
    assert_eq!(
        dropped,
        [&gate::GateFailure::FramesDropped {
            side: gate::Side::B,
            evicted: report.evicted_b,
            total: 20,
        }]
    );
}
