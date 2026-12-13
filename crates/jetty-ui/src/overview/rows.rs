//! The rows: the row pass (scrolling, hit testing, clicks) and painting each
//! row, its card share, fold triangle or status marker, and text.

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, UiBuilder, pos2,
    vec2,
};
use jetty_protocol::StatusView;

use super::card::{self, CARD_GAP, CardPart, RowLook};
use super::feedback::ListFeedback;
use super::list_state::Entry;
use super::overlay::{KeyboardAt, OverviewState};
use super::row_text::{ROW_H, RowText, rows_in_view, two_lines};
use super::row_types::Row;
use crate::chrome::ChromeColors;
use crate::status::{Marker, marker};

/// Indentation per depth level, in points.
pub(super) const INDENT: f32 = 16.0;
/// Room for a fold triangle or a status marker, in points.
pub(super) const ICON_W: f32 = 14.0;
/// A status marker's radius, in points.
const MARK_R: f32 = 4.0;
/// The one-line row's folder and branch columns, as shares of its width.
const FOLDER_SHARE: f32 = 0.35;
const BRANCH_SHARE: f32 = 0.20;
/// Space between a row's text columns, in points.
const COL_GAP: f32 = 12.0;
/// Space between a row's text and its right edge, in points.
const EDGE: f32 = 8.0;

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
        .id_salt("jetty-overview-rows")
        .auto_shrink([false, false]);
    if list.scroll_to_selected()
        && let Some((top, bottom)) = list.selected().and_then(|i| list.span(i))
    {
        let offset = list.offset();
        if top < offset {
            area = area.vertical_scroll_offset(top);
        } else if bottom > offset + rect.height() {
            area = area.vertical_scroll_offset(bottom - rect.height());
        }
    }
    let list_has_keyboard = s.keyboard() == KeyboardAt::List;
    let out = ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        area.show_viewport(ui, |ui, viewport| {
            ui.set_height(height);
            let range = rows_in_view(entries, height, viewport.min.y, viewport.max.y);
            let origin = ui.max_rect().top();
            let first = entries.get(range.start).map_or(0.0, |e| e.top);
            let shown =
                Rect::from_x_y_ranges(ui.max_rect().x_range(), origin + first..=origin + height);
            ui.scope_builder(UiBuilder::new().max_rect(shown), |ui| {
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
                    row_clicks(s, i, r, &resp, &mut clicks);
                    if list.selected() == Some(i) {
                        clicks.selected_rect = Some(r);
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

/// A status marker centred on `c`: a dot, a ring or a small dot.
pub(super) fn paint_marker(painter: &Painter, c: Pos2, m: Marker) {
    if m.small {
        painter.circle_filled(c, MARK_R * 0.5, m.color);
    } else if m.filled {
        painter.circle_filled(c, MARK_R, m.color);
    } else {
        painter.circle_stroke(c, MARK_R - 0.75, (1.5, m.color));
    }
}

/// Painting one row's text: the painter (clipped to the row), the row's
/// rect, where its text starts and ends, its first line's centre, the body
/// font and the chrome's colours. Text too long for its room is elided
/// with `…`, never cut mid-letter.
struct RowPaint<'a> {
    painter: Painter,
    rect: Rect,
    left: f32,
    right: f32,
    y: f32,
    font: FontId,
    colors: &'a ChromeColors,
    /// De-emphasised text: `card_dim` inside a card, else `dim`.
    dim: Color32,
}

/// Which end of a right-aligned text gives way when it is too wide.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cut {
    /// Its start (a folder: the end is what tells folders apart).
    Start,
    /// Its end.
    End,
}

impl RowPaint<'_> {
    /// `text` from `x` on line `y`, its end elided to stop at `end`;
    /// returns the rect it took.
    fn fit(&self, text: &str, x: f32, end: f32, y: f32, (font, color): (&FontId, Color32)) -> Rect {
        let mut job = LayoutJob::simple_singleline(text.to_owned(), font.clone(), color);
        job.wrap = TextWrapping::truncate_at_width((end - x).max(0.0));
        let galley = self.painter.layout_job(job);
        let rect = Rect::from_min_size(pos2(x, y - galley.size().y / 2.0), galley.size());
        self.painter.galley(rect.min, galley, color);
        rect
    }

    /// `text` ending at `end`; wider than `end - start`, it gives way at its
    /// `cut` end (`…` and as much of its tail as fits, or its head elided
    /// from `start`).
    fn fit_right(&self, text: &str, start: f32, end: f32, cut: Cut, color: Color32) -> Rect {
        let room = (end - start).max(0.0);
        let galley = self
            .painter
            .layout_no_wrap(text.to_owned(), self.font.clone(), color);
        let (w, h) = (galley.size().x, galley.size().y);
        let top = self.y - h / 2.0;
        if w <= room {
            let rect = Rect::from_min_size(pos2(end - w, top), galley.size());
            self.painter.galley(rect.min, galley, color);
            return rect;
        }
        if cut == Cut::End {
            return self.fit(text, start, end, self.y, (&self.font, color));
        }
        let dots = self
            .painter
            .layout_no_wrap("\u{2026}".to_owned(), self.font.clone(), color);
        let keep = room - dots.size().x;
        // The first glyph from which the rest fits after the `…`.
        let from = galley
            .rows
            .first()
            .and_then(|r| r.glyphs.iter().map(|g| g.pos.x).find(|x| w - x <= keep))
            .unwrap_or(w);
        let tail_left = end - (w - from);
        let clip = Rect::from_x_y_ranges(tail_left..=end, self.rect.y_range());
        self.painter
            .with_clip_rect(clip.intersect(self.painter.clip_rect()))
            .galley(pos2(end - w, top), galley, color);
        let dots_left = tail_left - dots.size().x;
        self.painter.galley(pos2(dots_left, top), dots, color);
        Rect::from_min_max(pos2(dots_left, top), pos2(end, top + h))
    }

    /// The row's main text on the left, in `color`, elided at `end`.
    fn main(&self, text: &str, end: f32, color: Color32) -> Rect {
        self.fit(text, self.left, end, self.y, (&self.font, color))
    }

    /// A status-view heading: its name in `color` (Medium), then its count,
    /// dim.
    fn heading(&self, text: &RowText, color: Color32) {
        let medium = crate::chrome::medium(self.font.size);
        let name = self.fit(&text.main, self.left, self.right, self.y, (&medium, color));
        let style = (&self.font, self.dim);
        self.fit(&text.detail, name.right() + 8.0, self.right, self.y, style);
    }

    /// A status-view terminal on two lines: the title, then `sub`, dim and
    /// a point smaller.
    fn two_lines(&self, text: &RowText) {
        self.main(&text.main, self.right, self.colors.text);
        let sub = FontId::proportional(self.font.size - 1.0);
        let y = self.rect.bottom() - ROW_H / 2.0 + 1.0;
        self.fit(&text.sub, self.left, self.right, y, (&sub, self.dim));
    }

    /// A status-view terminal on one line: the dim `workspace ›` and the
    /// title on the left, elided before two right-aligned columns, the
    /// folder (a long one loses its start) and the branch (its end).
    fn one_line(&self, text: &RowText) {
        let w = self.rect.width();
        let branch_left = self.right - w * BRANCH_SHARE;
        let folder_right = branch_left - COL_GAP;
        let folder_left = folder_right - w * FOLDER_SHARE + COL_GAP;
        let title_end = folder_left - COL_GAP;
        let prefix = self.main(&text.prefix, title_end, self.dim);
        let style = (&self.font, self.colors.text);
        self.fit(&text.main, prefix.right() + 6.0, title_end, self.y, style);
        let dim = self.dim;
        self.fit_right(&text.folder, folder_left, folder_right, Cut::Start, dim);
        self.fit_right(&text.branch, branch_left, self.right, Cut::End, dim);
    }

    /// A workspace-view terminal: the title, then at the right its status
    /// word in the status's colour with the branch and marks before it.
    fn workspace_terminal(&self, text: &RowText, status: StatusView) {
        let mut end = self.right;
        if let (Some(word), Some(m)) = (text.status_word, marker(status)) {
            end = self
                .fit_right(word, self.left, self.right, Cut::End, m.color)
                .left()
                - COL_GAP;
        }
        let detail_left = if text.detail.is_empty() {
            end
        } else {
            (end - self.rect.width() * 0.3).max(self.left)
        };
        self.main(&text.main, detail_left - COL_GAP, self.colors.text);
        self.fit_right(&text.detail, detail_left, end, Cut::End, self.dim);
    }

    /// A workspace header on one line, all on the band: the name (strong),
    /// its repo line, and its place at the right. The repo line gives way
    /// first, then the name; `dim` is not readable on the band, so the repo
    /// line and place are `text`.
    fn header(&self, text: &RowText) {
        let color = self.colors.text;
        let place = self.fit_right(&text.detail, self.left, self.right, Cut::End, color);
        let end = place.left() - COL_GAP;
        let name = self.main(&text.main, end, self.colors.strong);
        // `· branch` (the workspace's own repo) reads as part of the name.
        let gap = if text.repo.starts_with('\u{b7}') {
            COL_GAP / 2.0
        } else {
            COL_GAP
        };
        let repo_left = name.right() + gap;
        if !text.repo.is_empty() && repo_left < end {
            self.fit(&text.repo, repo_left, end, self.y, (&self.font, color));
        }
    }

    /// A workspace header on two lines, in the same band: the name, then
    /// under it `repo line · place`, a point smaller.
    fn header_two_lines(&self, text: &RowText) {
        self.main(&text.main, self.right, self.colors.strong);
        let sub = FontId::proportional(self.font.size - 1.0);
        let y = self.rect.bottom() - ROW_H / 2.0 + 1.0;
        self.fit(
            &text.sub,
            self.left,
            self.right,
            y,
            (&sub, self.colors.text),
        );
    }

    /// Any other row: its text on the left in `color` and its detail at the
    /// right, dim.
    fn plain(&self, text: &RowText, color: Color32) {
        let detail_left = if text.detail.is_empty() {
            self.right
        } else {
            (self.right - self.rect.width() * 0.4).max(self.left)
        };
        self.main(&text.main, detail_left - COL_GAP, color);
        self.fit_right(&text.detail, detail_left, self.right, Cut::Start, self.dim);
    }
}

/// Paints row `i` in `rect` (the row less any gap above it): its share of
/// its workspace's card, the selection or hover fill, a fold triangle or
/// status marker, and the row's text.
fn paint_row(
    ui: &Ui,
    rect: Rect,
    s: &OverviewState,
    i: usize,
    has_keyboard: bool,
    hovered: bool,
    colors: &ChromeColors,
) {
    let Some(Entry { row, text, .. }) = s.list().entries().get(i) else {
        return;
    };
    let painter = ui.painter_at(rect);
    let visuals = ui.visuals();
    let look = match (s.list().selected() == Some(i), hovered) {
        (true, _) => RowLook::Selected { has_keyboard },
        (false, true) => RowLook::Hovered,
        (false, false) => RowLook::Rest,
    };
    let content = if text.card == CardPart::None {
        let fill = match look {
            RowLook::Selected { has_keyboard: true } => Some(visuals.selection.bg_fill),
            RowLook::Selected {
                has_keyboard: false,
            } => Some(visuals.selection.bg_fill.gamma_multiply(0.5)),
            RowLook::Hovered => Some(colors.hover),
            RowLook::Rest => None,
        };
        if let Some(fill) = fill {
            painter.rect_filled(rect, CornerRadius::same(6), fill);
        }
        rect
    } else {
        card::paint(&painter, rect, text.card, look, colors)
    };
    // The icon keeps the row's own indent, where a click folds.
    let start = rect.left() + indent(s, i);
    let two = two_lines(text, s.list().lines());
    let y = if two {
        content.top() + ROW_H / 2.0
    } else {
        content.center().y
    };
    let icon = pos2(start + ICON_W / 2.0, y);
    let p = RowPaint {
        painter,
        rect: content,
        left: start + ICON_W + 4.0,
        right: content.right() - EDGE,
        y,
        font: egui::TextStyle::Body.resolve(ui.style()),
        colors,
        dim: card::dim(text.card, colors),
    };
    match row {
        Row::StatusHeader { status, .. } => {
            p.heading(text, marker(*status).map_or(colors.strong, |m| m.color));
        }
        Row::QuietHeader { collapsed, .. } => {
            fold_triangle(&p.painter, icon, *collapsed, colors.text);
            p.heading(text, colors.strong);
        }
        Row::Terminal { status, .. } => {
            if let Some(m) = marker(*status) {
                paint_marker(&p.painter, icon, m);
            }
            if two {
                p.two_lines(text);
            } else if text.by_status {
                p.one_line(text);
            } else {
                p.workspace_terminal(text, *status);
            }
        }
        Row::Workspace { collapsed, .. } => {
            fold_triangle(&p.painter, icon, *collapsed, colors.text);
            if two {
                p.header_two_lines(text);
            } else {
                p.header(text);
            }
        }
        Row::ClosedHeader { collapsed, .. } => {
            fold_triangle(&p.painter, icon, *collapsed, colors.text);
            p.plain(text, colors.strong);
        }
        Row::Notice { .. } => p.plain(text, visuals.warn_fg_color),
        Row::Group { .. } => p.plain(text, p.dim),
        Row::Closed { .. } => p.plain(text, colors.text),
    }
}

fn fold_triangle(painter: &Painter, c: Pos2, collapsed: bool, color: Color32) {
    let h = 4.0;
    let points = if collapsed {
        vec![
            pos2(c.x - h / 2.0, c.y - h),
            pos2(c.x - h / 2.0, c.y + h),
            pos2(c.x + h, c.y),
        ]
    } else {
        vec![
            pos2(c.x - h, c.y - h / 2.0),
            pos2(c.x + h, c.y - h / 2.0),
            pos2(c.x, c.y + h),
        ]
    };
    painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
}
