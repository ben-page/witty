use jetty_vt::{Event, Notification, NotifySource, ProgressReport, ProgressState, Sink};

use super::{EventBatch, MAX_BATCH_EVENTS, MAX_BATCH_REPLY_BYTES, MAX_BATCH_SHELL_MARKS};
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
    assert_eq!(MAX_BATCH_EVENTS, 3 + 64 + 64 + 16);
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
    let mut b = EventBatch::new();
    b.push(TermEvent::Bell);
    b.push(TermEvent::Bell);
    assert_eq!(b.dropped(), 1);
    let capacity = b.events.capacity();
    assert_eq!(b.drain_events().collect::<Vec<_>>(), [TermEvent::Bell]);
    // The bell's count is still at its bound, but no bell is kept: nothing is dropped, and the
    // kind starts again from one.
    b.push(TermEvent::Bell);
    assert_eq!((b.events(), b.dropped()), (&[TermEvent::Bell][..], 1));
    // Its bound applies again from there.
    b.push(TermEvent::Bell);
    assert_eq!((b.events(), b.dropped()), (&[TermEvent::Bell][..], 2));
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
fn a_superseded_report_leaves_the_other_kinds_in_order() {
    use jetty_core::ReportState::Working;
    let mut b = EventBatch::new();
    b.push(mark());
    b.push(report(Some("a"), Working, 0));
    b.push(TermEvent::Bell);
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
    assert_eq!(kinds, ["shell", "bell", "report"]);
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
