//! One remote, one reviewed branch or tag. Never carry a publication target into a deletion.

use super::super::write::Footer;
use super::{
    Context, Intent, Name, Request, field,
    names::{Index, Picker},
};
use egui::Ui;
use witty_core::git::manage::valid_name;
use witty_protocol::write::remote::{Mode, Strategy};

#[allow(clippy::struct_excessive_bools)] // Tag namespace, tracking, disclosure and reset hint are independent.
pub(super) struct Transport {
    pub destination: String,
    source: Option<Name>,
    branch: String,
    strategy: Strategy,
    mode: Mode,
    tag: bool,
    track: bool,
    prune: Option<bool>,
    advanced: bool,
    reset_force: bool,
    local: Picker,
    target: Picker,
    pulls: Picker,
}

impl Default for Transport {
    fn default() -> Self {
        Self {
            destination: String::new(),
            source: None,
            branch: String::new(),
            strategy: Strategy::FastForward,
            mode: Mode::Publish,
            tag: false,
            track: false,
            prune: None,
            advanced: false,
            reset_force: false,
            local: Picker::default(),
            target: Picker::default(),
            pulls: Picker::default(),
        }
    }
}

impl Transport {
    pub fn refresh(&mut self) {
        // Never turn a failed deletion into a ready-to-send publication.
        if self.mode == Mode::Delete {
            self.source = None;
        }
        self.mode = Mode::Publish;
        self.strategy = Strategy::FastForward;
        self.prune = None;
        self.track = false;
        self.local = Picker::default();
        self.target = Picker::default();
        self.pulls = Picker::default();
    }

    pub fn select(&mut self, refs: &Index, peer: &Name) {
        *self = Self::default();
        self.source.clone_from(&refs.current);
        self.reset_destination(refs, peer);
        self.branch.clone_from(&self.destination);
    }

    pub fn change_peer(&mut self, refs: &Index, peer: &Name) {
        self.clear_force();
        if self.source.is_none() && !self.tag {
            self.source.clone_from(&refs.current);
        }
        self.mode = Mode::Publish;
        self.reset_destination(refs, peer);
    }

    pub fn publish(&mut self, refs: &Index, peer: Option<&Name>, name: &Name, tag: bool) {
        self.source = Some(name.clone());
        self.tag = tag;
        if let Some(peer) = peer {
            self.reset_destination(refs, peer);
        }
    }

    fn reset_destination(&mut self, refs: &Index, peer: &Name) {
        self.destination = match (&self.source, self.mode) {
            (_, Mode::Delete) | (None, _) => String::new(),
            (Some(source), _) if self.tag => source.to_string(),
            (Some(source), _) => refs.destination(peer, source),
        };
        self.track = false;
        self.target = Picker::default();
    }

    pub fn fetch(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        name: &Name,
        footer: &mut Footer<'_>,
    ) -> Option<Intent> {
        ui.label("Update local tracking refs without changing working files.");
        let prune = self.prune.get_or_insert(cx.data.fetch.effective().prune);
        ui.checkbox(prune, "Prune stale tracking refs");
        footer.review(
            "Review fetch",
            Some(Intent::Remote(Request::Fetch {
                name: name.clone(),
                prune: *prune,
            })),
        );
        None
    }

