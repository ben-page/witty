use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::unbounded;
use jetty_core::{
    MarkKind, NotifySource, ReportState, ShellMark, StatusReport, TerminalId, TerminalNotification,
};
use jetty_term::{TermEvent, separates_bells, separates_reports};

use super::*;

fn mark(i: i32) -> TermEvent {
    TermEvent::Shell(ShellMark {
        kind: MarkKind::CommandEnd { exit: Some(i) },
        nonce: None,
    })
}

fn note(i: usize) -> TermEvent {
    let n = TerminalNotification::new(NotifySource::Osc9, None, &format!("n{i}"), None, None);
    TermEvent::Notification(n.unwrap_or_else(|| panic!("notification {i}")))
}

fn report(i: usize) -> TermEvent {
    TermEvent::ProgramStatus(StatusReport {
        state: ReportState::Working,
        id: Some(format!("r{i}")),
        app: None,
        title: None,
        msg: None,
    })
}

/// A report for `id` in `state`, told apart by `n` (its message).
fn rep(id: Option<&str>, state: ReportState, n: u8) -> TermEvent {
    TermEvent::ProgramStatus(StatusReport {
        state,
        id: id.map(str::to_owned),
        app: None,
        title: None,
        msg: Some(n.to_string()),
    })
}

fn cwd(s: &str) -> TermEvent {
    TermEvent::Cwd {
        host: String::new(),
        path: s.to_owned(),
    }
}

fn taken(p: &PendingEvents, t: TerminalId) -> (Vec<TermEvent>, Drops) {
    let mut out = Vec::new();
    let dropped = p.take(t, &mut out);
    (out, dropped)
}

/// What a take dropped: `coalesced` replaced, `overflowed` lost.
/// Merges `n` marks over the mark cap.
fn flood(p: &PendingEvents, t: TerminalId, n: i32) {
    p.merge(t, (0..256 + n).map(mark).collect());
}

fn drops(coalesced: usize, overflowed: usize) -> Drops {
    Drops {
        coalesced,
        overflowed,
    }
}

#[test]
fn a_flood_keeps_one_bell_and_the_newest_of_each() {
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    let mut first = vec![TermEvent::Title("a".to_owned()), cwd("x")];
    first.extend(std::iter::repeat_n(TermEvent::Bell, 100_000));
    first.extend((0..150).map(mark));
    first.extend((0..40).map(report));
    let mut second = vec![TermEvent::Title("b".to_owned())];
    second.extend((0..70).map(note));
    second.push(cwd("y"));
    second.extend((150..300).map(mark));
    second.extend((40..70).map(report));
    second.extend([TermEvent::ResetTitle, cwd("z")]);

    assert!(p.merge(t, first), "the first batch wakes the router");
    assert!(!p.merge(t, second), "the second joins the pending slot");
    let (got, dropped) = taken(&p, t);

    // One bell, at the newest bell's place; the newest 256 marks, 64
    // reports and 64 notifications; the title ends reset; the newest
    // folder. Everything keeps its arrival order.
    let mut want = vec![TermEvent::Bell];
    want.extend((44..150).map(mark));
    want.extend((6..40).map(report));
    want.extend((0..70).skip(6).map(note));
    want.extend((150..300).map(mark));
    want.extend((40..70).map(report));
    want.extend([TermEvent::ResetTitle, cwd("z")]);
    assert_eq!(got.len(), want.len());
    assert_eq!(got, want);
    // Coalesced: 99,999 bells, 2 titles, 2 folders. Overflowed: 44 marks,
    // 6 reports, 6 notifications.
    assert_eq!(dropped, drops(99_999 + 2 + 2, 44 + 6 + 6));

    // A single-value kind that repeats survives at its newest place,
    // within a batch and across batches.
    assert!(p.merge(t, vec![cwd("a"), mark(1), cwd("b")]));
    assert_eq!(taken(&p, t), (vec![mark(1), cwd("b")], drops(1, 0)));
    assert!(p.merge(t, vec![cwd("a")]));
    assert!(!p.merge(t, vec![mark(1), cwd("b")]));
    assert_eq!(taken(&p, t), (vec![mark(1), cwd("b")], drops(1, 0)));
}

