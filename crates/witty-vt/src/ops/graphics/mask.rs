//! A placement keeps one anchor, identity and source across partial erases. Store
//! surviving cell rectangles relative to its anchor. Convert them to pixel crops
//! only for a snapshot, so repeated edits never accumulate rounding errors.
use super::{
    Ctx, HashSet, ImagePlacement, ImageSnapshot, ImageSource, MAX_PLACEMENTS, placeholders::span,
};
use crate::state::State;

const PARTS: usize = 64;

#[derive(Debug, Clone, Copy)]
struct Part {
    left: u16,
    top: u16,
    right: u16,
    bottom: u16,
}

#[derive(Default, Debug)]
pub(super) struct Mask(Vec<Part>);

impl Mask {
    pub fn count(&self) -> usize {
        self.0.len().max(1)
    }

    /// Return false to discard a fully erased placement. Bounds are inclusive,
    /// in screen order. A checkerboard cannot grow the retained list forever:
    /// retire this one placement if it would exceed either allocation budget.
    fn erase(
        &mut self,
        rect: ImagePlacement,
        at: [i64; 2],
        first: (u16, u16),
        last: (u16, u16),
        available: &mut usize,
    ) -> bool {
        let [x, y] = at;
        let start = (i64::from(first.0), i64::from(first.1));
        let end = (i64::from(last.0), i64::from(last.1));
        let touched = |part: &Part| {
            if start.0 == end.0
                && (start.1 >= x + i64::from(part.right) || end.1 < x + i64::from(part.left))
            {
                return false;
            }
            (y + i64::from(part.top), x + i64::from(part.left)) <= end
                && (
                    y + i64::from(part.bottom) - 1,
                    x + i64::from(part.right) - 1,
                ) >= start
        };
        let full = Part {
            left: 0,
            top: 0,
            right: rect.cols,
            bottom: rect.rows,
        };
        if !touched(&full) || (!self.0.is_empty() && !self.0.iter().any(touched)) {
            return true;
        }
        *available += self.count();
        if self.0.is_empty() {
            self.0.push(full);
        }
        let count = self.0.len();
        for i in 0..count {
            let p = self.0[i];
            if !touched(&p) {
                self.0.push(p);
                continue;
            }
            let cut = |value: i64, a: u16, b: u16| {
                u16::try_from(value.clamp(a.into(), b.into())).unwrap_or(a)
            };
            let top = cut(start.0 - y, p.top, p.bottom);
            let bottom = cut(end.0 - y + 1, p.top, p.bottom);
            if p.top < top {
                self.0.push(Part { bottom: top, ..p });
            }
            if start.0 >= y + i64::from(p.top) {
                let right = cut(start.1 - x, p.left, p.right);
                if p.left < right {
                    self.0.push(Part {
                        right,
                        top,
                        bottom: top + 1,
                        ..p
                    });
                }
            }
            if end.0 < y + i64::from(p.bottom) {
                let left = cut(end.1 - x + 1, p.left, p.right);
                if left < p.right {
                    self.0.push(Part {
                        left,
                        top: bottom - 1,
                        bottom,
                        ..p
                    });
                }
            }
            if p.bottom > bottom {
                self.0.push(Part { top: bottom, ..p });
            }
        }
        self.0.drain(..count);
        if self.0.is_empty() || self.0.len() > PARTS.min(*available) {
            return false;
        }
        *available -= self.0.len();
        true
    }

    pub fn any(
        &self,
        rect: ImagePlacement,
        at: [i64; 2],
        mut check: impl FnMut([i64; 2], ImagePlacement) -> bool,
    ) -> bool {
        if self.0.is_empty() {
            return check(at, rect);
        }
        self.0.iter().any(|p| {
            check(
                [at[0] + i64::from(p.left), at[1] + i64::from(p.top)],
                ImagePlacement {
                    cols: p.right - p.left,
                    rows: p.bottom - p.top,
                    ..rect
                },
            )
        })
    }

