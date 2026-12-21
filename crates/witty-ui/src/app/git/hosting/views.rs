//! In-repository `Hosting` view: pill sub-tabs header bar, two-panel split layout
//! (structured list on the left, detail preview + actions on the right), forefront
//! common actions, `⋯` overflow for rare actions, and GitHub notifications.

use egui::{
    Align, Button, ComboBox, Frame, Label, Layout, Margin, Panel, RichText, ScrollArea, Stroke,
    TextEdit, Ui, vec2,
};
use witty_protocol::hosting::{
    AccountStateView, HostingErrorKind, HostingQuery, IssueView, ItemStateView, ProviderKindView,
    PullRequestView,
};
use witty_protocol::{GitSnapshot, TabId};

use super::super::{Action, write};
use super::{
    CheckoutMode, CheckoutPrForm, CreateIssueForm, CreatePrForm, CreateRepoForm, HostingState,
    SubTab, checked_open_action, default_pr_branch, modals, pr_noun, provider_label,
    select_account_query, state_label, widgets,
};
use crate::chrome::ChromeColors;

pub(in crate::app::git) fn draw(
    ui: &mut Ui,
    tab: TabId,
    hosting: &mut HostingState,
    data: &GitSnapshot,
    c: &ChromeColors,
    compact: bool,
    home: Option<&str>,
) -> Option<Action> {
    let mut action = draw_top_header(ui, hosting, data, c);
    action = draw_banners(ui, hosting, c).or(action);

    if hosting.sub_tab != SubTab::Notifications && hosting.remotes.is_empty() && hosting.discovered
    {
        action = draw_no_remote_state(ui, hosting, c).or(action);
    } else {
        action = match hosting.sub_tab {
            SubTab::PullRequests => draw_pr_workspace(ui, tab, hosting, c, compact),
            SubTab::Issues => draw_issue_workspace(ui, tab, hosting, c, compact),
            SubTab::Notifications => draw_notifications(ui, hosting, c),
        }
        .or(action);
    }

    action = modals::draw_all(ui, hosting, c, home).or(action);
    action
}

fn draw_top_header(
    ui: &mut Ui,
    hosting: &mut HostingState,
    data: &GitSnapshot,
    c: &ChromeColors,
) -> Option<Action> {
    let mut action = None;
    widgets::bar_bottom_divider(ui, c.well, Margin::symmetric(12, 8), c, |ui| {
        if ui.available_width() >= 680.0 {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                action = draw_subtab_pills(ui, hosting, c).or(action.take());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if let Some(a) = draw_header_actions(ui, hosting, data, c) {
                        action = Some(a);
                    }
                });
            });
        } else {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                action = draw_subtab_pills(ui, hosting, c).or(action.take());
            });
            ui.with_layout(
                Layout::right_to_left(Align::Center).with_main_wrap(true),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if let Some(a) = draw_header_actions(ui, hosting, data, c) {
                        action = Some(a);
                    }
                },
            );
        }
    });
    action
}

fn draw_subtab_pills(ui: &mut Ui, hosting: &mut HostingState, c: &ChromeColors) -> Option<Action> {
    let mut action = None;
    let pr_label = pr_noun(hosting.active_provider());
    let pr_count = hosting.prs.as_ref().map(|p| p.items.len());
    if widgets::pill_tab(
        ui,
        c,
        pr_label,
        pr_count,
        hosting.sub_tab == SubTab::PullRequests,
    )
    .clicked()
        && hosting.sub_tab != SubTab::PullRequests
    {
        hosting.sub_tab = SubTab::PullRequests;
        hosting.page = 1;
        hosting.compact_detail = false;
        if let Some(q) = hosting.query_active_subtab() {
            action = Some(Action::Hosting(q));
        }
    }

    let issue_count = hosting.issues.as_ref().map(|p| p.items.len());
    if widgets::pill_tab(
        ui,
        c,
        "Issues",
        issue_count,
        hosting.sub_tab == SubTab::Issues,
    )
    .clicked()
        && hosting.sub_tab != SubTab::Issues
    {
        hosting.sub_tab = SubTab::Issues;
        hosting.page = 1;
        hosting.compact_detail = false;
        if let Some(q) = hosting.query_active_subtab() {
            action = Some(Action::Hosting(q));
        }
    }

    if hosting.supports_notifications() {
        let unread = hosting.unread_badge.filter(|&n| n > 0);
        if widgets::pill_tab(
            ui,
            c,
            "Notifications",
            unread,
            hosting.sub_tab == SubTab::Notifications,
        )
        .clicked()
            && hosting.sub_tab != SubTab::Notifications
        {
            hosting.sub_tab = SubTab::Notifications;
            hosting.page = 1;
            hosting.compact_detail = false;
            if let Some(q) = hosting.query_active_subtab() {
                action = Some(Action::Hosting(q));
            }
        }
    }
    action
}

