//! Text, span and search requests over the engine's positions. On scripted terminals, but for a remote
//! program in the foreground, which the server names from the OS.
#![allow(clippy::expect_used)]

mod common;

use std::fmt::Write as _;
use std::time::Duration;

use common::locking::Locking;
use common::queries::{link_at, print, row_of, server, server_with, target_at, wait_row};
use common::{
    ClientOptions, TestClient, TestServer, active_terms, attach, canonical_tempdir, flush, pos,
    script, select_range, type_reaches,
};
use witty_protocol::{
    AttachTo, ClientMsg, LinkTargetView, MAX_SEARCH_ERROR, Pos, PosRange, SearchOutcome,
    SearchQuery, ServerMsg, SpanKind, TerminalId, WireText,
};
use witty_pty::testing::ScriptedSpawner;
use witty_server::QueueBudget;

/// `prefix` and each of `numbers`, one per line, as a program prints them.
fn numbered(prefix: &str, numbers: impl IntoIterator<Item = u32>) -> String {
    numbers.into_iter().fold(String::new(), |mut out, i| {
        let _ = write!(out, "{prefix}{i}\r\n");
        out
    })
}

#[test]
fn select_range_reads_the_text_between_positions() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(&mut c, &spawner, t, "ab\r\ncd\r\n", "cd");
    let r = wait_row(&mut c, t, "ab");
    let range = PosRange::new(pos(&c, t, r, 0), pos(&c, t, r + 1, 1));
    assert_eq!(select_range(&mut c, t, range), "ab\ncd");
}

#[test]
fn a_selection_survives_more_output() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(&mut c, &spawner, t, &numbered("L", 0..15), "L14");
    let r = wait_row(&mut c, t, "L5");
    let range = PosRange::new(pos(&c, t, r, 0), pos(&c, t, r, 1));
    print(&mut c, &spawner, t, &numbered("M", 0..50), "M49");
    assert_eq!(select_range(&mut c, t, range), "L5");
}

#[test]
fn a_selection_survives_a_resize() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(&mut c, &spawner, t, "hello world\r\n", "hello world");
    let r = wait_row(&mut c, t, "hello world");
    let range = PosRange::new(pos(&c, t, r, 0), pos(&c, t, r, 10));
    c.send(&ClientMsg::Resize {
        term: TerminalId::from(t),
        cols: 6,
        rows: 24,
        cell_px: None,
    });
    c.wait_update(t, |u| u.cols == 6);
    assert_eq!(select_range(&mut c, t, range), "hello world");
}

#[test]
fn a_gone_position_answers_empty() {
    let (server, spawner) = server_with(|cfg| cfg.settings.emulator.scrollback = 10);
    let (mut c, t) = attach(&server);
    print(&mut c, &spawner, t, "gone0\r\n", "gone0");
    let r = wait_row(&mut c, t, "gone0");
    let range = PosRange::new(pos(&c, t, r, 0), pos(&c, t, r, 4));
    print(&mut c, &spawner, t, &numbered("x", 0..100), "x99");
    assert_eq!(select_range(&mut c, t, range), "");

    let term = TerminalId::from(t);
    c.send(&ClientMsg::Span {
        term,
        request: 1,
        at: range.start,
        kind: SpanKind::Word,
        word_chars: witty_protocol::WireText::try_new(String::new()).expect("within the cap"),
    });
    c.send(&ClientMsg::Search {
        term,
        request: 2,
        query: SearchQuery::new(
            witty_protocol::WireText::try_new("x".to_owned()).expect("within the cap"),
            range.start,
        ),
    });
    c.wait_until("both answers", |c| {
        !c.spans.is_empty() && !c.searches.is_empty()
    });
    assert_eq!(c.spans, [(1, None)]);
    assert_eq!(c.searches, [(2, SearchOutcome::Gone)]);
}

#[test]
fn span_returns_the_word_under_a_position() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(
        &mut c,
        &spawner,
        t,
        "foo bar-baz qux\r\n",
        "foo bar-baz qux",
    );
    let r = wait_row(&mut c, t, "foo bar-baz qux");
    c.send(&ClientMsg::Span {
        term: TerminalId::from(t),
        request: 7,
        at: pos(&c, t, r, 5),
        kind: SpanKind::Word,
        word_chars: witty_protocol::WireText::try_new("-".to_owned()).expect("within the cap"),
    });
    c.wait_until("a span", |c| !c.spans.is_empty());
    let (request, range) = c.spans[0];
    assert_eq!(request, 7);
    let range = range.expect("a word");
    assert_eq!(select_range(&mut c, t, range), "bar-baz");
}

fn search(c: &mut TestClient, t: u64, request: u32, pattern: &str, regex: bool) -> SearchOutcome {
    let last = *c.row_starts[&t].last().expect("a row");
    let mut query = SearchQuery::new(
        witty_protocol::WireText::try_new(pattern.to_owned()).expect("within the cap"),
        last,
    );
    if regex {
        query.kind = witty_protocol::PatternKind::Regex;
    }
    c.send(&ClientMsg::Search {
        term: TerminalId::from(t),
        request,
        query,
    });
    c.wait_until("a search result", |c| {
        c.searches.iter().any(|(r, _)| *r == request)
    });
    c.searches
        .iter()
        .find(|(r, _)| *r == request)
        .map(|(_, outcome)| outcome.clone())
        .expect("the result")
}

