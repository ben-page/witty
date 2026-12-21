//! Right session inspector pane of the Git `Terminals` view: status and
//! identity header bar, primary `Go to Terminal` CTA, overflow copy actions,
//! status/held-command callouts, structured session details card, and recent
//! activity commands.

use egui::{
    Align, Color32, CornerRadius, Frame, Label, Layout, Margin, Panel, Rect, RichText, ScrollArea,
    Sense, Stroke, Ui, vec2,
};
use witty_protocol::{EntryStateView, GitSnapshot, StatusView, TabId};

use super::super::super::hosting::widgets;
use super::super::super::icons::Icon;
use super::super::Action;
use super::{TerminalEntry, TerminalsState, launch_dir, status_badge_style, status_label};
use crate::chrome::ChromeColors;
use crate::mirror::Mirror;

const MAX_RECENT_COMMANDS: usize = 12;

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    ui: &mut Ui,
    tab: TabId,
    state: &mut TerminalsState,
    entry: Option<&TerminalEntry<'_>>,
    mirror: &Mirror,
    data: &GitSnapshot,
    c: &ChromeColors,
    compact: bool,
    home: Option<&str>,
) -> Option<Action> {
    let Some(entry) = entry else {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("Select a terminal to inspect its session").color(c.dim));
        });
        return None;
    };

    let action = Panel::top(("git-terminals-detail-header", tab))
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE)
        .show(ui, |ui| {
            draw_detail_header(ui, state, entry, data, c, compact, home)
        })
        .inner;
    egui::CentralPanel::default()
        .frame(Frame::new().fill(c.field))
        .show(ui, |ui| draw_detail_body(ui, entry, mirror, data, c, home));
    action
}

fn draw_detail_header(
    ui: &mut Ui,
    state: &mut TerminalsState,
    entry: &TerminalEntry<'_>,
    data: &GitSnapshot,
    c: &ChromeColors,
    compact: bool,
    home: Option<&str>,
) -> Option<Action> {
    let mut action = None;
    widgets::bar_bottom_divider(ui, c.git_panel, Margin::symmetric(16, 12), c, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        if compact && ui.button("← Back to list").clicked() {
            state.compact_detail = false;
        }

        // Row 1: status pill, agent/terminal icon, and live title.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (badge_text, badge_fill, badge_edge, badge_ink) =
                status_badge_style(entry.term.status, entry.busy, c);
            widgets::status_pill(ui, badge_text, badge_fill, badge_edge, badge_ink);
            paint_entry_icon(ui, entry, c);
            ui.add(
                Label::new(
                    RichText::new(entry.title)
                        .font(crate::chrome::medium(16.0))
                        .color(c.strong),
                )
                .wrap()
                .selectable(true),
            );
        });

        // Row 2: identity & context chips.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if entry.is_source {
                widgets::status_pill(ui, "Source terminal", c.pill_on, c.hint_lit_edge, c.text);
            }
            if entry.busy && entry.term.status != StatusView::Idle {
                widgets::status_pill(
                    ui,
                    "Command running",
                    c.card,
                    c.card_edge,
                    c.status_text.working,
                );
            }
            if let Some(agent) = &entry.term.agent {
                widgets::tag_chip(ui, agent.name.as_str(), false, c);
            }
            if let Some(profile) = entry.term.profile.as_deref().filter(|p| !p.is_empty()) {
                widgets::tag_chip(ui, &format!("Profile: {profile}"), false, c);
            }
            widgets::tag_chip(ui, &entry.location_badge(), false, c);
            if let Some(branch) = entry.branch_label() {
                widgets::tag_chip(ui, &branch, true, c);
            }
        });

        // Row 3: primary CTA + secondary + overflow actions.
        action = draw_detail_actions(ui, entry, data, c, home);
    });
    action
}