fn draw_header_actions(
    ui: &mut Ui,
    hosting: &mut HostingState,
    data: &GitSnapshot,
    c: &ChromeColors,
) -> Option<Action> {
    let mut action = None;

    // Right-most: `⋯` overflow menu for rare/secondary actions.
    widgets::overflow_menu(ui, "More hosting actions", c, |ui| {
        ui.set_min_width(210.0);
        if hosting.selected_account.is_some() {
            if hosting.active_remote().is_some() {
                if hosting.sub_tab != SubTab::PullRequests {
                    let pr_btn = if hosting.active_provider() == Some(ProviderKindView::GitLab) {
                        "New Merge Request…"
                    } else {
                        "New Pull Request…"
                    };
                    if ui.button(pr_btn).clicked() {
                        open_create_pr(hosting, data);
                        ui.close();
                    }
                }
                if hosting.sub_tab != SubTab::Issues && ui.button("New Issue…").clicked() {
                    hosting.create_issue_modal = Some(CreateIssueForm::default());
                    ui.close();
                }
            }
            if ui.button("New Hosted Repository…").clicked() {
                hosting.create_repo_modal = Some(CreateRepoForm::default());
                ui.close();
            }
            ui.separator();
        }
        if let Some(a) = draw_overflow_accounts(ui, hosting) {
            action = Some(a);
        }
        if ui.button("Refresh accounts").clicked() {
            action = Some(Action::Hosting(HostingQuery::Discover));
            ui.close();
        }
    });

    // Forefront common action: Refresh current list (or Discover if not signed in).
    if ui.button("Refresh").clicked() {
        action = Some(Action::Hosting(
            hosting
                .query_active_subtab()
                .unwrap_or(HostingQuery::Discover),
        ));
    }

    // Forefront primary CTA: Sign in (only after discovery confirms no account) OR New PR/Issue.
    if hosting.selected_account.is_none() {
        if hosting.discovered && widgets::accent_button(ui, "Sign in…", c).clicked() {
            let prov = hosting
                .active_provider()
                .unwrap_or(ProviderKindView::GitHub);
            let host = hosting.active_remote().map(|r| r.host.as_str().to_owned());
            hosting.open_auth_modal(prov, host.as_deref());
        }
    } else if hosting.active_remote().is_some() {
        match hosting.sub_tab {
            SubTab::PullRequests => {
                let label = if hosting.active_provider() == Some(ProviderKindView::GitLab) {
                    "New MR…"
                } else {
                    "New PR…"
                };
                if widgets::accent_button(ui, label, c).clicked() {
                    open_create_pr(hosting, data);
                }
            }
            SubTab::Issues => {
                if widgets::accent_button(ui, "New Issue…", c).clicked() {
                    hosting.create_issue_modal = Some(CreateIssueForm::default());
                }
            }
            SubTab::Notifications => {}
        }
    }

    // Compact remote / account context switcher (quiet pill when single, ComboBox when multiple).
    action = draw_context_selectors(ui, hosting, c).or(action);

    if hosting.pending.is_some() {
        ui.spinner();
    }
    action
}

