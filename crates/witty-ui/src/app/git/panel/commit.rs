//! Structured presentation of a complete Git fuller header. A partial patch or unknown
//! envelope stays with the raw viewer, including the original copy action.
use super::super::{diff::Patch, icons::Icon};
use super::{Action, ChromeColors, Intent, View, detail, graph};
use crate::hover::Hover as _;
use egui::{Frame, Label, RichText, Ui};
use witty_protocol::{GitRefKind, GitSnapshot, review::Comparison};

pub(super) struct Summary<'a> {
    author: (&'a str, &'a str),
    committer: (&'a str, &'a str),
    subject: &'a str,
    message: &'a str,
    stat: &'a str,
}

impl<'a> Summary<'a> {
    pub(super) fn parse(header: &'a str) -> Option<Self> {
        let (envelope, body) = header.split_once("\n\n")?;
        let value = |key: &str| {
            envelope
                .lines()
                .find_map(|line| line.strip_prefix(key).map(str::trim))
        };
        let (message, stat) = body
            .split_once("\n---\n")
            .or_else(|| {
                body.trim_end()
                    .rsplit_once("\n\n")
                    .filter(|(_, s)| s.contains(" changed"))
            })
            .unwrap_or((body, ""));
        let (subject, message) = message
            .trim_start()
            .split_once('\n')
            .unwrap_or((message, ""));
        Some(Self {
            author: (value("Author:")?, value("AuthorDate:")?),
            committer: (value("Commit:")?, value("CommitDate:")?),
            subject: subject.trim(),
            message,
            stat: stat.trim_end(),
        })
    }

    pub(super) fn count(&self) -> Option<usize> {
        let line = self.stat.lines().next_back()?;
        let (n, tail) = line.trim().split_once(' ')?;
        (tail.starts_with("file changed") || tail.starts_with("files changed"))
            .then(|| n.parse().ok())?
    }

    pub(super) fn footer(
        &self,
        ui: &mut Ui,
        view: &View,
        data: &GitSnapshot,
        range: &Comparison,
        c: &ChromeColors,
        patch: &Patch,
    ) -> (Option<Action>, bool) {
        let at = &range.to;
        let key = ui.scope_id().with(("commit-patch", at.as_str()));
        let mut raw = ui.data(|d| d.get_temp(key).unwrap_or(false));
        let mut action = None;
        egui::Panel::bottom("revision-actions")
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(c.git_panel)
                    .inner_margin(egui::Margin::symmetric(8, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    if self.stats(ui, c) {
                        action = Some(Action::Review(Intent::Files(range.clone())));
                    }
                    let gap = (ui.available_size_before_wrap().x
                        - if detail::find_commit(view, data, at)
                            .is_some_and(|m| m.parents.len() > 1)
                        {
                            365.
                        } else {
                            285.
                        })
                    .max(0.);
                    if gap > 0. {
                        ui.add_space(gap);
                    }
                    action = detail::history_actions(ui, view, data, range).or(action.take());
                    if ui
                        .add(egui::Button::new("Full patch").selected(raw))
                        .clicked()
                    {
                        raw = !raw;
                        ui.data_mut(|d| d.insert_temp(key, raw));
                    }
                    if ui.button("Copy patch").clicked() {
                        patch.copy(ui);
                    }
                });
            });
        (action, raw)
    }

    pub(super) fn body(
        &self,
        ui: &mut Ui,
        view: &View,
        data: &GitSnapshot,
        at: &witty_protocol::review::Oid,
        c: &ChromeColors,
    ) -> Option<Action> {
        let mut action = None;
        egui::ScrollArea::vertical()
            .id_salt(("commit", at))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.;
                ui.set_max_width(ui.available_width().min(710.));
                decorations(ui, view, data, at, c);
                ui.add(
                    Label::new(
                        RichText::new(self.subject)
                            .font(crate::chrome::medium(16.))
                            .color(c.strong),
                    )
                    .wrap()
                    .selectable(true),
                );
                person(ui, "Author", self.author, c);
                if self.committer != self.author {
                    person(ui, "Committer", self.committer, c);
                }
                if !self.message.trim().is_empty() {
                    let body = self
                        .message
                        .lines()
                        .map(|s| s.strip_prefix("    ").unwrap_or(s))
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.add(Label::new(body.trim()).wrap().selectable(true));
                }
                if let Some(m) =
                    detail::find_commit(view, data, at).filter(|m| !m.parents.is_empty())
                {
                    ui.horizontal_wrapped(|ui| {
                        ui.weak(if m.parents.len() == 1 {
                            "Parent"
                        } else {
                            "Parents"
                        });
                        for parent in &m.parents {
                            if ui
                                .link(detail::short(parent))
                                .hover_text(parent.as_str())
                                .clicked()
                            {
                                action = Some(Action::Review(Intent::Inspect(parent.clone())));
                            }
                        }
                    });
                }
                if !self.stat.is_empty() {
                    ui.collapsing("File statistics", |ui| ui.monospace(self.stat));
                }
            });
        action
    }

    fn stats(&self, ui: &mut Ui, c: &ChromeColors) -> bool {
        let Some(count) = self.count() else {
            return ui.button("Inspect changes").clicked();
        };
        let title = if count == 1 {
            "1 file changed".into()
        } else {
            format!("{count} files changed")
        };
        let mut clicked = ui.button(title).hover_text("Inspect changes").clicked();
        for part in self
            .stat
            .lines()
            .next_back()
            .unwrap_or_default()
            .split(", ")
            .skip(1)
        {
            if let Some((n, kind)) = part.split_once(' ') {
                let (ink, sign) = if kind.starts_with("insertion") {
                    (c.status_text.done, "+")
                } else if kind.starts_with("deletion") {
                    (c.error_text, "−")
                } else {
                    continue;
                };
                clicked |= ui
                    .add(
                        Label::new(RichText::new(format!("{sign}{n}")).color(ink))
                            .sense(egui::Sense::click()),
                    )
                    .hover_text(part)
                    .clicked();
            }
        }
        clicked
    }
}

