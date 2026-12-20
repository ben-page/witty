//! GitLab hosting adapter wrapping the installed `glab` CLI.

use std::ffi::{OsStr, OsString};

use serde::Deserialize;
use serde_json::json;
use tempfile::TempDir;
use witty_core::git::remote::valid_url;
use witty_core::hosting::{
    Account, AccountId, AccountState, Capabilities, CreateIssue, CreatePr, CreateRepo,
    DeleteRepoTarget, HostName, HostedRepo, HostingError, HostingProvider, Issue, IssueFilter,
    ItemState, Notification, NotificationFilter, Page, PageRequest, PrFilter, ProviderKind,
    PullRequest, RemoteTarget, RepoFilter, Visibility, validate_browser_url,
};

use crate::http::{
    HttpResponse, classify_cli_stderr, map_http_error, parse_http_include, percent_encode,
};
use crate::runner::{CliConfig, redact_secrets, run_cli};

const GLAB_QUIET_ENV: &[(&str, &str)] = &[
    ("GLAB_CHECK_UPDATE", "false"),
    ("GLAB_SEND_TELEMETRY", "false"),
    ("NO_COLOR", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
];

/// GitLab adapter backed by the installed `glab` CLI.
pub struct GitLabCli {
    config: CliConfig,
}

impl GitLabCli {
    /// Construct a production adapter using `glab` on the sanitized `PATH`.
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(CliConfig::for_program("glab"))
    }

    /// Construct an adapter with an explicit [`CliConfig`] (for tests).
    #[must_use]
    pub fn with_config(config: CliConfig) -> Self {
        Self { config }
    }

    fn base_extra_env(&self) -> Vec<(&'static str, OsString)> {
        let mut env: Vec<(&'static str, OsString)> = GLAB_QUIET_ENV
            .iter()
            .map(|&(k, v)| (k, OsString::from(v)))
            .collect();
        if let Some(ref dir) = self.config.config_dir {
            env.push(("GLAB_CONFIG_DIR", dir.clone()));
        }
        env
    }

    /// Confirm the host's configured `glab` user matches `account.login`, failing closed on any
    /// mismatch or missing credentials.
    fn verify_host_account(
        &self,
        account: &AccountId,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<GlabHostStatus, HostingError> {
        let env_owned = self.base_extra_env();
        let env_refs: Vec<(&str, &OsStr)> =
            env_owned.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
        let args = [
            OsStr::new("auth"),
            OsStr::new("status"),
            OsStr::new("--hostname"),
            OsStr::new(account.host.as_str()),
            OsStr::new("--output"),
            OsStr::new("json"),
        ];
        let out = run_cli(
            ProviderKind::GitLab,
            &self.config,
            &args,
            &env_refs,
            None,
            &[],
            cancelled,
        )?;
        if out.stdout.is_empty() {
            let stderr = redact_secrets(&String::from_utf8_lossy(&out.stderr), &[]);
            return Err(classify_cli_stderr(&stderr));
        }
        let parsed: GlabAuthStatus = serde_json::from_slice(&out.stdout).map_err(|e| {
            HostingError::Provider(format!("invalid JSON from glab auth status: {e}"))
        })?;
        let Some(entry) = parsed.hosts.into_iter().find(|h| {
            HostName::parse(&h.host).is_ok_and(|parsed_host| parsed_host == account.host)
        }) else {
            return Err(HostingError::AuthRequired {
                message: format!("no configured GitLab account for {}", account.host),
            });
        };
        if entry.token_source.eq_ignore_ascii_case("none") {
            return Err(HostingError::AuthRequired {
                message: format!("no credentials configured for {}", account.host),
            });
        }
        let user = entry.user.as_deref().unwrap_or("");
        if !user.eq_ignore_ascii_case(&account.login) {
            return Err(HostingError::AuthRequired {
                message: format!(
                    "configured GitLab account on {} does not match {}",
                    account.host, account.login
                ),
            });
        }
        Ok(entry)
    }

    fn fetch_config_token(
        &self,
        host: &HostName,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<String>, HostingError> {
        let env_owned = self.base_extra_env();
        let env_refs: Vec<(&str, &OsStr)> =
            env_owned.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
        let args = [
            OsStr::new("config"),
            OsStr::new("get"),
            OsStr::new("token"),
            OsStr::new("--host"),
            OsStr::new(host.as_str()),
        ];
        let out = run_cli(
            ProviderKind::GitLab,
            &self.config,
            &args,
            &env_refs,
            None,
            &[],
            cancelled,
        )?;
        if out.code != 0 {
            return Ok(None);
        }
        let token = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if token.is_empty() {
            Ok(None)
        } else {
            Ok(Some(token))
        }
    }

    fn api_request(
        &self,
        account: &AccountId,
        method: &str,
        endpoint: &str,
        body: Option<&serde_json::Value>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<HttpResponse, HostingError> {
        if account.provider != ProviderKind::GitLab {
            return Err(HostingError::InvalidInput {
                message: "GitLab adapter received non-GitLab account".into(),
            });
        }
        let status = self.verify_host_account(account, cancelled)?;
        let token = self.fetch_config_token(&account.host, cancelled)?;

        let mut env_owned: Vec<(&str, OsString)> = GLAB_QUIET_ENV
            .iter()
            .map(|&(k, v)| (k, OsString::from(v)))
            .collect();

        // Keep temp dir alive through the subprocess invocation.
        let isolated_dir: Option<TempDir>;
        let mut secrets_owned: Vec<String> = Vec::new();

        if let Some(tok) = token {
            let dir = TempDir::new().map_err(|e| {
                HostingError::Provider(format!("cannot create isolated glab config dir: {e}"))
            })?;
            env_owned.push(("GLAB_CONFIG_DIR", dir.path().as_os_str().to_os_string()));
            env_owned.push(("GITLAB_HOST", OsString::from(account.host.as_str())));
            env_owned.push(("GITLAB_TOKEN", OsString::from(&tok)));
            secrets_owned.push(tok);
            isolated_dir = Some(dir);
        } else if status.state.eq_ignore_ascii_case("success") {
            // OAuth / keyring login whose token `glab config get token` does not expose directly.
            // Host & user were verified above; pin `--hostname` and `GITLAB_HOST` with ambient tokens stripped.
            if let Some(ref dir) = self.config.config_dir {
                env_owned.push(("GLAB_CONFIG_DIR", dir.clone()));
            }
            env_owned.push(("GITLAB_HOST", OsString::from(account.host.as_str())));
            isolated_dir = None;
        } else {
            return Err(HostingError::AuthRequired {
                message: format!(
                    "authentication required for {} on {}",
                    account.login, account.host
                ),
            });
        }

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
        ];
        if body_bytes.is_some() {
            args.push(OsStr::new("--input"));
            args.push(OsStr::new("-"));
        }
        args.push(OsStr::new(endpoint));

        let secret_refs: Vec<&str> = secrets_owned.iter().map(String::as_str).collect();
        let out = run_cli(
            ProviderKind::GitLab,
            &self.config,
            &args,
            &env_refs,
            body_bytes.as_deref(),
            &secret_refs,
            cancelled,
        )?;
        drop(isolated_dir);

        if out.stdout.starts_with(b"HTTP/") {
            let resp = parse_http_include(&out.stdout)?;
            if (200..300).contains(&resp.status) {
                return Ok(resp);
            }
            return Err(map_http_error(&resp));
        }

        if out.code != 0 {
            let stderr = redact_secrets(&String::from_utf8_lossy(&out.stderr), &secret_refs);
            return Err(classify_cli_stderr(&stderr));
        }

        parse_http_include(&out.stdout)
    }

    fn resolve_namespace_id(
        &self,
        account: &AccountId,
        namespace: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<u64, HostingError> {
        let ep = format!("namespaces?search={}", percent_encode(namespace));
        let resp = self.api_request(account, "GET", &ep, None, cancelled)?;
        let list: Vec<GlabNamespace> = serde_json::from_slice(&resp.body)
            .map_err(|e| HostingError::Provider(format!("invalid namespaces JSON: {e}")))?;
        list.into_iter()
            .find(|n| n.full_path.eq_ignore_ascii_case(namespace))
            .map(|n| n.id)
            .ok_or_else(|| HostingError::InvalidInput {
                message: format!("GitLab namespace {namespace:?} not found"),
            })
    }
}

impl Default for GitLabCli {
    fn default() -> Self {
        Self::new()
    }
}

fn validate_path_component(raw: &str, field: &str) -> Result<(), HostingError> {
    if raw.is_empty()
        || raw
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        || raw.contains(['\\', '?', '#', '@'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(HostingError::InvalidInput {
            message: format!("invalid {field}"),
        });
    }
    Ok(())
}

fn encoded_project_path(
    account: &AccountId,
    target: &RemoteTarget,
) -> Result<String, HostingError> {
    if target.provider != ProviderKind::GitLab || target.host != account.host {
        return Err(HostingError::InvalidInput {
            message: "remote target host does not match selected GitLab account".into(),
        });
    }
    validate_path_component(&target.owner_path, "namespace")?;
    validate_path_component(&target.repo_name, "project")?;
    Ok(percent_encode(&format!(
        "{}/{}",
        target.owner_path, target.repo_name
    )))
}

impl HostingProvider for GitLabCli {
    fn kind(&self) -> ProviderKind {
        ProviderKind::GitLab
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            create_repo: true,
            delete_repo: true,
            issues: true,
            pull_requests: true,
            notifications: false,
            multi_account_per_host: false,
        }
    }

    fn list_accounts(&self, cancelled: &dyn Fn() -> bool) -> Result<Vec<Account>, HostingError> {
        let env_owned = self.base_extra_env();
        let env_refs: Vec<(&str, &OsStr)> =
            env_owned.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
        let args = [
            OsStr::new("auth"),
            OsStr::new("status"),
            OsStr::new("--all"),
            OsStr::new("--output"),
            OsStr::new("json"),
        ];
        let out = run_cli(
            ProviderKind::GitLab,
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
        let parsed: GlabAuthStatus = serde_json::from_slice(&out.stdout).map_err(|e| {
            HostingError::Provider(format!("invalid JSON from glab auth status: {e}"))
        })?;
        let mut accounts = Vec::new();
        for entry in parsed.hosts {
            // Skip synthetic unconfigured default host entries (`token_source: "none"`).
            if entry.token_source.eq_ignore_ascii_case("none") {
                continue;
            }
            let Ok(host) = HostName::parse(&entry.host) else {
                continue;
            };
            let login = entry
                .user
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("unknown")
                .to_owned();
            let state = classify_account_state(&entry.state, entry.error.as_deref());
            accounts.push(Account {
                id: AccountId {
                    provider: ProviderKind::GitLab,
                    host,
                    login,
                },
                state,
                active: true,
            });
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
        let mut endpoint = format!(
            "projects?membership=true&order_by=last_activity_at&sort=desc&per_page={}&page={}",
            page.per_page, page.page
        );
        if filter.mine_only {
            endpoint.push_str("&owned=true");
        }
        if !filter.query.trim().is_empty() {
            endpoint.push_str("&search=");
            endpoint.push_str(&percent_encode(filter.query.trim()));
        }
        let resp = self.api_request(account, "GET", &endpoint, None, cancelled)?;
        let raw: Vec<GlabProject> = serde_json::from_slice(&resp.body)
            .map_err(|e| HostingError::Provider(format!("invalid projects JSON: {e}")))?;
        let items = raw
            .into_iter()
            .map(|p| p.into_core(&account.host))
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
        let name = req.name.trim();
        if name.is_empty()
            || name.contains(['/', '\\', '?', '#', '@'])
            || name.chars().any(char::is_control)
        {
            return Err(HostingError::InvalidInput {
                message: "invalid project name".into(),
            });
        }
        let vis = match req.visibility {
            Visibility::Private => "private",
            Visibility::Public => "public",
            Visibility::Internal => "internal",
        };
        let mut payload = json!({
            "name": name,
            "description": req.description.trim(),
            "visibility": vis,
        });
        if let Some(ns) = req
            .owner
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !ns.eq_ignore_ascii_case(&account.login)
        {
            validate_path_component(ns, "namespace")?;
            let ns_id = self.resolve_namespace_id(account, ns, cancelled)?;
            payload["namespace_id"] = json!(ns_id);
        }
        let resp = self.api_request(account, "POST", "projects", Some(&payload), cancelled)?;
        let project: GlabProject = serde_json::from_slice(&resp.body)
            .map_err(|e| HostingError::Provider(format!("invalid created project JSON: {e}")))?;
        Ok(project.into_core(&account.host))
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
        validate_path_component(&target.owner_path, "namespace")?;
        validate_path_component(&target.repo_name, "project")?;
        let full = format!("{}/{}", target.owner_path, target.repo_name);
        let endpoint = format!("projects/{}", percent_encode(&full));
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
        let project = encoded_project_path(account, target)?;
        let page = PageRequest::new(page.page, page.per_page);
        let state = match filter.state {
            ItemState::Open => "opened",
            ItemState::Closed | ItemState::Merged => "closed",
            ItemState::All => "all",
        };
        let mut endpoint = format!(
            "projects/{project}/issues?state={state}&order_by=updated_at&sort=desc&per_page={}&page={}",
            page.per_page, page.page
        );
        if filter.mine_only {
            endpoint.push_str("&scope=created_by_me");
        }
        if !filter.query.trim().is_empty() {
            endpoint.push_str("&search=");
            endpoint.push_str(&percent_encode(filter.query.trim()));
        }
        let resp = self.api_request(account, "GET", &endpoint, None, cancelled)?;
        let raw: Vec<GlabIssue> = serde_json::from_slice(&resp.body)
            .map_err(|e| HostingError::Provider(format!("invalid GitLab issues JSON: {e}")))?;
        let items = raw
            .into_iter()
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
        let project = encoded_project_path(account, target)?;
        if req.title.trim().is_empty() {
            return Err(HostingError::InvalidInput {
                message: "issue title cannot be empty".into(),
            });
        }
        let endpoint = format!("projects/{project}/issues");
        let payload = json!({
            "title": req.title.trim(),
            "description": req.body,
        });
        let resp = self.api_request(account, "POST", &endpoint, Some(&payload), cancelled)?;
        let issue: GlabIssue = serde_json::from_slice(&resp.body).map_err(|e| {
            HostingError::Provider(format!("invalid created GitLab issue JSON: {e}"))
        })?;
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
        let project = encoded_project_path(account, target)?;
        let page = PageRequest::new(page.page, page.per_page);
        let state = match filter.state {
            ItemState::Open => "opened",
            ItemState::Closed => "closed",
            ItemState::Merged => "merged",
            ItemState::All => "all",
        };
        let mut endpoint = format!(
            "projects/{project}/merge_requests?state={state}&order_by=updated_at&sort=desc&per_page={}&page={}",
            page.per_page, page.page
        );
        if filter.mine_only {
            endpoint.push_str("&scope=created_by_me");
        }
        if !filter.query.trim().is_empty() {
            endpoint.push_str("&search=");
            endpoint.push_str(&percent_encode(filter.query.trim()));
        }
        let resp = self.api_request(account, "GET", &endpoint, None, cancelled)?;
        let raw: Vec<GlabMergeRequest> = serde_json::from_slice(&resp.body)
            .map_err(|e| HostingError::Provider(format!("invalid merge requests JSON: {e}")))?;
        let items = raw
            .into_iter()
            .map(|mr| mr.into_core(&account.host))
            .collect();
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
        let project = encoded_project_path(account, target)?;
        if req.title.trim().is_empty()
            || req.head_branch.trim().is_empty()
            || req.base_branch.trim().is_empty()
        {
            return Err(HostingError::InvalidInput {
                message: "merge request title, source branch, and target branch are required"
                    .into(),
            });
        }
        let raw_title = req.title.trim();
        let title = if req.draft
            && !raw_title
                .get(..6)
                .is_some_and(|p| p.eq_ignore_ascii_case("draft:"))
        {
            format!("Draft: {raw_title}")
        } else {
            raw_title.to_owned()
        };
        let endpoint = format!("projects/{project}/merge_requests");
        let payload = json!({
            "title": title,
            "description": req.body,
            "source_branch": req.head_branch.trim(),
            "target_branch": req.base_branch.trim(),
        });
        let resp = self.api_request(account, "POST", &endpoint, Some(&payload), cancelled)?;
        let mr: GlabMergeRequest = serde_json::from_slice(&resp.body)
            .map_err(|e| HostingError::Provider(format!("invalid created MR JSON: {e}")))?;
        Ok(mr.into_core(&account.host))
    }

    fn list_notifications(
        &self,
        _account: &AccountId,
        _filter: &NotificationFilter,
        _page: PageRequest,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<Page<Notification>, HostingError> {
        Err(HostingError::Unsupported)
    }

    fn mark_notification_read(
        &self,
        _account: &AccountId,
        _thread_id: &str,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<(), HostingError> {
        Err(HostingError::Unsupported)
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
    } else if lower.contains("401") || lower.contains("unauthorized") || lower.contains("revoked") {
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
struct GlabAuthStatus {
    #[serde(default)]
    hosts: Vec<GlabHostStatus>,
}

#[derive(Deserialize)]
struct GlabHostStatus {
    #[serde(default)]
    host: String,
    #[serde(default)]
    state: String,
    user: Option<String>,
    error: Option<String>,
    #[serde(default)]
    token_source: String,
}

#[derive(Deserialize)]
struct GlabNamespace {
    id: u64,
    #[serde(default)]
    full_path: String,
}

#[derive(Deserialize)]
struct GlabProject {
    #[serde(default)]
    name: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    path_with_namespace: String,
    description: Option<String>,
    visibility: Option<String>,
    default_branch: Option<String>,
    http_url_to_repo: Option<String>,
    ssh_url_to_repo: Option<String>,
    #[serde(default)]
    web_url: String,
    last_activity_at: Option<String>,
    #[serde(default)]
    archived: bool,
}

impl GlabProject {
    fn into_core(self, host: &HostName) -> HostedRepo {
        let (owner_path, repo_name) = match self.path_with_namespace.rsplit_once('/') {
            Some((owner, repo)) => (owner.to_owned(), repo.to_owned()),
            None => (
                String::new(),
                if self.path.is_empty() {
                    self.name.clone()
                } else {
                    self.path.clone()
                },
            ),
        };
        let visibility = match self.visibility.as_deref() {
            Some("public") => Visibility::Public,
            Some("internal") => Visibility::Internal,
            _ => Visibility::Private,
        };
        HostedRepo {
            owner_path,
            name: repo_name,
            full_name: self.path_with_namespace,
            description: self.description.unwrap_or_default(),
            visibility,
            default_branch: self.default_branch.unwrap_or_default(),
            https_url: self.http_url_to_repo.filter(|u| valid_url(u)),
            ssh_url: self.ssh_url_to_repo.filter(|u| valid_url(u)),
            web_url: checked_web_url(&self.web_url, host),
            updated_at: self.last_activity_at.unwrap_or_default(),
            archived: self.archived,
        }
    }
}

#[derive(Deserialize)]
struct GlabAuthor {
    #[serde(default)]
    username: String,
}

#[derive(Deserialize)]
struct GlabIssue {
    iid: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    state: String,
    author: Option<GlabAuthor>,
    #[serde(default)]
    labels: Vec<String>,
    description: Option<String>,
    #[serde(default)]
    web_url: String,
    updated_at: Option<String>,
}

impl GlabIssue {
    fn into_core(self, host: &HostName) -> Issue {
        let state = if self.state.eq_ignore_ascii_case("closed") {
            ItemState::Closed
        } else {
            ItemState::Open
        };
        Issue {
            number: self.iid,
            title: self.title,
            state,
            author: self.author.map_or_default(|a| a.username),
            labels: self.labels,
            body: self.description.unwrap_or_default(),
            web_url: checked_web_url(&self.web_url, host),
            updated_at: self.updated_at.unwrap_or_default(),
        }
    }
}

#[derive(Deserialize)]
struct GlabMergeRequest {
    iid: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    work_in_progress: bool,
    author: Option<GlabAuthor>,
    #[serde(default)]
    source_branch: String,
    #[serde(default)]
    target_branch: String,
    #[serde(default)]
    labels: Vec<String>,
    description: Option<String>,
    #[serde(default)]
    web_url: String,
    updated_at: Option<String>,
}

impl GlabMergeRequest {
    fn into_core(self, host: &HostName) -> PullRequest {
        let state = if self.state.eq_ignore_ascii_case("merged") {
            ItemState::Merged
        } else if self.state.eq_ignore_ascii_case("closed") {
            ItemState::Closed
        } else {
            ItemState::Open
        };
        PullRequest {
            number: self.iid,
            title: self.title,
            state,
            draft: self.draft || self.work_in_progress,
            author: self.author.map_or_default(|a| a.username),
            source_branch: self.source_branch,
            target_branch: self.target_branch,
            labels: self.labels,
            body: self.description.unwrap_or_default(),
            web_url: checked_web_url(&self.web_url, host),
            updated_at: self.updated_at.unwrap_or_default(),
        }
    }
}
