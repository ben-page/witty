use super::fakes::{EvictingSource, FakeClock, FakeScreen, HEIGHT, NOISE, WIDTH};
use super::*;
use rand::SeedableRng;
use rand::rngs::StdRng;
use std::cell::RefCell;
use std::rc::Rc;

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

mod calibration;
mod cancel;
mod resize;
mod sampling;
