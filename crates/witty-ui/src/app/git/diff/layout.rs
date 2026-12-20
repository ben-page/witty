//! Compose one visible line from the gutter, source tokens, changed spans and find results.
//! All offsets are into the prepared patch until the final whitespace substitution.

use super::{Find, Kind, Line, Patch, Side, syntax::Ink};
use crate::chrome::{ChromeColors, MIN_CONTRAST, contrast32};
use egui::{
    Color32, FontId, Stroke,
    text::{LayoutJob, TextFormat},
};
use std::ops::Range;

pub(super) fn marker(kind: Kind, c: &ChromeColors) -> Color32 {
    match kind {
        Kind::Added => c.status_text.done,
        Kind::Removed => c.status_text.failed,
        Kind::Hunk => c.link_text,
        Kind::Header => c.strong,
        Kind::Note | Kind::Combined => c.warn_text,
        Kind::Text => c.dim,
    }
}

/// Keep the change direction visible under syntax colors, hover and selection.
pub(super) fn tint(kind: Kind, c: &ChromeColors, strength: f32) -> Color32 {
    let hue = match kind {
        Kind::Added => Color32::from_rgb(6, 161, 90),
        Kind::Removed => Color32::from_rgb(208, 24, 48),
        _ => return c.field,
    };
    // A colored field (especially Solarized's teal) can cancel the opposite tint.
    let neutral = Color32::BLACK.lerp_to_gamma(Color32::WHITE, c.field.intensity());
    neutral.lerp_to_gamma(hue, strength)
}

fn readable(ink: Color32, fill: Color32, c: &ChromeColors) -> Color32 {
    if contrast32(ink, fill) >= MIN_CONTRAST {
        ink
    } else if contrast32(c.strong, fill) >= MIN_CONTRAST {
        c.strong
    } else if contrast32(Color32::BLACK, fill) >= MIN_CONTRAST {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(super) struct Gutter {
    digits: usize,
    gap: &'static str,
}

impl Gutter {
    pub(super) fn new(digits: usize, compact: bool) -> Self {
        if compact {
            Self {
                digits: digits.max(2),
                gap: " ",
            }
        } else {
            Self {
                digits: digits.max(5),
                gap: "   ",
            }
        }
    }

    pub(super) fn columns(self, side: Side) -> usize {
        self.digits
            + self.gap.len()
            + if side == Side::Wide {
                self.digits + 1
            } else {
                0
            }
    }

    fn text(self, row: &Line, side: Side) -> String {
        if row.kind == Kind::Hunk {
            return " ".repeat(self.columns(side));
        }
        if row.target.is_none() {
            return String::new();
        }
        let Self { digits, gap } = self;
        let number = |n: Option<u32>| n.map_or_else(String::new, |v| v.to_string());
        match side {
            Side::Wide => format!(
                "{:>digits$} {:>digits$}{gap}",
                number(row.left),
                number(row.right)
            ),
            Side::Old => format!("{:>digits$}{gap}", number(row.left)),
            Side::New => format!("{:>digits$}{gap}", number(row.right)),
        }
    }
}

fn covers(span: &Range<usize>, at: usize, end: &mut usize) -> bool {
    if at >= span.end {
        return false;
    }
    let inside = span.start <= at;
    *end = (*end).min(if inside { span.end } else { span.start });
    inside
}

pub(super) struct Cell<'a> {
    pub patch: &'a Patch,
    pub gutter: Gutter,
    pub row: &'a Line,
    pub side: Side,
    pub fill: Color32,
    pub c: &'a ChromeColors,
    pub font: &'a FontId,
    pub find: &'a Find,
    pub whitespace: bool,
}

impl Cell<'_> {
    fn format(&self, ink: Color32) -> TextFormat {
        TextFormat {
            font_id: self.font.clone(),
            color: readable(ink, self.fill, self.c),
            expand_bg: 0.0,
            ..TextFormat::default()
        }
    }

    fn ink(&self, at: usize, end: &mut usize) -> Color32 {
        let row = self.row;
        let c = self.c;
        if matches!(row.kind, Kind::Header | Kind::Hunk | Kind::Note)
            || covers(&(row.span.start..row.body().start), at, end)
        {
            return marker(row.kind, c);
        }
        let tokens = &self.patch.tokens;
        if let Some(token) = tokens.get(tokens.partition_point(|t| t.span.end <= at))
            && covers(&token.span, at, end)
        {
            match token.ink {
                Ink::Keyword => c.link_text,
                Ink::Number => c.warn_text,
                Ink::Literal => c.status_text.done,
                Ink::Comment => c.dim,
            }
        } else {
            c.text
        }
    }

    fn section(&self, at: usize, end: &mut usize) -> TextFormat {
        let c = self.c;
        let mut format = self.format(self.ink(at, end));
        let changes = &self.patch.changes;
        if let Some(span) = changes.get(changes.partition_point(|r| r.end <= at))
            && covers(span, at, end)
        {
            format.background = tint(self.row.kind, c, 0.42);
            format.color = readable(marker(self.row.kind, c), format.background, c);
            format.underline = Stroke::new(1.0, format.color);
        }
        if self.find.shown {
            let len = self.find.query.len();
            let hits = &self.find.hits;
            if let Some(&start) = hits.get(hits.partition_point(|b| b + len <= at))
                && covers(&(start..start + len), at, end)
            {
                if self.find.active().is_some_and(|hit| hit.start == start) {
                    format.background = c.highlight;
                    format.color = c.highlight_text;
                } else {
                    format.background = c.hint_lit;
                    format.color = c.strong;
                }
                format.underline = Stroke::new(1.0, format.color);
            }
        }
        format
    }

    pub(super) fn job(&self, span: Range<usize>) -> LayoutJob {
        let mut job = LayoutJob {
            keep_trailing_whitespace: true,
            ..LayoutJob::default()
        };
        if span.start == self.row.span.start {
            let gutter = self.gutter.text(self.row, self.side);
            if !gutter.is_empty() {
                job.append(&gutter, 0.0, self.format(marker(self.row.kind, self.c)));
            }
        }
        let mut at = span.start;
        while at < span.end {
            let mut end = span.end;
            let format = self.section(at, &mut end);
            let part = &self.patch.text[at..end];
            if self.whitespace && self.row.target.is_some() && at >= self.row.body().start {
                job.append(&part.replace(' ', "·").replace('\t', "→"), 0.0, format);
            } else if part.contains('\t') {
                job.append(&part.replace('\t', " "), 0.0, format);
            } else {
                job.append(part, 0.0, format);
            }
            at = end;
        }
        job
    }
}
