//! Router coordination for Git hosting queries, deletion review tokens, and PR/MR checkouts.
//!
//! Runs on its own bounded worker pool (`worker.rs`), completely independent of local Git reads
//! and writes. Never invokes providers during local Git snapshots or on unapproved tabs.

mod worker;

use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use witty_core::git::{Location, Reader};
use witty_core::hosting::{
    AccountId, CreateIssue, CreatePr, CreateRepo, DeleteRepoTarget, HostingError,
    HostingPrefsStore, HostingProvider, IssueFilter, NotificationFilter, PageRequest, PrFilter,
    ProviderKind, RemoteTarget, RepoFilter, delete_confirmation_target,
    matches_delete_confirmation,
};
use witty_core::{TabId, WindowId, WorkspaceId};
use witty_protocol::convert::hosting::hosted_repo_view;
use witty_protocol::hosting::{
    DeleteReviewView, HostingAnswer, HostingErrorKind, HostingErrorView, HostingQuery, IssueView,
    PullRequestView,
};
use witty_protocol::{ServerMsg, WireText, WireVec};

use super::{Router, RouterMsg};
pub(crate) use worker::Completion;
use worker::{Job, Pool, SLOTS, TaskKind, WorkOutcome, discovered_answer, error_answer};

/// Router-side safety deadline above the CLI adapter's 20 s timeout.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(25);
/// One-use deletion review token lifetime (5 minutes).
const DELETE_REVIEW_TTL: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Tag {
    pub window: WindowId,
    pub workspace: WorkspaceId,
    pub tab: TabId,
    pub request: u64,
}

impl Tag {
    fn reply(self, answer: HostingAnswer) -> ServerMsg {
        ServerMsg::HostingResult {
            workspace: self.workspace.into(),
            tab: self.tab.into(),
            request: self.request,
            answer: Box::new(answer),
        }
    }
}

struct Pending {
    tag: Tag,
    cancel: Arc<AtomicBool>,
    expires: Instant,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

struct ListedRepo {
    account: AccountId,
    target: DeleteRepoTarget,
}

struct PendingDelete {
    workspace: WorkspaceId,
    tab: TabId,
    account: AccountId,
    target: DeleteRepoTarget,
    expires: Instant,
}

#[derive(Default)]
struct WindowState {
    workspace: Option<WorkspaceId>,
    active_tab: Option<TabId>,
    pending: Option<Pending>,
    listed_repos: HashMap<u32, ListedRepo>,
    next_repo_handle: u32,
    matched_remotes: HashMap<String, RemoteTarget>,
    remotes_common: Option<Location>,
    delete_reviews: HashMap<u64, PendingDelete>,
}

impl WindowState {
    fn clear_tab_state(&mut self) {
        self.pending = None;
        self.matched_remotes.clear();
        self.remotes_common = None;
        self.delete_reviews.clear();
        self.listed_repos.clear();
    }
}

pub(super) struct Coordinator {
    providers: Vec<Arc<dyn HostingProvider>>,
    prefs: Option<Arc<dyn HostingPrefsStore>>,
    git_reader: Option<Arc<dyn Reader>>,
    pool: Option<Pool>,
    windows: HashMap<WindowId, WindowState>,
    outstanding: usize,
    next_delete_token: u64,
}

impl Coordinator {
    pub(super) fn new(
        providers: Vec<Arc<dyn HostingProvider>>,
        prefs: Option<Arc<dyn HostingPrefsStore>>,
        git_reader: Option<Arc<dyn Reader>>,
        tx: &Sender<RouterMsg>,
    ) -> std::io::Result<Self> {
        let pool = if providers.is_empty() {
            None
        } else {
            Some(worker::start(tx)?)
        };
        Ok(Self {
            providers,
            prefs,
            git_reader,
            pool,
            windows: HashMap::new(),
            outstanding: 0,
            next_delete_token: 1,
        })
    }

