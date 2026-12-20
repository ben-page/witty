//! Wire types for Git hosting providers (GitHub, GitLab, and future adapters).
//!
//! Private to the requesting window: never broadcast in `WorkspaceView`, saved layouts, or Overview.
//! All fields use capped wire types (`WireText`, `WireName`, `WirePath`, `WireVec`).

use serde::{Deserialize, Serialize};

use crate::{WireName, WirePath, WireText, WireVec};

/// Maximum bytes in a hosting hostname (`host[:port]`).
pub const MAX_HOSTING_HOST: usize = 255;
/// Maximum bytes in a hosting login / thread identifier.
pub const MAX_HOSTING_LOGIN: usize = 128;
/// Maximum bytes in a short hosting name or title.
pub const MAX_HOSTING_NAME: usize = 256;
/// Maximum bytes in a repository description.
pub const MAX_HOSTING_DESC: usize = 1024;
/// Maximum bytes in an issue or pull/merge request body.
pub const MAX_HOSTING_BODY: usize = 16 * 1024;
/// Maximum bytes in a clone or browser URL.
pub const MAX_HOSTING_URL: usize = 2048;
/// Maximum bytes in one issue/PR label.
pub const MAX_HOSTING_LABEL: usize = 64;
/// Maximum labels returned per item.
pub const MAX_HOSTING_LABELS: usize = 32;
/// Maximum items returned per hosting page.
pub const MAX_HOSTING_ITEMS: usize = 30;
/// Maximum discovered accounts returned in one discovery answer.
pub const MAX_HOSTING_ACCOUNTS: usize = 64;
/// Maximum providers returned in one discovery answer.
pub const MAX_HOSTING_PROVIDERS: usize = 8;
/// Maximum matched local remotes returned in one discovery answer.
pub const MAX_HOSTING_REMOTES: usize = 32;
/// Maximum bytes in a search filter string.
pub const MAX_HOSTING_QUERY: usize = 256;
/// Maximum bytes in a sanitized error message.
pub const MAX_HOSTING_ERROR: usize = 512;
/// Maximum bytes in an ISO timestamp or display date string.
pub const MAX_HOSTING_TIME: usize = 64;

/// Hosting provider kind on the wire.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProviderKindView {
    /// GitHub (`gh`).
    GitHub,
    /// GitLab (`glab`).
    GitLab,
}

/// Account identifier scoped to `(provider, host, login)`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
pub struct AccountIdView {
    /// Hosting provider kind.
    pub provider: ProviderKindView,
    /// Canonical lowercase hostname (with optional `:port`).
    pub host: WireText<MAX_HOSTING_HOST>,
    /// Account login / username.
    pub login: WireText<MAX_HOSTING_LOGIN>,
}

/// Discovered authentication state of an account.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum AccountStateView {
    /// Authenticated and ready.
    Ready,
    /// Token expired.
    Expired,
    /// Token revoked or rejected.
    Revoked,
    /// CLI binary missing.
    MissingCli,
    /// Other sanitized error.
    Error(WireText<MAX_HOSTING_ERROR>),
}

/// One discovered account.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AccountView {
    /// Account identity.
    pub id: AccountIdView,
    /// Reported status.
    pub state: AccountStateView,
    /// Whether marked active by the CLI for its host.
    pub active: bool,
}

/// Capability flags exposed by a provider.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors core provider capability matrix flags"
)]
pub struct CapabilitiesView {
    /// Supports creating hosted repositories.
    pub create_repo: bool,
    /// Supports deleting hosted repositories.
    pub delete_repo: bool,
    /// Supports listing and creating issues.
    pub issues: bool,
    /// Supports listing and creating pull/merge requests.
    pub pull_requests: bool,
    /// Supports notifications.
    pub notifications: bool,
    /// Supports multiple accounts on the same host.
    pub multi_account_per_host: bool,
}

