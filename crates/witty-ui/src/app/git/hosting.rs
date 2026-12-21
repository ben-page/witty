//! Git hosting UI state and rendering (4th top-level sidebar destination `Hosting` and
//! `Hosted Repositories` in the Git picker). Window-local; never saved in workspace layouts
//! and never sends network/CLI queries until the user explicitly opens Hosting.
//! In-repo views live in `views`, picker discovery in `picker`, dialogs in `modals`,
//! and shared chrome-native surfaces and rows in `widgets`.
//! `defaults` identifies the default branch from hosted metadata and local remote HEADs.

mod defaults;
pub(super) use defaults::{DefaultBranch, Defaults};
mod modals;
pub(super) mod picker;
pub(super) mod views;
pub(super) mod widgets;

use witty_core::hosting::{HostName, validate_browser_url};
use witty_protocol::hosting::{
    AccountIdView, AccountView, DeleteReviewView, HostedRepoView, HostingAnswer, HostingErrorView,
    HostingNotificationView, HostingQuery, IssueView, ItemStateView, MatchedRemoteView,
    ProviderKindView, ProviderSummaryView, PullRequestView, RateLimitView, VisibilityView,
};
use witty_protocol::{WireName, WireText};

use super::Action;

/// Active sub-tab inside the in-repo `Hosting` view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SubTab {
    #[default]
    PullRequests,
    Issues,
    Notifications,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum CheckoutMode {
    #[default]
    Branch,
    Worktree,
}

pub(super) struct AuthLoginForm {
    pub provider: ProviderKindView,
    pub host: String,
    pub error: Option<String>,
}

pub(super) struct CreateRepoForm {
    pub name: String,
    pub description: String,
    pub owner: String,
    pub visibility: VisibilityView,
    pub confirming: bool,
    pub error: Option<String>,
}

impl Default for CreateRepoForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            owner: String::new(),
            visibility: VisibilityView::Private,
            confirming: false,
            error: None,
        }
    }
}

#[derive(Default)]
pub(super) struct CreateIssueForm {
    pub title: String,
    pub body: String,
    pub error: Option<String>,
}

#[derive(Default)]
pub(super) struct CreatePrForm {
    pub title: String,
    pub body: String,
    pub head_branch: String,
    pub base_branch: String,
    pub draft: bool,
    pub error: Option<String>,
}

pub(super) struct CheckoutPrForm {
    pub remote_name: String,
    pub number: u64,
    pub branch: String,
    pub mode: CheckoutMode,
    pub worktree_path: String,
    pub error: Option<String>,
}

pub(super) struct DeleteModal {
    pub review: DeleteReviewView,
    pub typed: String,
}

pub(super) struct PageData<T> {
    pub page: u32,
    pub has_next: bool,
    pub has_prev: bool,
    pub items: Vec<T>,
}

#[allow(clippy::struct_excessive_bools)] // Independent UI filter, discovery, and disclosure flags.
pub(super) struct HostingState {
    pub defaults: Defaults,
    pub discovered: bool,
    pub picker_open: bool,
    pub providers: Vec<ProviderSummaryView>,
    pub accounts: Vec<AccountView>,
    pub preferred_accounts: Vec<AccountIdView>,
    pub remotes: Vec<MatchedRemoteView>,
    pub selected_remote: Option<String>,
    pub selected_account: Option<AccountIdView>,
    pub sub_tab: SubTab,
    pub state_filter: ItemStateView,
    pub query: String,
    pub mine_only: bool,
    pub unread_only: bool,
    pub participating: bool,
    pub page: u32,
    pub repos: Option<PageData<HostedRepoView>>,
    pub issues: Option<PageData<IssueView>>,
    pub prs: Option<PageData<PullRequestView>>,
    pub notifications: Option<PageData<HostingNotificationView>>,
    pub unread_badge: Option<usize>,
    pub rate_limit: Option<RateLimitView>,
    pub selected_issue: Option<u64>,
    pub selected_pr: Option<u64>,
    pub selected_notif: Option<String>,
    pub compact_detail: bool,
    pub pending: Option<u64>,
    pub error: Option<HostingErrorView>,
    pub status: Option<String>,
    pub created_repo: Option<HostedRepoView>,
    pub auth_modal: Option<AuthLoginForm>,
    pub create_repo_modal: Option<CreateRepoForm>,
    pub create_issue_modal: Option<CreateIssueForm>,
    pub create_pr_modal: Option<CreatePrForm>,
    pub checkout_modal: Option<CheckoutPrForm>,
    pub delete_modal: Option<DeleteModal>,
}