fn person(ui: &mut Ui, role: &str, (name, date): (&str, &str), c: &ChromeColors) {
    let short = name.split_once(" <").map_or(name, |(n, _)| n);
    ui.horizontal_wrapped(|ui| {
        ui.weak(role);
        ui.menu_button(short, |ui| {
            ui.add(Label::new(name).wrap().selectable(true));
            ui.add(Label::new(date).selectable(true));
        })
        .response
        .hover_text(name);
        let day = date
            .get(..16)
            .filter(|_| date.as_bytes().get(10) == Some(&b'T'));
        let label = day.map_or_else(|| date.to_owned(), |s| s.replace('T', " "));
        ui.colored_label(c.dim, label).hover_text(date);
    });
}

/// Decorations are comma-space separated. A comma alone is valid inside a ref.
pub(in crate::app::git) fn refs(
    ui: &mut Ui,
    data: &GitSnapshot,
    names: &str,
    lane: u8,
    c: &ChromeColors,
    default: Option<super::super::hosting::DefaultBranch<'_>>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(5., 4.);
        for name in names.split(", ").filter(|n| !n.is_empty()) {
            let (icon, label, fill, ink) = if let Some(tag) = name.strip_prefix("tag: ") {
                let (fill, ink) = graph::lane_colors(c, lane);
                (Some(Icon::Tag), tag, ink, fill)
            } else if default.is_some_and(|d| d.matches(name)) {
                let (fill, ink) = graph::lane_colors(c, lane);
                (Some(Icon::Star), name, fill, ink)
            } else if name == "HEAD" {
                let (fill, ink) = graph::lane_colors(c, lane);
                (None, name, fill, ink)
            } else if data
                .references
                .iter()
                .any(|r| r.kind == GitRefKind::RemoteBranch && r.name.as_str() == name)
            {
                (Some(Icon::Remote), name, c.button, c.text)
            } else {
                (Some(Icon::Branch), name, c.active, c.text)
            };
            let pad = if icon.is_some() { 26. } else { 7. };
            let width = ui.max_rect().width().max(50.);
            let font = egui::FontId::proportional(12.);
            let galley = ui
                .painter()
                .layout(label.to_owned(), font, ink, width - pad - 7.);
            let (rect, r) = ui.allocate_exact_size(
                egui::vec2(galley.size().x + pad + 7., (galley.size().y + 4.).max(21.)),
                egui::Sense::hover(),
            );
            graph::chip_background(ui, rect, fill, ink, icon);
            if let Some(glyph) = icon {
                glyph.paint(ui, rect.left_center() + egui::vec2(13., 0.), ink);
            }
            crate::line_text::place(
                ui.painter(),
                galley,
                rect.left() + pad,
                rect.center().y,
                ink,
            );
            if ui.layer_id().order != egui::Order::Tooltip {
                r.hover_ui(|ui| {
                    if matches!(icon, Some(Icon::Star)) {
                        ui.weak("Default branch");
                    }
                    ui.label(name);
                });
            }
        }
    });
}

fn decorations(
    ui: &mut Ui,
    view: &View,
    data: &GitSnapshot,
    at: &witty_protocol::review::Oid,
    c: &ChromeColors,
) {
    let commit = detail::find_commit(view, data, at);
    if let Some(m) = commit.filter(|m| !m.refs.is_empty()) {
        let (commits, lanes) = view
            .review
            .page
            .as_ref()
            .map_or((&data.commits, &data.graph), |p| (&p.commits, &p.graph));
        let color = commits
            .iter()
            .position(|x| x.oid == *at)
            .and_then(|i| lanes.lanes.get(i))
            .map_or(0, |l| l.color);
        refs(
            ui,
            data,
            &m.refs,
            color,
            c,
            view.hosting.default_branch(data),
        );
    }
}
