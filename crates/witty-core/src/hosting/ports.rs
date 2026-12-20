//! Port traits for Git hosting providers and non-secret hosting preferences.

use super::{
    Account, AccountId, Capabilities, CreateIssue, CreatePr, CreateRepo, DeleteRepoTarget,
    HostedRepo, HostingError, HostingPrefs, Issue, IssueFilter, Notification, NotificationFilter,
    Page, PageRequest, PrFilter, ProviderKind, PullRequest, RemoteTarget, RepoFilter,
};
use crate::StoreError;

/// Blocking, bounded hosting provider port implemented by CLI or future API adapters.
///
/// # Contract
/// - **Threading:** Called only on dedicated server hosting workers, never on the router loop,
///   PTY read loop, or UI thread. Implementations must be `Send + Sync` and safe for concurrent
///   calls across distinct requests.
/// - **Cancellation:** Implementations check `cancelled()` periodically (at most every ~40 ms
///   while waiting on a subprocess) and promptly terminate child process groups, returning
///   [`HostingError::Cancelled`].
/// - **Credential isolation:** Every request after discovery is strictly scoped to `account`
///   `(provider, host, login)`. Implementations must fail closed with
///   [`HostingError::AuthRequired`] when that exact account's credentials are unavailable or
///   rejected, never falling back to another account, another host, or ambient environment tokens.
/// - **Sanitized errors:** Returned errors and tracing logs must never contain raw tokens,
///   `Authorization` headers, or unredacted subprocess credentials.
/// - **Unsupported operations:** Methods whose capability flag in [`Self::capabilities`] is
///   `false` must return [`HostingError::Unsupported`].
pub trait HostingProvider: Send + Sync {
    /// Which provider kind this adapter serves.
    fn kind(&self) -> ProviderKind;

    /// Feature capabilities supported by this adapter.
    fn capabilities(&self) -> Capabilities;

    /// Discover all configured accounts across all known hosts for this provider.
    ///
    /// # Errors
    /// Returns [`HostingError::CliUnavailable`] if the backing CLI is missing, or
    /// [`HostingError::Cancelled`] / [`HostingError::Timeout`] / [`HostingError::Provider`].
    fn list_accounts(&self, cancelled: &dyn Fn() -> bool) -> Result<Vec<Account>, HostingError>;

    /// List or search hosted repositories accessible to `account`.
    ///
    /// # Errors
    /// Fails closed on auth, scope, rate-limit, offline, timeout, cancellation, or provider errors.
    fn list_repos(
        &self,
        account: &AccountId,
        filter: &RepoFilter,
        page: PageRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<HostedRepo>, HostingError>;

    /// Create a hosted repository under `account` (or the requested org/namespace).
    ///
    /// # Errors
    /// Returns [`HostingError::Unsupported`] if `!capabilities().create_repo`, or provider errors.
    fn create_repo(
        &self,
        account: &AccountId,
        req: &CreateRepo,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<HostedRepo, HostingError>;

    /// Permanently delete a hosted repository. Callers must enforce server-side review and exact
    /// typed `<host>/<owner>/<repo>` confirmation before calling this method.
    ///
    /// # Errors
    /// Returns [`HostingError::Unsupported`] if `!capabilities().delete_repo`, or provider errors.
    fn delete_repo(
        &self,
        account: &AccountId,
        target: &DeleteRepoTarget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), HostingError>;

    /// List issues for `target` using `account`.
    ///
    /// # Errors
    /// Returns [`HostingError::Unsupported`] if `!capabilities().issues`, or provider errors.
    fn list_issues(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        filter: &IssueFilter,
        page: PageRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<Issue>, HostingError>;

    /// Create an issue on `target` using `account`.
    ///
    /// # Errors
    /// Returns [`HostingError::Unsupported`] if `!capabilities().issues`, or provider errors.
    fn create_issue(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        req: &CreateIssue,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Issue, HostingError>;

    /// List pull requests (GitHub) or merge requests (GitLab) for `target` using `account`.
    ///
    /// # Errors
    /// Returns [`HostingError::Unsupported`] if `!capabilities().pull_requests`, or provider errors.
    fn list_pull_requests(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        filter: &PrFilter,
        page: PageRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<PullRequest>, HostingError>;

    /// Create a pull request (GitHub) or merge request (GitLab) on `target` using `account`.
    ///
    /// # Errors
    /// Returns [`HostingError::Unsupported`] if `!capabilities().pull_requests`, or provider errors.
    fn create_pull_request(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        req: &CreatePr,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PullRequest, HostingError>;

    /// List notifications for `account`.
    ///
    /// # Errors
    /// Returns [`HostingError::Unsupported`] if `!capabilities().notifications`, or provider errors.
    fn list_notifications(
        &self,
        account: &AccountId,
        filter: &NotificationFilter,
        page: PageRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<Notification>, HostingError>;

    /// Mark a notification thread as read for `account`.
    ///
    /// # Errors
    /// Returns [`HostingError::Unsupported`] if `!capabilities().notifications`, or provider errors.
    fn mark_notification_read(
        &self,
        account: &AccountId,
        thread_id: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), HostingError>;
}

/// Private persistence port for non-secret hosting selections.
///
/// # Contract
/// - Never stores tokens, credentials, or repository trust approvals.
/// - Atomic writes; refuses to overwrite files written by a newer schema version
///   ([`StoreError::Newer`]).
pub trait HostingPrefsStore: Send + Sync {
    /// Load persisted hosting preferences, returning defaults when no file exists.
    ///
    /// # Errors
    /// Reports [`StoreError::Newer`], [`StoreError::Corrupt`], or [`StoreError::Io`].
    fn load(&self) -> Result<HostingPrefs, StoreError>;

    /// Atomically replace persisted hosting preferences.
    ///
    /// # Errors
    /// Reports [`StoreError::Newer`] or [`StoreError::Io`].
    fn save(&self, prefs: &HostingPrefs) -> Result<(), StoreError>;
}
