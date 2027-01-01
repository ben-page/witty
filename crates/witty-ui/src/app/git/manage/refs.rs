//! Enter new names explicitly. Published IDs and sidebar rows select existing Git objects.

use super::super::review::Intent as Review;
use super::super::write::Footer;
use super::{
    Context, GitRefKind, Intent, Oid, Page, Request, State, field, short_name, stashes::can_restore,
};
use crate::chrome;
use crate::hover::Hover as _;
use egui::{Button, TextEdit, Ui};
use witty_protocol::{
    GitReference,
    review::Comparison,
    write::manage::{Message, Tag},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Format {
    #[default]
    Lightweight,
    Annotated,
    Signed,
}

#[derive(Default)]
pub(super) struct TagDraft {
    pub name: String,
    pub message: String,
    format: Format,
}

impl TagDraft {
    fn draw(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        at: &Oid,
        footer: &mut Footer<'_>,
    ) -> Option<Intent> {
        field(ui, cx, &mut self.name, "Tag name");
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut self.format, Format::Lightweight, "Lightweight");
            ui.radio_value(&mut self.format, Format::Annotated, "Annotated");
            ui.radio_value(&mut self.format, Format::Signed, "Signed");
        });
        if self.format != Format::Lightweight {
            ui.label("Tag message");
            let edit = TextEdit::multiline(&mut self.message)
                .desired_width(ui.available_width())
                .desired_rows(4)
                .char_limit(witty_core::git::manage::MESSAGE_BYTES + 1);
            chrome::text_field(ui, cx.c, edit);
        }
        let name = short_name(ui, &self.name);
        let message = Message::try_new(&self.message)
            .ok()
            .filter(|s| !s.trim().is_empty());
        let ready = name.is_some() && (self.format == Format::Lightweight || message.is_some());
        let action = ready
            .then(|| {
                let tag = match self.format {
                    Format::Lightweight => Tag::Lightweight,
                    Format::Annotated => Tag::Annotated(message?),
                    Format::Signed => Tag::Signed(message?),
                };
                Some(Intent::Manage(Request::Tag {
                    name: name?,
                    at: at.clone(),
                    tag,
                }))
            })
            .flatten();
        footer.review("Review tag", action);
        None
    }
}