/// Summary of one configured provider adapter.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProviderSummaryView {
    /// Provider kind.
    pub provider: ProviderKindView,
    /// Capabilities advertised by this adapter.
    pub capabilities: CapabilitiesView,
    /// Whether the backing CLI was found when discovering accounts.
    pub cli_available: bool,
}

/// One approved local repository remote matched to a hosting host.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct MatchedRemoteView {
    /// Local Git remote name.
    pub remote_name: WireName,
    /// Matched hosting provider kind.
    pub provider: ProviderKindView,
    /// Canonical host name.
    pub host: WireText<MAX_HOSTING_HOST>,
    /// Owner, organization, or GitLab group path.
    pub owner_path: WireText<MAX_HOSTING_NAME>,
    /// Repository short name.
    pub repo_name: WireText<MAX_HOSTING_NAME>,
}

/// Rate-limit metadata parsed from provider headers.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateLimitView {
    /// Remaining requests in current window.
    pub remaining: Option<u32>,
    /// Unix epoch seconds when the window resets.
    pub reset_at: Option<u64>,
    /// Explicit wait seconds from `Retry-After`.
    pub retry_after_secs: Option<u64>,
}

/// Hosted repository visibility.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisibilityView {
    /// Private repository.
    Private,
    /// Public repository.
    Public,
    /// Internal repository.
    Internal,
}

/// Lifecycle state for issues and pull/merge requests.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemStateView {
    /// Open items.
    Open,
    /// Closed items.
    Closed,
    /// Merged items.
    Merged,
    /// Any state.
    All,
}

/// One hosted repository row on the wire.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct HostedRepoView {
    /// Server-assigned session handle for referencing this repo in `PrepareDeleteRepo`.
    pub handle: u32,
    /// Owner or nested group path.
    pub owner_path: WireText<MAX_HOSTING_NAME>,
    /// Short repository name.
    pub name: WireText<MAX_HOSTING_NAME>,
    /// Full `<owner_path>/<name>`.
    pub full_name: WireText<MAX_HOSTING_NAME>,
    /// Description text.
    pub description: WireText<MAX_HOSTING_DESC>,
    /// Visibility.
    pub visibility: VisibilityView,
    /// Default branch name.
    pub default_branch: WireName,
    /// Validated HTTPS clone URL if available.
    pub https_url: Option<WireText<MAX_HOSTING_URL>>,
    /// Validated SSH clone URL if available.
    pub ssh_url: Option<WireText<MAX_HOSTING_URL>>,
    /// Validated browser URL on the configured host.
    pub web_url: WireText<MAX_HOSTING_URL>,
    /// Last updated timestamp.
    pub updated_at: WireText<MAX_HOSTING_TIME>,
    /// Whether archived.
    pub archived: bool,
}

/// One hosted issue on the wire.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct IssueView {
    /// Issue number / IID.
    pub number: u64,
    /// Issue title.
    pub title: WireText<MAX_HOSTING_NAME>,
    /// Current state.
    pub state: ItemStateView,
    /// Author login.
    pub author: WireText<MAX_HOSTING_LOGIN>,
    /// Labels.
    pub labels: WireVec<WireText<MAX_HOSTING_LABEL>, MAX_HOSTING_LABELS>,
    /// Body preview.
    pub body: WireText<MAX_HOSTING_BODY>,
    /// Validated browser URL.
    pub web_url: WireText<MAX_HOSTING_URL>,
    /// Last updated timestamp.
    pub updated_at: WireText<MAX_HOSTING_TIME>,
}

/// One hosted pull request or merge request on the wire.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PullRequestView {
    /// PR number / MR IID.
    pub number: u64,
    /// Title.
    pub title: WireText<MAX_HOSTING_NAME>,
    /// State.
    pub state: ItemStateView,
    /// Whether draft.
    pub draft: bool,
    /// Author login.
    pub author: WireText<MAX_HOSTING_LOGIN>,
    /// Source branch name.
    pub source_branch: WireName,
    /// Target / base branch name.
    pub target_branch: WireName,
    /// Labels.
    pub labels: WireVec<WireText<MAX_HOSTING_LABEL>, MAX_HOSTING_LABELS>,
    /// Body preview.
    pub body: WireText<MAX_HOSTING_BODY>,
    /// Validated browser URL.
    pub web_url: WireText<MAX_HOSTING_URL>,
    /// Last updated timestamp.
    pub updated_at: WireText<MAX_HOSTING_TIME>,
}

