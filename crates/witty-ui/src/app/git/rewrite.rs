//! Toolbar editor for interactive rebase. The `draft` preserves messages with
//! each row. The `tests` exercise suggestions, validation and a narrow dialog.
mod draft;
#[cfg(test)]
mod tests;

use super::write::{self, Context, Intent};
use crate::chrome;
use crate::hover::Hover as _;
use draft::{Draft, Row};
use egui::{Button, ComboBox, TextEdit, Ui};
use witty_protocol::{
    GitRefKind,
    review::Oid,
    write::rewrite::{Action, Details, MESSAGE_BYTES, Request},
};

#[derive(Default)]
pub(super) struct State {
    open: bool,
    generation: u64,
    recheck: Option<u64>,
    branch: String,
    first: Option<Oid>,
    quick: Option<(Action, Vec<Oid>)>,
    quick_issue: Option<&'static str>,
    draft: Option<Draft>,
    suggested: Option<usize>,
    discard: bool,
}

impl State {
    pub(super) fn button(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        if self.dirty() && !cx.data.bare && ui.button("Resume interactive rebase…").clicked() {
            self.open = true;
            ui.close();
        }
        None
    }

    pub(super) fn start(&mut self, cx: &Context<'_>, at: &Oid) -> Intent {
        self.reset();
        self.open = true;
        self.generation = cx.generation;
        cx.data.branch.as_str().clone_into(&mut self.branch);
        self.first = Some(at.clone());
        Intent::Rewrite(Request::Inspect(at.clone()))
    }

    pub(super) fn drop_commits(
        &mut self,
        cx: &Context<'_>,
        first: &witty_protocol::GitCommit,
        drops: Vec<Oid>,
    ) -> Intent {
        // Include one unchanged predecessor if the selection reaches the tip.
        // The replay plan always needs at least one retained commit.
        let reaches_tip = cx.data.head.as_ref().is_some_and(|h| drops.contains(h));
        let start = if reaches_tip {
            first.parents.first().unwrap_or(&first.oid)
        } else {
            &first.oid
        };
        let inspect = self.start(cx, start);
        self.quick = Some((Action::Drop, drops));
        inspect
    }

    pub(super) fn quick_action(
        &mut self,
        cx: &Context<'_>,
        commit: &witty_protocol::GitCommit,
        action: Action,
    ) -> Intent {
        if action == Action::Drop {
            return self.drop_commits(cx, commit, vec![commit.oid.clone()]);
        }
        let first = if matches!(action, Action::Fixup | Action::Squash) {
            commit.parents.first().unwrap_or(&commit.oid)
        } else {
            &commit.oid
        };
        let inspect = self.start(cx, first);
        self.quick = Some((action, vec![commit.oid.clone()]));
        inspect
    }

    pub(super) fn active(&self) -> bool {
        self.open
    }