#[test]
fn search_finds_a_match_in_scrollback() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(&mut c, &spawner, t, "needle\r\n", "needle");
    let r = wait_row(&mut c, t, "needle");
    let expected = PosRange::new(pos(&c, t, r, 0), pos(&c, t, r, 5));
    print(&mut c, &spawner, t, &numbered("y", 0..300), "y299");
    let outcome = search(&mut c, t, 3, "needle", false);
    assert_eq!(outcome, SearchOutcome::Found(expected));
    assert_eq!(select_range(&mut c, t, expected), "needle");
}

#[test]
fn search_without_a_match_is_not_found() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(&mut c, &spawner, t, "ready\r\n", "ready");
    assert_eq!(
        search(&mut c, t, 4, "zzqqzz", false),
        SearchOutcome::NotFound
    );
}

#[test]
fn search_reports_a_bad_pattern() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(&mut c, &spawner, t, "ready\r\n", "ready");
    let SearchOutcome::BadPattern(message) = search(&mut c, t, 5, "(", true) else {
        panic!("expected a bad pattern");
    };
    assert_ne!(message, "");
    assert!(message.len() <= MAX_SEARCH_ERROR, "{}", message.len());
}

#[test]
fn a_reversed_range_longer_than_one_chunk_reads_in_order() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(&mut c, &spawner, t, &numbered("N", 0..700), "N699");
    let r = wait_row(&mut c, t, "N699");
    let oldest = c.oldest[&t];
    let range = PosRange::new(pos(&c, t, r, 3), oldest);
    let text = select_range(&mut c, t, range);
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.len() > 512, "read {} lines", lines.len());
    assert_eq!(lines.last(), Some(&"N699"));
    let numbered: Vec<u32> = lines
        .iter()
        .filter_map(|l| l.strip_prefix('N')?.parse().ok())
        .collect();
    assert_eq!(numbered.len(), 700);
    assert!(numbered.windows(2).all(|w| w[1] == w[0] + 1));
}

/// The matches `SearchVisible` answered for `request`, after waiting (bounded) for the one answer.
fn search_visible(
    c: &mut TestClient,
    t: u64,
    request: u32,
    pattern: &str,
    within: PosRange,
) -> Vec<PosRange> {
    c.send(&ClientMsg::SearchVisible {
        term: TerminalId::from(t),
        request,
        query: SearchQuery::new(
            witty_protocol::WireText::try_new(pattern.to_owned()).expect("within the cap"),
            within.end,
        ),
        within,
    });
    c.wait_until("visible matches", |c| {
        c.visible_matches.iter().any(|(r, _)| *r == request)
    });
    let answers: Vec<_> = c
        .visible_matches
        .iter()
        .filter(|(r, _)| *r == request)
        .collect();
    assert_eq!(answers.len(), 1, "exactly one answer");
    answers[0].1.clone()
}

#[test]
fn search_visible_answers_once() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(&mut c, &spawner, t, &numbered("", 1..=300), "300");
    let rows = c.screen_rows(t);
    let last = rows.len() - 1;
    let within = PosRange::new(pos(&c, t, 0, 0), pos(&c, t, last, 0));
    let mut expected = Vec::new();
    for (r, text) in rows.iter().enumerate() {
        for (col, ch) in text.char_indices() {
            let start = pos(&c, t, r, u32::try_from(col).expect("a column"));
            if ch == '1' && start <= within.end {
                let end = Pos::new(start.screen, start.line, start.offset);
                expected.push(PosRange::new(start, end));
            }
        }
    }
    assert!(
        expected.len() >= 2,
        "the screen holds some matches: {}",
        expected.len()
    );
    assert_eq!(search_visible(&mut c, t, 6, "1", within), expected);
    // A second request is answered separately.
    assert_eq!(search_visible(&mut c, t, 7, "1", within), expected);
    assert_eq!(c.visible_matches.len(), 2);
}

#[test]
fn search_visible_in_a_terminal_not_the_clients_answers_empty() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(&mut c, &spawner, t, "ready\r\n", "ready");
    let within = PosRange::new(pos(&c, t, 0, 0), pos(&c, t, 1, 0));
    let stranger = t + 1000;
    assert_eq!(search_visible(&mut c, stranger, 8, "ready", within), []);
    // An empty pattern is a bad pattern and answers empty.
    assert_eq!(search_visible(&mut c, t, 9, "", within), []);
}

#[test]
fn scroll_to_pushes_a_revealed_viewport() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(&mut c, &spawner, t, "needle\r\n", "needle");
    let r = wait_row(&mut c, t, "needle");
    let expected = PosRange::new(pos(&c, t, r, 0), pos(&c, t, r, 5));
    print(&mut c, &spawner, t, &numbered("y", 0..300), "y299");
    let SearchOutcome::Found(found) = search(&mut c, t, 11, "needle", false) else {
        panic!("the old line is found");
    };
    assert_eq!(found, expected);
    assert!(!c.row_starts[&t].contains(&found.start), "off screen first");
    c.send(&ClientMsg::ScrollTo {
        term: TerminalId::from(t),
        at: found.start,
    });
    c.wait_until("the revealed viewport", |c| {
        c.row_starts[&t].contains(&found.start)
    });
    c.wait_screen(t, "needle");
}

