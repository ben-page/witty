//! The graph owns the selection. These tabs change only what is read for that revision.
use super::super::{
    explore,
    review::{Detail, Inspector},
};
use super::{Action, ChromeColors, Intent, View, detail, write};
use egui::{Label, Panel, RichText, Stroke, Ui};
use witty_protocol::{
    GitQuery, TabId,
    review::{
        Comparison, Oid,
        explore::{Page, Request},
    },
};

fn tabs(ui: &mut Ui, view: &View, at: &Oid, c: &ChromeColors) -> Option<Action> {
    let current = view.review.inspector();
    let mut action = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.;
        for (mode, title) in [
            (Inspector::Commit, "Commit"),
            (Inspector::Changes, "Changes"),
            (Inspector::Tree, "File Tree"),
        ] {
            let active = mode == current;
            let label =
                RichText::new(title)
                    .size(14.)
                    .color(if active { c.link_text } else { c.text });
            let r = ui.add(egui::Button::new(label).frame(false));
            if active {
                ui.painter()
                    .hline(r.rect.x_range(), r.rect.bottom(), Stroke::new(2., c.accent));
            }
            if r.clicked()
                && !(active
                    && mode == Inspector::Changes
                    && matches!(view.review.here.detail, Some(Detail::Explore(_))))
            {
                let intent = if mode == Inspector::Changes
                    && let Some(Detail::Compare { range, .. }) = &view.review.here.detail
                {
                    Intent::Files(range.clone())
                } else {
                    mode.open(at.clone())
                };
                action = Some(Action::Review(intent));
            }
        }
    });
    if let Some((from, to)) = view.review.pair() {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Swap")
                    .on_hover_text("Reverse comparison")
                    .clicked()
                {
                    action = Some(Action::Review(Intent::Files(Comparison {
                        from: Some(to.clone()),
                        to: from.clone(),
                        merge_base: false,
                    })));
                }
                ui.vertical(|ui| {
                    revision(ui, view, from, Some(("From", c.error_text)), c);
                    revision(ui, view, to, Some(("To", c.status_text.done)), c);
                });
            });
        });
    } else if current != Inspector::Commit {
        revision(ui, view, at, None, c);
    }
    ui.separator();
    action
}

fn revision(
    ui: &mut Ui,
    view: &View,
    at: &Oid,
    side: Option<(&str, egui::Color32)>,
    c: &ChromeColors,
) {
    let Some(board) = view.board.as_ref() else {
        return;
    };
    ui.horizontal(|ui| {
        if let Some((label, color)) = side {
            ui.add_sized([40., 18.], Label::new(RichText::new(label).color(color)));
        }
        if ui
            .link(RichText::new(detail::short(at)).monospace())
            .on_hover_text(format!("Copy commit ID\n{at}"))
            .clicked()
        {
            ui.ctx().copy_text(at.to_string());
        }
        if let Some(m) = detail::find_commit(view, &board.data, at) {
            let summary = [m.author.as_str(), m.date.as_str(), m.subject.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("   ·   ");
            ui.add(Label::new(RichText::new(&summary).color(c.strong)).truncate())
                .on_hover_text(summary);
        }
    });
}

pub(super) fn draw(
    ui: &mut Ui,
    view: &mut View,
    choice: Option<&GitQuery>,
    c: &ChromeColors,
    tab: TabId,
    state: &mut write::State,
) -> Option<Action> {
    let Some(at) = view.review.here.commit.as_ref() else {
        return detail::draw(ui, view, choice, c, tab, state);
    };
    let mut action = if view.page() == witty_protocol::GitPageView::Browser {
        None
    } else {
        tabs(ui, view, at, c)
    };
    let path = match choice {
        Some(GitQuery::Compare(p)) => p.path,
        Some(GitQuery::Explore(q)) => match q.as_ref() {
            Request::Content { path, .. } => Some(*path),
            _ => None,
        },
        _ => None,
    };
    let width = ui.available_width();
    let review = &mut view.review;
    let bare = view.board.as_ref()?.data.bare;
    let listing = review
        .listing
        .as_deref()
        .or(review.explorer.as_deref())
        .filter(|p| !matches!(p, Page::Content(_)));
    if let Some(list) = listing
        && (width >= 540. || path.is_none())
    {
        let draw = |ui: &mut Ui| {
            explore::draw(ui, list, c, bare, &mut review.paths, review.list_id, path)
                .map(Action::Review)
        };
        let picked = if width >= 540. {
            Panel::left(("history-files", tab))
                .default_size(254.)
                .size_range(180. ..=width * 0.46)
                .resizable(true)
                .frame(super::frame(c, c.field).inner_margin(5.))
                .show(ui, draw)
                .inner
        } else {
            ui.scope(draw).inner
        };
        action = picked.or(action);
        if path.is_none() {
            if width >= 540. {
                ui.centered_and_justified(|ui| ui.weak("Select a file to preview it"));
            }
            return action;
        }
        let preview = egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 10,
                ..Default::default()
            })
            .show(ui, |ui| detail::draw(ui, view, choice, c, tab, state));
        return preview.inner.or(action);
    }
    detail::draw(ui, view, choice, c, tab, state).or(action)
}

