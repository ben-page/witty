//! Bounded hosting worker pool (2 workers, 8 slots), completely independent of local Git workers.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use witty_core::git::{Identity, Location, Reader};
use witty_core::hosting::{
    Account, AccountId, Capabilities, CreateIssue, CreatePr, CreateRepo, DeleteRepoTarget,
    HostName, HostedRepo, HostingError, HostingPrefs, HostingPrefsStore, HostingProvider, Issue,
    IssueFilter, Notification, NotificationFilter, Page, PageRequest, PrFilter, ProviderKind,
    PullRequest, RemoteTarget, RepoFilter, RepoHostingPref, parse_remote_url,
};
use witty_protocol::hosting::{
    AccountIdView, AccountView, HostingAnswer, HostingErrorKind, HostingErrorView,
    MatchedRemoteView, ProviderSummaryView,
};
use witty_protocol::{WireName, WireText, WireVec};

use super::Tag;
use crate::router::RouterMsg;

pub(super) const SLOTS: usize = 8;
const WORKERS: usize = 2;

pub(super) enum TaskKind {
    Discover {
        providers: Vec<Arc<dyn HostingProvider>>,
        prefs: Option<Arc<dyn HostingPrefsStore>>,
        git_reader: Option<Arc<dyn Reader>>,
        active_pin: Option<Identity>,
    },
    SelectAccount {
        prefs: Option<Arc<dyn HostingPrefsStore>>,
        account: AccountId,
        common: Option<Location>,
        remote_name: Option<String>,
    },
    ListRepos {
        provider: Arc<dyn HostingProvider>,
        account: AccountId,
        filter: RepoFilter,
        page: PageRequest,
    },
    CreateRepo {
        provider: Arc<dyn HostingProvider>,
        account: AccountId,
        req: CreateRepo,
    },
    DeleteRepo {
        provider: Arc<dyn HostingProvider>,
        account: AccountId,
        target: DeleteRepoTarget,
    },
    ListIssues {
        provider: Arc<dyn HostingProvider>,
        account: AccountId,
        target: RemoteTarget,
        filter: IssueFilter,
        page: PageRequest,
    },
    CreateIssue {
        provider: Arc<dyn HostingProvider>,
        account: AccountId,
        target: RemoteTarget,
        req: CreateIssue,
    },
    ListPullRequests {
        provider: Arc<dyn HostingProvider>,
        account: AccountId,
        target: RemoteTarget,
        filter: PrFilter,
        page: PageRequest,
    },
    CreatePullRequest {
        provider: Arc<dyn HostingProvider>,
        account: AccountId,
        target: RemoteTarget,
        req: CreatePr,
    },
    ListNotifications {
        provider: Arc<dyn HostingProvider>,
        account: AccountId,
        filter: NotificationFilter,
        page: PageRequest,
    },
    MarkNotificationRead {
        provider: Arc<dyn HostingProvider>,
        account: AccountId,
        thread_id: String,
    },
}

pub(super) struct Job {
    pub tag: Tag,
    pub task: TaskKind,
    pub cancel: Arc<AtomicBool>,
}

pub(super) enum WorkOutcome {
    Discovered {
        providers: Vec<(ProviderKind, Capabilities, bool)>,
        accounts: Vec<Account>,
        preferred_accounts: Vec<AccountId>,
        remotes: Vec<RemoteTarget>,
        preferred_remote: Option<String>,
        common_dir: Option<Location>,
    },
    AccountSelected(AccountId),
    Repos {
        account: AccountId,
        page: Page<HostedRepo>,
    },
    RepoCreated {
        account: AccountId,
        repo: HostedRepo,
    },
    RepoDeleted(DeleteRepoTarget),
    Issues(Page<Issue>),
    IssueCreated(Issue),
    PullRequests(Page<PullRequest>),
    PullRequestCreated(PullRequest),
    Notifications(Page<Notification>),
    NotificationRead(String),
}

pub(crate) struct Completion {
    pub(super) tag: Tag,
    pub(super) result: Result<WorkOutcome, HostingError>,
}