/// One hosted notification on the wire (GitHub).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct HostingNotificationView {
    /// Opaque thread id for marking read.
    pub id: WireText<MAX_HOSTING_LOGIN>,
    /// Repository full name.
    pub repo_full_name: WireText<MAX_HOSTING_NAME>,
    /// Subject title.
    pub title: WireText<MAX_HOSTING_NAME>,
    /// Subject kind.
    pub kind: WireText<MAX_HOSTING_LABEL>,
    /// Notification reason.
    pub reason: WireText<MAX_HOSTING_LABEL>,
    /// Whether unread.
    pub unread: bool,
    /// Validated browser URL.
    pub web_url: WireText<MAX_HOSTING_URL>,
    /// Last updated timestamp.
    pub updated_at: WireText<MAX_HOSTING_TIME>,
}

/// Coarse classification of a hosting failure for UI banners and recovery controls.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostingErrorKind {
    /// CLI executable missing.
    CliUnavailable,
    /// Authentication missing, expired, or revoked.
    AuthRequired,
    /// Token lacks required scope or permission.
    ForbiddenScope,
    /// Rate limit exceeded.
    RateLimited,
    /// Resource not found.
    NotFound,
    /// Offline or host unreachable.
    Offline,
    /// Request timed out.
    Timeout,
    /// Request cancelled.
    Cancelled,
    /// Output cap exceeded.
    OutputLimit,
    /// Invalid input or untrusted host/URL.
    InvalidInput,
    /// Operation unsupported by provider.
    Unsupported,
    /// Hosting worker pool full.
    Busy,
    /// Generic sanitized provider failure.
    Provider,
}

/// Sanitized error reply for a hosting request.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct HostingErrorView {
    /// Error classification.
    pub kind: HostingErrorKind,
    /// Sanitized message (never contains tokens).
    pub message: WireText<MAX_HOSTING_ERROR>,
    /// Rate-limit info when `kind == RateLimited`.
    pub rate_limit: Option<RateLimitView>,
}

/// Server-issued one-use review required before deleting a hosted repository.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct DeleteReviewView {
    /// One-use server token valid for 5 minutes.
    pub token: u64,
    /// Account that will perform the deletion.
    pub account: AccountIdView,
    /// Host name.
    pub host: WireText<MAX_HOSTING_HOST>,
    /// Owner / organization / namespace path.
    pub owner_path: WireText<MAX_HOSTING_NAME>,
    /// Repository short name.
    pub repo_name: WireText<MAX_HOSTING_NAME>,
    /// Exact `<host>/<owner>/<repo>` string the user must type to confirm.
    pub expected_confirmation: WireText<MAX_HOSTING_URL>,
}

