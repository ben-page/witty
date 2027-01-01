//! Repository identity stays on the left, with navigation and icon buttons at the right.
//! On narrow windows the More popup also contains the navigation lists.
use super::super::review::Review;
use super::{Action, ChromeColors, Intent, Navigation, Sidebar};
use crate::hover::Hover as _;
use egui::{Align, Id, Label, Layout, Response, RichText, Sense, Stroke, Ui, vec2};
use witty_protocol::{GitOpen, GitSnapshot, TabId};

pub(super) fn more_actions(ui: &mut Ui, data: &GitSnapshot, action: &mut Option<Action>) {
    if ui.button("Open Folder…").clicked() {
        *action = Some(Action::Open(GitOpen::Picker, false));
        ui.close();
    }
    if ui.button("Open in Another Tab").clicked() {
        *action = Some(Action::Open(GitOpen::Folder(data.root.clone()), true));
        ui.close();
    }
    if ui.button("New Terminal Here").clicked() {
        *action = Some(Action::Shell(data.root.clone()));
        ui.close();
    }
    if ui
        .button("Forget Repository")
        .hover_text("Ask for trust again for this repository and its linked worktrees")
        .clicked()
    {
        *action = Some(Action::Read(witty_protocol::GitQuery::Forget));
        ui.close();
    }
    if ui.button("Copy Path").clicked() {
        ui.ctx().copy_text(data.root.to_string());
        ui.close();
    }
}

fn summary(ui: &mut Ui, data: &GitSnapshot, c: &ChromeColors) {
    ui.spacing_mut().item_spacing.x = 8.;
    let folder = data.root.rsplit('/').next().unwrap_or(&data.root);
    ui.add(Label::new(RichText::new(format!("Viewing {folder}")).weak()).truncate())
        .hover_text(format!(
            "{}\nSelecting a worktree changes this view only.",
            data.root
        ));
    ui.add(
        Label::new(
            RichText::new(data.branch.as_str())
                .strong()
                .color(c.link_text),
        )
        .truncate(),
    )
    .hover_text(format!("{}\n{}", data.branch, data.root));
    if let Some(ongoing) = &data.ongoing {
        ui.colored_label(c.warn_text, ongoing.label());
    }
    if let Some(name) = &data.gone {
        ui.colored_label(c.warn_text,"Upstream gone").hover_text(format!("{name} no longer exists. Push to recreate it or choose another upstream in Manage → Branches."));
    }
    if let Some((upstream, ahead, behind)) = &data.upstream {
        let status = format!("{upstream}   ·   {ahead} ahead   {behind} behind");
        ui.add(Label::new(&status).truncate()).hover_text(status);
    }
}

fn fetch_status(data: &GitSnapshot) -> String {
    if data.fetch_unavailable {
        return "Automatic fetch paused. Could not load preferences.".into();
    }
    if !data
        .references
        .iter()
        .any(|r| r.kind == witty_protocol::GitRefKind::Remote)
    {
        return "No remote configured.".into();
    }
    if !data.fetch.effective().enabled {
        return "Automatic fetch is off.".into();
    }
    if data.fetch_failed {
        return "Automatic fetch failed. Witty will retry. Use Fetch to review the remote or sign in.".into();
    }
    match data.fetch_age {
        Some(0..60) => "Fetched less than a minute ago.".into(),
        Some(age) => format!("Last fetched {} min ago.", age / 60),
        None => format!(
            "Automatic fetch every {} min.",
            data.fetch.effective().minutes
        ),
    }
}

pub(super) struct Controls<'a> {
    pub wide: bool,
    pub busy: bool,
    pub blocked: bool,
    pub review: &'a Review,
    pub error: Option<&'a str>,
}

