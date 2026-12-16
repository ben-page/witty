//! The Overview's texts in windows of many widths: each stays in the room its
//! row, the preview's heading or the search box has for it, elided with `…`,
//! or is not drawn where not even the `…` fits. A preview with no room is not
//! drawn, takes no keys, and the server is not told of it.

use egui::{Event, FullOutput, Key, Modifiers, Rect, Shape, vec2};
use jetty_config::RowLayout;
use jetty_protocol::{
    AttentionView, BranchView, ClientMsg, ContextView, KeyKind, OverviewRequest, ServerMsg,
    SplitDir, StatusView, TerminalId, WireChars, WirePath,
};

use super::connection::{Server, connected};
use super::overview_tests::{
    jetty_view, move_keyboard, paste_into_the_preview, select_term, with_two_cards,
};
use super::overview_toolbar_tests::{dressed, layout, settled_in};
use super::paste_tests::{LARGE_LINES_UNBRACKETED, large_lines};
use super::test_support::{FrameIn, button, callback_rects, split, term, term_view, window};
use super::{ClientApp, Dialog};
use crate::conn::Connection;
use crate::mirror::test_views::{tabs, update};
use crate::overview::toolbar_layout::parts;
use crate::overview::{GroupBy, KeyboardAt, Row, RowAction};
use crate::test_events::{press, press_with, release};

/// A text the Overview drew.
#[derive(Debug)]
struct Drawn {
    text: String,
    /// Where its galley is, what its clip rect hides included.
    rect: Rect,
    clip: Rect,
}

impl Drawn {
    /// The part of it that shows.
    fn seen(&self) -> Rect {
        self.rect.intersect(self.clip)
    }
}

/// Where the scrim over the window is among `out`'s shapes: the Overview's are
/// the ones after it.
fn scrim(app: &ClientApp, out: &FullOutput) -> usize {
    out.shapes
        .iter()
        .position(|c| matches!(&c.shape, Shape::Rect(r) if r.fill == app.chrome.scrim))
        .expect("the scrim")
}

/// Every text the Overview drew in `out`: what comes after the scrim over the
/// window, less what is clipped away whole.
fn overview_texts(app: &ClientApp, out: &FullOutput) -> Vec<Drawn> {
    fn walk(s: &Shape, clip: Rect, all: &mut Vec<Drawn>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, all)),
            Shape::Text(t) if !t.galley.rect.is_negative() => all.push(Drawn {
                // What is drawn: `galley.text()` is the text before its cut.
                text: t.galley.rows.iter().map(|r| r.text()).collect(),
                rect: t.galley.rect.translate(t.pos.to_vec2()),
                clip,
            }),
            _ => {}
        }
    }
    let mut all = Vec::new();
    for c in &out.shapes[scrim(app, out)..] {
        walk(&c.shape, c.clip_rect, &mut all);
    }
    all.retain(|t| t.seen().is_positive());
    all
}

/// Every rect drawn on the Overview's sheet in `out`, filled or outlined, as far
/// as its clip rect shows it; the sheet's shadow is left out.
fn overview_rects(app: &ClientApp, out: &FullOutput) -> Vec<Rect> {
    fn walk(s: &Shape, clip: Rect, all: &mut Vec<Rect>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, all)),
            Shape::Rect(r) if r.blur_width == 0.0 => all.push(r.rect.intersect(clip)),
            _ => {}
        }
    }
    let mut all = Vec::new();
    for c in &out.shapes[scrim(app, out) + 1..] {
        walk(&c.shape, c.clip_rect, &mut all);
    }
    all.retain(Rect::is_positive);
    all
}

/// The rows drawn in `list`: each is clipped to its own rect.
fn rows_drawn(out: &FullOutput, list: Rect) -> Vec<Rect> {
    let mut rows: Vec<Rect> = Vec::new();
    for clip in out.shapes.iter().map(|c| c.clip_rect) {
        let as_wide =
            (clip.left() - list.left()).abs() < 1.0 && (clip.width() - list.width()).abs() < 1.0;
        if as_wide && clip.height() < list.height() && !rows.contains(&clip) {
            rows.push(clip);
        }
    }
    rows
}

