//! Hosted Repositories section inside the Git tab picker (`panel/picker.rs`).
//! Uses a framed card with a distinct header bar, keeps cloning at the forefront,
//! hides standalone Sign in once signed in, and tucks rare/destructive actions behind `⋯`.

use egui::{Align, Button, ComboBox, Frame, Layout, Margin, RichText, Stroke, TextEdit, Ui};
use witty_protocol::hosting::{HostingQuery, ProviderKindView};

use super::super::Action;
use super::{
    CreateRepoForm, HostingState, checked_open_action, modals, provider_label,
    select_account_query, visibility_label, widgets,
};
use crate::chrome::ChromeColors;

pub(in crate::app::git) fn draw(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
    home: Option<&str>,
) -> Option<Action> {
    let mut action = None;
    ui.add_space(4.0);
    Frame::new()
        .fill(c.git_panel)
        .stroke(Stroke::new(1.0, c.divider))
        .corner_radius(6.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            widgets::bar_bottom_divider(ui, c.card_header, Margin::symmetric(12, 8), c, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Hosted Repositories")
                            .font(crate::chrome::medium(14.0))
                            .color(c.strong),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let toggle_label = if hosting.picker_open {
                            "Hide"
                        } else {
                            "Browse GitHub / GitLab…"
                        };
                        if ui.button(toggle_label).clicked() {
                            hosting.picker_open = !hosting.picker_open;
                            if hosting.picker_open && !hosting.discovered {
                                action = Some(Action::Hosting(HostingQuery::Discover));
                            }
                        }
                    });
                });
            });

            if hosting.picker_open {
                Frame::new()
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        action = draw_picker_header(ui, hosting, c).or(action.take());
                        action = draw_picker_notices(ui, hosting, c).or(action.take());
                        action = draw_picker_repos(ui, hosting, c).or(action.take());
                    });
            }
        });

    action = modals::draw_all(ui, hosting, c, home).or(action);
    action
}

fn draw_picker_header(ui: &mut Ui, hosting: &mut HostingState, c: &ChromeColors) -> Option<Action> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if hosting.accounts.len() > 1 {
            let acct_label = hosting.selected_account.as_ref().map_or_else(
                || "Select account".to_owned(),
                |a| {
                    format!(
                        "{} · {} · {}",
                        provider_label(a.provider),
                        a.host.as_str(),
                        a.login.as_str()
                    )
                },
            );
            ComboBox::from_id_salt("picker-hosting-account")
                .selected_text(acct_label)
                .show_ui(ui, |ui| {
                    for acct in &hosting.accounts {
                        let text = format!(
                            "{} · {} · {}",
                            provider_label(acct.id.provider),
                            acct.id.host.as_str(),
                            acct.id.login.as_str()
                        );
                        let selected = hosting.selected_account.as_ref() == Some(&acct.id);
                        if ui.selectable_label(selected, text).clicked() {
                            action =
                                Some(Action::Hosting(select_account_query(acct.id.clone(), None)));
                        }
                    }
                });
        } else if let Some(acct) = &hosting.selected_account {
            widgets::context_pill(
                ui,
                &format!(
                    "{} · {} · {}",
                    provider_label(acct.provider),
                    acct.host.as_str(),
                    acct.login.as_str()
                ),
                "Active hosting account",
                c,
            );
        }

        if hosting.selected_account.is_none() {
            if hosting.discovered && widgets::accent_button(ui, "Sign in in terminal…", c).clicked()
            {
                let prov = hosting
                    .active_provider()
                    .unwrap_or(ProviderKindView::GitHub);
                hosting.open_auth_modal(prov, None);
            }
        } else if ui.button("Create repository…").clicked() {
            hosting.create_repo_modal = Some(CreateRepoForm::default());
        }

        if ui.button("Refresh").clicked() {
            action = Some(Action::Hosting(HostingQuery::Discover));
        }

        widgets::overflow_menu(ui, "More account actions", c, |ui| {
            if ui.button("Add or switch account…").clicked() {
                let prov = hosting
                    .active_provider()
                    .unwrap_or(ProviderKindView::GitHub);
                hosting.open_auth_modal(prov, None);
                ui.close();
            }
            if ui.button("Refresh accounts").clicked() {
                action = Some(Action::Hosting(HostingQuery::Discover));
                ui.close();
            }
        });

        if hosting.pending.is_some() {
            ui.spinner();
        }
    });
    action
}

