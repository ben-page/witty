//! A window reading a word or a selection over many turns of its session.
#![allow(clippy::expect_used)]

mod common;

use common::{TestServer, attach, pos, script, select_range};
use jetty_protocol::{ClientMsg, PosRange, SpanKind, TerminalId, WireText};

#[test]
fn a_double_click_on_a_word_that_fills_the_history_takes_it_all() {
    let (server, spawner) =
        TestServer::scripted_with(|cfg| cfg.settings.emulator.scrollback = 3000);
    let (mut c, t) = attach(&server);
    c.wait_until("the initial size", |c| c.size_of(t).is_some());
    let rows = c.screen_rows(t).len();
    let len = (3000 + rows) * 80;
    let word = "x".repeat(len - 1) + "z";
    script(&spawner, t).output(word.as_bytes());
    c.wait_screen(t, "z");
    let range = PosRange::new(c.oldest[&t], pos(&c, t, rows - 1, 79));
    let mut at = range.start;
    at.offset += u32::try_from(len / 2).expect("middle of the word");
    c.send(&ClientMsg::Span {
        term: TerminalId::from(t),
        request: 1,
        at,
        kind: SpanKind::Word,
        word_chars: WireText::default(),
    });
    c.wait_until("the word", |c| !c.spans.is_empty());
    assert_eq!(c.spans, [(1, Some(range))]);
    assert_eq!(select_range(&mut c, t, range), word);
}