/// [`with_two_cards`] in a window's fonts and style, its terminal 2 with
/// everything a row can show: New output, a 24-character branch, a long folder,
/// muted, titled `title`.
fn with_a_full_row(title: &str) -> ClientApp {
    full_row_in(title, None)
}

/// [`with_a_full_row`], terminals 1 and 2 in `worktrees`: in two, the workspace
/// grouping lists each under its own, a step further in.
fn full_row_in(title: &str, worktrees: Option<[&str; 2]>) -> ClientApp {
    with_row_2(title, StatusView::NewOutput, worktrees)
}

/// [`full_row_in`] with terminal 2's status `status`.
fn with_row_2(title: &str, status: StatusView, worktrees: Option<[&str; 2]>) -> ClientApp {
    let mut app = dressed(with_two_cards());
    let mut view = jetty_view(&app);
    let t = &mut view.workspaces[0].tabs[0].terminals[1];
    t.title = WireChars::cut(title);
    t.view.status = status;
    t.attention = AttentionView::Muted;
    t.cwd = WirePath::new("/home/someone/projects/a-long-folder/of-a-repository");
    let mut c = ContextView::default();
    c.repo = WirePath::new("/src/jetty/.git").expect("fits");
    c.repo_name = WireChars::cut("jetty");
    c.branch = BranchView::Named(WireChars::cut("feature/a-24-char-branch"));
    t.view.context = Some(c.clone());
    if let Some(roots) = worktrees {
        for (t, root) in view.workspaces[0].tabs[0].terminals.iter_mut().zip(roots) {
            c.worktree = WirePath::new(root);
            t.view.context = Some(c.clone());
        }
    }
    app.overview_view(view);
    app
}

/// [`with_a_full_row`] with no repository, so no branch, and no mark.
fn with_a_bare_row(title: &str) -> ClientApp {
    let mut app = with_a_full_row(title);
    let mut view = jetty_view(&app);
    let t = &mut view.workspaces[0].tabs[0].terminals[1];
    t.title = WireChars::cut(title);
    t.view.status = StatusView::NewOutput;
    app.overview_view(view);
    app
}

/// `[overview] rows` reloaded to `rows`.
fn set_rows(app: &mut ClientApp, rows: RowLayout) {
    let mut new = app.settings.get().clone();
    new.overview.rows = rows;
    app.reload_file(new);
}

#[test]
fn row_texts_never_overlap_in_a_narrow_list() {
    let mut app = with_a_full_row("zsh");
    for rows in [RowLayout::Auto, RowLayout::OneLine, RowLayout::TwoLine] {
        set_rows(&mut app, rows);
        for group in [GroupBy::Workspace, GroupBy::Status] {
            app.overview.as_mut().expect("open").set_group(group);
            for w in [400.0, 240.0] {
                let screen = window(w, 800.0);
                let out = settled_in(&mut app, screen);
                assert_eq!(app.settings.get().overview.rows, rows);
                let list = layout(&app, screen).list;
                let texts = overview_texts(&app, &out);
                let drawn = rows_drawn(&out, list);
                assert!(drawn.len() >= 2, "{drawn:?}");
                let has_title = texts.iter().any(|t| t.text == "zsh");
                assert!(has_title || w < 400.0, "{w} wide, {rows:?}, {group:?}");
                for row in drawn {
                    let own: Vec<&Drawn> =
                        texts.iter().filter(|t| row.contains_rect(t.clip)).collect();
                    let case = format!("{w} wide, {rows:?}, {group:?}: {own:#?} in {row:?}");
                    assert!(!own.is_empty(), "{case}");
                    for (i, t) in own.iter().enumerate() {
                        assert!(row.contains_rect(t.seen()), "{case}");
                        // Only a folder is clipped, to what follows its `…`;
                        // the row's edge cuts nothing.
                        assert!(t.rect.right() <= row.right(), "{case}");
                        assert!(
                            t.rect.left() >= row.left() || t.clip.left() > row.left(),
                            "{case}"
                        );
                        // Two lines' boxes share half a point of leading.
                        let seen = t.seen().shrink2(vec2(0.1, 1.0));
                        assert!(
                            own[i + 1..].iter().all(|o| !seen.intersects(o.seen())),
                            "{case}"
                        );
                    }
                }
            }
        }
    }
}

