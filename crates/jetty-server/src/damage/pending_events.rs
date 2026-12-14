//! Each terminal's events not yet applied by the router: one bounded
//! pending slot per terminal, and one router wake per empty-to-pending
//! change (standards §1.4: a terminal that floods events must not grow the
//! router's inbox or delay every window).
//!
//! What a slot keeps, whatever arrives: one bell, the newest title (a
//! `ResetTitle` counts as a title), the newest folder, the newest 256 shell
//! marks, 64 notifications, 256 of any other kind, and status reports
//! coalesced by id. Of a kind over its cap the newest survive, each where it
//! arrived, so a single-value kind sits at its newest place (`[Cwd a, mark,
//! Cwd b]` leaves `[mark, Cwd b]`). When no kind repeats and none is over its
//! cap, nothing is dropped or reordered.
//!
//! Status reports follow the status engine, which keeps one record per id
//! (at most `MAX_RECORDS`, 64) and replaces a record wholesale with a newer
//! report for its id. So a report supersedes an older pending report with
//! the same id and the same clear-or-not, and takes its own arrival place. A
//! clear is never superseded by a later report for its id: it removes the
//! id's whole subtree. A repeated clear supersedes the older one. The
//! newest 64 such distinct reports are kept, which is what applying every
//! report would leave, up to the engine's own limit of 64 records.
//!
//! What a slot drops is counted in two kinds. Coalescing is normal: a
//! replaced title, folder or bell, or a superseded report loses nothing the
//! router would have kept. Overflow is real loss: marks, reports,
//! notifications or other events over their cap. A take returns both
//! counts, and logs overflow at `warn`, at most once per terminal per
//! [`WARN_EVERY`] (see [`Slot::warn_due`]); coalescing is only traced.
//!
//! No event is lost or applied twice. A merge and a take each hold the
//! slot's lock for their whole change, so a merge lands either before a take
//! (in what it took) or after it (into an empty slot, which wakes the router
//! again). A slot is empty exactly when no wake for it is outstanding: a
//! merge of a non-empty batch leaves the slot non-empty, and only a take
//! empties it. The lock is never held across a send, a log call or while
//! events are applied: a reader thread never waits for the router.

use std::collections::HashMap;
use std::mem;
use std::time::{Duration, Instant};

use jetty_core::{MAX_RECORDS, StatusReport, TerminalId};
use jetty_term::TermEvent;
use parking_lot::Mutex;

/// The least time between two overflow warnings for one terminal. A flooding
/// terminal is taken thousands of times a second; a warning per take would
/// make the log the flood. Per terminal, so one flood never silences
/// another's warning.
const WARN_EVERY: Duration = Duration::from_secs(10);

/// A kind of event a slot caps separately. The discriminant indexes the
/// per-kind count arrays; [`Kind::ALL`] lists the kinds in that order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Kind {
    Bell,
    Title,
    Folder,
    Mark,
    Report,
    Notification,
    Other,
}

impl Kind {
    /// Every kind, in discriminant order (a test checks it).
    const ALL: [Kind; 7] = [
        Kind::Bell,
        Kind::Title,
        Kind::Folder,
        Kind::Mark,
        Kind::Report,
        Kind::Notification,
        Kind::Other,
    ];

    /// How many kinds there are.
    const COUNT: usize = Self::ALL.len();

    /// The kind of `ev`.
    fn of(ev: &TermEvent) -> Self {
        match ev {
            TermEvent::Bell => Kind::Bell,
            TermEvent::Title(_) | TermEvent::ResetTitle => Kind::Title,
            TermEvent::Cwd { .. } => Kind::Folder,
            TermEvent::Shell(_) => Kind::Mark,
            TermEvent::ProgramStatus(_) => Kind::Report,
            TermEvent::Notification(_) => Kind::Notification,
            // Kinds newer than this match (`TermEvent` is non-exhaustive):
            // kept in order under their own cap.
            _ => Kind::Other,
        }
    }

    /// The most events of this kind a slot keeps. Status reports count
    /// distinct reports (see the module doc).
    const fn cap(self) -> usize {
        match self {
            Kind::Bell | Kind::Title | Kind::Folder => 1,
            Kind::Mark | Kind::Other => 256,
            Kind::Report => MAX_RECORDS,
            Kind::Notification => 64,
        }
    }

    /// Whether dropping an event of this kind over its cap is real loss.
    /// The newest bell, title and folder replace the older ones: nothing is
    /// lost. A report is lost when the slot or a batch evicts a distinct
    /// report over the cap, so this counts it as overflow; a superseded
    /// report is coalesced, and `merge` counts it apart.
    const fn overflows(self) -> bool {
        !matches!(self, Kind::Bell | Kind::Title | Kind::Folder)
    }
}

/// What a slot dropped, in the two kinds the module doc names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Drops {
    /// Events a newer one replaced.
    pub(crate) coalesced: usize,
    /// Events lost over a cap.
    pub(crate) overflowed: usize,
}

