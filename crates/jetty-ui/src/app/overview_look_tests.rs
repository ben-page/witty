//! The Overview's look through the real `ClientApp` (see `test_support`): the
//! sheet is the recessed well, with a scrim over a window with a workspace and
//! none in a window without one; its search box is a bordered field and Group by
//! a segmented control; its
//! workspace cards and their headers are
//! raised on it and bordered; the live preview is edged, and outlined in the
//! keyboard's colour while it has the keys. `inks` tests its coloured and
//! highlighted text; `rows` a row's fill and edges; `crash_notice` the row that
//! says crash protection is off.

use egui::epaint::RectShape;
use egui::{Color32, FullOutput, Pos2, Rect, Shape};
use jetty_protocol::{AttachTo, OverviewRequest};

use super::ClientApp;
use super::empty_window::EmptyWindow;
use super::overview_tests::{
    move_keyboard, row_center, with_overview, with_preview, with_two_cards,
};
use super::test_support::{AREA, FrameIn, button, callback_rects, shapes, window};
use crate::chrome::{MIN_CONTRAST, contrast32};
use crate::overview::preview::PREVIEW_PAD;
use crate::overview::{GroupBy, KeyboardAt, Row, frame};
use crate::test_events::{press, primary};

/// `app` in the chrome's style, as a window is.
fn styled(app: ClientApp) -> ClientApp {
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    app
}

/// Every rect egui drew in `out`.
fn rects(out: &FullOutput) -> Vec<&RectShape> {
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r) => Some(r),
            _ => None,
        })
        .collect()
}

/// The fills drawn under `at` inside `sheet`, the sheet's own left out.
fn fills_under(out: &FullOutput, sheet: Rect, at: Pos2) -> Vec<Color32> {
    rects(out)
        .into_iter()
        .filter(|r| r.rect != sheet && sheet.contains_rect(r.rect) && r.rect.contains(at))
        .filter(|r| r.fill.a() > 0)
        .map(|r| r.fill)
        .collect()
}

/// Whether `r`'s stroke is 1 point wide.
fn one_point(r: &RectShape) -> bool {
    (r.stroke.width - 1.0).abs() < f32::EPSILON
}

/// The 1-point outlines in `color` drawn around `at`.
fn outlines(out: &FullOutput, color: Color32, at: Pos2) -> usize {
    rects(out)
        .into_iter()
        .filter(|r| r.stroke.color == color && one_point(r) && r.rect.contains(at))
        .count()
}

#[test]
fn the_overview_sheet_is_the_well() {
    // Over a window with a workspace: a scrim, then the sheet.
    let mut app = styled(with_overview());
    let out = app.frame(FrameIn::idle().after(0.1));
    let sheet = frame::layout(AREA, AREA, true).sheet;
    let all = rects(&out);
    assert!(
        all.iter()
            .any(|r| r.rect == AREA && r.fill == app.chrome.scrim),
        "the window is dimmed"
    );
    assert!(
        all.iter()
            .any(|r| r.rect == sheet && r.fill == app.chrome.well),
        "the sheet is the well"
    );

    // A window with no workspace: the sheet fills the pane area, the same
    // fill, no scrim.
    let mut bare = styled(ClientApp::for_test());
    bare.empty = EmptyWindow::new(&AttachTo::Overview);
    bare.open_overview(OverviewRequest::Show);
    // Past the sheet's fade in.
    for _ in 0..3 {
        bare.frame(FrameIn::idle().after(0.1));
    }
    let out = bare.frame(FrameIn::idle().after(0.1));
    let area = bare.mirror.area();
    assert!(!bare.mirror.needs_layout(area), "laid out");
    let sheet = frame::layout(AREA, area, false).sheet;
    let all = rects(&out);
    assert!(all.iter().all(|r| r.fill != bare.chrome.scrim), "no scrim");
    assert!(
        all.iter()
            .any(|r| r.rect == sheet && r.fill == bare.chrome.well),
        "the sheet is the well"
    );
}

#[test]
fn overview_cards_are_raised_and_bordered() {
    // Rows `jetty`, 1, 2, `docs`, 3: two cards, each a header and its rows.
    let mut app = styled(with_two_cards());
    let out = app.frame(FrameIn::new(vec![egui::Event::PointerGone]).after(0.1));
    let c = app.chrome;
    let sheet = frame::layout(AREA, AREA, true).sheet;
    for (i, header) in [(0, true), (1, false), (2, false), (3, true), (4, false)] {
        let at = row_center(&app, i);
        let fills = fills_under(&out, sheet, at);
        let raised = if header { c.card_header } else { c.card };
        assert!(fills.contains(&raised), "row {i}: {fills:?}");
        assert!(
            outlines(&out, c.card_edge, at) > 0,
            "row {i} lies inside a card_edge border"
        );
    }
}