/// The status engine keeps a record per id, and a newer report replaces
/// only its own id's record: a flood on one id must not evict another's.
#[test]
fn a_report_flood_on_one_id_keeps_the_other_ids() {
    use ReportState::{Clear, Working};
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    let mut flood = vec![rep(Some("a"), Working, 0)];
    flood.extend((0..100).map(|i| rep(Some("b"), Working, i)));
    assert!(p.merge(t, flood));
    assert_eq!(
        taken(&p, t),
        (
            vec![rep(Some("a"), Working, 0), rep(Some("b"), Working, 99)],
            drops(99, 0)
        )
    );

    // The same across batches, and for reports with no id.
    assert!(p.merge(t, vec![rep(None, Working, 1), rep(Some("a"), Working, 0)]));
    for i in 2..100 {
        assert!(!p.merge(t, vec![rep(None, Working, i)]));
    }
    assert_eq!(
        taken(&p, t),
        (
            vec![rep(Some("a"), Working, 0), rep(None, Working, 99)],
            drops(98, 0)
        )
    );

    // A clear is never superseded by a later report for its id: it
    // removes a whole subtree. A repeated clear is.
    assert!(p.merge(
        t,
        vec![
            rep(Some("x"), Working, 0),
            rep(Some("x"), Clear, 0),
            rep(Some("x"), Working, 1),
        ]
    ));
    assert!(!p.merge(
        t,
        vec![rep(Some("x"), Clear, 1), rep(Some("x"), Working, 2)]
    ));
    assert_eq!(
        taken(&p, t),
        (
            vec![rep(Some("x"), Clear, 1), rep(Some("x"), Working, 2)],
            drops(3, 0)
        )
    );
}

#[test]
fn every_kind_indexes_its_own_slot() {
    for (i, k) in Kind::ALL.into_iter().enumerate() {
        assert_eq!(k as usize, i, "{k:?} sits at its discriminant");
    }
    assert_eq!(Kind::COUNT, Kind::ALL.len());
    let evs = [
        (TermEvent::Bell, Kind::Bell),
        (TermEvent::Title(String::new()), Kind::Title),
        (TermEvent::ResetTitle, Kind::Title),
        (cwd("x"), Kind::Folder),
        (mark(0), Kind::Mark),
        (report(0), Kind::Report),
        (note(0), Kind::Notification),
    ];
    for (ev, k) in &evs {
        assert_eq!(Kind::of(ev), *k, "{ev:?}");
    }
}

/// A replaced title, folder or bell is normal; bells, marks, reports and
/// notifications over their caps are real loss, counted apart.
#[test]
fn overflow_is_counted_apart_from_coalescing() {
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    // 2 bells and 2 titles and 2 folders coalesce; 300 marks overflow
    // by 44.
    let mut batch = vec![TermEvent::Bell, TermEvent::Bell, cwd("a"), cwd("b")];
    batch.extend([TermEvent::Title("a".into()), TermEvent::Title("b".into())]);
    batch.extend((0..300).map(mark));
    assert!(p.merge(t, batch));
    assert_eq!(taken(&p, t).1, drops(3, 44));

    // 70 distinct reports: 6 overflow. Repeating one id's report
    // coalesces.
    let mut batch: Vec<TermEvent> = (0..70).map(report).collect();
    batch.extend([report(69), report(69)]);
    assert!(p.merge(t, batch));
    assert_eq!(taken(&p, t).1, drops(2, 6));

    // Across batches: 64 pending reports, then 10 new ones, one a
    // repeat.
    assert!(p.merge(t, (0..64).map(report).collect()));
    assert!(!p.merge(t, (60..70).map(report).collect()));
    assert_eq!(taken(&p, t).1, drops(4, 6));

    // 70 notifications: 6 overflow.
    assert!(p.merge(t, (0..70).map(note).collect()));
    assert_eq!(taken(&p, t).1, drops(0, 6));
}

