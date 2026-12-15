use super::*;

#[test]
fn calibration_finds_typed_region() {
    let (screen, mut source, mut keyboard) = FakeScreen::new(SPOT, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(0),
    };
    assert_eq!(probe.calibrate().unwrap().region(), SPOT);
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
    assert!(
        ProbeError::RegionTooLarge {
            percent: 10.0,
            max_percent: 5.0
        }
        .target_reacted()
    );
    assert!(!ProbeError::NothingChanged.target_reacted());
    assert!(!ProbeError::Cancelled.target_reacted());
    assert!(!ProbeError::from(SourceError::Stopped).target_reacted());
    assert!(
        !ProbeError::from(KeyboardError::Write(std::io::ErrorKind::BrokenPipe.into()))
            .target_reacted()
    );
    assert!(!ProbeError::TargetGone.target_reacted());
    assert!(
        !ProbeError::TargetUnresponsive {
            timeouts: 5,
            samples: Vec::new()
        }
        .target_reacted()
    );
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
        Err(ProbeError::RegionTooLarge { percent, .. }) => assert!((percent - 10.0).abs() < 1e-9),
        other => panic!("expected RegionTooLarge, got {other:?}"),
    }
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
fn region_too_large_names_the_configured_limit() {
    // 26 x 20 = 520 pixels = 10.4% of the screen, just over the 10% limit.
    let big = Region {
        x: 10,
        y: 10,
        w: 26,
        h: 20,
    };
    let (_screen, mut source, mut keyboard) = FakeScreen::new(big, Some(DELAY)).rig();
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: ProbeConfig {
            max_region_fraction: 0.10,
            ..config(0)
        },
    };
    let err = probe.calibrate().unwrap_err();
    assert!(err.to_string().ends_with("(max 10.0%)"), "{err}");
}