    pub fn pull(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        refs: &Index,
        name: &Name,
        footer: &mut Footer<'_>,
    ) -> Option<Intent> {
        let Some(local) = &refs.current else {
            ui.weak("Check out a local branch before pulling.");
            return None;
        };
        pair(ui, cx, |ui, first| {
            if !first {
                ui.strong(format!("Integrate into {local}"));
                ui.weak("Current working branch");
                return;
            }
            field(ui, cx.c, &mut self.branch, "Remote branch", 1024);
            if let Some(choice) =
                self.pulls
                    .select(ui, cx.c, "Choose tracked branch", "", refs.targets(name))
            {
                self.branch = choice.into_string();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(
                &mut self.strategy,
                Strategy::FastForward,
                "Fast-forward only",
            );
            ui.radio_value(&mut self.strategy, Strategy::Merge, "Merge");
            ui.radio_value(&mut self.strategy, Strategy::Rebase, "Rebase");
        });
        ui.weak(match self.strategy {
            Strategy::FastForward => "Stop if both branches have new commits.",
            Strategy::Merge => "Fast-forward when possible. Otherwise create a merge commit.",
            Strategy::Rebase => {
                "Replay local commits on the fetched branch, changing their commit IDs."
            }
        });
        if cx.data.ongoing.is_some() || !cx.data.files.is_empty() {
            ui.colored_label(
                cx.c.warn_text,
                "Finish any ongoing operation and commit or stash changes before pulling.",
            );
            return None;
        }
        footer.review(
            "Review pull",
            Name::try_new(&self.branch)
                .ok()
                .filter(|_| valid_name(&self.branch))
                .map(|branch| {
                    Intent::Remote(Request::Pull {
                        name: name.clone(),
                        branch,
                        strategy: self.strategy,
                    })
                }),
        );
        None
    }

    fn clear_force(&mut self) {
        if self.mode == Mode::Lease {
            self.mode = Mode::Publish;
            self.reset_force = true;
        }
        self.track = false;
    }

    fn controls(&mut self, ui: &mut Ui, refs: &Index, name: &Name) {
        let previous = (self.tag, self.mode);
        ui.horizontal_wrapped(|ui| {
            super::super::write::mode(ui, &mut self.tag, false, "Branch");
            super::super::write::mode(ui, &mut self.tag, true, "Tag");
            ui.toggle_value(&mut self.advanced, "Advanced");
        });
        if !self.advanced && self.mode != Mode::Publish {
            self.mode = Mode::Publish;
        }
        if self.advanced {
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut self.mode, Mode::Publish, "Publish or advance");
                ui.radio_value(&mut self.mode, Mode::Lease, "Force with lease");
                ui.radio_value(&mut self.mode, Mode::Delete, "Delete remote ref");
            });
        }
        if previous.1 != self.mode {
            self.reset_force = false;
        }
        if previous.0 != self.tag {
            self.clear_force();
            self.local = Picker::default();
            self.source = if self.tag { None } else { refs.current.clone() };
            self.mode = Mode::Publish;
        }
        if previous.0 != self.tag
            || previous.1 != self.mode && (previous.1 == Mode::Delete || self.mode == Mode::Delete)
        {
            self.reset_destination(refs, name);
        }
    }

    pub fn push(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        refs: &Index,
        name: &Name,
        footer: &mut Footer<'_>,
    ) -> Option<Intent> {
        self.controls(ui, refs, name);
        let local = if self.tag { &refs.tags } else { &refs.branches };
        let label = if self.tag { "tag" } else { "branch" };
        pair(ui, cx, |ui, first| {
            if first {
                if self.mode == Mode::Delete {
                    ui.weak("The local ref stays in place.");
                } else {
                    if local.is_empty() {
                        ui.weak(format!("No local {label} to push."));
                        return;
                    }
                    if let Some(choice) = self.local.select(
                        ui,
                        cx.c,
                        "Local source",
                        self.source.as_deref().unwrap_or("Choose…"),
                        local,
                    ) {
                        self.clear_force();
                        self.source = Some(choice);
                        self.reset_destination(refs, name);
                    }
                }
            } else {
                let mut changed = field(
                    ui,
                    cx.c,
                    &mut self.destination,
                    &format!("Remote {label} on {name}"),
                    1024,
                );
                let (hint, targets) = if self.tag {
                    ("Suggest from local tags", refs.tags.as_slice())
                } else {
                    ("Choose tracked branch", refs.targets(name))
                };
                if let Some(choice) = self.target.select(ui, cx.c, hint, "", targets) {
                    changed |= self.destination != choice.as_str();
                    self.destination = choice.into_string();
                }
                if changed {
                    self.clear_force();
                }
            }
        });
        if self.reset_force {
            ui.colored_label(
                cx.c.warn_text,
                "Target changed. Review force push again if needed.",
            );
        }
        if !self.tag && self.mode != Mode::Delete {
            ui.checkbox(&mut self.track, "Set as upstream after pushing");
        }
        match self.mode {
            Mode::Lease => ui.colored_label(
                cx.c.warn_text,
                "Replace remote history only if the remote still points at the reviewed object.",
            ),
            Mode::Delete => ui.colored_label(
                cx.c.warn_text,
                "Delete this ref on the remote. The local source stays intact.",
            ),
            Mode::Publish => {
                ui.weak("Create the destination or advance it without rewriting remote history.")
            }
        };
        let submit = match self.mode {
            Mode::Publish => "Review push",
            Mode::Delete => "Review deletion",
            Mode::Lease => "Review force with lease",
        };
        let active = valid_name(&self.destination)
            && (self.mode == Mode::Delete
                || self
                    .source
                    .as_ref()
                    .is_some_and(|source| local.contains(source)));
        let action = active
            .then(|| {
                let source = if self.mode == Mode::Delete {
                    Name::default()
                } else {
                    self.source.clone()?
                };
                Some(Intent::Remote(Request::Push {
                    name: name.clone(),
                    source,
                    destination: Name::try_new(&self.destination).ok()?,
                    tag: self.tag,
                    mode: self.mode,
                    track: self.track && !self.tag && self.mode != Mode::Delete,
                }))
            })
            .flatten();
        footer.review(submit, action);
        None
    }
}

fn pair(ui: &mut Ui, cx: &Context<'_>, mut body: impl FnMut(&mut Ui, bool)) {
    let columns = ui.available_width() >= 520.;
    let mut card = |ui: &mut Ui, first| {
        egui::Frame::new()
            .fill(cx.c.card)
            .corner_radius(8.)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if columns {
                    ui.set_min_height(138.);
                }
                ui.colored_label(cx.c.link_text, if first { "From" } else { "To" });
                body(ui, first);
            });
    };
    if columns {
        ui.columns(2, |cols| {
            card(&mut cols[0], true);
            card(&mut cols[1], false);
        });
    } else {
        card(ui, true);
        card(ui, false);
    }
}