#[test]
fn the_preview_has_an_edge() {
    let mut app = styled(with_preview());
    let out = app.frame(FrameIn::idle().after(0.1));
    let grid = *callback_rects(&out).first().expect("the preview is drawn");
    let pane = grid.expand(PREVIEW_PAD);
    let c = app.chrome;
    let keys = app.ctx.global_style().visuals.selection.bg_fill;
    let edged = |out: &FullOutput, color: Color32| {
        rects(out)
            .into_iter()
            .any(|r| r.rect == pane && one_point(r) && r.stroke.color == color)
    };
    assert!(
        edged(&out, c.preview_edge),
        "without the keys: preview_edge"
    );
    assert!(!edged(&out, keys));

    move_keyboard(&mut app, KeyboardAt::Preview);
    let out = app.frame(FrameIn::idle().after(0.1));
    assert!(edged(&out, keys), "with the keys: the keyboard's outline");
    assert!(!edged(&out, c.preview_edge));
}

/// Row `i`'s rect in the list (the sheet of [`with_overview`]'s layout).
fn row_rect(app: &ClientApp, i: usize) -> Rect {
    row_rect_in(app, AREA, i)
}

/// [`row_rect`] in a window of `screen`.
fn row_rect_in(app: &ClientApp, screen: Rect, i: usize) -> Rect {
    let tops = app.overview.as_ref().expect("open").row_tops();
    let list = frame::layout(screen, screen, true).list;
    Rect::from_x_y_ranges(
        list.x_range(),
        list.top() + tops[i]..=list.top() + tops[i + 1],
    )
}

/// The colours of the text drawn inside `area`.
fn text_colors(out: &FullOutput, area: Rect) -> Vec<Color32> {
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) if area.contains(t.pos + t.galley.rect.center().to_vec2()) => {
                Some(match t.galley.job.sections[0].format.color {
                    Color32::PLACEHOLDER => t.fallback_color,
                    c => c,
                })
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_filled_row_off_a_card_draws_no_dim_text() {
    // Grouped by status no row is in a card. `dim` is guarded only on
    // unfilled chrome: a hovered row's de-emphasised text is `text`.
    let mut app = styled(with_overview());
    let header = 0;
    let rest = app.frame(FrameIn::new(vec![egui::Event::PointerGone]).after(0.1));
    let row = row_rect(&app, header);
    assert!(
        text_colors(&rest, row).contains(&app.chrome.dim),
        "at rest the heading's count is dim"
    );
    let hovered = app.frame(FrameIn::new(vec![egui::Event::PointerMoved(row.center())]).after(0.1));
    let colors = text_colors(&hovered, row);
    assert_ne!(colors, []);
    assert!(!colors.contains(&app.chrome.dim), "{colors:?}");
}

#[test]
fn a_selected_row_off_a_card_reads() {
    // Grouped by status no row is in a card: a selected terminal row's fill
    // is a chrome fill every text drawn on the row reads on.
    let mut app = styled(with_overview());
    let ov = app.overview.as_mut().expect("open");
    let i = ov
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { .. }))
        .expect("a terminal row");
    ov.select(i);
    let out = app.frame(FrameIn::new(vec![egui::Event::PointerGone]).after(0.1));
    let row = row_rect(&app, i);
    let sheet = frame::layout(AREA, AREA, true).sheet;
    let fills = fills_under(&out, sheet, row.center());
    assert_eq!(fills, [app.chrome.selection], "selected with the keys");
    let colors = text_colors(&out, row);
    assert_ne!(colors, []);
    for c in colors {
        let r = contrast32(c, app.chrome.selection);
        assert!(r >= MIN_CONTRAST, "{c:?} reads {r:.2}");
    }
}

#[test]
fn the_search_box_is_a_bordered_field() {
    // At rest, with an empty query: the box is filled in `field` and bordered
    // in `field_edge`, and its placeholder is `dim`, guarded on `field`.
    let mut app = styled(with_overview());
    let out = app.frame(FrameIn::new(vec![egui::Event::PointerGone]).after(0.1));
    let c = app.chrome;
    let toolbar = frame::layout(AREA, AREA, true).toolbar;
    let boxes: Vec<&RectShape> = rects(&out)
        .into_iter()
        .filter(|r| toolbar.contains_rect(r.rect) && r.fill == c.field)
        .collect();
    let [field, _group_by] = boxes[..] else {
        panic!("the search box, then Group by's trough: {boxes:?}");
    };
    assert_eq!(
        field.stroke,
        egui::Stroke::new(crate::chrome::EDGE_W, c.field_edge)
    );
    assert!(
        text_colors(&out, field.rect).contains(&c.dim),
        "the placeholder is dim"
    );
}

