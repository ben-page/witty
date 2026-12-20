//! Pure domain model and ports for Git hosting providers (GitHub, GitLab, and future adapters).
//!
//! No I/O, threads, OS calls, GUI, or serde. Adapters live in `witty-hosting` and `witty-persist`.

mod ports;
#[cfg(test)]
mod tests;
mod url;

use crate::UnixSeconds;
use crate::git::Location;

pub use ports::{HostingPrefsStore, HostingProvider};
pub use url::{
    ParsedRemote, delete_confirmation_target, github_notification_web_url,
    matches_delete_confirmation, parse_remote_url, validate_browser_url,
};

/// Maximum items requested per hosting API page.
pub const MAX_PAGE_SIZE: u8 = 30;
/// Default items requested per hosting API page.
pub const DEFAULT_PAGE_SIZE: u8 = 20;

/// Supported Git hosting provider kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProviderKind {
    /// GitHub (`github.com` and GitHub Enterprise Server / GHE Cloud).
    GitHub,
    /// GitLab (`gitlab.com` and self-managed GitLab instances).
    GitLab,
}

impl ProviderKind {
    /// Stable lowercase identifier for serialization and display keys.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::GitLab => "gitlab",
        }
    }

    /// Human-readable display name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
        }
    }

    /// Default public cloud hostname for this provider.
    #[must_use]
    pub const fn default_host(self) -> &'static str {
        match self {
            Self::GitHub => "github.com",
            Self::GitLab => "gitlab.com",
        }
    }

    /// Parse from a stable lowercase identifier.
    #[must_use]
    pub fn from_str_id(value: &str) -> Option<Self> {
        match value {
            "github" => Some(Self::GitHub),
            "gitlab" => Some(Self::GitLab),
            _ => None,
        }
    }
}

impl std::fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Validated canonical lowercase hostname, optionally including `:port`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HostName(String);

impl HostName {
    /// Parse and validate a hostname (with optional `:port`).
    ///
    /// Rejects empty strings, leading/trailing hyphens, whitespace, control characters,
    /// slashes, queries, fragments, userinfo (`@`), and invalid ports.
    ///
    /// # Errors
    /// Returns [`HostingError::InvalidInput`] if `raw` is not a valid host.
    pub fn parse(raw: &str) -> Result<Self, HostingError> {
        url::parse_host_name(raw).map(Self)
    }

    /// Canonical lowercase representation.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Host portion without any `:port` suffix.
    #[must_use]
    pub fn host_only(&self) -> &str {
        self.0
            .split_once(':')
            .map_or(self.0.as_str(), |(host, _)| host)
    }
}

impl std::fmt::Display for HostName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Exact identity of a hosting account scoped to one provider and one host.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountId {
    /// Hosting provider kind.
    pub provider: ProviderKind,
    /// Canonical host name.
    pub host: HostName,
    /// Account login / username on that host.
    pub login: String,
}

/// Health and authentication state of a discovered account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountState {
    /// Authenticated and ready for API calls.
    Ready,
    /// Credentials expired; re-authentication required.
    Expired,
    /// Credentials revoked or rejected (`401`).
    Revoked,
    /// Backing CLI binary is not installed or not found on `PATH`.
    MissingCli,
    /// Other host or CLI error (sanitized, never includes tokens).
    Error(String),
}

/// Discovered hosting account entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    /// Unique `(provider, host, login)` identity.
    pub id: AccountId,
    /// Current status reported by the provider CLI.
    pub state: AccountState,
    /// Whether this account is currently marked active by the CLI for its host.
    pub active: bool,
}

/// Feature flags exposed by a provider adapter so UI and server logic stay provider-agnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "provider capability matrix flags"
)]
pub struct Capabilities {
    /// Supports creating hosted repositories.
    pub create_repo: bool,
    /// Supports deleting hosted repositories (always gated by typed confirmation).
    pub delete_repo: bool,
    /// Supports listing and creating issues.
    pub issues: bool,
    /// Supports listing and creating pull/merge requests.
    pub pull_requests: bool,
    /// Supports listing and marking notifications as read.
    pub notifications: bool,
    /// Supports switching between multiple accounts on the same host.
    pub multi_account_per_host: bool,
}

/// A local Git remote matched to a hosting provider and repository coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTarget {
    /// Local Git remote name (e.g. `origin`).
    pub remote_name: String,
    /// Matched hosting provider kind.
    pub provider: ProviderKind,
    /// Canonical host name.
    pub host: HostName,
    /// Owner, organization, or GitLab nested group path (`group/subgroup`).
    pub owner_path: String,
    /// Repository name without `.git`.
    pub repo_name: String,
}

impl RemoteTarget {
    /// Full `<owner_path>/<repo_name>` repository path.
    #[must_use]
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner_path, self.repo_name)
    }

    /// Remote Git ref for checking out pull/merge request `number`.
    #[must_use]
    pub fn pr_remote_ref(&self, number: u64) -> String {
        match self.provider {
            ProviderKind::GitHub => format!("refs/pull/{number}/head"),
            ProviderKind::GitLab => format!("refs/merge-requests/{number}/head"),
        }
    }
}