fn draw_detail_actions(
    ui: &mut Ui,
    entry: &TerminalEntry<'_>,
    data: &GitSnapshot,
    c: &ChromeColors,
    home: Option<&str>,
) -> Option<Action> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let go_tip = if entry.scratch_shown.is_some() {
            "Open or focus the scratch terminal"
        } else {
            "Switch to this terminal pane"
        };
        if widgets::accent_button(ui, "Focus Terminal", c)
            .on_hover_text(go_tip)
            .clicked()
        {
            action = Some(Action::Focus(entry.term.id));
        }
        let target_dir = launch_dir(entry, data);
        let dir_tip = format!(
            "Open a new terminal in {}",
            crate::home_path::shorten(target_dir.as_str(), home)
        );
        if ui
            .button("New Terminal Here")
            .on_hover_text(dir_tip)
            .clicked()
        {
            action = Some(Action::Shell(target_dir));
        }
        widgets::overflow_menu(ui, "More session actions", c, |ui| {
            ui.set_min_width(190.0);
            if ui.button("Copy Title").clicked() {
                ui.ctx().copy_text(entry.title.to_owned());
                ui.close();
            }
            let dir = entry.cwd.unwrap_or(data.root.as_str());
            if ui.button("Copy Directory Path").clicked() {
                ui.ctx().copy_text(dir.to_owned());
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
            if let Some(cmd) = entry.term.held_command.as_deref()
                && ui.button("Copy Held Command").clicked()
            {
                ui.ctx().copy_text(cmd.to_owned());
                ui.close();
            }
            if entry.cwd.is_some_and(|d| d != data.root.as_str()) {
                ui.separator();
                if ui.button("New Terminal in Worktree Root").clicked() {
                    action = Some(Action::Shell(data.root.clone()));
                    ui.close();
                }
            }
        });
    });
    action
}

fn paint_entry_icon(ui: &mut Ui, entry: &TerminalEntry<'_>, c: &ChromeColors) {
    let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    if let Some(icon) = entry.term.agent.as_ref().and_then(|a| a.icon.as_ref()) {
        let slot = Rect::from_center_size(rect.center(), vec2(14.0, 14.0));
        crate::tabs::paint_agent_icon(ui.painter(), slot, icon, c.link_text);
    } else {
        let color = if entry.is_agent() { c.link_text } else { c.dim };
        Icon::Terminal.paint(ui, rect.center(), color);
    }
}

fn draw_detail_body(
    ui: &mut Ui,
    entry: &TerminalEntry<'_>,
    mirror: &Mirror,
    data: &GitSnapshot,
    c: &ChromeColors,
    home: Option<&str>,
) {
    ScrollArea::vertical()
        .id_salt("git-terminals-detail-body")
        .show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin::symmetric(16, 12))
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(740.0));
                    ui.spacing_mut().item_spacing.y = 10.0;

                    if let Some(msg) = entry.term.status_msg.as_deref().filter(|s| !s.is_empty()) {
                        draw_status_callout(ui, entry.term.status, msg, c);
                    }
                    if let Some(cmd) = entry.term.held_command.as_deref().filter(|s| !s.is_empty())
                    {
                        draw_held_command_callout(ui, cmd, c);
                    }
                    draw_session_card(ui, entry, data, c, home);
                    if let Some(panel) = mirror.activity_panels().get(&entry.term.id)
                        && panel.entries().len() > 0
                    {
                        draw_recent_commands_card(ui, panel, c);
                    }
                });
        });
}

fn draw_status_callout(ui: &mut Ui, status: StatusView, msg: &str, c: &ChromeColors) {
    let accent = crate::status::marker(status).map_or(c.accent, |m| m.color);
    let label_color = c.status_text.of(status).unwrap_or(c.strong);
    let heading = status_label(status, false);
    callout_card(ui, accent, c, |ui| {
        ui.label(
            RichText::new(heading)
                .font(crate::chrome::medium(12.5))
                .color(label_color),
        );
        ui.add(
            Label::new(RichText::new(msg).color(c.strong))
                .wrap()
                .selectable(true),
        );
    });
}

fn draw_held_command_callout(ui: &mut Ui, cmd: &str, c: &ChromeColors) {
    callout_card(ui, c.warn_text, c, |ui| {
        ui.label(
            RichText::new("Held Command (Waiting for Re-run Confirmation)")
                .font(crate::chrome::medium(12.5))
                .color(c.warn_text),
        );
        Frame::new()
            .fill(c.field)
            .stroke(Stroke::new(1.0, c.divider))
            .corner_radius(5.0)
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(
                    Label::new(RichText::new(cmd).monospace().color(c.strong))
                        .wrap()
                        .selectable(true),
                );
            });
        ui.label(
            RichText::new("Focus this terminal to run or dismiss the restored command.")
                .size(12.0)
                .color(c.card_dim),
        );
    });
}

