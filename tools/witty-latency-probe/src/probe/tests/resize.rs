use super::*;

/// The last tap's instant and how many frames the scripted source has
/// delivered since.
#[derive(Default)]
struct Script {
    tap: Option<Instant>,
    delivered: usize,
}

struct ScriptedKeyboard(Rc<RefCell<Script>>);

impl Keyboard for ScriptedKeyboard {
    fn tap(&mut self, _key: Key) -> Result<Instant, ProbeError> {
        let t0 = Instant::now();
        *self.0.borrow_mut() = Script {
            tap: Some(t0),
            delivered: 0,
        };
        Ok(t0)
    }
}

/// After each tap: a frame of another size at tap + 1 ms, then one of that
/// size with `SPOT` changed at tap + 6 ms.
struct ScriptedSource(Rc<RefCell<Script>>);

const RESIZED_WIDTH: u32 = WIDTH + 8;

fn blank(width: u32, captured_at: Instant) -> Frame {
    Frame {
        width,
        height: HEIGHT,
        stride: width * 4,
        data: vec![0; (width * 4 * HEIGHT) as usize].into(),
        captured_at,
    }
}

impl FrameSource for ScriptedSource {
    fn next_frame(&mut self, _timeout: Duration) -> Result<Option<Frame>, ProbeError> {
        let mut script = self.0.borrow_mut();
        let Some(tap) = script.tap else {
            return Ok(None);
        };
        let frame = match script.delivered {
            0 => blank(RESIZED_WIDTH, tap + Duration::from_millis(1)),
            1 => {
                let mut frame = blank(RESIZED_WIDTH, tap + Duration::from_millis(6));
                for y in SPOT.y..SPOT.y + SPOT.h {
                    let start = (y * frame.stride + SPOT.x * 4) as usize;
                    Arc::make_mut(&mut frame.data)[start..start + SPOT.w as usize * 4].fill(0xFF);
                }
                frame
            }
            _ => return Ok(None),
        };
        script.delivered += 1;
        Ok(Some(frame))
    }

    fn current(&mut self, _timeout: Duration) -> Result<Frame, ProbeError> {
        Ok(blank(WIDTH, Instant::now()))
    }
}

#[test]
fn a_resized_frame_is_never_a_sample() {
    let script = Rc::new(RefCell::new(Script::default()));
    let mut source = ScriptedSource(Rc::clone(&script));
    let mut keyboard = ScriptedKeyboard(script);
    let mut probe = Probe {
        source: &mut source,
        keyboard: &mut keyboard,
        clock: &FakeClock::default(),
        config: config(1),
    };
    let samples = probe.sample(Calibrated::assumed(SPOT), &mut rng()).unwrap();
    assert_eq!(samples, [Some(Duration::from_millis(6))]);
}
