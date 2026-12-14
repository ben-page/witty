//! Each terminal's events not yet applied by the router: one bounded
//! pending slot per terminal, and one router wake per empty-to-pending
//! change (standards §1.4: a terminal that floods events must not grow the
//! router's inbox or delay every window).
//!
//! What a slot keeps, whatever arrives: the newest title (a `ResetTitle`
//! counts as a title), the newest folder, the newest 64 bells, 256 shell
//! marks, 64 notifications, 64 status reports and 256 of any other kind. Of a
//! kind over its cap the newest survive, each where it arrived, so a
//! single-value kind sits at its newest place (`[Cwd a, mark, Cwd b]` leaves
//! `[mark, Cwd b]`). When no kind repeats and none is over its cap, nothing is
//! dropped or reordered.
//!
//! Bells and status reports coalesce only where the status engine cannot
//! tell the difference (#340), by jetty-term's two rules, applied to what the
//! slot holds followed by the batch as to one sequence (so within a batch and
//! across the slot's end and the batch's start alike):
//! - A report supersedes an older one ([`StatusReport::supersedes`]: the
//!   engine keeps one record per id and replaces it wholesale; a clear and a
//!   non-clear never supersede each other) unless a bell or notification
//!   lies between them ([`separates_reports`]): each can set attention by
//!   the records the older report leaves. The newer report keeps its own
//!   arrival place.
//! - A bell replaces an older bell unless a report lies between them
//!   ([`separates_bells`]), and sits at its own, newer place.
//!
//! Neither rule undoes the other: a bell goes only when no report follows it
//! before the next bell, and a report only when no separator follows it
//! before its superseder. So a flood on one id, or of bells, with nothing
//! parting it keeps one event and evicts nothing else. A flood whose
//! separators part it (`report, bell, report, bell, …`) coalesces nothing:
//! its bells and reports are bounded only by their caps, which drop the
//! oldest, a report of any id. Short of a cap, the engine ends the same for
//! what a take returns as for every event merged.
//!
//! What a slot drops is counted in two kinds. Coalescing is normal: a
//! replaced title, folder or bell, or a superseded report loses nothing the
//! router would have kept. Overflow is real loss: bells, marks, reports,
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
use jetty_term::{TermEvent, separates_bells, separates_reports};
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

    /// The most events of this kind a slot keeps, after bells and reports
    /// coalesce (see the module doc).
    const fn cap(self) -> usize {
        match self {
            Kind::Title | Kind::Folder => 1,
            Kind::Mark | Kind::Other => 256,
            Kind::Bell | Kind::Notification => 64,
            Kind::Report => MAX_RECORDS,
        }
    }

    /// Whether dropping an event of this kind over its cap is real loss.
    /// The newest title and folder replace the older ones: nothing is lost.
    /// Bells and reports over their caps are those coalescing left apart, so
    /// each is lost; a bell or report coalesced is counted apart by `merge`.
    const fn overflows(self) -> bool {
        !matches!(self, Kind::Title | Kind::Folder)
    }
}

// The slot keeps at least the bells and reports one batch hands it, so a batch
// alone never overflows the slot (#340).
const _: () = assert!(
    Kind::Bell.cap() >= jetty_term::MAX_BATCH_BELLS,
    "the slot's bell cap must cover the batch's"
);
const _: () = assert!(
    jetty_term::MAX_BATCH_STATUS_REPORTS <= MAX_RECORDS,
    "the batch must keep no more reports than the slot's cap"
);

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

/// What survives of a batch's bells and reports on its own, by the module
/// doc's rules, and what it needs from the slot it joins.
#[derive(Default)]
struct Survivors {
    /// The indices of the reports kept, newest first: the newest
    /// [`MAX_RECORDS`] that no later report of their part supersedes.
    reports: Vec<usize>,
    /// Distinct reports lost over the cap (each with its repeats, which are
    /// coalesced into it): the oldest ones.
    reports_capped: usize,
    /// The indices of the bells kept, newest first: the newest 64 that no
    /// later bell replaces.
    bells: Vec<usize>,
    /// Bells lost over the cap: the oldest ones.
    bells_capped: usize,
    /// How many of the reports kept come before the batch's first bell or
    /// notification: only they may supersede a report in the slot.
    leading_reports: usize,
    /// The batch has a bell before any report: it replaces the slot's last
    /// bell when no report follows that bell.
    leads_with_bell: bool,
}

