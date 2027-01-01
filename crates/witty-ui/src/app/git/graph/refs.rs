//! A searchable list of frozen tips. Pins stay with the tab over snapshot refreshes.

use super::{ChromeColors, Input, history};
use crate::chrome;
use crate::hover::Hover as _;
use egui::{Button, Popup, PopupCloseBehavior, ScrollArea, TextEdit, Ui, vec2};
use witty_protocol::{GitRefKind, GitReference};

const MAX_PINS: usize = 16;

#[derive(Clone, Default)]
pub(in crate::app::git) struct Picker {
    pins: Vec<GitReference>,
    query: String,
    rows: Option<Vec<usize>>,
}

impl Picker {
    pub(super) fn invalidate(&mut self) {
        self.rows = None;
    }

    pub(in crate::app::git) fn pin_button(&mut self, ui: &mut Ui, r: &GitReference) {
        let pinned = self.pinned(r).is_some();
        let label = if pinned {
            "Unpin from Refs"
        } else {
            "Pin in Refs"
        };
        let allowed = pinned || self.pins.len() < MAX_PINS;
        let response = ui
            .add_enabled_ui(allowed, |ui| {
                super::super::icons::Icon::Pin.menu_button(ui, label, pinned)
            })
            .inner;
        if response
            .disabled_hover_text("Unpin a ref to add another.")
            .clicked()
        {
            self.toggle(r);
        }
    }

    fn pinned(&self, r: &GitReference) -> Option<usize> {
        self.pins.iter().position(|p| {
            p.kind == r.kind
                && if p.kind == GitRefKind::Stash {
                    p.oid == r.oid
                } else {
                    p.name == r.name
                }
        })
    }

    fn toggle(&mut self, r: &GitReference) {
        if let Some(index) = self.pinned(r) {
            self.pins.remove(index);
        } else if self.pins.len() < MAX_PINS {
            self.pins.push(r.clone());
        }
        self.invalidate();
    }

    fn index(&mut self, refs: &[GitReference]) {
        let query = self.query.trim().to_lowercase();
        let mut pinned = Vec::new();
        let mut others = Vec::new();
        for (index, r) in refs.iter().enumerate() {
            if r.oid.is_none() || (!query.is_empty() && !r.name.to_lowercase().contains(&query)) {
                continue;
            }
            if self.pinned(r).is_some() {
                pinned.push(index);
            } else {
                others.push(index);
            }
        }
        pinned.extend(others);
        self.rows = Some(pinned);
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        input: Input<'_>,
        c: &ChromeColors,
    ) -> Option<history::Request> {
        let button = ui
            .button("Refs")
            .hover_text("Filter by a branch, tag or stash and pin frequent choices");
        let mut action = None;
        Popup::from_toggle_button_response(&button)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                let area = ui.ctx().content_rect();
                ui.set_width((area.width() - 34.0).clamp(150.0, 355.0));
                let field = TextEdit::singleline(&mut self.query)
                    .desired_width(ui.available_width())
                    .hint_text("Find a branch, tag or stash")
                    .char_limit(256);
                if chrome::text_field(ui, c, field).changed() {
                    self.invalidate();
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("All refs").clicked() {
                        let mut q = input.request();
                        q.offset = 0;
                        q.at = None;
                        action = Some(q);
                    }
                    if !self.pins.is_empty() && ui.small_button("Clear pins").clicked() {
                        self.pins.clear();
                        self.invalidate();
                    }
                });
                if self.pins.len() == MAX_PINS {
                    ui.weak("Unpin a ref to add another.");
                }
                action = self.list(ui, input, c).or(action.take());
                if action.is_some() {
                    self.query.clear();
                    self.invalidate();
                    ui.close();
                }
            });
        action
    }

    fn list(
        &mut self,
        ui: &mut Ui,
        input: Input<'_>,
        c: &ChromeColors,
    ) -> Option<history::Request> {
        let refs = &input.data.references;
        if self.rows.is_none() {
            self.index(refs);
        }
        let indices = self.rows.as_deref()?;
        if indices.is_empty() {
            ui.weak("No matching refs");
            return None;
        }
        let mut pin = None;
        let mut action = None;
        let current = input.page.and_then(|p| p.request.at.as_ref());
        let height = (ui.ctx().content_rect().height() - 180.0).clamp(76.0, 300.0);
        ScrollArea::vertical().max_height(height).show_rows(
            ui,
            28.0,
            indices.len(),
            |ui, range| {
                for &i in &indices[range] {
                    let Some(r) = refs.get(i) else {
                        continue;
                    };
                    let Some(id) = r.oid.as_ref() else {
                        continue;
                    };
                    let pinned = self.pinned(r).is_some();
                    let kind = match r.kind {
                        GitRefKind::Branch => "Branch",
                        GitRefKind::Remote | GitRefKind::RemoteBranch => "Remote",
                        GitRefKind::Tag => "Tag",
                        GitRefKind::Stash => "Stash",
                    };
                    ui.horizontal(|ui| {
                        let label = if pinned { "Unpin" } else { "Pin" };
                        if ui
                            .add_enabled(
                                pinned || self.pins.len() < MAX_PINS,
                                Button::new(label).small(),
                            )
                            .clicked()
                        {
                            pin = Some(r);
                        }
                        ui.colored_label(c.dim, kind);
                        let button =
                            Button::selectable(current == Some(id), r.name.as_str()).truncate();
                        if ui
                            .add_sized(vec2(ui.available_width(), 28.0), button)
                            .hover_text(format!("{}\n{id}", r.name))
                            .clicked()
                        {
                            let mut q = input.request();
                            q.at = Some(id.clone());
                            q.offset = 0;
                            action = Some(q);
                        }
                    });
                }
            },
        );
        if let Some(r) = pin {
            self.toggle(r);
        }
        action
    }
}