/// Prints `needle` in terminal `t` and returns the range of the printed word.
fn print_needle(c: &mut TestClient, spawner: &ScriptedSpawner, t: u64) -> PosRange {
    print(c, spawner, t, "needle\r\n", "needle");
    let r = wait_row(c, t, "needle");
    PosRange::new(pos(c, t, r, 0), pos(c, t, r, 5))
}

/// A search for `needle` in terminal `t`, from its last row back.
fn search_needle(c: &TestClient, t: u64, request: u32) -> ClientMsg {
    let last = *c.row_starts[&t].last().expect("a row");
    ClientMsg::Search {
        term: TerminalId::from(t),
        request,
        query: SearchQuery::new(
            witty_protocol::WireText::try_new("needle".to_owned()).expect("within the cap"),
            last,
        ),
    }
}

/// A search for the matches of `needle` on terminal `t`'s screen.
fn visible_needle(c: &TestClient, t: u64, request: u32) -> ClientMsg {
    let rows = c.screen_rows(t).len();
    let within = PosRange::new(pos(c, t, 0, 0), pos(c, t, rows - 1, 0));
    ClientMsg::SearchVisible {
        term: TerminalId::from(t),
        request,
        query: SearchQuery::new(
            witty_protocol::WireText::try_new("needle".to_owned()).expect("within the cap"),
            within.end,
        ),
        within,
    }
}

fn select_msg(t: u64, range: PosRange) -> ClientMsg {
    ClientMsg::SelectRange {
        term: TerminalId::from(t),
        range,
        block: false,
    }
}

/// The next `n` `SelectedText` answers, in the order they arrive.
fn selected_texts(c: &mut TestClient, n: usize) -> Vec<String> {
    let mut texts = Vec::new();
    while texts.len() < n {
        let r = c.wait_for("a selected text", |_, m| {
            matches!(m, ServerMsg::SelectedText { .. })
        });
        if let ServerMsg::SelectedText { text } = r.msg {
            texts.push(text.into_string());
        }
    }
    texts
}

/// The answers to `request` among `c`'s search results.
fn outcomes(c: &TestClient, request: u32) -> Vec<SearchOutcome> {
    c.searches
        .iter()
        .filter(|(r, _)| *r == request)
        .map(|(_, o)| o.clone())
        .collect()
}

/// The answers to `request` among `c`'s visible matches.
fn matches_of(c: &TestClient, request: u32) -> Vec<Vec<PosRange>> {
    c.visible_matches
        .iter()
        .filter(|(r, _)| *r == request)
        .map(|(_, m)| m.clone())
        .collect()
}

#[test]
fn a_query_waiting_for_a_terminal_does_not_stall_the_router() {
    let f = Locking::start();
    let (mut a, t) = attach(&f.server);
    let (mut b, b_term) = attach(&f.server);
    let needle = print_needle(&mut a, &f.spawner, t);
    let term = TerminalId::from(t);
    let state = f.state(t);

    let guard = state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free");
    a.send(&select_msg(t, needle));
    a.send(&ClientMsg::Span {
        term,
        request: 100,
        at: needle.start,
        kind: SpanKind::Word,
        word_chars: witty_protocol::WireText::try_new(String::new()).expect("within the cap"),
    });
    a.send(&search_needle(&a, t, 2));
    a.send(&visible_needle(&a, t, 3));
    // The router goes on: another window types, and this one opens a tab.
    type_reaches(&mut b, &f.spawner, b_term, "echo b\n");
    a.send(&ClientMsg::NewTab { cwd_from: None });
    a.wait_workspace(|w| w.tabs.len() == 2);
    assert!(
        a.selected.is_none()
            && a.spans.is_empty()
            && a.searches.is_empty()
            && a.visible_matches.is_empty(),
        "nothing is answered while the terminal is locked"
    );
    drop(guard);

    assert_eq!(selected_texts(&mut a, 1), ["needle"]);
    a.wait_until("every answer", |c| {
        !c.spans.is_empty() && !c.searches.is_empty() && !c.visible_matches.is_empty()
    });
    a.selected = None;
    flush(&mut a);
    assert_eq!(a.selected, None, "one answer per selection");
    assert_eq!(a.spans.len(), 1, "one answer per span: {:?}", a.spans);
    assert_eq!(a.spans[0], (100, Some(needle)));
    assert_eq!(outcomes(&a, 2).len(), 1, "{:?}", a.searches);
    assert!(matches!(outcomes(&a, 2)[0], SearchOutcome::Found(_)));
    let matches = matches_of(&a, 3);
    assert_eq!(matches.len(), 1, "{:?}", a.visible_matches);
    assert!(!matches[0].is_empty(), "the needle is on screen");
}