    pub(super) fn dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::dirty)
    }

    pub(super) fn reset(&mut self) {
        self.recheck = None;
        if self.dirty() {
            self.open = false;
            self.discard = false;
        } else {
            *self = Self::default();
        }
    }

    pub(super) fn details(&mut self, _: u64, details: &Details) {
        if let Some(generation) = self.recheck.take() {
            if self.draft.as_ref().is_some_and(|d| d.original == *details) {
                self.generation = generation;
            }
            return;
        }
        if self.open && details.commits.first().map(|c| &c.oid) == self.first.as_ref() {
            let mut draft = Draft::new(details);
            self.quick_issue = None;
            if let Some((action, ids)) = self.quick.take()
                && !draft.preselect(action, &ids)
            {
                self.quick_issue = Some(
                    "The selected commits cannot be edited in this range. Choose a linear segment of the current branch.",
                );
            }
            self.draft = Some(draft);
            self.suggested = None;
        }
    }

    pub(super) fn finished(&mut self, request: &Request, success: bool) {
        self.recheck = None;
        if success && matches!(request, Request::Start { .. }) {
            *self = Self::default();
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        if cx.data.ongoing.is_some() {
            // The conflict resolver or edit controls take precedence.
            self.reset();
            return None;
        }
        let (intent, dismiss) = ui
            .push_id(("rewrite", cx.tab), |ui| {
                write::modal(ui, "rewrite", cx.c, 820., |ui, footer| {
                    cx.heading(ui, "Interactive rebase");
                    if self.discard {
                        ui.label("Discard the edited order and commit messages?");
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Keep editing").clicked() {
                                self.discard = false;
                            }
                            if ui.button("Discard plan").clicked() {
                                *self = Self::default();
                            }
                        });
                        return None;
                    }
                    ui.weak(format!(
                        "{}   ·   {}",
                        cx.data.branch,
                        crate::home_path::shorten(&cx.data.root, cx.home)
                    ));
                    ui.add_space(8.);
                    let stale = self.generation != cx.generation;
                    if stale && let Some(inspect) = self.stale(ui, cx) {
                        return Some(inspect);
                    }
                    if self.draft.is_none() {
                        if stale {
                            ui.colored_label(
                                cx.c.warn_text,
                                "Repository refreshed. Close and reopen this action.",
                            );
                            return None;
                        }
                        return self.range(ui, cx);
                    }
                    self.editor(ui, cx, stale, footer)
                })
            })
            .inner;
        if dismiss {
            if self.dirty() {
                self.discard = !self.discard;
            } else {
                self.reset();
            }
        }
        intent
    }

    fn stale(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        let previous = self.draft.as_ref()?.original.commits.last()?;
        if cx.data.head.as_ref() == Some(&previous.oid) && self.branch == cx.data.branch.as_str() {
            ui.colored_label(
                cx.c.warn_text,
                "Refresh the range to keep editing this plan.",
            );
            if ui.button("Recheck commits").clicked() {
                self.recheck = Some(cx.generation);
                return Some(Intent::Rewrite(Request::Inspect(self.first.clone()?)));
            }
        } else {
            ui.colored_label(cx.c.warn_text, "The branch or its tip changed. Copy any messages you need, then close and start a new plan.");
        }
        None
    }

    fn range(&mut self, ui: &mut Ui, cx: &Context<'_>) -> Option<Intent> {
        ui.label("Choose the oldest commit to include, through the branch tip. Select a first-parent commit in History or choose one here.");
        let first = self.first.as_mut()?;
        ComboBox::from_label("First commit")
            .selected_text(short(first))
            .show_ui(ui, |ui| {
                for commit in &cx.data.commits {
                    let label = format!("{}  {}", short(&commit.oid), commit.subject);
                    ui.selectable_value(first, commit.oid.clone(), label);
                }
            });
        if let Some(commit) = cx.data.commits.iter().find(|c| c.oid == *first) {
            ui.label(commit.subject.as_str());
        }
        ui.weak("Up to 64 commits. Start with a clean working copy.");
        ui.button("Load commits")
            .clicked()
            .then(|| Intent::Rewrite(Request::Inspect(first.clone())))
    }

    fn editor(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        stale: bool,
        footer: &mut write::Footer<'_>,
    ) -> Option<Intent> {
        let draft = self.draft.as_mut()?;
        if let Some(issue) = self.quick_issue {
            ui.colored_label(cx.c.warn_text, issue);
            return None;
        }
        destination(ui, cx, draft);
        let change = ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} commits   ·   oldest first", draft.rows.len()));
            if !draft.merges && ui.button("Autosquash")
                .hover_text("Move matching fixup!, squash! and amend! commits beside their targets.")
                .clicked() {
                self.suggested = Some(draft.autosquash());
            }
            !draft.dirty() && ui.button("Change range").clicked()
        }).inner;
        if change {
            self.draft = None;
            return None;
        }
        if draft.merges {
            ui.weak("Merge topology is locked. Edit or reword individual non-merge commits.");
        } else if let Some(count) = self.suggested {
            ui.weak(format!(
                "Matched {count} commits. Unmatched or ambiguous subjects keep their actions."
            ));
        }
        rows(ui, cx, draft);
        ui.add_space(8.);
        ui.weak("Edit pauses for manual changes. Squash replaces the combined message. Fixup keeps the preceding message.");
        if stale {
            return None;
        }
        match draft.request() {
            Ok(request) => {
                footer.review("Review rebase", Some(Intent::Rewrite(request)));
                None
            }
            Err(error) => {
                ui.colored_label(cx.c.warn_text, error);
                None
            }
        }
    }
}