impl Job {
    #[allow(clippy::too_many_lines)] // Exhaustive dispatch over hosting worker tasks.
    fn execute(self) -> Result<WorkOutcome, HostingError> {
        let cancelled = || self.cancel.load(Ordering::Acquire);
        if cancelled() {
            return Err(HostingError::Cancelled);
        }
        match self.task {
            TaskKind::Discover {
                providers,
                prefs,
                git_reader,
                active_pin,
            } => run_discover(
                &providers,
                prefs.as_deref(),
                git_reader.as_deref(),
                active_pin.as_ref(),
                &cancelled,
            ),
            TaskKind::SelectAccount {
                prefs,
                account,
                common,
                remote_name,
            } => {
                if let Some(store) = prefs {
                    let mut current = store.load().unwrap_or_default();
                    current
                        .host_accounts
                        .retain(|a| !(a.provider == account.provider && a.host == account.host));
                    current.host_accounts.push(account.clone());
                    if let (Some(common), Some(remote_name)) = (common, remote_name) {
                        current
                            .repo_prefs
                            .retain(|r| !(r.common == common && r.remote_name == remote_name));
                        current.repo_prefs.push(RepoHostingPref {
                            common,
                            created: None,
                            remote_name,
                            account: account.clone(),
                        });
                    }
                    let _ = store.save(&current);
                }
                Ok(WorkOutcome::AccountSelected(account))
            }
            TaskKind::ListRepos {
                provider,
                account,
                filter,
                page,
            } => {
                let res = provider.list_repos(&account, &filter, page, &cancelled)?;
                Ok(WorkOutcome::Repos { account, page: res })
            }
            TaskKind::CreateRepo {
                provider,
                account,
                req,
            } => {
                let repo = provider.create_repo(&account, &req, &cancelled)?;
                Ok(WorkOutcome::RepoCreated { account, repo })
            }
            TaskKind::DeleteRepo {
                provider,
                account,
                target,
            } => {
                provider.delete_repo(&account, &target, &cancelled)?;
                Ok(WorkOutcome::RepoDeleted(target))
            }
            TaskKind::ListIssues {
                provider,
                account,
                target,
                filter,
                page,
            } => Ok(WorkOutcome::Issues(
                provider.list_issues(&account, &target, &filter, page, &cancelled)?,
            )),
            TaskKind::CreateIssue {
                provider,
                account,
                target,
                req,
            } => Ok(WorkOutcome::IssueCreated(
                provider.create_issue(&account, &target, &req, &cancelled)?,
            )),
            TaskKind::ListPullRequests {
                provider,
                account,
                target,
                filter,
                page,
            } => Ok(WorkOutcome::PullRequests(provider.list_pull_requests(
                &account, &target, &filter, page, &cancelled,
            )?)),
            TaskKind::CreatePullRequest {
                provider,
                account,
                target,
                req,
            } => Ok(WorkOutcome::PullRequestCreated(
                provider.create_pull_request(&account, &target, &req, &cancelled)?,
            )),
            TaskKind::ListNotifications {
                provider,
                account,
                filter,
                page,
            } => Ok(WorkOutcome::Notifications(
                provider.list_notifications(&account, &filter, page, &cancelled)?,
            )),
            TaskKind::MarkNotificationRead {
                provider,
                account,
                thread_id,
            } => {
                provider.mark_notification_read(&account, &thread_id, &cancelled)?;
                Ok(WorkOutcome::NotificationRead(thread_id))
            }
        }
    }
}