fn caption(ui: &mut Ui, text: &str, c: &ChromeColors) {
    ui.allocate_ui_with_layout(
        egui::vec2(82., 18.),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.colored_label(c.dim, text);
        },
    );
}

/// A complete "git show --format=fuller --stat" has a separate envelope, indented
/// message and optional diffstat. Unrecognized or incomplete output uses the raw viewer.
pub(super) fn metadata(
    ui: &mut Ui,
    view: &View,
    at: &Oid,
    header: &str,
    c: &ChromeColors,
    action: &mut Option<Action>,
) -> Option<()> {
    let (envelope, body) = header.split_once("\n\n")?;
    let value = |key: &str| {
        envelope
            .lines()
            .find_map(|line| line.strip_prefix(key).map(str::trim))
    };
    let people = [
        ("Author", value("Author:")?, value("AuthorDate:")?),
        ("Committer", value("Commit:")?, value("CommitDate:")?),
    ];
    let (message, stat) = body
        .split_once("\n---\n")
        .or_else(|| body.trim_end().rsplit_once("\n\n"))
        .unwrap_or((body, ""));
    let data = &view.board.as_ref()?.data;
    let commit = detail::find_commit(view, data, at);

    let mut raw = ui.data_mut(|d| {
        d.get_temp(egui::Id::unique(("commit-patch", at.as_str())))
            .unwrap_or(false)
    });
    ui.horizontal_wrapped(|ui| {
        if ui
            .link(RichText::new(at.as_str()).monospace())
            .on_hover_text("Copy commit ID")
            .clicked()
        {
            ui.ctx().copy_text(at.to_string());
        }
        if ui.toggle_value(&mut raw, "Full patch").changed() {
            ui.data_mut(|d| d.insert_temp(egui::Id::unique(("commit-patch", at.as_str())), raw));
        }
    });
    if raw {
        return None;
    }
    egui::ScrollArea::vertical()
        .id_salt(("commit", at))
        .show(ui, |ui| {
            for (heading, name, date) in people {
                ui.horizontal_wrapped(|ui| {
                    caption(ui, heading, c);
                    ui.colored_label(c.strong, name);
                    ui.label(RichText::new(date).size(12.).color(c.dim));
                });
            }
            if let Some(m) = commit {
                if !m.parents.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        caption(ui, "Parents", c);
                        for parent in &m.parents {
                            if ui
                                .link(detail::short(parent))
                                .on_hover_text(parent.as_str())
                                .clicked()
                            {
                                *action = Some(Action::Review(Intent::Inspect(parent.clone())));
                            }
                        }
                    });
                }
                if !m.refs.is_empty() {
                    ui.label(
                        RichText::new(m.refs.as_str())
                            .background_color(c.active)
                            .color(c.link_text),
                    );
                }
            }
            let body = message
                .lines()
                .skip(1)
                .map(|s| s.strip_prefix("    ").unwrap_or(s))
                .collect::<Vec<_>>()
                .join("\n");
            if !body.trim().is_empty() {
                ui.separator();
                ui.label(body.trim());
            }
            if !stat.trim().is_empty() {
                ui.separator();
                let summary = stat.trim().lines().next_back().unwrap_or("Changed files");
                ui.collapsing(summary, |ui| {
                    ui.monospace(stat.trim_end());
                    if ui.button("Inspect changes").clicked() {
                        *action = Some(Action::Review(Intent::Files(Comparison::commit(
                            at.clone(),
                        ))));
                    }
                });
            }
        });
    Some(())
}