impl Controls<'_> {
    fn refresh(&self, ui: &mut Ui, nav: &Navigation<'_>) -> bool {
        let mut clicked = false;
        let data = nav.data;
        let refresh = icon(ui, nav.tab, Icon::Refresh, nav.c).hover_ui(|ui| {
            ui.label(fetch_status(data));
        });
        if refresh.clicked() {
            clicked = true;
        }
        if self.error.is_some() || data.incomplete || data.fetch_unavailable || data.fetch_failed {
            let mut text = fetch_status(data);
            if data.incomplete {
                text.push_str("\nSome repository entries could not be shown.");
            }
            if let Some(err) = self.error {
                text.push('\n');
                text.push_str(err);
            }
            text.push_str("\nClick to refresh.");
            if ui
                .button(RichText::new("!").strong().color(nav.c.warn_text))
                .hover_text(text)
                .clicked()
            {
                clicked = true;
            }
        }
        clicked
    }

    pub fn draw(
        &self,
        ui: &mut Ui,
        nav: &mut Navigation<'_>,
        state: &mut Sidebar,
        patch: &mut bool,
    ) -> Option<Action> {
        let mut action = None;
        let size = vec2(ui.available_width(), 26.);
        let browser = nav.page == witty_protocol::GitPageView::Browser;
        let mut separate = true;
        ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let more = icon(ui, nav.tab, Icon::More, nav.c);
            action = nav.popup(ui, state, &more, self.wide, self.blocked);
            if self.refresh(ui, nav) {
                action = Some(Action::Review(Intent::Refresh));
            }
            if !browser
                && size.x < super::COMPACT - 26.
                && !state.terminals
                && !state.hosting
                && ui
                    .button(if *patch { "Show list" } else { "Show diff" })
                    .clicked()
            {
                *patch = !*patch;
            }
            if size.x >= 625.0
                && let Some(t) = nav.source()
                && ui.button("Go to Terminal").clicked()
            {
                action = Some(Action::Focus(t));
            }
            if size.x > 340.0 || self.review.can_go(true) || self.review.can_go(false) {
                for (back, symbol) in [(false, Icon::Forward), (true, Icon::Back)] {
                    if ui
                        .add_enabled_ui(self.review.can_go(back), |ui| {
                            icon(ui, nav.tab, symbol, nav.c)
                        })
                        .inner
                        .clicked()
                    {
                        action = Some(Action::Review(if back {
                            Intent::Back
                        } else {
                            Intent::Forward
                        }));
                    }
                }
            }
            if !browser && size.x >= 680. {
                ui.separator();
                action = nav
                    .state
                    .transport(ui, nav.commands, self.blocked)
                    .or(action.take());
            }
            if self.busy {
                ui.spinner();
            }
            let room = ui.available_width();
            if room >= 180.0 && size.x >= 420.0 {
                separate = false;
                ui.allocate_ui_with_layout(
                    vec2(room, 26.),
                    Layout::left_to_right(Align::Center).with_main_wrap(true),
                    |ui| summary(ui, nav.data, nav.c),
                );
            }
        });
        if separate {
            ui.horizontal_wrapped(|ui| summary(ui, nav.data, nav.c));
        }
        if !browser && size.x < 680. {
            ui.allocate_ui_with_layout(
                size,
                Layout::right_to_left(Align::Center).with_main_wrap(true),
                |ui| {
                    action = nav
                        .state
                        .transport(ui, nav.commands, self.blocked)
                        .or(action.take());
                },
            );
        }

        action
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Back,
    Forward,
    Refresh,
    More,
}

fn icon(ui: &mut Ui, tab: TabId, symbol: Icon, c: &ChromeColors) -> Response {
    let label = match symbol {
        Icon::Back => "Back",
        Icon::Forward => "Forward",
        Icon::More => "More",
        Icon::Refresh => "Refresh",
    };
    let (_, rect) = ui.allocate_space(vec2(28.0, 26.0));
    let button = ui.interact(
        rect,
        Id::unique(("git-toolbar", tab, label)),
        Sense::click(),
    );
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    let style = ui.style().interact(&button);
    let painter = ui.painter();
    if button.hovered() || button.has_focus() || button.is_pointer_button_down_on() {
        painter.rect_filled(rect, 4.0, style.bg_fill);
    }
    if button.has_focus() {
        painter.rect_stroke(
            rect,
            4.0,
            Stroke::new(1.0, c.accent),
            egui::StrokeKind::Inside,
        );
    }
    let mid = rect.center();
    match symbol {
        Icon::Back | Icon::Forward => {
            let dir = if matches!(symbol, Icon::Back) {
                -1.
            } else {
                1.
            };
            let stroke = Stroke::new(1.5, if ui.is_enabled() { c.strong } else { c.dim });
            painter.line_segment([mid - vec2(6., 0.), mid + vec2(6., 0.)], stroke);
            painter.add(egui::Shape::line(
                vec![
                    mid + vec2(dir, -5.),
                    mid + vec2(6. * dir, 0.),
                    mid + vec2(dir, 5.),
                ],
                stroke,
            ));
        }
        Icon::More => {
            for x in [-5.0, 0.0, 5.0] {
                painter.circle_filled(mid + vec2(x, 0.0), 1.55, c.strong);
            }
        }
        Icon::Refresh => {
            let stroke = Stroke::new(1.6, c.strong);
            let arc = (0u8..=28)
                .map(|n| {
                    let theta = 0.25 + f32::from(n) * 5.37 / 28.0;
                    mid + vec2(theta.cos(), theta.sin()) * 6.5
                })
                .collect();
            painter.add(egui::Shape::line(arc, stroke));
            let tip = mid + vec2(5.6, -3.5);
            painter.add(egui::Shape::line(
                vec![tip - vec2(4.9, 0.0), tip, tip - vec2(0.0, 5.)],
                stroke,
            ));
        }
    }
    button.hover_text(label)
}