    pub(super) fn provider(&self, kind: ProviderKind) -> Option<Arc<dyn HostingProvider>> {
        self.providers.iter().find(|p| p.kind() == kind).cloned()
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        let req = self
            .windows
            .values()
            .filter_map(|w| w.pending.as_ref().map(|p| p.expires))
            .min();
        let del = self
            .windows
            .values()
            .flat_map(|w| w.delete_reviews.values().map(|d| d.expires))
            .min();
        match (req, del) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub(super) fn revoke_common(&mut self, common: &Location) {
        for w in self.windows.values_mut() {
            if w.remotes_common.as_ref() == Some(common) {
                w.matched_remotes.clear();
                w.remotes_common = None;
                w.pending = None;
            }
        }
    }

    pub(super) fn shutdown(&mut self) {
        self.windows.clear();
        if let Some(pool) = self.pool.take() {
            pool.stop();
        }
    }

    fn alloc_delete_token(&mut self) -> u64 {
        let tok = self.next_delete_token.max(1);
        self.next_delete_token = tok.wrapping_add(1).max(1);
        tok
    }

    fn submit(&mut self, tag: Tag, task: TaskKind, now: Instant) -> Result<(), HostingAnswer> {
        let Some(pool) = &self.pool else {
            return Err(error_answer(
                HostingErrorKind::Unsupported,
                "no Git hosting providers are configured on this server",
            ));
        };
        if self.outstanding >= SLOTS {
            return Err(error_answer(
                HostingErrorKind::Busy,
                "hosting worker pool is busy; try again shortly",
            ));
        }
        let w = self.windows.entry(tag.window).or_default();
        w.workspace = Some(tag.workspace);
        w.active_tab = Some(tag.tab);
        let cancel = Arc::new(AtomicBool::new(false));
        let job = Job {
            tag,
            task,
            cancel: Arc::clone(&cancel),
        };
        if pool.jobs.try_send(job).is_err() {
            return Err(error_answer(
                HostingErrorKind::Busy,
                "hosting worker queue is full; try again shortly",
            ));
        }
        // Replacing `w.pending` cancels any earlier in-flight request for this window.
        w.pending = Some(Pending {
            tag,
            cancel,
            expires: now + REQUEST_TIMEOUT,
        });
        self.outstanding += 1;
        Ok(())
    }
}

impl Router {
    #[allow(clippy::too_many_lines)]
    pub(super) fn hosting_query(
        &mut self,
        window: WindowId,
        workspace: WorkspaceId,
        tab: TabId,
        request: u64,
        query: HostingQuery,
    ) {
        let tag = Tag {
            window,
            workspace,
            tab,
            request,
        };
        if !self.is_active_git_tab(window, workspace, tab) {
            self.connections.send(
                window,
                tag.reply(error_answer(
                    HostingErrorKind::InvalidInput,
                    "hosting request requires an active Git tab",
                )),
            );
            return;
        }
        if self.ending || self.takeover.is_active() {
            self.connections.send(
                window,
                tag.reply(error_answer(
                    HostingErrorKind::Busy,
                    "server is shutting down or upgrading",
                )),
            );
            return;
        }

        // Handle synchronous router-local flows first (deletion review, cancel, PR checkout bridge).
        match query {
            HostingQuery::PrepareDeleteRepo {
                account,
                repo_handle,
            } => {
                self.prepare_delete_repo(tag, &account, repo_handle);
                return;
            }
            HostingQuery::CancelDeleteRepo { token } => {
                if let Some(w) = self.hosting.windows.get_mut(&window) {
                    w.delete_reviews.remove(&token);
                }
                self.connections
                    .send(window, tag.reply(HostingAnswer::DeleteCancelled));
                return;
            }
            HostingQuery::ConfirmDeleteRepo {
                token,
                confirmation,
            } => {
                self.confirm_delete_repo(tag, token, confirmation.as_str());
                return;
            }
            HostingQuery::CheckoutPullRequest {
                remote_name,
                number,
                branch,
                worktree_path,
            } => {
                self.checkout_pull_request(
                    tag,
                    remote_name.as_str(),
                    number,
                    branch.as_str(),
                    worktree_path.map(|p| p.as_str().to_owned()),
                );
                return;
            }
            _ => {}
        }

        let task = match self.build_hosting_task(tag, query) {
            Ok(task) => task,
            Err(answer) => {
                self.connections.send(window, tag.reply(answer));
                return;
            }
        };

        if let Err(answer) = self.hosting.submit(tag, task, self.now.at) {
            self.connections.send(window, tag.reply(answer));
        }
    }