#[test]
fn overflow_warns_once_per_interval_per_terminal() {
    let p = PendingEvents::default();
    let (a, b) = (TerminalId::from(1), TerminalId::from(2));
    let t0 = Instant::now();
    let at = |s: u64| t0 + Duration::from_secs(s);
    let mut out = Vec::new();

    // Coalescing alone never warns.
    p.merge(a, vec![TermEvent::Bell, TermEvent::Bell]);
    assert_eq!(p.take_at(a, &mut out, at(0)), (drops(1, 0), None));
    // The first overflow warns at once, with its count.
    flood(&p, a, 5);
    assert_eq!(p.take_at(a, &mut out, at(1)), (drops(0, 5), Some(5)));
    // Within the interval it stays quiet, but is not forgotten.
    flood(&p, a, 3);
    assert_eq!(p.take_at(a, &mut out, at(2)), (drops(0, 3), None));
    flood(&p, a, 4);
    assert_eq!(p.take_at(a, &mut out, at(10)), (drops(0, 4), None));
    // A take with no overflow after the interval has nothing to report
    // until some arrives; then the warning carries the quiet counts.
    assert_eq!(p.take_at(a, &mut out, at(30)), (Drops::default(), Some(7)));
    assert_eq!(p.take_at(a, &mut out, at(31)), (Drops::default(), None));
    // The interval's exact end: 10 s after the last warning (at 30 s)
    // warns, 1 ns short of it does not.
    flood(&p, a, 1);
    let short = at(30) + Duration::from_nanos(9_999_999_999);
    assert_eq!(p.take_at(a, &mut out, short), (drops(0, 1), None));
    flood(&p, a, 1);
    assert_eq!(
        p.take_at(a, &mut out, at(30) + WARN_EVERY),
        (drops(0, 1), Some(2))
    );
    // Another terminal has its own limit.
    flood(&p, b, 2);
    assert_eq!(p.take_at(b, &mut out, at(3)), (drops(0, 2), Some(2)));
}

/// The newest bell's place wins across batches, as within one.
#[test]
fn a_bell_across_batches_sits_at_its_newest_place() {
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    assert!(p.merge(t, vec![TermEvent::Bell, mark(1)]));
    assert!(!p.merge(t, vec![TermEvent::Bell]));
    assert_eq!(taken(&p, t), (vec![mark(1), TermEvent::Bell], drops(1, 0)));
}

/// A clear removes the id's subtree, so it never lets a report for a
/// parent or a child go that the engine would have applied.
#[test]
fn a_parent_clear_keeps_the_reports_around_it() {
    use ReportState::{Clear, Working};
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    let (parent, child) = (Some("p"), Some("p/c"));

    // The child's report after the clear supersedes the one before it
    // (same id); the parent's clear between them stays.
    assert!(p.merge(
        t,
        vec![
            rep(child, Working, 1),
            rep(parent, Clear, 2),
            rep(child, Working, 3),
        ]
    ));
    assert_eq!(
        taken(&p, t),
        (
            vec![rep(parent, Clear, 2), rep(child, Working, 3)],
            drops(1, 0)
        )
    );

    // Across batches: the child's later report supersedes its earlier
    // one (the engine replaces a record by id), but the parent's clear
    // supersedes nothing of the child's and is superseded by no child's
    // report.
    assert!(p.merge(t, vec![rep(child, Working, 1), rep(parent, Working, 2)]));
    assert!(!p.merge(t, vec![rep(parent, Clear, 3)]));
    assert!(!p.merge(t, vec![rep(child, Clear, 4), rep(child, Working, 5)]));
    assert_eq!(
        taken(&p, t),
        (
            vec![
                rep(parent, Working, 2),
                rep(parent, Clear, 3),
                rep(child, Clear, 4),
                rep(child, Working, 5),
            ],
            drops(1, 0)
        )
    );

    // A report for the parent itself after its clear is kept after it.
    assert!(p.merge(t, vec![rep(parent, Clear, 1), rep(parent, Working, 2)]));
    assert!(!p.merge(t, vec![rep(parent, Clear, 3)]));
    assert_eq!(
        taken(&p, t),
        (
            vec![rep(parent, Working, 2), rep(parent, Clear, 3)],
            drops(1, 0)
        )
    );
}

/// Repeats of a report coalesce; only a distinct report over the cap is
/// lost.
#[test]
fn repeated_reports_over_the_cap_are_not_overflow() {
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    let rounds = |ids: usize| -> Vec<TermEvent> {
        (0..100)
            .flat_map(|n| {
                (0..ids).map(move |i| rep(Some(&format!("id{i}")), ReportState::Working, n))
            })
            .collect()
    };
    // 64 ids, 100 reports each: every older report repeats a kept id.
    assert!(p.merge(t, rounds(64)));
    let (got, d) = taken(&p, t);
    assert_eq!((got.len(), d), (64, drops(64 * 99, 0)));
    // 65 ids: the oldest distinct id is lost, with its repeats.
    assert!(p.merge(t, rounds(65)));
    let (got, d) = taken(&p, t);
    assert_eq!((got.len(), d), (64, drops(64 * 99 + 99, 1)));
    assert!(!got.contains(&rep(Some("id0"), ReportState::Working, 99)));
}

