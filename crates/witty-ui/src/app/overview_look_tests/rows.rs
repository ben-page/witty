//! A row's fill and edges in the Overview: a selected row without the keys
//! and the card edges that are drawn row by row.

use egui::epaint::RectShape;

use super::*;
use crate::chrome::EDGE_W;

#[test]
fn a_selected_row_off_a_card_reads_without_the_keys() {
    // Grouped by status no row is in a card. With the keys on the preview
    // the selected row is `selection` at half strength over the well, and
    // the chrome's text is guarded on that blend, not on `selection`.
    let mut app = styled(with_overview());
    let ov = app.overview.as_mut().expect("open");
    let i = ov
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { .. }))
        .expect("a terminal row");
    ov.select(i);
    move_keyboard(&mut app, KeyboardAt::Preview);
    let out = app.frame(FrameIn::new(vec![egui::Event::PointerGone]).after(0.1));
    let row = row_rect(&app, i);
    let sheet = frame::layout(AREA, AREA, true).sheet;
    let c = app.chrome;
    let half = c.selection.gamma_multiply(0.5);
    let fills = fills_under(&out, sheet, row.center());
    assert_eq!(fills, [half], "selected without the keys");
    // As egui blends: premultiplied, in gamma space.
    let under = c.well.blend(half);
    assert_ne!(under, c.selection);
    let colors = text_colors(&out, row);
    assert_ne!(colors, []);
    for ink in colors {
        assert_ne!(ink, c.dim, "dim is not guarded on this fill");
        let r = contrast32(ink, under);
        assert!(r >= MIN_CONTRAST, "{ink:?} on {under:?} reads {r:.2}");
    }
}

/// Every rect with a `color` outline egui drew in `out`, with its clip rect.
fn clipped_outlines(out: &FullOutput, color: Color32) -> Vec<(RectShape, Rect)> {
    fn walk(s: &Shape, clip: Rect, color: Color32, all: &mut Vec<(RectShape, Rect)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, color, all)),
            Shape::Rect(r) if r.stroke.color == color && one_point(r) => {
                all.push((r.clone(), clip));
            }
            _ => {}
        }
    }
    let mut all = Vec::new();
    for c in &out.shapes {
        walk(&c.shape, c.clip_rect, color, &mut all);
    }
    all
}

#[test]
fn no_line_is_drawn_between_a_cards_rows() {
    // Rows `witty`, 1, 2, `docs`, 3. Each row strokes its card's outline
    // past the ends the card goes on through and clips to the row, so those
    // ends are not drawn: a header's lower end, a body row's both, a last
    // row's upper end.
    let mut app = styled(with_two_cards());
    let out = app.frame(FrameIn::new(vec![egui::Event::PointerGone]).after(0.1));
    let outlines = clipped_outlines(&out, app.chrome.card_edge);
    for (i, top, bottom) in [
        (0, false, true),
        (1, true, true),
        (2, true, false),
        (3, false, true),
        (4, true, false),
    ] {
        let row = row_rect(&app, i);
        let at = row_center(&app, i);
        let own: Vec<_> = outlines
            .iter()
            .filter(|(_, clip)| clip.contains(at))
            .collect();
        let [(outline, clip)] = own[..] else {
            panic!("row {i}: one outline clipped to it: {own:?}");
        };
        let outline = outline.rect;
        assert!(
            clip.top() >= row.top() - 0.5 && clip.bottom() <= row.bottom() + 0.5,
            "row {i}: the clip {clip:?} ends at the row {row:?}"
        );
        if top {
            assert!(outline.top() < clip.top(), "row {i}: runs past the top");
            assert!(
                outline.top() + EDGE_W <= clip.top(),
                "row {i}: the upper end {outline:?} is inside the clip {clip:?}"
            );
        }
        if bottom {
            assert!(
                outline.bottom() > clip.bottom(),
                "row {i}: runs past the end"
            );
            assert!(
                outline.bottom() - EDGE_W >= clip.bottom(),
                "row {i}: the lower end {outline:?} is inside the clip {clip:?}"
            );
        }
    }
}

/// The row of an agent that asks the user says what it asks, in either grouping and with one-line rows.
#[test]
fn an_asking_terminals_question_is_drawn() {
    for group in [GroupBy::Status, GroupBy::Workspace] {
        let mut app = styled(with_overview());
        let mut view = witty_view(&app);
        let mut agent = witty_protocol::AgentView::default();
        agent.messages.asking = Some(witty_protocol::WireName::cut("Level map"));
        view.workspaces[0].tabs[0].terminals[0].view.agent = Some(agent);
        app.overview_view(view);
        app.overview.as_mut().expect("open").set_group(group);
        app.refresh_overview();
        app.frame(FrameIn::idle().after(0.1));
        let out = app.frame(FrameIn::new(vec![egui::Event::PointerGone]).after(0.1));
        let drawn = shapes(&out).into_iter().find_map(|s| match s {
            Shape::Text(t)
                if t.galley
                    .text()
                    .starts_with("Asks: keep messaging Level map?") =>
            {
                Some(t.pos)
            }
            _ => None,
        });
        let i = app
            .overview
            .as_ref()
            .expect("open")
            .rows()
            .iter()
            .position(|r| matches!(r, Row::Terminal { id, .. } if id.0 == 1))
            .expect("listed");
        let at = drawn.unwrap_or_else(|| panic!("not drawn by {group:?}"));
        assert!(row_rect(&app, i).contains(at), "in its row, by {group:?}");
    }
}