    fn is_active_git_tab(&self, window: WindowId, ws: WorkspaceId, tab: TabId) -> bool {
        if self.connections.workspace_of(window) != Some(ws) {
            return false;
        }
        self.model
            .workspace(ws)
            .and_then(|wk| wk.tabs.get(wk.active_tab))
            .is_some_and(|t| t.id == tab && t.git().is_some())
    }

    fn prepare_delete_repo(
        &mut self,
        tag: Tag,
        account_view: &witty_protocol::hosting::AccountIdView,
        repo_handle: u32,
    ) {
        let account = match AccountId::try_from(account_view) {
            Ok(a) => a,
            Err(e) => {
                self.connections.send(
                    tag.window,
                    tag.reply(HostingAnswer::Failed(Box::new((&e).into()))),
                );
                return;
            }
        };
        let Some(provider) = self.hosting.provider(account.provider) else {
            self.connections.send(
                tag.window,
                tag.reply(error_answer(
                    HostingErrorKind::Unsupported,
                    "provider is not available",
                )),
            );
            return;
        };
        if !provider.capabilities().delete_repo {
            self.connections.send(
                tag.window,
                tag.reply(error_answer(
                    HostingErrorKind::Unsupported,
                    "repository deletion is not supported by this provider",
                )),
            );
            return;
        }
        let target = self
            .hosting
            .windows
            .get(&tag.window)
            .and_then(|w| w.listed_repos.get(&repo_handle))
            .filter(|entry| entry.account == account)
            .map(|entry| entry.target.clone());
        let Some(target) = target else {
            self.connections.send(
                tag.window,
                tag.reply(error_answer(
                    HostingErrorKind::InvalidInput,
                    "repository must be selected from the current account listing before deleting",
                )),
            );
            return;
        };
        let token = self.hosting.alloc_delete_token();
        let expected = delete_confirmation_target(&target);
        let review = DeleteReviewView {
            token,
            account: (&account).into(),
            host: WireText::cut(target.host.as_str()),
            owner_path: WireText::cut(&target.owner_path),
            repo_name: WireText::cut(&target.repo_name),
            expected_confirmation: WireText::cut(&expected),
        };
        let w = self.hosting.windows.entry(tag.window).or_default();
        w.delete_reviews.retain(|_, d| d.expires > self.now.at);
        w.delete_reviews.insert(
            token,
            PendingDelete {
                workspace: tag.workspace,
                tab: tag.tab,
                account,
                target,
                expires: self.now.at + DELETE_REVIEW_TTL,
            },
        );
        self.connections.send(
            tag.window,
            tag.reply(HostingAnswer::DeleteReview(Box::new(review))),
        );
    }

    fn confirm_delete_repo(&mut self, tag: Tag, token: u64, confirmation: &str) {
        let pending = self
            .hosting
            .windows
            .get_mut(&tag.window)
            .and_then(|w| w.delete_reviews.remove(&token));
        let Some(pending) = pending else {
            self.connections.send(
                tag.window,
                tag.reply(error_answer(
                    HostingErrorKind::InvalidInput,
                    "deletion review expired or does not belong to this window",
                )),
            );
            return;
        };
        if pending.workspace != tag.workspace
            || pending.tab != tag.tab
            || self.now.at > pending.expires
        {
            self.connections.send(
                tag.window,
                tag.reply(error_answer(
                    HostingErrorKind::InvalidInput,
                    "deletion review expired or no longer matches this tab",
                )),
            );
            return;
        }
        if !matches_delete_confirmation(&pending.target, confirmation) {
            self.connections.send(
                tag.window,
                tag.reply(error_answer(
                    HostingErrorKind::InvalidInput,
                    "typed repository confirmation does not exactly match <host>/<owner>/<repo>",
                )),
            );
            return;
        }
        let Some(provider) = self.hosting.provider(pending.account.provider) else {
            self.connections.send(
                tag.window,
                tag.reply(error_answer(
                    HostingErrorKind::Unsupported,
                    "provider is not available",
                )),
            );
            return;
        };
        let task = TaskKind::DeleteRepo {
            provider,
            account: pending.account,
            target: pending.target,
        };
        if let Err(answer) = self.hosting.submit(tag, task, self.now.at) {
            self.connections.send(tag.window, tag.reply(answer));
        }
    }