/// Request from client to server for hosting discovery, reads, or mutations.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum HostingQuery {
    /// Discover accounts across configured providers and match approved repo remotes if any.
    Discover,
    /// Persist preferred account for its `(provider, host)` (and optional local remote).
    SelectAccount {
        /// Selected account.
        account: AccountIdView,
        /// Optional local remote name in the active approved repository.
        remote_name: Option<WireName>,
    },
    /// Paginated discovery/search of hosted repositories.
    ListRepos {
        /// Account to query as.
        account: AccountIdView,
        /// Optional search text.
        query: WireText<MAX_HOSTING_QUERY>,
        /// Restrict to user's own repos.
        mine_only: bool,
        /// 1-based page number.
        page: u32,
        /// Page size (`1..=30`).
        per_page: u8,
    },
    /// Create a new hosted repository.
    CreateRepo {
        /// Account to create under.
        account: AccountIdView,
        /// Repository name.
        name: WireText<MAX_HOSTING_NAME>,
        /// Optional description.
        description: WireText<MAX_HOSTING_DESC>,
        /// Visibility.
        visibility: VisibilityView,
        /// Optional organization or namespace path.
        owner: Option<WireText<MAX_HOSTING_NAME>>,
    },
    /// Prepare a server-issued destructive deletion review for a server-listed repo handle.
    PrepareDeleteRepo {
        /// Account that owns the listing.
        account: AccountIdView,
        /// Opaque handle returned in `HostedRepoView::handle`.
        repo_handle: u32,
    },
    /// Confirm a prepared deletion by supplying the exact typed `<host>/<owner>/<repo>`.
    ConfirmDeleteRepo {
        /// One-use token from `HostingAnswer::DeleteReview`.
        token: u64,
        /// Exact confirmation string typed by the user.
        confirmation: WireText<MAX_HOSTING_URL>,
    },
    /// Cancel a prepared deletion without contacting the hosting provider.
    CancelDeleteRepo {
        /// Token to discard.
        token: u64,
    },
    /// List issues for a matched remote in the active approved Git tab.
    ListIssues {
        /// Account to query as.
        account: AccountIdView,
        /// Local remote name matched by `Discover`.
        remote_name: WireName,
        /// Lifecycle filter.
        state: ItemStateView,
        /// Optional search text.
        query: WireText<MAX_HOSTING_QUERY>,
        /// Restrict to user's own issues.
        mine_only: bool,
        /// 1-based page.
        page: u32,
        /// Page size (`1..=30`).
        per_page: u8,
    },
    /// Create an issue on a matched remote in the active approved Git tab.
    CreateIssue {
        /// Account to create as.
        account: AccountIdView,
        /// Matched local remote name.
        remote_name: WireName,
        /// Issue title.
        title: WireText<MAX_HOSTING_NAME>,
        /// Issue body.
        body: WireText<MAX_HOSTING_BODY>,
    },
    /// List pull/merge requests for a matched remote in the active approved Git tab.
    ListPullRequests {
        /// Account to query as.
        account: AccountIdView,
        /// Matched local remote name.
        remote_name: WireName,
        /// Lifecycle filter.
        state: ItemStateView,
        /// Optional search text.
        query: WireText<MAX_HOSTING_QUERY>,
        /// Restrict to user's own PRs/MRs.
        mine_only: bool,
        /// 1-based page.
        page: u32,
        /// Page size (`1..=30`).
        per_page: u8,
    },
    /// Create a pull/merge request on a matched remote in the active approved Git tab.
    CreatePullRequest {
        /// Account to create as.
        account: AccountIdView,
        /// Matched local remote name.
        remote_name: WireName,
        /// PR/MR title.
        title: WireText<MAX_HOSTING_NAME>,
        /// PR/MR body.
        body: WireText<MAX_HOSTING_BODY>,
        /// Source branch name.
        head_branch: WireName,
        /// Base/target branch name.
        base_branch: WireName,
        /// Open as draft.
        draft: bool,
    },
    /// Start a reviewed local Git checkout for a PR/MR into a branch or new linked worktree.
    CheckoutPullRequest {
        /// Matched local remote name.
        remote_name: WireName,
        /// Provider PR number / MR IID.
        number: u64,
        /// Local branch name to create or update.
        branch: WireName,
        /// Optional new absolute worktree folder (`None` checks out in the current worktree).
        worktree_path: Option<WirePath>,
    },
    /// List notifications for the selected account (GitHub).
    ListNotifications {
        /// Account to query as.
        account: AccountIdView,
        /// Show unread only.
        unread_only: bool,
        /// Show participating only.
        participating: bool,
        /// 1-based page.
        page: u32,
        /// Page size (`1..=30`).
        per_page: u8,
    },
    /// Mark one notification thread as read (GitHub).
    MarkNotificationRead {
        /// Account that owns the notification.
        account: AccountIdView,
        /// Opaque thread id.
        thread_id: WireText<MAX_HOSTING_LOGIN>,
    },
}