/// What terminal 2's row draws in `app`'s window of `screen`, from left to
/// right.
fn full_row(app: &mut ClientApp, screen: Rect) -> Vec<String> {
    let out = settled_in(app, screen);
    let mut rows = rows_drawn(&out, layout(app, screen).list);
    rows.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let ov = app.overview.as_ref().expect("open");
    let i = ov
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { id, .. } if *id == term(2)))
        .expect("the terminal's row");
    let mut texts = overview_texts(app, &out);
    texts.retain(|t| rows[i].contains_rect(t.clip));
    texts.sort_by(|a, b| a.seen().left().total_cmp(&b.seen().left()));
    texts.into_iter().map(|t| t.text).collect()
}

/// The windows from the smallest to 400 points wide.
fn narrow_windows() -> impl Iterator<Item = (u16, Rect)> {
    (240..=400).map(|w| (w, window(f32::from(w), 800.0)))
}

#[test]
fn a_narrow_row_keeps_room_for_its_title() {
    for worktrees in [None, Some(["/src/other", "/src/jetty"])] {
        let mut short = full_row_in("zsh", worktrees);
        let mut long = full_row_in("cargo test --workspace", worktrees);
        for (w, screen) in narrow_windows() {
            let row = full_row(&mut short, screen);
            let case = format!("{w} wide, {worktrees:?}: {row:?}");
            assert_eq!(row[0], "zsh", "{case}");
            assert!(row[1].starts_with("New") || row.len() == 3, "{case}");

            let row = full_row(&mut long, screen);
            let case = format!("{w} wide, {worktrees:?}: {row:?}");
            // Beside the branch or without it, some of the title reads.
            let title = row[0].trim_end_matches('\u{2026}');
            assert!(
                title.len() >= 3 && "cargo test --workspace".starts_with(title),
                "{case}"
            );
            let status = row.last().expect("a status");
            assert!(status.starts_with("New"), "{case}");
        }
    }
    // Outside a repository, and with no mark: the title and the status alone.
    for title in ["zsh", "htop"] {
        let mut app = with_a_bare_row(title);
        for (w, screen) in narrow_windows() {
            let row = full_row(&mut app, screen);
            let case = format!("{w} wide, no context: {row:?}");
            assert_eq!(row.len(), 2, "{case}");
            assert_eq!(row[0], title, "{case}");
            assert!(row[1].starts_with("New"), "{case}");
        }
    }
}

#[test]
fn a_list_at_its_least_width_keeps_every_rows_branch() {
    // Between these the list is as wide as it is at its least.
    let screens = [window(500.0, 800.0), window(700.0, 800.0)];
    let worktrees = Some(["/src/other", "/src/jetty"]);
    for title in ["cargo test --workspace", "nvim src/main.rs"] {
        // The longest status words leave the least.
        for status in [
            StatusView::NewOutput,
            StatusView::GoneQuiet,
            StatusView::NeedsYou,
            StatusView::Working,
        ] {
            let mut app = with_row_2(title, status, worktrees);
            for screen in screens {
                let row = full_row(&mut app, screen);
                let case = format!("{} wide, {status:?}: {row:?}", screen.width());
                assert!((layout(&app, screen).list.width() - 280.0).abs() < 0.1);
                assert_eq!(row.len(), 3, "{case}");
                let shown = row[0].trim_end_matches('\u{2026}');
                assert!(shown.len() >= 3 && title.starts_with(shown), "{case}");
                assert!(row[1].starts_with("feature/"), "{case}");
            }
        }
    }
}

#[test]
fn a_narrow_one_line_row_keeps_its_title() {
    for title in ["zsh", "cargo test --workspace"] {
        let mut app = with_a_full_row(title);
        set_rows(&mut app, RowLayout::OneLine);
        app.overview
            .as_mut()
            .expect("open")
            .set_group(GroupBy::Status);
        for (w, screen) in narrow_windows() {
            let row = full_row(&mut app, screen);
            let shown = row
                .iter()
                .map(|t| t.trim_end_matches('\u{2026}'))
                .any(|t| t.len() >= 3 && title.starts_with(t));
            assert!(shown, "{w} wide: {row:?}");
        }
    }
}