impl State {
    pub(super) fn create(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        page: Page,
        footer: &mut Footer<'_>,
    ) -> Option<Intent> {
        ui.label("Starting point");
        if let (Some(commit), Some(head)) = (self.source.as_ref(), cx.data.head.as_ref())
            && commit != head
        {
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut self.at, Some(commit.clone()), "Selected commit");
                ui.radio_value(&mut self.at, Some(head.clone()), "HEAD");
            });
        }
        let Some(at) = self.at.clone() else {
            ui.weak("Select a commit in History first.");
            return None;
        };
        crate::app::dialog_frame::inset(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let commit = cx.data.commits.iter().find(|m| m.oid == at);
            if let Some(m) = commit.filter(|m| !m.refs.is_empty()) {
                super::super::panel::refs(ui, cx.data, &m.refs, 0, cx.c, None);
            } else if Some(&at) == cx.data.head.as_ref() {
                super::super::panel::refs(ui, cx.data, "HEAD", 0, cx.c, None);
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .link(at.get(..8).unwrap_or(&at))
                    .hover_text(format!("Copy commit ID\n{at}"))
                    .clicked()
                {
                    ui.ctx().copy_text(at.to_string());
                }
                if let Some(m) = commit {
                    ui.add(egui::Label::new(m.subject.as_str()).wrap());
                }
            });
        });
        if page == Page::NewTag {
            return self.tag.draw(ui, cx, &at, footer);
        }
        field(ui, cx, &mut self.name, "Branch name");
        if !cx.data.bare {
            ui.checkbox(&mut self.switch, "Switch to this branch");
            if self.switch && !can_restore(cx) {
                return self.blocker(ui, cx);
            }
        }
        let name = short_name(ui, &self.name);
        footer.review(
            "Review branch",
            name.map(|name| {
                Intent::Manage(Request::Branch {
                    name,
                    at,
                    switch: self.switch && !cx.data.bare,
                })
            }),
        );
        None
    }

    pub(super) fn refs(&mut self, ui: &mut Ui, cx: &Context<'_>, page: Page) -> Option<Intent> {
        let row = self.picker.draw(ui, cx, page)?;
        let item = cx.data.references.get(row as usize)?;
        ui.add_space(8.);
        ui.strong(item.name.as_str());
        if let Some((selected, text)) = &self.tag_details
            && *selected == row
        {
            ui.label(text.as_str());
            ui.add_space(8.);
        }
        if let Some(at) = item.oid.as_ref() {
            ui.monospace(at.as_str());
            if let Some(intent) = self.review(ui, cx, item, at, row) {
                return Some(intent);
            }
        }
        match item.kind {
            GitRefKind::Branch => self.branch(ui, cx, row, item),
            GitRefKind::RemoteBranch => self.remote(ui, cx, row),
            GitRefKind::Tag => {
                if cx.data.files.is_empty() || item.oid.is_none() {
                    ui.button("Delete tag…")
                        .clicked()
                        .then_some(Intent::Manage(Request::Delete(row)))
                } else {
                    self.blocker(ui, cx).or_else(|| {
                        ui.button("Delete tag…")
                            .clicked()
                            .then_some(Intent::Manage(Request::Delete(row)))
                    })
                }
            }
            _ => None,
        }
    }

    fn review(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        item: &GitReference,
        at: &Oid,
        row: u32,
    ) -> Option<Intent> {
        let mut intent = None;
        ui.horizontal_wrapped(|ui| {
            if let Some(head) = cx.data.head.as_ref().filter(|id| *id != at)
                && ui.button("Compare with HEAD").clicked()
            {
                intent = Some(Intent::Review(Review::Range(Comparison {
                    from: Some(head.clone()),
                    to: at.clone(),
                    merge_base: false,
                })));
            }
            if ui.button("Mark for comparison").clicked() {
                intent = Some(Intent::Review(Review::Mark(at.clone())));
            }
            if !cx.data.bare
                && ui
                    .add_enabled(can_restore(cx), Button::new("Detach at commit…"))
                    .clicked()
            {
                intent = Some(Intent::Manage(Request::Detach(at.clone())));
            }
            if matches!(item.kind, GitRefKind::Branch | GitRefKind::RemoteBranch)
                && ui.button("New worktree…").clicked()
            {
                self.open(cx, Page::Add, Some(row));
            }
        });
        intent
    }

    fn branch(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        row: u32,
        item: &GitReference,
    ) -> Option<Intent> {
        let mut intent = None;
        let occupied = cx
            .data
            .worktrees
            .iter()
            .filter(|w| w.branch == item.name && !w.prunable)
            .min_by_key(|w| w.path == cx.data.root);
        if let Some(w) = occupied {
            ui.weak("Checked out in");
            ui.label(crate::home_path::shorten(&w.path, cx.home).as_ref())
                .hover_text(w.path.as_str());
            if w.path != cx.data.root && ui.button("Open checkout").clicked() {
                return Some(Intent::Open(w.path.clone()));
            }
        } else if !cx.data.bare {
            if let Some(action) = self.blocker(ui, cx) {
                return Some(action);
            }
            if ui
                .add_enabled(can_restore(cx), Button::new("Switch branch…"))
                .clicked()
            {
                return Some(Intent::Manage(Request::Switch(row)));
            }
        }
        let editable = occupied.is_none_or(|w| w.path == cx.data.root);
        if editable {
            self.section("Rename branch").show(ui, |ui| {
                field(ui, cx, &mut self.name, "New branch name");
                let valid = short_name(ui, &self.name).filter(|s| s != &item.name);
                if let Some(name) = valid
                    && ui.button("Review rename").clicked()
                {
                    intent = Some(Intent::Manage(Request::Rename { row, name }));
                }
            });
            self.section("Set upstream").show(ui, |ui| {
                if let Some(remote) = self.upstream.draw(ui, cx, Page::Remotes)
                    && ui.button("Review upstream").clicked()
                {
                    intent = Some(Intent::Manage(Request::Track { local: row, remote }));
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            let enabled = self
                .protected
                .as_ref()
                .filter(|(name, _)| name == &item.name)
                .map(|(_, v)| *v);
            let label = match enabled {
                None => "Check protection",
                Some(true) => "Unprotect branch…",
                Some(false) => "Protect branch…",
            };
            if ui.button(label).clicked() {
                intent = Some(Intent::Manage(Request::Protect {
                    row,
                    enabled: enabled.map(|v| !v),
                }));
            }
            if ui
                .add_enabled(
                    occupied.is_none() && enabled != Some(true),
                    Button::new("Delete branch…"),
                )
                .clicked()
            {
                intent = Some(Intent::Manage(Request::Delete(row)));
            }
        });
        intent
    }

    fn remote(&mut self, ui: &mut Ui, cx: &Context<'_>, row: u32) -> Option<Intent> {
        if !cx.data.bare {
            if let Some(action) = self.blocker(ui, cx) {
                return Some(action);
            }
            field(ui, cx, &mut self.name, "New local tracking branch");
            let name = short_name(ui, &self.name);
            if ui
                .add_enabled(
                    can_restore(cx) && name.is_some(),
                    Button::new("Track and switch…"),
                )
                .clicked()
            {
                return Some(Intent::Manage(Request::Checkout {
                    remote: row,
                    name: name?,
                }));
            }
        }
        ui.button("Delete local tracking ref…")
            .clicked()
            .then_some(Intent::Manage(Request::Delete(row)))
    }
}
