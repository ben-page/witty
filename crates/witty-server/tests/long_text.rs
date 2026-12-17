//! A window reading a word or a selection over many turns of its session.
#![allow(clippy::expect_used)]

mod common;

use std::io::{self, Read};

use common::{LIVENESS, TestServer, attach, attach_with, leaves, pos, script, select_range};
use witty_platform::set_read_timeout;
use witty_protocol::{
    AttachTo, ClientMsg, FrameReader, PosRange, ServerMsg, SpanKind, TerminalId, WireText,
    write_msg,
};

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

/// Stop partway through the first large reply. Sending the tabs immediately after the
/// requests could let the router handle all three before the session even starts writing.
struct PauseAfter<R, F> {
    reader: R,
    remaining: usize,
    pause: Option<F>,
}

impl<R: Read, F: FnOnce()> Read for PauseAfter<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            if let Some(pause) = self.pause.take() {
                pause();
            }
            return self.reader.read(buf);
        }
        let limit = buf.len().min(self.remaining);
        let n = self.reader.read(&mut buf[..limit])?;
        self.remaining -= n;
        Ok(n)
    }
}

/// While a window pauses in its first answer, the router must still serve it and both answers must arrive.
#[test]
fn two_long_selections_outlive_a_slow_window() {
    let (server, spawner) = TestServer::scripted_with(|cfg| {
        cfg.settings.emulator.scrollback = 8000;
        cfg.selection_limit = 1024 * 1024;
        cfg.queue_budget.bytes = 64 * 1024;
    });
    let stream = server.raw_stream();
    set_read_timeout(&stream, Some(LIVENESS)).expect("read timeout");
    common::send_hello(&stream);
    let send = |msg: ClientMsg| write_msg(&mut &stream, &msg).expect("write");
    send(ClientMsg::Attach {
        to: AttachTo::Default,
        launch: None,
        env: Box::default(),
    });
    // The initial workspace and one 80 by 24 screen are small. At 64 KiB the first
    // 600 KB answer has begun and neither answer has been read in full.
    let mut reader = FrameReader::new(PauseAfter {
        reader: &stream,
        remaining: 64 * 1024,
        pause: Some(|| {
            let mut observer = attach_with(&server, AttachTo::Overview);
            for count in 2..=4 {
                send(ClientMsg::NewTab { cwd_from: None });
                observer.wait_overview(|v| v.workspaces.iter().any(|w| w.tabs.len() == count));
            }
        }),
    });
    let mut read = || {
        reader
            .read_msg::<ServerMsg>()
            .expect("read")
            .expect("the window stays connected")
    };
    let t = loop {
        if let ServerMsg::Workspace(ws) = read() {
            break leaves(&ws.tabs[0])[0];
        }
    };
    let term = TerminalId::from(t);
    let start = loop {
        if let ServerMsg::TermUpdate(u) = read()
            && u.term == term
        {
            break u.oldest;
        }
    };
    let text = "a".repeat(599_999) + "z";
    script(&spawner, t).output(text.as_bytes());
    let mut end = start;
    end.offset += u32::try_from(text.len() - 1).expect("selection length");
    for _ in 0..2 {
        send(ClientMsg::SelectRange {
            term,
            range: PosRange::new(start, end),
            block: false,
        });
    }
    let mut answers = 0;
    let mut four = false;
    while answers < 2 || !four {
        match read() {
            ServerMsg::SelectedText { text: got } => {
                assert_eq!(got.len(), text.len());
                assert_eq!(got.as_str(), text);
                answers += 1;
            }
            ServerMsg::Workspace(ws) => four |= ws.tabs.len() == 4,
            _ => {}
        }
    }
    assert_eq!(answers, 2);
}