impl Default for HostingState {
    fn default() -> Self {
        Self {
            defaults: Defaults::default(),
            discovered: false,
            picker_open: false,
            providers: Vec::new(),
            accounts: Vec::new(),
            preferred_accounts: Vec::new(),
            remotes: Vec::new(),
            selected_remote: None,
            selected_account: None,
            sub_tab: SubTab::PullRequests,
            state_filter: ItemStateView::Open,
            query: String::new(),
            mine_only: false,
            unread_only: true,
            participating: false,
            page: 1,
            repos: None,
            issues: None,
            prs: None,
            notifications: None,
            unread_badge: None,
            rate_limit: None,
            selected_issue: None,
            selected_pr: None,
            selected_notif: None,
            compact_detail: false,
            pending: None,
            error: None,
            status: None,
            created_repo: None,
            auth_modal: None,
            create_repo_modal: None,
            create_issue_modal: None,
            create_pr_modal: None,
            checkout_modal: None,
            delete_modal: None,
        }
    }
}

impl HostingState {
    pub fn capabilities_for(
        &self,
        provider: ProviderKindView,
    ) -> Option<&witty_protocol::hosting::CapabilitiesView> {
        self.providers
            .iter()
            .find(|p| p.provider == provider)
            .map(|p| &p.capabilities)
    }

    pub fn active_remote(&self) -> Option<&MatchedRemoteView> {
        let name = self.selected_remote.as_deref()?;
        self.remotes.iter().find(|r| r.remote_name.as_str() == name)
    }

    pub fn active_provider(&self) -> Option<ProviderKindView> {
        self.selected_account
            .as_ref()
            .map(|a| a.provider)
            .or_else(|| self.active_remote().map(|r| r.provider))
    }

    pub fn supports_notifications(&self) -> bool {
        self.active_provider()
            .and_then(|p| self.capabilities_for(p))
            .is_some_and(|c| c.notifications)
    }

    pub fn supports_delete_repo(&self) -> bool {
        self.selected_account
            .as_ref()
            .and_then(|a| self.capabilities_for(a.provider))
            .is_some_and(|c| c.delete_repo)
    }

    pub fn open_auth_modal(&mut self, provider: ProviderKindView, default_host: Option<&str>) {
        let host = default_host
            .filter(|h| !h.is_empty())
            .unwrap_or(match provider {
                ProviderKindView::GitHub => "github.com",
                ProviderKindView::GitLab => "gitlab.com",
            })
            .to_owned();
        self.auth_modal = Some(AuthLoginForm {
            provider,
            host,
            error: None,
        });
    }

