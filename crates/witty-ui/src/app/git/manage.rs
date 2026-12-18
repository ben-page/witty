//! Manage repository refs and checkouts from the toolbar and the sidebar.
//! The `picker` keeps selected rows stable in filtered lists. Forms for `refs`, `stashes` and
//! `trees` share one generation guard. The `tests` exercise the dialog with a narrow window.

use super::write::{self, Context, Intent};
use crate::chrome;
use egui::{TextEdit, Ui};
use witty_protocol::{
    GitRefKind, GitSnapshot,
    review::Oid,
    write::manage::{Details, Name, Request, Stash, Tag},
};

mod picker;
mod refs;
mod stashes;
#[cfg(test)]
mod tests;
mod trees;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Page {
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
    picker: picker::Picker,
    upstream: picker::Picker,
    tag: refs::TagDraft,
    save: stashes::Save,
    inspection: stashes::Inspection,
    index: bool,
    switch: bool,
    name: String,
    reason: String,
    path: String,
    protected: Option<(Name, bool)>,
}

impl State {
    fn open(&mut self, cx: &Context<'_>, page: Page, row: Option<u32>) {
        self.reset();
        self.generation = cx.generation;
        self.page = Some(page);
        self.at = cx.commit.or(cx.data.head.as_ref()).cloned();
        self.picker = picker::Picker::new(row);
        if page == Page::Save {
            self.save.select(cx.data);
        }
    }

    pub(super) fn button(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        let mut intent = None;
        ui.menu_button("Manage", |ui| {
            for page in [Page::Create, Page::NewTag, Page::Add, Page::Save] {
                if page == Page::Save && cx.data.bare {
                    continue;
                }
                if ui.button(format!("{}…", page.title())).clicked() {
                    self.open(cx, page, None);
                    ui.close();
                }
            }
            if !cx.data.bare
                && let Some(at) = cx.commit
                && ui.button("Detach at selected commit…").clicked()
            {
                if stashes::can_restore(cx) {
                    intent = Some(Intent::Manage(Request::Detach(at.clone())));
                } else {
                    self.open(cx, Page::Detach, None);
                }
                ui.close();
            }
            ui.separator();
            for page in [
                Page::Branches,
                Page::Remotes,
                Page::Tags,
                Page::Stashes,
                Page::Worktrees,
            ] {
                if ui.button(page.title()).clicked() {
                    self.open(cx, page, None);
                    ui.close();
                }
            }
        });
        intent
    }

    pub(super) fn reference(&mut self, ui: &mut Ui, cx: &Context<'_>, row: u32) -> Option<Intent> {
        let item = cx.data.references.get(row as usize)?;
        let page = Page::reference(item.kind)?;
        let label = match item.kind {
            GitRefKind::Branch => "Manage branch…",
            GitRefKind::RemoteBranch => "Manage tracking branch…",
            GitRefKind::Tag => "Manage tag…",
            GitRefKind::Stash => "Inspect and manage stash…",
            GitRefKind::Remote => return None,
        };
        if ui.button(label).clicked() {
            self.open(cx, page, Some(row));
            ui.close();
            if page == Page::Stashes {
                return Some(Intent::Manage(Request::Stash {
                    row,
                    action: Stash::Inspect(witty_protocol::review::Options::default()),
                }));
            }
        }
        if item.kind == GitRefKind::Branch
            && let Some(w) = cx
                .data
                .worktrees
                .iter()
                .find(|w| w.branch == item.name && !w.prunable)
        {
            ui.weak("Checked out in");
            ui.label(w.path.as_str());
        }
        None
    }

    pub(super) fn worktree(&mut self, ui: &mut Ui, cx: &Context<'_>, row: u32) -> Option<Intent> {
        let tree = cx.data.worktrees.get(row as usize)?;
        if ui.button("Manage worktree…").clicked() {
            self.open(cx, Page::Worktrees, Some(row));
            ui.close();
        }
        if !(tree.prunable || cx.data.bare && row == 0) && ui.button("New Terminal Here").clicked()
        {
            ui.close();
            return Some(Intent::Shell(tree.path.clone()));
        }
        None
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        let page = self.page?;
        let mut close = false;
        let (intent, dismiss) = ui
            .push_id(("manage", cx.tab), |ui| {
                write::modal(ui, "manage", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.heading(page.title());
                        close = ui.button("Close").clicked();
                    });
                    ui.label(cx.data.root.as_str());
                    ui.separator();
                    if self.generation != cx.generation {
                        ui.colored_label(
                            cx.c.warn_text,
                            "The snapshot changed. Reopen this action to review the current rows.",
                        );
                        return None;
                    }
                    if cx.data.incomplete {
                        ui.colored_label(cx.c.warn_text, "Some repository entries were omitted.");
                    }
                    match page {
                        Page::Branches | Page::Remotes | Page::Tags => self.refs(ui, cx, page),
                        Page::Stashes => self.stashes(ui, cx),
                        Page::Worktrees => self.trees(ui, cx),
                        Page::Save => self.save.draw(ui, cx),
                        Page::Create | Page::NewTag => self.create(ui, cx, page),
                        Page::Add => self.add(ui, cx),
                        Page::Detach => self.blocker(ui, cx),
                    }
                })
            })
            .inner;
        if close
            || dismiss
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
                Request::Save { .. } => self.save.message.clear(),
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
    let edit = TextEdit::singleline(value)
        .hint_text(hint)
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
