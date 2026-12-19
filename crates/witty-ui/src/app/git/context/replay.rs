//! Commands on a pair of revisions. Never infer a range from neighboring graph rows.
use super::{Action, Comparison, Context, GitCommit, Oid, Review, State, Ui, clicked};
use witty_protocol::write::{integration::MAX_SEQUENCE, recovery::Source};

/// Walk the first-parent chain on the current page. Missing or filtered parents
/// cannot silently turn an incomplete list into a different cherry-pick.
pub(in crate::app::git) fn sequence(
    commits: &[GitCommit],
    from: &Oid,
    to: &Oid,
) -> Option<Vec<Oid>> {
    let mut targets = Vec::new();
    let mut cursor = to;
    while cursor != from {
        if targets.len() >= MAX_SEQUENCE {
            return None;
        }
        let commit = commits.iter().find(|c| c.oid == *cursor)?;
        targets.push(cursor.clone());
        cursor = commit.parents.first()?;
    }
    targets.reverse();
    (!targets.is_empty()).then_some(targets)
}

/// While comparing, keep commands scoped to the two highlighted endpoints.
pub(in crate::app::git) fn pair(
    ui: &mut Ui,
    state: &mut State,
    cx: &Context<'_>,
    from: &Oid,
    to: &Oid,
    commits: &[GitCommit],
) -> Option<Action> {
    let mut action = None;
    if !state.active() {
        if clicked(ui, "Save commit range as patch…") {
            state.recovery.export(
                cx,
                Source::Range(Comparison {
                    from: Some(from.clone()),
                    to: to.clone(),
                    merge_base: false,
                }),
            );
        }
        if !cx.data.bare && cx.data.head.is_some() && cx.data.ongoing.is_none() {
            ui.separator();
            if !state.integration.dirty() {
                if ui
                    .button("Cherry-pick…")
                    .on_hover_text("Review the two highlighted commits in comparison order.")
                    .clicked()
                {
                    state
                        .integration
                        .cherry_pick(vec![from.clone(), to.clone()]);
                    ui.close();
                }
                let targets = sequence(commits, from, to);
                if ui.add_enabled(targets.is_some(),egui::Button::new("Cherry-pick range…"))
                    .on_hover_text("First-parent commits after From through To, oldest first.")
                    .on_disabled_hover_text("Choose up to 64 commits on a first-parent path in this page, with the older commit first.")
                    .clicked() {
                    state.integration.cherry_pick(targets?);
                    ui.close();
                }
            }
            let first = commits
                .iter()
                .rev()
                .find(|c| &c.oid == from || &c.oid == to);
            if !state.rewrite.dirty()
                && let Some(first) = first
                && ui
                    .button("Drop…")
                    .on_hover_text(
                        "Review dropping only the two highlighted commits on this branch.",
                    )
                    .clicked()
            {
                action = Some(
                    state
                        .rewrite
                        .drop_commits(cx, first, vec![from.clone(), to.clone()])
                        .into(),
                );
                ui.close();
            }
            ui.separator();
        }
    }
    if clicked(ui, "Reverse comparison") {
        action = Some(Action::Review(Review::Files(Comparison {
            from: Some(to.clone()),
            to: from.clone(),
            merge_base: false,
        })));
    }
    if clicked(ui, "View full diff") {
        action = Some(Action::Review(Review::Range(Comparison {
            from: Some(from.clone()),
            to: to.clone(),
            merge_base: false,
        })));
    }
    ui.separator();
    if super::copy_button(ui, "Copy both commit IDs", false) {
        copy_commits(ui, commits, &[from, to], false);
    }
    if super::copy_button(ui, "Copy both commit summaries", true) {
        copy_commits(ui, commits, &[from, to], true);
    }
    action
}

pub(in crate::app::git) fn copy_commits(ui: &Ui, commits: &[GitCommit], ids: &[&Oid], full: bool) {
    let values = ids
        .iter()
        .map(|&id| {
            if full && let Some(m) = commits.iter().find(|m| &m.oid == id) {
                return format!("{id}\n{} · {}\n{}", m.author, m.date, m.subject);
            }
            id.to_string()
        })
        .collect::<Vec<_>>();
    ui.ctx()
        .copy_text(values.join(if full { "\n\n" } else { "\n" }));
}
