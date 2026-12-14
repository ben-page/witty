use jetty_vt::{Event, Notification, NotifySource, ProgressReport, ProgressState, Sink};

use super::{
    EventBatch, MAX_BATCH_BELLS, MAX_BATCH_EVENTS, MAX_BATCH_REPLY_BYTES, MAX_BATCH_SHELL_MARKS,
    MAX_BATCH_STATUS_REPORTS,
};
use crate::TermEvent;
use crate::events::Events;
use crate::notify::Osc99;

fn notification(source: NotifySource, title: &[u8], body: &[u8]) -> Event {
    Event::Notification(Notification {
        source,
        title: title.to_vec(),
        body: body.to_vec(),
    })
}

#[test]
fn a_batch_with_no_events_allocates_nothing() {
    let mut b = EventBatch::new();
    let mut osc99 = Osc99::default();
    let mut sink = Events::new(&mut b, &mut osc99);
    sink.event(Event::Progress(ProgressReport {
        state: ProgressState::Set,
        percent: Some(50),
    }));
    sink.event(Event::Cwd(b"http://h/x".to_vec()));
    assert_eq!((b.events.capacity(), b.replies.capacity()), (0, 0));
}

/// One of every kind of event, `n` times over, and as many replies.
fn flood(n: usize) -> Vec<Event> {
    let mut events = Vec::new();
    for i in 0..n {
        events.extend([
            Event::Bell,
            Event::Title(format!("t{i}")),
            Event::TitleReset,
            Event::Cwd(format!("file:///d{i}").into_bytes()),
            Event::ShellMark(jetty_vt::ShellMark {
                protocol: jetty_vt::MarkProtocol::Osc133,
                kind: b'C',
                fields: vec![format!("cmdline_url=c{i}").into_bytes()],
            }),
            Event::ProgramStatus(format!("state=idle:id=r{i}").into_bytes()),
            notification(NotifySource::Osc9, b"", format!("n{i}").as_bytes()),
            Event::Reply(b"\x1b[0n".to_vec()),
            Event::ProgramStatusQuery,
        ]);
    }
    events
}

#[test]
fn the_capacity_never_grows_past_the_bounds() {
    assert_eq!(MAX_BATCH_EVENTS, 2 + 16 + 64 + 64 + 16);
    let mut b = EventBatch::new();
    let mut osc99 = Osc99::default();
    // `reserve_exact` promises at least the bound; what matters is that a flood never grows it.
    let mut first = None;
    for _ in 0..3 {
        let mut sink = Events::new(&mut b, &mut osc99);
        for e in flood(10_000) {
            sink.event(e);
        }
        assert_eq!(b.events.len(), MAX_BATCH_EVENTS);
        assert!(b.events.capacity() >= MAX_BATCH_EVENTS);
        assert!(b.replies.len() <= MAX_BATCH_REPLY_BYTES);
        assert!(b.replies.capacity() >= MAX_BATCH_REPLY_BYTES);
        let now = (b.events.capacity(), b.replies.capacity());
        assert_eq!(*first.get_or_insert(now), now, "a flood grew the buffers");
        b.clear();
    }
}

#[test]
fn a_push_after_a_drain_is_kept_and_counts_no_drop() {
    let title = || TermEvent::Title("t".to_owned());
    let mut b = EventBatch::new();
    b.push(title());
    b.push(title());
    assert_eq!(b.dropped(), 1);
    let capacity = b.events.capacity();
    assert_eq!(b.drain_events().collect::<Vec<_>>(), [title()]);
    // The title's count is still at its bound, but no title is kept: nothing is dropped, and the
    // kind starts again from one.
    b.push(title());
    assert_eq!((b.events(), b.dropped()), (&[title()][..], 1));
    // Its bound applies again from there.
    b.push(title());
    assert_eq!((b.events(), b.dropped()), (&[title()][..], 2));
    // Drained marks start again from one too; the kept events never pass the bound.
    for _ in 0..2 * MAX_BATCH_SHELL_MARKS {
        b.push(mark());
    }
    b.drain_events();
    for _ in 0..2 * MAX_BATCH_SHELL_MARKS {
        b.push(mark());
    }
    assert_eq!(b.events().len(), MAX_BATCH_SHELL_MARKS);
    assert_eq!(b.dropped(), 2 + 2 * MAX_BATCH_SHELL_MARKS);
    assert_eq!(
        b.events.capacity(),
        capacity,
        "draining never grows the buffer"
    );
}

fn report(id: Option<&str>, state: jetty_core::ReportState, n: usize) -> TermEvent {
    TermEvent::ProgramStatus(jetty_core::StatusReport {
        state,
        id: id.map(str::to_owned),
        app: None,
        title: None,
        msg: Some(n.to_string()),
    })
}