fn draw_context_selectors(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
) -> Option<Action> {
    let mut action = None;
    let remote_filter = hosting.active_remote().cloned();
    let matching_accounts: Vec<_> = hosting
        .accounts
        .iter()
        .filter(|acct| {
            remote_filter
                .as_ref()
                .is_none_or(|r| acct.id.provider == r.provider && acct.id.host == r.host)
        })
        .cloned()
        .collect();

    if matching_accounts.len() > 1 {
        let acct_label = hosting
            .selected_account
            .as_ref()
            .map_or_else(|| "Account".to_owned(), |a| a.login.as_str().to_owned());
        ComboBox::from_id_salt("hosting-account")
            .selected_text(acct_label)
            .show_ui(ui, |ui| {
                for acct in &matching_accounts {
                    let selected = hosting.selected_account.as_ref() == Some(&acct.id);
                    let text = format!("{}{}", acct.id.login.as_str(), account_suffix(&acct.state));
                    if ui.selectable_label(selected, text).clicked() {
                        let q = select_account_query(
                            acct.id.clone(),
                            hosting.selected_remote.as_deref(),
                        );
                        action = Some(Action::Hosting(q));
                    }
                }
            });
    }

    if hosting.remotes.len() > 1 {
        let current_remote = hosting
            .selected_remote
            .clone()
            .unwrap_or_else(|| "Remote".into());
        let mut picked_remote = None;
        ComboBox::from_id_salt("hosting-remote")
            .selected_text(current_remote)
            .show_ui(ui, |ui| {
                for remote in &hosting.remotes {
                    let label = format!(
                        "{} · {}/{}",
                        remote.remote_name.as_str(),
                        remote.owner_path.as_str(),
                        remote.repo_name.as_str()
                    );
                    let selected =
                        hosting.selected_remote.as_deref() == Some(remote.remote_name.as_str());
                    if ui.selectable_label(selected, label).clicked() {
                        picked_remote = Some(remote.remote_name.as_str().to_owned());
                    }
                }
            });
        if let Some(name) = picked_remote {
            hosting.selected_remote = Some(name);
            hosting.reconcile_selected_account(true);
            hosting.page = 1;
            if let Some(q) = hosting.query_active_subtab() {
                action = Some(Action::Hosting(q));
            }
        }
    } else if let (Some(acct), Some(remote)) = (&hosting.selected_account, &remote_filter) {
        let pill = format!(
            "{}/{} · {}",
            remote.owner_path.as_str(),
            remote.repo_name.as_str(),
            acct.login.as_str()
        );
        let tip = format!(
            "{} · {} ({})\nSigned in as {}",
            provider_label(acct.provider),
            remote.host.as_str(),
            remote.remote_name.as_str(),
            acct.login.as_str()
        );
        widgets::context_pill(ui, &pill, &tip, c);
    } else if let Some(acct) = &hosting.selected_account {
        let pill = format!("{} · {}", acct.host.as_str(), acct.login.as_str());
        let tip = format!(
            "{} · {} (signed in as {})",
            provider_label(acct.provider),
            acct.host.as_str(),
            acct.login.as_str()
        );
        widgets::context_pill(ui, &pill, &tip, c);
    }
    action
}

fn draw_overflow_accounts(ui: &mut Ui, hosting: &mut HostingState) -> Option<Action> {
    let mut action = None;
    let remote_filter = hosting.active_remote().cloned();
    let mut listed = false;
    for acct in &hosting.accounts {
        if let Some(ref r) = remote_filter
            && (acct.id.provider != r.provider || acct.id.host != r.host)
        {
            continue;
        }
        listed = true;
        let selected = hosting.selected_account.as_ref() == Some(&acct.id);
        let mark = if selected { "✓ " } else { "   " };
        let label = format!(
            "{mark}{} ({}){}",
            acct.id.login.as_str(),
            acct.id.host.as_str(),
            account_suffix(&acct.state)
        );
        if ui.button(label).clicked() {
            action = Some(Action::Hosting(select_account_query(
                acct.id.clone(),
                hosting.selected_remote.as_deref(),
            )));
            ui.close();
        }
    }
    if listed {
        ui.separator();
    }
    if ui.button("Add or switch account…").clicked() {
        let prov = hosting
            .active_provider()
            .unwrap_or(ProviderKindView::GitHub);
        let host = hosting.active_remote().map(|r| r.host.as_str().to_owned());
        hosting.open_auth_modal(prov, host.as_deref());
        ui.close();
    }
    action
}

fn draw_banners(ui: &mut Ui, hosting: &mut HostingState, c: &ChromeColors) -> Option<Action> {
    let missing_all = hosting.discovered
        && !hosting.providers.is_empty()
        && hosting.providers.iter().all(|p| !p.cli_available);
    let low_rate = hosting
        .rate_limit
        .is_some_and(|rl| rl.remaining.is_some_and(|r| r <= 20) || rl.retry_after_secs.is_some());
    if !missing_all && hosting.error.is_none() && hosting.status.is_none() && !low_rate {
        return None;
    }

    let mut action = None;
    widgets::bar_bottom_divider(ui, c.git_panel, Margin::symmetric(12, 6), c, |ui| {
        if let Some(status) = &hosting.status {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(c.link_text, status);
                if let Some(repo) = hosting.created_repo.clone()
                    && let Some(url) = repo.https_url.or(repo.ssh_url)
                    && ui.small_button("Add as remote…").clicked()
                    && let Ok(name) = witty_protocol::write::remote::Name::try_new("origin")
                    && let Ok(wire_url) = witty_protocol::write::remote::Url::try_new(url.as_str())
                {
                    action = Some(Action::Write(Box::new(write::Intent::Remote(
                        witty_protocol::write::remote::Request::Add {
                            name,
                            url: wire_url,
                        },
                    ))));
                }
            });
        }
        if missing_all {
            ui.colored_label(
                c.warn_text,
                "Neither gh nor glab was found on PATH. Install GitHub CLI (gh) or GitLab CLI (glab) and sign in to use hosting workflows. Local Git tabs remain fully available.",
            );
        }
        if let Some(err) = hosting.error.clone() {
            let color = match err.kind {
                HostingErrorKind::RateLimited | HostingErrorKind::Offline => c.warn_text,
                _ => c.error_text,
            };
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(color, err.message.as_str());
                if matches!(err.kind, HostingErrorKind::AuthRequired) {
                    if ui.small_button("Sign in in terminal…").clicked() {
                        let prov = hosting
                            .active_provider()
                            .unwrap_or(ProviderKindView::GitHub);
                        let host = hosting
                            .selected_account
                            .as_ref()
                            .map(|a| a.host.as_str().to_owned());
                        hosting.open_auth_modal(prov, host.as_deref());
                    }
                    if ui.small_button("Refresh accounts").clicked() {
                        action = Some(Action::Hosting(HostingQuery::Discover));
                    }
                }
            });
        }
        if low_rate && let Some(rl) = hosting.rate_limit {
            use std::fmt::Write as _;
            let mut msg = String::from("Rate limit: ");
            if let Some(rem) = rl.remaining {
                let _ = write!(msg, "{rem} remaining");
            }
            if let Some(wait) = rl.retry_after_secs {
                let _ = write!(msg, " · retry after {wait}s");
            }
            ui.colored_label(c.warn_text, msg);
        }
    });
    action
}

