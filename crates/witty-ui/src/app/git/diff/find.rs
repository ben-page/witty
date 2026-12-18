//! Incremental literal search. Scan a bounded slice only when the query or patch
//! changes, carrying enough overlap to find a match that straddles the next slice.

use crate::chrome::{self, ChromeColors};
use egui::{Button, Key, TextEdit, Ui};
use std::ops::Range;

pub(super) const BATCH: usize = 128 * 1024;
const LIMIT: usize = 65_536;

#[derive(Default)]
pub(super) struct Find {
    pub shown: bool,
    pub query: String,
    pub hits: Vec<usize>,
    pub scanned: usize,
    pub revision: u64,
    current: usize,
    capped: bool,
}

impl Find {
    pub(super) fn restart(&mut self) {
        self.hits.clear();
        self.revision = self.revision.wrapping_add(1);
        self.current = 0;
        self.scanned = 0;
        self.capped = false;
    }

    pub(super) fn scan(&mut self, text: &str) {
        if self.query.is_empty() || self.scanned >= text.len() {
            return;
        }
        let start = self.scanned;
        self.revision = self.revision.wrapping_add(1);
        let end = text.ceil_char_boundary((start + BATCH).min(text.len()));
        let overlap = text.ceil_char_boundary((end + self.query.len() - 1).min(text.len()));
        self.scanned = end;
        for (offset, _) in text[start..overlap].match_indices(&self.query) {
            let at = start + offset;
            if at >= end {
                break;
            }
            if self.hits.len() == LIMIT {
                self.capped = true;
                self.scanned = text.len();
                break;
            }
            self.hits.push(at);
            self.scanned = self.scanned.max(at + self.query.len());
        }
    }

    pub(super) fn active(&self) -> Option<Range<usize>> {
        let at = *self.hits.get(self.current)?;
        self.shown.then_some(at..at + self.query.len())
    }

    fn step(&mut self, ui: &mut Ui, prev: bool, enter: bool) -> bool {
        let n = self.hits.len();
        let button = ui.add_enabled(n > 0, Button::new(if prev { "Prev" } else { "Next" }));
        if n > 0 && (button.clicked() || enter) {
            self.current = (self.current + if prev { n - 1 } else { 1 }) % n;
            return true;
        }
        false
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        text: &str,
        focus: bool,
        c: &ChromeColors,
    ) -> Option<usize> {
        let mut jump = false;
        ui.horizontal_wrapped(|ui| {
            let field = TextEdit::singleline(&mut self.query)
                .desired_width((ui.available_width() - 212.0).clamp(76.0, 340.0))
                .char_limit(256)
                .hint_text("Find exact text");
            let edit = chrome::text_field(ui, c, field);
            if focus {
                edit.request_focus();
            }
            if edit.changed() {
                self.query.retain(|c| c != '\n' && c != '\r');
                self.restart();
            }
            let first = self.hits.is_empty();
            self.scan(text);
            let more = !self.query.is_empty() && self.scanned < text.len();
            if more {
                ui.ctx().request_repaint();
            }
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let shift = ui.input(|i| i.modifiers.shift);
            if enter {
                edit.request_focus();
            }
            jump = (first && !self.hits.is_empty()) || focus;
            jump |= self.step(ui, true, enter && shift);
            jump |= self.step(ui, false, enter && !shift);
            if !self.query.is_empty() {
                let count = self.hits.len();
                let position = if count == 0 { 0 } else { self.current + 1 };
                let suffix = if self.capped {
                    "+"
                } else if more {
                    "…"
                } else {
                    ""
                };
                ui.label(format!("{position} / {count}{suffix}"));
            }
            if ui.button("Close").clicked()
                || (edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)))
            {
                self.shown = false;
            }
        });
        if self.capped {
            ui.colored_label(
                c.warn_text,
                "First 65,536 matches shown. Refine the search for more.",
            );
        }
        jump.then(|| self.active().map(|r| r.start)).flatten()
    }
}
