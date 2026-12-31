//! The rows of Scroll style and of Wrap style: how each draws the lead, the
//! places of its tabs and the new-tab button or buttons, and what is left
//! uncovered or empty beside them.

use egui::style::ScrollStyle;
use egui::{Color32, Rect, Ui, pos2, vec2};

use super::{BarLead, Drawn, GAP, TAB_H, TabBarModel, drag};
use crate::command::Command;
use crate::new_button::{NewLabel, PINNED_W, new_tab_control};
use crate::tab_drag::Bounds;

/// Draws `model`'s rows, by its style, with the lead before row one's
/// first tab and the new-tab button or buttons; `place` places the tabs of
/// a row.
pub(super) fn draw_rows(
    ui: &mut Ui,
    model: &TabBarModel<'_>,
    bounds: &Bounds,
    rows: &[std::ops::Range<usize>],
    scroll_to: Option<f32>,
    lead: Option<BarLead<'_>>,
    place: &mut RowFn<'_>,
) -> Drawn {
    let m = model;
    if bounds.wrap {
        // A floating scrollbar keeps the row widths stable on overflow.
        ui.spacing_mut().scroll = ScrollStyle::floating();
        let pinned = |ui: &mut Ui| {
            new_tab_control(
                ui,
                m.profiles,
                m.shortcuts,
                &m.facts,
                m.colors,
                NewLabel::Glyph,
            )
        };
        let rows = WrapRows {
            rows,
            max_height: m.max_height,
            // Wrap style's buttons wait at the bar's right end while a tab
            // is dragged.
            follow: drag::dragged_tab(ui.ctx(), m.tabs).is_none(),
            fill: m.colors.well,
        };
        wrap_rows(ui, &rows, lead, place, &pinned)
    } else {
        let new = |ui: &mut Ui| {
            let picked = super::scroll::picker(ui, m);
            new_tab_control(
                ui,
                m.profiles,
                m.shortcuts,
                &m.facts,
                m.colors,
                NewLabel::Text,
            )
            .or(picked)
        };
        scroll_row(ui, rows, bounds.width, scroll_to, lead, place, &new)
    }
}

/// Draws `lead` at `ui`'s cursor, [`TAB_H`] high, then leaves a [`GAP`]
/// after it, as a tab does. Returns its rect.
fn place_lead(ui: &mut Ui, lead: &mut BarLead<'_>) -> Rect {
    let (_, rect) = ui.allocate_space(vec2(lead.width, TAB_H));
    (lead.draw)(ui, rect);
    ui.add_space(GAP);
    rect
}

/// Places the tabs of one row (`tabs`) and returns the command given to one.
type RowFn<'a> = dyn FnMut(&mut Ui, &std::ops::Range<usize>) -> Option<Command> + 'a;

/// Scroll style's one row: `lead` first, outside the scrolling part, then
/// the tabs, which scroll, at most `width` wide (to `scroll_to` this frame,
/// if set), and "+ New" (`new`) outside them, right after the tabs.
fn scroll_row(
    ui: &mut Ui,
    rows: &[std::ops::Range<usize>],
    width: f32,
    scroll_to: Option<f32>,
    lead: Option<BarLead<'_>>,
    tabs: &mut RowFn<'_>,
    new: &dyn Fn(&mut Ui) -> Option<Command>,
) -> Drawn {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut drawn = Drawn {
            picked: None,
            rows: Rect::NOTHING,
            scroll_x: 0.0,
            new: Rect::NOTHING,
            lead: Rect::NOTHING,
        };
        if let Some(mut lead) = lead {
            drawn.lead = place_lead(ui, &mut lead);
        }
        if let Some(row) = rows.first() {
            // The arrows provide their own fades over the scrolling tabs.
            ui.spacing_mut().scroll.fade.strength = 0.0;
            let mut area = egui::ScrollArea::horizontal()
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .min_scrolled_width(0.0)
                .max_width(width)
                .auto_shrink([true, true]);
            if let Some(x) = scroll_to {
                area = area.horizontal_scroll_offset(x);
            }
            let out = area.show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    tabs(ui, row)
                })
                .inner
            });
            drawn.picked = out.inner;
            drawn.rows = out.inner_rect;
            drawn.scroll_x = out.state.clamped_offset().x;
        }
        let left = ui.cursor().left();
        drawn.picked = new(ui).or(drawn.picked);
        drawn.new = Rect::from_x_y_ranges(left..=ui.min_rect().right(), ui.min_rect().y_range());
        drawn
    })
    .inner
}