fn draw_no_remote_state(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
) -> Option<Action> {
    let mut action = None;
    ui.centered_and_justified(|ui| {
        Frame::new()
            .fill(c.card)
            .stroke(Stroke::new(1.0, c.card_edge))
            .corner_radius(8.0)
            .inner_margin(Margin::same(20))
            .show(ui, |ui| {
                ui.set_max_width(460.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(
                    RichText::new("No matching GitHub or GitLab remote found")
                        .font(crate::chrome::medium(15.0))
                        .color(c.strong),
                );
                ui.label(
                    RichText::new(
                        "Add a remote pointing at github.com, gitlab.com, or a self-hosted host configured in gh/glab, or create a new hosted repository.",
                    )
                    .color(c.text),
                );
                ui.horizontal_wrapped(|ui| {
                    if hosting.selected_account.is_some() {
                        if widgets::accent_button(ui, "Create hosted repository…", c).clicked() {
                            hosting.create_repo_modal = Some(CreateRepoForm::default());
                        }
                    } else if widgets::accent_button(ui, "Sign in in terminal…", c).clicked() {
                        hosting.open_auth_modal(ProviderKindView::GitHub, None);
                    }
                    if ui.button("Refresh").clicked() {
                        action = Some(Action::Hosting(HostingQuery::Discover));
                    }
                });
            });
    });
    action
}

fn draw_filter_header(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
    hint: &str,
) -> Option<Action> {
    let mut action = None;
    widgets::bar_bottom_divider(ui, c.card_header, Margin::symmetric(10, 8), c, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        let edit = crate::chrome::text_field(
            ui,
            c,
            TextEdit::singleline(&mut hosting.query)
                .hint_text(hint)
                .desired_width(f32::INFINITY),
        );
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            hosting.page = 1;
            if let Some(q) = hosting.query_active_subtab() {
                action = Some(Action::Hosting(q));
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ComboBox::from_id_salt("hosting-state")
                .selected_text(state_label(hosting.state_filter))
                .width(86.0)
                .show_ui(ui, |ui| {
                    let states: &[ItemStateView] = if hosting.sub_tab == SubTab::PullRequests {
                        &[
                            ItemStateView::Open,
                            ItemStateView::Closed,
                            ItemStateView::Merged,
                            ItemStateView::All,
                        ]
                    } else {
                        &[
                            ItemStateView::Open,
                            ItemStateView::Closed,
                            ItemStateView::All,
                        ]
                    };
                    for &s in states {
                        if ui
                            .selectable_label(hosting.state_filter == s, state_label(s))
                            .clicked()
                        {
                            hosting.state_filter = s;
                            hosting.page = 1;
                            if let Some(q) = hosting.query_active_subtab() {
                                action = Some(Action::Hosting(q));
                            }
                        }
                    }
                });
            if ui.checkbox(&mut hosting.mine_only, "Mine").changed() {
                hosting.page = 1;
                if let Some(q) = hosting.query_active_subtab() {
                    action = Some(Action::Hosting(q));
                }
            }
            let filtered = !hosting.query.is_empty()
                || hosting.mine_only
                || hosting.state_filter != ItemStateView::Open;
            if filtered && ui.small_button("Reset").clicked() {
                hosting.query.clear();
                hosting.mine_only = false;
                hosting.state_filter = ItemStateView::Open;
                hosting.page = 1;
                if let Some(q) = hosting.query_active_subtab() {
                    action = Some(Action::Hosting(q));
                }
            }
        });
    });
    action
}