impl Drops {
    /// Counts what `cut` removed over the caps, by kind.
    fn add_skipped(&mut self, skipped: [usize; Kind::COUNT]) {
        for k in Kind::ALL {
            let n = skipped[k as usize];
            if k.overflows() {
                self.overflowed += n;
            } else {
                self.coalesced += n;
            }
        }
    }

    fn add(&mut self, other: Drops) {
        self.coalesced += other.coalesced;
        self.overflowed += other.overflowed;
    }
}

/// The reports of `events` that no later report there supersedes: the
/// newest [`MAX_RECORDS`] of them.
struct Surviving {
    /// Their indices in `events`.
    kept: Vec<usize>,
    /// Distinct reports lost over the cap (each with its repeats, which are
    /// coalesced into it): the oldest ones.
    capped: usize,
}

/// Which of `events`' reports survive. Allocates only for a batch with
/// reports; `kept` and the capped reports it also compares against are
/// distinct reports, so the walk is bounded by the batch's distinct reports
/// (jetty-term's `EventBatch` keeps at most `MAX_RECORDS` of them).
fn surviving_reports(events: &[TermEvent]) -> Surviving {
    let mut kept: Vec<usize> = Vec::new();
    let mut lost: Vec<usize> = Vec::new();
    let superseded_in = |seen: &[usize], r: &StatusReport| {
        seen.iter()
            .any(|&j| matches!(&events[j], TermEvent::ProgramStatus(n) if n.supersedes(r)))
    };
    for (i, e) in events.iter().enumerate().rev() {
        let TermEvent::ProgramStatus(r) = e else {
            continue;
        };
        if superseded_in(&kept, r) || superseded_in(&lost, r) {
            continue;
        }
        if kept.len() < Kind::Report.cap() {
            kept.push(i);
        } else {
            lost.push(i);
        }
    }
    Surviving {
        kept,
        capped: lost.len(),
    }
}

/// Removes from `events` the reports `gone` names (by index and report),
/// then the first (oldest) `skip[k]` remaining events of each kind `k`,
/// keeping the order of the rest. Returns how many `gone` removed, and how
/// many the skips removed of each kind.
fn cut(
    events: &mut Vec<TermEvent>,
    mut skip: [usize; Kind::COUNT],
    mut gone: impl FnMut(usize, &StatusReport) -> bool,
) -> (usize, [usize; Kind::COUNT]) {
    let mut removed = 0;
    let mut skipped = [0; Kind::COUNT];
    let mut at = 0;
    events.retain(|ev| {
        let i = at;
        at += 1;
        if let TermEvent::ProgramStatus(r) = ev
            && gone(i, r)
        {
            removed += 1;
            return false;
        }
        let k = Kind::of(ev) as usize;
        let keep = skip[k] == 0;
        if !keep {
            skip[k] -= 1;
            skipped[k] += 1;
        }
        keep
    });
    (removed, skipped)
}

/// One terminal's events not yet taken.
#[derive(Default)]
struct Slot {
    /// In arrival order; each kind within its cap.
    events: Vec<TermEvent>,
    /// How many of `events` are of each kind.
    counts: [usize; Kind::COUNT],
    /// What was dropped since the last take.
    dropped: Drops,
    /// Overflow not yet in a warning.
    unreported: usize,
    /// When this terminal's last overflow warning was due.
    last_warn: Option<Instant>,
}

impl Slot {
    /// Adds `overflowed` to the overflow no warning has reported yet and
    /// returns it, with a restart of the rate limit, if a warning is due at
    /// `now`: the first one for the terminal, or one [`WARN_EVERY`] after
    /// the last. Allocation-free, and what a take does under the lock; the
    /// log call itself is outside it.
    fn warn_due(&mut self, overflowed: usize, now: Instant) -> Option<usize> {
        self.unreported += overflowed;
        if self.unreported == 0
            || self
                .last_warn
                .is_some_and(|at| now.saturating_duration_since(at) < WARN_EVERY)
        {
            return None;
        }
        self.last_warn = Some(now);
        Some(mem::take(&mut self.unreported))
    }
}

/// Every terminal's pending slot, shared by the sink (which merges) and the
/// router (which takes). See the module doc.
#[derive(Default)]
pub(crate) struct PendingEvents {
    slots: Mutex<HashMap<TerminalId, Slot>>,
}

