use super::*;

/// One sample per value, in milliseconds; `None` is a timeout.
fn samples(values: &[Option<u64>]) -> Vec<Option<Duration>> {
    values
        .iter()
        .map(|v| v.map(Duration::from_millis))
        .collect()
}

/// `samples` with no dropped frames.
fn m(samples: &[Option<Duration>]) -> Measured<'_> {
    Measured {
        samples,
        evicted: 0,
    }
}

/// `n` plausible samples at 60 Hz: 10..=19 ms repeating (spread 9 ms,
/// over half a frame), shifted by `offset` ms.
fn plausible(n: usize, offset: u64) -> Vec<Option<Duration>> {
    (0..n as u64)
        .map(|i| Some(Duration::from_millis(10 + offset + i % 10)))
        .collect()
}

#[test]
fn plausible_targets_within_a_frame_pass() {
    let gate = evaluate(m(&plausible(100, 0)), m(&plausible(100, 10)), 60.0);
    assert_eq!(gate.failures, []);
    assert!(gate.passed());
    assert!((gate.delta_p50_ms - 10.0).abs() < 1e-9);
    assert!((gate.frame_ms - 1000.0 / 60.0).abs() < 1e-9);
}

#[test]
fn more_than_a_frame_slower_fails() {
    let gate = evaluate(m(&plausible(100, 0)), m(&plausible(100, 17)), 60.0);
    assert!(!gate.passed());
    assert!(matches!(
        gate.failures[..],
        [GateFailure::Slower { delta_ms, .. }] if (delta_ms - 17.0).abs() < 1e-9
    ));
}

#[test]
fn timeouts_rank_slowest_in_the_gate_median() {
    // B: 60 fast samples and 40 timeouts. Over successful samples alone
    // its median would be 14 ms; ranked as slowest, the timeouts push
    // it to the 50th sample, 18 ms. And 40% timeouts fail on their own.
    let mut b = plausible(60, 0);
    b.extend([None; 40]);
    let gate = evaluate(m(&plausible(100, 0)), m(&b), 60.0);
    assert!((gate.p50_b_ms - 18.0).abs() < 1e-9, "{}", gate.p50_b_ms);
    assert!(
        gate.failures.contains(&GateFailure::TooManyTimeouts {
            side: Side::B,
            timeouts: 40,
            total: 100,
        }),
        "{:?}",
        gate.failures
    );
    assert!(!gate.passed());
}

#[test]
fn median_that_is_a_timeout_fails_with_a_reason() {
    // 11 of 21 timed out: the 11th-ranked sample, the median, is one.
    let mut b = plausible(10, 0);
    b.extend([None; 11]);
    let gate = evaluate(m(&plausible(100, 0)), m(&b), 60.0);
    assert!(gate.p50_b_ms.is_infinite());
    assert!(gate.failures.contains(&GateFailure::MedianTimedOut {
        side: Side::B,
        timeouts: 11,
        total: 21,
    }));
    assert!(
        !gate
            .failures
            .iter()
            .any(|f| matches!(f, GateFailure::Slower { .. }))
    );
}

#[test]
fn all_timeouts_fail_for_either_side() {
    let none = samples(&[None, None]);
    let gate = evaluate(m(&none), m(&plausible(100, 0)), 60.0);
    assert!(gate.failures.contains(&GateFailure::MedianTimedOut {
        side: Side::A,
        timeouts: 2,
        total: 2,
    }));
    let gate = evaluate(m(&plausible(100, 0)), m(&none), 60.0);
    assert!(!gate.passed());
    assert!(gate.p50_b_ms.is_infinite());
}

#[test]
fn no_samples_fails() {
    let gate = evaluate(m(&plausible(100, 0)), m(&[]), 60.0);
    assert!(gate.p50_b_ms.is_nan());
    assert_eq!(gate.failures, [GateFailure::NoSamples { side: Side::B }]);
}

#[test]
fn five_percent_timeouts_pass_and_six_fail() {
    let mut b = plausible(95, 0);
    b.extend([None; 5]);
    assert!(evaluate(m(&plausible(100, 0)), m(&b), 60.0).passed());
    let mut b = plausible(94, 0);
    b.extend([None; 6]);
    let gate = evaluate(m(&plausible(100, 0)), m(&b), 60.0);
    assert_eq!(
        gate.failures,
        [GateFailure::TooManyTimeouts {
            side: Side::B,
            timeouts: 6,
            total: 100,
        }]
    );
}

