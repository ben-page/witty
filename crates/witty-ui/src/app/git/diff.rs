//! One preview for all Git comparisons. On the worker, `index` reads hunk ranges,
//! `align` pairs edits and `syntax` marks source tokens. The window keeps one `Viewer`
//! per tab. It drives `find`, `selection`, `layout` and `render` using those indexes. The `tests`
//! cover indexing, `window` checks painted content `controls` exercises input and `picking` covers the `picks` gutter.

use std::ops::Range;

use crate::chrome::{self, ChromeColors, segmented::segmented};
use crate::hover::Hover as _;
use egui::{Button, Ui};
use witty_core::git::DiffOptions;

mod align;
mod find;
mod index;
mod layout;
mod picks;
mod render;
mod selection;
mod syntax;

#[cfg(test)]
mod controls;
#[cfg(test)]
mod picking;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod window;

use find::Find;

const MAX_ROWS: usize = 100_000;

/// A preview's received text, presentation copy and shared indexes for both layouts.
#[derive(Default)]
pub(super) struct Patch {
    original: String,
    text: String,
    rows: Vec<Line>,
    split: Vec<Pair>,
    before: Vec<usize>,
    after: Vec<usize>,
    hunks: Vec<usize>,
    changed: Vec<usize>,
    changes: Vec<Range<usize>>,
    tokens: Vec<syntax::Token>,
    columns: Vec<(usize, usize)>,
    width: usize,
    digits: usize,
    truncated: bool,
    capped: bool,
    combined: bool,
    digest: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Text,
    Header,
    Hunk,
    Added,
    Removed,
    Note,
    Combined,
}

#[derive(Default)]
struct Line {
    raw: Range<usize>,
    span: Range<usize>,
    kind: Kind,
    left: Option<u32>,
    right: Option<u32>,
    target: Option<u32>,
    prefix: usize,
    split: usize,
}