/// Which of `events`' bells and reports survive. One walk from the newest;
/// it allocates only for a batch with bells or reports. A report is compared
/// with the distinct reports of its own part (the reports up to the next bell
/// or notification), so the walk is bounded by the batch's reports
/// (jetty-term's `EventBatch` keeps at most `MAX_RECORDS` of them).
fn survivors(events: &[TermEvent]) -> Survivors {
    let mut s = Survivors::default();
    // The index of the batch's first bell or notification.
    let mut first_separator = events.len();
    // The distinct reports, kept or capped, of the part walked so far.
    let mut part: Vec<usize> = Vec::new();
    // The next bell or report after the event walked is a bell.
    let mut bell_follows = false;
    for (i, e) in events.iter().enumerate().rev() {
        if separates_reports(e) {
            part.clear();
            first_separator = i;
        }
        if separates_bells(e) {
            bell_follows = false;
        }
        match e {
            TermEvent::ProgramStatus(r) => {
                let superseded = part
                    .iter()
                    .any(|&j| matches!(&events[j], TermEvent::ProgramStatus(n) if n.supersedes(r)));
                if superseded {
                    continue;
                }
                part.push(i);
                if s.reports.len() < Kind::Report.cap() {
                    s.reports.push(i);
                } else {
                    s.reports_capped += 1;
                }
            }
            TermEvent::Bell => {
                if !bell_follows {
                    if s.bells.len() < Kind::Bell.cap() {
                        s.bells.push(i);
                    } else {
                        s.bells_capped += 1;
                    }
                }
                bell_follows = true;
            }
            _ => {}
        }
    }
    s.leading_reports = s
        .reports
        .iter()
        .rev()
        .take_while(|&&i| i < first_separator)
        .count();
    s.leads_with_bell = bell_follows;
    s
}

/// Removes from `events` those `gone` names (by index and event), then the
/// first (oldest) `skip[k]` remaining events of each kind `k`, keeping the
/// order of the rest. Returns how many `gone` and the skips removed, each by
/// kind.
fn cut(
    events: &mut Vec<TermEvent>,
    mut skip: [usize; Kind::COUNT],
    mut gone: impl FnMut(usize, &TermEvent) -> bool,
) -> ([usize; Kind::COUNT], [usize; Kind::COUNT]) {
    let mut removed = [0; Kind::COUNT];
    let mut skipped = [0; Kind::COUNT];
    let mut at = 0;
    events.retain(|ev| {
        let i = at;
        at += 1;
        let k = Kind::of(ev) as usize;
        if gone(i, ev) {
            removed[k] += 1;
            return false;
        }
        let keep = skip[k] == 0;
        if !keep {
            skip[k] -= 1;
            skipped[k] += 1;
        }
        keep
    });
    (removed, skipped)
}

/// Whether the next index in `kept` (ascending from its end) is `i`; it is
/// then taken off. A forward walk over the indices `kept` was built from,
/// newest first, so the lookup is constant.
fn take_next(kept: &mut Vec<usize>, i: usize) -> bool {
    let next = kept.last() == Some(&i);
    if next {
        kept.pop();
    }
    next
}

/// A batch cut to the caps on its own, ready to join a slot.
struct Cut {
    /// How many events of each kind it keeps.
    counts: [usize; Kind::COUNT],
    /// What the cut dropped.
    dropped: Drops,
    /// See [`Survivors::leading_reports`].
    leading_reports: usize,
    /// See [`Survivors::leads_with_bell`].
    leads_with_bell: bool,
}

