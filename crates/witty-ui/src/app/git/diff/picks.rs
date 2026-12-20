//! Working-only check marks are separate from text selection. `gutter` paints the
//! checkboxes. Requests use the original patch row even when the viewer is split.

mod gutter;

use super::{
    super::write::{Context, Intent},
    Kind, Patch, Selection, Side, Viewer,
};
use egui::Ui;
use std::collections::BTreeSet;
use witty_core::git::stage::{Action as Operation, MAX_PICKS};
use witty_protocol::{
    GitQuery, WireVec,
    write::stage::{Action, Request, Selection as Choice},
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Review {
    id: u64,
    generation: u64,
    row: u32,
    digest: u64,
    action: Action,
    discard: bool,
}

impl Review {
    fn new(cx: &Context<'_>, p: &Patch) -> Option<Self> {
        let (row, staged) = match cx.selected.as_ref()? {
            GitQuery::File { row, staged } | GitQuery::Working { row, staged, .. } => {
                (*row, *staged)
            }
            _ => return None,
        };
        let file = cx.data.files.get(row as usize)?;
        let action = if staged {
            Action::Unstage
        } else {
            Action::Stage
        };
        if p.capped
            || p.truncated
            || p.combined
            || p.hunks.is_empty()
            || p.changed.is_empty()
            || !Operation::from(action).accepts(file.xy, file.conflict)
        {
            return None;
        }
        Some(Self {
            id: cx.patch?,
            generation: cx.generation,
            row,
            digest: p.digest,
            action,
            discard: !staged && Operation::Discard.accepts(file.xy, file.conflict),
        })
    }

    fn send(self, action: Action, selection: Choice) -> Intent {
        Intent::Stage(Request::Partial {
            action,
            review: self.id,
            selection,
        })
    }

    fn verb(self) -> &'static str {
        if self.action == Action::Unstage {
            "Unstage"
        } else {
            "Stage"
        }
    }
}

#[derive(Default)]
pub(super) struct Picks {
    review: Option<Review>,
    marks: BTreeSet<usize>,
    anchor: Option<(usize, Side)>,
    pending: Option<(Action, Choice)>,
    menu_open: bool,
    enabled: bool,
    over_limit: bool,
}

impl Patch {
    fn hunk(&self, row: usize) -> usize {
        self.hunks.partition_point(|h| *h <= row).saturating_sub(1)
    }

    fn changes_in(&self, start: usize, end: usize) -> &[usize] {
        let from = self.changed.partition_point(|i| *i < start);
        let to = self.changed.partition_point(|i| *i < end);
        &self.changed[from..to]
    }

    fn on_side<'a>(
        &'a self,
        rows: &'a [usize],
        side: Side,
        split: bool,
    ) -> impl Iterator<Item = usize> + Clone + 'a {
        rows.iter()
            .copied()
            .filter(move |&i| self.side(i, split) == side)
    }

    fn hunk_changes(&self, row: usize) -> &[usize] {
        let n = self.hunk(row);
        let end = self.hunks.get(n + 1).copied().unwrap_or(self.rows.len());
        self.changes_in(self.hunks[n], end)
    }
}

impl Selection {
    fn changes(self, p: &Patch, split: bool) -> impl Iterator<Item = usize> + Clone + '_ {
        let rows = p.changes_in(self.anchor.min(self.row), self.anchor.max(self.row) + 1);
        p.on_side(rows, self.side, split)
    }
}

impl Picks {
    /// The parent opts in once per frame. Drawing a historical patch cannot inherit
    /// an activated gutter, even if a commit and a working diff have identical text.
    pub(super) fn begin(&mut self) {
        if !self.enabled {
            *self = Self::default();
        }
        self.enabled = false;
        self.menu_open = false;
    }

    pub(super) fn toggle(&mut self, p: &Patch, at: usize, side: Side, extend: bool) {
        if self.review.is_none() {
            return;
        }
        let anchor = self
            .anchor
            .filter(|(_, lane)| extend && side == *lane)
            .map_or(at, |(i, _)| i);
        let rows = if p.rows[at].kind == Kind::Hunk {
            p.hunk_changes(at)
        } else {
            p.changes_in(at.min(anchor), at.max(anchor) + 1)
        };
        // A full-width hunk checkbox covers both sides even in Split.
        self.toggle_range(p.on_side(rows, side, side != Side::Wide));
        self.anchor = Some((at, side));
    }

    fn toggle_range(&mut self, rows: impl Iterator<Item = usize> + Clone) {
        let missing = rows.clone().filter(|i| !self.marks.contains(i)).count();
        self.over_limit = self.marks.len() + missing > MAX_PICKS;
        if self.over_limit {
            return;
        }
        for i in rows {
            if missing == 0 {
                self.marks.remove(&i);
            } else {
                self.marks.insert(i);
            }
        }
    }