#[test]
fn nothing_is_reordered_when_no_kind_repeats() {
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    let first = vec![note(0), mark(0), cwd("x")];
    let second = vec![report(0), TermEvent::Bell, TermEvent::Title("t".to_owned())];
    let mut want = first.clone();
    want.extend(second.clone());
    assert!(p.merge(t, first));
    assert!(!p.merge(t, second));
    assert_eq!(taken(&p, t), (want, Drops::default()));
    assert_eq!(taken(&p, t), (Vec::new(), Drops::default()), "taken once");
}

#[test]
fn events_merged_during_a_take_are_applied_once() {
    const N: i32 = 20_000;
    let p = Arc::new(PendingEvents::default());
    let t = TerminalId::from(1);
    let (tx, rx) = unbounded();
    let reader = {
        let p = Arc::clone(&p);
        thread::spawn(move || {
            for i in 0..N {
                if p.merge(t, vec![mark(i)]) {
                    tx.send(()).unwrap_or_else(|e| panic!("send: {e}"));
                }
            }
        })
    };
    let exit = |ev: TermEvent| match ev {
        TermEvent::Shell(ShellMark {
            kind: MarkKind::CommandEnd { exit: Some(i) },
            ..
        }) => i,
        other => panic!("not a mark: {other:?}"),
    };
    let (mut seen, mut dropped, mut out) = (Vec::new(), 0, Vec::new());
    while seen.len() + dropped < N as usize {
        // A liveness bound, not a timing assertion: a lost wake would
        // leave events pending with nobody told.
        rx.recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|e| panic!("a wake for every empty-to-pending change: {e}"));
        let d = p.take(t, &mut out);
        dropped += d.coalesced + d.overflowed;
        assert!(!out.is_empty(), "every wake finds events");
        seen.extend(out.drain(..).map(exit));
    }
    reader.join().unwrap_or_else(|_| panic!("reader panicked"));
    assert_eq!(seen.len() + dropped, N as usize);
    assert!(
        seen.windows(2).all(|w| w[0] < w[1]),
        "each event once, in order"
    );
    assert!(rx.try_recv().is_err(), "no wake left over");
    assert_eq!(taken(&p, t), (Vec::new(), Drops::default()));
}

#[test]
fn a_removed_slot_holds_nothing() {
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    assert!(p.merge(t, vec![TermEvent::Bell]));
    p.remove(t);
    assert!(!p.holds(t));
    assert_eq!(taken(&p, t), (Vec::new(), Drops::default()));
}

#[test]
fn a_removed_slot_reports_overflow_not_yet_taken_or_warned() {
    let p = PendingEvents::default();
    let (a, b) = (TerminalId::from(1), TerminalId::from(2));
    let mut out = Vec::new();
    let now = Instant::now();
    // Overflow merged and never taken.
    flood(&p, a, 5);
    assert_eq!(p.remove_slot(a), Some(5));
    // Overflow taken but its warning withheld (inside the interval),
    // plus more merged since.
    flood(&p, b, 2);
    assert_eq!(p.take_at(b, &mut out, now), (drops(0, 2), Some(2)));
    flood(&p, b, 3);
    assert_eq!(p.take_at(b, &mut out, now), (drops(0, 3), None));
    flood(&p, b, 4);
    assert_eq!(p.remove_slot(b), Some(7));
    // Coalescing alone, and an unknown terminal, warn of nothing.
    p.merge(a, vec![TermEvent::Bell, TermEvent::Bell]);
    assert_eq!(p.remove_slot(a), None);
    assert_eq!(p.remove_slot(a), None);
}

/// A Working report for `a`, told apart by `n`.
fn wa(n: u8) -> TermEvent {
    rep(Some("a"), ReportState::Working, n)
}

