# Git Tabs: GitHub and GitLab Hosting Design

**Issue:** [#750](https://github.com/ben-page/witty/issues/750)  
**Date:** 2026-12-20  
**Status:** Draft for owner review

## 1. Goal and scope

Extend Witty's Git tabs with hosting workflows for **GitHub** and **GitLab**, including configurable self-hosted instances, by wrapping the installed `gh` and `glab` CLIs behind a provider-agnostic port. Local Git workflows remain fully available offline and never block on hosting providers.

### In scope (#750)

- **Separate provider adapters** for GitHub (`gh`) and GitLab (`glab`) behind a shared `HostingProvider` port, with configurable hostnames (cloud and self-hosted).
- **Account & host selection** scoped to `(provider, host, account)`:
  - Discover configured hosts and accounts from `gh` and `glab`.
  - Switch between multiple accounts on a GitHub host without mutating `gh`'s global active account, and switch across multiple hosts on both GitHub and GitLab.
  - Launch `gh auth login --hostname <host>` or `glab auth login --hostname <host>` in a new Witty terminal tab to sign in or re-authenticate.
  - Handle pagination, rate limits, expired sessions, revoked access, missing CLIs and offline errors cleanly.
- **Hosted repositories** (from the Git picker and from open Git tabs):
  - Paginated discovery and search for the chosen `(host, account)`.
  - **Clone** into Witty's existing checked destination review flow.
  - **Create** repositories where supported (name, visibility, optional description, optional owner/org or namespace).
  - **Delete** repositories where supported, gated behind a server-issued destructive review and explicit typed confirmation naming `<host>/<owner>/<repo>`. Removing a local Git remote never deletes the hosted repository.
- **Issues and pull/merge requests** (in open Git tabs matched to a remote):
  - Paginated list and filters (state, search text, mine).
  - Detail summary view and **Create** flow for issues and pull/merge requests.
  - **Open in browser** using validated web URLs pinned to the configured host.
  - **Check out for review** supporting both **Check out branch** (in the current worktree) and **Check out in new worktree** (creating a linked review checkout), routed through Witty's existing reviewed `witty-git` write path.
- **GitHub notifications**:
  - Paginated list (unread / all, participating), open target in browser, mark thread as read, and an unread count badge on the `Hosting` navigation row when loaded.
- **Provider documentation**: document capabilities, CLI requirements and limitations in `docs/user/workspaces.md` and `docs/engineering/git-tabs.md`.

### Deferred (tracked)

- **Bitbucket hosting provider** — deferred to [#753](https://github.com/ben-page/witty/issues/753) (no official CLI; distinct Bitbucket Cloud REST 2.0 and Bitbucket Data Center REST 1.0 APIs). The `HostingProvider` trait and UI capability flags are designed so Bitbucket plugs in as a new adapter without modifying `witty-server` or `witty-ui` routing.
- **Multiple `glab` accounts on the same GitLab host** — deferred to [#754](https://github.com/ben-page/witty/issues/754) (`glab`'s default configuration stores one account per hostname; supporting multiple accounts on one GitLab host requires isolated `GLAB_CONFIG_DIR` profiles).

### Out of scope

- **Standalone repository manager** (favorites, grouping, cross-repository search, statistics, dashboard) — permanently excluded by owner decision (`docs/superpowers/specs/2026-12-04-agent-terminal-design.md`).
- **In-app code review & merge controls** (inline PR comments, approvals, merge/close actions, issue editing/closing, CI job logs, GitLab Todos) — users open the item in the browser for these workflows.
- **Background notification polling or desktop tray alerts** — hosting API calls run only on explicit user navigation or refresh, keeping local tabs quiet and offline-safe.

---

## 2. Architecture and crate boundaries

Following [docs/engineering/standards.md](../../engineering/standards.md) (§1.1–§1.4):

```text
apps/server ──► witty-server, witty-git, witty-hosting, witty-persist, witty-core, ...
witty-server ──► witty-protocol, witty-platform, witty-core (depends on HostingProvider trait only)
witty-hosting ──► witty-platform, witty-core (+ serde, serde_json, thiserror, tracing)
witty-persist ──► witty-platform, witty-core
witty-core::hosting  (pure domain types & ports; no I/O, threads, OS, GUI, or serde)
```

### Why a dedicated `witty-hosting` crate

- `witty-git` has no `serde` dependency and owns local Git CLI trust and repository operations ([ADR 0063](../../adr/0063-git-tabs-and-interactive-repository-reads.md)).
- `witty-hosting` mirrors `witty-agents` (which parses external tool JSON formats behind a `witty-core` port trait) and keeps hosting subprocess supervision, CLI JSON parsing, and host/account isolation separate from local Git execution.
- No new HTTP, TLS, or OS keyring crates are added to `Cargo.toml`.

### Core domain model and ports (`witty-core::hosting`)

Pure types (no serde, no I/O):
- Identity & scoping: `ProviderKind` (`GitHub`, `GitLab`), `HostName` (validated canonical lowercase host with optional `:port`, rejecting whitespace, control chars, slashes, userinfo, and leading `-`), `AccountId` (`provider`, `host`, `login`), `Account`, `AccountState` (`Ready`, `Expired`, `Revoked`, `MissingCli`, `Error(String)`), `Capabilities` (`create_repo`, `delete_repo`, `issues`, `pull_requests`, `notifications`, `multi_account_per_host`).
- Remote matching: `RemoteTarget` (`remote_name`, `provider`, `host`, `owner_path`, `repo_name`), parsed from validated Git remote URLs (HTTPS and SSH, including GitLab nested subgroups `group/subgroup/repo`; rejecting embedded credentials, queries, or fragments).
- Resources & queries: `PageRequest` (`page: u32`, `per_page: u8` capped at 30), `Page<T>` (`items`, `page`, `has_next`, `has_prev`, `rate_limit: Option<RateLimit>`), `RateLimit` (`remaining`, `reset_at: Option<UnixSeconds>`, `retry_after_secs: Option<u64>`).
- Repositories: `HostedRepo`, `RepoFilter`, `Visibility` (`Private`, `Public`, `Internal`), `CreateRepo`, `DeleteRepoTarget`.
- Issues & PRs/MRs: `ItemState` (`Open`, `Closed`, `Merged`, `All`), `Issue`, `IssueFilter`, `CreateIssue`, `PullRequest`, `PrFilter`, `CreatePr`.
- Notifications: `Notification`, `NotificationFilter` (`unread_only`, `participating`).
- Errors: `HostingError` (`CliUnavailable`, `AuthRequired`, `ForbiddenScope`, `RateLimited(RateLimit)`, `NotFound`, `Offline`, `Timeout`, `Cancelled`, `OutputLimit`, `InvalidInput`, `Provider(String)`).

Ports in `witty-core::hosting`:
- `HostingProvider: Send + Sync`:
  - `kind(&self) -> ProviderKind`
  - `capabilities(&self) -> Capabilities`
  - `list_accounts(&self, cancelled: &dyn Fn() -> bool) -> Result<Vec<Account>, HostingError>`
  - `list_repos(&self, account: &AccountId, filter: &RepoFilter, page: PageRequest, cancelled: &dyn Fn() -> bool) -> Result<Page<HostedRepo>, HostingError>`
  - `create_repo(&self, account: &AccountId, req: &CreateRepo, cancelled: &dyn Fn() -> bool) -> Result<HostedRepo, HostingError>`
  - `delete_repo(&self, account: &AccountId, target: &DeleteRepoTarget, cancelled: &dyn Fn() -> bool) -> Result<(), HostingError>`
  - `list_issues(...) -> Result<Page<Issue>, HostingError>`
  - `create_issue(...) -> Result<Issue, HostingError>`
  - `list_pull_requests(...) -> Result<Page<PullRequest>, HostingError>`
  - `create_pull_request(...) -> Result<PullRequest, HostingError>`
  - `list_notifications(...) -> Result<Page<Notification>, HostingError>` (returns `Unsupported` when `!capabilities.notifications`)
  - `mark_notification_read(...) -> Result<(), HostingError>`
- `HostingPrefsStore: Send + Sync`: persists non-secret user selections in versioned `hosting-prefs.json` (preferred account per `(provider, host)`, and optional preferred `(remote_name, AccountId)` per repository common directory). Never stores tokens or grants repository trust.

---

## 3. CLI adapters, credential isolation and supervision

### Supervised CLI execution (`witty-hosting`)

Every CLI invocation uses a supervised runner modeled on `witty-git/src/runner.rs`:
- Fixed executable path (configurable in tests for simulated providers; resolved from `PATH` in production) and explicit argument vectors (no shell).
- Isolated process group, bounded stdout and stderr pipes (e.g. 2 MiB stdout cap for JSON API pages, 64 KiB stderr cap), 20-second deadline per API request, 40 ms cancellation poll, signal-group kill and reap on cancel/timeout/shutdown.
- Neutral empty working directory so neither `gh` nor `glab` ever infers a host or repository from a checkout's `.git/config`.
- Request bodies (`POST`/`PATCH`) passed on stdin (`--input -`), never in command arguments.
- Interactive prompts, ANSI colors, spinners, telemetry, and update checks unconditionally disabled:
  - `gh`: `GH_NO_UPDATE_NOTIFIER=1`, `GH_NO_EXTENSION_UPDATE_NOTIFIER=1`, `GH_PROMPT_DISABLED=1`, `GH_SPINNER_DISABLED=1`, `GH_TELEMETRY=0`, `NO_COLOR=1`, `CLICOLOR=0`.
  - `glab`: `GLAB_CHECK_UPDATE=false`, `GLAB_SEND_TELEMETRY=false`, `NO_COLOR=1`, `GIT_TERMINAL_PROMPT=0`.

### Strict `(host, account)` credential scoping

Witty **never stores hosting tokens on disk**, never logs tokens or `Authorization` headers, and never transmits tokens over the Witty wire protocol.

1. **GitHub (`GitHubCli` wrapping `gh`)**:
   - **Discovery:** `gh auth status --json hosts` with ambient `GH_TOKEN`, `GITHUB_TOKEN`, `GH_ENTERPRISE_TOKEN`, `GITHUB_ENTERPRISE_TOKEN`, `GH_HOST`, `GH_REPO` stripped. Returns all authenticated hosts and all accounts per host, including active/invalid state.
   - **Per-request token scoping:** Before each API call for `(host, login)`:
     1. Run `gh auth token --hostname <host> --user <login>` (ambient token vars stripped). This returns only that account's token (refreshing OAuth tokens automatically) without calling `gh auth switch` or mutating `~/.config/gh/hosts.yml`.
     2. If `gh auth token` fails or returns empty, fail closed immediately with `HostingError::AuthRequired` — never invoke `gh api` and never fall back to another user or host.
     3. Invoke `gh api --hostname <host> -i -X <METHOD> <endpoint>` with an empty temporary `GH_CONFIG_DIR` (so `gh api` cannot read any other host's credentials from `hosts.yml`), passing the token **only** in `GH_TOKEN` when `<host>` is `github.com`, `*.ghe.com`, or `github.localhost`, or **only** in `GH_ENTERPRISE_TOKEN` for all other hosts (stripping the other variable).
     4. Note: verify during implementation pre-flight whether `gh api` with an empty `GH_CONFIG_DIR` requires a minimal non-secret protocol setting for self-hosted/HTTP test hosts, ensuring no credentials from other hosts are ever present.
2. **GitLab (`GitLabCli` wrapping `glab`)**:
   - **Discovery:** `glab auth status --all --output json` with ambient `GITLAB_TOKEN`, `OAUTH_TOKEN`, `GITLAB_HOST`, `GITLAB_URI`, `GITLAB_URL` stripped. Reports one account per configured GitLab host (multi-account on the same host is deferred to #754).
   - **Per-request host scoping:** Confirm during pre-flight how `glab` resolves credentials for `--hostname <host>` and whether extracting the single host's token into an isolated empty `GLAB_CONFIG_DIR` + `GITLAB_TOKEN` + `--hostname <host>` works cleanly across `glab` auth modes (PAT and OAuth). Either way, ambient `GITLAB_*`/`OAUTH_TOKEN` vars are stripped, the requested `(host, login)` must match the discovered account for `host`, and any mismatch or auth failure fails closed with `HostingError::AuthRequired`.
3. **Connecting or re-authenticating an account:**
   - Witty validates the hostname (`HostName`) and opens a new terminal tab in the active workspace via `ClientMsg::Launch` with an explicit argv `["gh", "auth", "login", "--hostname", host]` or `["glab", "auth", "login", "--hostname", host]`. The user completes login directly in the CLI, then clicks **Refresh accounts**.

### HTTP header parsing (`-i`)

Both `gh api -i` and `glab api -i` print HTTP status lines and response headers ahead of the JSON body:
- Parse the final HTTP status block (skipping any `100 Continue` or proxy `200 Connection established` headers) and split headers from JSON body at the `\r\n\r\n` (or `\n\n`) boundary.
- **Pagination:** Parse RFC 8288 `Link` headers (`rel="next"`, `rel="prev"`) and GitLab `X-Next-Page` / `X-Prev-Page` headers. Never use `--paginate` (which fetches unbounded pages).
- **Rate limits:** Parse `X-RateLimit-Remaining`, `X-RateLimit-Reset` (GitHub), `RateLimit-Remaining`, `RateLimit-Reset` (GitLab), and `Retry-After`. Map HTTP `429` or `403` with `remaining == 0` / secondary rate-limit responses to `HostingError::RateLimited`.
- **Auth / scope / offline errors:** Map HTTP `401` to `AuthRequired` (expired or revoked), `403` with missing scope indicators to `ForbiddenScope`, `404` to `NotFound`, and connection/DNS/TLS errors to `Offline` or `Provider`.
- **Web URL validation:** Every URL returned for **Open in browser** (repo, issue, PR/MR, notification) must pass `witty_platform::check_web_url` and match the configured host's hostname before being handed to `Desktop::open_url`. For GitHub notifications, translate API subject URLs (`/repos/{o}/{r}/pulls/{n}` → `/{o}/{r}/pull/{n}`, `/issues/{n}` → `/{o}/{r}/issues/{n}`, `/commits/{sha}` → `/{o}/{r}/commit/{sha}`, `/releases/{id}` → `/{o}/{r}/releases`, fallback to repo URL) and validate the resulting URL against `<host>`.

---

## 4. Server orchestration, protocol and safety contracts

### Dedicated hosting worker pool (`witty-server`)

- Hosting requests run on their own bounded worker pool (2 workers, 8 total slots across queued and active requests, max 1 pending read per window), completely separate from the 2 local Git read workers and 8 local Git write slots ([ADR 0063](../../adr/0063-git-tabs-and-interactive-repository-reads.md)).
- The router never blocks on a hosting CLI. Switching away from a tab, closing a tab, or disconnecting cancels that window's pending hosting request.
- Shutdown / upgrade cancels pending hosting jobs with the same bounded 500 ms drain window used by Git read workers.

### Wire protocol (`witty-protocol`)

- Bump `PROTO_VERSION` by 1 at implementation time and keep `SUPPORTED_PROTOS` at `[PROTO_VERSION]` per [ADR 0029](../../adr/0029-protocol-versions-from-1-0.md).
- New private window-scoped messages (never broadcast in `WorkspaceView`, saved layouts, or Overview):
  - `ClientMsg::Hosting { workspace, tab, request, query }` for reads/mutations (discover accounts, select account, list repos/issues/PRs/notifications, create issue/PR/repo, mark notification read, prepare/confirm/cancel repo deletion).
  - `ServerMsg::HostingResult { workspace, tab, request, answer }` returning capped wire views (`WireVec`, `WireText`, `WireName`, etc., validated in `crates/witty-protocol/src/caps/`).
- No `GitPageView` layout change is needed: `Hosting` is a window-local view mode (like `Terminals`) so restoring a saved layout never triggers network/CLI calls on startup.

### Remote matching and repository actions

- **Repo-bound matching:** For an open, approved Git tab, the server resolves remote URLs from the active approved repository (reusing `witty-git`'s URL validation/redaction) and maps each remote to `(remote_name, provider, host, owner_path, repo_name)`. The client never supplies arbitrary repository paths for repo-bound issue/PR queries.
- **Clone:** Selecting **Clone** on a hosted repository feeds the chosen HTTPS or SSH clone URL (validated by `witty_core::git::remote::valid_url`) into the existing checked `remote::Request::New` clone flow in `witty-git`.
- **Create repository:** Two-step review showing provider, host, account, owner/namespace, repo name, and visibility before submitting `POST`. After creation, offers **Clone…** (from the picker) or **Add as remote…** (in an open repo via existing `remote::Request::Add`).
- **Delete repository (hard confirmation guard):**
  1. Only offered when `capabilities.delete_repo` is true and the repository was listed by the server for that `(provider, host, account)` in the current window session.
  2. Client requests `PrepareDeleteRepo { account, repo_handle }`. Server creates a one-use, 5-minute `delete_token` pinned to `(window, tab, account, host, owner, repo)` and returns a review naming the exact `<host>/<owner>/<repo>`.
  3. Client displays a destructive modal requiring the user to type the exact `<host>/<owner>/<repo>` string before enabling **Delete hosted repository**.
  4. Client sends `ConfirmDeleteRepo { delete_token, typed_confirmation }`. The server re-checks ownership, expiry, and exact string equality (`typed_confirmation == "<host>/<owner>/<repo>"`) before invoking the provider's `delete_repo`. Cancelling or closing drops the token without contacting the host.
  5. Local **Remotes → Remove** preview text in `witty-git` explicitly notes that removing a local Git remote leaves the hosted repository intact.

### Pull / Merge request checkout (`witty-git` integration)

Both checkout modes reuse `witty-git`'s reviewed write coordinator (`actions`), serializing by common Git directory and honoring all existing dirty-tree, lock, branch-occupancy, and destination checks:
- The server resolves the PR/MR number and matched local remote name from the active hosting page + approved repository (never accepting arbitrary client refspecs).
- Remote ref: `refs/pull/<n>/head` (GitHub) or `refs/merge-requests/<iid>/head` (GitLab).
- **Check out branch:** Reviews fetching `<remote> <remote_ref>` into a validated local branch (default `pr/<n>` or `mr/<n>`, editable before confirm) and checking it out in the current worktree. Refuses if uncommitted changes block checkout or if the branch is checked out in another worktree.
- **Check out in new worktree:** Reviews fetching `<remote> <remote_ref>` into a validated local branch and creating a linked worktree at a user-entered new absolute path (reusing `crates/witty-git/src/manage/trees.rs` destination validation). On success, offers **Open in Next Tab** and **New Terminal Here**.

---

## 5. UI design

### 4th top-level sidebar destination (`Hosting`)

Update the sidebar in `crates/witty-ui/src/app/git/panel/navigation.rs` (and the layout rule in `docs/engineering/git-tabs.md`) so the four right-pane page switches sit together above the divider:

```text
┌───────────────────┬─────────────────────────────────────────────────────────┐
│ Working Copy    3 │ harbor-api                 Fetch   Pull   Push  ↻  ⋯    │
│ History           │ feature/api · origin/feature/api · 1 ahead · 0 behind   │
│ Terminals       2 │─────────────────────────────────────────────────────────│
│ Hosting         2 │ origin · github.com · ben-page ▾   [Accounts] [Create…] │
│ ───────────────── │ [Pull Requests]  [Issues]  [Notifications (2)]          │
│ Filter repository │ [ Open ▾ ] [ Filter…                ] [Mine]  [Refresh] │
│ ▾ Worktrees       │ ─────────────────────────────────────────────────────── │
│ ▾ Branches        │ #750  Connect GitHub and GitLab…  ben-page · open · 2m  │
│ ▾ Remotes         │ #748  Fix worktree switch…        alex     · draft · 1h │
│ ▾ Tags            │ ─────────────────────────────────────────────────────── │
│ ▾ Stashes         │ #750 · feature/hosting → main   [Check out ▾] [Open ↗]  │
│ ▾ Submodules      │ Author, labels, draft/merge state, body preview…        │
│                   │                                   [Prev] Page 1 [Next]  │
└───────────────────┴─────────────────────────────────────────────────────────┘
```

- **Row styling:** 40 pt `row::page` row matching `Working Copy`, `History`, and `Terminals`; optional unread badge for GitHub notifications (only populated once loaded; never polls in the background).
- **Narrow windows (`< 875 pt`):** `Hosting` moves into the `More` popup alongside the other three destinations. Below `COMPACT` (`595 pt`), list and detail stack or toggle cleanly using the same narrow-pane convention as Working Copy/History.
- **Sub-tabs:** `Pull Requests` (or `Merge Requests` on GitLab), `Issues`, and `Notifications` (shown on GitHub; omitted on GitLab).
- **Empty / error / offline states:**
  - Missing CLI → actionable message explaining how to install `gh` / `glab` and sign in.
  - No matching remote → shows connected accounts and offers **Create hosted repository…** or **Manage remotes**.
  - Expired/revoked session (`401`) → inline warning with **Sign in in terminal…** and **Refresh accounts**; local Git views remain unaffected.
  - Rate limited (`429`/`403`) → inline banner showing reset time / wait duration without auto-retrying in a loop.

### Git picker (`Hosted Repositories`)

Add a **Hosted Repositories** section to `crates/witty-ui/src/app/git/panel/picker.rs` alongside *Init* and *Clone*:
- Choose `(provider, host, account)` or click **Sign in in terminal…** (entering a hostname, e.g. `github.com`, `gitlab.com`, or a self-hosted host).
- Paginated search/list of accessible repositories (`owner/repo`, visibility badge, description, updated time).
- Per-repository actions: **Clone** (switches to existing Clone destination form pre-filled with HTTPS or SSH URL), **Open in browser**, and **Delete repository…** (typed `<host>/<owner>/<repo>` modal).
- Header action: **Create repository…**.

### Chrome and accessibility

- Follow product spec §7.10 (4 pt spacing grid, 8–12 pt padding, 14/13/12 pt typography, monospace only for IDs/branch names/URLs/host confirmation input) and [ADR 0058](../../adr/0058-the-chromes-colours-are-perceptual-roles.md) chrome colour roles across light and dark themes.
- Keep all status indicators (open/closed/merged/draft/unread/rate-limited) labeled with text, never color alone.

---

## 6. Provider capability matrix (to document in user guides)

| Capability | GitHub (`gh`) | GitLab (`glab`) |
| --- | --- | --- |
| Configurable self-hosted hosts | Yes (`gh auth login --hostname …`) | Yes (`glab auth login --hostname …`) |
| Multiple accounts on the same host | Yes (`gh auth token --user …`) | One per host (multi-account tracked in #754) |
| Search & list repositories | Yes (paginated) | Yes (paginated) |
| Clone repository (HTTPS / SSH) | Yes | Yes |
| Create repository | Yes (user or org) | Yes (user or namespace/group) |
| Delete repository (typed `host/owner/repo`) | Yes (requires `delete_repo` scope) | Yes (requires maintainer/owner permission) |
| List, filter & create issues | Yes | Yes |
| List, filter & create PRs / MRs | Yes (Pull Requests) | Yes (Merge Requests) |
| Open item in browser | Yes | Yes |
| Check out PR / MR (branch or new worktree) | Yes (`refs/pull/<n>/head`) | Yes (`refs/merge-requests/<n>/head`) |
| Notifications (list, open, mark read) | Yes (requires `notifications` scope) | Not supported (GitLab Todos out of scope) |
| Offline local Git work | Always available | Always available |

Bitbucket support is tracked in [#753](https://github.com/ben-page/witty/issues/753).

---

## 7. Verification requirements

Verify end-to-end with simulated providers on **two hosts** (plus two accounts on one GitHub host):
1. **Account & host isolation:** Switch accounts across two hosts and between two accounts on the same host; assert recorded invocations show the exact host's token was passed and credentials never cross hosts or read ambient shell token env vars.
2. **Error, pagination & offline resilience:** Exercise multi-page navigation, rate-limit `429`/`403` reset display, expired/revoked `401` mid-session, hung/oversized CLI output, missing CLI binary, and offline state — asserting local Git operations continue working normally and terminal input is never delayed.
3. **Repository lifecycle & deletion guard:** Discover, clone (checked destination), create, and attempt to delete a hosted repo; assert wrong confirmation text or cancelling deletion sends zero `DELETE` requests and leaves the hosted repo intact, and removing a local Git remote sends zero hosting calls.
4. **Issues, PRs/MRs & notifications:** List, filter, create, open validated browser URLs, check out a PR/MR both as a branch (including dirty-tree refusal) and as a new linked worktree, and list/open/mark-read GitHub notifications.