/// Selects the first row `wanted` takes, so the preview follows it.
fn select(app: &mut ClientApp, wanted: impl Fn(&Row) -> bool) {
    app.refresh_overview();
    let ov = app.overview.as_mut().expect("open");
    let i = ov.rows().iter().position(wanted).expect("the row");
    ov.select(i);
}

#[test]
fn no_text_of_the_overview_leaves_the_sheet() {
    let mut app = with_a_full_row(&"long ".repeat(40));
    for group in [GroupBy::Workspace, GroupBy::Status] {
        app.overview.as_mut().expect("open").set_group(group);
        for previewed in [None, Some(term(2))] {
            select(&mut app, |r| match (r, previewed) {
                (Row::Terminal { id, .. }, Some(t)) => *id == t,
                (Row::Workspace { .. } | Row::QuietHeader { .. }, None) => true,
                _ => false,
            });
            for (w, h) in [
                (1280.0, 800.0),
                (800.0, 800.0),
                (500.0, 800.0),
                (460.0, 800.0),
                (400.0, 800.0),
                (300.0, 800.0),
                (240.0, 800.0),
                (1280.0, 160.0),
                (800.0, 200.0),
            ] {
                let case = format!("{w}x{h}, {group:?}, previewed: {previewed:?}");
                let screen = window(w, h);
                let out = settled_in(&mut app, screen);
                assert_eq!(app.previewed(), previewed, "{case}");
                let r = layout(&app, screen);
                let texts = overview_texts(&app, &out);
                for t in &texts {
                    assert!(r.sheet.contains_rect(t.seen()), "{case}: {t:?}");
                }
                for rect in overview_rects(&app, &out) {
                    assert!(r.sheet.contains_rect(rect), "{case}: {rect:?}");
                }
                let grids = callback_rects(&out)
                    .into_iter()
                    .filter(|g| r.preview.contains_rect(*g));
                let previews = usize::from(previewed.is_some() && w >= 500.0 && h >= 800.0);
                assert_eq!(grids.count(), previews, "{case}");
                // The heading starts where the preview does, above it.
                let heading = texts.iter().find(|t| {
                    (t.rect.left() - r.preview.left()).abs() < 0.1
                        && t.rect.center().y < r.preview.top()
                        && t.rect.top() > r.toolbar.bottom()
                });
                assert_eq!(
                    heading.is_some(),
                    w >= 500.0 && h >= 800.0,
                    "{case}: {heading:?}"
                );
                if let Some(h) = heading {
                    assert!(h.rect.right() <= r.preview.right(), "{case}: {h:?}");
                }
                let search = parts(r.toolbar).search;
                let hint = texts
                    .iter()
                    .find(|t| search.contains(t.rect.left_center()))
                    .expect("the hint");
                assert!(hint.text.starts_with("Sea"), "{case}: {hint:?}");
                assert!(
                    hint.clip.right() <= search.right() && hint.rect.right() <= hint.clip.right(),
                    "{case}: {hint:?}"
                );
            }
        }
    }
}

#[test]
fn the_keys_never_go_to_a_preview_that_is_not_drawn() {
    let mut app = with_a_full_row("zsh");
    select(
        &mut app,
        |r| matches!(r, Row::Terminal { id, .. } if *id == term(2)),
    );
    let (wide, narrow) = (window(1280.0, 800.0), window(400.0, 800.0));
    // Ctrl+Tab, then Ctrl+Shift+Tab, from the list.
    let step = |app: &mut ClientApp, screen, mods| {
        let tab = vec![press_with(Key::Tab, Modifiers::CTRL | mods)];
        app.frame(FrameIn::new(tab).screen(screen).after(0.1));
        app.overview.as_ref().expect("open").keyboard()
    };
    for (mods, in_wide, in_narrow) in [
        (
            Modifiers::NONE,
            [KeyboardAt::Toolbar, KeyboardAt::Preview, KeyboardAt::List],
            [KeyboardAt::Toolbar, KeyboardAt::List, KeyboardAt::Toolbar],
        ),
        (
            Modifiers::SHIFT,
            [KeyboardAt::Preview, KeyboardAt::Toolbar, KeyboardAt::List],
            [KeyboardAt::Toolbar, KeyboardAt::List, KeyboardAt::Toolbar],
        ),
    ] {
        settled_in(&mut app, wide);
        let now = [(); 3].map(|()| step(&mut app, wide, mods));
        assert_eq!(now, in_wide, "{mods:?}");
        settled_in(&mut app, narrow);
        let now = [(); 3].map(|()| step(&mut app, narrow, mods));
        assert_eq!(now, in_narrow, "{mods:?}");
        // Back to the list.
        step(&mut app, narrow, mods);
    }

    // A window that gets too narrow takes the keys from its preview.
    settled_in(&mut app, wide);
    step(&mut app, wide, Modifiers::SHIFT);
    let at = |app: &ClientApp| app.overview.as_ref().expect("open").keyboard();
    assert_eq!(at(&app), KeyboardAt::Preview);
    settled_in(&mut app, narrow);
    assert_eq!(at(&app), KeyboardAt::List);
}

