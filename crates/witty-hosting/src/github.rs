//! GitHub hosting adapter wrapping the installed `gh` CLI.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};

use serde::Deserialize;
use serde_json::json;
use tempfile::TempDir;
use witty_core::git::remote::valid_url;
use witty_core::hosting::{
    Account, AccountId, AccountState, Capabilities, CreateIssue, CreatePr, CreateRepo,
    DeleteRepoTarget, HostName, HostedRepo, HostingError, HostingProvider, Issue, IssueFilter,
    ItemState, Notification, NotificationFilter, Page, PageRequest, PrFilter, ProviderKind,
    PullRequest, RemoteTarget, RepoFilter, Visibility, github_notification_web_url,
    validate_browser_url,
};

use crate::http::{
    HttpResponse, classify_cli_stderr, map_http_error, parse_http_include, percent_encode,
};
use crate::runner::{CliConfig, redact_secrets, run_cli};

const GH_QUIET_ENV: &[(&str, &str)] = &[
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1"),
    ("GH_PROMPT_DISABLED", "1"),
    ("GH_SPINNER_DISABLED", "1"),
    ("GH_TELEMETRY", "0"),
    ("NO_COLOR", "1"),
    ("CLICOLOR", "0"),
];

/// GitHub adapter backed by the installed `gh` CLI.
pub struct GitHubCli {
    config: CliConfig,
}

