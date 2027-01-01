//! Left list pane of the Git `Terminals` view: filter header, structured
//! three-line session rows with status markers/pills and agent icons, and
//! summary footer strip.

use egui::{
    Align, Align2, ComboBox, FontId, Frame, Layout, Margin, Panel, Rect, Response, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, pos2, vec2,
};
use witty_protocol::{GitSnapshot, StatusView, TabId};

use super::super::super::context;
use super::super::super::hosting::widgets;
use super::super::super::icons::Icon;
use super::super::super::row;
use super::super::Action;
use super::{TerminalEntry, TerminalsState, launch_dir, status_badge_style, status_label};
use crate::hover::Hover as _;
use crate::{chrome::ChromeColors, line_text};

const ROW_H: f32 = 66.0;

const ALL_STATUSES: [StatusView; 7] = [
    StatusView::NeedsYou,
    StatusView::Failed,
    StatusView::Done,
    StatusView::GoneQuiet,
    StatusView::Working,
    StatusView::NewOutput,
    StatusView::Idle,
];

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    ui: &mut Ui,
    tab: TabId,
    state: &mut TerminalsState,
    all: &[TerminalEntry<'_>],
    filtered: &[&TerminalEntry<'_>],
    data: &GitSnapshot,
    c: &ChromeColors,
    compact: bool,
    home: Option<&str>,
) -> Option<Action> {
    Panel::top(("git-terminals-filter", tab))
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE)
        .show(ui, |ui| draw_filter_header(ui, state, c));
    Panel::bottom(("git-terminals-footer", tab))
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE)
        .show(ui, |ui| draw_footer(ui, all, filtered.len(), c));

    let mut action = None;
    egui::CentralPanel::default()
        .frame(Frame::new().fill(c.git_panel))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if filtered.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("No terminals match the current filter.").color(c.dim),
                        );
                        ui.add_space(6.0);
                        if ui.button("Reset filters").clicked() {
                            state.reset_filters();
                        }
                    });
                });
                return;
            }
            ScrollArea::vertical()
                .id_salt("git-terminals-list")
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let mut group = None;
                    for &entry in filtered {
                        if group != Some(entry.root) {
                            group = Some(entry.root);
                            let short = crate::home_path::shorten(entry.root, home);
                            let color = if entry.root == &data.root {
                                c.link_text
                            } else {
                                c.dim
                            };
                            ui.add_space(6.);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(short.as_ref()).strong().color(color),
                                )
                                .truncate(),
                            )
                            .hover_text(entry.root.as_str());
                            ui.add_space(4.);
                        }
                        let selected = state.selected == Some(entry.term.id);
                        let resp = session_row(ui, entry, selected, c, home);
                        context::popup(&resp, c, |ui| {
                            if ui.button("Focus Terminal").clicked() {
                                action = Some(Action::Focus(entry.term.id));
                                ui.close();
                            }
                            if let Some(sid) = entry
                                .term
                                .agent
                                .as_ref()
                                .and_then(|a| a.session_id.as_deref())
                                && ui.button("Copy Session ID").clicked()
                            {
                                ui.ctx().copy_text(sid.to_owned());
                                ui.close();
                            }
                            if let Some(dir) = entry.cwd
                                && ui.button("Copy Directory").clicked()
                            {
                                ui.ctx().copy_text(dir.to_owned());
                                ui.close();
                            }
                            if ui.button("New Terminal Here").clicked() {
                                action = Some(Action::Shell(launch_dir(entry)));
                                ui.close();
                            }
                        });
                        if resp.double_clicked() {
                            state.selected = Some(entry.term.id);
                            action = Some(Action::Focus(entry.term.id));
                        } else if resp.clicked() {
                            state.selected = Some(entry.term.id);
                            if compact {
                                state.compact_detail = true;
                            }
                        }
                    }
                });
        });
    action
}