fn callout_card(ui: &mut Ui, stripe: Color32, c: &ChromeColors, body: impl FnOnce(&mut Ui)) {
    let out = Frame::new()
        .fill(c.card)
        .stroke(Stroke::new(1.0, c.card_edge))
        .corner_radius(8.0)
        .inner_margin(Margin {
            left: 16,
            right: 12,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            body(ui);
        });
    let mut bar = out.response.rect.shrink2(vec2(0.0, 5.0));
    bar.min.x += 4.0;
    bar.set_width(3.0);
    ui.painter().rect_filled(bar, 1.5, stripe);
}

fn draw_session_card(
    ui: &mut Ui,
    entry: &TerminalEntry<'_>,
    data: &GitSnapshot,
    c: &ChromeColors,
    home: Option<&str>,
) {
    section_card(ui, "Session Details", None, c, |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;

        // Status row with marker dot/ring + colored label.
        detail_row(ui, "Status", c, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if let Some(m) = crate::status::marker(entry.term.status) {
                    let (slot, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                    crate::tabs::draw_marker(ui.painter(), slot, &m);
                }
                let text = if entry.busy && entry.term.status != StatusView::Idle {
                    format!(
                        "{} · Command running",
                        status_label(entry.term.status, false)
                    )
                } else {
                    status_label(entry.term.status, entry.busy).to_owned()
                };
                let color = c
                    .status_text
                    .of(entry.term.status)
                    .unwrap_or(if entry.busy {
                        c.status_text.working
                    } else {
                        c.text
                    });
                ui.label(RichText::new(text).color(color).strong());
            });
        });

        if let Some(agent) = &entry.term.agent {
            draw_agent_rows(ui, agent, c);
        }
        if let Some(profile) = entry.term.profile.as_deref().filter(|p| !p.is_empty()) {
            detail_text_row(ui, "Profile", profile, false, c);
        }
        detail_text_row(ui, "Location", &format_location(entry), false, c);

        // Directory & worktree.
        let short_root = crate::home_path::shorten(&data.root, home);
        if let Some(cwd) = entry.cwd {
            let short_cwd = crate::home_path::shorten(cwd, home);
            detail_text_row(ui, "Directory", &short_cwd, true, c);
            if cwd != data.root.as_str() {
                detail_text_row(ui, "Worktree", &short_root, true, c);
            }
        } else {
            detail_text_row(ui, "Worktree", &short_root, true, c);
        }

        if let Some(branch) = entry.branch_label() {
            detail_text_row(ui, "Branch", &branch, true, c);
        }
        if let Some(repo) = entry
            .term
            .context
            .as_ref()
            .map(|ctx| ctx.repo_name.as_str())
            .filter(|r| !r.is_empty())
        {
            detail_text_row(ui, "Repository", repo, false, c);
        }
    });
}

fn draw_agent_rows(ui: &mut Ui, agent: &witty_protocol::AgentView, c: &ChromeColors) {
    detail_row(ui, "Agent", c, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if let Some(icon) = &agent.icon {
                let (slot, _) = ui.allocate_exact_size(vec2(13.0, 13.0), Sense::hover());
                crate::tabs::paint_agent_icon(ui.painter(), slot, icon, c.link_text);
            }
            ui.add(Label::new(RichText::new(agent.name.as_str()).color(c.strong)).selectable(true));
            if !agent.adapter.is_empty()
                && !agent
                    .name
                    .as_str()
                    .eq_ignore_ascii_case(agent.adapter.as_str())
            {
                ui.label(
                    RichText::new(format!("({})", agent.adapter.as_str()))
                        .monospace()
                        .size(12.0)
                        .color(c.card_dim),
                );
            }
        });
    });
    if let Some(session_title) = agent.title.as_deref().filter(|t| !t.is_empty()) {
        detail_text_row(ui, "Agent Session", session_title, false, c);
    }
    if let Some(sid) = agent.session_id.as_deref().filter(|s| !s.is_empty()) {
        detail_row(ui, "Session ID", c, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    Label::new(RichText::new(sid).monospace().color(c.text))
                        .wrap()
                        .selectable(true),
                );
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(sid.to_owned());
                }
            });
        });
    }
}

