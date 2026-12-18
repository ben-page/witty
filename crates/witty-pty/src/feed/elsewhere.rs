//! Which output may name files on another machine or in a container.
//! A job can exit while the PTY still holds its last writes. Keep a positive
//! observation through the first nonempty batch with a different job in front.
//!
//! Recheck a negative every 10 ms of output in the same group. After a
//! batch with the shell or a new job in front, check at 20 and 200 ms
//! of silence. A job that ends before any sample, a background writer,
//! or a job behind a different group leader can escape detection.

use std::time::{Duration, Instant};

use super::{Front, Source};

const RETRY: Duration = Duration::from_millis(10);
const EARLY: Duration = Duration::from_millis(20);
const LATE: Duration = Duration::from_millis(200);

struct Group {
    front: Front,
    since: Instant,
    checked: Instant,
    remote: bool,
}

#[derive(Default)]
pub(crate) struct Elsewhere {
    group: Option<Group>,
    /// Survives a handoff until the next nonempty batch, even if only an idle look saw the job.
    pub(super) pending: bool,
    looks: [Option<Instant>; 2],
}

impl Elsewhere {
    /// Sample before the first read. A raced readiness must not spend the
    /// previous verdict, so only a completed parse can clear it.
    pub(super) fn batch(&mut self, src: &mut impl Source) -> bool {
        self.sample(src, false);
        self.pending
    }

    pub(super) fn finished(&mut self, now: Instant) {
        self.pending = self.group.as_ref().is_some_and(|g| g.remote);
        self.looks = if self.worth_looking(now) {
            [Some(now + EARLY), Some(now + LATE)]
        } else {
            [None; 2]
        };
    }

    fn worth_looking(&self, now: Instant) -> bool {
        !self.pending
            && self
                .group
                .as_ref()
                .is_some_and(|g| g.front.shell || now.duration_since(g.since) < LATE)
    }

    pub(super) fn next_look(&self) -> Option<Instant> {
        self.looks[0]
    }

    /// Catch short jobs in the gap between the shell's echo and the next
    /// output. A late wake can cover both looks with one sample.
    pub(super) fn look(&mut self, src: &mut impl Source) {
        self.sample(src, true);
        let now = src.now();
        self.looks = [
            self.looks[1].filter(|&t| t > now && self.worth_looking(now)),
            None,
        ];
    }

    fn sample(&mut self, src: &mut impl Source, look: bool) {
        let Some(front) = src.front() else {
            self.group = None;
            return;
        };
        let now = src.now();
        let mut since = now;
        if let Some(group) = &self.group
            && group.front.pid == front.pid
        {
            // A leader can exit before its pipeline. A negative, on the
            // other hand, may just mean we saw the shell before exec.
            if group.remote || (!look && now.duration_since(group.checked) < RETRY) {
                return;
            }
            since = group.since;
        }
        let remote = src.is_elsewhere(front.pid);
        self.pending |= remote;
        self.group = Some(Group {
            front,
            since,
            checked: now,
            remote,
        });
    }
}