/// Cuts `ev` to each kind's cap on its own, bells and reports after they
/// coalesce, so a merge of it is bounded however large it is.
fn cut_batch(ev: &mut Vec<TermEvent>) -> Cut {
    let mut counts = [0_usize; Kind::COUNT];
    for e in ev.iter() {
        counts[Kind::of(e) as usize] += 1;
    }
    let mut over = [0_usize; Kind::COUNT];
    for k in Kind::ALL {
        if !matches!(k, Kind::Bell | Kind::Report) {
            let i = k as usize;
            over[i] = counts[i].saturating_sub(k.cap());
            counts[i] -= over[i];
        }
    }
    let mut s = if counts[Kind::Bell as usize] + counts[Kind::Report as usize] > 0 {
        survivors(ev)
    } else {
        Survivors::default()
    };
    counts[Kind::Bell as usize] = s.bells.len();
    counts[Kind::Report as usize] = s.reports.len();
    let (gone, skipped) = cut(ev, over, |i, e| match e {
        TermEvent::Bell => !take_next(&mut s.bells, i),
        TermEvent::ProgramStatus(_) => !take_next(&mut s.reports, i),
        _ => false,
    });
    let mut dropped = Drops::default();
    dropped.add_skipped(skipped);
    dropped.overflowed += s.reports_capped + s.bells_capped;
    dropped.coalesced += gone[Kind::Report as usize] - s.reports_capped;
    dropped.coalesced += gone[Kind::Bell as usize] - s.bells_capped;
    Cut {
        counts,
        dropped,
        leading_reports: s.leading_reports,
        leads_with_bell: s.leads_with_bell,
    }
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
        // Outside the lock, the batch is cut to each kind's cap on its own,
        // so the merge below is bounded however large the batch is.
        let Cut {
            counts,
            mut dropped,
            leading_reports,
            leads_with_bell,
        } = cut_batch(&mut ev);
        // The reports before the batch's first bell or notification, once,
        // for the slot's reports to be compared with (at most `MAX_RECORDS`).
        let leading: Vec<&StatusReport> = if leading_reports > 0 {
            ev.iter()
                .filter_map(|e| match e {
                    TermEvent::ProgramStatus(r) => Some(r),
                    _ => None,
                })
                .take(leading_reports)
                .collect()
        } else {
            Vec::new()
        };

        let mut slots = self.slots.lock();
        let slot = slots.entry(t).or_default();
        let was_empty = slot.events.is_empty();
        // What the slot holds is older than the batch: it gives way first,
        // by the module doc's rules across the slot's end. A report the
        // batch's leading reports supersede goes unless a separator follows
        // it in the slot; the slot's last bell goes if the batch leads with a
        // bell and no report follows it. Then the oldest of each kind over
        // its cap. Every scan is over the slot, which its caps bound.
        let after = slot
            .events
            .iter()
            .rposition(separates_reports)
            .map_or(0, |i| i + 1);
        let unparted_bell = if leads_with_bell {
            slot.events
                .iter()
                .rposition(|e| matches!(e, TermEvent::Bell) || separates_bells(e))
                .filter(|&i| matches!(slot.events.get(i), Some(TermEvent::Bell)))
        } else {
            None
        };
        if (after < slot.events.len() && !leading.is_empty()) || unparted_bell.is_some() {
            let (gone, _) = cut(&mut slot.events, [0; Kind::COUNT], |i, e| match e {
                TermEvent::ProgramStatus(r) => {
                    i >= after && leading.iter().any(|n| n.supersedes(r))
                }
                TermEvent::Bell => Some(i) == unparted_bell,
                _ => false,
            });
            for k in [Kind::Bell, Kind::Report] {
                slot.counts[k as usize] -= gone[k as usize];
                dropped.coalesced += gone[k as usize];
            }
        }
        let mut over = [0_usize; Kind::COUNT];
        for k in Kind::ALL {
            let i = k as usize;
            over[i] = (slot.counts[i] + counts[i]).saturating_sub(k.cap());
            slot.counts[i] += counts[i] - over[i];
        }
        let (_, skipped) = cut(&mut slot.events, over, |_, _| false);
        dropped.add_skipped(skipped);
        drop(leading);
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