/// A window with room for the preview, and one without.
fn wide_and_narrow() -> (Rect, Rect) {
    (window(1280.0, 800.0), window(400.0, 800.0))
}

/// The terminals the server was told are previewed since the last look.
fn told(app: &ClientApp) -> Vec<Option<TerminalId>> {
    let sent = app.take_sent().into_iter();
    sent.filter_map(|m| match m {
        ClientMsg::Preview { term } => Some(term),
        _ => None,
    })
    .collect()
}

/// [`told`] after `app` drew several frames in a window of `screen`.
fn told_in(app: &mut ClientApp, screen: Rect) -> Vec<Option<TerminalId>> {
    settled_in(app, screen);
    told(app)
}

#[test]
fn an_overview_opened_in_a_narrow_window_leaves_no_preview_at_the_server() {
    let (wide, narrow) = wide_and_narrow();
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(2), term_view(80, 24, 0, 0));
    settled_in(&mut app, narrow);
    app.take_sent();
    app.open_overview(OverviewRequest::Show);
    // Before the first view and after it.
    assert_eq!(told_in(&mut app, narrow), [Some(term(1)), None]);
    let view = jetty_view(&app);
    app.overview_view(view);
    assert_eq!(told_in(&mut app, narrow), []);
    // The Done terminal is the one selected.
    assert_eq!(app.previewed(), Some(term(2)));
    assert_eq!(told_in(&mut app, wide), [Some(term(2))]);
}

#[test]
fn a_window_that_gets_too_narrow_ends_its_preview_once_until_there_is_room() {
    let (wide, narrow) = wide_and_narrow();
    // One of this window's own terminals, and one the server streams.
    for t in [term(1), term(3)] {
        let mut app = with_two_cards();
        select_term(&mut app, t);
        assert_eq!(told_in(&mut app, wide), [Some(t)], "{t:?}");
        for _ in 0..2 {
            assert_eq!(told_in(&mut app, narrow), [None], "{t:?}");
            assert_eq!(told_in(&mut app, narrow), [], "{t:?}");
            assert_eq!(app.previewed(), Some(t), "its row is still selected");
            assert_eq!(told_in(&mut app, wide), [Some(t)], "{t:?}");
            assert_eq!(told_in(&mut app, wide), [], "{t:?}");
        }
    }
}

#[test]
fn a_streamed_preview_shows_again_once_there_is_room() {
    let (wide, narrow) = wide_and_narrow();
    let mut app = with_two_cards();
    select_term(&mut app, term(3));
    settled_in(&mut app, wide);
    settled_in(&mut app, narrow);
    // An update on its way as the preview ended is no copy of the window's.
    app.deliver(ServerMsg::TermUpdate(update(3, 1)));
    assert!(app.mirror.term(term(3)).is_none());
    settled_in(&mut app, wide);
    let mut u = update(3, 2);
    u.modes.bracketed_paste = true;
    app.deliver(ServerMsg::TermUpdate(u));
    assert!(app.previewed_bracketed(term(3)), "the new screen shows");
    let out = settled_in(&mut app, wide);
    let preview = layout(&app, wide).preview;
    let mut grids = callback_rects(&out).into_iter();
    assert!(grids.any(|g| preview.contains_rect(g)), "its grid is drawn");
}