/// The rect of `name`, a Group by segment's text, in the toolbar of a window of
/// `screen` (the menu bar has a Workspace too).
fn group_name(out: &FullOutput, screen: Rect, name: &str) -> Rect {
    let toolbar = frame::layout(screen, screen, true).toolbar;
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) if t.galley.text() == name => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
        .find(|r| toolbar.contains_rect(*r))
        .unwrap_or_else(|| panic!("{name:?} is in the toolbar"))
}

/// The Overview's grouping.
fn grouping(app: &ClientApp) -> GroupBy {
    app.overview.as_ref().expect("open").list_options().group
}

#[test]
fn group_by_is_a_segmented_control() {
    let mut app = styled(with_overview());
    let c = app.chrome;
    let sheet = frame::layout(AREA, AREA, true).sheet;
    for (group, on, off) in [
        (GroupBy::Status, "Status", "Workspace"),
        (GroupBy::Workspace, "Workspace", "Status"),
    ] {
        app.overview.as_mut().expect("open").set_group(group);
        let out = app.frame(FrameIn::new(vec![egui::Event::PointerGone]).after(0.1));
        let (on, off) = (group_name(&out, AREA, on), group_name(&out, AREA, off));
        // One trough holds both, a field with a field's border.
        let troughs: Vec<&RectShape> = rects(&out)
            .into_iter()
            .filter(|r| r.fill == c.field && r.rect.contains_rect(on.union(off)))
            .filter(|r| sheet.contains_rect(r.rect))
            .collect();
        let [trough] = troughs[..] else {
            panic!("one trough: {troughs:?}");
        };
        assert_eq!(
            trough.stroke,
            egui::Stroke::new(crate::chrome::EDGE_W, c.field_edge)
        );
        assert_eq!(fills_under(&out, sheet, on.center()), [c.field, c.accent]);
        assert_eq!(text_colors(&out, on.expand(1.0)), [c.accent_text]);
        assert_eq!(fills_under(&out, sheet, off.center()), [c.field]);
    }
}

#[test]
fn group_by_leaves_the_keys_to_the_overview() {
    let mut app = styled(with_overview());
    let focus = |app: &ClientApp| app.ctx.memory(egui::Memory::focused);
    let held = focus(&app);
    assert!(held.is_some(), "the terminal area holds egui's focus");
    let out = app.frame(FrameIn::idle().after(0.1));
    let at = group_name(&out, AREA, "Workspace").center();
    app.frame(FrameIn::new(vec![egui::Event::PointerMoved(at), primary(at, true)]).after(0.1));
    app.frame(FrameIn::new(vec![primary(at, false)]).after(0.1));
    assert_eq!(grouping(&app), GroupBy::Workspace, "the click switched it");
    assert_eq!(focus(&app), held, "after a click");

    // The click put the Overview's keyboard there: the outline goes around
    // the selected segment, and Space switches the grouping.
    let out = app.frame(FrameIn::new(vec![egui::Event::PointerGone]).after(0.1));
    let on = group_name(&out, AREA, "Workspace").center();
    let segment = rects(&out)
        .into_iter()
        .find(|r| r.fill == app.chrome.accent && r.rect.contains(on))
        .expect("the selected segment")
        .rect;
    let keys = app.ctx.global_style().visuals.selection.stroke.color;
    let outlined: Vec<Rect> = rects(&out)
        .into_iter()
        .filter(|r| r.stroke.color == keys && one_point(r))
        .map(|r| r.rect)
        .collect();
    assert_eq!(outlined, [segment.expand(1.0)]);
    app.frame(FrameIn::new(vec![press(egui::Key::Space)]).after(0.1));
    assert_eq!(grouping(&app), GroupBy::Status, "Space switched it back");

    // Tab is the Overview's too: it moves the Overview's own keyboard, and
    // egui's focus never goes to a segment.
    for _ in 0..3 {
        app.frame(FrameIn::new(vec![press(egui::Key::Tab)]).after(0.1));
        assert_eq!(focus(&app), held, "after Tab");
    }
}

#[test]
fn group_by_takes_little_more_room_in_a_narrow_toolbar() {
    // In a window 800 points wide the Show menu already reaches over the
    // Close button (#182). The segmented control's trough may add 4 points.
    const BEFORE: f32 = 6.8;
    let mut app = styled(with_overview());
    let screen = window(800.0, 800.0);
    app.overview
        .as_mut()
        .expect("open")
        .set_group(GroupBy::Workspace);
    app.frame(FrameIn::idle().screen(screen));
    let out = app.frame(FrameIn::idle().screen(screen));
    let over = button(&out, "Show: All ▾").right() - button(&out, "Close").left();
    assert!(over <= BEFORE + 4.0 + 0.1, "{over} points over");
}

mod crash_notice;
mod inks;
mod rows;
