//! The part of the previewed terminal's grid that fits the preview
//! ([`PreviewGrid`]), the rows it picks ([`visible_rows`]) and the first
//! column it copies ([`visible_cols`]).

use std::ops::Range;

use witty_protocol::{DecodedCell, Style, TerminalId, flags};
use witty_render::GridView;

/// The rows drawn when a grid of `rows` rows is shown in `fit` rows: all of
/// them when they fit; else the bottom `fit` rows when the cursor is among
/// them, or the `fit` rows ending at the cursor row when it is higher up (a
/// shell with a short history shows its prompt and what is above it). A
/// cursor past the grid counts as on its last row.
#[must_use]
pub fn visible_rows(rows: u16, fit: u16, cursor_row: u16) -> Range<u16> {
    if rows <= fit {
        return 0..rows;
    }
    if fit == 0 {
        return 0..0;
    }
    let bottom = rows - fit;
    let cursor = cursor_row.min(rows - 1);
    let start = if cursor >= bottom {
        bottom
    } else {
        (cursor + 1).saturating_sub(fit)
    };
    start..start + fit
}

/// The first column drawn when a grid of `cols` columns is shown in `fit`
/// columns, given the first column drawn last time (`from`): `from` while the
/// cursor is inside `from..from + fit` or hidden (`None`), else the least
/// shift that brings it inside; `0` when every column fits. A `from` that
/// leaves the grid short (the fit grew) is pulled back first; a cursor past
/// the grid counts as on its last column.
#[must_use]
pub fn visible_cols(cols: u16, fit: u16, cursor_col: Option<u16>, from: u16) -> u16 {
    if cols <= fit {
        return 0;
    }
    let last = cols - fit;
    let from = from.min(last);
    let Some(cursor) = cursor_col.map(|c| c.min(cols - 1)) else {
        return from;
    };
    if cursor < from {
        cursor
    } else if cursor >= from + fit {
        cursor + 1 - fit
    } else {
        from
    }
}

/// `style` as a blank cell wears it: the same colours and attributes, but not double width.
fn blank_style(style: Style) -> Style {
    Style {
        flags: style.flags & !flags::WIDE,
        ..style
    }
}

/// Whether `d` is the blank that stands for the leading wide spacer `s`.
fn is_blank_of(d: &DecodedCell, s: &DecodedCell) -> bool {
    d.text.is_empty() && !d.wide_spacer && d.style == blank_style(s.style)
}

/// What a copy was made from: the terminal, the fit, the source's size
/// (`(cols, rows)` each) and whether the preview had the keys.
type Copied = (TerminalId, (u16, u16), (u16, u16), bool);

/// The part of the previewed terminal's grid that fits the preview.
#[derive(Debug, Default)]
pub(crate) struct PreviewGrid {
    /// What the renderer draws (under `preview::preview_key`).
    grid: GridView,
    /// The terminal and fit last copied, with the source's size.
    copied: Option<Copied>,
    /// The source changed since the last copy.
    stale: bool,
    /// The first source column copied (see [`visible_cols`]).
    from: u16,
    top: u16,
}

impl PreviewGrid {
    pub(super) fn origin(&self) -> (u16, u16) {
        (self.from, self.top)
    }

    /// The previewed terminal's screen changed: copy it again at the next
    /// [`sync`](Self::sync).
    pub(crate) fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// Copies the part of `src` (terminal `term`'s grid) that fits `fit`
    /// `(cols, rows)`, unless nothing changed since the last copy. Rows whose
    /// cells differ are marked dirty; a new size marks every row. A
    /// preview that `has_keyboard` follows the cursor's column
    /// ([`visible_cols`]); one without shows the columns from the left. With a `preedit`
    /// drawn in `src` the cursor is the input method's caret, followed
    /// whether or not the program shows its cursor (many full-screen
    /// programs hide it). A new terminal, source size or keyboard starts from
    /// column 0. A preedit appearing or going changes `src`, which the
    /// caller marks stale ([`mark_stale`](Self::mark_stale)).
    pub(crate) fn sync(
        &mut self,
        term: TerminalId,
        src: &GridView,
        fit: (u16, u16),
        has_keyboard: bool,
        preedit: bool,
    ) {
        let key = (term, fit, (src.cols(), src.rows()), has_keyboard);
        if !self.stale && self.copied == Some(key) {
            return;
        }
        if self
            .copied
            .is_none_or(|(t, _, size, f)| (t, size, f) != (term, key.2, has_keyboard))
        {
            self.from = 0;
        }
        self.stale = false;
        self.copied = Some(key);
        let cols = if src.is_consistent() {
            src.cols().min(fit.0)
        } else {
            0
        };
        let cursor_col = (src.cursor.visible || preedit).then_some(src.cursor.col);
        self.from = if has_keyboard {
            visible_cols(src.cols(), fit.0, cursor_col, self.from)
        } else {
            0
        };
        let from_col = usize::from(self.from);
        let range = visible_rows(src.rows(), fit.1, src.cursor.row);
        self.top = range.start;
        let rows = if cols == 0 {
            0
        } else {
            range.end - range.start
        };
        let g = &mut self.grid;
        if g.colors != src.colors {
            g.colors.clone_from(&src.colors);
        }
        if (g.cols(), g.rows()) != (cols, rows) || !g.is_consistent() {
            g.resize(cols, rows);
        }
        for (to, from) in (0..rows).zip(range.clone()) {
            // Compare through the reading accessor: only a row that differs is taken for
            // writing, so an unchanged row stays clean and is not rebuilt on every frame.
            let src_row = &src.row(from)[from_col..];
            // The crop may cut a run of flag letters, or show a row without the one above.
            g.set_flag_lead(to, src.flag_lead_at(from, self.from));
            // A crop that starts on the second half of a wide character shows a blank there.
            let lead = src_row.first().is_some_and(|c| c.wide_spacer);
            let same = |i: usize, d: &DecodedCell, s: &DecodedCell| {
                if i == 0 && lead {
                    is_blank_of(d, s)
                } else {
                    d == s
                }
            };
            if g.row(to)
                .iter()
                .zip(src_row)
                .enumerate()
                .all(|(i, (d, s))| same(i, d, s))
            {
                continue;
            }
            for (i, (d, s)) in g.row_mut(to).iter_mut().zip(src_row).enumerate() {
                if same(i, d, s) {
                    continue;
                }
                if i == 0 && lead {
                    d.text.clear();
                    d.style = blank_style(s.style);
                    d.wide_spacer = false;
                } else {
                    d.text.clone_from(&s.text);
                    d.style = s.style;
                    d.wide_spacer = s.wide_spacer;
                }
            }
        }
        let mut cursor = src.cursor;
        cursor.visible = cursor.visible
            && range.contains(&cursor.row)
            && (self.from..self.from + cols).contains(&cursor.col);
        cursor.col = cursor.col.saturating_sub(self.from);
        cursor.row = cursor.row.saturating_sub(range.start);
        g.cursor = cursor;
        g.selection = None;
    }
}

impl PreviewGrid {
    /// What the renderer draws, to mark it drawn as the renderer does and to
    /// hand to prepare.
    pub(in crate::overview) fn grid_mut(&mut self) -> &mut GridView {
        &mut self.grid
    }
}

/// Test-only access to what the renderer draws.
#[cfg(test)]
impl PreviewGrid {
    /// What the renderer draws.
    pub(in crate::overview) fn grid(&self) -> &GridView {
        &self.grid
    }
}
