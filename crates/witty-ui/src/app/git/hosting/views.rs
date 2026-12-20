//! In-repository `Hosting` view: remote/account header, Pull/Merge Requests, Issues,
//! Notifications (GitHub only), filters, pagination, detail preview, and error banners.

use egui::{Button, ComboBox, RichText, ScrollArea, TextEdit, Ui};
use witty_protocol::GitSnapshot;
use witty_protocol::hosting::{
    AccountStateView, HostingErrorKind, HostingQuery, ItemStateView, ProviderKindView,
};

use super::super::{Action, write};
use super::{
    CheckoutMode, CheckoutPrForm, CreateIssueForm, CreatePrForm, CreateRepoForm, HostingState,
    SubTab, checked_open_action, default_pr_branch, modals, pr_noun, provider_label,
    select_account_query, state_label,
};
use crate::chrome::ChromeColors;

#[allow(clippy::too_many_lines)]
pub(in crate::app::git) fn draw(
    ui: &mut Ui,
    hosting: &mut HostingState,
    data: &GitSnapshot,
    c: &ChromeColors,
    compact: bool,
) -> Option<Action> {
    let mut action = None;

    // Header row: matched remote + (host, account) switcher + Refresh + Sign in + Create…
    ui.horizontal_wrapped(|ui| {
        if !hosting.remotes.is_empty() {
            let current_remote = hosting
                .selected_remote
                .clone()
                .unwrap_or_else(|| "Select remote".into());
            let mut picked_remote = None;
            ComboBox::from_id_salt("hosting-remote")
                .selected_text(current_remote)
                .show_ui(ui, |ui| {
                    for remote in &hosting.remotes {
                        let label = format!(
                            "{} · {}/{}/{}",
                            remote.remote_name.as_str(),
                            remote.host.as_str(),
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
        }

        let acct_label = hosting.selected_account.as_ref().map_or_else(
            || "No account".to_owned(),
            |a| {
                format!(
                    "{} · {} · {}",
                    provider_label(a.provider),
                    a.host.as_str(),
                    a.login.as_str()
                )
            },
        );
        ComboBox::from_id_salt("hosting-account")
            .selected_text(acct_label)
            .show_ui(ui, |ui| {
                let remote_filter = hosting.active_remote().cloned();
                for acct in &hosting.accounts {
                    if let Some(ref r) = remote_filter
                        && (acct.id.provider != r.provider || acct.id.host != r.host)
                    {
                        continue;
                    }
                    let status_suffix = match &acct.state {
                        AccountStateView::Ready => "",
                        AccountStateView::Expired => " (expired)",
                        AccountStateView::Revoked => " (revoked)",
                        AccountStateView::MissingCli => " (CLI missing)",
                        AccountStateView::Error(_) => " (error)",
                    };
                    let text = format!(
                        "{} · {} · {}{}",
                        provider_label(acct.id.provider),
                        acct.id.host.as_str(),
                        acct.id.login.as_str(),
                        status_suffix
                    );
                    let selected = hosting.selected_account.as_ref() == Some(&acct.id);
                    if ui.selectable_label(selected, text).clicked() {
                        let q = select_account_query(
                            acct.id.clone(),
                            hosting.selected_remote.as_deref(),
                        );
                        action = Some(Action::Hosting(q));
                    }
                }
            });

        if ui.button("Sign in…").clicked() {
            let prov = hosting
                .active_provider()
                .unwrap_or(ProviderKindView::GitHub);
            let host = hosting.active_remote().map(|r| r.host.as_str().to_owned());
            hosting.open_auth_modal(prov, host.as_deref());
        }
        if ui.button("Refresh").clicked() {
            action = Some(Action::Hosting(HostingQuery::Discover));
        }

        if hosting.selected_account.is_some() {
            ui.menu_button("Create…", |ui| {
                if hosting.active_remote().is_some() {
                    if ui.button("New Issue…").clicked() {
                        hosting.create_issue_modal = Some(CreateIssueForm::default());
                        ui.close();
                    }
                    let pr_btn = if hosting.active_provider() == Some(ProviderKindView::GitLab) {
                        "New Merge Request…"
                    } else {
                        "New Pull Request…"
                    };
                    if ui.button(pr_btn).clicked() {
                        hosting.create_pr_modal = Some(CreatePrForm {
                            head_branch: data.branch.as_str().to_owned(),
                            base_branch: "main".to_owned(),
                            ..CreatePrForm::default()
                        });
                        ui.close();
                    }
                }
                if ui.button("New Hosted Repository…").clicked() {
                    hosting.create_repo_modal = Some(CreateRepoForm::default());
                    ui.close();
                }
            });
        }

        if hosting.pending.is_some() {
            ui.spinner();
        }
    });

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

    // Sub-tabs row: Pull/Merge Requests, Issues, Notifications (GitHub only).
    ui.horizontal_wrapped(|ui| {
        let pr_label = pr_noun(hosting.active_provider());
        if ui
            .selectable_label(hosting.sub_tab == SubTab::PullRequests, pr_label)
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
        if ui
            .selectable_label(hosting.sub_tab == SubTab::Issues, "Issues")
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
            let notif_label = match hosting.unread_badge {
                Some(n) if n > 0 => format!("Notifications ({n})"),
                _ => "Notifications".to_owned(),
            };
            if ui
                .selectable_label(hosting.sub_tab == SubTab::Notifications, notif_label)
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
    });

    ui.separator();

    // Error / missing-CLI / rate-limit / no-remote banners.
    if let Some(a) = draw_banners(ui, hosting, c) {
        action = Some(a);
    }

    if hosting.sub_tab != SubTab::Notifications && hosting.remotes.is_empty() && hosting.discovered
    {
        ui.vertical(|ui| {
            ui.strong("No matching GitHub or GitLab remote found");
            ui.label(
                "Add a remote pointing at github.com, gitlab.com, or a self-hosted host configured in gh/glab, or create a new hosted repository.",
            );
            ui.horizontal_wrapped(|ui| {
                if hosting.selected_account.is_some()
                    && ui.button("Create hosted repository…").clicked()
                {
                    hosting.create_repo_modal = Some(CreateRepoForm::default());
                }
                if ui.button("Sign in in terminal…").clicked() {
                    hosting.open_auth_modal(ProviderKindView::GitHub, None);
                }
            });
        });
    } else {
        if let Some(a) = draw_filter_bar(ui, hosting, c) {
            action = Some(a);
        }
        ui.separator();
        if let Some(a) = draw_subtab_body(ui, hosting, c, compact) {
            action = Some(a);
        }
    }

    if let Some(a) = modals::draw_all(ui, hosting, c) {
        action = Some(a);
    }

    action
}

fn draw_banners(ui: &mut Ui, hosting: &mut HostingState, c: &ChromeColors) -> Option<Action> {
    let mut action = None;
    let missing_all = hosting.discovered
        && !hosting.providers.is_empty()
        && hosting.providers.iter().all(|p| !p.cli_available);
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

    if let Some(rl) = hosting.rate_limit
        && (rl.remaining.is_some_and(|r| r <= 20) || rl.retry_after_secs.is_some())
    {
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
    action
}

fn draw_filter_bar(ui: &mut Ui, hosting: &mut HostingState, _c: &ChromeColors) -> Option<Action> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        if hosting.sub_tab == SubTab::Notifications {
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
        } else {
            ComboBox::from_id_salt("hosting-state")
                .selected_text(state_label(hosting.state_filter))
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

            let edit = ui.add(
                TextEdit::singleline(&mut hosting.query)
                    .hint_text("Filter…")
                    .desired_width(180.0),
            );
            let submit = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.checkbox(&mut hosting.mine_only, "Mine").changed() || submit {
                hosting.page = 1;
                if let Some(q) = hosting.query_active_subtab() {
                    action = Some(Action::Hosting(q));
                }
            }
            if ui.button("Apply").clicked() {
                hosting.page = 1;
                if let Some(q) = hosting.query_active_subtab() {
                    action = Some(Action::Hosting(q));
                }
            }
            if ui.button("Reset").clicked() {
                hosting.query.clear();
                hosting.mine_only = false;
                hosting.state_filter = ItemStateView::Open;
                hosting.page = 1;
                if let Some(q) = hosting.query_active_subtab() {
                    action = Some(Action::Hosting(q));
                }
            }
        }

        // Pagination controls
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
        if ui.add_enabled(has_prev, Button::new("Prev")).clicked() {
            hosting.page = hosting.page.saturating_sub(1).max(1);
            if let Some(q) = hosting.query_active_subtab() {
                action = Some(Action::Hosting(q));
            }
        }
        ui.label(format!("Page {}", hosting.page.max(1)));
        if ui.add_enabled(has_next, Button::new("Next")).clicked() {
            hosting.page = hosting.page.saturating_add(1);
            if let Some(q) = hosting.query_active_subtab() {
                action = Some(Action::Hosting(q));
            }
        }
    });
    action
}

fn draw_subtab_body(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
    compact: bool,
) -> Option<Action> {
    match hosting.sub_tab {
        SubTab::PullRequests => draw_prs(ui, hosting, c, compact),
        SubTab::Issues => draw_issues(ui, hosting, c, compact),
        SubTab::Notifications => draw_notifications(ui, hosting, c, compact),
    }
}

#[allow(clippy::too_many_lines)]
fn draw_prs(
    ui: &mut Ui,
    hosting: &mut HostingState,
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

    let items = hosting.prs.as_ref().map_or_default(|p| p.items.clone());
    if items.is_empty() {
        ui.weak("No pull/merge requests loaded.");
        return None;
    }

    let show_list = !compact || !hosting.compact_detail;
    let show_detail = !compact || hosting.compact_detail;

    if show_list {
        ScrollArea::vertical()
            .id_salt("hosting-pr-list")
            .max_height(if compact {
                ui.available_height()
            } else {
                ui.available_height() * 0.48
            })
            .show(ui, |ui| {
                for pr in &items {
                    let selected = hosting.selected_pr == Some(pr.number);
                    let draft_tag = if pr.draft { " · draft" } else { "" };
                    let label = format!(
                        "#{}  {}  ·  {} · {}{}",
                        pr.number,
                        pr.title.as_str(),
                        pr.author.as_str(),
                        state_label(pr.state),
                        draft_tag
                    );
                    if ui.selectable_label(selected, label).clicked() {
                        hosting.selected_pr = Some(pr.number);
                        if compact {
                            hosting.compact_detail = true;
                        }
                    }
                }
            });
    }

    if !compact {
        ui.separator();
    }

    if show_detail {
        if compact && ui.button("← Back to list").clicked() {
            hosting.compact_detail = false;
        }
        if let Some(pr) = hosting
            .selected_pr
            .and_then(|n| items.iter().find(|p| p.number == n))
        {
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("#{} {}", pr.number, pr.title.as_str()));
                ui.label(
                    RichText::new(format!(
                        "{} → {}",
                        pr.source_branch.as_str(),
                        pr.target_branch.as_str()
                    ))
                    .monospace()
                    .color(c.dim),
                );
                ui.menu_button("Check out ▾", |ui| {
                    if ui.button("Check out branch…").clicked() {
                        hosting.checkout_modal = Some(CheckoutPrForm {
                            remote_name: remote_name.clone(),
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
                            remote_name: remote_name.clone(),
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
                    action = checked_open_action(pr.web_url.as_str(), &host);
                }
            });
            ui.label(
                RichText::new(format!(
                    "Author: {} · State: {}{}",
                    pr.author.as_str(),
                    state_label(pr.state),
                    if pr.draft { " · Draft" } else { "" }
                ))
                .small()
                .color(c.dim),
            );
            if !pr.labels.is_empty() {
                let labels: Vec<&str> = pr
                    .labels
                    .iter()
                    .map(witty_protocol::WireText::as_str)
                    .collect();
                ui.label(RichText::new(format!("Labels: {}", labels.join(", "))).small());
            }
            ScrollArea::vertical()
                .id_salt("hosting-pr-body")
                .show(ui, |ui| {
                    ui.label(if pr.body.is_empty() {
                        "No description."
                    } else {
                        pr.body.as_str()
                    });
                });
        }
    }
    action
}

fn draw_issues(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
    compact: bool,
) -> Option<Action> {
    let mut action = None;
    let host = hosting
        .selected_account
        .as_ref()
        .map_or_default(|a| a.host.as_str().to_owned());
    let items = hosting.issues.as_ref().map_or_default(|p| p.items.clone());
    if items.is_empty() {
        ui.weak("No issues loaded.");
        return None;
    }

    let show_list = !compact || !hosting.compact_detail;
    let show_detail = !compact || hosting.compact_detail;

    if show_list {
        ScrollArea::vertical()
            .id_salt("hosting-issue-list")
            .max_height(if compact {
                ui.available_height()
            } else {
                ui.available_height() * 0.48
            })
            .show(ui, |ui| {
                for issue in &items {
                    let selected = hosting.selected_issue == Some(issue.number);
                    let label = format!(
                        "#{}  {}  ·  {} · {}",
                        issue.number,
                        issue.title.as_str(),
                        issue.author.as_str(),
                        state_label(issue.state)
                    );
                    if ui.selectable_label(selected, label).clicked() {
                        hosting.selected_issue = Some(issue.number);
                        if compact {
                            hosting.compact_detail = true;
                        }
                    }
                }
            });
    }

    if !compact {
        ui.separator();
    }

    if show_detail {
        if compact && ui.button("← Back to list").clicked() {
            hosting.compact_detail = false;
        }
        if let Some(issue) = hosting
            .selected_issue
            .and_then(|n| items.iter().find(|i| i.number == n))
        {
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("#{} {}", issue.number, issue.title.as_str()));
                if !issue.web_url.is_empty() && ui.button("Open in browser").clicked() {
                    action = checked_open_action(issue.web_url.as_str(), &host);
                }
            });
            ui.label(
                RichText::new(format!(
                    "Author: {} · State: {}",
                    issue.author.as_str(),
                    state_label(issue.state)
                ))
                .small()
                .color(c.dim),
            );
            if !issue.labels.is_empty() {
                let labels: Vec<&str> = issue
                    .labels
                    .iter()
                    .map(witty_protocol::WireText::as_str)
                    .collect();
                ui.label(RichText::new(format!("Labels: {}", labels.join(", "))).small());
            }
            ScrollArea::vertical()
                .id_salt("hosting-issue-body")
                .show(ui, |ui| {
                    ui.label(if issue.body.is_empty() {
                        "No description."
                    } else {
                        issue.body.as_str()
                    });
                });
        }
    }
    action
}