impl PendingEvents {
    /// Merges a batch of terminal `t`'s events into its slot. Returns
    /// whether the slot went from empty to pending: the caller then sends
    /// the router one wake for `t`.
    pub(crate) fn merge(&self, t: TerminalId, mut ev: Vec<TermEvent>) -> bool {
        if ev.is_empty() {
            return false;
        }
        // Outside the lock, the batch is cut to each kind's cap on its own
        // (reports: coalesced by id), so the merge below is bounded however
        // large the batch is.
        let mut counts = [0_usize; Kind::COUNT];
        for e in &ev {
            counts[Kind::of(e) as usize] += 1;
        }
        let mut over = [0_usize; Kind::COUNT];
        for k in Kind::ALL {
            if k != Kind::Report {
                let i = k as usize;
                over[i] = counts[i].saturating_sub(k.cap());
                counts[i] -= over[i];
            }
        }
        let surviving = if counts[Kind::Report as usize] > 0 {
            surviving_reports(&ev)
        } else {
            Surviving {
                kept: Vec::new(),
                capped: 0,
            }
        };
        counts[Kind::Report as usize] = surviving.kept.len();
        let (gone, skipped) = cut(&mut ev, over, |i, _| !surviving.kept.contains(&i));
        let mut dropped = Drops::default();
        dropped.add_skipped(skipped);
        dropped.overflowed += surviving.capped;
        dropped.coalesced += gone - surviving.capped;
        // The batch's reports, once, for the slot's reports to be compared
        // with (at most `MAX_RECORDS`).
        let batch_reports: Vec<&StatusReport> = if counts[Kind::Report as usize] > 0 {
            ev.iter()
                .filter_map(|e| match e {
                    TermEvent::ProgramStatus(r) => Some(r),
                    _ => None,
                })
                .collect()
        } else {
            Vec::new()
        };

        let mut slots = self.slots.lock();
        let slot = slots.entry(t).or_default();
        let was_empty = slot.events.is_empty();
        // What the slot holds is older than the batch: it gives way first.
        // A pending report the batch supersedes goes (one scan); then the
        // oldest of each kind over its cap.
        let (superseded, _) = cut(&mut slot.events, [0; Kind::COUNT], |_, r| {
            batch_reports.iter().any(|n| n.supersedes(r))
        });
        slot.counts[Kind::Report as usize] -= superseded;
        dropped.coalesced += superseded;
        for k in Kind::ALL {
            let i = k as usize;
            over[i] = (slot.counts[i] + counts[i]).saturating_sub(k.cap());
            slot.counts[i] += counts[i] - over[i];
        }
        let (_, skipped) = cut(&mut slot.events, over, |_, _| false);
        dropped.add_skipped(skipped);
        drop(batch_reports);
        slot.events.append(&mut ev);
        slot.dropped.add(dropped);
        was_empty
    }

    /// Takes terminal `t`'s pending events into `out` (cleared first), in
    /// arrival order, leaving its slot empty with `out`'s old capacity.
    /// Returns what was dropped since the last take. Overflow is logged
    /// here, outside the lock, at most once per terminal per [`WARN_EVERY`].
    pub(crate) fn take(&self, t: TerminalId, out: &mut Vec<TermEvent>) -> Drops {
        let (dropped, warn) = self.take_at(t, out, Instant::now());
        if let Some(overflowed) = warn {
            tracing::warn!(
                terminal = t.get(),
                overflowed,
                kept = out.len(),
                "a terminal's events overflowed their caps and were dropped"
            );
        }
        if dropped.coalesced > 0 {
            tracing::trace!(
                terminal = t.get(),
                coalesced = dropped.coalesced,
                "a terminal's events were coalesced"
            );
        }
        dropped
    }

    /// [`take`](Self::take) at time `now`, returning the overflow a warning
    /// is due for instead of logging it.
    fn take_at(
        &self,
        t: TerminalId,
        out: &mut Vec<TermEvent>,
        now: Instant,
    ) -> (Drops, Option<usize>) {
        out.clear();
        let mut slots = self.slots.lock();
        let Some(slot) = slots.get_mut(&t) else {
            return (Drops::default(), None);
        };
        mem::swap(&mut slot.events, out);
        slot.counts = [0; Kind::COUNT];
        let dropped = mem::take(&mut slot.dropped);
        let warn = slot.warn_due(dropped.overflowed, now);
        (dropped, warn)
    }

    /// Removes terminal `t`'s slot: it has exited. The slot's events are
    /// dropped after the lock is released.
    pub(crate) fn remove(&self, t: TerminalId) {
        if let Some(overflowed) = self.remove_slot(t) {
            tracing::warn!(
                terminal = t.get(),
                overflowed,
                "a terminal's events overflowed their caps and were dropped"
            );
        }
    }

    /// [`remove`](Self::remove), returning the overflow a warning is due for
    /// instead of logging it: what no warning reported yet, plus what was
    /// merged but not yet taken.
    fn remove_slot(&self, t: TerminalId) -> Option<usize> {
        let slot = self.slots.lock().remove(&t)?;
        let overflowed = slot.unreported + slot.dropped.overflowed;
        drop(slot);
        (overflowed > 0).then_some(overflowed)
    }

    /// Whether terminal `t` has a slot.
    #[cfg(test)]
    pub(crate) fn holds(&self, t: TerminalId) -> bool {
        self.slots.lock().contains_key(&t)
    }
}

#[cfg(test)]
mod tests;
