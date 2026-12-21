//! The tab bar while a tab is dragged over it: the gap a drop hits, the
//! slot the drag opens and the tabs moved around it, the floating copy, and
//! a drop's order held until the new order arrives.
//!
//! The tabs are painted where they rest while they are placed (so the
//! scroll area's fades and scroll bar stay on top), and moved afterwards:
//! their shapes are translated in the paint list. The `shapes` child holds the
//! helpers that keep no drag state: moving the tabs, the scroll offset that shows
//! the slot, the floating copy and the slot's outline.

use std::time::Duration;

use egui::layers::ShapeIdx;
use egui::{CornerRadius, FontId, Painter, Pos2, Rect, Shape, Stroke, Ui, Vec2, vec2};
use witty_protocol::{TabId, TabView};

use super::{GAP, Placed, RADIUS, TAB_H, TabDrag, TabFace, drop_command};
use crate::chrome::ChromeColors;
use crate::command::Command;
use crate::tab_drag::{Bounds, Place, Slot, flow, insert_index};
use shapes::{move_tabs, offset_to_show, paint_floating, rounded_outline, slot_color};

/// The open slot's dashed outline: dash and gap lengths, in points.
const DASH: f32 = 4.0;
const DASH_GAP: f32 = 3.0;
/// How long a drop's order is drawn while the new order is awaited, in
/// seconds.
const PENDING: f64 = 0.5;

/// What a tab drag keeps between frames, in the tab bar's cache.
#[derive(Default)]
pub(super) struct DragState {
    /// Where each tab is drawn while a slot is open (see [`flow`]).
    display: Vec<Place>,
    /// The open slot's outline and its dashes.
    outline: Vec<Pos2>,
    dashes: Vec<Shape>,
    /// Scroll style's scroll offset that brings the open slot into view,
    /// for the next frame.
    pub(super) scroll_to: Option<f32>,
    /// The dragged tab, and the pointer's offset from its corner when the
    /// drag began: the floating copy is held there.
    grab: Option<(TabId, Vec2)>,
    /// A drop that moved a tab, while its new order is awaited.
    pending: Option<Pending>,
    /// This frame's shapes kept in the rows for the slot's outline and the
    /// empty space's: the first index and how many.
    reserved: Option<(usize, usize)>,
}

/// A drop that moved a tab: the tab, the index it moved to, and when.
#[derive(Clone, Copy)]
struct Pending {
    tab: TabId,
    to: usize,
    since: f64,
}

impl TabDrag {
    /// Whether to drop, and where the drag is this frame. egui ends a drag
    /// on the first release. Only primary drops. Keep that event's position
    /// even if another button is released elsewhere in the same frame.
    /// A pointer gone from the window still counts as outside.
    pub(crate) fn pointer(input: &egui::InputState) -> (bool, Option<Pos2>) {
        let latest = input.pointer.latest_pos();
        for event in &input.events {
            if let egui::Event::PointerButton {
                button,
                pressed: false,
                pos,
                ..
            } = event
            {
                return if *button == egui::PointerButton::Primary {
                    (true, latest.map(|_| *pos))
                } else {
                    (false, None)
                };
            }
        }
        (false, latest)
    }
}

/// A tab drag over the tab bar this frame.
#[derive(Clone, Copy)]
pub(super) struct Over {
    /// The dragged tab.
    tab: TabId,
    /// The pointer.
    pos: Pos2,
    /// The primary release ends the drag here.
    released: bool,
    /// The gap a drop there hits: by [`insert_index`] among this frame's
    /// tab rects, `None` (the end) on no row of tabs; before the first tab
    /// on the lead.
    gap: Option<usize>,
}

/// The index of the tab being dragged (primary is down), if it is in
/// `tabs`.
pub(super) fn dragged_tab(ctx: &egui::Context, tabs: &[TabView]) -> Option<usize> {
    let drag = egui::DragAndDrop::payload::<TabDrag>(ctx)?;
    if !ctx.input(|i| i.pointer.primary_down()) {
        return None;
    }
    tabs.iter().position(|t| t.id == drag.tab)
}

/// The tab being dragged over the tab bar (`area`) this frame, if any.
/// The lead (at `lead`, the part in view) is no drop target: over it, the
/// gap is before the first tab, wherever that tab is.
pub(super) fn drag_over(
    ctx: &egui::Context,
    tab_rects: &[Rect],
    lead: Rect,
    area: Rect,
) -> Option<Over> {
    let drag = egui::DragAndDrop::payload::<TabDrag>(ctx)?;
    let (released, pos) = ctx.input(TabDrag::pointer);
    let pos = pos.filter(|p| area.contains(*p))?;
    let gap = if lead.contains(pos) {
        Some(0)
    } else {
        insert_index(tab_rects, pos)
    };
    Some(Over {
        tab: drag.tab,
        pos,
        released,
        gap,
    })
}

