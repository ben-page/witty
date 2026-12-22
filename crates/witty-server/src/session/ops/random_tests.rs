//! Random orders of what two windows, the router and an upgrade do to one terminal.

use std::collections::VecDeque;

use witty_core::WindowId;

use super::super::test_support::*;
use crate::term_op::TermAct;

/// A splitmix64 stream, as `witty-core`'s random tests draw from: reproducible, and no dependency.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }
}

/// A window's session, its thread stood in for by the test, and what it was handed and has not done: each act, with a
/// resize's place in the order the router received them.
struct Window {
    id: WindowId,
    f: Fixture,
    waiting: VecDeque<(TermAct, u64)>,
}

/// Two windows and the terminal they pass between them, with what the router last said of it.
struct World {
    t: Terminal,
    windows: [Window; 2],
    /// Which of the windows has the terminal.
    holder: usize,
    paused: bool,
    /// The last size either window asked.
    asked: Option<(u16, u16)>,
    /// How many resizes were handed over: the last one's place.
    resizes: u64,
    /// The place of the latest resize that ran.
    resize_ran: u64,
    /// Ops handed over, so each has an effect of its own.
    ops: u16,
}

impl World {
    fn new() -> Self {
        let windows = [1, 2].map(|id| Window {
            id: WindowId::from(id),
            f: fixture(),
            waiting: VecDeque::new(),
        });
        let t = Terminal::new(1);
        t.turn.held_by(windows[0].id);
        Self {
            t,
            windows,
            holder: 0,
            paused: false,
            asked: None,
            resizes: 0,
            resize_ran: 0,
            ops: 0,
        }
    }

    /// One step; what it was, for a failure.
    fn step(&mut self, rng: &mut Rng) -> String {
        match rng.below(20) {
            // A resize from either window (the other previews the terminal); a scroll from the one that has it.
            0..8 => {
                self.ops += 1;
                let (n, act, seq) = if rng.below(2) == 0 {
                    let size = (SIZE.0 + self.ops, 4 + self.ops % 5);
                    self.asked = Some(size);
                    self.resizes += 1;
                    let act = TermAct::Resize {
                        cols: size.0,
                        rows: size.1,
                        cell_px: None,
                    };
                    (usize::from(rng.below(2) == 1), act, self.resizes)
                } else {
                    (
                        self.holder,
                        TermAct::Scroll(1 + i32::from(self.ops % 40)),
                        0,
                    )
                };
                let w = &mut self.windows[n];
                w.f.hand_over_op(self.t.op_from(w.id, act));
                w.waiting.push_back((act, seq));
                format!("window {n} asks {act:?}")
            }
            8..11 => {
                self.holder = 1 - self.holder;
                self.t.turn.held_by(self.windows[self.holder].id);
                format!("window {} takes the terminal", self.holder)
            }
            11..18 => {
                let n = usize::from(rng.below(2) == 1);
                self.run_next(n);
                format!("window {n}'s session runs its next op")
            }
            _ => {
                if self.paused {
                    self.t.turn.resume();
                } else {
                    self.t.turn.pause();
                }
                self.paused = !self.paused;
                format!("paused: {}", self.paused)
            }
        }
    }

    /// Window `n`'s session runs its next op: it must do that op and no other, and only if no upgrade holds the ops, and
    /// for a scroll the window has the terminal, for a resize none received after it ran. Held, it stays; otherwise it
    /// goes undone.
    fn run_next(&mut self, n: usize) {
        // From the live screen, so a scroll leaves its own offset.
        lock(&self.t.state).scroll_to_bottom();
        let before = (self.t.size(), 0);
        let w = &mut self.windows[n];
        w.f.session.run_next_op().expect("the op");
        let after = (self.t.size(), self.t.offset());
        let left = w.f.session.line.ops();

        let Some((next, seq)) = w.waiting.front().copied() else {
            assert_eq!((after, left), (before, 0), "an op from nowhere");
            return;
        };
        if self.paused {
            assert_eq!(after, before, "{next:?} ran while paused");
            assert_eq!(left, w.waiting.len(), "{next:?} was dropped while paused");
            return;
        }
        w.waiting.pop_front();
        assert_eq!(left, w.waiting.len(), "{next:?} is not done");
        let done = match next {
            TermAct::Resize { .. } if seq < self.resize_ran => before,
            TermAct::Resize { cols, rows, .. } => {
                self.resize_ran = seq;
                ((cols, rows), 0)
            }
            _ if n != self.holder => before,
            TermAct::Scroll(rows) => (before.0, rows.unsigned_abs()),
            other => unreachable!("not asked here: {other:?}"),
        };
        assert_eq!(
            after, done,
            "{next:?} of window {n}, {} has it",
            self.holder
        );
    }

    /// The upgrade, if one runs, aborts, and both sessions run all they have, in turns drawn from `rng`.
    fn drain(&mut self, rng: &mut Rng) {
        self.t.turn.resume();
        self.paused = false;
        while self.windows.iter().any(|w| !w.waiting.is_empty()) {
            self.run_next(usize::from(rng.below(2) == 1));
        }
        if let Some(size) = self.asked {
            assert_eq!(self.t.size(), size, "the size asked last");
        }
        for (n, w) in self.windows.iter().enumerate() {
            let latest = &w.f.session.out.latest;
            let counted = (latest.queued_msgs(), latest.queued_bytes());
            assert_eq!(counted, (0, 0), "window {n} drifts");
        }
    }
}

/// However the two sessions, the moves of the terminal and an upgrade interleave: each window's ops run in the order
/// sent, none runs while an upgrade holds them, no scroll runs while another window has the terminal, no resize runs
/// after one asked later, none is lost otherwise, and in the end the terminal has the size asked last.
#[test]
fn random_orders_keep_the_promises() {
    for seed in 0..200 {
        let mut steps = Vec::new();
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut rng = Rng(seed);
            let mut world = World::new();
            for _ in 0..300 {
                steps.push(world.step(&mut rng));
            }
            steps.push("all is drained".to_owned());
            world.drain(&mut rng);
        }));
        if run.is_err() {
            let last = steps.split_off(steps.len().saturating_sub(8));
            panic!(
                "seed {seed} failed at step {}, after {last:#?}",
                steps.len() + last.len()
            );
        }
    }
}
