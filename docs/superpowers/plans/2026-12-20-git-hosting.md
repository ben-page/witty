# Git Tabs: GitHub and GitLab Hosting — Implementation Plan

**Spec:** [2026-12-20-git-hosting-design.md](../specs/2026-12-20-git-hosting-design.md)  
**Issue:** [#750](https://github.com/ben-page/witty/issues/750)  
**Deferred items:** [#753](https://github.com/ben-page/witty/issues/753) (Bitbucket), [#754](https://github.com/ben-page/witty/issues/754) (multiple `glab` accounts on the same GitLab host)

Read [core rules](../../rules/core.md), [engineering standards](../../engineering/standards.md), [Git tab guidelines](../../engineering/git-tabs.md), [ADR 0063](../../adr/0063-git-tabs-and-interactive-repository-reads.md), and [specs and plans](../../rules/process/specs-and-plans.md) before starting. Execute in a fresh sibling worktree (`scripts/new-worktree.sh git-hosting`) from local `main`. Keep a ledger of rulings (any deviation from the plan, why, and cost if wrong).

Each task is a complete compile unit that leaves the workspace building with TDD (show new tests failing before implementing) and `scripts/check.sh` green at checkpoints and before landing.

---

## Pre-flight scan (before Task 1)

Verify every mutable codebase and tool assumption against current `main` and the execution environment before writing code:

1. Check `git log -n 10 --oneline`, `crates/witty-protocol/src/lib.rs` (`PROTO_VERSION` and `tests/golden.rs`), `Cargo.toml` workspace members, and `docs/adr/` (note that the new ADR number is chosen at merge time, not ahead of time).
2. Inspect the installed `gh` and `glab` CLI behavior locally with isolated temp config directories (`GH_CONFIG_DIR` / `GLAB_CONFIG_DIR`, `GH_NO_UPDATE_NOTIFIER=1`, `GLAB_CHECK_UPDATE=false`, `GLAB_SEND_TELEMETRY=false`):
   - Confirm exact JSON schemas returned by `gh auth status --json hosts` and `glab auth status --all --output json`.
   - Confirm whether `gh api --hostname <host> -i` works with an empty temp `GH_CONFIG_DIR` + `GH_TOKEN` / `GH_ENTERPRISE_TOKEN` for both `github.com` and a custom host (and check whether any non-secret host protocol setting is needed for non-default ports or HTTP test endpoints).
   - Confirm how `glab api --hostname <host> -i` resolves auth and whether extracting a host's token from `glab auth status --hostname <host> --show-token --output json` into an isolated empty `GLAB_CONFIG_DIR` + `GITLAB_TOKEN` works across PAT and OAuth logins without leaking another host's config.
   - Record findings in the session's rulings ledger if any flag or schema differs from the spec.
3. Run a baseline check on affected crates (`cargo test -p witty-core -p witty-git -p witty-protocol -p witty-server -p witty-ui` or `scripts/check.sh`) to confirm a clean starting point.

---

## Task 1 — Core hosting domain model, ports, remote matching and preferences store

**Crates:** `crates/witty-core`, `crates/witty-persist`

### Requirements
- Add `witty_core::hosting` (pure Rust: zero I/O, threads, OS, GUI, or serde):
  - Validated `HostName` (canonical lowercase hostname with optional `:port`; rejects empty, leading `-`, whitespace, control chars, `/`, `?`, `#`, `@`, non-ASCII control sequences).
  - `ProviderKind` (`GitHub`, `GitLab`), `AccountId`, `Account`, `AccountState`, `Capabilities`, `RemoteTarget`, `PageRequest` (capped `per_page <= 30`), `Page<T>`, `RateLimit`, `HostedRepo`, `RepoFilter`, `Visibility`, `CreateRepo`, `DeleteRepoTarget`, `ItemState`, `Issue`, `IssueFilter`, `CreateIssue`, `PullRequest`, `PrFilter`, `CreatePr`, `Notification`, `NotificationFilter`, `HostingError`.
  - Pure remote URL matcher: maps validated Git remote URLs (HTTPS, `ssh://`, SCP-style `git@host:owner/repo.git`, GitLab nested groups `group/sub/repo`, optional `.git` suffix) to `(HostName, owner_path, repo_name)`; rejects URLs with embedded credentials, query strings, fragments, or path traversal (`..`).
  - Pure browser URL validator: checks scheme (`https://` or `http://`) and verifies the URL's host matches the expected `HostName`, plus pure GitHub notification subject API-to-web URL translation.
  - Pure deletion confirmation matcher: exact equality against `<host>/<owner>/<repo>` with no case-folding or whitespace trimming silently accepting a different target.
  - Port traits: `HostingProvider` and `HostingPrefsStore` (documenting blocking, ordering, error and thread-safety contracts per standards §1.3).
- Add `JsonHostingPrefs` in `crates/witty-persist/src/hosting_prefs.rs` implementing `HostingPrefsStore`:
  - Versioned JSON file (`hosting-prefs.json`) using `VersionedJsonFile` (version 1, refuses newer versions via `StoreError::Newer`).
  - Stores only preferred `(ProviderKind, HostName, login)` per host and optional per-repository `(remote_name, AccountId)` keyed by common directory `Location` + `created` stamp (same pattern as `git_settings.rs`). Stores zero secrets.

### Adversarial test cases
- **Existing starting points:** `crates/witty-persist/src/git_settings.rs` (`settings_survive_restart_with_exact_common_directory`) and `crates/witty-core/src/git/remote.rs` URL validation tests.
- Host validation rejects `-evil.example`, `github.com/foo`, `user:pass@github.com`, `github.com\nX-Header: 1`, empty strings, and trailing spaces.
- Remote URL matching handles SCP-style SSH (`git@github.com:org/repo.git`), `ssh://git@gitlab.example:2222/a/b/c.git`, HTTPS with and without `.git`, and rejects `https://token@github.com/a/b`, `https://github.com/a/../b`, and local filesystem paths.
- Browser URL check rejects a response pointing to `https://evil.example/a/b` or `file:///etc/passwd` when the expected host is `github.com`, and rejects `https://github.com.evil.example/...`.
- GitHub notification API URL translation handles `/repos/o/r/pulls/42`, `/repos/o/r/issues/7`, `/repos/o/r/commits/abc1234`, unknown subject types (safe fallback to repo URL), and rejects cross-host API URLs.
- `JsonHostingPrefs` survives round-trip restart and refuses a file with `version: 2`.

---

## Task 2 — `crates/witty-hosting`: supervised CLI runner, `GitHubCli`, `GitLabCli` and dual-host conformance suite

**Crates:** `crates/witty-hosting` (new workspace member in `Cargo.toml`), `docs/engineering/standards.md` (layer diagram + serde allowance for `witty-hosting`)

### Requirements
- Create `crates/witty-hosting` with `license.workspace = true`, `lints.workspace = true`, and dependencies strictly limited to `witty-core`, `witty-platform`, `serde`, `serde_json`, `thiserror`, `tracing` (dev-deps: `tempfile`). Zero HTTP, TLS, or keyring crates.
- Implement supervised CLI runner:
  - Isolated process group, explicit argv, neutral empty working directory, bounded stdout/stderr pipes, deadline, 40 ms cancellation poll, kill-and-reap on cancel/timeout.
  - Scrubs ambient hosting env vars (`GH_*`, `GITHUB_*`, `GITLAB_*`, `OAUTH_TOKEN`), disables update checks, telemetry, prompts, spinners and ANSI colors.
  - Passes JSON payloads over stdin (`--input -`), never in argv.
  - Parses `-i` HTTP status + headers (handling `100 Continue`, proxy `200`, CRLF and LF, `Link` pagination, `X-Next-Page`, `X-Prev-Page`, `X-RateLimit-*`, `RateLimit-*`, `Retry-After`, `401`, `403`, `429`, `404`).
- Implement `GitHubCli`:
  - `gh auth status --json hosts` discovery (multiple hosts, multiple accounts per host).
  - Per-request `gh auth token --hostname <host> --user <login>` (never calling `gh auth switch`), failing closed on error; invokes `gh api --hostname <host> -i` with empty temp `GH_CONFIG_DIR` and token routed strictly to `GH_TOKEN` (`github.com`, `*.ghe.com`, `github.localhost`) or `GH_ENTERPRISE_TOKEN` (all other hosts).
  - Repos (list/search/create/delete), issues (list/filter excluding PRs, search, create), pull requests (list/filter/search, create), notifications (list unread/all/participating, mark read).
- Implement `GitLabCli`:
  - `glab auth status --all --output json` discovery (multiple hosts, one account per host; `capabilities.multi_account_per_host = false`, `capabilities.notifications = false`).
  - Per-request host/account verification and isolated `glab api --hostname <host> -i` invocation (using pre-flight findings for token/config isolation).
  - Projects (list/search/create/delete with URL-encoded full path), issues (list/filter/create), merge requests (list/filter/create).
- Implement a **shared `HostingProvider` conformance suite** (standards §1.3) that both `GitHubCli` and `GitLabCli` run against simulated fake CLI binaries.

### Adversarial test cases
- **Existing starting points:** `crates/witty-context/tests/fake_git_failures.rs` (`hung_git_is_killed_and_reaped`) and `crates/witty-git/src/write/process/tests.rs` (secret redaction in stderr).
- **Two simulated hosts + two accounts on one host:** Fake `gh` and `glab` scripts log `(argv, env, stdin)` per call to a temp log file. Assert:
  - Requests to Host A never receive Host B's token, and switching between Account 1 and Account 2 on Host A sends only the selected user's token without calling `auth switch`.
  - Ambient `GH_TOKEN`, `GITHUB_TOKEN`, `GH_ENTERPRISE_TOKEN`, `GITLAB_TOKEN`, and `OAUTH_TOKEN` in the parent environment are completely ignored/stripped.
  - `github.com` receives `GH_TOKEN` (and empty `GH_ENTERPRISE_TOKEN`); `ghe.example` receives `GH_ENTERPRISE_TOKEN` (and empty `GH_TOKEN`).
- **Revoked & expired auth:** Fake CLI returns exit 1 on `gh auth token` or HTTP `401` on API → fails closed with `AuthRequired` and makes zero subsequent API calls or fallback attempts.
- **Rate limits & pagination:** Multi-page `Link` / `X-Next-Page` traversal returns exact page flags; HTTP `429` with `Retry-After` and HTTP `403` with `X-RateLimit-Remaining: 0` + `X-RateLimit-Reset` return `HostingError::RateLimited` with parsed metadata.
- **Failure modes:** Missing binary (`NotFound`) → `CliUnavailable`; hung CLI → killed and reaped within deadline (`Timeout`); cancelled mid-flight → killed and reaped (`Cancelled`); stdout over cap → `OutputLimit`; stderr containing a token string is never echoed in `HostingError` messages.

---

## Task 3 — Local Git PR/MR checkout (branch and new worktree) and remote removal clarity

**Crates:** `crates/witty-core`, `crates/witty-git`

### Requirements
- Add a typed PR/MR checkout request to `witty_core::git::remote::Request` (or `manage::Request` if cleaner; choose the narrowest fit and record if split):
  - `CheckoutPullRequest { remote: String, remote_ref: String, branch: String, worktree_path: Option<String> }` where `remote_ref` is restricted to validated `refs/pull/<n>/head` or `refs/merge-requests/<n>/head` (never an arbitrary client refspec).
  - **Branch mode (`worktree_path: None`):** Review step verifies remote name, validates `branch` (`manage::valid_name`), checks branch occupancy in other worktrees, checks dirty-worktree blockers, and describes the exact fetch + checkout plan. Apply fetches `<remote> <remote_ref>:refs/heads/<branch>` (or fetches to `FETCH_HEAD` and creates/updates the reviewed branch safely) and checks it out, using the existing askpass/credential-helper supervision.
  - **Worktree mode (`worktree_path: Some(path)`):** Review step also runs `manage::trees` destination validation (`new_folder`) and verifies the branch is not already checked out anywhere. Apply fetches the PR/MR ref and runs `git worktree add` to create the linked checkout at `path`.
- Update `crates/witty-git/src/remote/config.rs` (`Remove` preview text) so removing a local Git remote explicitly states that the hosted repository on the server is not deleted.

### Adversarial test cases
- **Existing starting points:** `crates/witty-git/tests/read/remote.rs` and `crates/witty-git/tests/read/manage` worktree/branch tests (disposable repositories + local bare remote).
- Bare remote hosting `refs/pull/42/head` and `refs/merge-requests/17/head`:
  - Branch checkout succeeds on a clean repo, leaves HEAD at the exact PR commit OID, and refuses on a dirty tracked file without modifying working bytes.
  - Branch checkout refuses when the target local branch name is already checked out in a sibling worktree.
  - Worktree checkout creates a valid linked worktree at a new path pointing at the PR commit while leaving the original worktree's HEAD, index, and uncommitted files untouched; refuses an existing non-empty destination path or a path inside `.git`.
  - Rejects any `remote_ref` outside `refs/pull/<digits>/head` and `refs/merge-requests/<digits>/head` (e.g. `refs/heads/main`, `--upload-pack=...`, `../foo`).
  - Removing a local remote produces the clarified preview and leaves the bare remote repository intact.

---

## Task 4 — Wire protocol and server hosting coordinator

**Crates:** `crates/witty-protocol`, `crates/witty-server`, `apps/server`

### Requirements
- **Wire protocol (`witty-protocol`):**
  - Bump `PROTO_VERSION` by 1, update `SUPPORTED_PROTOS` (stays `[PROTO_VERSION]`), add version doc comment, and update `tests/golden.rs`.
  - Add capped hosting wire types (`crates/witty-protocol/src/hosting.rs` + `caps` validation + `convert/hosting.rs`) and private messages:
    - `ClientMsg::Hosting { workspace, tab, request, query }`
    - `ServerMsg::HostingResult { workspace, tab, request, answer }`
  - Include typed remote-host summary (computed server-side from approved repo remotes without leaking credentials) so the UI knows which remotes match configured hosts.
  - Include typed `PrepareDeleteRepo` / `ConfirmDeleteRepo { token, confirmation }` / `CancelDeleteRepo` flow and `CheckoutPullRequest` bridging into the Git write coordinator.
  - Keep `clippy::wildcard_enum_match_arm` exhaustive across protocol, server, tray, and client.
- **Server coordinator (`witty-server`):**
  - Add `router/hosting/` with its own bounded worker pool (2 workers, 8 slots, max 1 pending request per window), completely independent of `router/git/worker.rs` and `router/git/actions.rs`.
  - Resolve repo-bound queries (`list_issues`, `create_issue`, `list_pull_requests`, `create_pull_request`, `checkout_pull_request`) against the active tab's approved repository remotes — never trusting client-supplied arbitrary repo targets for repo-bound actions.
  - Enforce server-side one-use, 5-minute deletion review tokens pinned to `(window, tab, account, host, owner, repo)` and exact typed confirmation `<host>/<owner>/<repo>`.
  - Cancel pending hosting requests on tab switch, tab close, workspace detach, window disconnect, and server shutdown/upgrade (500 ms drain bound).
  - Never invoke hosting providers during local Git snapshot/history/working-copy reads or when a tab has not opened Hosting.
- **Composition (`apps/server/src/lib.rs`):**
  - Wire `GitHubCli`, `GitLabCli`, and `JsonHostingPrefs` into the server's hosting service. Confirm `cargo tree -p witty-server -e all | grep -c witty-dbus` remains `0`.

### Adversarial test cases
- **Existing starting points:** `crates/witty-protocol/tests/golden.rs`, `crates/witty-protocol/src/caps/tests/git.rs`, `crates/witty-server/tests/git.rs` (`a_blocked_read_never_blocks_terminal_input_or_follows_a_tab_across_windows`), `crates/witty-server/tests/git/actions.rs`, and `crates/witty-server/tests/isolation.rs`.
- **Two simulated hosts end-to-end on the server:**
  - Switch accounts across two hosts, list repos/issues/PRs, open/create a request, revoke access (`401`), and continue executing local Git reads and commits cleanly.
  - Assert a blocked/slow hosting provider never stalls terminal input or local Git reads in the same or another window.
  - Assert an over-cap hosting payload is rejected at protocol validation before allocation.
  - Assert `ConfirmDeleteRepo` fails and never calls `delete_repo` when: (a) cancelled, (b) token belongs to another window/tab, (c) token expired (`now` past 5 min), or (d) `typed_confirmation` mismatches host, owner, or repo (even by case or whitespace).
  - Assert removing a local Git remote calls zero hosting provider methods.
  - Assert a hosting request against an unapproved Git tab cannot inspect local remotes.

---

## Task 5 — Git tab UI: 4th top-level `Hosting` nav row, Hosting view and Picker hosted repositories

**Crates:** `crates/witty-ui`

### Requirements
- **Sidebar (`panel/navigation.rs`):**
  - Add **Hosting** as the 4th top-level `row::page` destination above the divider (`Working Copy`, `History`, `Terminals`, `Hosting`), mutually exclusive with `Terminals` and local `GitPageView`, window-local (not saved in layouts).
  - Show unread GitHub notification count badge on the `Hosting` row once loaded.
  - Collapse into `More` on narrow windows (`< 875 pt`) alongside the other three destinations.
- **In-repo Hosting view (`app/git/hosting/`):**
  - Header: matched remote + `(host, account)` switcher dropdown, **Accounts / Sign in…** button (opens validated `gh auth login --hostname <host>` or `glab auth login --hostname <host>` in a new terminal tab via `ClientMsg::Launch` with explicit argv), **Refresh**, and **Create…** (`Issue`, `Pull Request` / `Merge Request`, `Hosted Repository`).
  - Sub-tabs: `Pull Requests` (or `Merge Requests` for GitLab), `Issues`, and `Notifications` (GitHub only).
  - Filter bar: state selector, search text field, `Mine` toggle, `Reset` button, and pagination (`Prev` / `Page N` / `Next`) + rate-limit indicator when low or limited.
  - Detail pane: metadata, labels, source→target branches, description preview, **Open in browser** (validated via `witty_platform::check_web_url` + expected host match, opened via `Desktop::open_url`), **Mark read** (notifications), and **Check out ▾** offering **Check out branch** and **Check out in new worktree** (feeding into the existing Git review/confirmation flow).
  - Inline error/offline/auth/missing-CLI banners with actionable buttons (**Sign in in terminal…**, **Refresh accounts**); never blocks switching back to Working Copy, History, or Terminals.
- **Git picker (`panel/picker.rs`):**
  - Add **Hosted Repositories** section alongside *Init* and *Clone*: host/account selector, **Sign in in terminal…**, paginated repository search/list, **Clone** (pre-fills existing Clone destination form with chosen HTTPS or SSH URL), **Create repository…**, **Open in browser**, and **Delete repository…**.
- **Delete repository modal:**
  - Displays the server-provided review (`host`, `owner`, `repository`, `account`, warning), requires typing the exact `<host>/<owner>/<repo>` to enable the destructive confirm button, and sends `CancelDeleteRepo` on Cancel/Escape/close.
- Follow [docs/engineering/git-tabs.md](../../engineering/git-tabs.md), product spec §7.10, and [ADR 0058](../../adr/0058-the-chromes-colours-are-perceptual-roles.md) colour roles (light & dark themes, non-color status labels, narrow-window responsiveness).

### Adversarial test cases
- **Existing starting points:** `crates/witty-ui/src/app/git/tests/sidebar.rs` (`tabs_lead_the_sidebar_and_the_repository_summary_stays_on_the_right`, `navigation_and_toolbar_sit_on_the_git_panel_and_content_on_the_terminal_surface`) and `crates/witty-ui/src/app/git/tests/actions.rs`.
- Four top-level nav rows render above the divider; clicking `Hosting` emits the hosting discovery query only on demand (opening a local tab on Working Copy/History emits zero hosting messages).
- Narrow window (`< 875 pt`) places `Hosting` inside `More`; compact width (`< 595 pt`) keeps list/detail usable.
- Delete modal keeps confirm disabled for empty, partial, wrong-host, wrong-case, or whitespace-padded input; Cancel emits `CancelDeleteRepo` and never `ConfirmDeleteRepo`; exact `<host>/<owner>/<repo>` enables confirmation.
- PR checkout menu offers both **Check out branch** and **Check out in new worktree**, and forwards the chosen mode into the existing Git review/confirmation state.
- Auth-revoked or offline hosting reply displays an actionable error while switching back to Working Copy still renders local files and accepts staging/commits.
- Browser open refuses a mismatched-host or non-HTTP(S) URL.

---

## Task 6 — Documentation, ADR, verification and landing

**Files:** `docs/adr/<next-free-number>-cli-backed-git-hosting.md`, `docs/engineering/git-tabs.md`, `docs/engineering/standards.md`, `docs/user/workspaces.md`, `docs/superpowers/specs/2026-12-04-agent-terminal-design.md` (if tab nav wording needs updating)

### Requirements
- Write the ADR taking the next free number in `docs/adr/` at merge time (using `docs/adr/0000-template.md`), recording: CLI-backed hosting (`gh`, `glab`), zero credential storage in Witty, host/account isolation contract, dedicated worker pool, window-local `Hosting` view mode, and Bitbucket (#753) / GitLab multi-account (#754) deferrals.
- Update `docs/engineering/git-tabs.md`: update top-level nav list to four items (`Working Copy`, `History`, `Terminals`, `Hosting`) and add a Hosting row to the verification table.
- Update `docs/user/workspaces.md`: document connecting GitHub (`gh`) and GitLab (`glab`) accounts (including self-hosted hosts), switching accounts, discovering/cloning/creating/deleting hosted repositories (highlighting the typed confirmation and that removing a local remote never deletes the hosted repo), issues, PRs/MRs, checking out into a branch or new worktree, GitHub notifications, offline behavior, and the provider capability & limitation table (explicitly noting Bitbucket is not yet supported and `glab` supports one account per host).
- Follow [GUI checks](../../rules/process/gui-checks.md) if launching a branch build to inspect the new Hosting view in both light and dark themes and narrow/wide windows.
- Rebase onto `main` before final checks, run `scripts/check.sh` (plus site/docs checks if `docs/user/` changed — verify in `scripts/check.sh`), record exact counts (`Passed: N, Failed: 0, Ignored: M`) and rulings ledger.
- Land with `scripts/land.sh`, verify `git merge-base --is-ancestor <sha> main`, comment/close #750 per [tracker.md](../../rules/process/tracker.md), retire this plan and its spec in the same session per [specs-and-plans.md](../../rules/process/specs-and-plans.md), and remove the worktree and branch.
