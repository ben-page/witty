//! The rows: the row pass (scrolling, hit testing, clicks). Painting one row
//! is its child `paint`.

use egui::{Rect, Sense, Ui, UiBuilder, pos2, vec2};

use super::card::CARD_GAP;
use super::feedback::ListFeedback;
use super::overlay::{KeyboardAt, OverviewState};
use super::row_name;
use super::row_text::rows_in_view;
use super::row_types::Row;
use crate::chrome::ChromeColors;

mod paint;

pub(super) use paint::paint_marker;
use paint::paint_row;

/// Indentation per depth level, in points.
pub(super) const INDENT: f32 = 16.0;
/// Room for a fold triangle or a status marker, in points.
pub(super) const ICON_W: f32 = 14.0;

/// The rows in `rect`, scrolled to keep the selection in view when asked
/// to. Returns what the pointer did to them (a click selects, a double
/// click opens, a right click opens the row menu, and a click on a
/// section's triangle, or Recently closed, or Quiet, folds it: see
/// `OverviewState::apply`) and the list's metrics.
pub(super) fn rows(ui: &mut Ui, rect: Rect, s: &OverviewState, c: &ChromeColors) -> ListFeedback {
    let mut clicks = ListFeedback {
        viewport_height: rect.height(),
        ..ListFeedback::default()
    };
    let list = s.list();
    let entries = list.entries();
    let height = list.height();
    let mut area = egui::ScrollArea::vertical()
        .id_salt("witty-overview-rows")
        .auto_shrink([false, false])
        // Never higher than `rect`, however short the window leaves it.
        .min_scrolled_height(0.0);
    let scroll_to = list.scroll_to(rect.height());
    if let Some(offset) = scroll_to {
        area = area.vertical_scroll_offset(offset);
    }
    let list_has_keyboard = s.keyboard() == KeyboardAt::List;
    let out = ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if scroll_to.is_some() {
            // egui checks the offset against the list as it last drew it: in
            // a list that grew, it would bounce back from the old end. It
            // also keeps a fling's speed, which would carry the list on.
            let kinetic = &mut ui.spacing_mut().scroll.kinetic;
            kinetic.rubber_band = false;
            kinetic.decay_time = 0.0;
        }
        area.show_viewport(ui, |ui, viewport| {
            ui.set_height(height);
            let range = rows_in_view(entries, height, viewport.min.y, viewport.max.y);
            let origin = ui.max_rect().top();
            let first = entries.get(range.start).map_or(0.0, |e| e.top);
            let shown =
                Rect::from_x_y_ranges(ui.max_rect().x_range(), origin + first..=origin + height);
            ui.scope_builder(UiBuilder::new().max_rect(shown), |ui| {
                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                    node.set_role(egui::accesskit::Role::List);
                    node.set_label("Terminals");
                });
                // The same ids for a row however far it is scrolled.
                ui.skip_ahead_auto_ids(range.start);
                for i in range {
                    // A gap above a card is bare space, not part of the
                    // row: it never hovers, selects, opens or folds.
                    let gap = row_gap(s, i);
                    if gap > 0.0 {
                        ui.add_space(gap);
                    }
                    let (top, bottom) = list.span(i).unwrap_or_default();
                    let h = bottom - top - gap;
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                    paint_row(ui, r, s, i, list_has_keyboard, resp.hovered(), c);
                    let selected = list.selected() == Some(i);
                    row_name::describe(&resp, &entries[i].row, &entries[i].text, selected);
                    row_clicks(s, i, r, &resp, &mut clicks);
                    if selected {
                        clicks.selected_rect = Some(r);
                        // The keys are on the row while no menu takes them.
                        let on_row = list_has_keyboard && s.menu().is_none();
                        clicks.focused_row = on_row.then_some(resp.id);
                    }
                }
            });
        })
    });
    clicks.offset = out.inner.state.clamped_offset().y;
    clicks.pressed_elsewhere = clicks.press.is_none() && ui.input(|i| i.pointer.primary_pressed());
    clicks
}

fn row_clicks(
    s: &OverviewState,
    i: usize,
    r: Rect,
    resp: &egui::Response,
    clicks: &mut ListFeedback,
) {
    // A press on this row this frame (with its release, for a click within
    // one frame).
    let (pressed, now) = resp
        .ctx
        .input(|inp| (inp.pointer.primary_pressed(), inp.time));
    if pressed && (resp.is_pointer_button_down_on() || resp.clicked()) {
        clicks.press = Some((i, now));
    }
    if resp.clicked() {
        clicks.select = Some(i);
        clicks.clicked = Some(i);
        let icon = Rect::from_min_size(
            pos2(r.left() + indent(s, i), r.top()),
            vec2(ICON_W, r.height()),
        );
        let on_icon = resp
            .interact_pointer_pos()
            .is_some_and(|p| icon.contains(p));
        match s.list().entries()[i].row {
            Row::ClosedHeader { .. } | Row::QuietHeader { .. } => clicks.fold = Some(i),
            Row::Workspace { .. } if on_icon => clicks.fold = Some(i),
            _ => {}
        }
    }
    if resp.secondary_clicked() {
        clicks.select = Some(i);
        clicks.menu_at = resp.interact_pointer_pos().or(Some(r.left_bottom()));
    }
}

/// The gap above row `i`, in points: [`CARD_GAP`] or nothing.
fn row_gap(s: &OverviewState, i: usize) -> f32 {
    if s.list().entries().get(i).is_some_and(|e| e.text.gap) {
        CARD_GAP
    } else {
        0.0
    }
}

fn indent(s: &OverviewState, i: usize) -> f32 {
    6.0 + f32::from(s.list().entries().get(i).map_or(0, |e| e.text.depth)) * INDENT
}