    fn checkout_pull_request(
        &mut self,
        tag: Tag,
        remote_name: &str,
        number: u64,
        branch: &str,
        worktree_path: Option<String>,
    ) {
        let Some((folder, pin, basis)) =
            self.active_git_context(tag.window, tag.workspace, tag.tab)
        else {
            self.connections.send(
                tag.window,
                tag.reply(error_answer(
                    HostingErrorKind::InvalidInput,
                    "approve this local repository before checking out a pull/merge request",
                )),
            );
            return;
        };
        let target = self
            .hosting
            .windows
            .get(&tag.window)
            .filter(|w| w.remotes_common.as_ref() == Some(&pin.common))
            .and_then(|w| w.matched_remotes.get(remote_name))
            .cloned();
        let Some(target) = target else {
            self.connections.send(
                tag.window,
                tag.reply(error_answer(
                    HostingErrorKind::InvalidInput,
                    "selected remote is not matched to this repository; refresh Hosting first",
                )),
            );
            return;
        };
        let remote_ref = target.pr_remote_ref(number);
        let git_tag = super::git::Tag::new(tag.window, tag.workspace, tag.tab, tag.request);
        match self.queue_pr_checkout(
            git_tag,
            folder,
            pin,
            basis,
            target.remote_name,
            remote_ref,
            branch.to_owned(),
            worktree_path,
        ) {
            Ok(()) => {
                self.connections
                    .send(tag.window, tag.reply(HostingAnswer::CheckoutStarted));
                self.start_ready();
            }
            Err(msg) => {
                self.connections.send(
                    tag.window,
                    tag.reply(error_answer(HostingErrorKind::InvalidInput, msg)),
                );
            }
        }
    }

