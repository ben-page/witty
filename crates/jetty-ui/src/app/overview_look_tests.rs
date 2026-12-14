//! The Overview's look through the real `ClientApp` (see `test_support`): the
//! sheet is the recessed well, with a scrim over a window with a workspace and
//! none in a window without one; its search box is a bordered field; its
//! workspace cards and their headers are
//! raised on it and bordered; the live preview is edged, and outlined in the
//! keyboard's colour while it has the keys.

use egui::epaint::RectShape;
use egui::{Color32, FullOutput, Pos2, Rect, Shape};
use jetty_protocol::{AttachTo, OverviewRequest};

use super::ClientApp;
use super::empty_window::EmptyWindow;
use super::overview_tests::{
    move_keyboard, row_center, with_overview, with_preview, with_two_cards,
};
use super::test_support::{AREA, FrameIn, callback_rects, shapes};
use crate::chrome::{MIN_CONTRAST, contrast32};
use crate::overview::preview::PREVIEW_PAD;
use crate::overview::{KeyboardAt, Row, frame};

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
    let tops = app.overview.as_ref().expect("open").row_tops();
    let list = frame::layout(AREA, AREA, true).list;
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
    assert_eq!(fills, [app.chrome.tab_active], "selected with the keys");
    let colors = text_colors(&out, row);
    assert_ne!(colors, []);
    for c in colors {
        let r = contrast32(c, app.chrome.tab_active);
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
    let [field] = boxes[..] else {
        panic!("one field in the toolbar: {boxes:?}");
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
