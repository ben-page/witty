//! Modals for Hosting workflows: destructive typed-confirmation repo deletion, CLI sign-in,
//! two-step repository creation, issue/PR creation, and PR/MR checkout (branch or new worktree).

use egui::{Button, ComboBox, RichText, TextEdit, Ui};
use witty_core::git::{manage::valid_name, valid_folder};
use witty_core::hosting::HostName;
use witty_protocol::hosting::{HostingQuery, ProviderKindView, VisibilityView};
use witty_protocol::{WireName, WirePath, WireText};

use super::super::{Action, write};
use super::{CheckoutMode, HostingState, provider_label, visibility_label};
use crate::chrome::ChromeColors;

pub(super) fn draw_all(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
    home: Option<&str>,
) -> Option<Action> {
    draw_delete_modal(ui, hosting, c)
        .or_else(|| draw_auth_modal(ui, hosting, c))
        .or_else(|| draw_create_repo_modal(ui, hosting, c))
        .or_else(|| draw_create_issue_modal(ui, hosting, c))
        .or_else(|| draw_create_pr_modal(ui, hosting, c))
        .or_else(|| draw_checkout_modal(ui, hosting, c, home))
}

fn draw_delete_modal(ui: &mut Ui, hosting: &mut HostingState, c: &ChromeColors) -> Option<Action> {
    let modal = hosting.delete_modal.as_mut()?;
    let expected = modal.review.expected_confirmation.as_str().to_owned();
    let token = modal.review.token;
    let host = modal.review.host.as_str().to_owned();
    let owner = modal.review.owner_path.as_str().to_owned();
    let repo = modal.review.repo_name.as_str().to_owned();
    let acct = format!(
        "{} · {}",
        provider_label(modal.review.account.provider),
        modal.review.account.login.as_str()
    );

    let mut action = None;
    let (_, dismissed) = write::modal(ui, "hosting-delete-repo", c, 520.0, |ui, footer| {
        footer.close = "Cancel";
        ui.heading("Delete hosted repository?");
        ui.colored_label(
            c.error_text,
            "This permanently deletes the repository on the hosting server. Local clones are not removed, and this cannot be undone.",
        );
        ui.label(format!("Account: {acct}"));
        ui.label(format!("Host: {host}"));
        ui.label(format!("Repository: {owner}/{repo}"));
        ui.separator();
        ui.label("Type the exact target below to confirm permanent deletion:");
        ui.label(RichText::new(&expected).monospace().strong());
        ui.add(
            TextEdit::singleline(&mut modal.typed)
                .font(egui::TextStyle::Monospace)
                .hint_text(&expected)
                .desired_width(f32::INFINITY),
        );
        let exact = modal.typed == expected;
        let btn = Button::new(RichText::new("Delete hosted repository").color(c.accent_text))
            .fill(if exact { c.error_text } else { c.button });
        if ui.add_enabled(exact, btn).clicked() {
            action = Some(Action::Hosting(HostingQuery::ConfirmDeleteRepo {
                token,
                confirmation: WireText::cut(&modal.typed),
            }));
        }
        None::<()>
    });

    if dismissed {
        hosting.delete_modal = None;
        return Some(Action::Hosting(HostingQuery::CancelDeleteRepo { token }));
    }
    action
}

fn draw_auth_modal(ui: &mut Ui, hosting: &mut HostingState, c: &ChromeColors) -> Option<Action> {
    let form = hosting.auth_modal.as_mut()?;
    let mut action = None;
    let (_, dismissed) = write::modal(ui, "hosting-auth-login", c, 460.0, |ui, footer| {
        footer.close = "Cancel";
        ui.heading("Sign in in terminal");
        ui.label(
            "Witty opens a new terminal tab running the provider CLI's login flow. Credentials stay in gh/glab and are never stored by Witty.",
        );
        ui.horizontal(|ui| {
            ui.label("Provider:");
            if ui
                .selectable_label(form.provider == ProviderKindView::GitHub, "GitHub (gh)")
                .clicked()
            {
                form.provider = ProviderKindView::GitHub;
                if form.host == "gitlab.com" {
                    form.host = "github.com".into();
                }
            }
            if ui
                .selectable_label(form.provider == ProviderKindView::GitLab, "GitLab (glab)")
                .clicked()
            {
                form.provider = ProviderKindView::GitLab;
                if form.host == "github.com" {
                    form.host = "gitlab.com".into();
                }
            }
        });
        ui.label("Hostname:");
        ui.add(
            TextEdit::singleline(&mut form.host)
                .font(egui::TextStyle::Monospace)
                .hint_text("github.com or self-hosted.example")
                .desired_width(f32::INFINITY),
        );
        if let Some(err) = &form.error {
            ui.colored_label(c.error_text, err);
        }
        let parsed = HostName::parse(form.host.trim());
        if ui
            .add_enabled(parsed.is_ok(), Button::new("Launch login in terminal"))
            .clicked()
            && let Ok(valid_host) = parsed
        {
            let cli = match form.provider {
                ProviderKindView::GitHub => "gh",
                ProviderKindView::GitLab => "glab",
            };
            action = Some(Action::LaunchCli(vec![
                cli.to_owned(),
                "auth".to_owned(),
                "login".to_owned(),
                "--hostname".to_owned(),
                valid_host.as_str().to_owned(),
            ]));
        }
        None::<()>
    });
    if dismissed || action.is_some() {
        hosting.auth_modal = None;
    }
    action
}