fn draw_list_pagination(
    ui: &mut Ui,
    hosting: &mut HostingState,
    count: usize,
    c: &ChromeColors,
) -> Option<Action> {
    let mut action = None;
    let (has_prev, has_next) = match hosting.sub_tab {
        SubTab::PullRequests => hosting
            .prs
            .as_ref()
            .map_or((false, false), |p| (p.has_prev, p.has_next)),
        SubTab::Issues => hosting
            .issues
            .as_ref()
            .map_or((false, false), |p| (p.has_prev, p.has_next)),
        SubTab::Notifications => hosting
            .notifications
            .as_ref()
            .map_or((false, false), |p| (p.has_prev, p.has_next)),
    };
    widgets::bar_top_divider(ui, c.well, Margin::symmetric(10, 6), c, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if ui.add_enabled(has_prev, Button::new("Prev")).clicked() {
                hosting.page = hosting.page.saturating_sub(1).max(1);
                if let Some(q) = hosting.query_active_subtab() {
                    action = Some(Action::Hosting(q));
                }
            }
            ui.label(
                RichText::new(format!("Page {}", hosting.page.max(1)))
                    .size(12.0)
                    .color(c.text),
            );
            if ui.add_enabled(has_next, Button::new("Next")).clicked() {
                hosting.page = hosting.page.saturating_add(1);
                if let Some(q) = hosting.query_active_subtab() {
                    action = Some(Action::Hosting(q));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{count} shown"))
                        .size(12.0)
                        .color(c.dim),
                );
            });
        });
    });
    action
}

fn draw_pr_workspace(
    ui: &mut Ui,
    tab: TabId,
    hosting: &mut HostingState,
    c: &ChromeColors,
    compact: bool,
) -> Option<Action> {
    let items = hosting.prs.as_ref().map_or_default(|p| p.items.clone());
    let hint = if hosting.active_provider() == Some(ProviderKindView::GitLab) {
        "Filter merge requests…"
    } else {
        "Filter pull requests…"
    };

    if compact {
        return if hosting.compact_detail {
            draw_pr_preview_pane(ui, hosting, &items, c, true)
        } else {
            draw_pr_list_pane(ui, tab, hosting, &items, c, hint, true)
        };
    }

    let width = ui.available_width();
    let list_action = Panel::left(("hosting-pr-list-panel", tab))
        .resizable(true)
        .default_size((width * 0.40).clamp(260.0, 380.0))
        .size_range(230.0..=(width * 0.52).max(230.0))
        .frame(Frame::new().fill(c.git_panel))
        .show(ui, |ui| {
            draw_pr_list_pane(ui, tab, hosting, &items, c, hint, false)
        })
        .inner;
    let preview_action = egui::CentralPanel::default()
        .frame(Frame::new().fill(c.field))
        .show(ui, |ui| draw_pr_preview_pane(ui, hosting, &items, c, false))
        .inner;
    preview_action.or(list_action)
}

fn draw_pr_list_pane(
    ui: &mut Ui,
    tab: TabId,
    hosting: &mut HostingState,
    items: &[PullRequestView],
    c: &ChromeColors,
    hint: &str,
    compact: bool,
) -> Option<Action> {
    let mut action = draw_filter_header(ui, hosting, c, hint);
    let footer_action = Panel::bottom(("hosting-pr-footer", tab))
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE)
        .show(ui, |ui| draw_list_pagination(ui, hosting, items.len(), c))
        .inner;
    action = footer_action.or(action);

    egui::CentralPanel::default()
        .frame(Frame::new().fill(c.git_panel))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if items.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new("No pull/merge requests loaded.").color(c.dim));
                });
                return;
            }
            ScrollArea::vertical()
                .id_salt("hosting-pr-list")
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for pr in items {
                        let selected = hosting.selected_pr == Some(pr.number);
                        let meta = format!(
                            "{}  ·  {} → {}",
                            pr.author.as_str(),
                            pr.source_branch.as_str(),
                            pr.target_branch.as_str()
                        );
                        if widgets::item_list_row(
                            ui,
                            pr.number,
                            pr.title.as_str(),
                            &meta,
                            pr.state,
                            pr.draft,
                            selected,
                            c,
                        )
                        .clicked()
                        {
                            hosting.selected_pr = Some(pr.number);
                            if compact {
                                hosting.compact_detail = true;
                            }
                        }
                    }
                });
        });
    action
}

