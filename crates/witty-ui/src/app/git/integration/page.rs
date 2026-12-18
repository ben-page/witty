//! Bound the text shaped by egui while preserving every byte outside the
//! displayed range. `tests` cover long non-ASCII lines and page edits.

use egui::{Button, ScrollArea, TextEdit, Ui};

const BYTES: usize = 8192;
const LINES: usize = 120;

#[derive(Default)]
pub(super) struct Page {
    start: usize,
    end: usize,
    line: usize,
    revision: u64,
    content: String,
}

impl Page {
    pub fn new(text: &str) -> Self {
        let mut page = Self::default();
        page.jump(text, 0);
        page
    }

    /// Reposition on an exact byte boundary after a manual change or a block selection.
    pub fn jump(&mut self, text: &str, offset: usize) {
        self.start = text.floor_char_boundary(offset.min(text.len()));
        let rest = &text[self.start..];
        let chunk = &rest[..rest.floor_char_boundary(BYTES.min(rest.len()))];
        let end = chunk
            .match_indices('\n')
            .nth(LINES - 1)
            .map_or(chunk.len(), |(i, _)| i + 1);
        self.end = self.start + end;
        self.line = text[..self.start].bytes().filter(|b| *b == b'\n').count() + 1;
        self.revision = self.revision.wrapping_add(1);
        self.content.clear();
        self.content.push_str(&text[self.start..self.end]);
    }

    /// Retain context on a short result. A longer result can span pages
    /// because of either the byte bound or the line count.
    pub fn reveal(&mut self, text: &str, offset: usize) {
        self.jump(text, 0);
        if self.end < text.len() && offset >= self.end {
            self.jump(text, offset);
            if self.start == text.len() {
                self.previous(text);
            }
        }
    }

    fn previous(&mut self, text: &str) {
        let before = &text[..self.start];
        let first = before.ceil_char_boundary(before.len().saturating_sub(BYTES));
        let offset = before[first..]
            .rmatch_indices('\n')
            .nth(LINES)
            .map_or(first, |(i, _)| first + i + 1);
        self.jump(text, offset);
    }

    fn nav(&mut self, ui: &mut Ui, text: &str) {
        if self.start == 0 && self.end == text.len() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.start > 0, Button::new("Back"))
                .clicked()
            {
                self.previous(text);
            }
            if ui
                .add_enabled(self.end < text.len(), Button::new("More"))
                .clicked()
            {
                self.jump(text, self.end);
            }
            ui.small(format!(
                "Line {} · {} of {} bytes",
                self.line,
                self.end,
                text.len()
            ));
        });
    }

    pub fn display(&mut self, ui: &mut Ui, text: &str) {
        self.nav(ui, text);
        ScrollArea::vertical()
            .id_salt(("source", self.revision))
            .max_height(150.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.monospace(&self.content);
            });
    }

    pub fn edit(&mut self, ui: &mut Ui, text: &mut String) -> bool {
        self.nav(ui, text);
        let changed = ScrollArea::both()
            .id_salt(("result", self.revision))
            .max_height(250.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut self.content)
                        .id_salt(("edit", self.revision))
                        .desired_width(ui.available_width())
                        .desired_rows(8)
                        .code_editor(),
                )
                .changed()
            })
            .inner;
        if changed {
            self.store(text);
        }
        changed
    }

    fn store(&mut self, text: &mut String) {
        text.replace_range(self.start..self.end, &self.content);
        self.end = self.start + self.content.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepting_a_block_keeps_it_visible_below_a_thousand_short_lines() {
        let before = "x\n".repeat(1500);
        let text = format!("{before}replacement\n{}", "y\n".repeat(1500));
        let mut page = Page::new(&text);
        assert!(!page.content.contains("replacement"));
        page.reveal(&text, before.len());
        assert_eq!(page.line, 1501);
        assert!(page.content.starts_with("replacement"));
        assert_eq!(page.content.lines().count(), LINES);
    }

    #[test]
    fn long_unicode_lines_and_edits_preserve_unseen_bytes() {
        let mut text = "好".repeat(BYTES);
        let mut page = Page::new(&text);
        assert!(page.end < text.len() && text.is_char_boundary(page.end));
        let start = page.end;
        page.jump(&text, start);
        let rest = text[page.end..].to_owned();
        page.content = "replacement\r\n".into();
        page.store(&mut text);
        assert_eq!(&text[start..], format!("replacement\r\n{rest}"));
        page.previous(&text);
        assert_eq!(page.start, 0);
    }
}
