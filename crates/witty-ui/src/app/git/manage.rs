//! Manage repository refs and checkouts from the toolbar and the sidebar.
//! The `picker` keeps selected rows stable in filtered lists. Forms for `refs`, `stashes` and
//! `trees` share one generation guard. The `tests` exercise the dialog with a narrow window.

use super::write::{self, Context, Intent};
use crate::chrome;
use egui::{TextEdit, Ui};
use witty_protocol::{
    GitRefKind, GitSnapshot,
    review::Oid,
    write::manage::{Details, Name, Request, Tag},
};

mod picker;
mod refs;
mod stashes;
#[cfg(test)]
mod tests;
mod trees;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Page {
    Branches,
    Remotes,
    Tags,
    Stashes,
    Worktrees,
    Save,
    Create,
    NewTag,
    Detach,
    Add,
}

impl Page {
    fn reference(kind: GitRefKind) -> Option<Self> {
        match kind {
            GitRefKind::Branch => Some(Self::Branches),
            GitRefKind::RemoteBranch => Some(Self::Remotes),
            GitRefKind::Tag => Some(Self::Tags),
            GitRefKind::Stash => Some(Self::Stashes),
            GitRefKind::Remote => None,
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Branches => "Branches",
            Self::Remotes => "Tracking branches",
            Self::Tags => "Tags",
            Self::Stashes => "Stashes",
            Self::Worktrees => "Worktrees",
            Self::Save => "Stash changes",
            Self::Create => "New branch",
            Self::NewTag => "New tag",
            Self::Detach => "Detach HEAD",
            Self::Add => "New worktree",
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    page: Option<Page>,
    generation: u64,
    at: Option<Oid>,
    source: Option<Oid>,
    expand: Option<&'static str>,
    picker: picker::Picker,
    upstream: picker::Picker,
    tag: refs::TagDraft,
    tag_details: Option<(u32, witty_protocol::write::manage::Message)>,
    save: stashes::Save,
    inspection: stashes::Inspection,
    index: bool,
    switch: bool,
    name: String,
    reason: String,
    path: String,
    pub(super) draft: super::checkout::Draft,
    protected: Option<(Name, bool)>,
}

impl State {
    pub(super) fn open(&mut self, cx: &Context<'_>, page: Page, row: Option<u32>) {
        self.reset();
        self.generation = cx.generation;
        self.page = Some(page);
        self.at = cx.commit.or(cx.data.head.as_ref()).cloned();
        self.source = cx.commit.cloned();
        self.picker = picker::Picker::new(row);
        if page == Page::Save {
            self.save.select(cx.data);
        }
    }

    pub(super) fn stash_files(&mut self, cx: &Context<'_>, rows: &[u32]) {
        self.open(cx, Page::Save, None);
        self.save.exact(rows);
    }

    pub(super) fn focus(&mut self, cx: &Context<'_>, page: Page, row: u32, section: &'static str) {
        self.open(cx, page, Some(row));
        self.expand = Some(section);
    }

    fn section(&mut self, title: &'static str) -> egui::CollapsingHeader<'static> {
        let expand = (self.expand == Some(title)).then(|| {
            self.expand = None;
            true
        });
        egui::CollapsingHeader::new(title).open(expand)
    }

    pub(super) fn tracking(&mut self, cx: &Context<'_>, row: u32, short: &str) {
        self.open(cx, Page::Remotes, Some(row));
        short.clone_into(&mut self.name);
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        profiles: &[witty_config::Profile],
    ) -> Option<Intent> {
        let page = self.page?;
        let (intent, dismiss) = ui
            .push_id(("manage", cx.tab), |ui| {
                write::modal(
                    ui,
                    "manage",
                    cx.c,
                    match page {
                        Page::Create | Page::NewTag => 480.,
                        Page::Save | Page::Add | Page::Detach => 580.,
                        _ => 800.,
                    },
                    |ui, footer| {
                        cx.heading(ui, page.title());
                        cx.show_root(ui);
                        ui.add_space(8.);
                        if matches!(page, Page::Create | Page::NewTag | Page::Save | Page::Add) {
                            footer.close = "Cancel";
                        }
                        if self.generation != cx.generation {
                            ui.colored_label(
                            cx.c.warn_text,
                            "The snapshot changed. Reopen this action to review the current rows.",
                        );
                            return None;
                        }
                        if cx.data.incomplete {
                            ui.colored_label(
                                cx.c.warn_text,
                                "Some repository entries were omitted.",
                            );
                        }
                        match page {
                            Page::Branches | Page::Remotes | Page::Tags => self.refs(ui, cx, page),
                            Page::Stashes => self.stashes(ui, cx),
                            Page::Worktrees => self.trees(ui, cx),
                            Page::Save => self.save.draw(ui, cx, footer),
                            Page::Create | Page::NewTag => self.create(ui, cx, page, footer),
                            Page::Add => self.add(ui, cx, footer, profiles),
                            Page::Detach => self.blocker(ui, cx),
                        }
                    },
                )
            })
            .inner;
        if dismiss
            || intent
                .as_ref()
                .is_some_and(|i| !matches!(i, Intent::Manage(_)))
        {
            self.reset();
        }
        intent
    }

    fn blocker(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        if cx.data.ongoing.is_some() {
            ui.colored_label(
                cx.c.warn_text,
                "Finish the current Git operation before switching.",
            );
        } else if !cx.data.files.is_empty() {
            ui.colored_label(
                cx.c.warn_text,
                "Commit or stash the working changes before switching or applying a stash.",
            );
            return ui
                .horizontal_wrapped(|ui| {
                    if ui.button("Commit…").clicked() {
                        return Some(Intent::Compose);
                    }
                    if ui.button("Stash changes…").clicked() {
                        self.open(cx, Page::Save, None);
                    }
                    None
                })
                .inner;
        }
        None
    }

    pub(super) fn reset(&mut self) {
        let message = std::mem::take(&mut self.save.message);
        let tag = std::mem::take(&mut self.tag);
        *self = Self {
            tag,
            ..Self::default()
        };
        self.save.message = message;
    }

    pub(super) fn details(&mut self, _id: u64, answer: &Details) {
        match answer {
            Details::Tag { row, text } if self.page == Some(Page::Tags) => {
                self.tag_details = Some((*row, text.clone()));
            }
            Details::Protection { name, enabled } if self.page == Some(Page::Branches) => {
                self.protected = Some((name.clone(), *enabled));
            }
            Details::Stash {
                at,
                text,
                truncated,
            } if self.page == Some(Page::Stashes) => {
                self.inspection.received(at, text, *truncated);
            }
            _ => {}
        }
    }

    pub(super) fn finished(&mut self, request: &Request, success: bool) {
        if success {
            match request {
                Request::Save { .. } | Request::SelectedStash { .. } => self.save.message.clear(),
                Request::Tag {
                    tag: Tag::Lightweight,
                    ..
                } => self.tag.name.clear(),
                Request::Tag { .. } => self.tag = refs::TagDraft::default(),
                _ => {}
            }
            self.reset();
        }
    }

    pub(super) fn active(&self) -> bool {
        self.page.is_some()
    }
    pub(super) fn dirty(&self) -> bool {
        !self.save.message.is_empty() || !self.tag.message.is_empty()
    }
}

fn field(ui: &mut Ui, cx: &Context<'_>, value: &mut String, hint: &str) {
    ui.label(hint);
    let edit = TextEdit::singleline(value)
        .margin(egui::Margin::symmetric(9, 7))
        .char_limit(witty_core::git::MAX_PATH + 1)
        .desired_width(ui.available_width());
    chrome::text_field(ui, cx.c, edit);
}

fn short_name(ui: &mut Ui, name: &str) -> Option<Name> {
    if name.is_empty() {
        return None;
    }
    if !witty_core::git::manage::valid_name(name) {
        ui.weak("Use a short Git name without spaces, options or revision syntax.");
        return None;
    }
    Name::try_new(name).ok()
}
