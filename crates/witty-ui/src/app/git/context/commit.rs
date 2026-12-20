//! A graph row can have several names. Each submenu keeps its own snapshot row,
//! even when a branch and a tag have the same spelling and point to one commit.
use super::super::icons::Icon;
use super::{
    Action, Comparison, Context, GitCommit, GitRefKind, Intent, Menu, Oid, Review, State, Ui,
    clicked, copy_button, graph, refs, submenu,
};
use witty_protocol::write::{recovery::Source, rewrite::Action as Edit};

pub(in crate::app::git) fn commit(
    ui: &mut Ui,
    state: &mut State,
    cx: &Context<'_>,
    commit: &GitCommit,
    input: graph::Input<'_>,
    picker: &mut graph::Picker,
) -> Option<Action> {
    let id = &commit.oid;
    let mut menu = Menu {
        cx,
        state,
        action: None,
    };
    let open_ref = menu.names(ui, id, input, picker);
    if let Some(full) = super::copy_key(ui) {
        if !full && let Some(row) = open_ref {
            ui.ctx()
                .copy_text(cx.data.references[row as usize].name.to_string());
        } else {
            super::copy_commits(ui, std::slice::from_ref(commit), &[id], full);
        }
        ui.close();
    }
    if !menu.state.active() {
        menu.revision(ui, id, Some(commit));
        if clicked(ui, "Save commit as patch…") {
            let source = if commit.parents.len() > 1 {
                Source::Range(Comparison {
                    from: commit.parents.first().cloned(),
                    to: id.clone(),
                    merge_base: false,
                })
            } else {
                Source::Commit(id.clone())
            };
            menu.state.recovery.export(cx, source);
        }
        ui.separator();
    }
    if clicked(ui, "Inspect commit") {
        menu.send(Intent::Review(Review::Inspect(id.clone())));
    }
    if clicked(ui, "Changed files") {
        menu.send(Intent::Review(Review::Files(Comparison::commit(
            id.clone(),
        ))));
    }
    if commit.parents.len() > 1
        && let Some(range) = graph::parent_comparison(ui, commit)
    {
        menu.send(Intent::Review(Review::Range(range)));
        ui.close();
    }
    menu.browse(ui, id, input.marked);
    ui.separator();
    if copy_button(ui, "Copy commit SHA", false) {
        ui.ctx().copy_text(id.to_string());
    }
    if copy_button(ui, "Copy commit info", true) {
        super::copy_commits(ui, std::slice::from_ref(commit), &[id], true);
    }
    menu.action
}

impl Menu<'_, '_> {
    fn names(
        &mut self,
        ui: &mut Ui,
        id: &Oid,
        input: graph::Input<'_>,
        picker: &mut graph::Picker,
    ) -> Option<u32> {
        let mut open = None;

        let data = self.cx.data;
        let matches = (0u32..).zip(&data.references).filter(|(_, r)| {
            r.oid.as_ref() == Some(id)
                && matches!(
                    r.kind,
                    GitRefKind::Branch | GitRefKind::RemoteBranch | GitRefKind::Tag
                )
        });
        let mut counts = std::collections::HashMap::new();
        for (_, r) in matches.clone() {
            *counts.entry(r.name.as_str()).or_insert(0) += 1;
        }
        for (row, r) in matches {
            let kind = match r.kind {
                GitRefKind::Branch => "Branch",
                GitRefKind::RemoteBranch => "Remote branch",
                GitRefKind::Tag => "Tag",
                GitRefKind::Remote | GitRefKind::Stash => continue,
            };

            let label = if counts[r.name.as_str()] > 1 {
                std::borrow::Cow::Owned(format!("{} ({})", r.name, kind.to_lowercase()))
            } else {
                std::borrow::Cow::Borrowed(r.name.as_str())
            };
            submenu(ui, self.cx, &label, |ui| {
                open = Some(row);
                ui.weak(format!("{kind}  ·  {}", r.name));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.;
                    picker.pin_button(ui, r);
                    if Icon::Filter
                        .menu_button(ui, "Filter history from here", false)
                        .clicked()
                    {
                        let mut q = input.request();
                        q.at = Some(id.clone());
                        q.offset = 0;
                        self.send(Intent::Review(Review::History(q)));
                    }
                    if Icon::Inspect
                        .menu_button(ui, "Inspect commit", false)
                        .clicked()
                    {
                        self.send(Intent::Review(Review::Inspect(id.clone())));
                    }
                });
                if self.state.active() {
                    refs::copy_name(ui, r);
                } else {
                    ui.separator();
                    self.named(ui, row, true);
                }
            });
        }
        if !counts.is_empty() {
            ui.separator();
        }
        open
    }

    pub(super) fn rebase(
        &mut self,
        ui: &mut Ui,
        cx: &Context<'_>,
        branch: &str,
        id: &Oid,
        commit: Option<&GitCommit>,
    ) {
        submenu(ui, cx, "Interactive rebase", |ui| {
            if clicked(ui, &format!("Interactively rebase {branch} from here…")) {
                self.action = Some(self.state.rewrite.start(cx, id).into());
            }
            let Some(commit) = commit.filter(|c| c.parents.len() < 2) else {
                return;
            };
            ui.separator();
            ui.weak("Quick actions");
            for (title, action) in [
                ("Reword…", Edit::Reword),
                ("Edit…", Edit::Edit),
                ("Squash into parent…", Edit::Squash),
                ("Fixup into parent…", Edit::Fixup),
                ("Drop…", Edit::Drop),
            ] {
                if commit.parents.is_empty()
                    && (matches!(action, Edit::Squash | Edit::Fixup)
                        || (action == Edit::Drop && cx.data.head.as_ref() == Some(id)))
                {
                    continue;
                }
                if clicked(ui, title) {
                    self.action = Some(self.state.rewrite.quick_action(cx, commit, action).into());
                }
            }
        });
    }
}