/// Paginated request bounds (1-based page number, capped page size).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageRequest {
    /// 1-based page index (clamped to >= 1).
    pub page: u32,
    /// Items per page (clamped to `1..=MAX_PAGE_SIZE`).
    pub per_page: u8,
}

impl PageRequest {
    /// Construct a bounded page request.
    #[must_use]
    pub fn new(page: u32, per_page: u8) -> Self {
        Self {
            page: page.max(1),
            per_page: per_page.clamp(1, MAX_PAGE_SIZE),
        }
    }
}

impl Default for PageRequest {
    fn default() -> Self {
        Self::new(1, DEFAULT_PAGE_SIZE)
    }
}

/// Rate-limit metadata reported by a provider response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateLimit {
    /// Remaining calls in the current window, if reported.
    pub remaining: Option<u32>,
    /// Unix timestamp when the window resets, if reported.
    pub reset_at: Option<UnixSeconds>,
    /// Explicit wait duration from `Retry-After`, if reported.
    pub retry_after_secs: Option<u64>,
}

/// One bounded page of items returned by a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page<T> {
    /// Items on this page.
    pub items: Vec<T>,
    /// 1-based page index returned.
    pub page: u32,
    /// Whether another page follows.
    pub has_next: bool,
    /// Whether a preceding page exists.
    pub has_prev: bool,
    /// Latest rate-limit snapshot parsed from response headers.
    pub rate_limit: Option<RateLimit>,
}

/// Visibility of a hosted repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    /// Visible only to authorized members.
    Private,
    /// Publicly visible.
    Public,
    /// Visible to logged-in users of an enterprise/self-hosted instance.
    Internal,
}

/// Summary of a hosted repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostedRepo {
    /// Owner / organization / GitLab group path.
    pub owner_path: String,
    /// Repository short name.
    pub name: String,
    /// Full `<owner_path>/<name>` identifier.
    pub full_name: String,
    /// Optional single-line description.
    pub description: String,
    /// Repository visibility.
    pub visibility: Visibility,
    /// Default branch name if known.
    pub default_branch: String,
    /// Validated HTTPS clone URL if available.
    pub https_url: Option<String>,
    /// Validated SSH clone URL if available.
    pub ssh_url: Option<String>,
    /// Validated browser URL on the configured host.
    pub web_url: String,
    /// Last updated timestamp (ISO-8601 or short display string).
    pub updated_at: String,
    /// Whether the repository is archived.
    pub archived: bool,
}

/// Query filter for discovering hosted repositories.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoFilter {
    /// Optional search query.
    pub query: String,
    /// Limit to repositories owned by or directly associated with the authenticated user.
    pub mine_only: bool,
}

/// Request parameters for creating a hosted repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateRepo {
    /// Repository name (no slashes or control characters).
    pub name: String,
    /// Optional description.
    pub description: String,
    /// Requested visibility.
    pub visibility: Visibility,
    /// Optional organization (GitHub) or group/namespace path (GitLab). Empty creates under user.
    pub owner: Option<String>,
}

/// Exact target of a destructive hosted repository deletion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteRepoTarget {
    /// Canonical host name.
    pub host: HostName,
    /// Owner, organization, or nested group path.
    pub owner_path: String,
    /// Repository short name.
    pub repo_name: String,
}

/// Lifecycle state for issues and pull/merge requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemState {
    /// Open items.
    Open,
    /// Closed (unmerged) items.
    Closed,
    /// Merged pull/merge requests.
    Merged,
    /// Any state (for query filters).
    All,
}

/// Hosted issue summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// Provider issue number / IID.
    pub number: u64,
    /// Issue title.
    pub title: String,
    /// Current state (`Open` or `Closed`).
    pub state: ItemState,
    /// Author login.
    pub author: String,
    /// Label names.
    pub labels: Vec<String>,
    /// Markdown body preview.
    pub body: String,
    /// Validated browser URL on the configured host.
    pub web_url: String,
    /// Last updated timestamp.
    pub updated_at: String,
}

/// Filter for listing issues.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueFilter {
    /// Desired state (`Open`, `Closed`, or `All`).
    pub state: ItemState,
    /// Optional search substring.
    pub query: String,
    /// Restrict to items authored by or assigned to the selected account.
    pub mine_only: bool,
}

impl Default for IssueFilter {
    fn default() -> Self {
        Self {
            state: ItemState::Open,
            query: String::new(),
            mine_only: false,
        }
    }
}

/// Input for creating an issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateIssue {
    /// Required non-empty title.
    pub title: String,
    /// Optional description body.
    pub body: String,
}