    #[allow(clippy::too_many_lines)] // Exhaustive dispatch over HostingQuery variants.
    fn build_hosting_task(&self, tag: Tag, query: HostingQuery) -> Result<TaskKind, HostingAnswer> {
        let fail_err = |e: HostingError| HostingAnswer::Failed(Box::new((&e).into()));
        let provider_for = |kind: ProviderKind| -> Result<Arc<dyn HostingProvider>, HostingAnswer> {
            self.hosting.provider(kind).ok_or_else(|| {
                error_answer(
                    HostingErrorKind::Unsupported,
                    format!("{kind} provider is not configured"),
                )
            })
        };
        let repo_target =
            |account: &AccountId, remote_name: &str| -> Result<RemoteTarget, HostingAnswer> {
                let Some((_, pin, _)) = self.active_git_context(tag.window, tag.workspace, tag.tab)
                else {
                    return Err(error_answer(
                        HostingErrorKind::InvalidInput,
                        "repository must be approved locally before querying hosted issues or PRs",
                    ));
                };
                let target = self
                    .hosting
                    .windows
                    .get(&tag.window)
                    .filter(|w| w.remotes_common.as_ref() == Some(&pin.common))
                    .and_then(|w| w.matched_remotes.get(remote_name))
                    .cloned()
                    .ok_or_else(|| {
                        error_answer(
                            HostingErrorKind::InvalidInput,
                            "remote is not matched to this approved repository",
                        )
                    })?;
                if target.provider != account.provider || target.host != account.host {
                    return Err(error_answer(
                        HostingErrorKind::InvalidInput,
                        "selected account does not match this remote's provider and host",
                    ));
                }
                Ok(target)
            };

        match query {
            HostingQuery::Discover => {
                let active_pin = self
                    .active_git_context(tag.window, tag.workspace, tag.tab)
                    .map(|(_, pin, _)| pin);
                Ok(TaskKind::Discover {
                    providers: self.hosting.providers.clone(),
                    prefs: self.hosting.prefs.clone(),
                    git_reader: self.hosting.git_reader.clone(),
                    active_pin,
                })
            }
            HostingQuery::SelectAccount {
                account,
                remote_name,
            } => {
                let account = AccountId::try_from(&account).map_err(fail_err)?;
                let common = self
                    .active_git_context(tag.window, tag.workspace, tag.tab)
                    .map(|(_, pin, _)| pin.common);
                Ok(TaskKind::SelectAccount {
                    prefs: self.hosting.prefs.clone(),
                    account,
                    common,
                    remote_name: remote_name.map(|n| n.as_str().to_owned()),
                })
            }
            HostingQuery::ListRepos {
                account,
                query,
                mine_only,
                page,
                per_page,
            } => {
                let account = AccountId::try_from(&account).map_err(fail_err)?;
                Ok(TaskKind::ListRepos {
                    provider: provider_for(account.provider)?,
                    account,
                    filter: RepoFilter {
                        query: query.as_str().to_owned(),
                        mine_only,
                    },
                    page: PageRequest::new(page, per_page),
                })
            }
            HostingQuery::CreateRepo {
                account,
                name,
                description,
                visibility,
                owner,
            } => {
                let account = AccountId::try_from(&account).map_err(fail_err)?;
                Ok(TaskKind::CreateRepo {
                    provider: provider_for(account.provider)?,
                    account,
                    req: CreateRepo {
                        name: name.as_str().to_owned(),
                        description: description.as_str().to_owned(),
                        visibility: visibility.into(),
                        owner: owner.map(|o| o.as_str().to_owned()),
                    },
                })
            }
            HostingQuery::ListIssues {
                account,
                remote_name,
                state,
                query,
                mine_only,
                page,
                per_page,
            } => {
                let account = AccountId::try_from(&account).map_err(fail_err)?;
                let target = repo_target(&account, remote_name.as_str())?;
                Ok(TaskKind::ListIssues {
                    provider: provider_for(account.provider)?,
                    account,
                    target,
                    filter: IssueFilter {
                        state: state.into(),
                        query: query.as_str().to_owned(),
                        mine_only,
                    },
                    page: PageRequest::new(page, per_page),
                })
            }
            HostingQuery::CreateIssue {
                account,
                remote_name,
                title,
                body,
            } => {
                let account = AccountId::try_from(&account).map_err(fail_err)?;
                let target = repo_target(&account, remote_name.as_str())?;
                Ok(TaskKind::CreateIssue {
                    provider: provider_for(account.provider)?,
                    account,
                    target,
                    req: CreateIssue {
                        title: title.as_str().to_owned(),
                        body: body.as_str().to_owned(),
                    },
                })
            }
            HostingQuery::ListPullRequests {
                account,
                remote_name,
                state,
                query,
                mine_only,
                page,
                per_page,
            } => {
                let account = AccountId::try_from(&account).map_err(fail_err)?;
                let target = repo_target(&account, remote_name.as_str())?;
                Ok(TaskKind::ListPullRequests {
                    provider: provider_for(account.provider)?,
                    account,
                    target,
                    filter: PrFilter {
                        state: state.into(),
                        query: query.as_str().to_owned(),
                        mine_only,
                    },
                    page: PageRequest::new(page, per_page),
                })
            }
            HostingQuery::CreatePullRequest {
                account,
                remote_name,
                title,
                body,
                head_branch,
                base_branch,
                draft,
            } => {
                let account = AccountId::try_from(&account).map_err(fail_err)?;
                let target = repo_target(&account, remote_name.as_str())?;
                Ok(TaskKind::CreatePullRequest {
                    provider: provider_for(account.provider)?,
                    account,
                    target,
                    req: CreatePr {
                        title: title.as_str().to_owned(),
                        body: body.as_str().to_owned(),
                        head_branch: head_branch.as_str().to_owned(),
                        base_branch: base_branch.as_str().to_owned(),
                        draft,
                    },
                })
            }
            HostingQuery::ListNotifications {
                account,
                unread_only,
                participating,
                page,
                per_page,
            } => {
                let account = AccountId::try_from(&account).map_err(fail_err)?;
                Ok(TaskKind::ListNotifications {
                    provider: provider_for(account.provider)?,
                    account,
                    filter: NotificationFilter {
                        unread_only,
                        participating,
                    },
                    page: PageRequest::new(page, per_page),
                })
            }
            HostingQuery::MarkNotificationRead { account, thread_id } => {
                let account = AccountId::try_from(&account).map_err(fail_err)?;
                Ok(TaskKind::MarkNotificationRead {
                    provider: provider_for(account.provider)?,
                    account,
                    thread_id: thread_id.as_str().to_owned(),
                })
            }
            HostingQuery::PrepareDeleteRepo { .. }
            | HostingQuery::ConfirmDeleteRepo { .. }
            | HostingQuery::CancelDeleteRepo { .. }
            | HostingQuery::CheckoutPullRequest { .. } => Err(error_answer(
                HostingErrorKind::InvalidInput,
                "unexpected hosting query state",
            )),
        }
    }