/// Merges `first`, then `second`, and takes the slot.
fn merged(first: Vec<TermEvent>, second: Vec<TermEvent>) -> (Vec<TermEvent>, Drops) {
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    p.merge(t, first);
    p.merge(t, second);
    taken(&p, t)
}

/// A bell or notification parts two reports for coalescing (#340): the
/// status engine reads the records the older one leaves before the newer
/// one replaces them. Between a slot and a batch as within one.
#[test]
fn a_bell_or_notification_parts_reports_within_and_across_batches() {
    let bell = TermEvent::Bell;
    let want = vec![wa(0), bell.clone(), wa(1)];
    assert_eq!(
        merged(vec![wa(0), bell.clone()], vec![wa(1)]),
        (want.clone(), Drops::default())
    );
    assert_eq!(merged(want.clone(), Vec::new()), (want, Drops::default()));
    let want = vec![wa(0), note(0), wa(1)];
    assert_eq!(
        merged(vec![wa(0)], vec![note(0), wa(1)]),
        (want.clone(), Drops::default())
    );
    assert_eq!(merged(want.clone(), Vec::new()), (want, Drops::default()));
    // With nothing between them, the newer report still supersedes.
    assert_eq!(merged(vec![wa(0)], vec![wa(1)]), (vec![wa(1)], drops(1, 0)));
}

/// A report parts two bells: whether a bell sets attention depends on the
/// records the reports before it leave.
#[test]
fn a_report_parts_bells_within_and_across_batches() {
    let want = vec![TermEvent::Bell, wa(0), TermEvent::Bell];
    assert_eq!(
        merged(vec![TermEvent::Bell, wa(0)], vec![TermEvent::Bell]),
        (want.clone(), Drops::default())
    );
    assert_eq!(merged(want.clone(), Vec::new()), (want, Drops::default()));
}

/// Bells that reports part each take a place, so a flood of them is bounded
/// by the bell cap, the oldest lost; so are the reports, by theirs.
#[test]
fn bells_parted_by_reports_overflow_at_the_cap() {
    const ROUNDS: usize = 200;
    let round = |i| [TermEvent::Bell, report(i)];
    let want: Vec<TermEvent> = (ROUNDS - 64..ROUNDS).flat_map(round).collect();
    let lost = drops(0, 2 * (ROUNDS - 64));
    // In one batch.
    assert_eq!(
        merged((0..ROUNDS).flat_map(round).collect(), Vec::new()),
        (want.clone(), lost)
    );
    // A batch per round.
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    for i in 0..ROUNDS {
        p.merge(t, round(i).to_vec());
    }
    assert_eq!(taken(&p, t), (want, lost));
}

/// The events the coalescing property draws its sequences from: Task 6's
/// alphabet in jetty-term's `batch/tests.rs`.
fn alphabet() -> [TermEvent; 7] {
    use ReportState::{Clear, Done, Working};
    let report = |id: &str, state| {
        TermEvent::ProgramStatus(StatusReport {
            state,
            id: Some(id.to_owned()),
            app: None,
            title: Some(format!("{state:?}({id})")),
            msg: Some(format!("{state:?}({id})")),
        })
    };
    [
        TermEvent::Bell,
        note(0),
        report("a", Working),
        report("a", Done),
        report("a", Clear),
        report("b", Working),
        // What `Event::Reset` produces: a report with no id.
        TermEvent::ProgramStatus(StatusReport {
            state: Clear,
            id: None,
            app: None,
            title: None,
            msg: None,
        }),
    ]
}

/// What the router gives the status engine for `event` (`router/commands.rs`).
fn status_input(event: &TermEvent) -> Option<jetty_core::StatusInput> {
    use jetty_core::StatusInput;
    match event {
        TermEvent::Bell => Some(StatusInput::Bell),
        TermEvent::Notification(n) => Some(StatusInput::Notification(n.status_text())),
        TermEvent::ProgramStatus(r) => Some(StatusInput::Report(r.clone())),
        _ => None,
    }
}

/// An engine with `inputs` applied.
fn engine(inputs: &[jetty_core::StatusInput]) -> jetty_core::StatusEngine {
    let mut engine = jetty_core::StatusEngine::new(jetty_core::StatusThresholds::default());
    for input in inputs {
        engine.apply(input.clone(), Duration::ZERO);
    }
    engine
}

