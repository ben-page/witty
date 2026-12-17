use super::*;

#[test]
fn sample_measures_injected_delay() {
    let (_screen, mut source, mut keyboard) = FakeScreen::new(SPOT, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(10),
    };
    let samples = probe.sample(Calibrated::assumed(SPOT), &mut rng()).unwrap();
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
    let samples = probe.sample(Calibrated::assumed(SPOT), &mut rng()).unwrap();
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
    let samples = probe.sample(Calibrated::assumed(SPOT), &mut rng()).unwrap();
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
    probe.sample(Calibrated::assumed(SPOT), &mut rng()).unwrap();
    assert_eq!(
        screen.borrow().log,
        [Key::Dot, Key::Backspace, Key::Dot, Key::Backspace, Key::Dot]
    );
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
        Err(ProbeError::TargetUnresponsive { timeouts: 5, .. })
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
        probe.sample_while(Calibrated::assumed(SPOT), &mut rng(), &mut || false),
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
    let samples = probe.sample(Calibrated::assumed(SPOT), &mut rng()).unwrap();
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
    let Err(ProbeError::TargetUnresponsive { timeouts, samples }) =
        probe.sample_timed(Calibrated::assumed(SPOT), &mut rng(), &mut || true)
    else {
        panic!("expected TargetUnresponsive");
    };
    assert_eq!(timeouts, 3);
    assert_eq!(samples.len(), 5);
    assert_eq!(screen.borrow().log.len(), 5);
}

#[test]
fn a_sample_counts_only_the_frames_dropped_while_its_key_is_awaited() {
    // Each wait reads two frames, the noise and then the change, and the
    // source drops one frame per read. Left out: what it drops before each
    // key, and the test's own drops right before the tap.
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.noise = true;
    let (_screen, source, mut keyboard) = fake.rig();
    let mut source = EvictingSource::new(source);
    source.sampling.set(true);
    let evicted = Rc::clone(&source.evicted);
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(3),
    };
    let samples = probe
        .sample_timed(Calibrated::assumed(SPOT), &mut rng(), &mut || {
            evicted.set(evicted.get() + 1000);
            true
        })
        .unwrap();
    let counts: Vec<u64> = samples.iter().map(|s| s.evicted).collect();
    assert_eq!(counts, [2; 3]);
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
    let samples = probe.sample(Calibrated::assumed(SPOT), &mut rng()).unwrap();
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
    let samples = probe.sample(Calibrated::assumed(SPOT), &mut rng()).unwrap();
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
    let samples = probe.sample(Calibrated::assumed(SPOT), &mut rng()).unwrap();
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
    let samples = probe.sample(Calibrated::assumed(SPOT), &mut rng()).unwrap();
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
    let samples = probe.sample(Calibrated::assumed(SPOT), &mut rng()).unwrap();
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
    assert_eq!(probe.calibrate().unwrap().region(), SPOT);
    assert_eq!(clock.slept(), [Duration::from_secs(60); 3]);
}

#[test]
fn an_idle_fake_current_keeps_the_last_stamp() {
    let (_screen, mut source, mut keyboard) =
        FakeScreen::new(SPOT, Some(Duration::from_millis(7))).rig();
    let t0 = keyboard.tap(Key::Dot).unwrap();
    let change = source.next_frame(Duration::from_secs(1)).unwrap().unwrap();
    assert_eq!(change.captured_at, t0 + Duration::from_millis(7));
    for _ in 0..2 {
        let current = source.current(Duration::from_secs(1)).unwrap();
        assert_eq!(current.captured_at, change.captured_at);
    }
}