fn draw_create_repo_modal(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
) -> Option<Action> {
    let account = hosting.selected_account.clone()?;
    let form = hosting.create_repo_modal.as_mut()?;
    let mut action = None;
    let (_, dismissed) = write::modal(ui, "hosting-create-repo", c, 480.0, |ui, footer| {
        footer.close = "Cancel";
        ui.heading("Create hosted repository");
        ui.label(format!(
            "Target: {} · {} · {}",
            provider_label(account.provider),
            account.host.as_str(),
            account.login.as_str()
        ));
        if form.confirming {
            let owner_disp = if form.owner.trim().is_empty() {
                account.login.as_str()
            } else {
                form.owner.trim()
            };
            ui.label(format!("Provider: {}", provider_label(account.provider)));
            ui.label(format!("Host: {}", account.host.as_str()));
            ui.label(format!("Account: {}", account.login.as_str()));
            ui.label(format!("Repository: {owner_disp}/{}", form.name.trim()));
            ui.label(format!("Visibility: {}", visibility_label(form.visibility)));
            ui.horizontal(|ui| {
                if ui.button("Back").clicked() {
                    form.confirming = false;
                }
                if ui.button("Create repository").clicked() {
                    let owner = form
                        .owner
                        .trim()
                        .is_empty()
                        .then_some(())
                        .map_or_else(|| Some(WireText::cut(form.owner.trim())), |()| None);
                    action = Some(Action::Hosting(HostingQuery::CreateRepo {
                        account: account.clone(),
                        name: WireText::cut(form.name.trim()),
                        description: WireText::cut(form.description.trim()),
                        visibility: form.visibility,
                        owner,
                    }));
                }
            });
        } else {
            ui.label("Repository name:");
            ui.add(TextEdit::singleline(&mut form.name).desired_width(f32::INFINITY));
            ui.label("Owner / org / namespace (optional, defaults to your account):");
            ui.add(TextEdit::singleline(&mut form.owner).desired_width(f32::INFINITY));
            ui.label("Description (optional):");
            ui.add(TextEdit::singleline(&mut form.description).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                ui.label("Visibility:");
                ComboBox::from_id_salt("create-repo-vis")
                    .selected_text(visibility_label(form.visibility))
                    .show_ui(ui, |ui| {
                        for vis in [
                            VisibilityView::Private,
                            VisibilityView::Public,
                            VisibilityView::Internal,
                        ] {
                            if ui
                                .selectable_label(form.visibility == vis, visibility_label(vis))
                                .clicked()
                            {
                                form.visibility = vis;
                            }
                        }
                    });
            });
            if let Some(err) = &form.error {
                ui.colored_label(c.error_text, err);
            }
            let valid = !form.name.trim().is_empty() && !form.name.contains('/');
            if ui.add_enabled(valid, Button::new("Review…")).clicked() {
                form.confirming = true;
            }
        }
        None::<()>
    });
    if dismissed {
        hosting.create_repo_modal = None;
    }
    action
}

fn draw_create_issue_modal(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
) -> Option<Action> {
    let account = hosting.selected_account.clone()?;
    let remote = hosting.active_remote().cloned()?;
    let form = hosting.create_issue_modal.as_mut()?;
    let mut action = None;
    let (_, dismissed) = write::modal(ui, "hosting-create-issue", c, 500.0, |ui, footer| {
        footer.close = "Cancel";
        ui.heading("Create issue");
        ui.label(format!(
            "Target: {}/{}/{}",
            remote.host.as_str(),
            remote.owner_path.as_str(),
            remote.repo_name.as_str()
        ));
        ui.label("Title:");
        ui.add(TextEdit::singleline(&mut form.title).desired_width(f32::INFINITY));
        ui.label("Description:");
        ui.add(
            TextEdit::multiline(&mut form.body)
                .desired_rows(5)
                .desired_width(f32::INFINITY),
        );
        if let Some(err) = &form.error {
            ui.colored_label(c.error_text, err);
        }
        if ui
            .add_enabled(!form.title.trim().is_empty(), Button::new("Create issue"))
            .clicked()
        {
            action = Some(Action::Hosting(HostingQuery::CreateIssue {
                account: account.clone(),
                remote_name: remote.remote_name.clone(),
                title: WireText::cut(form.title.trim()),
                body: WireText::cut(&form.body),
            }));
        }
        None::<()>
    });
    if dismissed {
        hosting.create_issue_modal = None;
    }
    action
}