fn draw_pr_preview_pane(
    ui: &mut Ui,
    hosting: &mut HostingState,
    items: &[PullRequestView],
    c: &ChromeColors,
    compact: bool,
) -> Option<Action> {
    let mut action = None;
    let host = hosting
        .selected_account
        .as_ref()
        .map_or_default(|a| a.host.as_str().to_owned());
    let provider = hosting
        .active_provider()
        .unwrap_or(ProviderKindView::GitHub);
    let remote_name = hosting.selected_remote.clone().unwrap_or_default();

    let Some(pr) = hosting
        .selected_pr
        .and_then(|n| items.iter().find(|p| p.number == n))
    else {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new(format!(
                    "Select a {} to preview",
                    if provider == ProviderKindView::GitLab {
                        "merge request"
                    } else {
                        "pull request"
                    }
                ))
                .color(c.dim),
            );
        });
        return None;
    };

    widgets::bar_bottom_divider(ui, c.git_panel, Margin::symmetric(16, 12), c, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        if compact && ui.button("← Back to list").clicked() {
            hosting.compact_detail = false;
        }
        // Title & status row.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (badge_text, badge_fill, badge_edge, badge_ink) =
                widgets::state_badge_style(pr.state, pr.draft, c);
            widgets::status_pill(ui, badge_text, badge_fill, badge_edge, badge_ink);
            ui.label(
                RichText::new(format!("#{}", pr.number))
                    .monospace()
                    .size(14.0)
                    .color(c.dim),
            );
            ui.add(
                Label::new(
                    RichText::new(pr.title.as_str())
                        .font(crate::chrome::medium(16.0))
                        .color(c.strong),
                )
                .wrap()
                .selectable(true),
            );
        });
        // Metadata row: author, branches, labels, updated date.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(
                RichText::new(format!("by {}", pr.author.as_str()))
                    .size(12.0)
                    .color(c.dim),
            );
            widgets::tag_chip(
                ui,
                &format!(
                    "{} → {}",
                    pr.source_branch.as_str(),
                    pr.target_branch.as_str()
                ),
                true,
                c,
            );
            if !pr.updated_at.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "Updated {}",
                        widgets::short_date(pr.updated_at.as_str())
                    ))
                    .size(12.0)
                    .color(c.dim),
                );
            }
            for label in pr.labels.iter().take(6) {
                widgets::tag_chip(ui, label.as_str(), false, c);
            }
        });
        // Forefront PR/MR actions in the right preview panel + `⋯` for secondary copy actions.
        action = draw_pr_preview_actions(ui, hosting, pr, &host, provider, &remote_name, c);
    });

    draw_body_scroll(ui, "hosting-pr-body", pr.body.as_str(), c);
    action
}

fn draw_pr_preview_actions(
    ui: &mut Ui,
    hosting: &mut HostingState,
    pr: &PullRequestView,
    host: &str,
    provider: ProviderKindView,
    remote_name: &str,
    c: &ChromeColors,
) -> Option<Action> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        widgets::accent_menu_button(ui, "Check out ▾", c, |ui| {
            if ui.button("Check out branch…").clicked() {
                hosting.checkout_modal = Some(CheckoutPrForm {
                    remote_name: remote_name.to_owned(),
                    number: pr.number,
                    branch: default_pr_branch(provider, pr.number),
                    mode: CheckoutMode::Branch,
                    worktree_path: String::new(),
                    error: None,
                });
                ui.close();
            }
            if ui.button("Check out in new worktree…").clicked() {
                hosting.checkout_modal = Some(CheckoutPrForm {
                    remote_name: remote_name.to_owned(),
                    number: pr.number,
                    branch: default_pr_branch(provider, pr.number),
                    mode: CheckoutMode::Worktree,
                    worktree_path: String::new(),
                    error: None,
                });
                ui.close();
            }
        });
        if !pr.web_url.is_empty() && ui.button("Open in browser").clicked() {
            action = checked_open_action(pr.web_url.as_str(), host);
        }
        widgets::overflow_menu(ui, "More request actions", c, |ui| {
            if ui.button("Copy source branch").clicked() {
                ui.ctx().copy_text(pr.source_branch.as_str().to_owned());
                ui.close();
            }
            if !pr.web_url.is_empty() && ui.button("Copy URL").clicked() {
                ui.ctx().copy_text(pr.web_url.as_str().to_owned());
                ui.close();
            }
            if ui.button("Copy number").clicked() {
                ui.ctx().copy_text(format!("#{}", pr.number));
                ui.close();
            }
        });
    });
    action
}

fn draw_issue_workspace(
    ui: &mut Ui,
    tab: TabId,
    hosting: &mut HostingState,
    c: &ChromeColors,
    compact: bool,
) -> Option<Action> {
    let items = hosting.issues.as_ref().map_or_default(|p| p.items.clone());

    if compact {
        return if hosting.compact_detail {
            draw_issue_preview_pane(ui, hosting, &items, c, true)
        } else {
            draw_issue_list_pane(ui, tab, hosting, &items, c, true)
        };
    }

    let width = ui.available_width();
    let list_action = Panel::left(("hosting-issue-list-panel", tab))
        .resizable(true)
        .default_size((width * 0.40).clamp(260.0, 380.0))
        .size_range(230.0..=(width * 0.52).max(230.0))
        .frame(Frame::new().fill(c.git_panel))
        .show(ui, |ui| {
            draw_issue_list_pane(ui, tab, hosting, &items, c, false)
        })
        .inner;
    let preview_action = egui::CentralPanel::default()
        .frame(Frame::new().fill(c.field))
        .show(ui, |ui| {
            draw_issue_preview_pane(ui, hosting, &items, c, false)
        })
        .inner;
    preview_action.or(list_action)
}