#[test]
fn a_newer_search_supersedes_the_one_before() {
    let f = Locking::start();
    let (mut a, t) = attach(&f.server);
    let needle = print_needle(&mut a, &f.spawner, t);
    a.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = a.wait_workspace(|w| w.tabs.len() == 2);
    let other = common::active_terms(&ws)[0];
    a.wait_until("the new tab's first update", |c| {
        c.row_starts.contains_key(&other)
    });
    let state = f.state(t);

    let guard = state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free");
    a.send(&search_needle(&a, t, 1));
    // Another terminal of the window: not superseded.
    a.send(&search_needle(&a, other, 10));
    a.send(&search_needle(&a, t, 2));
    a.send(&search_needle(&a, t, 3));
    // A visible-match search supersedes no search.
    a.send(&visible_needle(&a, t, 20));
    a.send(&select_msg(t, needle));
    // Superseded searches are answered at once, lock or no lock.
    a.wait_until("searches 1 and 2 answered", |c| {
        !outcomes(c, 1).is_empty() && !outcomes(c, 2).is_empty()
    });
    assert_eq!(outcomes(&a, 1), [SearchOutcome::Gone]);
    assert_eq!(outcomes(&a, 2), [SearchOutcome::Gone]);
    assert!(outcomes(&a, 3).is_empty(), "search 3 waits for the lock");
    drop(guard);

    a.wait_until("the other answers", |c| {
        !outcomes(c, 3).is_empty()
            && !outcomes(c, 10).is_empty()
            && !matches_of(c, 20).is_empty()
            && c.selected.is_some()
    });
    assert_eq!(a.selected.as_deref(), Some("needle"));
    assert!(
        matches!(outcomes(&a, 3)[..], [SearchOutcome::Found(_)]),
        "{:?}",
        a.searches
    );
    assert_eq!(outcomes(&a, 10), [SearchOutcome::NotFound]);
    assert!(!matches_of(&a, 20)[0].is_empty(), "the needle is on screen");

    // And a search supersedes no visible-match search.
    let guard = state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free");
    a.send(&visible_needle(&a, t, 30));
    a.send(&search_needle(&a, t, 40));
    drop(guard);
    a.wait_until("both answers", |c| {
        !matches_of(c, 30).is_empty() && !outcomes(c, 40).is_empty()
    });
    assert!(!matches_of(&a, 30)[0].is_empty(), "the needle is on screen");
    assert!(matches!(outcomes(&a, 40)[..], [SearchOutcome::Found(_)]));

    flush(&mut a);
    for request in [1, 2, 3, 10, 40] {
        assert_eq!(
            outcomes(&a, request).len(),
            1,
            "{request}: {:?}",
            a.searches
        );
    }
    for request in [20, 30] {
        assert_eq!(matches_of(&a, request).len(), 1, "{request}");
    }
}

#[test]
fn selection_answers_keep_request_order() {
    let f = Locking::start();
    let (mut a, t) = attach(&f.server);
    let (_b, b_term) = attach(&f.server);
    let needle = print_needle(&mut a, &f.spawner, t);
    let state = f.state(t);

    let guard = state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free");
    a.send(&select_msg(t, needle));
    // Not the window's terminal: refused, and answered in its turn.
    a.send(&select_msg(b_term, needle));
    a.send(&ClientMsg::NewTab { cwd_from: None });
    a.wait_workspace(|w| w.tabs.len() == 2);
    assert_eq!(a.selected, None, "the refused selection waits its turn");
    drop(guard);

    assert_eq!(selected_texts(&mut a, 2), ["needle", ""]);
}

/// The `i`th query of a flood of terminal `t`.
type Flood = fn(u64, u32) -> ClientMsg;

/// A window that floods queries without reading is dropped. The flood of
/// selections stays queued behind the locked terminal, so the server's queue
/// budget drops the window. The flood of searches does not queue: each
/// supersedes the last and its answer (`Gone`) is written at once, so the
/// window is dropped only once those answers fill the socket's send buffer
/// and the writer blocks. That ties the test to the buffer being smaller
/// than 20,000 answers (the kernel's default is far smaller); the budget's
/// own drop of a stuck writer is what is asserted.
#[test]
fn a_window_flooding_queries_without_reading_is_dropped() {
    let f = Locking::start_with(|cfg| {
        cfg.queue_budget = QueueBudget {
            bytes: 1024 * 1024,
            msgs: 64,
        };
    });
    let (mut b, b_term) = attach(&f.server);
    let floods: [(&str, Flood); 2] = [
        // Never superseded: every one waits for the locked terminal.
        ("selections", |t, _| select_msg(t, PosRange::default())),
        // Each supersedes the last, whose answer is written at once.
        ("searches", |t, i| ClientMsg::Search {
            term: TerminalId::from(t),
            request: i,
            query: SearchQuery::new(
                witty_protocol::WireText::try_new("x".to_owned()).expect("within the cap"),
                Pos::default(),
            ),
        }),
    ];
    for (n, (what, flood)) in floods.into_iter().enumerate() {
        let x = f.server.connect_with(ClientOptions {
            read: false,
            attach: AttachTo::NewWorkspace {
                cwd_from: None,
                name: None,
            },
            ..ClientOptions::default()
        });
        let view = x.workspace.as_ref().expect("a workspace");
        let (ws, xt) = (view.id, active_terms(view)[0]);
        let state = f.state(xt);
        let guard = state
            .try_lock_for(Duration::from_secs(5))
            .expect("the terminal is free");
        for i in 0..20_000 {
            if x.try_send(&flood(xt, i)).is_err() {
                break; // already dropped
            }
        }
        b.wait_until(&format!("the window flooding {what} dropped"), |c| {
            c.workspaces
                .as_ref()
                .is_some_and(|l| l.iter().any(|s| s.id == ws && !s.shown))
        });
        drop(guard);
        // Another window still works.
        type_reaches(&mut b, &f.spawner, b_term, &format!("echo alive{n}\n"));
    }
}

