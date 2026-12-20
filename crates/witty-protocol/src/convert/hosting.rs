//! Conversions between `witty_core::hosting` types and `witty_protocol::hosting` wire views.

use witty_core::hosting::{
    Account, AccountId, AccountState, Capabilities, HostName, HostedRepo, HostingError, Issue,
    ItemState, Notification, ProviderKind, PullRequest, RateLimit, RemoteTarget, Visibility,
};

use crate::hosting::{
    AccountIdView, AccountStateView, AccountView, CapabilitiesView, HostedRepoView,
    HostingErrorKind, HostingErrorView, HostingNotificationView, IssueView, ItemStateView,
    MatchedRemoteView, ProviderKindView, PullRequestView, RateLimitView, VisibilityView,
};
use crate::{WireName, WireText, WireVec};

impl From<ProviderKind> for ProviderKindView {
    fn from(kind: ProviderKind) -> Self {
        match kind {
            ProviderKind::GitHub => Self::GitHub,
            ProviderKind::GitLab => Self::GitLab,
        }
    }
}

impl From<ProviderKindView> for ProviderKind {
    fn from(view: ProviderKindView) -> Self {
        match view {
            ProviderKindView::GitHub => Self::GitHub,
            ProviderKindView::GitLab => Self::GitLab,
        }
    }
}

impl From<&AccountId> for AccountIdView {
    fn from(id: &AccountId) -> Self {
        Self {
            provider: id.provider.into(),
            host: WireText::cut(id.host.as_str()),
            login: WireText::cut(&id.login),
        }
    }
}

impl TryFrom<&AccountIdView> for AccountId {
    type Error = HostingError;

    fn try_from(view: &AccountIdView) -> Result<Self, Self::Error> {
        let host = HostName::parse(view.host.as_str())?;
        let login = view.login.as_str();
        if login.is_empty() || login.chars().any(char::is_control) {
            return Err(HostingError::InvalidInput {
                message: "account login is empty or invalid".into(),
            });
        }
        Ok(Self {
            provider: view.provider.into(),
            host,
            login: login.to_owned(),
        })
    }
}

impl From<&AccountState> for AccountStateView {
    fn from(state: &AccountState) -> Self {
        match state {
            AccountState::Ready => Self::Ready,
            AccountState::Expired => Self::Expired,
            AccountState::Revoked => Self::Revoked,
            AccountState::MissingCli => Self::MissingCli,
            AccountState::Error(msg) => Self::Error(WireText::cut(msg)),
        }
    }
}

impl From<&Account> for AccountView {
    fn from(account: &Account) -> Self {
        Self {
            id: (&account.id).into(),
            state: (&account.state).into(),
            active: account.active,
        }
    }
}

impl From<Capabilities> for CapabilitiesView {
    fn from(caps: Capabilities) -> Self {
        Self {
            create_repo: caps.create_repo,
            delete_repo: caps.delete_repo,
            issues: caps.issues,
            pull_requests: caps.pull_requests,
            notifications: caps.notifications,
            multi_account_per_host: caps.multi_account_per_host,
        }
    }
}

impl From<&RemoteTarget> for MatchedRemoteView {
    fn from(target: &RemoteTarget) -> Self {
        Self {
            remote_name: WireName::cut(&target.remote_name),
            provider: target.provider.into(),
            host: WireText::cut(target.host.as_str()),
            owner_path: WireText::cut(&target.owner_path),
            repo_name: WireText::cut(&target.repo_name),
        }
    }
}

impl From<RateLimit> for RateLimitView {
    fn from(rl: RateLimit) -> Self {
        Self {
            remaining: rl.remaining,
            reset_at: rl.reset_at.map(|t| t.0),
            retry_after_secs: rl.retry_after_secs,
        }
    }
}

impl From<Visibility> for VisibilityView {
    fn from(v: Visibility) -> Self {
        match v {
            Visibility::Private => Self::Private,
            Visibility::Public => Self::Public,
            Visibility::Internal => Self::Internal,
        }
    }
}

impl From<VisibilityView> for Visibility {
    fn from(v: VisibilityView) -> Self {
        match v {
            VisibilityView::Private => Self::Private,
            VisibilityView::Public => Self::Public,
            VisibilityView::Internal => Self::Internal,
        }
    }
}

impl From<ItemState> for ItemStateView {
    fn from(s: ItemState) -> Self {
        match s {
            ItemState::Open => Self::Open,
            ItemState::Closed => Self::Closed,
            ItemState::Merged => Self::Merged,
            ItemState::All => Self::All,
        }
    }
}