fn draw_filter_header(ui: &mut Ui, state: &mut TerminalsState, c: &ChromeColors) {
    widgets::bar_bottom_divider(ui, c.card_header, Margin::symmetric(10, 8), c, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        crate::chrome::text_field(
            ui,
            c,
            TextEdit::singleline(&mut state.query)
                .hint_text("Filter terminals…")
                .desired_width(f32::INFINITY),
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let current = state
                .status_filter
                .map_or("All statuses", |s| status_label(s, false));
            ComboBox::from_id_salt("git-terminals-status")
                .selected_text(current)
                .width(116.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(state.status_filter.is_none(), "All statuses")
                        .clicked()
                    {
                        state.status_filter = None;
                    }
                    for status in ALL_STATUSES {
                        let label = status_label(status, false);
                        if ui
                            .selectable_label(state.status_filter == Some(status), label)
                            .clicked()
                        {
                            state.status_filter = Some(status);
                        }
                    }
                });
            if state.has_filters() && ui.small_button("Reset").clicked() {
                state.reset_filters();
            }
        });
    });
}

fn draw_footer(ui: &mut Ui, all: &[TerminalEntry<'_>], shown: usize, c: &ChromeColors) {
    let attention = all.iter().filter(|e| e.needs_attention()).count();
    let agents = all.iter().filter(|e| e.is_agent()).count();
    widgets::bar_top_divider(ui, c.well, Margin::symmetric(10, 6), c, |ui| {
        ui.horizontal(|ui| {
            let summary = if shown == all.len() {
                let mut parts = vec![plural(all.len(), "terminal", "terminals")];
                if agents > 0 {
                    parts.push(plural(agents, "agent", "agents"));
                }
                if attention > 0 {
                    parts.push(format!("{attention} need attention"));
                }
                parts.join("  ·  ")
            } else {
                format!("{shown} of {} shown", all.len())
            };
            ui.label(RichText::new(summary).size(12.0).color(c.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("Double-click to jump")
                        .size(11.5)
                        .color(c.dim),
                );
            });
        });
    });
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn session_row(
    ui: &mut Ui,
    entry: &TerminalEntry<'_>,
    selected: bool,
    c: &ChromeColors,
    home: Option<&str>,
) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    let (badge_text, badge_fill, badge_edge, badge_ink) =
        status_badge_style(entry.status(), entry.busy, c);
    let meta = identity_line(entry);
    let (sub_text, sub_color) = context_line(entry, selected, c, home);

    if ui.is_rect_visible(rect) {
        row::background(ui, &response, selected, c);
        ui.painter().hline(
            (rect.left() + 8.0)..=(rect.right() - 8.0),
            rect.bottom(),
            Stroke::new(1.0, c.divider),
        );

        let left = rect.left() + 12.0;
        let right = rect.right() - 10.0;
        let top_y = rect.top() + 18.0;
        let mid_y = rect.top() + 38.0;
        let bot_y = rect.top() + 55.0;

        let badge_rect = paint_row_badge(
            ui, right, top_y, badge_text, badge_fill, badge_edge, badge_ink,
        );
        paint_row_icons(ui, entry, left, top_y, selected, c);
        let p = ui.painter();

        let title_left = left + 36.0;
        let title_right = (badge_rect.left() - 8.0).max(title_left);
        let title_font = crate::chrome::medium(13.5);
        line_text::paint(
            p,
            entry.title,
            title_left,
            title_right,
            top_y,
            (&title_font, c.strong),
        );

        let meta_color = if selected { c.text } else { c.dim };
        let meta_font = FontId::proportional(12.0);
        line_text::paint(p, &meta, title_left, right, mid_y, (&meta_font, meta_color));

        if !sub_text.is_empty() {
            let sub_font = FontId::proportional(11.5);
            line_text::paint(
                p,
                &sub_text,
                title_left,
                right,
                bot_y,
                (&sub_font, sub_color),
            );
        }
    }

    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            selected,
            format!("{}, {badge_text}, {meta}", entry.title),
        )
    });
    let mut tip = format!("{}\n{badge_text} · {meta}", entry.title);
    if !sub_text.is_empty() {
        tip.push('\n');
        tip.push_str(&sub_text);
    }
    response.hover_text(tip)
}

