//! Show all three immutable stages beside the editable working result.
//! A save invalidates the displayed ticket until the user reviews a fresh copy.

use super::{
    blocks::{self, Block, Choice},
    page::Page,
    short,
};
use crate::chrome::ChromeColors;
use crate::hover::Hover as _;
use egui::{Button, Ui};
use witty_protocol::WireText;
use witty_protocol::write::integration::{
    Body, Details, Draft, Kind, MAX_RESULT, Request, Resolution, Side,
};

pub(super) struct Editor {
    pub ticket: u64,
    pub data: Details,
    pub text: String,
    pub changed: bool,
    pub saved: bool,
    sources: [Page; 3],
    result: Page,
    blocks: Vec<Block>,
    selected: usize,
}

impl Editor {
    pub fn new(ticket: u64, data: &Details) -> Self {
        let text = match &data.working {
            Body::Text(s) => s.0.to_string(),
            _ => String::new(),
        };
        let sources = data
            .stages
            .each_ref()
            .map(|item| match item.as_ref().map(|s| &s.body) {
                Some(Body::Text(s)) => Page::new(&s.0),
                _ => Page::default(),
            });
        let blocks = blocks::find(&text);
        Self {
            ticket,
            data: data.clone(),
            result: Page::new(&text),
            text,
            sources,
            blocks,
            changed: false,
            saved: false,
            selected: 0,
        }
    }

    pub fn restore(&mut self, text: String) {
        self.text = text;
        self.refresh();
        self.result.jump(&self.text, 0);
    }

    fn refresh(&mut self) {
        self.changed =
            !matches!(&self.data.working,Body::Text(original) if original.0.as_str()==self.text);
        self.blocks = blocks::find(&self.text);
        self.selected = self.selected.min(self.blocks.len().saturating_sub(1));
    }

    pub fn accept(&mut self, choice: Choice) {
        let Some(block) = self.blocks.get(self.selected) else {
            return;
        };
        let offset = block.full.start;
        block.accept(&mut self.text, choice);
        self.refresh();
        self.result.reveal(&self.text, offset);
    }

