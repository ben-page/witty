//! One virtualized unified diff for working files and commits. Index once per response.
//! Commit metadata, mode changes, binary markers and symlinks stay readable as plain text.

use crate::chrome::ChromeColors;
use egui::{Color32, RichText, ScrollArea, Ui};

const MAX_ROWS: usize = 50_000;
const MAX_LINE: usize = 4096;

pub(super) struct Patch {
    text: String,
    rows: Vec<Line>,
    cut: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Header,
    Hunk,
    Added,
    Removed,
}

struct Line {
    span: std::ops::Range<usize>,
    kind: Kind,
    left: Option<u64>,
    right: Option<u64>,
}

fn hunk(s: &str) -> Option<(u64, u64)> {
    let rest = s.strip_prefix("@@ -")?;
    let (from, rest) = rest.split_once(" +")?;
    let (to, _) = rest.split_once(" @@")?;
    let number = |part: &str| part.split(',').next()?.parse::<u64>().ok();
    Some((number(from)?, number(to)?))
}

fn indexes(text: &str) -> (Vec<Line>, bool) {
    let mut at = 0;
    let mut rows = Vec::new();
    let mut numbers = None;
    let mut cut = false;
    for raw in text.split_inclusive('\n') {
        if rows.len() == MAX_ROWS {
            cut = true;
            break;
        }
        let s = raw.trim_end_matches(['\n', '\r']);
        cut |= s.len() > MAX_LINE;
        let mut left = None;
        let mut right = None;
        let kind = if s.starts_with("diff --") || s.starts_with("commit ") {
            numbers = None;
            Kind::Header
        } else if s.starts_with("@@") {
            numbers = hunk(s);
            Kind::Hunk
        } else if let Some((old, new)) = &mut numbers {
            let first = s.as_bytes().first();
            if matches!(first, Some(b'-' | b' ')) {
                left = Some(*old);
                *old = old.saturating_add(1);
            }
            if matches!(first, Some(b'+' | b' ')) {
                right = Some(*new);
                *new = new.saturating_add(1);
            }
            match first {
                Some(b'+') => Kind::Added,
                Some(b'-') => Kind::Removed,
                _ => Kind::Text,
            }
        } else {
            Kind::Text
        };
        rows.push(Line {
            span: at..at + s.floor_char_boundary(MAX_LINE.min(s.len())),
            kind,
            left,
            right,
        });
        at += raw.len();
    }
    (rows, cut)
}

impl Patch {
    pub fn new(text: String, truncated: bool) -> Self {
        let (rows, cut) = indexes(&text);
        Self {
            text,
            rows,
            cut: cut || truncated,
        }
    }

    fn line(&self, row: &Line, c: &ChromeColors) -> (String, Color32) {
        let color = match row.kind {
            Kind::Added => c.status_text.done,
            Kind::Removed => c.error_text,
            Kind::Hunk => c.link_text,
            Kind::Header => c.strong,
            Kind::Text => c.text,
        };
        let text = self.text[row.span.clone()].replace('\t', "    ");
        let number = |n: Option<u64>| n.map_or_else(String::new, |v| v.to_string());
        let text = if row.left.is_some() || row.right.is_some() {
            format!("{:>5} {:>5}   {text}", number(row.left), number(row.right))
        } else if row.kind == Kind::Hunk {
            format!("              {text}")
        } else {
            text
        };
        (text, color)
    }

    pub fn draw(&self, ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, c: &ChromeColors) {
        if self.cut {
            ui.colored_label(
                c.warn_text,
                "Limited preview. Some lines or content were cut.",
            );
        }
        if self.rows.is_empty() {
            ui.label("No differences to display.");
            return;
        }
        let height = ui.text_style_height(&egui::TextStyle::Monospace).max(17.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::both()
            .id_salt(id)
            .auto_shrink([false, false])
            .show_rows(ui, height, self.rows.len(), |ui, range| {
                for row in &self.rows[range] {
                    let (text, ink) = self.line(row, c);
                    let fill = match row.kind {
                        Kind::Added | Kind::Removed => ink.gamma_multiply(0.09),
                        Kind::Hunk | Kind::Header => c.card_header,
                        Kind::Text => Color32::TRANSPARENT,
                    };
                    if fill != Color32::TRANSPARENT {
                        let mut strip = ui.clip_rect();
                        strip.set_top(ui.next_widget_position().y);
                        strip.set_height(height);
                        ui.painter().rect_filled(strip, 0.0, fill);
                    }
                    let label = egui::Label::new(RichText::new(text).monospace().color(ink))
                        .extend()
                        .selectable(true);
                    // A zero-width centred cell lets a long line push the next
                    // row's origin to the left. Keep every row on the same left edge.
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), height),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| ui.add(label),
                    );
                }
            });
    }

    pub fn copy(&self, ui: &Ui) {
        ui.ctx().copy_text(self.text.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hunks_have_line_numbers_and_removed_lines_do_not_advance_new_numbers() {
        let p = Patch::new(
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -6,2 +5,2 @@ f\n a\n---removed\n+++added\n"
                .into(),
            false,
        );
        assert_eq!(p.rows[1].kind, Kind::Text);
        assert_eq!((p.rows[4].left, p.rows[4].right), (Some(6), Some(5)));
        assert_eq!((p.rows[5].left, p.rows[5].right), (Some(7), None));
        assert_eq!((p.rows[6].left, p.rows[6].right), (None, Some(6)));
        assert_eq!(p.rows[6].kind, Kind::Added);
    }
}