#[test]
fn link_at_answers_an_osc8_link() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(
        &mut c,
        &spawner,
        t,
        "\x1b]8;;https://a.example\x1b\\here\x1b]8;;\x1b\\\r\n",
        "here",
    );
    let r = wait_row(&mut c, t, "here");
    let at = pos(&c, t, r, 1);
    let link = link_at(&mut c, t, 1, at).expect("a link");
    assert_eq!(
        link.target,
        LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example"))
    );
    assert_eq!(
        link.ranges,
        [PosRange::new(pos(&c, t, r, 0), pos(&c, t, r, 3))]
    );
}

fn rows_reading(c: &TestClient, t: u64, text: &str) -> Vec<usize> {
    c.screen_rows(t)
        .iter()
        .enumerate()
        .filter(|(_, r)| r.trim_end() == text)
        .map(|(i, _)| i)
        .collect()
}

#[test]
fn link_at_resolves_a_relative_path_against_the_marks_folder() {
    let (server, spawner) = server();
    let (_da, a) = canonical_tempdir();
    let (_db, b) = canonical_tempdir();
    let (mut c, t) = attach(&server);
    // As a shell with integration prints them: each prompt's mark follows a report of the folder
    // the command before it left.
    let prompt = |dir: &str| format!("\x1b]7;file://localhost{dir}\x1b\\\x1b]133;A\x1b\\");
    let echo = |dir: &str| format!("{}src/x.rs:3\r\n", prompt(dir));
    print(&mut c, &spawner, t, &echo(&a), "src/x.rs:3");
    let in_a = pos(&c, t, rows_reading(&c, t, "src/x.rs:3")[0], 2);
    script(&spawner, t).output(echo(&b).as_bytes());
    c.wait_until("the second echo", |c| {
        rows_reading(c, t, "src/x.rs:3").len() == 2
    });
    let in_b = pos(&c, t, rows_reading(&c, t, "src/x.rs:3")[1], 2);
    let file = |dir: &str| LinkTargetView::File {
        path: WireText::try_new(format!("{dir}/src/x.rs")).expect("a short path"),
        line: Some(3),
        col: None,
    };
    assert_eq!(target_at(&mut c, t, 1, in_a), Some(file(&a)));
    assert_eq!(target_at(&mut c, t, 2, in_b), Some(file(&b)));
}

#[test]
fn a_remote_osc7_host_turns_paths_off() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(
        &mut c,
        &spawner,
        t,
        "\x1b]7;file://elsewhere/tmp\x1b\\/etc/hosts\r\n",
        "/etc/hosts",
    );
    let r = wait_row(&mut c, t, "/etc/hosts");
    let at = pos(&c, t, r, 2);
    assert_eq!(target_at(&mut c, t, 1, at), None);
    print(
        &mut c,
        &spawner,
        t,
        "https://a.example\r\n",
        "https://a.example",
    );
    let r = wait_row(&mut c, t, "https://a.example");
    let at = pos(&c, t, r, 2);
    assert_eq!(
        target_at(&mut c, t, 2, at),
        Some(LinkTargetView::Url(witty_protocol::WireText::cut(
            "https://a.example"
        )))
    );
}

#[test]
fn a_remote_program_in_the_foreground_turns_paths_off() {
    // A script named `ssh`: its name is all the check reads. `sleep` runs as its child, not by `exec`, so
    // the foreground process stays the script (a copied multi-call binary such as uutils or busybox won't
    // run as `ssh`, and `/bin/sleep` is not everywhere).
    let (_d, dir) = canonical_tempdir();
    let script = format!("{dir}/ssh");
    std::fs::write(&script, "#!/bin/sh\nsleep 30\n:\n").expect("write the script");
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("make the script executable");
    // A real shell: the server names the foreground program from the OS.
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    c.type_str(t, "echo /etc/hosts\n");
    let r = wait_row(&mut c, t, "/etc/hosts");
    let at = pos(&c, t, r, 2);
    let hosts = LinkTargetView::File {
        path: witty_protocol::WireText::cut("/etc/hosts"),
        line: None,
        col: None,
    };
    assert_eq!(target_at(&mut c, t, 1, at), Some(hosts));
    c.wait_until("the shell in the foreground", |c| {
        c.busy.get(&t) == Some(&false)
    });
    c.type_str(t, &format!("{script}\n"));
    c.wait_until("ssh in the foreground", |c| c.busy.get(&t) == Some(&true));
    assert_eq!(target_at(&mut c, t, 2, at), None);
}