fn paint_row_badge(
    ui: &mut Ui,
    right: f32,
    y: f32,
    text: &str,
    fill: egui::Color32,
    edge: egui::Color32,
    ink: egui::Color32,
) -> Rect {
    let font = FontId::proportional(11.0);
    let w = ui
        .fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font.clone(), ink))
        .size()
        .x
        + 14.0;
    let rect = Rect::from_center_size(pos2(right - w * 0.5, y), vec2(w, 18.0));
    let p = ui.painter();
    p.rect(rect, 9.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    p.text(rect.center(), Align2::CENTER_CENTER, text, font, ink);
    rect
}

fn paint_row_icons(
    ui: &Ui,
    entry: &TerminalEntry<'_>,
    left: f32,
    y: f32,
    selected: bool,
    c: &ChromeColors,
) {
    let p = ui.painter();
    let status_slot = Rect::from_center_size(pos2(left + 5.0, y), vec2(12.0, 12.0));
    if let Some(m) = crate::status::marker(entry.status()) {
        crate::tabs::draw_marker(p, status_slot, &m);
    } else if entry.busy {
        if let Some(m) = crate::status::marker(StatusView::Working) {
            crate::tabs::draw_marker(p, status_slot, &m);
        }
    } else {
        p.circle_stroke(status_slot.center(), 3.0, Stroke::new(1.2, c.divider));
    }

    let icon_center = pos2(left + 24.0, y);
    let icon_color = if entry.is_agent() {
        if selected { c.strong } else { c.link_text }
    } else if selected {
        c.text
    } else {
        c.dim
    };
    if let Some(icon) = entry.term.agent.as_ref().and_then(|a| a.icon.as_ref()) {
        let slot = Rect::from_center_size(icon_center, vec2(12.0, 12.0));
        crate::tabs::paint_agent_icon(p, slot, icon, icon_color);
    } else {
        Icon::Terminal.paint(ui, icon_center, icon_color);
    }
}

fn identity_line(entry: &TerminalEntry<'_>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(agent) = &entry.term.agent {
        parts.push(agent.name.as_str().to_owned());
        if let Some(session_title) = agent
            .title
            .as_deref()
            .filter(|t| !t.is_empty() && *t != entry.title)
        {
            parts.push(session_title.to_owned());
        }
    } else if let Some(profile) = entry.term.profile.as_deref().filter(|p| !p.is_empty()) {
        parts.push(profile.to_owned());
    }
    if entry.scratch_shown.is_some() || entry.pane.is_some() {
        parts.push(entry.location_badge());
    }
    if entry.is_source {
        parts.push("Source".to_owned());
    }
    if parts.is_empty() {
        parts.push(entry.location_badge());
    }
    parts.join("  ·  ")
}

fn context_line(
    entry: &TerminalEntry<'_>,
    selected: bool,
    c: &ChromeColors,
    home: Option<&str>,
) -> (String, egui::Color32) {
    if let Some(cmd) = entry.term.held_command.as_deref().filter(|s| !s.is_empty()) {
        return (format!("Held: {cmd}"), c.warn_text);
    }
    if let Some(msg) = entry.term.status_msg.as_deref().filter(|s| !s.is_empty()) {
        let color =
            c.status_text
                .of(entry.term.status)
                .unwrap_or(if selected { c.strong } else { c.text });
        return (msg.to_owned(), color);
    }
    let mut parts: Vec<String> = Vec::new();
    if let Some(rel) = entry.relative_cwd(entry.root.as_str()) {
        parts.push(format!("./{rel}"));
    } else if let Some(cwd) = entry.cwd {
        parts.push(crate::home_path::shorten(cwd, home).into_owned());
    }
    if let Some(branch) = entry.branch_label() {
        parts.push(branch);
    }
    if entry.activity_count > 0 {
        parts.push(plural(entry.activity_count, "command", "commands"));
    }
    if parts.is_empty() {
        parts.push(crate::home_path::shorten(entry.root, home).into_owned());
    }
    let color = if selected { c.text } else { c.dim };
    (parts.join("  ·  "), color)
}
