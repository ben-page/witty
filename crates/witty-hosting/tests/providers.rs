//! Shared `HostingProvider` conformance suite and adversarial dual-host isolation tests
//! covering `GitHubCli` (`gh`) and `GitLabCli` (`glab`) against simulated CLI executables.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;
use witty_core::hosting::{
    AccountId, AccountState, CreateIssue, CreatePr, CreateRepo, DeleteRepoTarget, HostName,
    HostingError, HostingProvider, IssueFilter, NotificationFilter, PageRequest, PrFilter,
    ProviderKind, RemoteTarget, RepoFilter, Visibility,
};
use witty_hosting::{CliConfig, GitHubCli, GitLabCli};

const NEVER: fn() -> bool = || false;

fn write_executable(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).unwrap();
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).unwrap();
    path
}

fn read_jsonl_log(path: &Path) -> Vec<Value> {
    if !path.exists() {
        return Vec::new();
    }
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Fake `gh` CLI supporting two hosts (`github.com` with two users `alice` and `bob`,
/// plus `ghe.example` with user `carol`) and logging every invocation's argv, env, and stdin.
const FAKE_GH: &str = r#"#!/usr/bin/env python3
import os, sys, json

log_path = os.environ["FAKE_LOG"]
mode = os.environ.get("FAKE_MODE", "ok")
stdin_data = "" if sys.stdin.isatty() else sys.stdin.read()

entry = {
    "argv": sys.argv[1:],
    "stdin": stdin_data,
    "GH_TOKEN": os.environ.get("GH_TOKEN"),
    "GITHUB_TOKEN": os.environ.get("GITHUB_TOKEN"),
    "GH_ENTERPRISE_TOKEN": os.environ.get("GH_ENTERPRISE_TOKEN"),
    "GITHUB_ENTERPRISE_TOKEN": os.environ.get("GITHUB_ENTERPRISE_TOKEN"),
    "GH_CONFIG_DIR": os.environ.get("GH_CONFIG_DIR"),
    "GH_HOST": os.environ.get("GH_HOST"),
    "GH_REPO": os.environ.get("GH_REPO"),
    "GH_NO_UPDATE_NOTIFIER": os.environ.get("GH_NO_UPDATE_NOTIFIER"),
    "GH_PROMPT_DISABLED": os.environ.get("GH_PROMPT_DISABLED"),
}
with open(log_path, "a") as f:
    f.write(json.dumps(entry) + "\n")

args = sys.argv[1:]

if mode == "hang":
    import time
    time.sleep(30)
    sys.exit(0)
if mode == "oversize":
    sys.stdout.write("HTTP/2 200 OK\r\n\r\n" + ("x" * 200000))
    sys.stdout.flush()
    sys.exit(0)
if mode == "leak_stderr":
    tok = os.environ.get("GH_TOKEN") or os.environ.get("GH_ENTERPRISE_TOKEN") or "gho_alice_tok"
    sys.stderr.write(f"fatal boom token={tok} end\n")
    sys.exit(1)

if args[:3] == ["auth", "status", "--json"]:
    out = {
        "hosts": {
            "github.com": [
                {"host": "github.com", "login": "alice", "state": "success", "active": True},
                {"host": "github.com", "login": "bob", "state": "success", "active": False},
            ],
            "ghe.example": [
                {"host": "ghe.example", "login": "carol", "state": "success", "active": True},
            ],
        }
    }
    print(json.dumps(out))
    sys.exit(0)

if args[:2] == ["auth", "token"]:
    host = args[args.index("--hostname") + 1]
    user = args[args.index("--user") + 1]
    if mode == "token_fail":
        sys.stderr.write("no oauth token\n")
        sys.exit(1)
    tokens = {
        ("github.com", "alice"): "gho_alice_tok",
        ("github.com", "bob"): "gho_bob_tok",
        ("ghe.example", "carol"): "gho_carol_ent_tok",
    }
    tok = tokens.get((host, user))
    if not tok:
        sys.stderr.write("not logged in\n")
        sys.exit(1)
    print(tok)
    sys.exit(0)

if args[:1] == ["api"]:
    host = args[args.index("--hostname") + 1]
    method = args[args.index("-X") + 1] if "-X" in args else "GET"
    endpoint = [a for a in args[1:] if not a.startswith("-") and a not in (host, method, "-")][-1]

    if mode == "unauthorized":
        print("HTTP/2 401 Unauthorized\r\nContent-Type: application/json\r\n\r\n{\"message\":\"Bad credentials\"}")
        sys.exit(1)
    if mode == "rate_429":
        print("HTTP/2 429 Too Many Requests\r\nRetry-After: 45\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: 1700001234\r\n\r\n{\"message\":\"rate limit\"}")
        sys.exit(1)
    if mode == "rate_403":
        print("HTTP/2 403 Forbidden\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: 1700005678\r\n\r\n{\"message\":\"API rate limit exceeded\"}")
        sys.exit(1)
    if mode == "offline":
        sys.stderr.write("error connecting to github.com: dial tcp: no such host\n")
        sys.exit(1)
    if mode == "api_leak_stderr":
        tok = os.environ.get("GH_TOKEN") or os.environ.get("GH_ENTERPRISE_TOKEN") or ""
        sys.stderr.write(f"api boom secret={tok} end\n")
        sys.exit(1)

    # Verify token routing & empty GH_CONFIG_DIR
    if host == "github.com":
        assert os.environ.get("GH_TOKEN") in ("gho_alice_tok", "gho_bob_tok"), f"bad GH_TOKEN for {host}"
        assert not os.environ.get("GH_ENTERPRISE_TOKEN"), "enterprise token leaked to github.com"
    else:
        assert os.environ.get("GH_ENTERPRISE_TOKEN") == "gho_carol_ent_tok", f"bad enterprise token for {host}"
        assert not os.environ.get("GH_TOKEN"), "cloud token leaked to enterprise host"
    cfg_dir = os.environ.get("GH_CONFIG_DIR")
    assert cfg_dir and os.path.isdir(cfg_dir) and len(os.listdir(cfg_dir)) == 0, f"non-empty GH_CONFIG_DIR: {cfg_dir}"

    if method == "GET" and endpoint.startswith("user/repos"):
        page = 2 if "page=2" in endpoint else 1
        link = f'<https://api.{host}/user/repos?page=2>; rel="next"' if page == 1 else f'<https://api.{host}/user/repos?page=1>; rel="prev"'
        owner = "alice" if os.environ.get("GH_TOKEN") == "gho_alice_tok" else ("bob" if os.environ.get("GH_TOKEN") == "gho_bob_tok" else "carol")
        repos = [{
            "name": f"repo-p{page}",
            "full_name": f"{owner}/repo-p{page}",
            "owner": {"login": owner},
            "description": f"page {page}",
            "private": True,
            "visibility": "private",
            "default_branch": "main",
            "clone_url": f"https://{host}/{owner}/repo-p{page}.git",
            "ssh_url": f"git@{host}:{owner}/repo-p{page}.git",
            "html_url": f"https://{host}/{owner}/repo-p{page}",
            "updated_at": "2026-12-20T10:00:00Z",
            "archived": False,
        }]
        print(f"HTTP/2 100 Continue\r\n\r\nHTTP/2 200 OK\r\nLink: {link}\r\nX-RateLimit-Remaining: 4999\r\nX-RateLimit-Reset: 1700009999\r\n\r\n" + json.dumps(repos))
        sys.exit(0)

    if method == "POST" and (endpoint == "user/repos" or endpoint.startswith("orgs/")):
        payload = json.loads(stdin_data)
        owner = endpoint.split("/")[1] if endpoint.startswith("orgs/") else "alice"
        name = payload["name"]
        repo = {
            "name": name,
            "full_name": f"{owner}/{name}",
            "owner": {"login": owner},
            "description": payload.get("description", ""),
            "private": payload.get("private", True),
            "visibility": payload.get("visibility", "private"),
            "default_branch": "main",
            "clone_url": f"https://{host}/{owner}/{name}.git",
            "ssh_url": f"git@{host}:{owner}/{name}.git",
            "html_url": f"https://{host}/{owner}/{name}",
            "updated_at": "2026-12-20T12:00:00Z",
            "archived": False,
        }
        print("HTTP/2 201 Created\r\n\r\n" + json.dumps(repo))
        sys.exit(0)

    if method == "DELETE" and endpoint.startswith("repos/"):
        print("HTTP/2 204 No Content\r\n\r\n")
        sys.exit(0)

    if method == "GET" and "/issues" in endpoint:
        items = [
            {
                "number": 7,
                "title": "Real issue",
                "state": "open",
                "user": {"login": "alice"},
                "labels": [{"name": "bug"}],
                "body": "Details",
                "html_url": f"https://{host}/alice/demo/issues/7",
                "updated_at": "2026-12-20T11:00:00Z",
            },
            {
                "number": 8,
                "title": "PR disguised as issue",
                "state": "open",
                "user": {"login": "alice"},
                "labels": [],
                "body": "",
                "html_url": f"https://{host}/alice/demo/pull/8",
                "updated_at": "2026-12-20T11:00:00Z",
                "pull_request": {"url": "https://api.github.com/repos/alice/demo/pulls/8"},
            },
        ]
        print("HTTP/2 200 OK\r\n\r\n" + json.dumps(items))
        sys.exit(0)

    if method == "POST" and endpoint.endswith("/issues"):
        payload = json.loads(stdin_data)
        item = {
            "number": 9,
            "title": payload["title"],
            "state": "open",
            "user": {"login": "alice"},
            "labels": [],
            "body": payload.get("body", ""),
            "html_url": f"https://{host}/alice/demo/issues/9",
            "updated_at": "2026-12-20T12:00:00Z",
        }
        print("HTTP/2 201 Created\r\n\r\n" + json.dumps(item))
        sys.exit(0)

    if method == "GET" and "/pulls" in endpoint:
        items = [{
            "number": 42,
            "title": "Add hosting",
            "state": "open",
            "draft": True,
            "user": {"login": "alice"},
            "head": {"ref": "feat/hosting"},
            "base": {"ref": "main"},
            "labels": [{"name": "feature"}],
            "body": "PR body",
            "html_url": f"https://{host}/alice/demo/pull/42",
            "updated_at": "2026-12-20T12:00:00Z",
            "merged_at": None,
        }]
        print("HTTP/2 200 OK\r\n\r\n" + json.dumps(items))
        sys.exit(0)

    if method == "POST" and endpoint.endswith("/pulls"):
        payload = json.loads(stdin_data)
        item = {
            "number": 43,
            "title": payload["title"],
            "state": "open",
            "draft": payload.get("draft", False),
            "user": {"login": "alice"},
            "head": {"ref": payload["head"]},
            "base": {"ref": payload["base"]},
            "labels": [],
            "body": payload.get("body", ""),
            "html_url": f"https://{host}/alice/demo/pull/43",
            "updated_at": "2026-12-20T12:00:00Z",
            "merged_at": None,
        }
        print("HTTP/2 201 Created\r\n\r\n" + json.dumps(item))
        sys.exit(0)

    if method == "GET" and endpoint.startswith("notifications"):
        api_base = "https://api.github.com" if host == "github.com" else f"https://{host}/api/v3"
        items = [{
            "id": "1001",
            "unread": True,
            "reason": "review_requested",
            "updated_at": "2026-12-20T12:00:00Z",
            "repository": {"full_name": "alice/demo"},
            "subject": {
                "title": "Review PR 42",
                "type": "PullRequest",
                "url": f"{api_base}/repos/alice/demo/pulls/42",
            },
        }]
        print("HTTP/2 200 OK\r\n\r\n" + json.dumps(items))
        sys.exit(0)

    if method == "PATCH" and endpoint.startswith("notifications/threads/"):
        print("HTTP/2 205 Reset Content\r\n\r\n")
        sys.exit(0)

sys.stderr.write(f"unexpected fake gh call: {args}\n")
sys.exit(1)
"#;

/// Fake `glab` CLI supporting two hosts (`gitlab.com` user `dana`, `gitlab.corp.example` user `erin`)
/// and matching real `glab` 1.139.0 schemas.
const FAKE_GLAB: &str = r#"#!/usr/bin/env python3
import os, sys, json

log_path = os.environ["FAKE_LOG"]
mode = os.environ.get("FAKE_MODE", "ok")
stdin_data = "" if sys.stdin.isatty() else sys.stdin.read()

entry = {
    "argv": sys.argv[1:],
    "stdin": stdin_data,
    "GITLAB_TOKEN": os.environ.get("GITLAB_TOKEN"),
    "OAUTH_TOKEN": os.environ.get("OAUTH_TOKEN"),
    "GITLAB_HOST": os.environ.get("GITLAB_HOST"),
    "GLAB_CONFIG_DIR": os.environ.get("GLAB_CONFIG_DIR"),
    "GLAB_CHECK_UPDATE": os.environ.get("GLAB_CHECK_UPDATE"),
    "GLAB_SEND_TELEMETRY": os.environ.get("GLAB_SEND_TELEMETRY"),
}
with open(log_path, "a") as f:
    f.write(json.dumps(entry) + "\n")

args = sys.argv[1:]

if mode == "hang":
    import time
    time.sleep(30)
    sys.exit(0)

if args[:2] == ["auth", "status"]:
    hosts = [
        {"host": "gitlab.com", "state": "success", "user": "dana", "token_source": "config_file"},
        {"host": "gitlab.corp.example", "state": "success", "user": "erin", "token_source": "config_file"},
        {"host": "unconfigured.example", "state": "error", "error": "no token", "token_source": "none"},
    ]
    if "--hostname" in args:
        h = args[args.index("--hostname") + 1]
        hosts = [x for x in hosts if x["host"] == h]
    print(json.dumps({"hosts": hosts}))
    sys.exit(0)

if args[:3] == ["config", "get", "token"]:
    host = args[args.index("--host") + 1]
    if mode == "token_fail":
        sys.exit(1)
    tokens = {
        "gitlab.com": "glpat_dana_tok",
        "gitlab.corp.example": "glpat_erin_corp_tok",
    }
    tok = tokens.get(host)
    if not tok:
        sys.exit(1)
    print(tok)
    sys.exit(0)

if args[:1] == ["api"]:
    host = args[args.index("--hostname") + 1]
    method = args[args.index("-X") + 1] if "-X" in args else "GET"
    endpoint = [a for a in args[1:] if not a.startswith("-") and a not in (host, method, "-")][-1]

    if mode == "unauthorized":
        print("HTTP/2 401 Unauthorized\r\n\r\n{\"message\":\"401 Unauthorized\"}")
        sys.exit(1)
    if mode == "rate_429":
        print("HTTP/2 429 Too Many Requests\r\nRetry-After: 30\r\nRateLimit-Remaining: 0\r\nRateLimit-Reset: 1700002222\r\n\r\n{\"message\":\"Too many requests\"}")
        sys.exit(1)

    expected_tok = "glpat_dana_tok" if host == "gitlab.com" else "glpat_erin_corp_tok"
    assert os.environ.get("GITLAB_TOKEN") == expected_tok, f"wrong token for {host}: {os.environ.get('GITLAB_TOKEN')}"
    assert os.environ.get("GITLAB_HOST") == host, f"wrong GITLAB_HOST: {os.environ.get('GITLAB_HOST')}"
    assert not os.environ.get("OAUTH_TOKEN"), "ambient OAUTH_TOKEN leaked"
    cfg_dir = os.environ.get("GLAB_CONFIG_DIR")
    assert cfg_dir and os.path.isdir(cfg_dir) and len(os.listdir(cfg_dir)) == 0, f"non-empty GLAB_CONFIG_DIR: {cfg_dir}"

    owner = "dana" if host == "gitlab.com" else "erin/sub"

    if method == "GET" and endpoint.startswith("projects?"):
        page = 2 if "page=2" in endpoint else 1
        next_hdr = "X-Next-Page: 2\r\n" if page == 1 else "X-Prev-Page: 1\r\n"
        projects = [{
            "name": f"proj-p{page}",
            "path": f"proj-p{page}",
            "path_with_namespace": f"{owner}/proj-p{page}",
            "description": f"page {page}",
            "visibility": "private",
            "default_branch": "main",
            "http_url_to_repo": f"https://{host}/{owner}/proj-p{page}.git",
            "ssh_url_to_repo": f"git@{host}:{owner}/proj-p{page}.git",
            "web_url": f"https://{host}/{owner}/proj-p{page}",
            "last_activity_at": "2026-12-20T10:00:00Z",
            "archived": False,
        }]
        print(f"HTTP/2 200 OK\r\n{next_hdr}RateLimit-Remaining: 199\r\nRateLimit-Reset: 1700009999\r\n\r\n" + json.dumps(projects))
        sys.exit(0)

    if method == "POST" and endpoint == "projects":
        payload = json.loads(stdin_data)
        name = payload["name"]
        project = {
            "name": name,
            "path": name,
            "path_with_namespace": f"{owner}/{name}",
            "description": payload.get("description", ""),
            "visibility": payload.get("visibility", "private"),
            "default_branch": "main",
            "http_url_to_repo": f"https://{host}/{owner}/{name}.git",
            "ssh_url_to_repo": f"git@{host}:{owner}/{name}.git",
            "web_url": f"https://{host}/{owner}/{name}",
            "last_activity_at": "2026-12-20T12:00:00Z",
            "archived": False,
        }
        print("HTTP/2 201 Created\r\n\r\n" + json.dumps(project))
        sys.exit(0)

    if method == "DELETE" and endpoint.startswith("projects/"):
        print("HTTP/2 202 Accepted\r\n\r\n{\"message\":\"202 Accepted\"}")
        sys.exit(0)

    if method == "GET" and "/issues" in endpoint:
        items = [{
            "iid": 5,
            "title": "GitLab issue",
            "state": "opened",
            "author": {"username": "dana"},
            "labels": ["backend"],
            "description": "Issue body",
            "web_url": f"https://{host}/{owner}/demo/-/issues/5",
            "updated_at": "2026-12-20T11:00:00Z",
        }]
        print("HTTP/2 200 OK\r\n\r\n" + json.dumps(items))
        sys.exit(0)

    if method == "POST" and endpoint.endswith("/issues"):
        payload = json.loads(stdin_data)
        item = {
            "iid": 6,
            "title": payload["title"],
            "state": "opened",
            "author": {"username": "dana"},
            "labels": [],
            "description": payload.get("description", ""),
            "web_url": f"https://{host}/{owner}/demo/-/issues/6",
            "updated_at": "2026-12-20T12:00:00Z",
        }
        print("HTTP/2 201 Created\r\n\r\n" + json.dumps(item))
        sys.exit(0)

    if method == "GET" and "/merge_requests" in endpoint:
        items = [{
            "iid": 17,
            "title": "Draft: GitLab MR",
            "state": "opened",
            "draft": True,
            "author": {"username": "dana"},
            "source_branch": "feat/mr",
            "target_branch": "main",
            "labels": ["ui"],
            "description": "MR body",
            "web_url": f"https://{host}/{owner}/demo/-/merge_requests/17",
            "updated_at": "2026-12-20T12:00:00Z",
        }]
        print("HTTP/2 200 OK\r\n\r\n" + json.dumps(items))
        sys.exit(0)

    if method == "POST" and endpoint.endswith("/merge_requests"):
        payload = json.loads(stdin_data)
        item = {
            "iid": 18,
            "title": payload["title"],
            "state": "opened",
            "draft": payload["title"].startswith("Draft:"),
            "author": {"username": "dana"},
            "source_branch": payload["source_branch"],
            "target_branch": payload["target_branch"],
            "labels": [],
            "description": payload.get("description", ""),
            "web_url": f"https://{host}/{owner}/demo/-/merge_requests/18",
            "updated_at": "2026-12-20T12:00:00Z",
        }
        print("HTTP/2 201 Created\r\n\r\n" + json.dumps(item))
        sys.exit(0)

sys.stderr.write(f"unexpected fake glab call: {args}\n")
sys.exit(1)
"#;

fn polluted_parent_env() -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    for (k, v) in [
        ("GH_TOKEN", "ambient_gh_leak"),
        ("GITHUB_TOKEN", "ambient_github_leak"),
        ("GH_ENTERPRISE_TOKEN", "ambient_ghe_leak"),
        ("GITHUB_ENTERPRISE_TOKEN", "ambient_ghee_leak"),
        ("GH_HOST", "evil.example"),
        ("GH_REPO", "evil/repo"),
        ("GITLAB_TOKEN", "ambient_gl_leak"),
        ("OAUTH_TOKEN", "ambient_oauth_leak"),
        ("GITLAB_HOST", "evil.gitlab.example"),
    ] {
        env.push((k.into(), v.into()));
    }
    env
}

/// Shared conformance suite every `HostingProvider` implementation must satisfy (standards §1.3).
fn provider_conformance<P: HostingProvider>(provider: &P, target_owner: &str, target_repo: &str) {
    let accounts = provider.list_accounts(&NEVER).unwrap();
    assert!(accounts.len() >= 2, "expected multiple accounts/hosts");
    assert!(accounts.iter().all(|a| a.id.provider == provider.kind()));
    assert!(accounts.iter().all(|a| a.state == AccountState::Ready));

    let first = &accounts[0].id;
    let page1 = provider
        .list_repos(
            first,
            &RepoFilter::default(),
            PageRequest::new(1, 10),
            &NEVER,
        )
        .unwrap();
    assert_eq!(page1.page, 1);
    assert!(page1.has_next);
    assert!(!page1.has_prev);
    assert_ne!(page1.items.len(), 0);
    assert!(page1.rate_limit.is_some());

    let page2 = provider
        .list_repos(
            first,
            &RepoFilter::default(),
            PageRequest::new(2, 10),
            &NEVER,
        )
        .unwrap();
    assert_eq!(page2.page, 2);
    assert!(!page2.has_next);
    assert!(page2.has_prev);

    let created_repo = provider
        .create_repo(
            first,
            &CreateRepo {
                name: "new-repo".into(),
                description: "desc".into(),
                visibility: Visibility::Private,
                owner: None,
            },
            &NEVER,
        )
        .unwrap();
    assert_eq!(created_repo.name, "new-repo");

    // Cross-host deletion target must fail closed without touching the provider.
    let wrong_host_target = DeleteRepoTarget {
        host: HostName::parse("other.invalid").unwrap(),
        owner_path: target_owner.into(),
        repo_name: target_repo.into(),
    };
    assert!(matches!(
        provider.delete_repo(first, &wrong_host_target, &NEVER),
        Err(HostingError::InvalidInput { .. })
    ));

    provider
        .delete_repo(
            first,
            &DeleteRepoTarget {
                host: first.host.clone(),
                owner_path: target_owner.into(),
                repo_name: target_repo.into(),
            },
            &NEVER,
        )
        .unwrap();

    let target = RemoteTarget {
        remote_name: "origin".into(),
        provider: provider.kind(),
        host: first.host.clone(),
        owner_path: target_owner.into(),
        repo_name: target_repo.into(),
    };

    let issues = provider
        .list_issues(
            first,
            &target,
            &IssueFilter::default(),
            PageRequest::default(),
            &NEVER,
        )
        .unwrap();
    assert_eq!(issues.items.len(), 1);

    let created_issue = provider
        .create_issue(
            first,
            &target,
            &CreateIssue {
                title: "New bug".into(),
                body: "Steps".into(),
            },
            &NEVER,
        )
        .unwrap();
    assert_eq!(created_issue.title, "New bug");

    let prs = provider
        .list_pull_requests(
            first,
            &target,
            &PrFilter::default(),
            PageRequest::default(),
            &NEVER,
        )
        .unwrap();
    assert_eq!(prs.items.len(), 1);
    assert!(prs.items[0].draft);

    let created_pr = provider
        .create_pull_request(
            first,
            &target,
            &CreatePr {
                title: "Add feature".into(),
                body: "Body".into(),
                head_branch: "feat/x".into(),
                base_branch: "main".into(),
                draft: true,
            },
            &NEVER,
        )
        .unwrap();
    assert!(created_pr.draft);

    let caps = provider.capabilities();
    let notifs = provider.list_notifications(
        first,
        &NotificationFilter::default(),
        PageRequest::default(),
        &NEVER,
    );
    if caps.notifications {
        let page = notifs.unwrap();
        assert_eq!(page.items.len(), 1);
        provider
            .mark_notification_read(first, &page.items[0].id, &NEVER)
            .unwrap();
    } else {
        assert!(matches!(notifs, Err(HostingError::Unsupported)));
        assert!(matches!(
            provider.mark_notification_read(first, "1", &NEVER),
            Err(HostingError::Unsupported)
        ));
    }
}

#[test]
fn github_conformance_and_dual_host_dual_account_isolation() {
    let dir = TempDir::new().unwrap();
    let script = write_executable(dir.path(), "gh", FAKE_GH);
    let log = dir.path().join("gh.jsonl");

    let cfg = CliConfig::for_program(&script)
        .with_env(polluted_parent_env())
        .with_extra_env("FAKE_LOG", &log);
    let gh = GitHubCli::with_config(cfg);

    provider_conformance(&gh, "alice", "demo");

    // Switch between alice and bob on github.com AND carol on ghe.example without ever calling `auth switch`.
    let bob = AccountId {
        provider: ProviderKind::GitHub,
        host: HostName::parse("github.com").unwrap(),
        login: "bob".into(),
    };
    let carol = AccountId {
        provider: ProviderKind::GitHub,
        host: HostName::parse("ghe.example").unwrap(),
        login: "carol".into(),
    };

    let bob_repos = gh
        .list_repos(&bob, &RepoFilter::default(), PageRequest::default(), &NEVER)
        .unwrap();
    assert_eq!(bob_repos.items[0].owner_path, "bob");

    let carol_repos = gh
        .list_repos(
            &carol,
            &RepoFilter::default(),
            PageRequest::default(),
            &NEVER,
        )
        .unwrap();
    assert_eq!(carol_repos.items[0].owner_path, "carol");

    let entries = read_jsonl_log(&log);
    assert_ne!(entries.len(), 0);
    for entry in &entries {
        let argv: Vec<&str> = entry["argv"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_ne!(argv.get(0..2), Some(["auth", "switch"].as_slice()));
        // Ambient parent tokens must never appear in any invocation.
        for key in [
            "GH_TOKEN",
            "GITHUB_TOKEN",
            "GH_ENTERPRISE_TOKEN",
            "GITHUB_ENTERPRISE_TOKEN",
        ] {
            if let Some(val) = entry[key].as_str() {
                assert!(!val.starts_with("ambient_"), "leaked ambient {key}={val}");
            }
        }
        assert!(entry["GH_HOST"].is_null());
        assert!(entry["GH_REPO"].is_null());
        assert_eq!(entry["GH_NO_UPDATE_NOTIFIER"].as_str(), Some("1"));
        assert_eq!(entry["GH_PROMPT_DISABLED"].as_str(), Some("1"));
    }
}

#[test]
fn gitlab_conformance_and_dual_host_isolation() {
    let dir = TempDir::new().unwrap();
    let script = write_executable(dir.path(), "glab", FAKE_GLAB);
    let log = dir.path().join("glab.jsonl");

    let cfg = CliConfig::for_program(&script)
        .with_env(polluted_parent_env())
        .with_extra_env("FAKE_LOG", &log);
    let glab = GitLabCli::with_config(cfg);

    // Unconfigured `token_source: "none"` host must be filtered out.
    let accounts = glab.list_accounts(&NEVER).unwrap();
    assert_eq!(accounts.len(), 2);

    provider_conformance(&glab, "dana", "demo");

    // Second host (`gitlab.corp.example`) must receive only its own token and isolated config dir.
    let erin = AccountId {
        provider: ProviderKind::GitLab,
        host: HostName::parse("gitlab.corp.example").unwrap(),
        login: "erin".into(),
    };
    let erin_repos = glab
        .list_repos(
            &erin,
            &RepoFilter::default(),
            PageRequest::default(),
            &NEVER,
        )
        .unwrap();
    assert_eq!(erin_repos.items[0].owner_path, "erin/sub");

    // Wrong login for a configured host must fail closed before calling `glab api`.
    let wrong_user = AccountId {
        provider: ProviderKind::GitLab,
        host: HostName::parse("gitlab.corp.example").unwrap(),
        login: "impostor".into(),
    };
    let before = read_jsonl_log(&log).len();
    assert!(matches!(
        glab.list_repos(
            &wrong_user,
            &RepoFilter::default(),
            PageRequest::default(),
            &NEVER
        ),
        Err(HostingError::AuthRequired { .. })
    ));
    let after = read_jsonl_log(&log);
    for entry in &after[before..] {
        let argv: Vec<&str> = entry["argv"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_ne!(
            argv.first().copied(),
            Some("api"),
            "must not call glab api for wrong user"
        );
    }
}

#[test]
fn failure_modes_auth_rate_limit_timeout_cancel_oversize_missing_and_redaction() {
    let dir = TempDir::new().unwrap();
    let script = write_executable(dir.path(), "gh", FAKE_GH);
    let log = dir.path().join("fail.jsonl");

    let alice = AccountId {
        provider: ProviderKind::GitHub,
        host: HostName::parse("github.com").unwrap(),
        login: "alice".into(),
    };

    // Missing CLI binary -> CliUnavailable
    let missing = GitHubCli::with_config(CliConfig::for_program(dir.path().join("no-such-gh")));
    assert!(matches!(
        missing.list_accounts(&NEVER),
        Err(HostingError::CliUnavailable {
            provider: ProviderKind::GitHub
        })
    ));

    // Token lookup failure fails closed without invoking `gh api`.
    let tok_fail_log = dir.path().join("tok_fail.jsonl");
    let tok_fail = GitHubCli::with_config(
        CliConfig::for_program(&script)
            .with_extra_env("FAKE_LOG", &tok_fail_log)
            .with_extra_env("FAKE_MODE", "token_fail"),
    );
    assert!(matches!(
        tok_fail.list_repos(
            &alice,
            &RepoFilter::default(),
            PageRequest::default(),
            &NEVER
        ),
        Err(HostingError::AuthRequired { .. })
    ));
    let entries = read_jsonl_log(&tok_fail_log);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["argv"][0], "auth");

    // HTTP 401 -> AuthRequired
    let unauth = GitHubCli::with_config(
        CliConfig::for_program(&script)
            .with_extra_env("FAKE_LOG", &log)
            .with_extra_env("FAKE_MODE", "unauthorized"),
    );
    assert!(matches!(
        unauth.list_repos(
            &alice,
            &RepoFilter::default(),
            PageRequest::default(),
            &NEVER
        ),
        Err(HostingError::AuthRequired { .. })
    ));

    // HTTP 429 -> RateLimited with retry_after_secs
    let r429 = GitHubCli::with_config(
        CliConfig::for_program(&script)
            .with_extra_env("FAKE_LOG", &log)
            .with_extra_env("FAKE_MODE", "rate_429"),
    );
    match r429.list_repos(
        &alice,
        &RepoFilter::default(),
        PageRequest::default(),
        &NEVER,
    ) {
        Err(HostingError::RateLimited(rl)) => {
            assert_eq!(rl.remaining, Some(0));
            assert_eq!(rl.retry_after_secs, Some(45));
            assert!(rl.reset_at.is_some());
        }
        other => panic!("expected RateLimited, got {other:?}"),
    }

    // HTTP 403 with X-RateLimit-Remaining: 0 -> RateLimited
    let r403 = GitHubCli::with_config(
        CliConfig::for_program(&script)
            .with_extra_env("FAKE_LOG", &log)
            .with_extra_env("FAKE_MODE", "rate_403"),
    );
    assert!(matches!(
        r403.list_repos(
            &alice,
            &RepoFilter::default(),
            PageRequest::default(),
            &NEVER
        ),
        Err(HostingError::RateLimited(_))
    ));

    // Offline DNS failure -> Offline
    let offline = GitHubCli::with_config(
        CliConfig::for_program(&script)
            .with_extra_env("FAKE_LOG", &log)
            .with_extra_env("FAKE_MODE", "offline"),
    );
    assert!(matches!(
        offline.list_repos(
            &alice,
            &RepoFilter::default(),
            PageRequest::default(),
            &NEVER
        ),
        Err(HostingError::Offline { .. })
    ));

    // Oversized stdout -> OutputLimit
    let oversize = GitHubCli::with_config(
        CliConfig::for_program(&script)
            .with_extra_env("FAKE_LOG", &log)
            .with_extra_env("FAKE_MODE", "oversize")
            .with_max_stdout(4096),
    );
    assert!(matches!(
        oversize.list_repos(
            &alice,
            &RepoFilter::default(),
            PageRequest::default(),
            &NEVER
        ),
        Err(HostingError::OutputLimit)
    ));

    // Hung CLI -> Timeout (killed & reaped promptly)
    let hung = GitHubCli::with_config(
        CliConfig::for_program(&script)
            .with_extra_env("FAKE_LOG", &log)
            .with_extra_env("FAKE_MODE", "hang")
            .with_timeout(Duration::from_millis(150)),
    );
    assert!(matches!(
        hung.list_accounts(&NEVER),
        Err(HostingError::Timeout)
    ));

    // Mid-flight cancel -> Cancelled
    let flag = Arc::new(AtomicBool::new(false));
    let flag_clone = Arc::clone(&flag);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        flag_clone.store(true, Ordering::Relaxed);
    });
    let cancel_cli = GitHubCli::with_config(
        CliConfig::for_program(&script)
            .with_extra_env("FAKE_LOG", &log)
            .with_extra_env("FAKE_MODE", "hang")
            .with_timeout(Duration::from_secs(5)),
    );
    assert!(matches!(
        cancel_cli.list_accounts(&|| flag.load(Ordering::Relaxed)),
        Err(HostingError::Cancelled)
    ));

    // Secret in stderr must never leak into returned HostingError string (either auth or api stage).
    for leak_mode in ["leak_stderr", "api_leak_stderr"] {
        let leak = GitHubCli::with_config(
            CliConfig::for_program(&script)
                .with_extra_env("FAKE_LOG", &log)
                .with_extra_env("FAKE_MODE", leak_mode),
        );
        let err = leak
            .list_repos(
                &alice,
                &RepoFilter::default(),
                PageRequest::default(),
                &NEVER,
            )
            .unwrap_err();
        assert!(
            !err.to_string().contains("gho_alice_tok"),
            "token leaked into error ({leak_mode}): {err}"
        );
    }
}