#[test]
fn the_run_under_the_pointer_survives_the_range_cap() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    // 70 runs of one link id, "a " each: 140 columns, two rows of 80.
    let runs = "\x1b]8;id=x;https://a.example\x1b\\a\x1b]8;;\x1b\\ ".repeat(70);
    print(
        &mut c,
        &spawner,
        t,
        &format!("{runs}\r\ndone70\r\n"),
        "done70",
    );
    let first = row_of(&c, t, "done70").expect("done70") - 2;
    assert!(
        c.screen_rows(t)[first].starts_with("a a a"),
        "{:?}",
        c.screen_rows(t)
    );
    // The 68th run, at column 134: row 2, column 54.
    let at = pos(&c, t, first + 1, 54);
    let link = link_at(&mut c, t, 1, at).expect("a link");
    assert_eq!(link.ranges.len(), 64);
    assert!(
        link.ranges.iter().any(|r| r.start <= at && at <= r.end),
        "the run under the pointer is kept: {:?}",
        link.ranges.last()
    );
}

#[test]
fn link_at_answers_once_for_a_gone_position() {
    let (server, spawner) = server_with(|cfg| cfg.settings.emulator.scrollback = 10);
    let (mut c, t) = attach(&server);
    print(
        &mut c,
        &spawner,
        t,
        "https://gone.example\r\n",
        "https://gone.example",
    );
    let r = wait_row(&mut c, t, "https://gone.example");
    let at = pos(&c, t, r, 2);
    print(&mut c, &spawner, t, &numbered("x", 0..100), "x99");
    assert_eq!(link_at(&mut c, t, 1, at), None);
    // A later answer proves no second one was queued before it.
    c.send(&ClientMsg::Span {
        term: TerminalId::from(t),
        request: 2,
        at,
        kind: SpanKind::Word,
        word_chars: WireText::default(),
    });
    c.wait_until("the span", |c| !c.spans.is_empty());
    assert_eq!(c.links, [(1, None)]);
}

/// A label for each message `synced_follows_every_earlier_reply`,
/// `two_syncs_with_one_id_are_each_answered` and
/// `a_window_closed_while_a_query_waits_answers_it_and_its_sync_first` follow;
/// `None` for the rest.
fn barrier_label(m: &ServerMsg) -> Option<String> {
    match m {
        ServerMsg::SearchResult { request, .. } => Some(format!("search {request}")),
        ServerMsg::SelectedText { text } => Some(format!("selected {}", text.as_str())),
        ServerMsg::Synced { id } => Some(format!("synced {id}")),
        ServerMsg::Link { request, .. } => Some(format!("link {request}")),
        _ => None,
    }
}

/// `Synced` comes after every reply the messages sent before its `Sync` caused, the answers to
/// queries still waiting for a locked terminal included, while a later message is answered first.
#[test]
fn the_synced_follows_every_earlier_reply() {
    let f = Locking::start();
    let (mut a, t) = attach(&f.server);
    let needle = print_needle(&mut a, &f.spawner, t);
    let state = f.state(t);

    let guard = state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free");
    a.send(&search_needle(&a, t, 2));
    a.send(&select_msg(t, needle));
    // A link query runs in the same line as the others: `Synced` follows its answer too.
    a.send(&ClientMsg::LinkAt {
        term: TerminalId::from(t),
        request: 4,
        at: needle.start,
    });
    a.send(&ClientMsg::Sync { id: 7 });
    // Sent after the `Sync`: its view shows the router handled the `Sync` too.
    a.send(&ClientMsg::NewTab { cwd_from: None });
    let mut order = Vec::new();
    a.wait_for("the new tab's view", |c, m| {
        order.extend(barrier_label(m));
        c.workspace.as_ref().is_some_and(|w| w.tabs.len() == 2)
    });
    assert!(
        order.is_empty(),
        "nothing before the lock is let go: {order:?}"
    );
    drop(guard);

    a.wait_for("the Synced", |_, m| {
        order.extend(barrier_label(m));
        matches!(m, ServerMsg::Synced { .. })
    });
    assert_eq!(order, ["search 2", "selected needle", "link 4", "synced 7"]);
}

/// A window closed while its queries wait for a locked terminal: each is answered (empty, as it
/// never ran) and the `Sync` behind them gets its `Synced`, all before `WindowClosed`. Closing the
/// window's only terminal takes no terminal lock, so the close goes through with the lock held.
#[test]
fn a_window_closed_while_a_query_waits_answers_it_and_its_sync_first() {
    let f = Locking::start();
    let (mut a, t) = attach(&f.server);
    let needle = print_needle(&mut a, &f.spawner, t);
    let state = f.state(t);

    let guard = state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free");
    a.send(&search_needle(&a, t, 2));
    a.send(&select_msg(t, needle));
    a.send(&ClientMsg::Sync { id: 7 });
    a.send(&ClientMsg::CloseTerminal {
        term: TerminalId::from(t),
    });
    let mut order = Vec::new();
    a.wait_for("the WindowClosed", |c, m| {
        order.extend(barrier_label(m));
        c.window_closed
    });
    drop(guard);
    assert_eq!(order, ["search 2", "selected ", "synced 7"]);
}