fn draw_picker_notices(ui: &mut Ui, hosting: &HostingState, c: &ChromeColors) -> Option<Action> {
    let mut action = None;
    if let Some(err) = &hosting.error {
        ui.colored_label(c.error_text, err.message.as_str());
    }
    if let Some(status) = &hosting.status {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(c.link_text, status);
            if let Some(repo) = hosting.created_repo.clone()
                && let Some(url) = repo.https_url.or(repo.ssh_url)
                && ui.small_button("Clone…").clicked()
            {
                action = Some(Action::PrefillClone(url.as_str().to_owned()));
            }
        });
    }
    action
}

fn draw_picker_repos(ui: &mut Ui, hosting: &mut HostingState, c: &ChromeColors) -> Option<Action> {
    let mut action = None;
    let account = hosting.selected_account.clone()?;

    ui.horizontal_wrapped(|ui| {
        let edit = crate::chrome::text_field(
            ui,
            c,
            TextEdit::singleline(&mut hosting.query)
                .hint_text("Search hosted repositories…")
                .desired_width(220.0),
        );
        let submit = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button("Search").clicked() || submit {
            hosting.page = 1;
            if let Some(q) = hosting.query_repos() {
                action = Some(Action::Hosting(q));
            }
        }
        if ui.checkbox(&mut hosting.mine_only, "Mine").changed() {
            hosting.page = 1;
            if let Some(q) = hosting.query_repos() {
                action = Some(Action::Hosting(q));
            }
        }
    });

    let can_delete = hosting.supports_delete_repo();
    let Some(page) = hosting.repos.as_ref() else {
        return action;
    };
    if page.items.is_empty() {
        ui.weak("No repositories found.");
    }
    for repo in &page.items {
        action = draw_picker_repo_card(ui, repo, &account, can_delete, c).or(action);
    }

    let has_prev = page.has_prev;
    let has_next = page.has_next;
    let cur_page = page.page;
    ui.horizontal(|ui| {
        if ui.add_enabled(has_prev, Button::new("Prev")).clicked() {
            hosting.page = cur_page.saturating_sub(1).max(1);
            if let Some(q) = hosting.query_repos() {
                action = Some(Action::Hosting(q));
            }
        }
        ui.label(RichText::new(format!("Page {cur_page}")).size(12.0));
        if ui.add_enabled(has_next, Button::new("Next")).clicked() {
            hosting.page = cur_page.saturating_add(1);
            if let Some(q) = hosting.query_repos() {
                action = Some(Action::Hosting(q));
            }
        }
    });
    action
}

fn draw_picker_repo_card(
    ui: &mut Ui,
    repo: &witty_protocol::hosting::HostedRepoView,
    account: &witty_protocol::hosting::AccountIdView,
    can_delete: bool,
    c: &ChromeColors,
) -> Option<Action> {
    let mut action = None;
    Frame::new()
        .fill(c.card)
        .stroke(Stroke::new(1.0, c.card_edge))
        .corner_radius(5.0)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(repo.full_name.as_str())
                                .font(crate::chrome::medium(13.5))
                                .color(c.strong),
                        );
                        widgets::tag_chip(ui, visibility_label(repo.visibility), false, c);
                    });
                    if !repo.description.is_empty() {
                        ui.label(
                            RichText::new(repo.description.as_str())
                                .size(12.0)
                                .color(c.card_dim),
                        );
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    widgets::overflow_menu(ui, "More repository actions", c, |ui| {
                        if !repo.web_url.is_empty() && ui.button("Open in browser").clicked() {
                            action =
                                checked_open_action(repo.web_url.as_str(), account.host.as_str());
                            ui.close();
                        }
                        if can_delete {
                            ui.separator();
                            if ui
                                .button(RichText::new("Delete repository…").color(c.error_text))
                                .clicked()
                            {
                                action = Some(Action::Hosting(HostingQuery::PrepareDeleteRepo {
                                    account: account.clone(),
                                    repo_handle: repo.handle,
                                }));
                                ui.close();
                            }
                        }
                    });
                    if let Some(ssh) = &repo.ssh_url
                        && ui.button("Clone SSH").clicked()
                    {
                        action = Some(Action::PrefillClone(ssh.as_str().to_owned()));
                    }
                    if let Some(https) = &repo.https_url
                        && widgets::accent_button(ui, "Clone HTTPS", c).clicked()
                    {
                        action = Some(Action::PrefillClone(https.as_str().to_owned()));
                    }
                });
            });
        });
    action
}