/// The engines the coalescing property starts from, by name; a program has
/// the foreground in each.
fn pre_states() -> [(&'static str, jetty_core::StatusEngine); 3] {
    use ReportState::{Done, Working};
    use jetty_core::StatusInput::{ForegroundShell, Report};
    let a = |state| {
        Report(StatusReport {
            state,
            id: Some("a".to_owned()),
            app: None,
            title: None,
            msg: None,
        })
    };
    [
        ("no records", engine(&[ForegroundShell(false)])),
        (
            "a live Working(a)",
            engine(&[ForegroundShell(false), a(Working)]),
        ),
        (
            "a result record",
            engine(&[a(Done), ForegroundShell(true), ForegroundShell(false)]),
        ),
    ]
}

/// What the engine `pre` ends with after the router gives it `events`.
fn end_state<'a>(
    pre: &jetty_core::StatusEngine,
    events: impl IntoIterator<Item = &'a TermEvent>,
) -> (jetty_core::Status, Option<String>, Option<String>) {
    let mut engine = pre.clone();
    for input in events.into_iter().filter_map(status_input) {
        engine.apply(input, Duration::ZERO);
    }
    (
        engine.status(),
        engine.message().map(str::to_owned),
        engine.title().map(str::to_owned),
    )
}

/// What jetty-term's `EventBatch` keeps of `sequence` pushed whole, by the two
/// rules both apply under the caps (its `push` is crate-private, so this is a
/// local copy): a report supersedes an older report in its own part (no bell or
/// notification between); a bell replaces the last bell unless a report
/// follows that bell. The newer event sits at its own place.
fn reference_kept(sequence: &[TermEvent]) -> Vec<TermEvent> {
    let mut kept: Vec<TermEvent> = Vec::new();
    for e in sequence {
        match e {
            TermEvent::ProgramStatus(n) => {
                let part = kept
                    .iter()
                    .rposition(separates_reports)
                    .map_or(0, |i| i + 1);
                let mut at = 0;
                kept.retain(|k| {
                    let i = at;
                    at += 1;
                    !(i >= part && matches!(k, TermEvent::ProgramStatus(r) if n.supersedes(r)))
                });
            }
            TermEvent::Bell => {
                if let Some(b) = kept
                    .iter()
                    .rposition(|k| matches!(k, TermEvent::Bell))
                    .filter(|&b| !kept[b..].iter().any(separates_bells))
                {
                    kept.remove(b);
                }
            }
            _ => {}
        }
        kept.push(e.clone());
    }
    kept
}

/// The slot's coalescing, within a batch and across a slot and the next
/// batch, never changes what the status engine ends with (#340), and keeps
/// exactly what a batch of the whole sequence keeps.
#[test]
fn merging_in_any_split_never_changes_what_the_status_engine_ends_with() {
    const LONGEST: u32 = 5;
    let alphabet = alphabet();
    let pre_states = pre_states();
    let p = PendingEvents::default();
    let t = TerminalId::from(1);
    let (mut runs, mut sequence, mut out) = (0, Vec::new(), Vec::new());
    for len in 0..=LONGEST {
        for n in 0..alphabet.len().pow(len) {
            sequence.clear();
            let mut digits = n;
            for _ in 0..len {
                sequence.push(alphabet[digits % alphabet.len()].clone());
                digits /= alphabet.len();
            }
            let kept = reference_kept(&sequence);
            for split in 0..=sequence.len() {
                p.merge(t, sequence[..split].to_vec());
                p.merge(t, sequence[split..].to_vec());
                p.take(t, &mut out);
                assert_eq!(
                    out, kept,
                    "{sequence:?} merged split at {split} keeps what the whole batch keeps"
                );
                for (name, pre) in &pre_states {
                    assert_eq!(
                        end_state(pre, &out),
                        end_state(pre, &sequence),
                        "from {name}, {sequence:?} merged split at {split} as {out:?}"
                    );
                    runs += 1;
                }
            }
        }
    }
    // Every sequence of up to five events, at each of its len + 1 splits,
    // from each pre-state: 3 * sum over len of 7^len * (len + 1).
    let want: usize = (0..=LONGEST)
        .map(|l| 7_usize.pow(l) * (l as usize + 1))
        .sum();
    assert_eq!(runs, 3 * want);
}