    #[allow(clippy::too_many_lines)] // Exhaustive dispatch over HostingAnswer variants.
    pub fn receive(
        &mut self,
        request: u64,
        answer: HostingAnswer,
        in_repo: bool,
    ) -> Option<HostingQuery> {
        if self.pending.is_some_and(|p| p != request) {
            return None;
        }
        self.pending = None;
        match answer {
            HostingAnswer::Discovered {
                providers,
                accounts,
                preferred_accounts,
                remotes,
                preferred_remote,
            } => {
                self.discovered = true;
                self.error = None;
                self.providers = providers.into_vec();
                self.accounts = accounts.into_vec();
                self.preferred_accounts = preferred_accounts.into_vec();
                self.remotes = remotes.into_vec();

                // Pick preferred or first matched remote.
                if let Some(pref) = preferred_remote
                    && self.remotes.iter().any(|r| r.remote_name == pref)
                {
                    self.selected_remote = Some(pref.into_string());
                } else if self.active_remote().is_none() {
                    self.selected_remote = self
                        .remotes
                        .first()
                        .map(|r| r.remote_name.as_str().to_owned());
                }

                // Pick matching account for active remote (in repo) or preferred/first account (in picker).
                self.reconcile_selected_account(in_repo);
                if !self.supports_notifications() && self.sub_tab == SubTab::Notifications {
                    self.sub_tab = SubTab::PullRequests;
                }
                if in_repo {
                    return self.query_active_subtab();
                }
                if self.picker_open {
                    return self.query_repos();
                }
            }
            HostingAnswer::AccountSelected(account) => {
                self.selected_account = Some(account);
                self.page = 1;
                if !self.supports_notifications() && self.sub_tab == SubTab::Notifications {
                    self.sub_tab = SubTab::PullRequests;
                }
                return if in_repo {
                    self.query_active_subtab()
                } else {
                    self.query_repos()
                };
            }
            HostingAnswer::Repos {
                page,
                has_next,
                has_prev,
                rate_limit,
                items,
            } => {
                self.error = None;
                self.rate_limit = rate_limit;
                self.repos = Some(PageData {
                    page,
                    has_next,
                    has_prev,
                    items: items.into_vec(),
                });
            }
            HostingAnswer::RepoCreated(repo) => {
                self.error = None;
                self.create_repo_modal = None;
                self.status = Some(format!("Created repository {}", repo.full_name.as_str()));
                self.created_repo = Some(*repo);
                if self.picker_open {
                    return self.query_repos();
                }
            }
            HostingAnswer::DeleteReview(review) => {
                self.error = None;
                self.delete_modal = Some(DeleteModal {
                    review: *review,
                    typed: String::new(),
                });
            }
            HostingAnswer::RepoDeleted {
                host,
                owner_path,
                repo_name,
            } => {
                self.error = None;
                self.delete_modal = None;
                self.status = Some(format!(
                    "Deleted hosted repository {}/{}/{}",
                    host.as_str(),
                    owner_path.as_str(),
                    repo_name.as_str()
                ));
                if self.picker_open {
                    return self.query_repos();
                }
            }
            HostingAnswer::DeleteCancelled => {
                self.delete_modal = None;
            }
            HostingAnswer::Issues {
                page,
                has_next,
                has_prev,
                rate_limit,
                items,
            } => {
                self.error = None;
                self.rate_limit = rate_limit;
                let vec = items.into_vec();
                if self
                    .selected_issue
                    .is_none_or(|n| !vec.iter().any(|i| i.number == n))
                {
                    self.selected_issue = vec.first().map(|i| i.number);
                }
                self.issues = Some(PageData {
                    page,
                    has_next,
                    has_prev,
                    items: vec,
                });
            }
            HostingAnswer::IssueCreated(issue) => {
                self.error = None;
                self.create_issue_modal = None;
                self.status = Some(format!("Created issue #{}", issue.number));
                self.selected_issue = Some(issue.number);
                return self.query_active_subtab();
            }
            HostingAnswer::PullRequests {
                page,
                has_next,
                has_prev,
                rate_limit,
                items,
            } => {
                self.error = None;
                self.rate_limit = rate_limit;
                let vec = items.into_vec();
                if self
                    .selected_pr
                    .is_none_or(|n| !vec.iter().any(|p| p.number == n))
                {
                    self.selected_pr = vec.first().map(|p| p.number);
                }
                self.prs = Some(PageData {
                    page,
                    has_next,
                    has_prev,
                    items: vec,
                });
            }
            HostingAnswer::PullRequestCreated(pr) => {
                self.error = None;
                self.create_pr_modal = None;
                self.status = Some(format!("Created request #{}", pr.number));
                self.selected_pr = Some(pr.number);
                return self.query_active_subtab();
            }
            HostingAnswer::CheckoutStarted => {
                self.error = None;
                self.checkout_modal = None;
            }
            HostingAnswer::Notifications {
                page,
                has_next,
                has_prev,
                rate_limit,
                items,
            } => {
                self.error = None;
                self.rate_limit = rate_limit;
                let vec = items.into_vec();
                let unread = vec.iter().filter(|n| n.unread).count();
                self.unread_badge = Some(unread);
                if self
                    .selected_notif
                    .as_deref()
                    .is_none_or(|id| !vec.iter().any(|n| n.id.as_str() == id))
                {
                    self.selected_notif = vec.first().map(|n| n.id.as_str().to_owned());
                }
                self.notifications = Some(PageData {
                    page,
                    has_next,
                    has_prev,
                    items: vec,
                });
            }
            HostingAnswer::NotificationRead(id) => {
                if let Some(page) = &mut self.notifications {
                    for n in &mut page.items {
                        if n.id == id {
                            n.unread = false;
                        }
                    }
                    self.unread_badge = Some(page.items.iter().filter(|n| n.unread).count());
                }
            }
            HostingAnswer::Failed(err) => {
                self.rate_limit = err.rate_limit.or(self.rate_limit);
                self.error = Some(*err);
            }
        }
        None
    }

