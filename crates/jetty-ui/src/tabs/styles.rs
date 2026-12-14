//! The rows of Scroll style and of Wrap style: how each draws the lead, the
//! places of its tabs and the new-tab button or buttons, and what is left
//! uncovered or empty beside them.

use egui::style::ScrollStyle;
use egui::{Color32, Rect, Sense, Ui, pos2, vec2};

use super::{BarLead, Drawn, GAP, TAB_H, TabBarModel, drag};
use crate::command::Command;
use crate::new_button::{NewLabel, PINNED_W, new_tab_control};
use crate::tab_drag::Bounds;

/// Draws `model`'s rows, by its style, with the lead before row one's
/// first tab and the new-tab button or buttons; `place` places the tabs of
/// a row. Wrap style only keeps the lead's room: [`pin_lead`] draws it,
/// once the rows are done.
pub(super) fn draw_rows(
    ui: &mut Ui,
    model: &TabBarModel<'_>,
    bounds: &Bounds,
    rows: &[std::ops::Range<usize>],
    scroll_to: Option<f32>,
    lead: Option<&mut BarLead<'_>>,
    place: &mut RowFn<'_>,
) -> Drawn {
    let m = model;
    // The one exception to the chrome's scroll style
    // (`chrome::scroll_style_to`): the tab bar's scroll areas (Scroll
    // style's row, Wrap style's rows) keep egui's floating bar, shown only
    // under the pointer and taking no room. A bar that showed at rest would
    // take room beside the tabs once they overflow, so adding a tab would
    // change the tab bar's size: nothing moves on a state change.
    ui.spacing_mut().scroll = ScrollStyle::floating();
    if bounds.wrap {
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
        wrap_rows(ui, &rows, lead.map(|l| l.width), place, &pinned)
    } else {
        let new = |ui: &mut Ui| {
            new_tab_control(
                ui,
                m.profiles,
                m.shortcuts,
                &m.facts,
                m.colors,
                NewLabel::Text,
            )
        };
        scroll_row(ui, rows, bounds.width, scroll_to, lead, place, &new)
    }
}

/// Takes room `width` wide and [`TAB_H`] high at `ui`'s cursor, then a
/// [`GAP`] after it, as a tab does: the lead's. Returns the room's rect.
fn lead_room(ui: &mut Ui, width: f32) -> Rect {
    let (_, rect) = ui.allocate_space(vec2(width, TAB_H));
    ui.add_space(GAP);
    rect
}

/// The lead at `lead` and the gap after it, a row high: Wrap style's
/// pinned slot.
pub(super) fn lead_slot(lead: Rect) -> Rect {
    Rect::from_min_size(lead.min, vec2(lead.width() + GAP, TAB_H))
}

/// Draws Wrap style's lead pinned at `at` (where row one starts with the
/// rows not scrolled), over the rows, after the drag pass has moved them:
/// rows scrolled up pass under it. Its slot ([`lead_slot`]) is painted
/// first in the bar's `fill`, so nothing of a tab under it shows, and takes
/// the pointer, so no tab under it is hovered, clicked or dragged there:
/// the lead (registered after the slot) takes its own clicks, and the gap
/// after it is inert, as it is with the rows not scrolled.
pub(super) fn pin_lead(ui: &mut Ui, lead: &mut BarLead<'_>, at: Rect, fill: Color32) {
    let slot = lead_slot(at);
    ui.painter().rect_filled(slot, 0.0, fill);
    // The response is not read: the slot only stands between the pointer
    // and the tabs under it.
    let id = egui::Id::unique("jetty-tab-bar-lead-slot");
    let _ = ui.interact(slot, id, Sense::click_and_drag());
    // The lead only interacts and paints at `at`: it takes no room in `ui`.
    (lead.draw)(ui, at);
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
    lead: Option<&mut BarLead<'_>>,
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
            no_drop: Rect::NOTHING,
        };
        if let Some(lead) = lead {
            drawn.lead = lead_room(ui, lead.width);
            (lead.draw)(ui, drawn.lead);
            drawn.no_drop = drawn.lead;
        }
        if let Some(row) = rows.first() {
            let mut area = egui::ScrollArea::horizontal()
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
/// beyond. The lead's room (`lead` wide, and its gap) starts row one, inside
/// the scrolling part (row one is drawn for it even with no tabs); later
/// rows start at the bar's left edge, under it. The lead itself is pinned
/// where row one starts with the rows not scrolled (see [`pin_lead`]), and
/// is returned as [`Drawn::lead`]. The "+" and "▾" buttons
/// (`pinned`) stay outside the scrolling part. With the bottom row in view
/// they follow its last tab (with `w.follow`) or sit at the bar's right end
/// on its line; with the rows scrolled away from it, at the bar's right end
/// on the bottom line in view, where the bar's `w.fill` under them hides
/// any tab that runs there.
fn wrap_rows(
    ui: &mut Ui,
    w: &WrapRows<'_>,
    lead: Option<f32>,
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
                    if let Some(width) = lead.take() {
                        lead_at = lead_room(ui, width);
                    }
                    tabs(ui, &row)
                });
                picked = r.inner.or(picked);
                bottom = Some(r.response.rect);
            }
            (picked, bottom, lead_at)
        });
    let (picked, bottom, lead_at) = out.inner;
    let view = out.inner_rect;
    // Row one starts at the top of the view with the rows not scrolled.
    let lead = if lead_at.is_positive() {
        Rect::from_min_size(pos2(lead_at.left(), view.top()), lead_at.size())
    } else {
        Rect::NOTHING
    };
    let top = bottom
        .map_or(view.top(), |b| b.top().min(view.bottom() - TAB_H))
        .max(view.top());
    let right_end = ui.max_rect().right() - PINNED_W;
    // The bottom row is in view when the buttons sit on its line; it ends
    // with its last tab's gap.
    let left = match bottom {
        Some(b) if w.follow && b.top() <= view.bottom() - TAB_H && b.top() >= view.top() => {
            b.right().min(right_end)
        }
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
        lead,
        no_drop: if lead.is_positive() {
            lead_slot(lead)
        } else {
            Rect::NOTHING
        },
    }
}

/// Takes the part of each of Wrap style's tab rects under the new-tab
/// buttons (`drawn.new`, with their gaps) or the pinned lead's slot
/// (`drawn.no_drop`) out of it (see [`uncover`]).
pub(super) fn uncover_wrapped(tab_rects: &mut [Rect], drawn: &Drawn) {
    uncover(tab_rects, drawn.new.expand2(vec2(GAP, 0.0)));
    uncover(tab_rects, drawn.no_drop);
}

/// Takes the part of each tab rect under `cover` (the new-tab buttons, or
/// Wrap style's pinned lead and its gap) out of it, keeping the part left
/// or right of it: a drop does not land beside a tab it cannot see.
fn uncover(tab_rects: &mut [Rect], cover: Rect) {
    for r in tab_rects.iter_mut().filter(|r| r.intersects(cover)) {
        *r = if r.left() < cover.left() {
            Rect::from_min_max(r.min, pos2(cover.left(), r.bottom()))
        } else if r.right() > cover.right() {
            Rect::from_min_max(pos2(cover.right(), r.top()), r.max)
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
