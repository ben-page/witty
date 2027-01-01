//! Bounded selection of references or commits, in the user's explicit replay order.

use super::{Context, short};
use crate::hover::Hover as _;
use egui::{Button, Label, ScrollArea, TextEdit, Ui};
use witty_protocol::write::integration::{MAX_SEQUENCE, Mode, Request};
use witty_protocol::{GitRefKind, WireVec, review::Oid};

pub(super) const MODES: [(Mode, &str); 6] = [
    (Mode::Merge, "Merge"),
    (Mode::FastForward, "Fast-forward"),
    (Mode::Squash, "Squash merge"),
    (Mode::Rebase, "Rebase"),
    (Mode::CherryPick, "Cherry-pick"),
    (Mode::Revert, "Revert"),
];

pub(super) struct Picker {
    mode: Mode,
    pub targets: Vec<Oid>,
    commits: bool,
    filter: String,
    mainline: u16,
}

impl Picker {
    pub fn new(mode: Mode, selected: Option<&Oid>) -> Self {
        Self {
            mode,
            targets: selected.into_iter().cloned().collect(),
            commits: matches!(mode, Mode::CherryPick | Mode::Revert),
            filter: String::new(),
            mainline: 0,
        }
    }

    fn multiple(&self) -> bool {
        matches!(self.mode, Mode::CherryPick | Mode::Revert)
    }

    pub fn choose(&mut self, id: &Oid) {
        if let Some(index) = self.targets.iter().position(|other| other == id) {
            self.targets.remove(index);
        } else if self.targets.len() < MAX_SEQUENCE {
            if !self.multiple() {
                self.targets.clear();
            }
            self.targets.push(id.clone());
        }
    }

    pub fn request(&self) -> Option<Request> {
        if self.targets.is_empty() {
            return None;
        }
        Some(Request::Start {
            mode: self.mode,
            targets: WireVec::try_new(self.targets.clone()).ok()?,
            mainline: (self.mainline != 0).then_some(self.mainline),
        })
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        footer: &mut super::super::write::Footer<'_, Request>,
    ) -> Option<Request> {
        let name = MODES
            .iter()
            .find(|(m, _)| *m == self.mode)
            .map_or("Integrate", |(_, name)| *name);
        cx.heading(ui, name);
        if self.mode == Mode::Rebase {
            ui.label("Replay the current branch onto the selected revision.");
        } else if self.multiple() {
            ui.label("Select changes in the order Git should apply them.");
        }
        ui.horizontal_wrapped(|ui| {
            super::super::write::mode(ui, &mut self.commits, false, "Branches and tags");
            super::super::write::mode(ui, &mut self.commits, true, "Recent commits");
            if let Some(id) = cx.commit
                && !self.targets.contains(id)
                && ui.button(format!("Use selected {}", short(id))).clicked()
            {
                self.choose(id);
            }
        });
        crate::chrome::text_field(
            ui,
            cx.c,
            TextEdit::singleline(&mut self.filter)
                .hint_text("Filter by name, subject or ID")
                .char_limit(256)
                .desired_width(f32::INFINITY),
        );
        self.list(ui, cx);
        ui.add_space(8.);
        if self.targets.is_empty() {
            ui.label("Choose a revision.");
        } else {
            self.queue(ui, cx);
        }
        if self.multiple() {
            ui.horizontal_wrapped(|ui| {
                let mut enabled = self.mainline != 0;
                if ui
                    .checkbox(&mut enabled, "Mainline parent for merge commits")
                    .changed()
                {
                    self.mainline = u16::from(enabled);
                }
                if enabled {
                    ui.add(egui::DragValue::new(&mut self.mainline).range(1..=u16::MAX));
                }
            });
        }
        footer.review(format!("Review {name}…"), self.request());
        None
    }

    fn list(&mut self, ui: &mut Ui, cx: &Context<'_>) {
        let filter = self.filter.to_lowercase();
        let mut rows = Vec::new();
        let mut add = |id, name: &'static str, value| rows.push((id, name, value));
        if self.commits {
            for commit in &cx.data.commits {
                add(&commit.oid, "", commit.subject.as_str());
            }
        } else {
            for item in &cx.data.references {
                let kind = match item.kind {
                    GitRefKind::Branch => "Branch",
                    GitRefKind::RemoteBranch => "Remote",
                    GitRefKind::Tag => "Tag",
                    GitRefKind::Remote | GitRefKind::Stash => continue,
                };
                if let Some(id) = &item.oid {
                    add(id, kind, item.name.as_str());
                }
            }
        }
        if !filter.is_empty() {
            rows.retain(|(id, _, label)| {
                id.contains(&filter) || label.to_lowercase().contains(&filter)
            });
        }
        if rows.is_empty() {
            ui.label("No matching revisions.");
            return;
        }
        let height = ui.spacing().interact_size.y;
        ScrollArea::vertical()
            .id_salt(("integration-choices", self.commits))
            .max_height(210.0)
            .show_rows(ui, height, rows.len(), |ui, range| {
                for row in range {
                    let (id, kind, label) = rows[row];
                    let selected = self.targets.contains(id);
                    let allowed = selected || self.targets.len() < MAX_SEQUENCE;
                    let text = format!("{}   {kind} {label}", short(id));
                    if ui
                        .add_enabled(allowed, Button::selectable(selected, text).truncate())
                        .hover_text(id.as_str())
                        .clicked()
                    {
                        self.choose(id);
                    }
                }
            });
    }

    fn queue(&mut self, ui: &mut Ui, cx: &Context<'_>) {
        ui.strong(if self.multiple() {
            "Execution order"
        } else {
            "Selected revision"
        });
        let mut remove = None;
        let mut swap = None;
        ScrollArea::vertical()
            .id_salt("integration-order")
            .max_height(160.0)
            .show(ui, |ui| {
                for (i, id) in self.targets.iter().enumerate() {
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            if self.multiple() {
                                if ui.add_enabled(i > 0, Button::new("Up")).clicked() {
                                    swap = Some((i, i.saturating_sub(1)));
                                }
                                if ui
                                    .add_enabled(i + 1 < self.targets.len(), Button::new("Down"))
                                    .clicked()
                                {
                                    swap = Some((i, i + 1));
                                }
                            }
                            if ui.button("Remove").clicked() {
                                remove = Some(i);
                            }
                            let subject = cx
                                .data
                                .commits
                                .iter()
                                .find(|c| c.oid == *id)
                                .map_or("", |c| c.subject.as_str());
                            ui.add(Label::new(format!("{}  {subject}", short(id))).truncate())
                                .hover_text(id.as_str());
                        })
                    });
                }
            });
        if let Some((a, b)) = swap {
            self.targets.swap(a, b);
        }
        if let Some(i) = remove {
            self.targets.remove(i);
        }
    }
}
