//! One visible image's clock. The server owns immutable frame data and
//! commands. Time and the loop counter are local to this window.
//! The tests use synthetic elapsed time, without sleeping.
use std::time::Duration;

use witty_protocol::ImageAnimation;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Default)]
pub(super) struct Sample {
    pub node: Option<u16>,
    /// Absolute time of the next frame change. A parked clock needs no timer.
    pub wake: Option<Duration>,
}

#[derive(Default)]
pub(super) struct Playback {
    state: u8,
    seek: u64,
    frame: usize,
    since: Duration,
    completed: u128,
    waiting: bool,
}

impl Playback {
    pub(super) fn sample(&mut self, animation: &ImageAnimation, now: Duration) -> Sample {
        let frames = &animation.frames;
        if frames.is_empty() {
            return Sample::default();
        }
        let old = self.state;
        self.state = animation.state;
        if old == 0 || self.seek != animation.seek {
            self.seek = animation.seek;
            self.frame = usize::from(animation.current);
            self.completed = 0;
            self.waiting = false;
            self.since = now;
        } else if old == 1 {
            self.since = now;
        }
        self.frame = self.frame.min(frames.len() - 1);
        if self.state == 1 {
            self.completed = 0;
            self.waiting = false;
            return Sample {
                node: Some(frames[self.frame].node),
                wake: None,
            };
        }
        let Some(last) = frames.iter().rposition(|f| f.gap_ms > 0) else {
            return Sample::default();
        };
        let held = Sample {
            node: Some(frames[last].node),
            wake: None,
        };
        if self.waiting {
            if self.frame < last {
                self.frame += 1;
                self.since = now;
            } else if self.state == 2 {
                return held;
            } else {
                // Running resumes on the parked frame. Time spent waiting
                // for more data does not count toward the next loop.
                self.since = now;
            }
            self.waiting = false;
        }
        // Skip an arbitrary number of elapsed loops in at most two passes
        // through the bounded timeline. Gapless frames occupy no interval.
        let mut cursor = now.saturating_sub(self.since).as_nanos();
        let mut total = 0_u128;
        let mut timed = 0_usize;
        for (i, frame) in frames.iter().enumerate() {
            let gap = Duration::from_millis(u64::from(frame.gap_ms)).as_nanos();
            total += gap;
            timed += usize::from(gap != 0);
            if i < self.frame {
                cursor += gap;
            }
        }
        if self.state == 2 && cursor >= total {
            self.waiting = true;
            self.frame = last;
            return held;
        }
        self.completed += cursor / total;
        let limit = u128::from(animation.loops.saturating_sub(1));
        if limit != 0 && self.completed >= limit {
            self.frame = last;
            self.since = now;
            self.completed = limit;
            return held;
        }
        cursor %= total;
        for (index, frame) in frames.iter().enumerate() {
            let gap = Duration::from_millis(u64::from(frame.gap_ms));
            if cursor < gap.as_nanos() {
                self.frame = index;
                // The remainder is shorter than one u32 millisecond gap.
                let spent = Duration::from_nanos(u64::try_from(cursor).unwrap_or(0));
                self.since = now.saturating_sub(spent);
                return Sample {
                    node: Some(frame.node),
                    wake: (timed > 1 || self.state == 2)
                        .then(|| now.saturating_add(gap.saturating_sub(spent))),
                };
            }
            cursor -= gap.as_nanos();
        }
        Sample::default()
    }
}