impl GitHubCli {
    /// Construct a production adapter using `gh` on the sanitized `PATH`.
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(CliConfig::for_program("gh"))
    }

    /// Construct an adapter with an explicit [`CliConfig`] (for tests).
    #[must_use]
    pub fn with_config(config: CliConfig) -> Self {
        Self { config }
    }

    fn base_extra_env(&self) -> Vec<(&'static str, OsString)> {
        let mut env: Vec<(&'static str, OsString)> = GH_QUIET_ENV
            .iter()
            .map(|&(k, v)| (k, OsString::from(v)))
            .collect();
        if let Some(ref dir) = self.config.config_dir {
            env.push(("GH_CONFIG_DIR", dir.clone()));
        }
        env
    }

    fn fetch_token(
        &self,
        host: &HostName,
        login: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<String, HostingError> {
        if login.is_empty() || login.chars().any(char::is_control) {
            return Err(HostingError::InvalidInput {
                message: "account login is empty or invalid".into(),
            });
        }
        let env_owned = self.base_extra_env();
        let env_refs: Vec<(&str, &OsStr)> =
            env_owned.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
        let host_os = OsStr::new(host.as_str());
        let login_os = OsStr::new(login);
        let args = [
            OsStr::new("auth"),
            OsStr::new("token"),
            OsStr::new("--hostname"),
            host_os,
            OsStr::new("--user"),
            login_os,
        ];
        let out = run_cli(
            ProviderKind::GitHub,
            &self.config,
            &args,
            &env_refs,
            None,
            &[],
            cancelled,
        )?;
        if out.code != 0 {
            let stderr = redact_secrets(&String::from_utf8_lossy(&out.stderr), &[]);
            return Err(HostingError::AuthRequired {
                message: if stderr.is_empty() {
                    format!("no valid token for {login} on {host}")
                } else {
                    stderr
                },
            });
        }
        let token = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if token.is_empty() {
            return Err(HostingError::AuthRequired {
                message: format!("empty token returned for {login} on {host}"),
            });
        }
        Ok(token)
    }

    fn api_request(
        &self,
        account: &AccountId,
        method: &str,
        endpoint: &str,
        body: Option<&serde_json::Value>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<HttpResponse, HostingError> {
        if account.provider != ProviderKind::GitHub {
            return Err(HostingError::InvalidInput {
                message: "GitHub adapter received non-GitHub account".into(),
            });
        }
        let token = self.fetch_token(&account.host, &account.login, cancelled)?;
        let empty_cfg = TempDir::new().map_err(|e| {
            HostingError::Provider(format!("cannot create isolated gh config dir: {e}"))
        })?;

        let token_var = if is_dot_com_token_host(&account.host) {
            "GH_TOKEN"
        } else {
            "GH_ENTERPRISE_TOKEN"
        };

        let mut env_owned: Vec<(&str, OsString)> = GH_QUIET_ENV
            .iter()
            .map(|&(k, v)| (k, OsString::from(v)))
            .collect();
        env_owned.push(("GH_CONFIG_DIR", empty_cfg.path().as_os_str().to_os_string()));
        env_owned.push((token_var, OsString::from(&token)));
        let env_refs: Vec<(&str, &OsStr)> =
            env_owned.iter().map(|(k, v)| (*k, v.as_os_str())).collect();

        let body_bytes = body
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|e| HostingError::Provider(format!("cannot encode JSON payload: {e}")))?;

        let mut args: Vec<&OsStr> = vec![
            OsStr::new("api"),
            OsStr::new("--hostname"),
            OsStr::new(account.host.as_str()),
            OsStr::new("-i"),
            OsStr::new("-X"),
            OsStr::new(method),
            OsStr::new("-H"),
            OsStr::new("Accept: application/vnd.github+json"),
        ];
        if body_bytes.is_some() {
            args.push(OsStr::new("--input"));
            args.push(OsStr::new("-"));
        }
        args.push(OsStr::new(endpoint));

        let secrets = [token.as_str()];
        let out = run_cli(
            ProviderKind::GitHub,
            &self.config,
            &args,
            &env_refs,
            body_bytes.as_deref(),
            &secrets,
            cancelled,
        )?;

        if out.stdout.starts_with(b"HTTP/") {
            let resp = parse_http_include(&out.stdout)?;
            if (200..300).contains(&resp.status) {
                return Ok(resp);
            }
            return Err(map_http_error(&resp));
        }

        if out.code != 0 {
            let stderr = redact_secrets(&String::from_utf8_lossy(&out.stderr), &secrets);
            return Err(classify_cli_stderr(&stderr));
        }

        parse_http_include(&out.stdout)
    }
}

impl Default for GitHubCli {
    fn default() -> Self {
        Self::new()
    }
}

fn is_dot_com_token_host(host: &HostName) -> bool {
    let h = host.host_only();
    h == "github.com" || h == "github.localhost" || h.ends_with(".ghe.com")
}

fn validate_segment(raw: &str, field: &str) -> Result<(), HostingError> {
    if raw.is_empty()
        || raw == "."
        || raw == ".."
        || raw.contains(['/', '\\', '?', '#', '@'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(HostingError::InvalidInput {
            message: format!("invalid {field}"),
        });
    }
    Ok(())
}

fn validate_target_for_account(
    account: &AccountId,
    target: &RemoteTarget,
) -> Result<(), HostingError> {
    if target.provider != ProviderKind::GitHub || target.host != account.host {
        return Err(HostingError::InvalidInput {
            message: "remote target host does not match selected GitHub account".into(),
        });
    }
    validate_segment(&target.owner_path, "owner")?;
    validate_segment(&target.repo_name, "repository")?;
    Ok(())
}

impl HostingProvider for GitHubCli {
    fn kind(&self) -> ProviderKind {
        ProviderKind::GitHub
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            create_repo: true,
            delete_repo: true,
            issues: true,
            pull_requests: true,
            notifications: true,
            multi_account_per_host: true,
        }
    }

    fn list_accounts(&self, cancelled: &dyn Fn() -> bool) -> Result<Vec<Account>, HostingError> {
        let env_owned = self.base_extra_env();
        let env_refs: Vec<(&str, &OsStr)> =
            env_owned.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
        let args = [
            OsStr::new("auth"),
            OsStr::new("status"),
            OsStr::new("--json"),
            OsStr::new("hosts"),
        ];
        let out = run_cli(
            ProviderKind::GitHub,
            &self.config,
            &args,
            &env_refs,
            None,
            &[],
            cancelled,
        )?;
        if out.stdout.is_empty() && out.code != 0 {
            let stderr = redact_secrets(&String::from_utf8_lossy(&out.stderr), &[]);
            return Err(classify_cli_stderr(&stderr));
        }
        let parsed: GhAuthStatus = serde_json::from_slice(&out.stdout).map_err(|e| {
            HostingError::Provider(format!("invalid JSON from gh auth status: {e}"))
        })?;
        let mut accounts = Vec::new();
        for (host_key, entries) in parsed.hosts {
            for entry in entries {
                let raw_host = if entry.host.is_empty() {
                    host_key.as_str()
                } else {
                    entry.host.as_str()
                };
                let Ok(host) = HostName::parse(raw_host) else {
                    continue;
                };
                if entry.login.is_empty() {
                    continue;
                }
                let state = classify_account_state(&entry.state, entry.error.as_deref());
                accounts.push(Account {
                    id: AccountId {
                        provider: ProviderKind::GitHub,
                        host,
                        login: entry.login,
                    },
                    state,
                    active: entry.active,
                });
            }
        }
        Ok(accounts)
    }

    fn list_repos(
        &self,
        account: &AccountId,
        filter: &RepoFilter,
        page: PageRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<HostedRepo>, HostingError> {
        let page = PageRequest::new(page.page, page.per_page);
        let query = filter.query.trim();
        let (endpoint, is_search) = if query.is_empty() {
            let mut ep = format!(
                "user/repos?sort=updated&direction=desc&per_page={}&page={}",
                page.per_page, page.page
            );
            if filter.mine_only {
                ep.push_str("&affiliation=owner");
            }
            (ep, false)
        } else {
            let mut q = query.to_owned();
            if filter.mine_only {
                q.push_str(" user:");
                q.push_str(&account.login);
            }
            let ep = format!(
                "search/repositories?q={}&sort=updated&per_page={}&page={}",
                percent_encode(&q),
                page.per_page,
                page.page
            );
            (ep, true)
        };

        let resp = self.api_request(account, "GET", &endpoint, None, cancelled)?;
        let raw_repos: Vec<GhRepo> = if is_search {
            let wrapped: GhSearchResult<GhRepo> = serde_json::from_slice(&resp.body)
                .map_err(|e| HostingError::Provider(format!("invalid search JSON: {e}")))?;
            wrapped.items
        } else {
            serde_json::from_slice(&resp.body)
                .map_err(|e| HostingError::Provider(format!("invalid repos JSON: {e}")))?
        };
        let items = raw_repos
            .into_iter()
            .map(|r| r.into_core(&account.host))
            .collect();
        Ok(Page {
            items,
            page: page.page,
            has_next: resp.has_next_page(),
            has_prev: resp.has_prev_page(page.page),
            rate_limit: resp.rate_limit(),
        })
    }

    fn create_repo(
        &self,
        account: &AccountId,
        req: &CreateRepo,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<HostedRepo, HostingError> {
        validate_segment(req.name.trim(), "repository name")?;
        let endpoint = match req
            .owner
            .as_deref()
            .map(str::trim)
            .filter(|o| !o.is_empty())
        {
            Some(org) if !org.eq_ignore_ascii_case(&account.login) => {
                validate_segment(org, "organization")?;
                format!("orgs/{}/repos", percent_encode(org))
            }
            _ => "user/repos".to_owned(),
        };
        let vis = match req.visibility {
            Visibility::Private => "private",
            Visibility::Public => "public",
            Visibility::Internal => "internal",
        };
        let payload = json!({
            "name": req.name.trim(),
            "description": req.description.trim(),
            "private": !matches!(req.visibility, Visibility::Public),
            "visibility": vis,
        });
        let resp = self.api_request(account, "POST", &endpoint, Some(&payload), cancelled)?;
        let repo: GhRepo = serde_json::from_slice(&resp.body)
            .map_err(|e| HostingError::Provider(format!("invalid created repo JSON: {e}")))?;
        Ok(repo.into_core(&account.host))
    }

    fn delete_repo(
        &self,
        account: &AccountId,
        target: &DeleteRepoTarget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), HostingError> {
        if target.host != account.host {
            return Err(HostingError::InvalidInput {
                message: "deletion target host does not match selected account".into(),
            });
        }
        validate_segment(&target.owner_path, "owner")?;
        validate_segment(&target.repo_name, "repository")?;
        let endpoint = format!(
            "repos/{}/{}",
            percent_encode(&target.owner_path),
            percent_encode(&target.repo_name)
        );
        let _ = self.api_request(account, "DELETE", &endpoint, None, cancelled)?;
        Ok(())
    }

    fn list_issues(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        filter: &IssueFilter,
        page: PageRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<Issue>, HostingError> {
        validate_target_for_account(account, target)?;
        let page = PageRequest::new(page.page, page.per_page);
        let query = filter.query.trim();
        let (endpoint, is_search) = if query.is_empty() {
            let state = match filter.state {
                ItemState::Open => "open",
                ItemState::Closed | ItemState::Merged => "closed",
                ItemState::All => "all",
            };
            let mut ep = format!(
                "repos/{}/{}/issues?state={state}&per_page={}&page={}",
                percent_encode(&target.owner_path),
                percent_encode(&target.repo_name),
                page.per_page,
                page.page
            );
            if filter.mine_only {
                ep.push_str("&creator=");
                ep.push_str(&percent_encode(&account.login));
            }
            (ep, false)
        } else {
            let mut q = format!(
                "repo:{}/{} is:issue {}",
                target.owner_path, target.repo_name, query
            );
            match filter.state {
                ItemState::Open => q.push_str(" is:open"),
                ItemState::Closed | ItemState::Merged => q.push_str(" is:closed"),
                ItemState::All => {}
            }
            if filter.mine_only {
                q.push_str(" author:");
                q.push_str(&account.login);
            }
            let ep = format!(
                "search/issues?q={}&per_page={}&page={}",
                percent_encode(&q),
                page.per_page,
                page.page
            );
            (ep, true)
        };

        let resp = self.api_request(account, "GET", &endpoint, None, cancelled)?;
        let raw_items: Vec<GhIssue> = if is_search {
            let wrapped: GhSearchResult<GhIssue> = serde_json::from_slice(&resp.body)
                .map_err(|e| HostingError::Provider(format!("invalid issue search JSON: {e}")))?;
            wrapped.items
        } else {
            serde_json::from_slice(&resp.body)
                .map_err(|e| HostingError::Provider(format!("invalid issues JSON: {e}")))?
        };
        let items = raw_items
            .into_iter()
            .filter(|i| i.pull_request.is_none())
            .map(|i| i.into_core(&account.host))
            .collect();
        Ok(Page {
            items,
            page: page.page,
            has_next: resp.has_next_page(),
            has_prev: resp.has_prev_page(page.page),
            rate_limit: resp.rate_limit(),
        })
    }

    fn create_issue(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        req: &CreateIssue,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Issue, HostingError> {
        validate_target_for_account(account, target)?;
        if req.title.trim().is_empty() {
            return Err(HostingError::InvalidInput {
                message: "issue title cannot be empty".into(),
            });
        }
        let endpoint = format!(
            "repos/{}/{}/issues",
            percent_encode(&target.owner_path),
            percent_encode(&target.repo_name)
        );
        let payload = json!({
            "title": req.title.trim(),
            "body": req.body,
        });
        let resp = self.api_request(account, "POST", &endpoint, Some(&payload), cancelled)?;
        let issue: GhIssue = serde_json::from_slice(&resp.body)
            .map_err(|e| HostingError::Provider(format!("invalid created issue JSON: {e}")))?;
        Ok(issue.into_core(&account.host))
    }

    fn list_pull_requests(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        filter: &PrFilter,
        page: PageRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<PullRequest>, HostingError> {
        validate_target_for_account(account, target)?;
        let page = PageRequest::new(page.page, page.per_page);
        let query = filter.query.trim();
        let (items, resp) = if query.is_empty() {
            let state = match filter.state {
                ItemState::Open => "open",
                ItemState::Closed | ItemState::Merged => "closed",
                ItemState::All => "all",
            };
            let endpoint = format!(
                "repos/{}/{}/pulls?state={state}&sort=updated&direction=desc&per_page={}&page={}",
                percent_encode(&target.owner_path),
                percent_encode(&target.repo_name),
                page.per_page,
                page.page
            );
            let resp = self.api_request(account, "GET", &endpoint, None, cancelled)?;
            let raw: Vec<GhPull> = serde_json::from_slice(&resp.body)
                .map_err(|e| HostingError::Provider(format!("invalid pulls JSON: {e}")))?;
            let prs = raw
                .into_iter()
                .map(|p| p.into_core(&account.host))
                .filter(|p| {
                    if filter.state == ItemState::Merged && p.state != ItemState::Merged {
                        return false;
                    }
                    if filter.mine_only && !p.author.eq_ignore_ascii_case(&account.login) {
                        return false;
                    }
                    true
                })
                .collect();
            (prs, resp)
        } else {
            let mut q = format!(
                "repo:{}/{} is:pr {}",
                target.owner_path, target.repo_name, query
            );
            match filter.state {
                ItemState::Open => q.push_str(" is:open"),
                ItemState::Closed => q.push_str(" is:closed is:unmerged"),
                ItemState::Merged => q.push_str(" is:merged"),
                ItemState::All => {}
            }
            if filter.mine_only {
                q.push_str(" author:");
                q.push_str(&account.login);
            }
            let endpoint = format!(
                "search/issues?q={}&per_page={}&page={}",
                percent_encode(&q),
                page.per_page,
                page.page
            );
            let resp = self.api_request(account, "GET", &endpoint, None, cancelled)?;
            let wrapped: GhSearchResult<GhSearchPr> = serde_json::from_slice(&resp.body)
                .map_err(|e| HostingError::Provider(format!("invalid PR search JSON: {e}")))?;
            let prs = wrapped
                .items
                .into_iter()
                .map(|p| p.into_core(&account.host))
                .collect();
            (prs, resp)
        };

        Ok(Page {
            items,
            page: page.page,
            has_next: resp.has_next_page(),
            has_prev: resp.has_prev_page(page.page),
            rate_limit: resp.rate_limit(),
        })
    }

    fn create_pull_request(
        &self,
        account: &AccountId,
        target: &RemoteTarget,
        req: &CreatePr,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PullRequest, HostingError> {
        validate_target_for_account(account, target)?;
        if req.title.trim().is_empty()
            || req.head_branch.trim().is_empty()
            || req.base_branch.trim().is_empty()
        {
            return Err(HostingError::InvalidInput {
                message: "pull request title, source branch, and base branch are required".into(),
            });
        }
        let endpoint = format!(
            "repos/{}/{}/pulls",
            percent_encode(&target.owner_path),
            percent_encode(&target.repo_name)
        );
        let payload = json!({
            "title": req.title.trim(),
            "body": req.body,
            "head": req.head_branch.trim(),
            "base": req.base_branch.trim(),
            "draft": req.draft,
        });
        let resp = self.api_request(account, "POST", &endpoint, Some(&payload), cancelled)?;
        let pr: GhPull = serde_json::from_slice(&resp.body)
            .map_err(|e| HostingError::Provider(format!("invalid created PR JSON: {e}")))?;
        Ok(pr.into_core(&account.host))
    }

    fn list_notifications(
        &self,
        account: &AccountId,
        filter: &NotificationFilter,
        page: PageRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<Notification>, HostingError> {
        let page = PageRequest::new(page.page, page.per_page);
        let endpoint = format!(
            "notifications?all={}&participating={}&per_page={}&page={}",
            !filter.unread_only, filter.participating, page.per_page, page.page
        );
        let resp = self.api_request(account, "GET", &endpoint, None, cancelled)?;
        let raw: Vec<GhNotification> = serde_json::from_slice(&resp.body)
            .map_err(|e| HostingError::Provider(format!("invalid notifications JSON: {e}")))?;
        let items = raw
            .into_iter()
            .map(|n| n.into_core(&account.host))
            .collect();
        Ok(Page {
            items,
            page: page.page,
            has_next: resp.has_next_page(),
            has_prev: resp.has_prev_page(page.page),
            rate_limit: resp.rate_limit(),
        })
    }

    fn mark_notification_read(
        &self,
        account: &AccountId,
        thread_id: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), HostingError> {
        validate_segment(thread_id, "notification thread id")?;
        let endpoint = format!("notifications/threads/{}", percent_encode(thread_id));
        let _ = self.api_request(account, "PATCH", &endpoint, None, cancelled)?;
        Ok(())
    }
}

fn classify_account_state(state: &str, error: Option<&str>) -> AccountState {
    if state.eq_ignore_ascii_case("success") {
        return AccountState::Ready;
    }
    let msg = error.unwrap_or("").trim();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("expired") {
        AccountState::Expired
    } else if lower.contains("401")
        || lower.contains("revoked")
        || lower.contains("bad credentials")
        || lower.contains("invalid")
    {
        AccountState::Revoked
    } else {
        AccountState::Error(redact_secrets(msg, &[]))
    }
}

fn checked_web_url(url: &str, host: &HostName) -> String {
    if validate_browser_url(url, host) {
        url.to_owned()
    } else {
        String::new()
    }
}

#[derive(Deserialize)]
struct GhAuthStatus {
    #[serde(default)]
    hosts: BTreeMap<String, Vec<GhAuthAccount>>,
}

#[derive(Deserialize)]
struct GhAuthAccount {
    #[serde(default)]
    host: String,
    #[serde(default)]
    login: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    active: bool,
    error: Option<String>,
}

#[derive(Deserialize)]
struct GhSearchResult<T> {
    #[serde(default = "Vec::new")]
    items: Vec<T>,
}

#[derive(Deserialize)]
struct GhOwner {
    #[serde(default)]
    login: String,
}

#[derive(Deserialize)]
struct GhRepo {
    #[serde(default)]
    name: String,
    #[serde(default)]
    full_name: String,
    owner: Option<GhOwner>,
    description: Option<String>,
    #[serde(default)]
    private: bool,
    visibility: Option<String>,
    default_branch: Option<String>,
    clone_url: Option<String>,
    ssh_url: Option<String>,
    #[serde(default)]
    html_url: String,
    updated_at: Option<String>,
    #[serde(default)]
    archived: bool,
}

impl GhRepo {
    fn into_core(self, host: &HostName) -> HostedRepo {
        let owner_path = self
            .owner
            .map(|o| o.login)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.full_name
                    .rsplit_once('/')
                    .map(|(owner, _)| owner.to_owned())
            })
            .unwrap_or_default();
        let visibility = match self.visibility.as_deref() {
            Some("public") => Visibility::Public,
            Some("internal") => Visibility::Internal,
            Some("private") => Visibility::Private,
            _ if self.private => Visibility::Private,
            _ => Visibility::Public,
        };
        HostedRepo {
            owner_path,
            name: self.name,
            full_name: self.full_name,
            description: self.description.unwrap_or_default(),
            visibility,
            default_branch: self.default_branch.unwrap_or_default(),
            https_url: self.clone_url.filter(|u| valid_url(u)),
            ssh_url: self.ssh_url.filter(|u| valid_url(u)),
            web_url: checked_web_url(&self.html_url, host),
            updated_at: self.updated_at.unwrap_or_default(),
            archived: self.archived,
        }
    }
}

#[derive(Deserialize)]
struct GhLabel {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct GhIssue {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    state: String,
    user: Option<GhOwner>,
    #[serde(default)]
    labels: Vec<GhLabel>,
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    updated_at: Option<String>,
    pull_request: Option<serde_json::Value>,
}

impl GhIssue {
    fn into_core(self, host: &HostName) -> Issue {
        let state = if self.state.eq_ignore_ascii_case("closed") {
            ItemState::Closed
        } else {
            ItemState::Open
        };
        Issue {
            number: self.number,
            title: self.title,
            state,
            author: self.user.map_or_default(|u| u.login),
            labels: self.labels.into_iter().map(|l| l.name).collect(),
            body: self.body.unwrap_or_default(),
            web_url: checked_web_url(&self.html_url, host),
            updated_at: self.updated_at.unwrap_or_default(),
        }
    }
}

#[derive(Deserialize)]
struct GhBranchRef {
    #[serde(default, rename = "ref")]
    ref_name: String,
}

#[derive(Deserialize)]
struct GhPull {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    draft: bool,
    user: Option<GhOwner>,
    head: Option<GhBranchRef>,
    base: Option<GhBranchRef>,
    #[serde(default)]
    labels: Vec<GhLabel>,
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    updated_at: Option<String>,
    merged_at: Option<String>,
}

impl GhPull {
    fn into_core(self, host: &HostName) -> PullRequest {
        let state = if self.merged_at.is_some() {
            ItemState::Merged
        } else if self.state.eq_ignore_ascii_case("closed") {
            ItemState::Closed
        } else {
            ItemState::Open
        };
        PullRequest {
            number: self.number,
            title: self.title,
            state,
            draft: self.draft,
            author: self.user.map_or_default(|u| u.login),
            source_branch: self.head.map_or_default(|b| b.ref_name),
            target_branch: self.base.map_or_default(|b| b.ref_name),
            labels: self.labels.into_iter().map(|l| l.name).collect(),
            body: self.body.unwrap_or_default(),
            web_url: checked_web_url(&self.html_url, host),
            updated_at: self.updated_at.unwrap_or_default(),
        }
    }
}

#[derive(Deserialize)]
struct GhSearchPrMeta {
    merged_at: Option<String>,
}

#[derive(Deserialize)]
struct GhSearchPr {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    draft: bool,
    user: Option<GhOwner>,
    #[serde(default)]
    labels: Vec<GhLabel>,
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    updated_at: Option<String>,
    pull_request: Option<GhSearchPrMeta>,
}

impl GhSearchPr {
    fn into_core(self, host: &HostName) -> PullRequest {
        let merged = self.pull_request.and_then(|p| p.merged_at).is_some();
        let state = if merged {
            ItemState::Merged
        } else if self.state.eq_ignore_ascii_case("closed") {
            ItemState::Closed
        } else {
            ItemState::Open
        };
        PullRequest {
            number: self.number,
            title: self.title,
            state,
            draft: self.draft,
            author: self.user.map_or_default(|u| u.login),
            source_branch: String::new(),
            target_branch: String::new(),
            labels: self.labels.into_iter().map(|l| l.name).collect(),
            body: self.body.unwrap_or_default(),
            web_url: checked_web_url(&self.html_url, host),
            updated_at: self.updated_at.unwrap_or_default(),
        }
    }
}

#[derive(Deserialize)]
struct GhNotifRepo {
    #[serde(default)]
    full_name: String,
}

#[derive(Deserialize)]
struct GhNotifSubject {
    #[serde(default)]
    title: String,
    #[serde(default, rename = "type")]
    kind: String,
    url: Option<String>,
}

#[derive(Deserialize)]
struct GhNotification {
    #[serde(default)]
    id: String,
    #[serde(default)]
    unread: bool,
    #[serde(default)]
    reason: String,
    updated_at: Option<String>,
    repository: Option<GhNotifRepo>,
    subject: Option<GhNotifSubject>,
}

impl GhNotification {
    fn into_core(self, host: &HostName) -> Notification {
        let repo_full_name = self.repository.map_or_default(|r| r.full_name);
        let (title, kind, subject_url) = self.subject.map_or_else(
            || (String::new(), String::new(), None),
            |s| (s.title, s.kind, s.url),
        );
        let web_url = github_notification_web_url(host, &repo_full_name, subject_url.as_deref())
            .unwrap_or_default();
        Notification {
            id: self.id,
            repo_full_name,
            title,
            kind,
            reason: self.reason,
            unread: self.unread,
            web_url,
            updated_at: self.updated_at.unwrap_or_default(),
        }
    }
}
