//! Tests for `even` and the `compare` orchestration.

use std::rc::Rc;

use rand::SeedableRng;
use rand::rngs::StdRng;

use super::test_support::{Rig, ms, options};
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
