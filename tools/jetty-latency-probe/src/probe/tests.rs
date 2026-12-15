use super::fakes::{FakeClock, FakeScreen, HEIGHT, NOISE, WIDTH};
use super::*;
use rand::SeedableRng;
use rand::rngs::StdRng;

const SPOT: Region = Region {
    x: 40,
    y: 10,
    w: 2,
    h: 3,
};
const DELAY: Duration = Duration::from_millis(12);

/// A config that never sleeps.
fn config(samples: usize) -> ProbeConfig {
    ProbeConfig {
        samples,
        gap_min: Duration::ZERO,
        gap_max: Duration::ZERO,
        settle: Duration::ZERO,
        ..ProbeConfig::default()
    }
}

fn rng() -> StdRng {
    StdRng::seed_from_u64(7)
}

#[test]
fn calibration_finds_typed_region() {
    let (screen, mut source, mut keyboard) = FakeScreen::new(SPOT, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(0),
    };
    assert_eq!(probe.calibrate().unwrap(), SPOT);
    // Every round types a `.` and erases it again.
    let log = &screen.borrow().log;
    assert_eq!(log.len(), 6);
    assert!(log.chunks(2).all(|pair| pair == [Key::Dot, Key::Backspace]));
}

#[test]
fn calibration_fails_when_nothing_changes() {
    let (screen, mut source, mut keyboard) = FakeScreen::new(SPOT, None).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(0),
    };
    assert!(matches!(probe.calibrate(), Err(ProbeError::NothingChanged)));
    assert_eq!(screen.borrow().log, [Key::Dot]);
}

const FAR: Region = Region {
    x: 80,
    y: 40,
    w: 2,
    h: 3,
};

#[test]
fn calibration_rejects_rounds_that_disagree_and_names_the_boxes() {
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.spots.push(FAR);
    let (_screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(0),
    };
    let err = probe.calibrate().unwrap_err();
    match &err {
        ProbeError::RoundsDisagree(boxes) => assert_eq!(boxes, &[SPOT, FAR, SPOT]),
        other => panic!("expected RoundsDisagree, got {other:?}"),
    }
    let msg = err.to_string();
    assert!(msg.contains("2x3 at (40, 10)"), "{msg}");
    assert!(msg.contains("2x3 at (80, 40)"), "{msg}");
    assert!(msg.contains("don't overlap"), "{msg}");
}

#[test]
fn only_failures_after_which_the_target_reacted_allow_typing_again() {
    assert!(ProbeError::RoundsDisagree(vec![SPOT, FAR]).target_reacted());
    assert!(ProbeError::ChangedWithoutTyping(SPOT).target_reacted());
    assert!(ProbeError::RegionTooLarge(10.0).target_reacted());
    assert!(!ProbeError::NothingChanged.target_reacted());
    assert!(!ProbeError::Cancelled.target_reacted());
    assert!(!ProbeError::from(SourceError::Stopped).target_reacted());
    assert!(
        !ProbeError::from(KeyboardError::Write(std::io::ErrorKind::BrokenPipe.into()))
            .target_reacted()
    );
    assert!(!ProbeError::TargetGone.target_reacted());
    assert!(!ProbeError::TargetUnresponsive(5).target_reacted());
}

#[test]
fn calibration_rejects_large_region() {
    // 25 x 20 = 500 pixels = 10% of the 100 x 50 screen.
    let big = Region {
        x: 10,
        y: 10,
        w: 25,
        h: 20,
    };
    assert_eq!(big.area() * 10, u64::from(WIDTH * HEIGHT));
    let (_screen, mut source, mut keyboard) = FakeScreen::new(big, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(0),
    };
    match probe.calibrate() {
        Err(ProbeError::RegionTooLarge(pct)) => assert!((pct - 10.0).abs() < 1e-9),
        other => panic!("expected RegionTooLarge, got {other:?}"),
    }
}

#[test]
fn sample_measures_injected_delay() {
    let (_screen, mut source, mut keyboard) = FakeScreen::new(SPOT, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(10),
    };
    let samples = probe.sample(SPOT, &mut rng()).unwrap();
    assert_eq!(samples, vec![Some(DELAY); 10]);
}

#[test]
fn sample_timeout_is_counted_not_dropped() {
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.drop_every = Some(3);
    let (_screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(9),
    };
    let samples = probe.sample(SPOT, &mut rng()).unwrap();
    assert_eq!(samples.len(), 9);
    assert_eq!(samples.iter().filter(|s| s.is_none()).count(), 3);
    for (i, s) in samples.iter().enumerate() {
        let expected = if (i + 1).is_multiple_of(3) {
            None
        } else {
            Some(DELAY)
        };
        assert_eq!(*s, expected, "sample {i}");
    }
}