fn run_discover(
    providers: &[Arc<dyn HostingProvider>],
    prefs: Option<&dyn HostingPrefsStore>,
    git_reader: Option<&dyn Reader>,
    active_pin: Option<&Identity>,
    cancelled: &dyn Fn() -> bool,
) -> Result<WorkOutcome, HostingError> {
    let mut provider_summaries = Vec::with_capacity(providers.len());
    let mut accounts = Vec::new();
    let mut host_providers: HashMap<HostName, ProviderKind> = HashMap::new();

    for provider in providers {
        if cancelled() {
            return Err(HostingError::Cancelled);
        }
        let kind = provider.kind();
        let caps = provider.capabilities();
        match provider.list_accounts(cancelled) {
            Ok(list) => {
                provider_summaries.push((kind, caps, true));
                for acct in list {
                    host_providers.entry(acct.id.host.clone()).or_insert(kind);
                    accounts.push(acct);
                }
            }
            Err(HostingError::CliUnavailable { .. }) => {
                provider_summaries.push((kind, caps, false));
            }
            Err(HostingError::Cancelled) => return Err(HostingError::Cancelled),
            Err(err) => {
                tracing::debug!(provider = %kind, error = %err, "hosting discovery error");
                provider_summaries.push((kind, caps, true));
            }
        }
    }

    let saved: HostingPrefs = prefs
        .and_then(|store| store.load().ok())
        .unwrap_or_default();

    let mut remotes = Vec::new();
    let mut preferred_remote = None;
    let mut common_dir = None;

    if let (Some(reader), Some(pin)) = (git_reader, active_pin) {
        common_dir = Some(pin.common.clone());
        if let Ok(peers) = reader.remotes(pin, cancelled) {
            for peer in peers {
                let Some(parsed) = parse_remote_url(&peer.url) else {
                    continue;
                };
                let Some(provider) = match_host_provider(&parsed.host, &host_providers) else {
                    continue;
                };
                remotes.push(RemoteTarget {
                    remote_name: peer.name,
                    provider,
                    host: parsed.host,
                    owner_path: parsed.owner_path,
                    repo_name: parsed.repo_name,
                });
            }
        }
        preferred_remote = saved
            .repo_prefs
            .iter()
            .find(|r| r.common == pin.common)
            .map(|r| r.remote_name.clone());
    }

    Ok(WorkOutcome::Discovered {
        providers: provider_summaries,
        accounts,
        preferred_accounts: saved.host_accounts,
        remotes,
        preferred_remote,
        common_dir,
    })
}

fn match_host_provider(
    host: &HostName,
    discovered: &HashMap<HostName, ProviderKind>,
) -> Option<ProviderKind> {
    if let Some(&kind) = discovered.get(host) {
        return Some(kind);
    }
    let bare = host.host_only();
    if bare == "github.com" || bare == "github.localhost" || bare.ends_with(".ghe.com") {
        return Some(ProviderKind::GitHub);
    }
    if bare == "gitlab.com" {
        return Some(ProviderKind::GitLab);
    }
    None
}

pub(super) fn discovered_answer(
    providers: &[(ProviderKind, Capabilities, bool)],
    accounts: &[Account],
    preferred_accounts: &[AccountId],
    remotes: &[RemoteTarget],
    preferred_remote: Option<&str>,
) -> HostingAnswer {
    HostingAnswer::Discovered {
        providers: WireVec::cut(
            providers
                .iter()
                .map(|&(p, caps, cli_available)| ProviderSummaryView {
                    provider: p.into(),
                    capabilities: caps.into(),
                    cli_available,
                })
                .collect(),
        ),
        accounts: WireVec::cut(accounts.iter().map(AccountView::from).collect()),
        preferred_accounts: WireVec::cut(
            preferred_accounts.iter().map(AccountIdView::from).collect(),
        ),
        remotes: WireVec::cut(remotes.iter().map(MatchedRemoteView::from).collect()),
        preferred_remote: preferred_remote.map(WireName::cut),
    }
}

pub(super) fn error_answer(kind: HostingErrorKind, message: impl AsRef<str>) -> HostingAnswer {
    HostingAnswer::Failed(Box::new(HostingErrorView {
        kind,
        message: WireText::cut(message.as_ref()),
        rate_limit: None,
    }))
}

pub(super) struct Pool {
    pub jobs: Sender<Job>,
    stopped: Receiver<()>,
}

impl Pool {
    /// Drain worker threads within 500 ms so stuck subprocesses never stall server shutdown.
    pub fn stop(self) {
        drop(self.jobs);
        if self.stopped.recv_timeout(Duration::from_millis(500)) == Err(RecvTimeoutError::Timeout) {
            tracing::warn!("hosting worker did not stop before the shutdown deadline");
        }
    }
}

pub(super) fn start(tx: &Sender<RouterMsg>) -> std::io::Result<Pool> {
    let (jobs, rx) = bounded::<Job>(SLOTS);
    let (alive, stopped) = bounded(0);
    for n in 0..WORKERS {
        let alive = alive.clone();
        let (rx, tx) = (rx.clone(), tx.clone());
        std::thread::Builder::new()
            .name(format!("git-hosting-{n}"))
            .spawn(move || {
                let _alive = alive;
                for job in rx {
                    let tag = job.tag;
                    let result =
                        catch_unwind(AssertUnwindSafe(|| job.execute())).unwrap_or_else(|_| {
                            Err(HostingError::Provider("hosting worker panicked".into()))
                        });
                    if tx
                        .send(RouterMsg::Hosting(Box::new(Completion { tag, result })))
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
    }
    Ok(Pool { jobs, stopped })
}