/// In the frame a tab dragged over the bar (`over` it) is released, takes
/// the drag payload and says where the tab goes: the gap the slot showed,
/// the rule a tab dropped from another window follows (see
/// [`drop_command`]). While primary is held, the slot the drag opens. A
/// release elsewhere leaves the payload to the app (see
/// [`crate::tab_drag`]).
pub(super) fn drop_or_slot(
    ctx: &egui::Context,
    tabs: &[TabView],
    over: Option<Over>,
) -> (Option<Command>, Option<Slot>) {
    let Some(o) = over else {
        return (None, None);
    };
    if o.released {
        egui::DragAndDrop::clear_payload(ctx);
        return (drop_command(tabs, o.tab, o.gap), None);
    }
    let down = ctx.input(|i| i.pointer.primary_down());
    let slot = tabs
        .iter()
        .position(|t| t.id == o.tab)
        .filter(|_| down)
        .map(|dragged| Slot {
            dragged,
            gap: o.gap.unwrap_or(tabs.len()),
        });
    (None, slot)
}

/// What the drag pass works on: the tabs as placed this frame.
pub(super) struct Bar<'a> {
    /// The rows' painter (clipped to their scrolling part).
    pub painter: Painter,
    pub tabs: &'a [TabView],
    /// Where each tab was placed, by index.
    pub placed: &'a [Placed],
    /// Where each row's tabs start, by row.
    pub row_starts: &'a [Pos2],
    /// The tabs' widths, each with its gap.
    pub widths: &'a [f32],
    /// The rows' room.
    pub bounds: Bounds,
    /// The tab being dragged, if any (see [`dragged_tab`]).
    pub dragging: Option<usize>,
    /// The bar's empty space (see [`super::empty_space`]).
    pub space: Rect,
    /// Where the rows' scrolling part is, and Scroll style's offset.
    pub view: Rect,
    pub scroll_x: f32,
    /// What tab `i`'s face shows.
    pub face: &'a dyn Fn(usize) -> TabFace<'a>,
    pub font: &'a FontId,
    pub colors: &'a ChromeColors,
}

/// Keep moving under a stationary pointer over either arrow. Away from
/// the edges, only scroll enough to show the open slot.
fn scroll_drag(ui: &Ui, bar: &Bar<'_>, slot: Rect, pos: Pos2) -> Option<f32> {
    if bar.bounds.wrap {
        return None;
    }
    let view = bar.view;
    let edge = super::scroll::edge_width(view.width());
    let direction = if view.contains(pos) && pos.x <= view.left() + edge {
        -1.0
    } else if view.contains(pos) && pos.x >= view.right() - edge {
        1.0
    } else {
        return offset_to_show(slot, view, bar.scroll_x);
    };
    let max = (bar.widths.iter().sum::<f32>() - view.width()).max(0.0);
    let step = 640.0 * ui.input(|i| i.stable_dt.min(0.05));
    let next = (bar.scroll_x + direction * step).clamp(0.0, max);
    if (bar.scroll_x - next).abs() <= 0.01 {
        return None;
    }
    ui.request_repaint();
    Some(next)
}

impl DragState {
    /// Starts a frame: nothing is reserved yet.
    pub(super) fn begin(&mut self) {
        self.reserved = None;
    }

    /// Keeps shapes, after the rows' tabs, for the outline of a slot of
    /// `size` and the empty space's, so both are painted under the scroll
    /// area's fades. Called once the last tab is placed, while a tab is
    /// dragged.
    pub(super) fn reserve(&mut self, painter: &Painter, size: Vec2) {
        rounded_outline(
            Rect::from_min_size(Pos2::ZERO, size).shrink(0.5),
            f32::from(RADIUS),
            &mut self.outline,
        );
        self.dashes.clear();
        Shape::dashed_line_many(
            &self.outline,
            Stroke::NONE,
            DASH,
            DASH_GAP,
            &mut self.dashes,
        );
        // A few spare: a narrowed slot may split its dashes differently.
        let count = self.dashes.len() + 4 + 1;
        self.dashes.clear();
        let first = painter.add(Shape::Noop).0;
        for _ in 1..count {
            painter.add(Shape::Noop);
        }
        self.reserved = Some((first, count));
    }