#[test]
fn median_outside_zero_to_three_frames_is_implausible() {
    // 3 frames at 60 Hz is 50 ms.
    let slow = plausible(100, 41); // p50 55 ms
    let failures = check_target(Side::A, m(&slow), 60.0);
    assert!(matches!(
        failures[..],
        [GateFailure::Implausible { side: Side::A, p50_ms, .. }] if (p50_ms - 55.0).abs() < 1e-9
    ));
    let zero = samples(&[Some(0), Some(0), Some(0), Some(20)]);
    assert!(
        check_target(Side::B, m(&zero), 60.0)
            .iter()
            .any(|f| matches!(f, GateFailure::Implausible { side: Side::B, .. }))
    );
    // 50 ms exactly is still plausible.
    let edge = samples(&[Some(40), Some(50), Some(50), Some(50)]);
    assert_eq!(check_target(Side::A, m(&edge), 60.0), []);
}

#[test]
fn spread_under_half_a_frame_is_implausible() {
    // Half a frame at 60 Hz is 8.3 ms; every sample 12 ms: spread 0.
    let flat = samples(&[Some(12); 20]);
    assert_eq!(
        check_target(Side::B, m(&flat), 60.0),
        [GateFailure::TooLittleSpread {
            side: Side::B,
            spread_ms: 0.0,
            min_ms: 1000.0 / 60.0 / 2.0,
        }]
    );
    // Fails the gate even when the medians match.
    let gate = evaluate(m(&plausible(100, 0)), m(&flat), 60.0);
    assert!(!gate.passed());
}

#[test]
fn every_failure_explains_itself() {
    let failures = [
        GateFailure::NoSamples { side: Side::A },
        GateFailure::MedianTimedOut {
            side: Side::B,
            timeouts: 3,
            total: 4,
        },
        GateFailure::Slower {
            delta_ms: 20.0,
            frame_ms: 16.7,
        },
        GateFailure::TooManyTimeouts {
            side: Side::B,
            timeouts: 6,
            total: 100,
        },
        GateFailure::Implausible {
            side: Side::A,
            p50_ms: 55.0,
            max_ms: 50.0,
        },
        GateFailure::TooLittleSpread {
            side: Side::B,
            spread_ms: 1.0,
            min_ms: 8.3,
        },
        GateFailure::FramesDropped {
            side: Side::A,
            evicted: 11,
            total: 200,
        },
    ];
    let texts: Vec<String> = failures.iter().map(ToString::to_string).collect();
    assert_eq!(
        texts,
        [
            "A: no samples",
            "B: the median is a timeout (3 of 4 samples timed out)",
            "Δp50 +20.0 ms is more than one frame (16.7 ms)",
            "B: 6 of 100 samples timed out (more than 5%)",
            "A: p50 of the successful samples 55.0 ms is outside the plausible (0, 50.0] ms (3 frames); is \
             the refresh rate right (--refresh-hz)?",
            "B: spread p95 − min 1.0 ms is under half a frame (8.3 ms); samples may be \
             locked to vsync, or the refresh rate (--refresh-hz) is wrong",
            "A: the capture dropped 11 frames while sampling 200 keys (more than 5%); each can \
             delay a sample by a frame",
        ]
    );
}

#[test]
fn refresh_mismatch_allows_five_percent() {
    assert!(!refresh_mismatch(60.0, 60.0));
    assert!(!refresh_mismatch(62.9, 60.0));
    assert!(!refresh_mismatch(57.1, 60.0));
    assert!(refresh_mismatch(120.0, 60.0));
    assert!(refresh_mismatch(56.0, 60.0));
    assert!(refresh_mismatch(60.0, 120.0));
}

#[test]
fn dropped_frames_up_to_five_percent_pass() {
    let (a, b) = (plausible(200, 0), plausible(200, 0));
    let with = |evicted_a, evicted_b| {
        evaluate(
            Measured {
                samples: &a,
                evicted: evicted_a,
            },
            Measured {
                samples: &b,
                evicted: evicted_b,
            },
            60.0,
        )
        .failures
    };
    assert_eq!(with(10, 10), []);
    assert_eq!(
        with(11, 0),
        [GateFailure::FramesDropped {
            side: Side::A,
            evicted: 11,
            total: 200
        }]
    );
    assert_eq!(
        with(0, 11),
        [GateFailure::FramesDropped {
            side: Side::B,
            evicted: 11,
            total: 200
        }]
    );
    // Multiplying by 100 must not overflow.
    assert_eq!(
        with(u64::MAX, 0),
        [GateFailure::FramesDropped {
            side: Side::A,
            evicted: u64::MAX,
            total: 200
        }]
    );
}

#[test]
fn the_flag_wins_else_the_negotiated_rate() {
    let rate = |flag, negotiated| refresh_rate(flag, negotiated).map(|r| (r.hz, r.negotiated));
    assert_eq!(rate(Some(60.0), Some(120.0)), Some((60.0, false)));
    assert_eq!(rate(None, Some(120.0)), Some((120.0, true)));
    assert_eq!(rate(None, None), None);
    assert_eq!(rate(None, Some(f64::NAN)), None);
    assert_eq!(rate(None, Some(0.0)), None);
}
