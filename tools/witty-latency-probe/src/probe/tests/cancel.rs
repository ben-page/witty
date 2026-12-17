use super::*;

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
        probe.sample(Calibrated::assumed(SPOT), &mut rng()),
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
fn a_cancel_mid_sampling_stops_before_the_next_key() {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.cancel_at_tap = Some((2, Arc::clone(&cancel)));
    let (screen, mut source, mut keyboard) = fake.rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: ProbeConfig {
            cancel: Some(cancel),
            ..config(6)
        },
    };
    assert!(matches!(
        probe.sample(Calibrated::assumed(SPOT), &mut rng()),
        Err(ProbeError::Cancelled)
    ));
    assert_eq!(screen.borrow().log, [Key::Dot, Key::Backspace, Key::Dot]);
}

#[test]
fn a_cancel_mid_calibration_stops_before_the_next_round() {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut fake = FakeScreen::new(SPOT, Some(DELAY));
    fake.cancel_at_tap = Some((1, Arc::clone(&cancel)));
    let (screen, mut source, mut keyboard) = fake.rig();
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
    assert_eq!(screen.borrow().log, [Key::Dot, Key::Backspace]);
}
