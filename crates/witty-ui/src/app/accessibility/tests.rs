use super::super::ClientApp;
use super::super::test_support::{FrameIn, split, term, term_view};
use egui::accesskit::{Live, Node, Role, TreeUpdate};
use witty_protocol::{CursorView, SplitDir, flags};

fn app() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.ctx.enable_accesskit();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.mirror.focus(term(1));
    for (n, text) in [(1, "a"), (2, "z")] {
        let mut v = term_view(4, 2, 0, 0);
        v.grid.row_mut(0)[0].text = text.into();
        app.add_term(term(n), v);
    }
    app.settle();
    app
}

fn frame(app: &mut ClientApp, input: FrameIn) -> TreeUpdate {
    app.frame(input)
        .platform_output
        .accesskit_update
        .expect("enabled")
}

/// A frame, and one a second later: a change may take two trees.
fn frames(app: &mut ClientApp, input: impl Fn() -> FrameIn) -> TreeUpdate {
    frame(app, input());
    frame(app, input().after(1.0))
}

fn terminal(tree: &TreeUpdate) -> Option<&Node> {
    tree.nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Terminal)
        .map(|(_, n)| n)
}

fn text(tree: &TreeUpdate) -> String {
    let terminal = terminal(tree).expect("focused terminal");
    assert_eq!(
        tree.nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .unwrap()
            .1
            .role(),
        Role::Terminal
    );
    terminal
        .children()
        .iter()
        .map(|child| {
            let (_, run) = tree
                .nodes
                .iter()
                .find(|(id, _)| id == child)
                .expect("text run");
            assert_eq!(run.role(), Role::TextRun);
            run.value().unwrap()
        })
        .collect()
}

fn announcements(tree: &TreeUpdate) -> Vec<&str> {
    tree.nodes
        .iter()
        .filter(|(_, node)| node.live() == Some(Live::Polite))
        .filter_map(|(_, node)| node.label())
        .collect()
}

#[test]
fn wide_combining_wrapped_text_and_caret() {
    let mut app = app();
    let v = app.mirror.term_mut(term(1)).unwrap();
    let row = v.grid.row_mut(0);
    row[1].text = "中".into();
    row[1].style.flags = flags::WIDE;
    row[2].wide_spacer = true;
    row[3].text = "e\u{301}".into();
    v.row_starts[1].line = 0;
    v.row_starts[1].offset = 4;
    v.grid.row_mut(1)[0].text = "x".into();
    v.grid.row_mut(1)[1].text = "p".into();
    v.grid.row_mut(1)[1].style.flags = flags::HIDDEN;
    v.program_cursor = CursorView {
        visible: true,
        row: 0,
        col: 3,
        ..Default::default()
    };
    let out = frame(&mut app, FrameIn::idle());
    assert_eq!(text(&out), "a中e\u{301}x");
    let node = terminal(&out).unwrap();
    let caret = node.text_selection().unwrap();
    assert_eq!(caret.focus, caret.anchor);
    assert_eq!(caret.focus.node, node.children()[0]);
    assert_eq!(caret.focus.character_index, 2);
    let (_, run) = out
        .nodes
        .iter()
        .find(|(id, _)| *id == caret.focus.node)
        .unwrap();
    assert_eq!(run.character_lengths(), &[1, 3, 3]);
    assert_eq!(run.character_widths().unwrap(), &[8.0, 16.0, 8.0]);
}

#[test]
fn only_the_focused_visible_pane_has_terminal_text() {
    let mut app = app();
    let tree = frame(&mut app, FrameIn::idle());
    assert_eq!(text(&tree), "a");
    assert_eq!(terminal(&tree).unwrap().text_selection(), None);
    assert_eq!(announcements(&tree), [] as [&str; 0]);
    app.mirror.focus(term(2));
    let tree = frame(&mut app, FrameIn::idle());
    assert_eq!(text(&tree), "z");
    assert_eq!(announcements(&tree), [] as [&str; 0]);
    let out = frame(&mut app, FrameIn::idle().focused(false));
    assert!(terminal(&out).is_none());
    assert_eq!(announcements(&out), [] as [&str; 0]);
}

#[test]
fn burst_announces_only_the_latest_changed_output() {
    let mut app = app();
    let mut write = |s: &str, dt| {
        app.mirror.term_mut(term(1)).unwrap().grid.row_mut(0)[1].text = s.into();
        let update = frame(&mut app, FrameIn::idle().after(dt));
        announcements(&update)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(write("b", 1.0), ["b"]);
    assert_eq!(write("c", 0.02), Vec::<String>::new());
    assert_eq!(write("d", 0.02), Vec::<String>::new());
    assert_eq!(write("d", 1.0), ["d"]);
    assert_eq!(write("d", 1.0), Vec::<String>::new());
}

#[test]
fn previous_prompt_moves_readable_text_without_announcing_history_as_output() {
    use crate::command::Command;
    use witty_protocol::{ClientMsg, Pos, PosRange, ScreenView, ServerMsg, SpanKind};

    let mut app = app();
    let t = term(1);
    app.take_sent();
    app.run(Command::PreviousPrompt(t));
    let sent = app.take_sent();
    let [
        ClientMsg::Span {
            request,
            kind: SpanKind::PreviousPrompt,
            ..
        },
    ] = sent.as_slice()
    else {
        panic!("missing prompt request {sent:?}")
    };
    let prompt = Pos::new(ScreenView::Primary, 0, 0);
    app.handle(ServerMsg::Span {
        term: t,
        request: *request,
        range: Some(PosRange::new(prompt, prompt)),
    });
    assert_eq!(
        app.take_sent(),
        [ClientMsg::ScrollToTop {
            term: t,
            at: prompt
        }]
    );
    let mut history = term_view(4, 2, 10, 5);
    history.grid.row_mut(0)[0].text = "$".into();
    app.add_term(t, history);
    let tree = frames(&mut app, FrameIn::idle);
    assert_eq!(text(&tree), "$");
    assert_eq!(announcements(&tree), Vec::<&str>::new());
}

#[test]
fn a_long_row_keeps_its_caret_and_limits_speech() {
    let mut app = app();
    let mut view = term_view(360, 2, 0, 0);
    view.program_cursor = CursorView {
        row: 0,
        col: 341,
        visible: true,
        ..Default::default()
    };
    app.add_term(term(1), view);
    let wide = || {
        FrameIn::idle().screen(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(6400.0, 400.0),
        ))
    };
    frames(&mut app, wide);
    frame(&mut app, wide().after(1.0));
    for c in app.mirror.term_mut(term(1)).unwrap().grid.row_mut(0) {
        c.text = "x".into();
    }
    let tree = frame(&mut app, wide());
    assert_eq!(text(&tree), "x".repeat(360));
    let node = terminal(&tree).unwrap();
    let cursor = node.text_selection().unwrap().focus;
    assert_eq!(cursor.node, node.children()[1]);
    assert!(cursor.character_index < 255);
    assert_eq!(announcements(&tree), ["x".repeat(256)]);
}