#[test]
fn a_selection_moved_in_a_narrow_window_is_told_once_there_is_room() {
    let (wide, narrow) = wide_and_narrow();
    let mut app = with_two_cards();
    select_term(&mut app, term(1));
    settled_in(&mut app, narrow);
    app.take_sent();
    for t in [term(2), term(3)] {
        select_term(&mut app, t);
        assert_eq!(told_in(&mut app, narrow), [], "{t:?}");
    }
    // The window's layout changing while it is narrow tells nothing either.
    app.show(split(SplitDir::Right, term(1), term(3)));
    assert_eq!(told_in(&mut app, narrow), []);
    assert_eq!(told_in(&mut app, wide), [Some(term(3))]);
    assert_eq!(told_in(&mut app, wide), []);
}

#[test]
fn a_connection_taken_up_in_a_narrow_window_hears_of_no_preview() {
    let (wide, narrow) = wide_and_narrow();
    let mut app = with_two_cards();
    select_term(&mut app, term(3));
    // The overlay is open as a connection becomes live.
    let take_up = |app: &mut ClientApp| {
        let (conn, peer) = Connection::pair();
        app.server = Server::Connecting(connected(conn));
        app.poll_server();
        peer.ready(jetty_protocol::PROTO_VERSION);
        let sent = app.take_sent();
        assert_eq!(sent[0], ClientMsg::SubscribeOverview { on: true });
        sent[1..].to_vec()
    };
    settled_in(&mut app, narrow);
    assert_eq!(take_up(&mut app), []);
    assert_eq!(told_in(&mut app, wide), [Some(term(3))]);
    let again = ClientMsg::Preview {
        term: Some(term(3)),
    };
    assert_eq!(take_up(&mut app), [again]);
}

/// The sent messages `wanted` takes, with what the server was told of the
/// preview around them.
fn about(app: &ClientApp, wanted: impl Fn(&ClientMsg) -> bool) -> Vec<ClientMsg> {
    let mut sent = app.take_sent();
    sent.retain(|m| matches!(m, ClientMsg::Preview { .. }) || wanted(m));
    sent
}

#[test]
fn mark_seen_in_a_narrow_window_reaches_another_windows_terminal() {
    let (_, narrow) = wide_and_narrow();
    let mut app = with_two_cards();
    let facts = app.overview_facts();
    let mut mark = |t| {
        select_term(&mut app, t);
        settled_in(&mut app, narrow);
        app.take_sent();
        let ov = app.overview.as_mut().expect("open");
        ov.choose(RowAction::MarkSeen, facts);
        settled_in(&mut app, narrow);
        about(&app, |m| matches!(m, ClientMsg::MarkSeen { .. }))
    };
    let seen = |term| ClientMsg::MarkSeen { term };
    // The server takes it for this window's own terminals and its preview.
    assert_eq!(mark(term(2)), [seen(term(2))]);
    let preview = |term| ClientMsg::Preview { term };
    assert_eq!(
        mark(term(3)),
        [preview(Some(term(3))), seen(term(3)), preview(None)]
    );
}

/// The open paste dialog's question.
fn question(app: &ClientApp) -> Option<&str> {
    match app.dialog.as_ref() {
        Some(Dialog::Paste { question, .. }) => Some(question),
        _ => None,
    }
}

/// Clicks Paste in the paste dialog in a window of `screen`; returns the pastes
/// sent, with what the server was told of the preview around them.
fn confirm_paste(app: &mut ClientApp, screen: Rect) -> Vec<ClientMsg> {
    let out = app.show_dialog(screen, 8, Vec::new());
    app.take_sent();
    app.click_dialog_in(screen, button(&out, "Paste").center());
    about(app, |m| matches!(m, ClientMsg::Paste { .. }))
}

const ASKED_FOR_ITS_SIZE: &str = "Paste this text?\n80 KiB.";

