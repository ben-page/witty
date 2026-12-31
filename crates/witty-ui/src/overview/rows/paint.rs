//! Painting one row: its share of its workspace's card, the selection or
//! hover fill, a fold triangle or status marker, and the row's text, elided
//! with `…` where it is too long for its room.

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontId, Galley, Painter, Pos2, Rect, Shape, Stroke, Ui, Vec2, pos2,
};
use witty_protocol::StatusView;

use super::{ICON_W, indent};
use crate::chrome::ChromeColors;
use crate::overview::card::{self, CardPart, RowLook};
use crate::overview::elided;
use crate::overview::list_state::Entry;
use crate::overview::overlay::OverviewState;
use crate::overview::row_text::{ROW_H, RowText, two_lines};
use crate::overview::row_types::Row;
use crate::status::{Marker, marker};

/// A status marker's radius, in points.
const MARK_R: f32 = 4.0;
/// The one-line row's folder and branch columns, as shares of its width.
const FOLDER_SHARE: f32 = 0.35;
const BRANCH_SHARE: f32 = 0.20;
/// Space between a row's text columns, in points.
const COL_GAP: f32 = 12.0;
/// Space between the dim `workspace ›` and the title after it, in points.
const PREFIX_GAP: f32 = 6.0;
/// The room a terminal's title keeps, in points: about three letters and the
/// `…`. What else its row shows gives way to it. Under the 32.5 points that a
/// list 280 points wide leaves a title by worktree beside a branch and the
/// longest status word, so that list keeps every row's branch.
const TITLE_MIN_W: f32 = 32.0;
/// Space between a row's text and its right edge, in points.
const EDGE: f32 = 8.0;