    fn block_actions(&mut self, ui: &mut Ui) {
        if self.blocks.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!(
                "Block {} of {}",
                self.selected + 1,
                self.blocks.len()
            ));
            let mut jumped = false;
            if ui
                .add_enabled(self.selected > 0, Button::new("Previous block"))
                .clicked()
            {
                self.selected -= 1;
                jumped = true;
            }
            if ui
                .add_enabled(
                    self.selected + 1 < self.blocks.len(),
                    Button::new("Next block"),
                )
                .clicked()
            {
                self.selected += 1;
                jumped = true;
            }
            if ui.button("Show block").clicked() || jumped {
                self.result
                    .jump(&self.text, self.blocks[self.selected].full.start);
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (choice, name) in [
                (Choice::Current, "Accept current"),
                (Choice::Incoming, "Accept incoming"),
                (Choice::Both, "Accept both"),
            ] {
                if ui.button(name).clicked() {
                    self.accept(choice);
                }
            }
        });
    }

    pub fn show(&mut self, ui: &mut Ui, c: &ChromeColors) -> Option<Request> {
        ui.spacing_mut().item_spacing.y = 4.;
        ui.strong(self.data.label.as_str());
        ui.colored_label(c.dim, self.data.ongoing.label());
        if self.saved {
            ui.label(
                "The working result was saved. Review the saved file before marking it resolved.",
            );
            return ui
                .button("Review saved result")
                .clicked()
                .then_some(Request::Reload(self.ticket));
        }
        let mut result = None;
        if ui.available_width() >= 650.0 {
            ui.columns(3, |columns| {
                for (i, col) in columns.iter_mut().enumerate() {
                    let pane = egui::Frame::new()
                        .fill(c.field)
                        .inner_margin(8.)
                        .corner_radius(4.);
                    if let Some(action) = pane
                        .show(col, |ui| {
                            ui.set_min_width(ui.available_width());
                            self.pane(ui, i)
                        })
                        .inner
                    {
                        result = Some(self.request(action));
                    }
                }
            });
        } else {
            for i in 0..3 {
                ui.add_space(8.);
                if let Some(action) = self.pane(ui, i) {
                    result = Some(self.request(action));
                }
            }
        }
        ui.add_space(8.);
        if let Some(request) = self.working(ui, c) {
            result = Some(request);
        }
        result
    }

    fn pane(&mut self, ui: &mut Ui, i: usize) -> Option<Resolution> {
        let (role, rev) = roles(&self.data)[i];
        ui.strong(role);
        if let Some(oid) = rev {
            ui.monospace(short(oid)).hover_text(oid.as_str());
        }
        if let Some(entry) = &self.data.stages[i] {
            ui.monospace(format!("{:06o}  {}", entry.mode, short(&entry.oid)))
                .hover_text(entry.oid.as_str());
            match &entry.body {
                Body::Text(text) => {
                    ui.push_id((self.ticket, i), |ui| self.sources[i].display(ui, &text.0));
                }
                other => {
                    ui.label(kind(other));
                }
            }
        } else {
            ui.weak("No entry");
        }
        if i == 0 {
            return None;
        }
        let (side, name) = if i == 1 {
            (Side::Current, "current")
        } else {
            (Side::Incoming, "incoming")
        };
        let missing = self.data.stages[i].is_none();
        let (label, action) = if self.gitlink() {
            let label = if missing {
                format!("Stage {name} deletion")
            } else {
                format!("Stage {name} pointer")
            };
            (label, Resolution::MarkLink(side))
        } else {
            let label = if missing {
                format!("Take {name} deletion")
            } else {
                format!("Take {name} file")
            };
            (label, Resolution::Take(side))
        };
        ui.add_enabled(!self.changed, Button::new(label))
            .clicked()
            .then_some(action)
    }

    fn working(&mut self, ui: &mut Ui, c: &ChromeColors) -> Option<Request> {
        let mut result = None;
        ui.strong(if self.changed {
            "Working result · edited"
        } else {
            "Working result"
        });
        let editable = matches!(self.data.working, Body::Text(_)) && !self.gitlink();
        if editable {
            self.block_actions(ui);
            if self.result.edit(ui, &mut self.text) {
                self.refresh();
            }
            if self.text.len() > MAX_RESULT {
                ui.colored_label(
                    c.warn_text,
                    "The result exceeds 512 KiB. Shorten it before saving.",
                );
            } else if !self.blocks.is_empty() {
                ui.colored_label(
                    c.warn_text,
                    "Conflict markers remain. Saving leaves the index unmerged.",
                );
            }
        } else {
            ui.label(kind(&self.data.working));
        }
        ui.horizontal_wrapped(|ui| {
            if editable
                && ui
                    .add_enabled(
                        self.changed && self.text.len() <= MAX_RESULT,
                        Button::new("Save result"),
                    )
                    .clicked()
                && let Ok(value) = WireText::try_new(&self.text)
            {
                result = Some(self.request(Resolution::Save(Draft(value))));
            }
            if !self.gitlink()
                && ui
                    .add_enabled(!self.changed, Button::new("Mark resolved…"))
                    .clicked()
            {
                result = Some(self.request(Resolution::Mark));
            }
            if editable
                && self.data.stages[1..]
                    .iter()
                    .all(|s| s.as_ref().is_some_and(|s| matches!(s.body, Body::Text(_))))
                && ui
                    .add_enabled(!self.changed, Button::new("External merge tool…"))
                    .clicked()
            {
                result = Some(self.request(Resolution::Tool));
            }
            if ui.button("Reload from disk").clicked() {
                result = Some(Request::Reload(self.ticket));
            }
        });
        result
    }

    fn request(&self, resolution: Resolution) -> Request {
        Request::Resolve {
            ticket: self.ticket,
            resolution,
        }
    }

    fn gitlink(&self) -> bool {
        self.data
            .stages
            .iter()
            .flatten()
            .any(|entry| matches!(entry.body, Body::Gitlink))
    }
}

fn roles(data: &Details) -> [(&'static str, Option<&witty_protocol::review::Oid>); 3] {
    let head = data.head.as_ref();
    let target = data.ongoing.target.as_ref();
    let (base, current, incoming) = match data.ongoing.kind {
        Kind::Rebase => (
            "Base",
            "New base + replayed commits",
            "Commit being replayed",
        ),
        Kind::CherryPick => ("Parent of picked commit", "Current branch", "Picked commit"),
        Kind::Revert => (
            "Commit being reverted",
            "Current branch",
            "Parent of reverted commit",
        ),
        Kind::Stash => ("Stash base", "Updated worktree", "Stashed changes"),
        Kind::Merge | Kind::Squash => ("Merge base", "Current branch", "Incoming changes"),
        Kind::Unmerged | Kind::Unsupported => ("Base", "Current · stage 2", "Incoming · stage 3"),
    };
    let revert = data.ongoing.kind == Kind::Revert;
    [
        (base, if revert { target } else { None }),
        (current, head),
        (incoming, if revert { None } else { target }),
    ]
}

fn kind(body: &Body) -> &'static str {
    match body {
        Body::Text(_) => "Text",
        Body::Deleted => "Deleted",
        Body::Binary => "Binary or non-UTF-8",
        Body::Large => "Larger than 512 KiB",
        Body::Gitlink => "Submodule pointer",
        Body::Symlink => "Symbolic link",
    }
}