    pub(super) fn space(&mut self, ui: &Ui, p: &Patch, selection: Selection, split: bool) {
        if self.review.is_none()
            || !ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space))
        {
            return;
        }
        if selection.anchor == selection.row {
            self.toggle(
                p,
                selection.row,
                selection.side,
                ui.input(|i| i.modifiers.shift),
            );
        } else {
            self.toggle_range(selection.changes(p, split));
        }
    }

    fn lines(rows: impl Iterator<Item = usize>) -> Option<Choice> {
        let indices = rows
            .map(|r| u32::try_from(r).ok())
            .collect::<Option<Vec<_>>>()?;
        Some(Choice::Lines(WireVec::try_new(indices).ok()?))
    }

    pub(super) fn menu(&mut self, ui: &mut Ui, p: &Patch, s: Selection, split: bool) {
        let Some(review) = self.review else {
            return;
        };
        self.menu_open = true;
        let changes = s.changes(p, split);
        if changes.clone().next().is_some() {
            let multiple = s.anchor != s.row;
            let unit = if multiple { "selected lines" } else { "line" };
            if ui.button(format!("{} {unit}", review.verb())).clicked() {
                if let Some(choice) = Self::lines(changes.clone()) {
                    self.pending = Some((review.action, choice));
                } else {
                    self.over_limit = true;
                }
                ui.close();
                ui.ctx().request_repaint();
            }
            let title = if multiple {
                "Check changed lines in selection"
            } else if self.marks.contains(&s.row) {
                "Uncheck line"
            } else {
                "Check line"
            };
            if ui.button(title).clicked() {
                if multiple {
                    self.toggle_range(changes);
                } else {
                    self.toggle(p, s.row, s.side, false);
                }
                ui.close();
            }
            ui.separator();
        }
        let row = &p.rows[s.row];
        if row.target.is_none() && row.kind != Kind::Hunk {
            return;
        }
        let Ok(hunk) = u32::try_from(p.hunks[p.hunk(s.row)]) else {
            return;
        };
        let action = if ui.button(format!("{} this hunk", review.verb())).clicked() {
            Some(review.action)
        } else if review.discard && ui.button("Discard this hunk…").clicked() {
            Some(Action::Discard)
        } else {
            None
        };
        if let Some(action) = action {
            self.pending = Some((action, Choice::Hunk(hunk)));
            ui.close();
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn overlay(
        &mut self,
        ui: &mut Ui,
        p: &Patch,
        index: usize,
        y: impl Fn(usize) -> f32,
        view: egui::Rect,
        c: &crate::chrome::ChromeColors,
    ) {
        let Some(review) = self.review else { return };
        let slot = p.hunk(index);
        let first = p.hunks[slot];
        if index < first || self.menu_open {
            return;
        }
        let end = p.hunks.get(slot + 1).copied().unwrap_or(p.rows.len());
        let rect = egui::Rect::from_x_y_ranges(view.x_range(), y(first)..=y(end));
        if !rect.intersects(view) {
            return;
        }
        ui.painter().rect_stroke(
            rect,
            2.,
            egui::Stroke::new(1., c.accent),
            egui::StrokeKind::Inside,
        );
        if view.width() < 300. || rect.top() < view.top() - 1. {
            return;
        }
        let Ok(hunk) = u32::try_from(first) else {
            return;
        };
        let mut bar = rect.shrink(1.);
        bar.set_height(18.);
        let mut controls = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("hunk", first))
                .max_rect(bar)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        controls.spacing_mut().button_padding = egui::vec2(6., 1.);
        controls.spacing_mut().item_spacing.x = 3.;
        controls.spacing_mut().interact_size.y = 16.;
        for (label, action) in [
            ("Discard…", Action::Discard),
            (review.verb(), review.action),
        ] {
            if action == Action::Discard && !review.discard {
                continue;
            }
            if controls
                .add(egui::Button::new(egui::RichText::new(label).size(12.)).fill(c.button))
                .clicked()
            {
                self.pending = Some((action, Choice::Hunk(hunk)));
                ui.ctx().request_repaint();
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, p: &Patch, cx: &Context<'_>, at: usize) -> Option<Intent> {
        let review = self.review?;
        if let Some((action, choice)) = self.pending.take() {
            return Some(review.send(action, choice));
        }
        let count = self.marks.len();
        let hunk = p.hunk(at);
        let unit = match count {
            0 => "hunk".into(),
            1 => "1 line".into(),
            n => format!("{n} lines"),
        };
        let mut clicked = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if count == 0 {
                ui.colored_label(cx.c.dim, format!("Hunk {} / {}", hunk + 1, p.hunks.len()));
            }
            if ui.button(format!("{} {unit}", review.verb())).clicked() {
                clicked = Some(review.action);
            }
            if review.discard && ui.button(format!("Discard {unit}…")).clicked() {
                clicked = Some(Action::Discard);
            }
            if count > 0 && ui.button("Clear").clicked() {
                self.marks.clear();
                self.over_limit = false;
                self.anchor = None;
            }
            if count == 0 && ui.available_size_before_wrap().x > 190.0 {
                ui.colored_label(cx.c.dim, "Check lines or press Space");
            }
        });
        if self.over_limit {
            ui.colored_label(
                cx.c.warn_text,
                "Select at most 65,536 changed lines at once.",
            );
        }
        let action = clicked?;
        let choice = if count == 0 {
            Choice::Hunk(u32::try_from(p.hunks[hunk]).ok()?)
        } else {
            Self::lines(self.marks.iter().copied())?
        };
        Some(review.send(action, choice))
    }
}

impl Viewer {
    pub(in crate::app::git) fn picking(&self) -> bool {
        !self.picks.marks.is_empty() || self.picks.menu_open || self.picks.pending.is_some()
    }

    pub(in crate::app::git) fn staging(
        &mut self,
        ui: &mut Ui,
        p: &Patch,
        cx: &Context<'_>,
    ) -> Option<Intent> {
        let review = Review::new(cx, p);
        if self.picks.review != review {
            self.picks = Picks {
                review,
                ..Picks::default()
            };
        }
        self.picks.enabled = review.is_some();
        let at = self
            .selected
            .filter(|_| self.digest == Some(p.digest))
            .map_or(self.top, |s| s.row);
        self.picks.toolbar(ui, p, cx, at)
    }
}