impl From<ItemStateView> for ItemState {
    fn from(s: ItemStateView) -> Self {
        match s {
            ItemStateView::Open => Self::Open,
            ItemStateView::Closed => Self::Closed,
            ItemStateView::Merged => Self::Merged,
            ItemStateView::All => Self::All,
        }
    }
}

/// Convert a core [`HostedRepo`] into a wire view carrying its server-assigned `handle`.
#[must_use]
pub fn hosted_repo_view(handle: u32, repo: &HostedRepo) -> HostedRepoView {
    HostedRepoView {
        handle,
        owner_path: WireText::cut(&repo.owner_path),
        name: WireText::cut(&repo.name),
        full_name: WireText::cut(&repo.full_name),
        description: WireText::cut(&repo.description),
        visibility: repo.visibility.into(),
        default_branch: WireName::cut(&repo.default_branch),
        https_url: repo
            .https_url
            .as_deref()
            .and_then(|u| WireText::try_new(u).ok()),
        ssh_url: repo
            .ssh_url
            .as_deref()
            .and_then(|u| WireText::try_new(u).ok()),
        web_url: WireText::try_new(&repo.web_url).unwrap_or_default(),
        updated_at: WireText::cut(&repo.updated_at),
        archived: repo.archived,
    }
}

impl From<&Issue> for IssueView {
    fn from(issue: &Issue) -> Self {
        Self {
            number: issue.number,
            title: WireText::cut(&issue.title),
            state: issue.state.into(),
            author: WireText::cut(&issue.author),
            labels: WireVec::cut(issue.labels.iter().map(WireText::cut).collect()),
            body: WireText::cut(&issue.body),
            web_url: WireText::try_new(&issue.web_url).unwrap_or_default(),
            updated_at: WireText::cut(&issue.updated_at),
        }
    }
}

impl From<&PullRequest> for PullRequestView {
    fn from(pr: &PullRequest) -> Self {
        Self {
            number: pr.number,
            title: WireText::cut(&pr.title),
            state: pr.state.into(),
            draft: pr.draft,
            author: WireText::cut(&pr.author),
            source_branch: WireName::cut(&pr.source_branch),
            target_branch: WireName::cut(&pr.target_branch),
            labels: WireVec::cut(pr.labels.iter().map(WireText::cut).collect()),
            body: WireText::cut(&pr.body),
            web_url: WireText::try_new(&pr.web_url).unwrap_or_default(),
            updated_at: WireText::cut(&pr.updated_at),
        }
    }
}

impl From<&Notification> for HostingNotificationView {
    fn from(n: &Notification) -> Self {
        Self {
            id: WireText::cut(&n.id),
            repo_full_name: WireText::cut(&n.repo_full_name),
            title: WireText::cut(&n.title),
            kind: WireText::cut(&n.kind),
            reason: WireText::cut(&n.reason),
            unread: n.unread,
            web_url: WireText::try_new(&n.web_url).unwrap_or_default(),
            updated_at: WireText::cut(&n.updated_at),
        }
    }
}

impl From<&HostingError> for HostingErrorView {
    fn from(err: &HostingError) -> Self {
        let (kind, rate_limit) = match err {
            HostingError::CliUnavailable { .. } => (HostingErrorKind::CliUnavailable, None),
            HostingError::AuthRequired { .. } => (HostingErrorKind::AuthRequired, None),
            HostingError::ForbiddenScope { .. } => (HostingErrorKind::ForbiddenScope, None),
            HostingError::RateLimited(rl) => (HostingErrorKind::RateLimited, Some((*rl).into())),
            HostingError::NotFound => (HostingErrorKind::NotFound, None),
            HostingError::Offline { .. } => (HostingErrorKind::Offline, None),
            HostingError::Timeout => (HostingErrorKind::Timeout, None),
            HostingError::Cancelled => (HostingErrorKind::Cancelled, None),
            HostingError::OutputLimit => (HostingErrorKind::OutputLimit, None),
            HostingError::InvalidInput { .. } => (HostingErrorKind::InvalidInput, None),
            HostingError::Unsupported => (HostingErrorKind::Unsupported, None),
            HostingError::Provider(_) => (HostingErrorKind::Provider, None),
        };
        Self {
            kind,
            message: WireText::cut(err.to_string()),
            rate_limit,
        }
    }
}