fn draw_issue_list_pane(
    ui: &mut Ui,
    tab: TabId,
    hosting: &mut HostingState,
    items: &[IssueView],
    c: &ChromeColors,
    compact: bool,
) -> Option<Action> {
    let mut action = draw_filter_header(ui, hosting, c, "Filter issues…");
    let footer_action = Panel::bottom(("hosting-issue-footer", tab))
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::NONE)
        .show(ui, |ui| draw_list_pagination(ui, hosting, items.len(), c))
        .inner;
    action = footer_action.or(action);

    egui::CentralPanel::default()
        .frame(Frame::new().fill(c.git_panel))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if items.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new("No issues loaded.").color(c.dim));
                });
                return;
            }
            ScrollArea::vertical()
                .id_salt("hosting-issue-list")
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for issue in items {
                        let selected = hosting.selected_issue == Some(issue.number);
                        let meta = if issue.labels.is_empty() {
                            issue.author.as_str().to_owned()
                        } else {
                            let labels: Vec<&str> = issue
                                .labels
                                .iter()
                                .take(3)
                                .map(witty_protocol::WireText::as_str)
                                .collect();
                            format!("{}  ·  {}", issue.author.as_str(), labels.join(", "))
                        };
                        if widgets::item_list_row(
                            ui,
                            issue.number,
                            issue.title.as_str(),
                            &meta,
                            issue.state,
                            false,
                            selected,
                            c,
                        )
                        .clicked()
                        {
                            hosting.selected_issue = Some(issue.number);
                            if compact {
                                hosting.compact_detail = true;
                            }
                        }
                    }
                });
        });
    action
}

fn draw_issue_preview_pane(
    ui: &mut Ui,
    hosting: &mut HostingState,
    items: &[IssueView],
    c: &ChromeColors,
    compact: bool,
) -> Option<Action> {
    let mut action = None;
    let host = hosting
        .selected_account
        .as_ref()
        .map_or_default(|a| a.host.as_str().to_owned());

    let Some(issue) = hosting
        .selected_issue
        .and_then(|n| items.iter().find(|i| i.number == n))
    else {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("Select an issue to preview").color(c.dim));
        });
        return None;
    };

    widgets::bar_bottom_divider(ui, c.git_panel, Margin::symmetric(16, 12), c, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        if compact && ui.button("← Back to list").clicked() {
            hosting.compact_detail = false;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (badge_text, badge_fill, badge_edge, badge_ink) =
                widgets::state_badge_style(issue.state, false, c);
            widgets::status_pill(ui, badge_text, badge_fill, badge_edge, badge_ink);
            ui.label(
                RichText::new(format!("#{}", issue.number))
                    .monospace()
                    .size(14.0)
                    .color(c.dim),
            );
            ui.add(
                Label::new(
                    RichText::new(issue.title.as_str())
                        .font(crate::chrome::medium(16.0))
                        .color(c.strong),
                )
                .wrap()
                .selectable(true),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(
                RichText::new(format!("by {}", issue.author.as_str()))
                    .size(12.0)
                    .color(c.dim),
            );
            if !issue.updated_at.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "Updated {}",
                        widgets::short_date(issue.updated_at.as_str())
                    ))
                    .size(12.0)
                    .color(c.dim),
                );
            }
            for label in issue.labels.iter().take(6) {
                widgets::tag_chip(ui, label.as_str(), false, c);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if !issue.web_url.is_empty()
                && widgets::accent_button(ui, "Open in browser", c).clicked()
            {
                action = checked_open_action(issue.web_url.as_str(), &host);
            }
            widgets::overflow_menu(ui, "More issue actions", c, |ui| {
                if !issue.web_url.is_empty() && ui.button("Copy URL").clicked() {
                    ui.ctx().copy_text(issue.web_url.as_str().to_owned());
                    ui.close();
                }
                if ui.button("Copy number").clicked() {
                    ui.ctx().copy_text(format!("#{}", issue.number));
                    ui.close();
                }
            });
        });
    });

    draw_body_scroll(ui, "hosting-issue-body", issue.body.as_str(), c);
    action
}

