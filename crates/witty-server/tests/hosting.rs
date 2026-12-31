//! End-to-end server hosting coordinator tests over a real socket: dual-host switching,
//! non-blocking isolation from terminals and local Git, typed deletion guard, revoked auth
//! continuity, and local PR checkout bridging.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::too_many_lines)]

mod common;

use common::{TestClient, TestServer, attach, flush};
use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use witty_core::hosting::{
    Account, AccountId, AccountState, Capabilities, CreateIssue, CreatePr, CreateRepo,
    DeleteRepoTarget, HostName, HostedRepo, HostingError, HostingProvider, Issue, IssueFilter,
    ItemState, Notification, NotificationFilter, Page, PageRequest, PrFilter, ProviderKind,
    PullRequest, RemoteTarget, RepoFilter, Visibility,
};
use witty_protocol::hosting::{
    AccountIdView, HostingAnswer, HostingErrorKind, HostingQuery, ItemStateView, ProviderKindView,
};
use witty_protocol::write::{
    Command as GitWriteCmd, Event as GitWriteEvent, Request as GitWriteReq, remote as wire_remote,
};
use witty_protocol::{
    ClientMsg, GitAnswer, GitOpen, GitQuery, ServerMsg, TabId, WireName, WirePath, WireText,
    WorkspaceId,
};

struct FakeProvider {
    kind: ProviderKind,
    accounts: Vec<Account>,
    revoked: AtomicBool,
    block_repos: AtomicBool,
    delete_calls: AtomicUsize,
    total_calls: AtomicUsize,
    deleted: Mutex<Vec<DeleteRepoTarget>>,
}

impl FakeProvider {
    fn github() -> Arc<Self> {
        Arc::new(Self {
            kind: ProviderKind::GitHub,
            accounts: vec![
                Account {
                    id: AccountId {
                        provider: ProviderKind::GitHub,
                        host: HostName::parse("github.com").unwrap(),
                        login: "alice".into(),
                    },
                    state: AccountState::Ready,
                    active: true,
                },
                Account {
                    id: AccountId {
                        provider: ProviderKind::GitHub,
                        host: HostName::parse("github.com").unwrap(),
                        login: "bob".into(),
                    },
                    state: AccountState::Ready,
                    active: false,
                },
                Account {
                    id: AccountId {
                        provider: ProviderKind::GitHub,
                        host: HostName::parse("ghe.example").unwrap(),
                        login: "carol".into(),
                    },
                    state: AccountState::Ready,
                    active: true,
                },
            ],
            revoked: AtomicBool::new(false),
            block_repos: AtomicBool::new(false),
            delete_calls: AtomicUsize::new(0),
            total_calls: AtomicUsize::new(0),
            deleted: Mutex::new(Vec::new()),
        })
    }

    fn check_auth(&self) -> Result<(), HostingError> {
        if self.revoked.load(Ordering::Acquire) {
            return Err(HostingError::AuthRequired {
                message: "token revoked".into(),
            });
        }
        Ok(())
    }
}

