//! The graph owns the selection. These tabs change only what is read for that revision.
use super::super::{
    explore,
    icons::Icon,
    review::{Detail, Inspector},
};
use super::{Action, ChromeColors, Intent, View, commit, detail, write};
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
    let count = change_count(view);
    egui::Frame::new()
        .fill(c.well)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let icons = ui.available_width() >= 362.;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.;
                for (mode, title, icon, width) in [
                    (Inspector::Commit, "Commit", Icon::Commit, 80.),
                    (Inspector::Changes, "Changes", Icon::Changes, 104.),
                    (Inspector::Tree, "File Tree", Icon::Tree, 78.),
                ] {
                    let active = mode == current;
                    let badge = if mode == Inspector::Changes {
                        count
                    } else {
                        None
                    };
                    let r = tab(ui, c, title, icons.then_some(icon), width, badge, active);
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
                if view.review.pair().is_none() {
                    ui.add_space((ui.available_size_before_wrap().x - 108.).max(0.));
                    ui.menu_button(
                        RichText::new(format!("{}  ▾", detail::short(at))).monospace(),
                        |ui| {
                            ui.add(
                                Label::new(RichText::new(at.as_str()).monospace())
                                    .wrap()
                                    .selectable(true),
                            );
                            if ui.button("Copy SHA").clicked() {
                                ui.ctx().copy_text(at.to_string());
                                ui.close();
                            }
                        },
                    )
                    .response
                    .on_hover_text(at.as_str());
                }
            });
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
    ui.add_space(3.);
    action
}

fn tab(
    ui: &mut Ui,
    c: &ChromeColors,
    title: &str,
    icon: Option<Icon>,
    width: f32,
    badge: Option<usize>,
    active: bool,
) -> egui::Response {
    let size = egui::vec2(width + if icon.is_some() { 21. } else { 0. }, 31.);
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
    r.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), active, title)
    });
    let (fill, edge, ink) = if active {
        (c.tab_active, c.tab_active_edge, c.tab_active_text)
    } else if r.hovered() || r.has_focus() {
        (c.tab_hover, c.tab_hover_edge, c.text)
    } else {
        (c.tab, c.tab_edge, c.text)
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        7.,
        fill,
        Stroke::new(
            1.,
            if r.has_focus() || active && r.hovered() {
                c.link_text
            } else {
                edge
            },
        ),
        egui::StrokeKind::Inside,
    );
    let mut pos = rect.left_center() + egui::vec2(10., 0.);
    if let Some(icon) = icon {
        icon.paint(ui, pos + egui::vec2(7., 0.), ink);
        pos.x += 21.;
    }
    let font = if active {
        crate::chrome::medium(13.5)
    } else {
        egui::FontId::proportional(13.5)
    };
    painter.text(pos, egui::Align2::LEFT_CENTER, title, font, ink);
    if let Some(n) = badge {
        let mid = rect.right_center() - egui::vec2(17., 0.);
        painter.rect_filled(
            egui::Rect::from_center_size(mid, egui::vec2(28., 18.)),
            8.,
            c.well,
        );
        painter.text(
            mid,
            egui::Align2::CENTER_CENTER,
            if n > 999 {
                "999+".into()
            } else {
                n.to_string()
            },
            egui::FontId::proportional(11.),
            c.text,
        );
    }
    r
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
        if side.is_some()
            && ui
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
        let panel = egui::Frame::new().fill(c.git_panel).inner_margin(8.);
        let picked = if width >= 540. {
            Panel::left(("history-files", tab))
                .default_size(254.)
                .size_range(180. ..=width * 0.46)
                .resizable(true)
                .frame(panel)
                .show(ui, draw)
                .inner
        } else {
            panel.show(ui, draw).inner
        };
        action = picked.or(action);
        if path.is_none() {
            if width >= 540. {
                ui.centered_and_justified(|ui| ui.weak("Select a file to preview it"));
            }
            return action;
        }
        let preview = egui::Frame::new()
            .inner_margin(if view.page() == witty_protocol::GitPageView::Browser {
                egui::Margin::same(8)
            } else {
                egui::Margin {
                    left: 10,
                    ..Default::default()
                }
            })
            .show(ui, |ui| detail::draw(ui, view, choice, c, tab, state));
        return preview.inner.or(action);
    }
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(14, 8))
        .show(ui, |ui| detail::draw(ui, view, choice, c, tab, state))
        .inner
        .or(action)
}

fn change_count(view: &View) -> Option<usize> {
    if view.review.here.detail.is_none() {
        let header = view.preview.as_ref()?.commit_header()?;
        return commit::Summary::parse(header)?.count();
    }
    match view
        .review
        .listing
        .as_deref()
        .or(view.review.explorer.as_deref())
    {
        Some(Page::Files(f)) if !f.more && !f.incomplete && f.page == 0 => Some(f.changes.len()),
        _ => None,
    }
}