#[test]
fn a_paste_confirmed_after_the_window_got_too_narrow_asks_again_then_is_pasted() {
    let (_, narrow) = wide_and_narrow();
    // Into another window's terminal, with bracketed paste on as it was asked.
    let mut app = paste_into_the_preview(true, &large_lines());
    assert_eq!(question(&app), Some(ASKED_FOR_ITS_SIZE));
    // Its updates have stopped: its program may have turned that off since.
    let sent = confirm_paste(&mut app, narrow);
    assert!(sent.is_empty(), "{} sent before asking again", sent.len());
    assert_eq!(question(&app), Some(LARGE_LINES_UNBRACKETED));
    let sent = confirm_paste(&mut app, narrow);
    assert!(!app.dialog.is_open());
    let preview = |term| ClientMsg::Preview { term };
    assert!(
        matches!(&sent[..], [on, ClientMsg::Paste { term: t, .. }, off]
            if *t == term(3) && *on == preview(Some(term(3))) && *off == preview(None)),
        "{} messages",
        sent.len()
    );
}

/// An update of terminal `n` whose program has bracketed paste on.
fn bracketed(n: u64, seq: u64) -> ServerMsg {
    let mut u = update(n, seq);
    u.modes.bracketed_paste = true;
    ServerMsg::TermUpdate(u)
}

#[test]
fn a_streamed_paste_mode_is_known_again_with_the_next_update() {
    let (wide, narrow) = wide_and_narrow();
    let mut app = paste_into_the_preview(true, &large_lines());
    let on = |seq| bracketed(3, seq);
    assert!(app.previewed_bracketed(term(3)));
    settled_in(&mut app, narrow);
    assert!(!app.previewed_bracketed(term(3)));
    // One on its way as the preview ended says nothing of later.
    app.deliver(on(2));
    assert!(!app.previewed_bracketed(term(3)));
    // Drawn again, its screen is still the old one until an update comes.
    settled_in(&mut app, wide);
    assert!(!app.previewed_bracketed(term(3)));
    app.deliver(on(3));
    assert!(app.previewed_bracketed(term(3)));
    assert_eq!(confirm_paste(&mut app, wide).len(), 1);
}

#[test]
fn an_own_terminals_paste_mode_is_known_in_a_narrow_window() {
    let (_, narrow) = wide_and_narrow();
    let mut app = with_two_cards();
    let mut v = term_view(80, 24, 0, 0);
    v.modes.bracketed_paste = true;
    app.add_term(term(1), v);
    select_term(&mut app, term(1));
    settled_in(&mut app, narrow);
    assert!(app.previewed_bracketed(term(1)));
}

/// [`with_two_cards`] with this window's terminal 2 in a background tab, its
/// copy from when that tab was last shown: bracketed paste on.
fn with_a_background_tab() -> ClientApp {
    let mut app = with_two_cards();
    app.show(tabs(&[(1, 1), (2, 2)], 0));
    let mut v = term_view(80, 24, 0, 0);
    v.modes.bracketed_paste = true;
    app.add_term(term(2), v);
    app
}

#[test]
fn a_background_tabs_paste_mode_is_known_with_the_first_update() {
    let (wide, narrow) = wide_and_narrow();
    let mut app = with_a_background_tab();
    select_term(&mut app, term(2));
    settled_in(&mut app, wide);
    assert!(!app.previewed_bracketed(term(2)), "selected");
    app.deliver(bracketed(2, 1));
    assert!(app.previewed_bracketed(term(2)), "its first update");
    settled_in(&mut app, narrow);
    assert!(!app.previewed_bracketed(term(2)), "not drawn");
    // One on its way as the preview ended says nothing of later.
    app.deliver(bracketed(2, 2));
    assert!(!app.previewed_bracketed(term(2)), "a late update");
    settled_in(&mut app, wide);
    assert!(!app.previewed_bracketed(term(2)), "drawn again");
    app.deliver(bracketed(2, 3));
    assert!(app.previewed_bracketed(term(2)), "the next update");
    // Another row's preview, and back.
    select_term(&mut app, term(1));
    select_term(&mut app, term(2));
    assert!(!app.previewed_bracketed(term(2)), "selected again");
}