    fn reconcile_selected_account(&mut self, in_repo: bool) {
        if in_repo && let Some(remote) = self.active_remote().cloned() {
            let matching =
                |a: &AccountIdView| a.provider == remote.provider && a.host == remote.host;
            if self.selected_account.as_ref().is_some_and(matching) {
                return;
            }
            if let Some(pref) = self.preferred_accounts.iter().find(|a| matching(a))
                && self.accounts.iter().any(|a| &a.id == pref)
            {
                self.selected_account = Some(pref.clone());
                return;
            }
            if let Some(acct) = self
                .accounts
                .iter()
                .find(|a| matching(&a.id) && a.active)
                .or_else(|| self.accounts.iter().find(|a| matching(&a.id)))
            {
                self.selected_account = Some(acct.id.clone());
                return;
            }
            self.selected_account = None;
            return;
        }
        if let Some(sel) = &self.selected_account
            && self.accounts.iter().any(|a| &a.id == sel)
        {
            return;
        }
        if let Some(pref) = self
            .preferred_accounts
            .iter()
            .find(|p| self.accounts.iter().any(|a| &a.id == *p))
        {
            self.selected_account = Some(pref.clone());
        } else {
            self.selected_account = self.accounts.first().map(|a| a.id.clone());
        }
    }

    pub fn query_repos(&self) -> Option<HostingQuery> {
        let account = self.selected_account.clone()?;
        Some(HostingQuery::ListRepos {
            account,
            query: WireText::cut(&self.query),
            mine_only: self.mine_only,
            page: self.page.max(1),
            per_page: 20,
        })
    }

    pub fn query_active_subtab(&self) -> Option<HostingQuery> {
        let account = self.selected_account.clone()?;
        match self.sub_tab {
            SubTab::PullRequests => {
                let remote = self.active_remote()?;
                if remote.provider != account.provider || remote.host != account.host {
                    return None;
                }
                Some(HostingQuery::ListPullRequests {
                    account,
                    remote_name: remote.remote_name.clone(),
                    state: self.state_filter,
                    query: WireText::cut(&self.query),
                    mine_only: self.mine_only,
                    page: self.page.max(1),
                    per_page: 20,
                })
            }
            SubTab::Issues => {
                let remote = self.active_remote()?;
                if remote.provider != account.provider || remote.host != account.host {
                    return None;
                }
                Some(HostingQuery::ListIssues {
                    account,
                    remote_name: remote.remote_name.clone(),
                    state: self.state_filter,
                    query: WireText::cut(&self.query),
                    mine_only: self.mine_only,
                    page: self.page.max(1),
                    per_page: 20,
                })
            }
            SubTab::Notifications => {
                if !self.supports_notifications() {
                    return None;
                }
                Some(HostingQuery::ListNotifications {
                    account,
                    unread_only: self.unread_only,
                    participating: self.participating,
                    page: self.page.max(1),
                    per_page: 20,
                })
            }
        }
    }
}

/// Validate a browser URL against the expected host before asking the desktop to open it.
pub(super) fn checked_open_action(url: &str, expected_host: &str) -> Option<Action> {
    let host = HostName::parse(expected_host).ok()?;
    if !validate_browser_url(url, &host) {
        return None;
    }
    Some(Action::OpenHostingUrl {
        url: url.to_owned(),
        host: host.as_str().to_owned(),
    })
}

pub(super) fn provider_label(provider: ProviderKindView) -> &'static str {
    match provider {
        ProviderKindView::GitHub => "GitHub",
        ProviderKindView::GitLab => "GitLab",
    }
}

pub(super) fn state_label(state: ItemStateView) -> &'static str {
    match state {
        ItemStateView::Open => "Open",
        ItemStateView::Closed => "Closed",
        ItemStateView::Merged => "Merged",
        ItemStateView::All => "All",
    }
}

pub(super) fn visibility_label(vis: VisibilityView) -> &'static str {
    match vis {
        VisibilityView::Private => "Private",
        VisibilityView::Public => "Public",
        VisibilityView::Internal => "Internal",
    }
}

pub(super) fn pr_noun(provider: Option<ProviderKindView>) -> &'static str {
    match provider {
        Some(ProviderKindView::GitLab) => "Merge Requests",
        _ => "Pull Requests",
    }
}

pub(super) fn default_pr_branch(provider: ProviderKindView, number: u64) -> String {
    match provider {
        ProviderKindView::GitHub => format!("pr/{number}"),
        ProviderKindView::GitLab => format!("mr/{number}"),
    }
}

pub(super) fn select_account_query(
    account: AccountIdView,
    remote_name: Option<&str>,
) -> HostingQuery {
    HostingQuery::SelectAccount {
        account,
        remote_name: remote_name.map(WireName::cut),
    }
}