fn draw_body_scroll(ui: &mut Ui, id: &str, body: &str, c: &ChromeColors) {
    ScrollArea::vertical().id_salt(id).show(ui, |ui| {
        Frame::new()
            .inner_margin(Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(740.0));
                if body.trim().is_empty() {
                    ui.label(RichText::new("No description provided.").color(c.dim));
                } else {
                    ui.add(
                        Label::new(RichText::new(body).color(c.text))
                            .wrap()
                            .selectable(true),
                    );
                }
            });
    });
}

fn draw_notifications(ui: &mut Ui, hosting: &mut HostingState, c: &ChromeColors) -> Option<Action> {
    let mut action = None;
    let account = hosting.selected_account.clone()?;
    let items = hosting
        .notifications
        .as_ref()
        .map_or_default(|p| p.items.clone());

    widgets::bar_bottom_divider(ui, c.git_panel, Margin::symmetric(12, 8), c, |ui| {
        ui.horizontal_wrapped(|ui| {
            let unread_changed = ui
                .checkbox(&mut hosting.unread_only, "Unread only")
                .changed();
            let part_changed = ui
                .checkbox(&mut hosting.participating, "Participating")
                .changed();
            if (unread_changed || part_changed)
                && let Some(q) = hosting.query_active_subtab()
            {
                hosting.page = 1;
                action = Some(Action::Hosting(q));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (has_prev, has_next) = hosting
                    .notifications
                    .as_ref()
                    .map_or((false, false), |p| (p.has_prev, p.has_next));
                if ui.add_enabled(has_next, Button::new("Next")).clicked() {
                    hosting.page = hosting.page.saturating_add(1);
                    if let Some(q) = hosting.query_active_subtab() {
                        action = Some(Action::Hosting(q));
                    }
                }
                ui.label(RichText::new(format!("Page {}", hosting.page.max(1))).size(12.0));
                if ui.add_enabled(has_prev, Button::new("Prev")).clicked() {
                    hosting.page = hosting.page.saturating_sub(1).max(1);
                    if let Some(q) = hosting.query_active_subtab() {
                        action = Some(Action::Hosting(q));
                    }
                }
            });
        });
    });

    if items.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new("No notifications.").color(c.dim));
        });
        return action;
    }

    ScrollArea::vertical()
        .id_salt("hosting-notif-list")
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for notif in &items {
                action = draw_notification_row(ui, notif, &account, c).or(action.take());
            }
        });
    action
}

fn draw_notification_row(
    ui: &mut Ui,
    notif: &witty_protocol::hosting::HostingNotificationView,
    account: &witty_protocol::hosting::AccountIdView,
    c: &ChromeColors,
) -> Option<Action> {
    let mut action = None;
    let row = Frame::new()
        .fill(if notif.unread { c.card } else { c.field })
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        if notif.unread {
                            widgets::status_pill(
                                ui,
                                "Unread",
                                c.pill_on,
                                c.hint_lit_edge,
                                c.link_text,
                            );
                        } else {
                            widgets::status_pill(ui, "Read", c.well, c.divider, c.dim);
                        }
                        ui.label(
                            RichText::new(notif.title.as_str())
                                .font(crate::chrome::medium(13.5))
                                .color(c.strong),
                        );
                    });
                    ui.label(
                        RichText::new(format!(
                            "{}  ·  {}  ·  {}",
                            notif.repo_full_name.as_str(),
                            notif.kind.as_str(),
                            notif.reason.as_str()
                        ))
                        .size(12.0)
                        .color(c.dim),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if notif.unread && ui.button("Mark read").clicked() {
                        action = Some(Action::Hosting(HostingQuery::MarkNotificationRead {
                            account: account.clone(),
                            thread_id: notif.id.clone(),
                        }));
                    }
                    if !notif.web_url.is_empty() && ui.button("Open in browser").clicked() {
                        action = checked_open_action(notif.web_url.as_str(), account.host.as_str());
                    }
                });
            });
        });
    let rect = row.response.rect;
    if notif.unread {
        let mut bar = rect.shrink2(vec2(0.0, 4.0));
        bar.set_width(3.0);
        ui.painter().rect_filled(bar, 1.0, c.accent);
    }
    ui.painter()
        .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, c.divider));
    action
}

fn open_create_pr(hosting: &mut HostingState, data: &GitSnapshot) {
    hosting.create_pr_modal = Some(CreatePrForm {
        head_branch: data.branch.as_str().to_owned(),
        base_branch: "main".to_owned(),
        ..CreatePrForm::default()
    });
}

fn account_suffix(state: &AccountStateView) -> &'static str {
    match state {
        AccountStateView::Ready => "",
        AccountStateView::Expired => " (expired)",
        AccountStateView::Revoked => " (revoked)",
        AccountStateView::MissingCli => " (CLI missing)",
        AccountStateView::Error(_) => " (error)",
    }
}
