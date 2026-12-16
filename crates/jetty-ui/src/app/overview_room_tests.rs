//! The Overview's texts in windows of many widths: each stays in the room its
//! row, the preview's heading or the search box has for it, elided with `…`,
//! or is not drawn where not even the `…` fits.

use egui::{FullOutput, Key, Modifiers, Rect, Shape, vec2};
use jetty_config::RowLayout;
use jetty_protocol::{AttentionView, BranchView, ContextView, StatusView, WireChars, WirePath};

use super::ClientApp;
use super::overview_tests::{jetty_view, with_two_cards};
use super::overview_toolbar_tests::{dressed, layout, settled_in};
use super::test_support::{FrameIn, callback_rects, term, window};
use crate::overview::toolbar_layout::parts;
use crate::overview::{GroupBy, KeyboardAt, Row};
use crate::test_events::press_with;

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
    let mut app = dressed(with_two_cards());
    let mut view = jetty_view(&app);
    let t = &mut view.workspaces[0].tabs[0].terminals[1];
    t.title = WireChars::cut(title);
    t.view.status = StatusView::NewOutput;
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