fn short(id: &Oid) -> &str {
    id.get(..10).unwrap_or(id)
}

fn destination(ui: &mut Ui, cx: &Context<'_>, draft: &mut Draft) {
    let original = draft.original.base.as_ref().map_or("Root", short);
    let default = format!("Original base   ·   {original}");
    let active = draft
        .onto
        .as_ref()
        .map_or_else(|| default.clone(), |id| short(id).to_owned());
    ComboBox::from_label("Replay onto")
        .selected_text(active)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut draft.onto, None, &default);
            for reference in &cx.data.references {
                if matches!(
                    reference.kind,
                    GitRefKind::Branch | GitRefKind::RemoteBranch | GitRefKind::Tag
                ) && let Some(oid) = &reference.oid
                    && !draft.rows.iter().any(|c| c.commit.oid == *oid)
                {
                    let label = format!("{}   ·   {}", reference.name, short(oid));
                    ui.selectable_value(&mut draft.onto, Some(oid.clone()), label);
                }
            }
        });
}

fn rows(ui: &mut Ui, cx: &Context<'_>, draft: &mut Draft) {
    let n = draft.rows.len();
    let mut shift = None;
    let mut previous = String::new();
    for (i, row) in draft.rows.iter_mut().enumerate() {
        ui.add_space(8.);
        ui.push_id(row.commit.oid.as_str().to_owned(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if !draft.merges {
                    if ui
                        .add_enabled(i > 0, Button::new("↑"))
                        .hover_text("Move earlier")
                        .clicked()
                    {
                        shift = Some((i, i - 1));
                    }
                    if ui
                        .add_enabled(i + 1 < n, Button::new("↓"))
                        .hover_text("Move later")
                        .clicked()
                    {
                        shift = Some((i, i + 1));
                    }
                }
                if let [first, second] = &row.commit.parents[..] {
                    ui.strong(format!("Merge {} + {}", short(first), short(second)));
                } else {
                    choice(ui, row, draft.merges);
                }
                ui.monospace(short(&row.commit.oid));
                if row.action == Action::Drop {
                    ui.label(egui::RichText::new(row.subject()).strikethrough());
                } else {
                    ui.label(row.subject())
                        .hover_text(row.commit.message.as_str());
                }
            });
            if row.action == Action::Reword {
                message(ui, cx, &mut row.reword);
            } else if row.action == Action::Squash {
                let mut body = row.combined(&previous);
                if message(ui, cx, &mut body) {
                    row.squash = Some(body);
                }
            }
            row.result(&mut previous);
        });
    }
    if let Some((a, b)) = shift {
        draft.rows.swap(a, b);
    }
}

fn choice(ui: &mut Ui, row: &mut Row, merges: bool) {
    use Action::{Drop, Edit, Fixup, Pick, Reword, Squash};
    ComboBox::from_id_salt("choice")
        .selected_text(format!("{:?}", row.action))
        .show_ui(ui, |ui| {
            for action in [Pick, Edit, Reword, Squash, Fixup, Drop] {
                if !merges || matches!(action, Pick | Edit | Reword) {
                    ui.selectable_value(&mut row.action, action, format!("{action:?}"));
                }
            }
        });
}

fn message(ui: &mut Ui, cx: &Context<'_>, body: &mut String) -> bool {
    let edit = TextEdit::multiline(body)
        .hint_text("New commit message")
        .desired_rows(3)
        .desired_width(ui.available_width())
        .char_limit(MESSAGE_BYTES + 1);
    chrome::text_field(ui, cx.c, edit).changed()
}