fn reports(b: &EventBatch) -> Vec<(Option<&str>, jetty_core::ReportState, &str)> {
    b.events()
        .iter()
        .filter_map(|e| match e {
            TermEvent::ProgramStatus(r) => {
                Some((r.id.as_deref(), r.state, r.msg.as_deref().unwrap_or("")))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_flood_on_one_id_keeps_another_ids_report() {
    use jetty_core::ReportState::Working;
    let mut b = EventBatch::new();
    b.push(report(Some("a"), Working, 0));
    for n in 0..100 {
        b.push(report(Some("b"), Working, n));
    }
    assert_eq!(
        reports(&b),
        [(Some("a"), Working, "0"), (Some("b"), Working, "99")]
    );
    // The 99 superseded reports of "b" count as dropped.
    assert_eq!(b.dropped(), 99);
}

#[test]
fn a_flood_parted_by_bells_is_bounded_by_the_report_cap() {
    use jetty_core::ReportState::{Done, Working};
    const ROUNDS: usize = 100;
    let mut b = EventBatch::new();
    b.push(report(Some("b"), Done, 0));
    for i in 0..ROUNDS {
        b.push(report(Some("a"), Working, i));
        b.push(TermEvent::Bell);
    }
    // Each bell parts the reports of "a", so none is superseded: the cap keeps the newest and
    // drops the oldest, the report of "b" first.
    let kept: Vec<String> = (ROUNDS - MAX_BATCH_STATUS_REPORTS..ROUNDS)
        .map(|i| i.to_string())
        .collect();
    let expected: Vec<_> = kept
        .iter()
        .map(|n| (Some("a"), Working, n.as_str()))
        .collect();
    assert_eq!(reports(&b), expected);
    // The report of "b", the oldest reports of "a" and the oldest bells count as dropped.
    assert_eq!(
        b.dropped(),
        1 + (ROUNDS - MAX_BATCH_STATUS_REPORTS) + (ROUNDS - MAX_BATCH_BELLS)
    );
}

#[test]
fn a_superseded_report_leaves_the_other_kinds_in_order() {
    use jetty_core::ReportState::Working;
    let mut b = EventBatch::new();
    b.push(mark());
    b.push(report(Some("a"), Working, 0));
    b.push(mark());
    b.push(report(Some("a"), Working, 1));
    let kinds: Vec<&str> = b
        .events()
        .iter()
        .map(|e| match e {
            TermEvent::Shell(_) => "shell",
            TermEvent::Bell => "bell",
            TermEvent::ProgramStatus(_) => "report",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["shell", "shell", "report"]);
    assert_eq!(reports(&b), [(Some("a"), Working, "1")]);
    assert_eq!(b.dropped(), 1);
}

#[test]
fn a_clear_stays_and_a_later_working_does_not_replace_it() {
    use jetty_core::ReportState::{Clear, Working};
    let mut b = EventBatch::new();
    b.push(report(Some("x"), Working, 1));
    b.push(report(Some("x"), Clear, 2));
    b.push(report(Some("x"), Working, 3));
    assert_eq!(
        reports(&b),
        [(Some("x"), Clear, "2"), (Some("x"), Working, "3")]
    );
    b.push(report(Some("x"), Clear, 4));
    assert_eq!(
        reports(&b),
        [(Some("x"), Working, "3"), (Some("x"), Clear, "4")]
    );
}

#[test]
fn reports_with_no_id_coalesce_among_themselves() {
    use jetty_core::ReportState::Working;
    let mut b = EventBatch::new();
    b.push(report(Some("a"), Working, 0));
    for n in 0..100 {
        b.push(report(None, Working, n));
    }
    assert_eq!(
        reports(&b),
        [(Some("a"), Working, "0"), (None, Working, "99")]
    );
}

#[test]
fn more_than_the_cap_of_distinct_ids_keeps_the_newest() {
    use jetty_core::ReportState::Working;
    let mut b = EventBatch::new();
    for n in 0..100 {
        b.push(report(Some(&format!("i{n}")), Working, n));
    }
    let kept = reports(&b);
    assert_eq!(kept.len(), super::MAX_BATCH_STATUS_REPORTS);
    assert_eq!(kept[0].0, Some("i36"));
    assert_eq!(kept[63].0, Some("i99"));
}

fn mark() -> TermEvent {
    TermEvent::Shell(jetty_core::ShellMark {
        kind: jetty_core::MarkKind::PromptStart,
        nonce: None,
    })
}

fn note() -> TermEvent {
    TermEvent::Notification(
        jetty_core::TerminalNotification::new(
            jetty_core::NotifySource::Osc9,
            None,
            "n",
            None,
            None,
        )
        .expect("a notification with a body"),
    )
}

#[test]
fn a_bell_or_notification_keeps_both_reports() {
    use jetty_core::ReportState::Working;
    for separator in [TermEvent::Bell, note()] {
        let mut b = EventBatch::new();
        let sequence = [
            report(Some("a"), Working, 0),
            separator,
            report(Some("a"), Working, 1),
        ];
        for e in sequence.clone() {
            b.push(e);
        }
        assert_eq!((b.events(), b.dropped()), (&sequence[..], 0));
    }
    // A shell mark parts nothing the status engine reads: the older report is superseded.
    let mut b = EventBatch::new();
    b.push(report(Some("a"), Working, 0));
    b.push(mark());
    b.push(report(Some("a"), Working, 1));
    assert_eq!(
        (b.events(), b.dropped()),
        (&[mark(), report(Some("a"), Working, 1)][..], 1)
    );
}

#[test]
fn a_report_keeps_both_bells() {
    use jetty_core::ReportState::Working;
    let mut b = EventBatch::new();
    let sequence = [
        TermEvent::Bell,
        report(Some("a"), Working, 0),
        TermEvent::Bell,
    ];
    for e in sequence.clone() {
        b.push(e);
    }
    assert_eq!((b.events(), b.dropped()), (&sequence[..], 0));
    // A notification or a shell mark between them parts no bells: the older bell coalesces.
    for between in [note(), mark()] {
        let mut b = EventBatch::new();
        b.push(TermEvent::Bell);
        b.push(between.clone());
        b.push(TermEvent::Bell);
        assert_eq!(
            (b.events(), b.dropped()),
            (&[between, TermEvent::Bell][..], 1)
        );
    }
}

#[test]
fn bells_parted_by_reports_are_capped() {
    use jetty_core::ReportState::Working;
    const ROUNDS: usize = 100;
    let mut b = EventBatch::new();
    for i in 0..ROUNDS {
        b.push(TermEvent::Bell);
        b.push(report(Some(&format!("r{i}")), Working, i));
    }
    // The newest reports, with the newest bells among them, in order.
    let mut kept = Vec::new();
    for i in ROUNDS - MAX_BATCH_STATUS_REPORTS..ROUNDS {
        if i >= ROUNDS - MAX_BATCH_BELLS {
            kept.push(TermEvent::Bell);
        }
        kept.push(report(Some(&format!("r{i}")), Working, i));
    }
    assert_eq!(b.events(), &kept[..]);
    assert_eq!(
        b.dropped(),
        (ROUNDS - MAX_BATCH_BELLS) + (ROUNDS - MAX_BATCH_STATUS_REPORTS)
    );
}

/// The events the coalescing property draws its sequences from.
fn alphabet() -> [TermEvent; 7] {
    use jetty_core::ReportState::{Clear, Done, Working};
    let report = |id: &str, state| {
        TermEvent::ProgramStatus(jetty_core::StatusReport {
            state,
            id: Some(id.to_owned()),
            app: None,
            title: Some(format!("{state:?}({id})")),
            msg: Some(format!("{state:?}({id})")),
        })
    };
    [
        TermEvent::Bell,
        note(),
        report("a", Working),
        report("a", Done),
        report("a", Clear),
        report("b", Working),
        // What `Event::Reset` produces: a report with no id.
        TermEvent::ProgramStatus(jetty_core::StatusReport {
            state: Clear,
            id: None,
            app: None,
            title: None,
            msg: None,
        }),
    ]
}

/// What the router gives the status engine for `event` (`router/commands.rs` in jetty-server).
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
        engine.apply(input.clone(), std::time::Duration::ZERO);
    }
    engine
}

/// The engines the coalescing property starts from, by name; a program has the foreground in
/// each.
fn pre_states() -> [(&'static str, jetty_core::StatusEngine); 3] {
    use jetty_core::ReportState::{Done, Working};
    use jetty_core::StatusInput::{ForegroundShell, Report};
    let a = |state| {
        Report(jetty_core::StatusReport {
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
        engine.apply(input, std::time::Duration::ZERO);
    }
    (
        engine.status(),
        engine.message().map(str::to_owned),
        engine.title().map(str::to_owned),
    )
}

#[test]
fn coalescing_never_changes_what_the_status_engine_ends_with() {
    const LONGEST: u32 = 6;
    let alphabet = alphabet();
    let pre_states = pre_states();
    let mut runs = 0;
    let mut sequence = Vec::new();
    let mut b = EventBatch::new();
    for len in 0..=LONGEST {
        for n in 0..alphabet.len().pow(len) {
            sequence.clear();
            let mut digits = n;
            for _ in 0..len {
                sequence.push(&alphabet[digits % alphabet.len()]);
                digits /= alphabet.len();
            }
            b.clear();
            for &e in &sequence {
                b.push(e.clone());
            }
            for (name, pre) in &pre_states {
                assert_eq!(
                    end_state(pre, b.events()),
                    end_state(pre, sequence.iter().copied()),
                    "from {name}, {sequence:?} batched as {:?}",
                    b.events()
                );
                runs += 1;
            }
        }
    }
    // Every sequence of up to six events (7^0 + ... + 7^6), from each pre-state.
    assert_eq!(runs, 3 * (7_usize.pow(LONGEST + 1) - 1) / 6);
}