    #[allow(clippy::too_many_lines)] // Exhaustive dispatch over WorkOutcome variants.
    pub(super) fn hosting_done(&mut self, done: Completion) {
        self.hosting.outstanding = self.hosting.outstanding.saturating_sub(1);
        let tag = done.tag;
        if !self.is_active_git_tab(tag.window, tag.workspace, tag.tab) {
            return;
        }
        let Some(w) = self.hosting.windows.get_mut(&tag.window) else {
            return;
        };
        if w.pending.as_ref().is_none_or(|p| p.tag != tag) {
            return;
        }
        w.pending = None;

        let answer = match done.result {
            Ok(WorkOutcome::Discovered {
                providers,
                accounts,
                preferred_accounts,
                remotes,
                preferred_remote,
                common_dir,
            }) => {
                w.matched_remotes.clear();
                for r in &remotes {
                    w.matched_remotes.insert(r.remote_name.clone(), r.clone());
                }
                w.remotes_common = common_dir;
                discovered_answer(
                    &providers,
                    &accounts,
                    &preferred_accounts,
                    &remotes,
                    preferred_remote.as_deref(),
                )
            }
            Ok(WorkOutcome::AccountSelected(account)) => {
                HostingAnswer::AccountSelected((&account).into())
            }
            Ok(WorkOutcome::Repos { account, page }) => {
                w.listed_repos.clear();
                let mut views = Vec::with_capacity(page.items.len());
                for repo in &page.items {
                    w.next_repo_handle = w.next_repo_handle.wrapping_add(1).max(1);
                    let handle = w.next_repo_handle;
                    w.listed_repos.insert(
                        handle,
                        ListedRepo {
                            account: account.clone(),
                            target: DeleteRepoTarget {
                                host: account.host.clone(),
                                owner_path: repo.owner_path.clone(),
                                repo_name: repo.name.clone(),
                            },
                        },
                    );
                    views.push(hosted_repo_view(handle, repo));
                }
                HostingAnswer::Repos {
                    page: page.page,
                    has_next: page.has_next,
                    has_prev: page.has_prev,
                    rate_limit: page.rate_limit.map(Into::into),
                    items: WireVec::cut(views),
                }
            }
            Ok(WorkOutcome::RepoCreated { account, repo }) => {
                w.next_repo_handle = w.next_repo_handle.wrapping_add(1).max(1);
                let handle = w.next_repo_handle;
                w.listed_repos.insert(
                    handle,
                    ListedRepo {
                        account: account.clone(),
                        target: DeleteRepoTarget {
                            host: account.host,
                            owner_path: repo.owner_path.clone(),
                            repo_name: repo.name.clone(),
                        },
                    },
                );
                HostingAnswer::RepoCreated(Box::new(hosted_repo_view(handle, &repo)))
            }
            Ok(WorkOutcome::RepoDeleted(target)) => {
                w.listed_repos.retain(|_, entry| entry.target != target);
                HostingAnswer::RepoDeleted {
                    host: WireText::cut(target.host.as_str()),
                    owner_path: WireText::cut(&target.owner_path),
                    repo_name: WireText::cut(&target.repo_name),
                }
            }
            Ok(WorkOutcome::Issues(page)) => HostingAnswer::Issues {
                page: page.page,
                has_next: page.has_next,
                has_prev: page.has_prev,
                rate_limit: page.rate_limit.map(Into::into),
                items: WireVec::cut(page.items.iter().map(IssueView::from).collect()),
            },
            Ok(WorkOutcome::IssueCreated(issue)) => {
                HostingAnswer::IssueCreated(Box::new((&issue).into()))
            }
            Ok(WorkOutcome::PullRequests(page)) => HostingAnswer::PullRequests {
                page: page.page,
                has_next: page.has_next,
                has_prev: page.has_prev,
                rate_limit: page.rate_limit.map(Into::into),
                items: WireVec::cut(page.items.iter().map(PullRequestView::from).collect()),
            },
            Ok(WorkOutcome::PullRequestCreated(pr)) => {
                HostingAnswer::PullRequestCreated(Box::new((&pr).into()))
            }
            Ok(WorkOutcome::Notifications(page)) => HostingAnswer::Notifications {
                page: page.page,
                has_next: page.has_next,
                has_prev: page.has_prev,
                rate_limit: page.rate_limit.map(Into::into),
                items: WireVec::cut(page.items.iter().map(Into::into).collect()),
            },
            Ok(WorkOutcome::NotificationRead(id)) => {
                HostingAnswer::NotificationRead(WireText::cut(&id))
            }
            Err(err) => HostingAnswer::Failed(Box::new(HostingErrorView::from(&err))),
        };
        self.connections.send(tag.window, tag.reply(answer));
    }