fn draw_create_pr_modal(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
) -> Option<Action> {
    let account = hosting.selected_account.clone()?;
    let remote = hosting.active_remote().cloned()?;
    let form = hosting.create_pr_modal.as_mut()?;
    let mut action = None;
    let heading = if account.provider == ProviderKindView::GitLab {
        "Create merge request"
    } else {
        "Create pull request"
    };
    let (_, dismissed) = write::modal(ui, "hosting-create-pr", c, 500.0, |ui, footer| {
        footer.close = "Cancel";
        ui.heading(heading);
        ui.label(format!(
            "Target: {}/{}/{}",
            remote.host.as_str(),
            remote.owner_path.as_str(),
            remote.repo_name.as_str()
        ));
        ui.label("Title:");
        ui.add(TextEdit::singleline(&mut form.title).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            ui.label("Source branch:");
            ui.add(TextEdit::singleline(&mut form.head_branch).desired_width(140.0));
            ui.label("Target branch:");
            ui.add(TextEdit::singleline(&mut form.base_branch).desired_width(140.0));
        });
        ui.checkbox(&mut form.draft, "Open as draft");
        ui.label("Description:");
        ui.add(
            TextEdit::multiline(&mut form.body)
                .desired_rows(5)
                .desired_width(f32::INFINITY),
        );
        if let Some(err) = &form.error {
            ui.colored_label(c.error_text, err);
        }
        let valid = !form.title.trim().is_empty()
            && !form.head_branch.trim().is_empty()
            && !form.base_branch.trim().is_empty();
        if ui.add_enabled(valid, Button::new(heading)).clicked() {
            action = Some(Action::Hosting(HostingQuery::CreatePullRequest {
                account: account.clone(),
                remote_name: remote.remote_name.clone(),
                title: WireText::cut(form.title.trim()),
                body: WireText::cut(&form.body),
                head_branch: WireName::cut(form.head_branch.trim()),
                base_branch: WireName::cut(form.base_branch.trim()),
                draft: form.draft,
            }));
        }
        None::<()>
    });
    if dismissed {
        hosting.create_pr_modal = None;
    }
    action
}

fn draw_checkout_modal(
    ui: &mut Ui,
    hosting: &mut HostingState,
    c: &ChromeColors,
    home: Option<&str>,
) -> Option<Action> {
    let form = hosting.checkout_modal.as_mut()?;
    let mut action = None;
    let (_, dismissed) = write::modal(ui, "hosting-checkout-pr", c, 500.0, |ui, footer| {
        footer.close = "Cancel";
        ui.heading(format!("Check out #{}", form.number));
        ui.horizontal(|ui| {
            ui.selectable_value(&mut form.mode, CheckoutMode::Branch, "Check out branch");
            ui.selectable_value(
                &mut form.mode,
                CheckoutMode::Worktree,
                "Check out in new worktree",
            );
        });
        ui.label("Local branch name:");
        ui.add(
            TextEdit::singleline(&mut form.branch)
                .font(egui::TextStyle::Monospace)
                .desired_width(f32::INFINITY),
        );
        let branch_ok = valid_name(form.branch.trim());
        let path = match form.mode {
            CheckoutMode::Branch => None,
            CheckoutMode::Worktree => {
                ui.label("New linked worktree folder");
                ui.add(
                    TextEdit::singleline(&mut form.worktree_path)
                        .font(egui::TextStyle::Monospace)
                        .hint_text(if home.is_some() {
                            "~/projects/review-pr"
                        } else {
                            "/projects/review-pr"
                        })
                        .desired_width(f32::INFINITY),
                );
                Some(crate::home_path::expand(form.worktree_path.trim(), home))
            }
        };
        if let Some(err) = &form.error {
            ui.colored_label(c.error_text, err);
        }
        let path_ok = path.as_deref().is_none_or(valid_folder);
        if ui
            .add_enabled(branch_ok && path_ok, Button::new("Review checkout…"))
            .clicked()
        {
            action = Some(Action::Hosting(HostingQuery::CheckoutPullRequest {
                remote_name: WireName::cut(&form.remote_name),
                number: form.number,
                branch: WireName::cut(form.branch.trim()),
                worktree_path: path.and_then(WirePath::new),
            }));
        }
        None::<()>
    });
    if dismissed {
        hosting.checkout_modal = None;
    }
    action
}