/// What Wrap style's rows are drawn with, besides the tabs.
struct WrapRows<'a> {
    /// The rows: ranges of the tab order.
    rows: &'a [std::ops::Range<usize>],
    /// The most height the rows take; they scroll beyond.
    max_height: f32,
    /// The new-tab buttons follow the last tab (else they sit at the bar's
    /// right end: while a tab is dragged, the reflowed rows keep room for
    /// them there, see [`crate::tab_drag::flow`]).
    follow: bool,
    /// The bar's colour, painted under the buttons.
    fill: Color32,
}

/// Wrap style's rows (`w`): they take at most `w.max_height` and scroll
/// beyond. `lead` starts row one, inside the scrolling part (it scrolls
/// away with row one; row one is drawn for it even with no tabs); later
/// rows start at the bar's left edge, under it. The "+" and "▾" buttons
/// (`pinned`) stay outside the scrolling part. With the bottom row in view
/// they follow its last tab (with `w.follow`) or sit at the bar's right end
/// on its line; with the rows scrolled away from it, at the bar's right end
/// on the bottom line in view, where the bar's `w.fill` under them hides
/// any tab that runs there.
fn wrap_rows(
    ui: &mut Ui,
    w: &WrapRows<'_>,
    lead: Option<BarLead<'_>>,
    tabs: &mut RowFn<'_>,
    pinned: &dyn Fn(&mut Ui) -> Option<Command>,
) -> Drawn {
    // The panel around the bar offers only the height it had: the least
    // height when scrolling is the most too, or the rows would stop short.
    let max_height = w.max_height.max(0.0);
    let out = egui::ScrollArea::vertical()
        .max_height(max_height)
        .min_scrolled_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let mut picked = None;
            let mut bottom = None;
            let mut lead = lead;
            let mut lead_at = Rect::NOTHING;
            let count = w.rows.len().max(usize::from(lead.is_some()));
            for i in 0..count {
                let row = w.rows.get(i).cloned().unwrap_or(0..0);
                let r = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if let Some(mut lead) = lead.take() {
                        lead_at = place_lead(ui, &mut lead);
                    }
                    tabs(ui, &row)
                });
                picked = r.inner.or(picked);
                bottom = Some(r.response.rect);
            }
            (picked, bottom, lead_at)
        });
    let (picked, bottom, lead) = out.inner;
    let view = out.inner_rect;
    let top = bottom
        .map_or(view.top(), |b| b.top().min(view.bottom() - TAB_H))
        .max(view.top());
    let right_end = ui.max_rect().right() - PINNED_W;
    // The bottom row is in view when the buttons sit on its line, to a
    // pixel (a view is rounded to pixels, a row is not); it ends with its
    // last tab's gap.
    let pixel = 1.0 / ui.pixels_per_point();
    let left = match bottom {
        Some(b) if w.follow && (b.top() - top).abs() < pixel => b.right().min(right_end),
        _ => right_end,
    };
    let at = Rect::from_min_size(pos2(left, top), vec2(PINNED_W, TAB_H));
    let picked = ui
        .scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
            ui.painter()
                .rect_filled(at.expand2(vec2(GAP, 0.0)), 0.0, w.fill);
            pinned(ui)
        })
        .inner
        .or(picked);
    Drawn {
        picked,
        rows: view,
        scroll_x: 0.0,
        new: at,
        lead: lead.intersect(view),
    }
}

/// Takes the part of each tab rect under `cover` (the new-tab buttons) out
/// of it: a drop does not land beside a tab it cannot see.
pub(super) fn uncover(tab_rects: &mut [Rect], cover: Rect) {
    for r in tab_rects.iter_mut().filter(|r| r.intersects(cover)) {
        *r = if r.left() < cover.left() {
            Rect::from_min_max(r.min, pos2(cover.left(), r.bottom()))
        } else {
            Rect::NOTHING
        };
    }
}

/// The bar's empty space, where a drop goes last: right of the last tab
/// (at `last`, the part in view) to the new-tab buttons in Wrap style
/// (`wrap`), right of "+ New ▾" to the end of the bar (`area`) in Scroll
/// style; the last tab's height. [`Rect::NOTHING`] when there is none.
pub(super) fn empty_space(last: Option<Rect>, drawn: &Drawn, area: Rect, wrap: bool) -> Rect {
    let Some(last) = last.filter(Rect::is_positive) else {
        return Rect::NOTHING;
    };
    let (left, right) = if wrap {
        (last.right() + GAP, drawn.new.left() - GAP)
    } else {
        (drawn.new.right(), area.right())
    };
    let space = Rect::from_x_y_ranges(left..=right, last.y_range());
    if space.is_positive() {
        space
    } else {
        Rect::NOTHING
    }
}