    pub(super) fn prune_hosting(&mut self, ws: WorkspaceId) {
        if self.hosting.windows.is_empty() {
            return;
        }
        let Some(workspace) = self.model.workspace(ws) else {
            return;
        };
        let Some(w) = workspace
            .shown_in
            .and_then(|id| self.hosting.windows.get_mut(&id))
        else {
            return;
        };
        let present = |id| workspace.tabs.iter().any(|t| t.id == id);
        if w.active_tab.is_some_and(|t| !present(t)) {
            w.clear_tab_state();
            w.active_tab = None;
        }
        w.delete_reviews.retain(|_, d| present(d.tab));
    }

    pub(super) fn expire_hosting(&mut self) {
        if self.hosting.windows.is_empty() {
            return;
        }
        let now = self.now.at;
        let ending = self.ending;
        self.hosting.windows.retain(|window, w| {
            let Some(ws) = self.connections.workspace_of(*window) else {
                return false;
            };
            if w.workspace.is_some_and(|prev| prev != ws) {
                return false;
            }
            let Some(wk) = self.model.workspace(ws) else {
                return false;
            };
            let active = wk.tabs.get(wk.active_tab).map(|t| t.id);
            if w.active_tab.is_some() && w.active_tab != active {
                w.clear_tab_state();
                w.active_tab = active;
            }
            w.delete_reviews.retain(|_, d| d.expires > now);
            if let Some(p) = &w.pending {
                if Some(p.tag.tab) != active || ending {
                    w.pending = None;
                } else if p.expires <= now {
                    self.connections.send(
                        *window,
                        p.tag.reply(error_answer(
                            HostingErrorKind::Timeout,
                            "hosting request timed out",
                        )),
                    );
                    w.pending = None;
                }
            }
            true
        });
    }
}