impl Line {
    fn body(&self) -> Range<usize> {
        self.span.start + self.prefix..self.span.end
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pair {
    Wide(usize),
    Sides(Option<usize>, Option<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Side {
    Wide,
    Old,
    New,
}

#[derive(Clone, Copy)]
struct Selection {
    side: Side,
    anchor: usize,
    row: usize,
    target: Option<u32>,
}

impl Patch {
    /// Presentation only. Selection and commands always use the snapshot's object IDs.
    pub(super) fn commit_header(&self) -> Option<&str> {
        if self.truncated || self.capped || !self.original.starts_with("commit ") {
            return None;
        }
        let text = &self.original[..self.original.floor_char_boundary(65536)];
        let end = text.find("\ndiff --git ").unwrap_or(self.original.len());
        text.get(..end)
    }

    /// Copy the received preview verbatim, including original line endings.
    pub(super) fn copy(&self, ui: &Ui) {
        ui.ctx().copy_text(self.original.clone());
    }

    fn visible(&self, row: usize, split: bool) -> Pair {
        if split {
            self.split[row]
        } else {
            Pair::Wide(row)
        }
    }

    fn side(&self, i: usize, split: bool) -> Side {
        if split && let Pair::Sides(_, right) = self.split[self.rows[i].split] {
            if right == Some(i) {
                Side::New
            } else {
                Side::Old
            }
        } else {
            Side::Wide
        }
    }
}

enum Reveal {
    Center(usize),
    Top(usize),
}

/// Diff presentation, selection and server read preferences for one Git tab.
#[derive(Default)]
pub(super) struct Viewer {
    options: DiffOptions,
    split: bool,
    whitespace: bool,
    find: Find,
    picks: picks::Picks,
    selected: Option<Selection>,
    top: usize,
    reveal: Option<Reveal>,
    cache: render::Cache,
    digest: Option<u64>,
}

impl Viewer {
    /// Options for the next server read.
    pub(super) fn options(&self) -> DiffOptions {
        self.options
    }

    /// Selected result line, or a nearby surviving line for a deletion.
    pub(super) fn line(&self) -> Option<u32> {
        self.selected.and_then(|s| s.target)
    }

    /// An explicit byte budget increase applies only to the current selection.
    pub(super) fn reset_target(&mut self) {
        self.options.expanded = false;
        self.picks = picks::Picks::default();
        self.selected = None;
        self.top = 0;
        self.reveal = None;
        self.find = Find::default();
        self.digest = None;
        self.cache = render::Cache::default();
    }

    fn select(&mut self, p: &Patch, i: usize, side: Side, extend: bool) {
        let anchor = self
            .selected
            .filter(|s| extend && s.side == side)
            .map_or(i, |s| s.anchor);
        self.selected = Some(Selection {
            side,
            anchor,
            row: i,
            target: p.rows[i].target,
        });
    }

    fn show_byte(&mut self, p: &Patch, at: usize) {
        let i = p.rows.partition_point(|row| row.span.end < at);
        if i < p.rows.len() {
            self.select(p, i, p.side(i, self.split), false);
            self.reveal = Some(Reveal::Center(at));
        }
    }

    fn jump(&mut self, ui: &mut Ui, p: &Patch, menu: bool) {
        let n = p.hunks.len();
        if n == 0 {
            return;
        }
        for (prev, label) in [(true, "Prev hunk"), (false, "Next hunk")] {
            if ui.button(label).clicked() {
                let from = self.selected.map_or(self.top, |s| s.row);
                let index = if prev {
                    (p.hunks.partition_point(|i| *i < from) + n - 1) % n
                } else {
                    p.hunks.partition_point(|i| *i <= from) % n
                };
                self.show_byte(p, p.rows[p.hunks[index]].span.start);
                if menu {
                    ui.close();
                }
            }
        }
    }

    fn menu(&mut self, ui: &mut Ui, p: &Patch, compact: bool, c: &ChromeColors) {
        chrome::check_box_style_to(ui.style_mut(), c);
        if ui
            .checkbox(&mut self.options.ignore_space, "Ignore whitespace")
            .changed()
            || ui
                .checkbox(&mut self.whitespace, "Show spaces and tabs")
                .changed()
        {
            ui.close();
        }
        ui.separator();
        ui.strong("Context");
        for size in [0, 3, 6, 12, 24, 60, u16::MAX] {
            let label = if size == u16::MAX {
                "65,535 lines".into()
            } else {
                format!("{size} lines")
            };
            if ui
                .selectable_value(&mut self.options.context, size, label)
                .clicked()
            {
                ui.close();
            }
        }
        if compact && !p.hunks.is_empty() {
            ui.separator();
            self.jump(ui, p, true);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, p: &Patch, c: &ChromeColors) {
        let compact = ui.available_width() < 440.0;
        let mut focus = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.spacing_mut().button_padding = egui::vec2(6.0, 3.0);
            let modes = segmented(
                ui,
                &["Unified", "Split"],
                Some(usize::from(self.split)),
                None,
                c,
            );
            if let Some(index) = modes.picked
                && self.split != (index == 1)
            {
                self.split = index == 1;
                if let Some(s) = self.selected {
                    self.select(p, s.row, p.side(s.row, self.split), false);
                }
                if self.top > 0 {
                    self.reveal = Some(Reveal::Top(self.top));
                }
            }
            if ui.selectable_label(self.find.shown, "Find").clicked() {
                self.find.shown = !self.find.shown;
                focus = self.find.shown;
            }
            ui.menu_button("Options", |ui| self.menu(ui, p, compact, c));
            if !compact {
                self.jump(ui, p, false);
            }
            if self.options.ignore_space {
                ui.colored_label(c.warn_text, "Ignoring whitespace");
            }
            if self.options.context != 3 {
                ui.colored_label(c.dim, format!("{} context lines", self.options.context));
            }
        });
        if self.find.shown
            && let Some(at) = self.find.show(ui, &p.text, focus, c)
        {
            self.show_byte(p, at);
        }
    }

    fn notices(&mut self, ui: &mut Ui, p: &Patch, c: &ChromeColors) {
        if p.truncated {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(c.warn_text, "Partial preview. Git output was cut.");
                if !self.options.expanded
                    && ui
                        .add(Button::new("Show more"))
                        .hover_text("Request a larger preview for this selection")
                        .clicked()
                {
                    self.options.expanded = true;
                }
            });
        }
        if p.capped {
            ui.colored_label(
                c.warn_text,
                "First 100,000 rows shown. Copy includes all received text.",
            );
        }
        if p.combined {
            ui.colored_label(
                c.dim,
                "Combined conflict diff · one sign per parent, result line numbers",
            );
        }
    }

    /// Returns true only when a setting requires a fresh Git read.
    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        patch: &Patch,
        id: impl std::hash::Hash + std::fmt::Debug,
        c: &ChromeColors,
    ) -> bool {
        self.picks.begin();
        if self.digest != Some(patch.digest) {
            self.digest = Some(patch.digest);
            self.selected = None;
            self.top = 0;
            self.reveal = None;
            self.find.restart();
            self.cache = render::Cache::default();
        }
        let before = self.options;
        ui.push_id(id, |ui| {
            // The Git panel overrides ordinary text. Let the selected segment and
            // search field use the palette's foreground for their own fill.
            ui.visuals_mut().override_text_color = None;
            ui.visuals_mut().selection.bg_fill = c.highlight;
            ui.visuals_mut().selection.stroke.color = c.highlight_text;
            self.toolbar(ui, patch, c);
            self.notices(ui, patch, c);
            if patch.rows.is_empty() {
                ui.label("No differences to display.");
            } else {
                self.rows(ui, patch, c);
            }
        });
        before != self.options
    }
}
