//! The walk over one batch of events before it joins a slot: which bells
//! and reports survive on their own, and the cut to each kind's cap.

use jetty_term::{TermEvent, separates_bells, separates_reports};

use super::{Drops, Kind};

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
pub(super) fn cut(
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
pub(super) struct Cut {
    /// How many events of each kind it keeps.
    pub(super) counts: [usize; Kind::COUNT],
    /// What the cut dropped.
    pub(super) dropped: Drops,
    /// See [`Survivors::leading_reports`].
    pub(super) leading_reports: usize,
    /// See [`Survivors::leads_with_bell`].
    pub(super) leads_with_bell: bool,
}

/// Cuts `ev` to each kind's cap on its own, bells and reports after they
/// coalesce, so a merge of it is bounded however large it is.
pub(super) fn cut_batch(ev: &mut Vec<TermEvent>) -> Cut {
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
