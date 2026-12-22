//! Scan one visible row and enough adjacent text to recognize wrapped targets.
//! Return positions only. Opening always needs a fresh link query and origin checks.

use witty_core::{Hint, quick_select};
use witty_protocol::{Pos, PosRange};
use witty_vt::{CellKind, LinkId, Point};

use super::{DETECT_BYTES, DETECT_ROWS, TermState, to_wire};

/// A span of visible text to label for keyboard selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickMatch {
    /// Inclusive cell positions, including any trailing wide spacer.
    pub range: PosRange,
    /// Whether this span can be submitted to the normal link resolver.
    pub link: bool,
}

struct Glyph {
    byte: usize,
    start: Pos,
    end: Pos,
    id: Option<LinkId>,
}

#[derive(Default)]
struct Window {
    text: String,
    glyphs: Vec<Glyph>,
    cut_start: bool,
    cut_end: bool,
}

impl TermState {
    /// First cell of the current viewport, for dropping a stale request.
    #[must_use]
    pub fn viewport_start(&self) -> Option<Pos> {
        self.term
            .position_at(Point {
                row: -i64::from(self.viewport_offset()),
                col: 0,
            })
            .map(to_wire)
    }

    /// At most `cap` matches starting on this zero-based viewport row, in display order.
    /// Excludes clipped tokens. Uses the hover query's byte and row limits. The caller
    /// can release the terminal lock between rows and must drop results on a redraw.
    #[must_use]
    pub fn quick_select_row(&self, row: u16, cap: usize) -> Vec<QuickMatch> {
        self.quick_select_with(row, cap, None)
    }

    /// As [`Self::quick_select_row`], including optional copy-only patterns.
    /// Precompile the patterns before locking the terminal.
    #[must_use]
    pub fn quick_select_with(
        &self,
        row: u16,
        cap: usize,
        patterns: Option<&mut witty_core::QuickPatterns>,
    ) -> Vec<QuickMatch> {
        if cap == 0 || row >= self.term.size().rows() {
            return Vec::new();
        }
        let mut window = Window::default();
        let first = row
            .checked_sub(1)
            .filter(|&r| self.term.viewport_row(r).is_some_and(witty_vt::Row::wraps))
            .unwrap_or(row);
        let mut indices = 0..0;
        for r in (first..self.term.size().rows()).take(DETECT_ROWS) {
            let start = window.glyphs.len();
            let more = window.append(self, r);
            if r == row {
                indices = start..window.glyphs.len();
            }
            if !more {
                break;
            }
        }
        let mut found = window.matches(indices.clone(), cap);
        if let Some(patterns) = patterns
            && found.len() < cap
        {
            window.add_patterns(indices, cap, patterns, &mut found);
        }
        found
    }
}

impl Window {
    fn append(&mut self, state: &TermState, r: u16) -> bool {
        let term = &state.term;
        let Some(row) = term.viewport_row(r) else {
            return false;
        };
        let point = Point {
            row: i64::from(r) - i64::from(state.viewport_offset()),
            col: 0,
        };
        let Some(mut pos) = term.position_at(point).map(to_wire) else {
            return false;
        };
        if self.glyphs.is_empty() {
            self.cut_start = pos.offset > 0;
        }
        self.cut_end = true;
        for (col, cell) in row.cells().iter().enumerate() {
            if matches!(cell.kind(), CellKind::Spacer | CellKind::LeadingSpacer) {
                continue;
            }
            let marks = row.zero_width(col);
            if self.text.len() + cell.ch().len_utf8() + marks.len() > DETECT_BYTES {
                return false;
            }
            let start = pos;
            pos.offset += u32::from(cell.kind() == CellKind::Wide);
            self.glyphs.push(Glyph {
                byte: self.text.len(),
                start,
                end: pos,
                id: term.styles().get(cell.style()).link,
            });
            self.text.push(cell.ch());
            self.text.push_str(marks);
            pos.offset += 1;
        }
        self.cut_end = row.wraps();
        self.cut_end
    }

    // Give built-in tokens and explicit links priority even where a
    // wrapped target begins on a row next to the one we are labelling.
    fn add_patterns(
        &self,
        indices: std::ops::Range<usize>,
        cap: usize,
        patterns: &mut witty_core::QuickPatterns,
        found: &mut Vec<QuickMatch>,
    ) {
        let mut plain = quick_select(&self.text).peekable();
        for range in patterns.ranges(&self.text) {
            let i = self.glyphs.partition_point(|g| g.byte < range.start);
            if i >= indices.end || found.len() == cap {
                break;
            }
            if i < indices.start
                || self.glyphs[i].byte != range.start
                || (self.cut_start && range.start == 0)
                || (self.cut_end && range.end == self.text.len())
            {
                continue;
            }
            while plain.next_if(|h| parts(h).0.end <= range.start).is_some() {}
            if plain.peek().is_some_and(|h| parts(h).0.start < range.end) {
                continue;
            }
            let end = self.glyphs.partition_point(|g| g.byte < range.end);
            if self.glyphs.get(end).is_some_and(|g| g.byte != range.end)
                || self.glyphs[i..end].iter().any(|g| g.id.is_some())
            {
                continue;
            }
            found.push(QuickMatch {
                range: PosRange::new(self.glyphs[i].start, self.glyphs[end - 1].end),
                link: false,
            });
        }
        found.sort_unstable_by_key(|m| m.range.start);
    }

    fn matches(&self, indices: std::ops::Range<usize>, cap: usize) -> Vec<QuickMatch> {
        let mut found = Vec::new();
        // The hidden prefix may be a URL or sandbox alias. A bracket in its
        // visible suffix cannot safely establish a fresh path boundary.
        let safe_start = if self.cut_start {
            self.text
                .find(char::is_whitespace)
                .unwrap_or(self.text.len())
        } else {
            0
        };
        let mut plain = quick_select(&self.text).peekable();
        for i in indices {
            let g = &self.glyphs[i];
            if let Some(id) = g.id {
                if (i == 0 && self.cut_start) || (i > 0 && self.glyphs[i - 1].id == Some(id)) {
                    continue;
                }
                let len = self.glyphs[i..]
                    .iter()
                    .take_while(|c| c.id == Some(id))
                    .count();
                if i + len == self.glyphs.len() && self.cut_end {
                    continue;
                }
                found.push(QuickMatch {
                    range: PosRange::new(g.start, self.glyphs[i + len - 1].end),
                    link: true,
                });
            } else {
                while let Some(hint) = plain.next_if(|h| parts(h).0.start <= g.byte) {
                    let (range, token) = parts(&hint);
                    if range.start != g.byte
                        || token.start < safe_start
                        || (self.cut_end && token.end == self.text.len())
                    {
                        continue;
                    }
                    let last = self.glyphs.partition_point(|c| c.byte < range.end);
                    if self.glyphs[i..last].iter().any(|c| c.id.is_some()) {
                        continue;
                    }
                    found.push(QuickMatch {
                        range: PosRange::new(g.start, self.glyphs[last - 1].end),
                        link: matches!(hint, Hint::Link(_)),
                    });
                }
            }
            if found.len() == cap {
                break;
            }
        }
        found
    }
}

fn parts(hint: &Hint) -> (&std::ops::Range<usize>, &std::ops::Range<usize>) {
    match hint {
        Hint::Link(d) => (&d.range, &d.token),
        Hint::Copy { range, token } => (range, token),
    }
}