/// Private answer to a [`HostingQuery`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum HostingAnswer {
    /// Discovery results across providers plus matched local remotes if an approved repo is open.
    Discovered {
        /// Configured providers and their capabilities.
        providers: WireVec<ProviderSummaryView, MAX_HOSTING_PROVIDERS>,
        /// Discovered accounts across all hosts.
        accounts: WireVec<AccountView, MAX_HOSTING_ACCOUNTS>,
        /// Persisted preferred account per `(provider, host)`.
        preferred_accounts: WireVec<AccountIdView, MAX_HOSTING_ACCOUNTS>,
        /// Matched remotes for the active approved repository, if any.
        remotes: WireVec<MatchedRemoteView, MAX_HOSTING_REMOTES>,
        /// Preferred remote name for the active repository, if persisted.
        preferred_remote: Option<WireName>,
    },
    /// Preferred account selection saved.
    AccountSelected(AccountIdView),
    /// One page of hosted repositories.
    Repos {
        /// 1-based page index.
        page: u32,
        /// Whether a next page exists.
        has_next: bool,
        /// Whether a previous page exists.
        has_prev: bool,
        /// Latest rate-limit snapshot.
        rate_limit: Option<RateLimitView>,
        /// Repositories on this page.
        items: WireVec<HostedRepoView, MAX_HOSTING_ITEMS>,
    },
    /// Repository created successfully.
    RepoCreated(Box<HostedRepoView>),
    /// One-use destructive deletion review awaiting typed confirmation.
    DeleteReview(Box<DeleteReviewView>),
    /// Hosted repository permanently deleted.
    RepoDeleted {
        /// Host name.
        host: WireText<MAX_HOSTING_HOST>,
        /// Owner path.
        owner_path: WireText<MAX_HOSTING_NAME>,
        /// Repository short name.
        repo_name: WireText<MAX_HOSTING_NAME>,
    },
    /// Pending deletion review cancelled with zero host calls.
    DeleteCancelled,
    /// One page of issues.
    Issues {
        /// 1-based page index.
        page: u32,
        /// Next page flag.
        has_next: bool,
        /// Previous page flag.
        has_prev: bool,
        /// Rate-limit snapshot.
        rate_limit: Option<RateLimitView>,
        /// Issues on this page.
        items: WireVec<IssueView, MAX_HOSTING_ITEMS>,
    },
    /// Issue created successfully.
    IssueCreated(Box<IssueView>),
    /// One page of pull/merge requests.
    PullRequests {
        /// 1-based page index.
        page: u32,
        /// Next page flag.
        has_next: bool,
        /// Previous page flag.
        has_prev: bool,
        /// Rate-limit snapshot.
        rate_limit: Option<RateLimitView>,
        /// Pull/merge requests on this page.
        items: WireVec<PullRequestView, MAX_HOSTING_ITEMS>,
    },
    /// Pull/merge request created successfully.
    PullRequestCreated(Box<PullRequestView>),
    /// PR/MR checkout was queued into the local Git write coordinator (`ServerMsg::GitEvent`).
    CheckoutStarted,
    /// One page of notifications.
    Notifications {
        /// 1-based page index.
        page: u32,
        /// Next page flag.
        has_next: bool,
        /// Previous page flag.
        has_prev: bool,
        /// Rate-limit snapshot.
        rate_limit: Option<RateLimitView>,
        /// Notifications on this page.
        items: WireVec<HostingNotificationView, MAX_HOSTING_ITEMS>,
    },
    /// Notification marked as read.
    NotificationRead(WireText<MAX_HOSTING_LOGIN>),
    /// Request failed with a sanitized error.
    Failed(Box<HostingErrorView>),
}