#[test]
fn noise_outside_region_is_ignored() {
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.noise = true;
    assert!(!NOISE.overlaps(&SPOT));
    let (_screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(6),
    };
    let samples = probe.sample(SPOT, &mut rng()).unwrap();
    assert_eq!(samples, vec![Some(DELAY); 6]);
}

#[test]
fn samples_alternate_dot_and_backspace() {
    let (screen, mut source, mut keyboard) = FakeScreen::new(SPOT, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(5),
    };
    probe.sample(SPOT, &mut rng()).unwrap();
    assert_eq!(
        screen.borrow().log,
        [Key::Dot, Key::Backspace, Key::Dot, Key::Backspace, Key::Dot]
    );
}

#[test]
fn cancel_stops_sampling() {
    let cancel = Arc::new(AtomicBool::new(true));
    let (screen, mut source, mut keyboard) = FakeScreen::new(SPOT, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: ProbeConfig {
            cancel: Some(Arc::clone(&cancel)),
            ..config(5)
        },
    };
    assert!(matches!(
        probe.sample(SPOT, &mut rng()),
        Err(ProbeError::Cancelled)
    ));
    assert_eq!(screen.borrow().log, []);
}

#[test]
fn cancel_stops_calibration() {
    let cancel = Arc::new(AtomicBool::new(true));
    let (screen, mut source, mut keyboard) = FakeScreen::new(SPOT, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: ProbeConfig {
            cancel: Some(cancel),
            ..config(0)
        },
    };
    assert!(matches!(probe.calibrate(), Err(ProbeError::Cancelled)));
    assert_eq!(screen.borrow().log, []);
}

#[test]
fn unresponsive_target_stops_typing() {
    // Calibration succeeds, then the target stops reacting (crashed, or
    // focus moved): typing must stop after N consecutive timeouts.
    let (screen, mut source, mut keyboard) = FakeScreen::new(SPOT, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(20),
    };
    let region = probe.calibrate().unwrap();
    screen.borrow_mut().delay = None;
    let n = probe.config.max_consecutive_timeouts;
    assert_eq!(n, 5);
    assert!(matches!(
        probe.sample(region, &mut rng()),
        Err(ProbeError::TargetUnresponsive(5))
    ));
    assert_eq!(screen.borrow().log.len(), 6 + n);
}

#[test]
fn target_gone_stops_typing_before_the_next_tap() {
    // The target exits after 3 samples: the guard, checked right before
    // each tap, stops sampling with no further key.
    let (screen, mut source, mut keyboard) = FakeScreen::new(SPOT, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(10),
    };
    let region = probe.calibrate().unwrap();
    let mut checks = 0;
    let mut alive = || {
        checks += 1;
        checks <= 3
    };
    assert!(matches!(
        probe.sample_while(region, &mut rng(), &mut alive),
        Err(ProbeError::TargetGone)
    ));
    assert_eq!(checks, 4);
    assert_eq!(screen.borrow().log.len(), 6 + 3);
}

#[test]
fn target_gone_before_first_sample_types_nothing() {
    let (screen, mut source, mut keyboard) = FakeScreen::new(SPOT, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(4),
    };
    assert!(matches!(
        probe.sample_while(SPOT, &mut rng(), &mut || false),
        Err(ProbeError::TargetGone)
    ));
    assert_eq!(screen.borrow().log, []);
}

#[test]
fn success_resets_consecutive_timeouts() {
    // Pairs of timeouts separated by successes never reach 3 in a row.
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    let late = Duration::from_millis(600);
    fake.slow_taps = [0, 1, 3, 4, 6, 7].map(|i| (i, late)).to_vec();
    let (_screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: ProbeConfig {
            max_consecutive_timeouts: 3,
            ..config(9)
        },
    };
    let samples = probe.sample(SPOT, &mut rng()).unwrap();
    assert_eq!(samples.len(), 9);
    assert_eq!(samples.iter().filter(|s| s.is_none()).count(), 6);
}

#[test]
fn consecutive_timeouts_at_limit_stop_sampling() {
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    let late = Duration::from_millis(600);
    fake.slow_taps = [2, 3, 4].map(|i| (i, late)).to_vec();
    let (screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: ProbeConfig {
            max_consecutive_timeouts: 3,
            ..config(9)
        },
    };
    assert!(matches!(
        probe.sample(SPOT, &mut rng()),
        Err(ProbeError::TargetUnresponsive(3))
    ));
    assert_eq!(screen.borrow().log.len(), 5);
}