/// Adversarial: two `Sync`s with one id each get their own `Synced`, in order: the first, with no
/// query waiting, at once; the second after the query sent between them.
#[test]
fn two_syncs_with_one_id_are_each_answered() {
    let f = Locking::start();
    let (mut a, t) = attach(&f.server);
    let needle = print_needle(&mut a, &f.spawner, t);
    let state = f.state(t);

    let guard = state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free");
    a.send(&ClientMsg::Sync { id: 5 });
    a.send(&select_msg(t, needle));
    a.send(&ClientMsg::Sync { id: 5 });
    a.send(&ClientMsg::NewTab { cwd_from: None });
    let mut order = Vec::new();
    a.wait_for("the first Synced and the new tab's view", |c, m| {
        order.extend(barrier_label(m));
        !order.is_empty() && c.workspace.as_ref().is_some_and(|w| w.tabs.len() == 2)
    });
    assert_eq!(
        order,
        ["synced 5"],
        "only the first, while the lock is held"
    );
    drop(guard);

    a.wait_for("the second Synced", |_, m| {
        order.extend(barrier_label(m));
        order.len() == 3
    });
    assert_eq!(order, ["synced 5", "selected needle", "synced 5"]);
}

/// Adversarial: a window that floods `Sync` without reading is dropped at its queue budget, as a
/// flood of queries is (`a_window_flooding_queries_without_reading_is_dropped`): each `Sync` is
/// counted until its `Synced` is written. Behind a query waiting for a locked terminal, every
/// `Sync` stays queued; with nothing to wait for, each `Synced` is written at once, until the
/// socket's send buffer is full and the writer blocks.
#[test]
fn a_window_flooding_syncs_without_reading_is_dropped() {
    let f = Locking::start_with(|cfg| {
        cfg.queue_budget = QueueBudget {
            bytes: 1024 * 1024,
            msgs: 64,
        };
    });
    let (mut b, b_term) = attach(&f.server);
    for (n, behind_a_query) in [true, false].into_iter().enumerate() {
        let x = f.server.connect_with(ClientOptions {
            read: false,
            attach: AttachTo::NewWorkspace {
                cwd_from: None,
                name: None,
            },
            ..ClientOptions::default()
        });
        let view = x.workspace.as_ref().expect("a workspace");
        let (ws, xt) = (view.id, active_terms(view)[0]);
        let state = f.state(xt);
        let guard = state
            .try_lock_for(Duration::from_secs(5))
            .expect("the terminal is free");
        if behind_a_query {
            x.send(&select_msg(xt, PosRange::default()));
        }
        for id in 0..20_000 {
            if x.try_send(&ClientMsg::Sync { id }).is_err() {
                break; // already dropped
            }
        }
        b.wait_until(
            &format!("the window flooding syncs dropped (behind a query: {behind_a_query})"),
            |c| {
                c.workspaces
                    .as_ref()
                    .is_some_and(|l| l.iter().any(|s| s.id == ws && !s.shown))
            },
        );
        drop(guard);
        // Another window still works.
        type_reaches(&mut b, &f.spawner, b_term, &format!("echo alive{n}\n"));
    }
}

#[test]
fn shell_spans_find_history_and_copy_exact_output() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(
        &mut c,
        &spawner,
        t,
        "\x1b]133;A\x07$ echo\r\n\x1b]133;C\x07first line\r\nsecond line\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ next",
        "$ next",
    );
    let row = wait_row(&mut c, t, "$ echo");
    let first = pos(&c, t, row, 0);
    let second = pos(&c, t, row + 3, 0);
    let term = TerminalId::from(t);
    let span = |c: &mut TestClient, kind, at| {
        c.send(&ClientMsg::Span {
            term,
            request: 5,
            at,
            kind,
            word_chars: WireText::default(),
        });
        c.wait_until("a span", |c| !c.spans.is_empty());
        c.spans.pop().expect("an answer").1
    };
    let output = span(&mut c, SpanKind::LastCommandOutput, second).expect("last output");
    assert_eq!(select_range(&mut c, t, output), "first line\nsecond line");
    assert_eq!(span(&mut c, SpanKind::CommandOutput, second), None);
    print(&mut c, &spawner, t, &numbered("\r\nline", 0..50), "line49");
    let prompt = PosRange::new(first, first);
    assert_eq!(span(&mut c, SpanKind::PreviousPrompt, second), Some(prompt));
    assert_eq!(
        span(&mut c, SpanKind::CommandPrompt, output.start),
        Some(prompt)
    );
    assert_eq!(
        span(&mut c, SpanKind::NextPrompt, first),
        Some(PosRange::new(second, second))
    );
    assert_eq!(span(&mut c, SpanKind::CommandOutput, first), Some(output));
    c.send(&ClientMsg::ScrollToTop { term, at: first });
    assert_eq!(wait_row(&mut c, t, "$ echo"), 0);
}

#[test]
fn the_previous_failed_command_is_found_past_commands_that_succeeded() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    print(
        &mut c,
        &spawner,
        t,
        "\x1b]133;A\x07$ bad\r\n\x1b]133;C\x07no\r\n\x1b]133;D;1\x07\x1b]133;A\x07$ good\r\n\x1b]133;C\x07yes\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ next",
        "$ next",
    );
    let bad = wait_row(&mut c, t, "$ bad");
    let next = wait_row(&mut c, t, "$ next");
    let (bad, next) = (pos(&c, t, bad, 0), pos(&c, t, next, 0));
    let mut span = |at| {
        c.send(&ClientMsg::Span {
            term: TerminalId::from(t),
            request: 5,
            at,
            kind: SpanKind::PreviousFailed,
            word_chars: WireText::default(),
        });
        c.wait_until("a span", |c| !c.spans.is_empty());
        c.spans.pop().expect("an answer").1
    };
    assert_eq!(span(next), Some(PosRange::new(bad, bad)));
    assert_eq!(span(bad), None);
}