    /// The drag pass, once every tab is placed and painted where it rests.
    /// With a slot open (`open`, from the drag `over` the bar), or a drop's
    /// order awaited (`dropped` starts one), moves the tabs to where the
    /// rows reflowed around the slot put them. With a slot open, also draws
    /// the slot, the empty space's outline when the pointer is on it, and
    /// the dragged tab floating at the pointer.
    pub(super) fn finish(
        &mut self,
        ui: &Ui,
        bar: &Bar<'_>,
        open: Option<(Slot, Over)>,
        dropped: Option<Command>,
    ) {
        let now = ui.input(|i| i.time);
        self.hold(ui, bar);
        if let Some(Command::MoveTab { tab, to }) = dropped {
            self.pending = Some(Pending {
                tab,
                to,
                since: now,
            });
        }
        if open.is_some() {
            self.pending = None;
        }
        let Some(slot) = open
            .map(|(s, _)| s)
            .or_else(|| self.awaited(ui, bar.tabs, now))
        else {
            self.scroll_to = None;
            return;
        };
        let width = flow(bar.widths, Some(slot), &bar.bounds, &mut self.display)
            .unwrap_or(bar.widths[slot.dragged]);
        // Where tab `i` is drawn: its place in the reflowed rows, each row
        // starting where it did (row one after the lead, even when it held
        // no tab).
        let drawn_at = |i: usize| {
            let p = self.display[i];
            bar.row_starts
                .get(p.row)
                .map_or(bar.placed[i].rect.min, |&o| o + vec2(p.x, 0.0))
        };
        move_tabs(ui, bar, slot.dragged, open.is_none(), &drawn_at);
        let at = Rect::from_min_size(drawn_at(slot.dragged), vec2(width - GAP, TAB_H));
        let Some((_, over)) = open else {
            return;
        };
        self.paint_slot(ui, bar, at, over);
        if let Some((_, grab)) = self.grab {
            let face = (bar.face)(slot.dragged);
            let size = bar.placed[slot.dragged].rect.size();
            let floating = Rect::from_min_size(over.pos - grab, size);
            paint_floating(ui.ctx(), floating, &face, bar.font, bar.colors);
        }
        self.scroll_to = scroll_drag(ui, bar, at, over.pos);
    }

    /// Records where the dragged tab is held, when its drag begins; forgets
    /// it when no tab is dragged.
    fn hold(&mut self, ui: &Ui, bar: &Bar<'_>) {
        let Some(d) = bar.dragging else {
            self.grab = None;
            return;
        };
        let (id, home) = (bar.tabs[d].id, bar.placed[d].rect);
        if self.grab.is_none_or(|(t, _)| t != id) {
            let press = ui
                .input(|i| i.pointer.press_origin())
                .unwrap_or(home.center());
            self.grab = Some((id, press - home.min));
        }
    }

    /// The slot of a drop whose new order is awaited: until `tabs` has it,
    /// the tab is gone, or [`PENDING`] has passed since the drop.
    fn awaited(&mut self, ui: &Ui, tabs: &[TabView], now: f64) -> Option<Slot> {
        let p = self.pending?;
        let left = PENDING - (now - p.since);
        let from = tabs.iter().position(|t| t.id == p.tab);
        match from {
            Some(from) if left > 0.0 && from != p.to && p.to < tabs.len() => {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64(left));
                let gap = if p.to > from { p.to + 1 } else { p.to };
                Some(Slot { dragged: from, gap })
            }
            _ => {
                self.pending = None;
                None
            }
        }
    }

    /// Paints the open slot at `at` into the reserved shapes, and the empty
    /// space's outline when the pointer (`over`) is on it.
    fn paint_slot(&mut self, ui: &Ui, bar: &Bar<'_>, at: Rect, over: Over) {
        let painter = &bar.painter;
        rounded_outline(at.shrink(0.5), f32::from(RADIUS), &mut self.outline);
        let stroke = Stroke::new(1.0, slot_color(bar.colors));
        self.dashes.clear();
        Shape::dashed_line_many(&self.outline, stroke, DASH, DASH_GAP, &mut self.dashes);
        let (first, count) = self.reserved.unwrap_or((0, 0));
        // The last reserved shape is the empty space's outline.
        let dashes = count.saturating_sub(1);
        for (k, dash) in self.dashes.drain(..).enumerate() {
            if k < dashes {
                painter.set(ShapeIdx(first + k), dash);
            } else {
                painter.add(dash);
            }
        }
        if !bar.space.contains(over.pos) {
            return;
        }
        // Right of the slot, which ends the reflowed rows (Wrap), or of
        // "+ New ▾" (Scroll), to the end of the space.
        let left = if bar.bounds.wrap {
            at.right() + GAP
        } else {
            bar.space.left()
        };
        let empty = Rect::from_x_y_ranges(left..=bar.space.right(), at.y_range());
        if !empty.is_positive() {
            return;
        }
        let outline = Shape::rect_stroke(
            empty,
            CornerRadius::same(RADIUS),
            (1.0, ui.visuals().selection.stroke.color),
            egui::StrokeKind::Inside,
        );
        if bar.bounds.wrap && count > 0 {
            painter.set(ShapeIdx(first + dashes), outline);
        } else {
            // Scroll style's space is outside the scrolling part.
            ui.painter().add(outline);
        }
    }
}

pub(super) mod shapes;