    pub fn visible(
        &self,
        rect: ImagePlacement,
        src: &ImageSource,
        state: &State,
        snapshot: &mut ImageSnapshot,
        seen: &mut HashSet<u64>,
    ) {
        let size = state.screens.active().grid.size();
        let mut emit = |piece: ImagePlacement| {
            if piece.row >= i32::from(size.rows())
                || piece.row <= -i32::from(piece.rows)
                || piece.col >= i32::from(size.cols())
                || piece.col <= -i32::from(piece.cols)
                || snapshot.placements.len() >= MAX_PLACEMENTS
            {
                return;
            }
            if seen.insert(src.id) {
                snapshot.sources.push(src.clone());
            }
            snapshot.placements.push(piece);
        };
        if self.0.is_empty() {
            emit(rect);
            return;
        }
        for p in &self.0 {
            if let Some(piece) = p.clip(rect, src, state.cell_pixels) {
                emit(piece);
            }
        }
    }
}

impl Part {
    fn clip(
        self,
        rect: ImagePlacement,
        src: &ImageSource,
        cell: Option<(u16, u16)>,
    ) -> Option<ImagePlacement> {
        let [x, y, w, h] = rect.crop.unwrap_or([0, 0, src.width, src.height]);
        let (cw, ch) = cell.unwrap_or((1, 1));
        let [ox, oy] = rect.offset;
        let [px, py] = rect.dest_px.unwrap_or([
            (u32::from(rect.cols) * u32::from(cw)).saturating_sub(ox.into()),
            (u32::from(rect.rows) * u32::from(ch)).saturating_sub(oy.into()),
        ]);
        let cols = self.right - self.left;
        let rows = self.bottom - self.top;
        let (dx, dw, left, sw) = span(self.left, cols, cw, ox, px, w)?;
        let (dy, dh, top, sh) = span(self.top, rows, ch, oy, py, h)?;
        Some(ImagePlacement {
            col: rect.col + i32::from(self.left),
            row: rect.row + i32::from(self.top),
            cols,
            rows,
            crop: Some([x + left, y + top, sw, sh]),
            offset: [dx, dy],
            dest_px: cell.and_then(|_| {
                Some([
                    u16::try_from(dw).ok()?.into(),
                    u16::try_from(dh).ok()?.into(),
                ])
            }),
            ..rect
        })
    }
}

pub(in crate::ops) fn erase(
    ctx: &mut Ctx<'_>,
    region: impl FnOnce(u16, u16) -> ((u16, u16), (u16, u16)),
) {
    let cursor = ctx.state.screens.active().cursor;
    let (first, last) = region(cursor.row(), cursor.col());
    apply(ctx.state, first, last, true);
}

pub(in crate::ops) fn erase_region(state: &mut State, first: (u16, u16), last: (u16, u16)) {
    apply(state, first, last, false);
}

fn apply(state: &mut State, first: (u16, u16), last: (u16, u16), explicit: bool) {
    if !state.graphics.has_placements() {
        return;
    }
    let screens = &state.screens;
    let g = &mut state.graphics;
    let mut available = MAX_PLACEMENTS.saturating_sub(g.count());
    let before = g.placements.len() + g.relative.len();
    g.placements.retain_mut(|p| {
        // A negative layer exists to show text over it. EL/ED still erase it.
        if !explicit && p.rect.z < 0 {
            return true;
        }
        let Some(pt) = screens.locate(p.at) else {
            return true;
        };
        p.mask
            .erase(p.rect, [pt.col.into(), pt.row], first, last, &mut available)
    });
    if !g.relative.is_empty() {
        // Relative placements rooted in placeholder text move with that text.
        // Only ordinary parents participate in the direct cell erase path.
        let mut origins = std::mem::take(&mut g.scratch);
        origins.clear();
        g.resolve_origins(screens, 0, &mut origins);
        g.retain_relative(|p| {
            if !explicit && p.rect.z < 0 {
                return true;
            }
            let Some(at) = p.position(&origins) else {
                return true;
            };
            p.mask.erase(p.rect, at, first, last, &mut available)
        });
        g.scratch = origins;
    }
    if g.placements.len() + g.relative.len() != before {
        g.collect(screens);
        state.screens.active_mut().grid.mark_all();
    }
}