impl HostingProvider for FakeProvider {
    fn kind(&self) -> ProviderKind {
        self.kind
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            create_repo: true,
            delete_repo: true,
            issues: true,
            pull_requests: true,
            notifications: self.kind == ProviderKind::GitHub,
            multi_account_per_host: self.kind == ProviderKind::GitHub,
        }
    }

    fn list_accounts(&self, _cancelled: &dyn Fn() -> bool) -> Result<Vec<Account>, HostingError> {
        self.total_calls.fetch_add(1, Ordering::Relaxed);
        Ok(self.accounts.clone())
    }

    fn list_repos(
        &self,
        account: &AccountId,
        _filter: &RepoFilter,
        page: PageRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<HostedRepo>, HostingError> {
        self.total_calls.fetch_add(1, Ordering::Relaxed);
        while self.block_repos.load(Ordering::Acquire) {
            if cancelled() {
                return Err(HostingError::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.check_auth()?;
        Ok(Page {
            items: vec![HostedRepo {
                owner_path: account.login.clone(),
                name: "demo".into(),
                full_name: format!("{}/demo", account.login),
                description: "sample".into(),
                visibility: Visibility::Private,
                default_branch: "main".into(),
                https_url: Some(format!(
                    "https://{}/{}/demo.git",
                    account.host, account.login
                )),
                ssh_url: Some(format!("git@{}:{}/demo.git", account.host, account.login)),
                web_url: format!("https://{}/{}/demo", account.host, account.login),
                updated_at: "2026-12-20T12:00:00Z".into(),
                archived: false,
            }],
            page: page.page,
            has_next: false,
            has_prev: page.page > 1,
            rate_limit: None,
        })
    }

    fn create_repo(
        &self,
        account: &AccountId,
        req: &CreateRepo,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<HostedRepo, HostingError> {
        self.total_calls.fetch_add(1, Ordering::Relaxed);
        self.check_auth()?;
        Ok(HostedRepo {
            owner_path: account.login.clone(),
            name: req.name.clone(),
            full_name: format!("{}/{}", account.login, req.name),
            description: req.description.clone(),
            visibility: req.visibility,
            default_branch: "main".into(),
            https_url: Some(format!(
                "https://{}/{}/{}.git",
                account.host, account.login, req.name
            )),
            ssh_url: None,
            web_url: format!("https://{}/{}/{}", account.host, account.login, req.name),
            updated_at: "2026-12-20T12:00:00Z".into(),
            archived: false,
        })
    }

    fn delete_repo(
        &self,
        _account: &AccountId,
        target: &DeleteRepoTarget,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<(), HostingError> {
        self.total_calls.fetch_add(1, Ordering::Relaxed);
        self.delete_calls.fetch_add(1, Ordering::Relaxed);
        self.check_auth()?;
        self.deleted.lock().unwrap().push(target.clone());
        Ok(())
    }

    fn list_issues(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        _filter: &IssueFilter,
        page: PageRequest,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<Issue>, HostingError> {
        self.total_calls.fetch_add(1, Ordering::Relaxed);
        self.check_auth()?;
        Ok(Page {
            items: vec![Issue {
                number: 7,
                title: format!("Issue on {}/{}", target.owner_path, target.repo_name),
                state: ItemState::Open,
                author: account.login.clone(),
                labels: vec!["bug".into()],
                body: "body".into(),
                web_url: format!(
                    "https://{}/{}/{}/issues/7",
                    target.host, target.owner_path, target.repo_name
                ),
                updated_at: "2026-12-20T12:00:00Z".into(),
            }],
            page: page.page,
            has_next: false,
            has_prev: false,
            rate_limit: None,
        })
    }

    fn create_issue(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        req: &CreateIssue,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<Issue, HostingError> {
        self.total_calls.fetch_add(1, Ordering::Relaxed);
        self.check_auth()?;
        Ok(Issue {
            number: 8,
            title: req.title.clone(),
            state: ItemState::Open,
            author: account.login.clone(),
            labels: Vec::new(),
            body: req.body.clone(),
            web_url: format!(
                "https://{}/{}/{}/issues/8",
                target.host, target.owner_path, target.repo_name
            ),
            updated_at: "2026-12-20T12:00:00Z".into(),
        })
    }

    fn list_pull_requests(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        _filter: &PrFilter,
        page: PageRequest,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<PullRequest>, HostingError> {
        self.total_calls.fetch_add(1, Ordering::Relaxed);
        self.check_auth()?;
        Ok(Page {
            items: vec![PullRequest {
                number: 42,
                title: "Review me".into(),
                state: ItemState::Open,
                draft: false,
                author: account.login.clone(),
                source_branch: "feat/x".into(),
                target_branch: "main".into(),
                labels: Vec::new(),
                body: "body".into(),
                web_url: format!(
                    "https://{}/{}/{}/pull/42",
                    target.host, target.owner_path, target.repo_name
                ),
                updated_at: "2026-12-20T12:00:00Z".into(),
            }],
            page: page.page,
            has_next: false,
            has_prev: false,
            rate_limit: None,
        })
    }

    fn create_pull_request(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        req: &CreatePr,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<PullRequest, HostingError> {
        self.total_calls.fetch_add(1, Ordering::Relaxed);
        self.check_auth()?;
        Ok(PullRequest {
            number: 43,
            title: req.title.clone(),
            state: ItemState::Open,
            draft: req.draft,
            author: account.login.clone(),
            source_branch: req.head_branch.clone(),
            target_branch: req.base_branch.clone(),
            labels: Vec::new(),
            body: req.body.clone(),
            web_url: format!(
                "https://{}/{}/{}/pull/43",
                target.host, target.owner_path, target.repo_name
            ),
            updated_at: "2026-12-20T12:00:00Z".into(),
        })
    }

    fn list_notifications(
        &self,
        account: &AccountId,
        _filter: &NotificationFilter,
        page: PageRequest,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<Notification>, HostingError> {
        self.total_calls.fetch_add(1, Ordering::Relaxed);
        self.check_auth()?;
        Ok(Page {
            items: vec![Notification {
                id: "99".into(),
                repo_full_name: format!("{}/demo", account.login),
                title: "Review requested".into(),
                kind: "PullRequest".into(),
                reason: "review_requested".into(),
                unread: true,
                web_url: format!("https://{}/{}/demo/pull/42", account.host, account.login),
                updated_at: "2026-12-20T12:00:00Z".into(),
            }],
            page: page.page,
            has_next: false,
            has_prev: false,
            rate_limit: None,
        })
    }

    fn mark_notification_read(
        &self,
        _account: &AccountId,
        _thread_id: &str,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<(), HostingError> {
        self.total_calls.fetch_add(1, Ordering::Relaxed);
        self.check_auth()?;
        Ok(())
    }
}

fn hosting_ask(
    c: &TestClient,
    workspace: WorkspaceId,
    tab: TabId,
    request: u64,
    query: HostingQuery,
) {
    c.send(&ClientMsg::Hosting {
        workspace,
        tab,
        request,
        query: Box::new(query),
    });
}

fn hosting_answer(c: &mut TestClient, request: u64) -> HostingAnswer {
    let received = c.wait_for(
        "hosting reply",
        |_, m| matches!(m, ServerMsg::HostingResult { request: r, .. } if *r == request),
    );
    let ServerMsg::HostingResult { answer, .. } = received.msg else {
        unreachable!()
    };
    *answer
}

fn init_test_repo(
    dir: &std::path::Path,
    remote_url: &str,
) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let env = vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap()),
        ("HOME".into(), dir.into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ];
    let run = |args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(dir)
                .env_clear()
                .envs(env.iter().cloned())
                .args(args)
                .status()
                .unwrap()
                .success(),
            "git {args:?} failed"
        );
    };
    fs::write(
        dir.join(".gitconfig"),
        "[user]\nname = Tester\nemail = tester@example.invalid\n",
    )
    .unwrap();
    run(&["init", "-q", "-b", "main"]);
    fs::write(dir.join("README.md"), "hello\n").unwrap();
    run(&["add", "README.md"]);
    run(&["commit", "-q", "-m", "init"]);
    run(&["remote", "add", "origin", remote_url]);
    env
}

#[test]
fn dual_host_switching_revoked_local_continuity_unapproved_guard_and_remote_removal_isolation() {
    let tmp = tempfile::tempdir().unwrap();
    let env = init_test_repo(tmp.path(), "https://github.com/alice/demo.git");
    let path = WirePath::new(tmp.path().to_str().unwrap()).unwrap();
    let provider = FakeProvider::github();
    let provider_ref = Arc::clone(&provider);

    let (server, _) = TestServer::scripted_with(|cfg| {
        cfg.git = Some(Arc::new(common::git_reader(cfg, env)));
        cfg.hosting_providers = vec![provider_ref];
    });
    let (mut c, _) = attach(&server);
    let ws = c.workspace.as_ref().unwrap().id;
    c.send(&ClientMsg::OpenGit {
        workspace: ws,
        target: GitOpen::Folder(path.clone()),
        another: false,
    });
    let tab = c.wait_workspace(|w| w.tabs.len() == 2).tabs[1].id;

    // Unapproved Git tab: Discover sees zero local remotes and ListIssues refuses.
    hosting_ask(&c, ws, tab, 1, HostingQuery::Discover);
    match hosting_answer(&mut c, 1) {
        HostingAnswer::Discovered {
            accounts, remotes, ..
        } => {
            assert_eq!(accounts.len(), 3);
            assert!(remotes.is_empty(), "unapproved tab must not expose remotes");
        }
        other => panic!("expected Discovered, got {other:?}"),
    }

    let alice = AccountIdView {
        provider: ProviderKindView::GitHub,
        host: WireText::cut("github.com"),
        login: WireText::cut("alice"),
    };
    hosting_ask(
        &c,
        ws,
        tab,
        2,
        HostingQuery::ListIssues {
            account: alice.clone(),
            remote_name: WireName::cut("origin"),
            state: ItemStateView::Open,
            query: WireText::cut(""),
            mine_only: false,
            page: 1,
            per_page: 20,
        },
    );
    assert!(matches!(
        hosting_answer(&mut c, 2),
        HostingAnswer::Failed(err) if err.kind == HostingErrorKind::InvalidInput
    ));

    // Now approve the local repository.
    c.send(&ClientMsg::GitRead {
        workspace: ws,
        tab,
        request: 1,
        generation: 0,
        query: GitQuery::Approve(path),
    });
    let snap = c.wait_for_within("approved snapshot", common::GIT_WAIT, |_, m| {
        matches!(m, ServerMsg::GitResult { request: 1, .. })
    });
    assert!(
        matches!(
            snap.msg,
            ServerMsg::GitResult {
                answer: GitAnswer::Snapshot(_),
                ..
            }
        ),
        "{:?}",
        snap.msg
    );

    // Discover now matches `origin -> github.com/alice/demo`.
    hosting_ask(&c, ws, tab, 3, HostingQuery::Discover);
    match hosting_answer(&mut c, 3) {
        HostingAnswer::Discovered { remotes, .. } => {
            assert_eq!(remotes.len(), 1);
            assert_eq!(remotes[0].remote_name.as_str(), "origin");
            assert_eq!(remotes[0].owner_path.as_str(), "alice");
            assert_eq!(remotes[0].repo_name.as_str(), "demo");
        }
        other => panic!("expected Discovered, got {other:?}"),
    }

    // Switch to carol on second host (`ghe.example`) and list repos.
    let carol = AccountIdView {
        provider: ProviderKindView::GitHub,
        host: WireText::cut("ghe.example"),
        login: WireText::cut("carol"),
    };
    hosting_ask(
        &c,
        ws,
        tab,
        4,
        HostingQuery::ListRepos {
            account: carol,
            query: WireText::cut(""),
            mine_only: false,
            page: 1,
            per_page: 10,
        },
    );
    match hosting_answer(&mut c, 4) {
        HostingAnswer::Repos { items, .. } => {
            assert_eq!(items[0].full_name.as_str(), "carol/demo");
        }
        other => panic!("expected Repos, got {other:?}"),
    }

    // Revoke hosting auth -> hosting fails with AuthRequired, local Git reads still succeed!
    provider.revoked.store(true, Ordering::Release);
    hosting_ask(
        &c,
        ws,
        tab,
        5,
        HostingQuery::ListIssues {
            account: alice,
            remote_name: WireName::cut("origin"),
            state: ItemStateView::Open,
            query: WireText::cut(""),
            mine_only: false,
            page: 1,
            per_page: 10,
        },
    );
    assert!(matches!(
        hosting_answer(&mut c, 5),
        HostingAnswer::Failed(err) if err.kind == HostingErrorKind::AuthRequired
    ));

    // Local Git refresh continues working cleanly while hosting is revoked!
    let calls_before = provider.total_calls.load(Ordering::Relaxed);
    c.send(&ClientMsg::GitRead {
        workspace: ws,
        tab,
        request: 2,
        generation: 1,
        query: GitQuery::Refresh,
    });
    let local_ok = c.wait_for_within("local refresh", common::GIT_WAIT, |_, m| {
        matches!(m, ServerMsg::GitResult { request: 2, .. })
    });
    assert!(
        matches!(
            local_ok.msg,
            ServerMsg::GitResult {
                answer: GitAnswer::Snapshot(_),
                ..
            }
        ),
        "{:?}",
        local_ok.msg
    );

    // Removing the local Git remote makes ZERO hosting provider calls!
    c.send(&ClientMsg::GitAction {
        workspace: ws,
        tab,
        request: 1,
        generation: 2,
        command: Box::new(GitWriteCmd::Prepare(GitWriteReq::Remote(Box::new(
            wire_remote::Request::Remove {
                name: WireText::cut("origin"),
            },
        )))),
    });
    let review = c.wait_for("remove remote review", |_, m| {
        matches!(
            m,
            ServerMsg::GitEvent {
                event,
                ..
            } if matches!(**event, GitWriteEvent::Review(_))
        )
    });
    let ServerMsg::GitEvent { operation, .. } = review.msg else {
        unreachable!()
    };
    c.send(&ClientMsg::GitAction {
        workspace: ws,
        tab,
        request: 1,
        generation: 2,
        command: Box::new(GitWriteCmd::Confirm(operation)),
    });
    let _ = c.wait_for("remove remote done", |_, m| {
        matches!(
            m,
            ServerMsg::GitEvent {
                event,
                ..
            } if matches!(**event, GitWriteEvent::Finished(_))
        )
    });
    assert_eq!(
        provider.total_calls.load(Ordering::Relaxed),
        calls_before,
        "local Git refresh and remote removal must never call hosting providers"
    );
}

#[test]
fn typed_delete_guard_and_non_blocking_isolation_from_terminals_and_local_git() {
    let tmp = tempfile::tempdir().unwrap();
    let env = init_test_repo(tmp.path(), "https://github.com/alice/demo.git");
    let path = WirePath::new(tmp.path().to_str().unwrap()).unwrap();
    let provider = FakeProvider::github();
    let provider_ref = Arc::clone(&provider);

    let (server, _) = TestServer::scripted_with(|cfg| {
        cfg.git = Some(Arc::new(common::git_reader(cfg, env)));
        cfg.hosting_providers = vec![provider_ref];
    });
    let (mut c, _) = attach(&server);
    let (mut other, _) = attach(&server);
    let ws = c.workspace.as_ref().unwrap().id;
    c.send(&ClientMsg::OpenGit {
        workspace: ws,
        target: GitOpen::Folder(path.clone()),
        another: false,
    });
    let tab = c.wait_workspace(|w| w.tabs.len() == 2).tabs[1].id;

    let alice = AccountIdView {
        provider: ProviderKindView::GitHub,
        host: WireText::cut("github.com"),
        login: WireText::cut("alice"),
    };

    // List repos to obtain a valid server-assigned handle.
    hosting_ask(
        &c,
        ws,
        tab,
        10,
        HostingQuery::ListRepos {
            account: alice.clone(),
            query: WireText::cut(""),
            mine_only: false,
            page: 1,
            per_page: 10,
        },
    );
    let handle = match hosting_answer(&mut c, 10) {
        HostingAnswer::Repos { items, .. } => items[0].handle,
        other => panic!("expected Repos, got {other:?}"),
    };

    // Prepare deletion review and cancel -> zero provider delete calls.
    hosting_ask(
        &c,
        ws,
        tab,
        11,
        HostingQuery::PrepareDeleteRepo {
            account: alice.clone(),
            repo_handle: handle,
        },
    );
    let token1 = match hosting_answer(&mut c, 11) {
        HostingAnswer::DeleteReview(rev) => {
            assert_eq!(rev.expected_confirmation.as_str(), "github.com/alice/demo");
            rev.token
        }
        other => panic!("expected DeleteReview, got {other:?}"),
    };
    hosting_ask(
        &c,
        ws,
        tab,
        12,
        HostingQuery::CancelDeleteRepo { token: token1 },
    );
    assert!(matches!(
        hosting_answer(&mut c, 12),
        HostingAnswer::DeleteCancelled
    ));
    assert_eq!(provider.delete_calls.load(Ordering::Relaxed), 0);

    // Prepare another token; wrong typed confirmation (wrong case/space/host) fails with zero deletes.
    hosting_ask(
        &c,
        ws,
        tab,
        13,
        HostingQuery::PrepareDeleteRepo {
            account: alice.clone(),
            repo_handle: handle,
        },
    );
    let token2 = match hosting_answer(&mut c, 13) {
        HostingAnswer::DeleteReview(rev) => rev.token,
        other => panic!("expected DeleteReview, got {other:?}"),
    };
    // Other window cannot confirm `c`'s token.
    hosting_ask(
        &other,
        ws,
        tab,
        1,
        HostingQuery::ConfirmDeleteRepo {
            token: token2,
            confirmation: WireText::cut("github.com/alice/demo"),
        },
    );
    flush(&mut other);
    assert_eq!(provider.delete_calls.load(Ordering::Relaxed), 0);

    // Wrong confirmation consumes token2 and makes zero provider delete calls.
    hosting_ask(
        &c,
        ws,
        tab,
        14,
        HostingQuery::ConfirmDeleteRepo {
            token: token2,
            confirmation: WireText::cut("GITHUB.COM/alice/demo"),
        },
    );
    assert!(matches!(
        hosting_answer(&mut c, 14),
        HostingAnswer::Failed(err) if err.kind == HostingErrorKind::InvalidInput
    ));
    assert_eq!(provider.delete_calls.load(Ordering::Relaxed), 0);

    // Exact `<host>/<owner>/<repo>` succeeds once; replaying the token fails.
    hosting_ask(
        &c,
        ws,
        tab,
        15,
        HostingQuery::PrepareDeleteRepo {
            account: alice.clone(),
            repo_handle: handle,
        },
    );
    let token3 = match hosting_answer(&mut c, 15) {
        HostingAnswer::DeleteReview(rev) => rev.token,
        other => panic!("expected DeleteReview, got {other:?}"),
    };
    hosting_ask(
        &c,
        ws,
        tab,
        16,
        HostingQuery::ConfirmDeleteRepo {
            token: token3,
            confirmation: WireText::cut("github.com/alice/demo"),
        },
    );
    assert!(matches!(
        hosting_answer(&mut c, 16),
        HostingAnswer::RepoDeleted { .. }
    ));
    assert_eq!(provider.delete_calls.load(Ordering::Relaxed), 1);

    hosting_ask(
        &c,
        ws,
        tab,
        17,
        HostingQuery::ConfirmDeleteRepo {
            token: token3,
            confirmation: WireText::cut("github.com/alice/demo"),
        },
    );
    assert!(matches!(
        hosting_answer(&mut c, 17),
        HostingAnswer::Failed(err) if err.kind == HostingErrorKind::InvalidInput
    ));
    assert_eq!(provider.delete_calls.load(Ordering::Relaxed), 1);

    // Blocked hosting request must never stall local Git reads or terminal Sync!
    provider.block_repos.store(true, Ordering::Release);
    hosting_ask(
        &c,
        ws,
        tab,
        18,
        HostingQuery::ListRepos {
            account: alice,
            query: WireText::cut(""),
            mine_only: false,
            page: 1,
            per_page: 10,
        },
    );
    // Immediately run a local Git approve read and a Sync barrier while hosting is blocked.
    c.send(&ClientMsg::GitRead {
        workspace: ws,
        tab,
        request: 1,
        generation: 0,
        query: GitQuery::Approve(path),
    });
    let snap = c.wait_for_within(
        "local Git while hosting blocked",
        common::GIT_WAIT,
        |_, m| matches!(m, ServerMsg::GitResult { request: 1, .. }),
    );
    assert!(
        matches!(
            snap.msg,
            ServerMsg::GitResult {
                answer: GitAnswer::Snapshot(_),
                ..
            }
        ),
        "{:?}",
        snap.msg
    );
    flush(&mut c);
    // Unblock cleanly so shutdown finishes fast.
    provider.block_repos.store(false, Ordering::Release);
}

struct HostedRemoteGit {
    inner: witty_git::Git,
    hosted_url: String,
}

impl witty_core::git::Reader for HostedRemoteGit {
    fn access(
        &self,
        folder: &str,
        forget: Option<&witty_core::git::Identity>,
    ) -> Result<witty_core::git::trust::Access, witty_core::git::Failure> {
        self.inner.access(folder, forget)
    }
    fn writer(&self) -> Option<&dyn witty_core::git::write::Writer> {
        self.inner.writer()
    }
    fn remotes(
        &self,
        _pin: &witty_core::git::Identity,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<witty_core::git::remote::Peer>, witty_core::git::Failure> {
        Ok(vec![witty_core::git::remote::Peer {
            name: "origin".into(),
            url: self.hosted_url.clone(),
            push: None,
        }])
    }
    fn read(
        &self,
        folder: &str,
        pinned: Option<&witty_core::git::Identity>,
        query: &witty_core::git::Query,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(witty_core::git::Identity, witty_core::git::Data), witty_core::git::Failure> {
        self.inner.read(folder, pinned, query, cancelled)
    }
}

#[test]
fn server_pr_checkout_bridges_into_reviewed_git_write_path() {
    let tmp = tempfile::tempdir().unwrap();
    let local = tmp.path().join("local");
    let bare = tmp.path().join("bare.git");
    let peer = tmp.path().join("peer");
    fs::create_dir(&local).unwrap();
    let env = vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap()),
        ("HOME".into(), tmp.path().into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ];
    fs::write(
        tmp.path().join(".gitconfig"),
        "[user]\nname = Tester\nemail = tester@example.invalid\n",
    )
    .unwrap();
    let run = |dir: &std::path::Path, args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(dir)
                .env_clear()
                .envs(env.iter().cloned())
                .args(args)
                .status()
                .unwrap()
                .success(),
            "git {args:?} failed"
        );
    };
    run(&local, &["init", "-q", "-b", "main"]);
    fs::write(local.join("README.md"), "hello\n").unwrap();
    run(&local, &["add", "README.md"]);
    run(&local, &["commit", "-q", "-m", "init"]);
    run(
        &local,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/alice/demo.git",
        ],
    );
    run(tmp.path(), &["clone", "--bare", "local", "bare.git"]);
    run(tmp.path(), &["clone", "bare.git", "peer"]);
    fs::write(peer.join("README.md"), "from pr 42\n").unwrap();
    run(&peer, &["commit", "-am", "pr 42"]);
    let pr_oid = String::from_utf8(
        Command::new("git")
            .current_dir(&peer)
            .env_clear()
            .envs(env.iter().cloned())
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    run(&peer, &["push", "origin", "HEAD:refs/pull/42/head"]);
    // Point local `origin` at the bare repo for real Git fetch/checkout, while reporting the
    // hosted remote URL from `Reader::remotes` so hosting matches `github.com/alice/demo`.
    run(
        &local,
        &["remote", "set-url", "origin", bare.to_str().unwrap()],
    );

    let path = WirePath::new(local.to_str().unwrap()).unwrap();
    let provider = FakeProvider::github();
    let (server, _) = TestServer::scripted_with(|cfg| {
        cfg.git = Some(Arc::new(HostedRemoteGit {
            inner: common::git_reader(cfg, env.clone()),
            hosted_url: "https://github.com/alice/demo.git".into(),
        }));
        cfg.hosting_providers = vec![provider];
    });
    let (mut c, _) = attach(&server);
    let ws = c.workspace.as_ref().unwrap().id;
    c.send(&ClientMsg::OpenGit {
        workspace: ws,
        target: GitOpen::Folder(path.clone()),
        another: false,
    });
    let tab = c.wait_workspace(|w| w.tabs.len() == 2).tabs[1].id;

    // Approve repo & run Discover to populate matched remotes.
    c.send(&ClientMsg::GitRead {
        workspace: ws,
        tab,
        request: 1,
        generation: 0,
        query: GitQuery::Approve(path),
    });
    let _ = c.wait_for("approved", |_, m| {
        matches!(m, ServerMsg::GitResult { request: 1, .. })
    });
    hosting_ask(&c, ws, tab, 1, HostingQuery::Discover);
    let _ = hosting_answer(&mut c, 1);

    // Trigger PR #42 checkout via HostingQuery -> server resolves `refs/pull/42/head` and sends GitEvent::Review!
    hosting_ask(
        &c,
        ws,
        tab,
        2,
        HostingQuery::CheckoutPullRequest {
            remote_name: WireName::cut("origin"),
            number: 42,
            branch: WireName::cut("pr/42"),
            worktree_path: None,
        },
    );
    assert!(matches!(
        hosting_answer(&mut c, 2),
        HostingAnswer::CheckoutStarted
    ));
    let review = c.wait_for("pr checkout review", |_, m| {
        matches!(
            m,
            ServerMsg::GitEvent { request: 2, event, .. }
                if !matches!(**event, GitWriteEvent::Progress(_))
        )
    });
    let ServerMsg::GitEvent {
        operation, event, ..
    } = review.msg
    else {
        unreachable!()
    };
    assert!(
        matches!(*event, GitWriteEvent::Review(_)),
        "expected Review, got unexpected event (op={operation})"
    );
    c.send(&ClientMsg::GitAction {
        workspace: ws,
        tab,
        request: 2,
        generation: 1,
        command: Box::new(GitWriteCmd::Confirm(operation)),
    });
    let _ = c.wait_for("pr checkout finished", |_, m| {
        matches!(
            m,
            ServerMsg::GitEvent { request: 2, event, .. }
                if matches!(**event, GitWriteEvent::Finished(_))
        )
    });
    let checked_head = String::from_utf8(
        Command::new("git")
            .current_dir(&local)
            .env_clear()
            .envs(env.iter().cloned())
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    assert_eq!(checked_head, pr_oid);
}