fn format_location(entry: &TerminalEntry<'_>) -> String {
    let mut loc = if let Some(shown) = entry.scratch_shown {
        if shown {
            "Scratch Terminal (visible)".to_owned()
        } else {
            "Scratch Terminal (hidden)".to_owned()
        }
    } else {
        let mut s = entry
            .tab_index
            .map_or_else(|| "Tab".to_owned(), |n| format!("Tab {n}"));
        if let Some((pane, total)) = entry.pane {
            use std::fmt::Write as _;
            let _ = write!(s, " · Pane {pane} of {total}");
            if entry.focused_in_tab {
                s.push_str(" (focused)");
            }
        }
        s
    };
    if entry.is_source {
        loc.push_str(" · Source of this Git tab");
    }
    loc
}

fn draw_recent_commands_card(
    ui: &mut Ui,
    panel: &crate::activity::ActivityPanel,
    c: &ChromeColors,
) {
    let total = panel.entries().len();
    let count_badge = total.to_string();
    section_card(ui, "Recent Commands", Some(&count_badge), c, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        let rows: Vec<_> = panel.rows().collect();
        for (i, row) in rows.iter().rev().take(MAX_RECENT_COMMANDS).enumerate() {
            if i > 0 {
                let (_, sep) = ui.allocate_space(vec2(ui.available_width(), 2.0));
                ui.painter()
                    .hline(sep.x_range(), sep.center().y, Stroke::new(1.0, c.divider));
            }
            let (state_text, state_color) = match row.entry.state {
                EntryStateView::Running => ("Running".to_owned(), c.status_text.working),
                EntryStateView::Passed => ("Passed".to_owned(), c.status_text.done),
                EntryStateView::Failed { exit: Some(code) } => {
                    (format!("Exit {code}"), c.status_text.failed)
                }
                EntryStateView::Failed { exit: None } => {
                    ("Failed".to_owned(), c.status_text.failed)
                }
                EntryStateView::Interrupted => ("Interrupted".to_owned(), c.warn_text),
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.allocate_ui(vec2(72.0, 0.0), |ui| {
                    ui.set_min_width(72.0);
                    ui.label(
                        RichText::new(state_text)
                            .size(11.5)
                            .strong()
                            .color(state_color),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !row.duration.is_empty() {
                        ui.label(RichText::new(row.duration).size(11.5).color(c.card_dim));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(row.command)
                                    .monospace()
                                    .size(12.0)
                                    .color(c.strong),
                            )
                            .truncate()
                            .selectable(true),
                        );
                    });
                });
            });
        }
    });
}

fn section_card(
    ui: &mut Ui,
    title: &str,
    badge: Option<&str>,
    c: &ChromeColors,
    body: impl FnOnce(&mut Ui),
) {
    Frame::new()
        .fill(c.card)
        .stroke(Stroke::new(1.0, c.card_edge))
        .corner_radius(8.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            let header = Frame::new()
                .fill(c.card_header)
                .corner_radius(CornerRadius {
                    nw: 7,
                    ne: 7,
                    sw: 0,
                    se: 0,
                })
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(title)
                                .font(crate::chrome::medium(12.5))
                                .color(c.strong),
                        );
                        if let Some(badge) = badge {
                            ui.label(RichText::new(badge).size(11.5).color(c.card_dim));
                        }
                    });
                });
            let rect = header.response.rect;
            ui.painter()
                .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, c.divider));
            Frame::new()
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    body(ui);
                });
        });
}

fn detail_row(ui: &mut Ui, field: &str, c: &ChromeColors, value: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.allocate_ui(vec2(106.0, 0.0), |ui| {
            ui.set_min_width(106.0);
            ui.label(RichText::new(field).size(12.5).color(c.card_dim));
        });
        value(ui);
    });
}

fn detail_text_row(ui: &mut Ui, field: &str, value: &str, mono: bool, c: &ChromeColors) {
    detail_row(ui, field, c, |ui| {
        let mut rt = RichText::new(value).color(c.strong);
        if mono {
            rt = rt.monospace().size(12.5);
        }
        ui.add(Label::new(rt).wrap().selectable(true));
    });
}