/// A status marker centred on `c`: a dot, a ring or a small dot.
pub(in crate::overview) fn paint_marker(painter: &Painter, c: Pos2, m: Marker) {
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
/// with `…`, never cut mid-letter, and not drawn where the `…` does not fit.
struct RowPaint<'a> {
    painter: Painter,
    rect: Rect,
    left: f32,
    right: f32,
    y: f32,
    font: FontId,
    colors: &'a ChromeColors,
    /// De-emphasised text: `card_dim` inside a card, `dim` on an unfilled
    /// row off one, `text` on a filled row off one.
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
    /// `text` from `x` on line `y`, stopping at `end` (see [`elided::paint`]);
    /// returns the rect it took.
    fn fit(&self, text: &str, x: f32, end: f32, y: f32, style: (&FontId, Color32)) -> Rect {
        elided::paint(&self.painter, text, x, end, y, style)
    }

    /// `text` ending at `end`; wider than `end - start`, it gives way at its
    /// `cut` end (`…` and as much of its tail as fits, or its head elided
    /// from `start`). Returns the rect it took: where not even the `…` fits,
    /// nothing is drawn and the rect is empty, at `end`.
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
        let nothing = Rect::from_min_size(pos2(end, self.y), Vec2::ZERO);
        if cut == Cut::End {
            let rect = self.fit(text, start, end, self.y, (&self.font, color));
            return if rect.is_positive() { rect } else { nothing };
        }
        let dots = self
            .painter
            .layout_no_wrap("\u{2026}".to_owned(), self.font.clone(), color);
        let keep = room - dots.size().x;
        if keep < 0.0 {
            return nothing;
        }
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
    fn two_lines(&self, text: &RowText) -> Rect {
        let title = self.main(&text.main, self.right, self.colors.text);
        self.second_line(text);
        title
    }

    /// A row's `sub`, if it has one, on its second line.
    fn second_line(&self, text: &RowText) {
        if !text.sub.is_empty() {
            let sub = FontId::proportional(self.font.size - 1.0);
            let y = self.rect.bottom() - ROW_H / 2.0 + 1.0;
            self.fit(&text.sub, self.left, self.right, y, (&sub, self.dim));
        }
    }

    /// The least room `title` keeps: [`TITLE_MIN_W`], or its own width when it
    /// fits in that, in whole points as egui rounds a text's room. An elided
    /// title keeps all of it: in just the width it took there, egui would cut
    /// one letter more. Measured only for a row with less than that.
    fn title_least(&self, title: &str) -> f32 {
        let style = (&self.font, self.colors.text);
        elided::lay_out(&self.painter, title, TITLE_MIN_W, style)
            .filter(|g| !g.elided)
            .map_or(TITLE_MIN_W, |g| g.size().x.ceil())
    }

    /// Whether `room` is at least what `title` keeps ([`Self::title_least`]).
    fn has_title_room(&self, title: &str, room: f32) -> bool {
        room >= TITLE_MIN_W || room >= self.title_least(title)
    }

    /// `text` laid out in `room`, which it shares with `title` and a `gap`
    /// between them: elided where the title would have less than its least.
    fn beside_title(
        &self,
        text: &str,
        (room, gap): (f32, f32),
        title: &str,
        color: Color32,
    ) -> Option<Arc<Galley>> {
        let style = (&self.font, color);
        let galley = elided::lay_out(&self.painter, text, room, style);
        let left = room - gap - galley.as_ref().map_or(0.0, |g| g.size().x);
        if left >= TITLE_MIN_W {
            return galley;
        }
        let least = self.title_least(title);
        if left >= least {
            return galley;
        }
        elided::lay_out(&self.painter, text, room - gap - least, style)
    }

    /// A status-view terminal on one line: the dim `workspace ›` and the
    /// title on the left, elided before two right-aligned columns, the
    /// folder (a long one loses its start) and the branch (its end). The
    /// folder is left out where it would leave the title less than its least
    /// ([`Self::title_least`]); then the workspace gives way.
    fn one_line(&self, text: &RowText) -> Rect {
        let w = self.rect.width();
        let dim = self.dim;
        let branch_left = self.right - w * BRANCH_SHARE;
        let folder_right = branch_left - COL_GAP;
        let folder_left = folder_right - w * FOLDER_SHARE + COL_GAP;
        let mut title_end = folder_left - COL_GAP;
        if self.has_title_room(&text.main, title_end - self.left) {
            self.fit_right(&text.folder, folder_left, folder_right, Cut::Start, dim);
        } else {
            title_end = folder_right;
        }
        self.fit_right(&text.branch, branch_left, self.right, Cut::End, dim);
        let room = (title_end - self.left, PREFIX_GAP);
        let title_left = self
            .beside_title(&text.prefix, room, &text.main, dim)
            .map_or(self.left, |prefix| {
                elided::place(&self.painter, prefix, self.left, self.y, dim).right() + PREFIX_GAP
            });
        let style = (&self.font, self.colors.text);
        self.fit(&text.main, title_left, title_end, self.y, style)
    }

    /// A workspace-view terminal: the title, then at the right its status
    /// word in the status's colour with the branch and marks before it. The
    /// branch and marks are left out where they would leave the title less than
    /// its least ([`Self::title_least`]); then the status word gives way.
    /// What its agent asks the user is on a second line.
    fn workspace_terminal(&self, text: &RowText, status: StatusView) -> Rect {
        let mut end = self.right;
        let ink = self.colors.status_text.of(status);
        if let (Some(word), Some(ink)) = (text.status_word, ink) {
            let room = (self.right - self.left, COL_GAP);
            if let Some(word) = self.beside_title(word, room, &text.main, ink) {
                let left = self.right - word.size().x;
                elided::place(&self.painter, word, left, self.y, ink);
                end = left - COL_GAP;
            }
        }
        let detail_left = end - self.rect.width() * 0.3;
        let title_end = if text.detail.is_empty() {
            // After a status word `end` has its gap already: a title short of
            // room ends there.
            let near = end - COL_GAP;
            if end < self.right && !self.has_title_room(&text.main, near - self.left) {
                end
            } else {
                near
            }
        } else if self.has_title_room(&text.main, detail_left - COL_GAP - self.left) {
            self.fit_right(&text.detail, detail_left, end, Cut::End, self.dim);
            detail_left - COL_GAP
        } else {
            end
        };
        self.second_line(text);
        self.main(&text.main, title_end, self.colors.text)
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
    /// right, dim; then `sub`, if it has one, on a second line, dim and a
    /// point smaller.
    fn plain(&self, text: &RowText, color: Color32) {
        let detail_left = if text.detail.is_empty() {
            self.right
        } else {
            (self.right - self.rect.width() * 0.4).max(self.left)
        };
        self.main(&text.main, detail_left - COL_GAP, color);
        self.fit_right(&text.detail, detail_left, self.right, Cut::Start, self.dim);
        self.second_line(text);
    }
}

/// Paints row `i` in `rect` (the row less any gap above it): its share of
/// its workspace's card, the selection or hover fill, a fold triangle or
/// status marker, and the row's text.
pub(super) fn paint_row(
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
    let look = match (s.list().selected() == Some(i), hovered) {
        (true, _) => RowLook::Selected { has_keyboard },
        (false, true) => RowLook::Hovered,
        (false, false) => RowLook::Rest,
    };
    // `dim` is guarded only on unfilled chrome: a hovered or selected row
    // off a card draws its de-emphasised text in `text`. A selected row
    // takes a selected header's `selection` (half of it with the list
    // unfocused), on which the chrome's text is guarded.
    let mut dim = card::dim(text.card, colors);
    let content = if text.card == CardPart::None {
        let fill = match look {
            RowLook::Selected { has_keyboard: true } => Some(colors.selection),
            RowLook::Selected {
                has_keyboard: false,
            } => Some(colors.selection.gamma_multiply(0.5)),
            RowLook::Hovered => Some(colors.hover),
            RowLook::Rest => None,
        };
        if let Some(fill) = fill {
            painter.rect_filled(rect, CornerRadius::same(6), fill);
            dim = colors.text;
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
        dim,
    };
    match row {
        Row::StatusHeader { status, .. } => {
            let ink = colors.status_text.of(*status);
            p.heading(text, ink.unwrap_or(colors.strong));
        }
        Row::QuietHeader { collapsed, .. } => {
            fold_triangle(&p.painter, icon, *collapsed, colors.text);
            p.heading(text, colors.strong);
        }
        Row::Terminal {
            status, progress, ..
        } => {
            if let Some(m) = marker(*status) {
                paint_marker(&p.painter, icon, m);
            }
            let title = match (text.by_status, two) {
                (true, true) => p.two_lines(text),
                (true, false) => p.one_line(text),
                (false, _) => p.workspace_terminal(text, *status),
            };
            if let Some(progress) = progress {
                crate::status::paint_progress(&p.painter, title, *progress);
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
        Row::Notice { .. } => p.plain(text, colors.warn_text),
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