#[test]
fn quick_select_returns_only_the_requested_viewport_and_keeps_copy_targets_distinct() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    let line = "https://a.example abcdef1 192.0.2.1 TASK-503";
    print(&mut c, &spawner, t, line, line);
    let top = pos(&c, t, 0, 0);
    c.send(&ClientMsg::QuickSelect {
        patterns: [witty_protocol::WireText::cut("TASK-[0-9]+")].into(),
        term: t.into(),
        request: 4,
        top,
    });
    c.wait_until("quick matches", |c| !c.quick_matches.is_empty());
    let (id, matches) = c.quick_matches.pop().expect("answer");
    assert_eq!(id, 4);
    let texts: Vec<_> = matches
        .into_iter()
        .map(|m| (select_range(&mut c, t, m.range), m.link))
        .collect();
    assert_eq!(
        texts,
        [
            ("https://a.example".to_owned(), true),
            ("abcdef1".into(), false),
            ("192.0.2.1".into(), false),
            ("TASK-503".into(), false)
        ]
    );
    print(&mut c, &spawner, t, &numbered("\r\nx", 0..50), "x49");
    c.send(&ClientMsg::QuickSelect {
        patterns: [witty_protocol::WireText::cut("TASK-[0-9]+")].into(),
        term: t.into(),
        request: 5,
        top,
    });
    c.wait_until("stale viewport", |c| !c.quick_matches.is_empty());
    assert_eq!(c.quick_matches, [(5, Vec::new())]);
}

#[test]
fn dropped_paths_use_bracketed_paste_only_while_local() {
    let (server, spawner) = server();
    let (mut c, t) = attach(&server);
    let drop = ClientMsg::DropPaths {
        term: t.into(),
        text: WireText::cut("'/tmp/a b' '/tmp/-c'"),
    };
    print(&mut c, &spawner, t, "\x1b[?2004hlocal\r\n", "local");
    c.send(&drop);
    c.sync();
    assert_eq!(
        common::written(&spawner, t),
        "\x1b[200~'/tmp/a b' '/tmp/-c'\x1b[201~"
    );
    print(
        &mut c,
        &spawner,
        t,
        "\x1b]7;file://elsewhere/tmp\x1b\\remote\r\n",
        "remote",
    );
    c.send(&drop);
    c.sync();
    assert_eq!(common::written(&spawner, t), "");
    assert!(c.notices.iter().any(|n| n.contains("remote")));
    print(
        &mut c,
        &spawner,
        t,
        "\x1b]7;file:///tmp\x1b\\back\r\n",
        "back",
    );
    c.send(&drop);
    c.sync();
    assert_eq!(
        common::written(&spawner, t),
        "\x1b[200~'/tmp/a b' '/tmp/-c'\x1b[201~"
    );
}

#[test]
fn dropped_paths_recheck_the_owner_and_stack_even_between_broadcasts() {
    use common::{subscribe_and_sync, written};
    use witty_protocol::{BroadcastChoice::Selected, BroadcastInput, PaneAction, SplitDir};
    let (server, spawner) = server();
    let (mut owner, left) = attach(&server);
    owner.send(&ClientMsg::Split {
        term: TerminalId(left),
        dir: SplitDir::Right,
    });
    let view = owner.wait_workspace(|ws| ws.terminals.len() == 2);
    let [left, right] = <[u64; 2]>::try_from(active_terms(&view)).expect("two panes");
    let tab = view.tabs[0].id;
    let broadcast = ClientMsg::Broadcast {
        tab,
        focused: view.tabs[0].focused().expect("focused pane"),
        members: [(TerminalId(left), Selected), (TerminalId(right), Selected)].into(),
        input: BroadcastInput::Text(WireText::cut("g")),
    };
    let paths = |id| ClientMsg::DropPaths {
        term: TerminalId(id),
        text: WireText::cut("'/tmp/only here'"),
    };
    let (mut other, _) = attach(&server);
    other.send(&paths(right));
    other.sync();
    owner.send(&ClientMsg::WindowFocused { focused: true });
    owner.send(&broadcast);
    owner.send(&paths(right));
    owner.send(&broadcast);
    owner.sync();
    assert_eq!(written(&spawner, left), "gg");
    assert_eq!(written(&spawner, right), "g'/tmp/only here'g");

    owner.send(&ClientMsg::ArrangePane {
        tab,
        term: TerminalId(left),
        action: PaneAction::StackWith(TerminalId(right)),
    });
    owner.wait_workspace(|ws| ws.tabs[0].hidden_member(TerminalId(right)));
    owner.send(&paths(right));
    owner.send(&paths(left));
    owner.sync();
    assert_eq!(written(&spawner, right), "");
    assert_eq!(written(&spawner, left), "'/tmp/only here'");

    subscribe_and_sync(&mut owner);
    owner.send(&paths(left));
    owner.sync();
    assert_eq!(written(&spawner, left), "");
}