#[test]
fn moving_an_unchanged_screen_does_not_replay_it() {
    let mut app = app();
    let v = app.mirror.term_mut(term(1)).unwrap();
    for p in &mut v.row_starts {
        p.line += 20;
    }
    let tree = frame(&mut app, FrameIn::idle());
    assert_eq!(announcements(&tree), [] as [&str; 0]);
    let v = app.mirror.term_mut(term(1)).unwrap();
    v.grid.row_mut(0)[0].text.clear();
    v.grid.row_mut(1)[0].text = "β".into();
    for p in &mut v.row_starts {
        p.line += 1;
    }
    assert_eq!(announcements(&frame(&mut app, FrameIn::idle())), ["β"]);
}

#[test]
fn output_while_hidden_is_not_replayed_on_focus() {
    let mut app = app();
    app.frame(FrameIn::idle().focused(false).hidden());
    app.mirror.term_mut(term(1)).unwrap().grid.row_mut(0)[1].text = "x".into();
    let tree = frame(&mut app, FrameIn::idle());
    assert_eq!(text(&tree), "ax");
    assert_eq!(announcements(&tree), [] as [&str; 0]);
}

#[test]
fn a_pinned_float_masks_wide_text_its_caret_and_header_in_the_tree_and_updates() {
    let mut app = app();
    let mut ws = app.mirror.workspace().unwrap().clone();
    ws.tabs[0].layers = [(
        term(2),
        witty_protocol::PaneLayer::Float {
            pinned: true,
            order: 0,
        },
    )]
    .into();
    app.show(ws);
    app.settle();
    let (cols, rows) = app.cells_in(app.mirror.pane(term(1)).unwrap().grid);
    app.add_term(term(1), term_view(cols, rows, 0, 0));
    app.settle();
    let cover = app.mirror.pane(term(2)).unwrap().outer;
    let edge = app.cell(term(1), cover.left_center()).unwrap();
    let header = app
        .cell(term(1), app.mirror.headers()[0].1.center())
        .unwrap();
    let view = app.mirror.term_mut(term(1)).unwrap();
    let row = view.grid.row_mut(edge.row);
    row[0].text = "v".into();
    let n = usize::from(edge.col);
    row[n - 1].text = "中".into();
    row[n - 1].style.flags = flags::WIDE;
    row[n].wide_spacer = true;
    row[n + 1].text = "x".into();
    row[usize::from(cols) - 1].text = "r".into();
    view.grid.row_mut(header.row)[usize::from(header.col)].text = "h".into();
    view.program_cursor = CursorView {
        row: edge.row,
        col: edge.col,
        visible: true,
        ..Default::default()
    };
    let tree = frames(&mut app, FrameIn::idle);
    assert_eq!(
        text(&tree).split_whitespace().collect::<Vec<_>>(),
        ["v", "r"]
    );
    assert!(terminal(&tree).unwrap().text_selection().is_none());
    assert!(!announcements(&tree).concat().contains(['中', 'x', 'h']));
    app.mirror.term_mut(term(1)).unwrap().grid.row_mut(edge.row)[n + 1].text = "s".into();
    let updated = frame(&mut app, FrameIn::idle());
    assert_eq!(announcements(&updated), [] as [&str; 0]);
}

#[test]
fn scratch_hides_even_a_partly_covered_row_of_the_focused_pane() {
    let mut app = app();
    let ws = app.mirror.workspace().unwrap().clone();
    app.show(super::super::test_support::with_scratch(ws, term(9)));
    app.add_term(term(9), term_view(80, 10, 0, 0));
    app.drop_scratch_keyboard();
    app.settle();
    let (cols, rows) = app.cells_in(app.mirror.pane(term(1)).unwrap().grid);
    app.add_term(term(1), term_view(cols, rows, 0, 0));
    app.settle();
    let y = app.mirror.scratch_rect().unwrap().bottom() - 0.1;
    let x = app.shown_of(term(1)).unwrap().center().x;
    let edge = app.cell(term(1), egui::pos2(x, y)).unwrap();
    let v = app.mirror.term_mut(term(1)).unwrap();
    v.grid.row_mut(edge.row)[0].text = "s".into();
    v.grid.row_mut(edge.row + 1)[0].text = "v".into();
    let tree = frame(&mut app, FrameIn::idle());
    assert_eq!(text(&tree).trim(), "v");
    assert!(!announcements(&tree).concat().contains('s'));
}