fn draw_notifications(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
    _compact: bool,
) -> Option<Action> {
    let mut action = None;
    let account = hosting.selected_account.clone()?;
    let items = hosting
        .notifications
        .as_ref()
        .map_or_default(|p| p.items.clone());
    if items.is_empty() {
        ui.weak("No notifications.");
        return None;
    }
    ScrollArea::vertical()
        .id_salt("hosting-notif-list")
        .show(ui, |ui| {
            for notif in &items {
                ui.horizontal_wrapped(|ui| {
                    let unread_text = if notif.unread { "Unread" } else { "Read" };
                    ui.strong(format!(
                        "[{}] {} · {}",
                        unread_text,
                        notif.repo_full_name.as_str(),
                        notif.title.as_str()
                    ));
                    ui.label(
                        RichText::new(format!(
                            "{} · {}",
                            notif.kind.as_str(),
                            notif.reason.as_str()
                        ))
                        .small()
                        .color(c.dim),
                    );
                    if !notif.web_url.is_empty() && ui.small_button("Open in browser").clicked() {
                        action = checked_open_action(notif.web_url.as_str(), account.host.as_str());
                    }
                    if notif.unread && ui.small_button("Mark read").clicked() {
                        action = Some(Action::Hosting(HostingQuery::MarkNotificationRead {
                            account: account.clone(),
                            thread_id: notif.id.clone(),
                        }));
                    }
                });
            }
        });
    action
}