/// Hosted pull request (GitHub) or merge request (GitLab) summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequest {
    /// Provider PR number / MR IID.
    pub number: u64,
    /// PR / MR title.
    pub title: String,
    /// Current state (`Open`, `Closed`, or `Merged`).
    pub state: ItemState,
    /// Whether marked as draft / work-in-progress.
    pub draft: bool,
    /// Author login.
    pub author: String,
    /// Source branch name.
    pub source_branch: String,
    /// Target / base branch name.
    pub target_branch: String,
    /// Label names.
    pub labels: Vec<String>,
    /// Markdown body preview.
    pub body: String,
    /// Validated browser URL on the configured host.
    pub web_url: String,
    /// Last updated timestamp.
    pub updated_at: String,
}

/// Filter for listing pull/merge requests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrFilter {
    /// Desired state (`Open`, `Closed`, `Merged`, or `All`).
    pub state: ItemState,
    /// Optional search substring.
    pub query: String,
    /// Restrict to items authored by the selected account.
    pub mine_only: bool,
}

impl Default for PrFilter {
    fn default() -> Self {
        Self {
            state: ItemState::Open,
            query: String::new(),
            mine_only: false,
        }
    }
}

/// Input for creating a pull/merge request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatePr {
    /// Required non-empty title.
    pub title: String,
    /// Optional description body.
    pub body: String,
    /// Source branch name.
    pub head_branch: String,
    /// Target / base branch name.
    pub base_branch: String,
    /// Open as a draft PR/MR.
    pub draft: bool,
}

/// Hosted notification item (GitHub).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    /// Opaque thread identifier for marking read.
    pub id: String,
    /// Repository full name (`owner/repo`).
    pub repo_full_name: String,
    /// Notification subject title.
    pub title: String,
    /// Subject kind (`PullRequest`, `Issue`, `Commit`, `Release`, etc.).
    pub kind: String,
    /// Notification reason (`review_requested`, `mention`, `subscribed`, etc.).
    pub reason: String,
    /// Whether still unread.
    pub unread: bool,
    /// Validated browser URL on the configured host.
    pub web_url: String,
    /// Last updated timestamp.
    pub updated_at: String,
}

/// Filter for listing notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotificationFilter {
    /// Show only unread notifications.
    pub unread_only: bool,
    /// Show only participating/directly mentioned threads.
    pub participating: bool,
}

impl Default for NotificationFilter {
    fn default() -> Self {
        Self {
            unread_only: true,
            participating: false,
        }
    }
}

/// Typed hosting errors safe to report to callers. Never contains tokens or raw stderr secrets.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HostingError {
    /// Backing CLI executable (`gh` or `glab`) is not installed or unavailable.
    #[error("{provider} CLI is not installed or not found on PATH")]
    CliUnavailable {
        /// Provider whose CLI is missing.
        provider: ProviderKind,
    },
    /// Account is missing, expired, or revoked (`401`).
    #[error("authentication required: {message}")]
    AuthRequired {
        /// Safe summary message.
        message: String,
    },
    /// Authenticated token lacks the required OAuth scope or repository permission (`403`).
    #[error("insufficient permissions: {message}")]
    ForbiddenScope {
        /// Safe summary message naming the missing permission when known.
        message: String,
    },
    /// Provider rate limit exceeded (`429` or `403` with zero remaining).
    #[error("rate limit exceeded")]
    RateLimited(RateLimit),
    /// Requested resource or host endpoint was not found (`404`).
    #[error("resource not found")]
    NotFound,
    /// Network, DNS, or host connection error while offline.
    #[error("cannot reach hosting provider: {message}")]
    Offline {
        /// Safe summary message.
        message: String,
    },
    /// Request exceeded the server's execution deadline.
    #[error("hosting request timed out")]
    Timeout,
    /// Request was cancelled because the user navigated away or disconnected.
    #[error("hosting request cancelled")]
    Cancelled,
    /// CLI output exceeded the bounded pipe limit.
    #[error("hosting response exceeded size limit")]
    OutputLimit,
    /// Invalid user input or untrusted host/URL rejected before invoking CLI.
    #[error("invalid input: {message}")]
    InvalidInput {
        /// Explanation of the validation failure.
        message: String,
    },
    /// Capability is not supported by this provider.
    #[error("operation is not supported by this provider")]
    Unsupported,
    /// Any other sanitized provider failure.
    #[error("provider error: {0}")]
    Provider(String),
}

/// Per-repository preferred remote and account, keyed by canonical common Git directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoHostingPref {
    /// Shared repository common Git directory identity.
    pub common: Location,
    /// Directory creation timestamp when available, matching `git-settings.json`.
    pub created: Option<(u64, u32)>,
    /// Preferred local remote name.
    pub remote_name: String,
    /// Preferred account for that remote.
    pub account: AccountId,
}

/// Non-secret persisted hosting account preferences. Never stores tokens or repository trust.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostingPrefs {
    /// Preferred account per `(provider, host)`.
    pub host_accounts: Vec<AccountId>,
    /// Optional preferred `(remote_name, account)` per repository common directory.
    pub repo_prefs: Vec<RepoHostingPref>,
}
