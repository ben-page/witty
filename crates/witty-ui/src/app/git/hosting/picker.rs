//! Hosted Repositories section inside the Git tab picker (`panel/picker.rs`).

use egui::{Button, ComboBox, RichText, TextEdit, Ui};
use witty_protocol::hosting::{HostingQuery, ProviderKindView};

use super::super::Action;
use super::{
    CreateRepoForm, HostingState, checked_open_action, modals, provider_label,
    select_account_query, visibility_label,
};
use crate::chrome::ChromeColors;

#[allow(clippy::too_many_lines)]
pub(in crate::app::git) fn draw(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
    home: Option<&str>,
) -> Option<Action> {
    let mut action = None;
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.strong("Hosted Repositories");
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

    if !hosting.picker_open {
        if let Some(a) = modals::draw_all(ui, hosting, c, home) {
            action = Some(a);
        }
        return action;
    }

    // Account selector + Sign in + Create repo + Refresh
    ui.horizontal_wrapped(|ui| {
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
                        action = Some(Action::Hosting(select_account_query(acct.id.clone(), None)));
                    }
                }
            });

        if ui.button("Sign in in terminal…").clicked() {
            let prov = hosting
                .active_provider()
                .unwrap_or(ProviderKindView::GitHub);
            hosting.open_auth_modal(prov, None);
        }
        if hosting.selected_account.is_some() && ui.button("Create repository…").clicked() {
            hosting.create_repo_modal = Some(CreateRepoForm::default());
        }
        if ui.button("Refresh accounts").clicked() {
            action = Some(Action::Hosting(HostingQuery::Discover));
        }
        if hosting.pending.is_some() {
            ui.spinner();
        }
    });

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

    if let Some(account) = hosting.selected_account.clone() {
        ui.horizontal_wrapped(|ui| {
            let edit = ui.add(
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
        if let Some(page) = hosting.repos.as_ref() {
            if page.items.is_empty() {
                ui.weak("No repositories found.");
            }
            for repo in &page.items {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(repo.full_name.as_str());
                    ui.label(
                        RichText::new(visibility_label(repo.visibility))
                            .small()
                            .color(c.dim),
                    );
                    if let Some(https) = &repo.https_url
                        && ui.small_button("Clone HTTPS").clicked()
                    {
                        action = Some(Action::PrefillClone(https.as_str().to_owned()));
                    }
                    if let Some(ssh) = &repo.ssh_url
                        && ui.small_button("Clone SSH").clicked()
                    {
                        action = Some(Action::PrefillClone(ssh.as_str().to_owned()));
                    }
                    if !repo.web_url.is_empty() && ui.small_button("Open").clicked() {
                        action = checked_open_action(repo.web_url.as_str(), account.host.as_str());
                    }
                    if can_delete && ui.small_button("Delete repository…").clicked() {
                        action = Some(Action::Hosting(HostingQuery::PrepareDeleteRepo {
                            account: account.clone(),
                            repo_handle: repo.handle,
                        }));
                    }
                });
                if !repo.description.is_empty() {
                    ui.label(
                        RichText::new(repo.description.as_str())
                            .small()
                            .color(c.dim),
                    );
                }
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
                ui.label(format!("Page {cur_page}"));
                if ui.add_enabled(has_next, Button::new("Next")).clicked() {
                    hosting.page = cur_page.saturating_add(1);
                    if let Some(q) = hosting.query_repos() {
                        action = Some(Action::Hosting(q));
                    }
                }
            });
        }
    }

    if let Some(a) = modals::draw_all(ui, hosting, c, home) {
        action = Some(a);
    }
    action
}