#[test]
fn random_gap_stays_within_bounds() {
    let mut rng = rng();
    let (lo, hi) = (Duration::from_millis(50), Duration::from_millis(150));
    for _ in 0..1000 {
        let gap = random_gap(lo, hi, &mut rng);
        assert!((lo..=hi).contains(&gap), "{gap:?}");
    }
    let fixed = Duration::from_millis(80);
    assert_eq!(random_gap(fixed, fixed, &mut rng), fixed);
    // Swapped bounds are tolerated rather than panicking.
    assert!((lo..=hi).contains(&random_gap(hi, lo, &mut rng)));
}

#[test]
fn calibration_rejects_region_that_changes_without_typing() {
    // A ticking pixel changes before every `.` shows, so each round's
    // first diff is the ticker; only the quiet check can catch it.
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.ticking = true;
    let (_screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(0),
    };
    let err = probe.calibrate().unwrap_err();
    assert!(
        matches!(err, ProbeError::ChangedWithoutTyping(r) if r == NOISE),
        "{err:?}"
    );
    assert!(err.to_string().contains("while nothing was typed"), "{err}");
}

#[test]
fn late_change_is_timeout_and_next_sample_is_fresh() {
    // Tap 0 shows after 600 ms, past the 500 ms timeout. It must count as
    // a timeout, and must not leak into (or block) the next samples.
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.slow_taps = vec![(0, Duration::from_millis(600))];
    let (_screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(3),
    };
    assert_eq!(probe.config.timeout, Duration::from_millis(500));
    let samples = probe.sample(SPOT, &mut rng()).unwrap();
    assert_eq!(samples, [None, Some(DELAY), Some(DELAY)]);
}

#[test]
fn change_stamped_after_deadline_is_timeout() {
    // The probe stalls 1 s after tap 0, so the 600 ms change has already
    // arrived when it polls; its stamp is past the deadline all the same.
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.lagged_taps = vec![(0, Duration::from_secs(1))];
    fake.slow_taps = vec![(0, Duration::from_millis(600))];
    let (_screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(2),
    };
    let samples = probe.sample(SPOT, &mut rng()).unwrap();
    assert_eq!(samples, [None, Some(DELAY)]);
}

#[test]
fn stalled_probe_still_measures_change_that_arrived_in_time() {
    // The probe stalls 1 s after tapping, past its wall-clock deadline,
    // but the change arrived at 12 ms and is already queued: the one poll
    // made past the deadline still counts it.
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.lagged_taps = vec![(0, Duration::from_secs(1))];
    let (_screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(1),
    };
    let samples = probe.sample(SPOT, &mut rng()).unwrap();
    assert_eq!(samples, [Some(DELAY)]);
}

#[test]
fn change_stamped_before_tap_is_not_a_zero_latency() {
    // A frame rendered before tap 0 arrives only after it. It is not the
    // response to the key: it becomes the new reference, and the wait
    // goes on to the real change 12 ms after the tap.
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.stale_taps = vec![0];
    let (_screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(2),
    };
    let samples = probe.sample(SPOT, &mut rng()).unwrap();
    assert_eq!(samples, [Some(DELAY), Some(DELAY)]);
}

#[test]
fn endless_noise_still_times_out() {
    // The `.` never shows, and the source floods noise frames whose
    // stamps never pass the deadline; the wall clock must end the wait.
    let mut fake = FakeScreen::new(SPOT, None);
    fake.ticking = true;
    let (_screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: ProbeConfig {
            timeout: Duration::ZERO,
            ..config(2)
        },
    };
    let samples = probe.sample(SPOT, &mut rng()).unwrap();
    assert_eq!(samples, [None, None]);
}

#[test]
fn probe_waits_on_the_injected_clock() {
    // Every clock reading is 100 ms later than the last, so a 150 ms
    // drain ends after the first frame and before the second, though
    // both are queued and no real time passes.
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.noise = true;
    let (screen, mut source, mut keyboard) = fake.rig();
    let clock = FakeClock::stepping(Duration::from_millis(100));
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &clock,
        config: config(0),
    };
    probe.keyboard.tap(Key::Dot).unwrap();
    assert_eq!(screen.borrow().pending_changes(), 2);
    probe.drain(Duration::from_millis(150)).unwrap();
    assert_eq!(screen.borrow().pending_changes(), 1);

    // The pauses go through the clock too: each of calibration's three
    // rounds sleeps its settle first, and nothing really waits.
    let clock = FakeClock::default();
    let (_screen, mut source, mut keyboard) = FakeScreen::new(SPOT, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &clock,
        config: ProbeConfig {
            settle: Duration::from_secs(60),
            ..config(0)
        },
    };
    assert_eq!(probe.calibrate().unwrap(), SPOT);
    assert_eq!(clock.slept(), [Duration::from_secs(60); 3]);
}