#[test]
fn a_paste_into_a_background_tabs_preview_asks_nothing_once_it_is_updated() {
    let mut app = with_a_background_tab();
    select_term(&mut app, term(2));
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.deliver(bracketed(2, 1));
    app.take_sent();
    let paste = press_with(Key::V, Modifiers::CTRL | Modifiers::SHIFT);
    app.frame(FrameIn::new(vec![paste]).after(0.1));
    app.frame(FrameIn::new(vec![Event::Paste("a\nb".to_owned())]).after(0.1));
    assert!(!app.dialog.is_open());
    let sent = about(&app, |m| matches!(m, ClientMsg::Paste { .. }));
    assert!(
        matches!(&sent[..], [ClientMsg::Paste { term: t, .. }] if *t == term(2)),
        "{sent:?}"
    );
}

#[test]
fn a_terminal_that_joins_a_background_tab_undrawn_brings_no_paste_mode() {
    let (wide, narrow) = wide_and_narrow();
    let mut app = with_two_cards();
    select_term(&mut app, term(3));
    settled_in(&mut app, wide);
    app.deliver(bracketed(3, 1));
    assert!(app.previewed_bracketed(term(3)));
    settled_in(&mut app, narrow);
    app.show(tabs(&[(1, 1), (2, 3)], 0));
    assert!(app.mirror.term(term(3)).is_some(), "its last screen");
    assert!(!app.previewed_bracketed(term(3)), "not drawn");
    settled_in(&mut app, wide);
    assert!(!app.previewed_bracketed(term(3)), "drawn again");
    app.deliver(bracketed(3, 2));
    assert!(app.previewed_bracketed(term(3)), "the next update");
}

#[test]
fn a_window_that_gets_too_narrow_takes_the_focus_from_its_previews_terminal() {
    let (_, narrow) = wide_and_narrow();
    let focus = |term, focused| ClientMsg::FocusReport { term, focused };
    let preview = |term| ClientMsg::Preview { term };
    // The server takes it for this window's own terminals and its preview.
    let own = vec![preview(None), focus(term(1), false)];
    let streamed = vec![
        preview(None),
        preview(Some(term(3))),
        focus(term(3), false),
        preview(None),
    ];
    for (t, wanted) in [(term(1), own), (term(3), streamed)] {
        let mut app = with_two_cards();
        select_term(&mut app, t);
        move_keyboard(&mut app, KeyboardAt::Preview);
        let reports = |m: &ClientMsg| matches!(m, ClientMsg::FocusReport { .. });
        assert_eq!(about(&app, reports).last(), Some(&focus(t, true)));
        settled_in(&mut app, narrow);
        assert_eq!(about(&app, reports), wanted, "{t:?}");
    }
}

#[test]
fn a_key_held_as_the_window_gets_too_narrow_is_released_in_its_terminal() {
    let (wide, narrow) = wide_and_narrow();
    let up = || vec![release(Key::ArrowUp, Modifiers::NONE)];
    for t in [term(1), term(3)] {
        let mut app = with_two_cards();
        select_term(&mut app, t);
        move_keyboard(&mut app, KeyboardAt::Preview);
        app.take_sent();
        // The keys of `t` sent since the last look, with the preview told.
        let keys = |app: &ClientApp| -> Vec<(Option<KeyKind>, Option<TerminalId>)> {
            let sent = about(app, |m| matches!(m, ClientMsg::Key { .. })).into_iter();
            sent.map(|m| match m {
                ClientMsg::Key { term, event } => (Some(event.kind), Some(term)),
                ClientMsg::Preview { term } => (None, term),
                m => panic!("{m:?}"),
            })
            .collect()
        };
        let (pressed, released) = (
            (Some(KeyKind::Press), Some(t)),
            (Some(KeyKind::Release), Some(t)),
        );
        // While it is drawn, only the keys.
        app.frame(
            FrameIn::new(vec![press(Key::ArrowUp)])
                .screen(wide)
                .after(0.1),
        );
        app.frame(FrameIn::new(up()).screen(wide).after(0.1));
        assert_eq!(keys(&app), [pressed, released], "{t:?}");

        app.frame(
            FrameIn::new(vec![press(Key::ArrowUp)])
                .screen(wide)
                .after(0.1),
        );
        settled_in(&mut app, narrow);
        app.take_sent();
        app.frame(FrameIn::new(up()).screen(narrow).after(0.1));
        let wanted = if t == term(3) {
            vec![(None, Some(t)), released, (None, None)]
        } else {
            vec![released]
        };
        assert_eq!(keys(&app), wanted, "{t:?}");
    }
}
