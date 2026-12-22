//! The VT sink contract. A feed delivers events in byte order before it returns. Each sink decides
//! what survives. Switching sinks must neither replay old events nor disturb the terminal state.

use std::time::Instant;

use witty_vt::{Config, Discard, Event, ProgressReport, ProgressState, Sink, Size, Terminal};

use super::{CAPABILITY_REPLY, EventBatch, Events, Osc99, TermEvent};

/// Inspect the raw event prefix or its projection into Witty's batch immediately after each feed.
fn conformance<S: Sink>(mut sink: S, inspect: impl Fn(&S, &[Event], &[TermEvent], &[u8])) {
    let mut term = Terminal::new(Config::new(Size::new(10, 2)));
    let now = Instant::now();

    // A bell, then an incomplete title and icon change.
    term.feed(b"A\x07\x1b]0;job", now, &mut sink);
    let mut raw = vec![Event::Bell];
    inspect(&sink, &raw, &[TermEvent::Bell], &[]);

    // Finish OSC 0, save the title, and put a host query between two engine replies.
    term.feed(
        b"\x07\x1b[22;2t\x1b[5n\x1b]7501;?\x07\x1b]9;4;1;42\x07B\x1b[6n",
        now,
        &mut sink,
    );
    raw.extend([
        Event::IconName("job".into()),
        Event::Title("job".into()),
        Event::Reply(b"\x1b[0n".to_vec()),
        Event::ProgramStatusQuery,
        Event::Progress(ProgressReport {
            state: ProgressState::Set,
            percent: Some(42),
        }),
        Event::Reply(b"\x1b[1;3R".to_vec()),
    ]);
    let replies = [b"\x1b[0n".as_slice(), CAPABILITY_REPLY, b"\x1b[1;3R"].concat();
    inspect(
        &sink,
        &raw,
        &[
            TermEvent::Bell,
            TermEvent::Title("job".into()),
            TermEvent::Progress(Some(witty_core::Progress::Running(Some(42)))),
        ],
        &replies,
    );

    // Only the batch coalesces the two titles and bells. The surviving events keep their order.
    term.feed(
        b"\x1b]7;file://h/a%20b\x07\x1b]2;done\x07\x07",
        now,
        &mut sink,
    );
    raw.extend([
        Event::Cwd(b"file://h/a%20b".to_vec()),
        Event::Title("done".into()),
        Event::Bell,
    ]);
    let kept = [
        TermEvent::Progress(Some(witty_core::Progress::Running(Some(42)))),
        TermEvent::Cwd {
            host: "h".into(),
            path: "/a b".into(),
        },
        TermEvent::Title("done".into()),
        TermEvent::Bell,
    ];
    inspect(&sink, &raw, &kept, &replies);

    // Even after discarding every event, a new sink sees just the title restore and cursor report.
    let mut next = Vec::new();
    term.feed(b"\x1b[23;2t\x1b[6n", now, &mut next);
    assert_eq!(
        next,
        [
            Event::Title("job".into()),
            Event::Reply(b"\x1b[1;3R".to_vec())
        ]
    );
    let cells = term.grid().rows()[0].cells();
    assert_eq!((cells[0].ch(), cells[1].ch()), ('A', 'B'));
    inspect(&sink, &raw, &kept, &replies);
}

#[test]
fn vector_keeps_every_event_in_order() {
    conformance(Vec::new(), |events, raw, _, _| assert_eq!(events, raw));
}

#[test]
fn discard_leaves_the_terminal_ready_for_the_next_sink() {
    // Discard exposes no output. The shared checks observe what the next sink receives and the grid.
    conformance(Discard, |_, _, _, _| {});
}

#[test]
fn adapter_keeps_order_within_the_batch_and_the_reply_stream() {
    let mut out = EventBatch::new();
    let mut chunks = Osc99::default();
    conformance(
        Events::new(&mut out, &mut chunks),
        |sink, _, kept, replies| {
            assert_eq!(sink.out.events(), kept);
            assert_eq!(sink.out.replies(), replies);
        },
    );
    assert_eq!(out.dropped(), 2);
}
