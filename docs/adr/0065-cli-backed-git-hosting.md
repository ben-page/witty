# 0065. CLI-backed Git hosting for GitHub and GitLab

- Status: Accepted
- Date: 2026-12-20
- Deciders: owner, implementation session (#750)

## Context

Users reviewing worktrees in Witty's Git tabs ([ADR 0063](0063-git-tabs-and-interactive-repository-reads.md)) also need everyday hosting workflows for GitHub and GitLab (including self-hosted instances): discovering, cloning, creating, and deleting hosted repositories; browsing, filtering, and creating issues and pull/merge requests; checking out a pull or merge request into a branch or a new linked worktree; and reading GitHub notifications.

These operations must never store hosting credentials in Witty, never leak tokens across hosts or accounts, never add HTTP, TLS, or OS keyring crates to the workspace, and never stall local Git reads, local Git writes, or terminal input when a provider is slow, rate-limited, revoked, or offline.

## Decision

### Wrap the installed `gh` and `glab` CLIs behind a provider-agnostic port

- `witty_core::hosting` defines pure domain types, strict hostname/remote/browser-URL/deletion validators, capability flags (`Capabilities`), and the `HostingProvider` and `HostingPrefsStore` ports with zero I/O, threads, OS calls, GUI, or serde.
- `witty-hosting` implements `HostingProvider` via `GitHubCli` (`gh`) and `GitLabCli` (`glab`), adding zero HTTP, TLS, or OS keyring dependencies. Every CLI invocation runs in an isolated process group with explicit argv, a neutral empty working directory, bounded stdout/stderr pipes, a 20-second deadline, 40 ms cancellation polling, stdin JSON bodies (`--input -`), disabled update/telemetry/prompt/color settings, and secret redaction on stderr.
- `witty-persist` implements `HostingPrefsStore` as versioned `hosting-prefs.json` (version 1), storing only non-secret preferred `(provider, host, login)` and optional per-repository `(remote_name, AccountId)` selections. Witty never stores tokens on disk or sends tokens over the wire.

### Strict `(provider, host, account)` credential isolation

- Ambient hosting environment variables (`GH_*`, `GITHUB_*`, `GITLAB_*`, `GLAB_*`, `OAUTH_TOKEN`, `GIT_TERMINAL_PROMPT`, `GIT_ASKPASS`, `SSH_ASKPASS`) are unconditionally scrubbed before spawning `gh` or `glab`.
- **GitHub (`GitHubCli`):** Discovers accounts with `gh auth status --json hosts`. Before every API call, retrieves only the selected user's token via `gh auth token --hostname <host> --user <login>` (never calling `gh auth switch` or mutating `hosts.yml`), fails closed with `AuthRequired` on error, and invokes `gh api --hostname <host> -i` with a fresh empty temporary `GH_CONFIG_DIR` and the token passed solely in `GH_TOKEN` (`github.com`, `*.ghe.com`, `github.localhost`) or solely in `GH_ENTERPRISE_TOKEN` (all other hosts).
- **GitLab (`GitLabCli`):** Discovers configured hosts with `glab auth status --all --output json`, ignoring synthetic unconfigured entries where `token_source` is `"none"`. Before every API call, verifies that the configured user on `<host>` matches the requested login (failing closed otherwise), extracts the host token via `glab config get token --host <host>`, and invokes `glab api --hostname <host> -i` with a fresh empty temporary `GLAB_CONFIG_DIR`, `GITLAB_HOST=<host>`, and `GITLAB_TOKEN=<token>` (falling back to `glab`'s own config only for OAuth/keyring logins whose token `config get` does not expose directly, still pinned to `--hostname` and `GITLAB_HOST` with ambient tokens stripped).
- Sign-in and re-authentication open a new Witty terminal tab with explicit argv (`gh auth login --hostname <host>` or `glab auth login --hostname <host>`) after validating `<host>`.

### Dedicated server worker pool, wire protocol, and safety guards

- Wire protocol version 49 adds private window-scoped `ClientMsg::Hosting` and `ServerMsg::HostingResult` messages with capped wire types (`witty_protocol::hosting`). Hosting state is never broadcast in `WorkspaceView`, Overview, or saved layouts.
- `witty-server` coordinates hosting on its own bounded worker pool (2 workers, 8 total slots, max 1 pending request per window, 500 ms shutdown drain), completely separate from the local Git read and write pools. Local Git snapshots, history, working-copy operations, and remote removals never invoke hosting providers.
- Repo-bound queries (issues, pull/merge requests, PR/MR checkouts) require an active approved Git tab and resolve remotes server-side via read-only `Reader::remotes` — never trusting arbitrary client-supplied repository paths or refspecs.
- **Destructive repository deletion guard:** `PrepareDeleteRepo` requires a server-assigned handle from the window's current account listing and issues a one-use, 5-minute token pinned to `(window, workspace, tab, account, host, owner, repo)`. `ConfirmDeleteRepo` verifies ownership, expiry, and exact byte-for-byte equality with `<host>/<owner>/<repo>` before invoking `delete_repo`. Cancelling discards the token with zero host calls, and local remote removal previews explicitly state that the hosted repository is not deleted.
- **PR/MR checkout:** Server resolves the matched remote and constructs only `refs/pull/<n>/head` (GitHub) or `refs/merge-requests/<n>/head` (GitLab), routing both **Check out branch** and **Check out in new worktree** through `witty-git`'s reviewed write coordinator (`CheckoutPullRequest`).
- **Window-local UI:** `Hosting` sits as the 4th top-level sidebar destination (`Working Copy`, `History`, `Terminals`, `Hosting`) and collapses into `More` below 875 pt. Discovery and API calls run only on explicit user navigation or refresh (no background notification polling). Browser links must pass `validate_browser_url` pinned to the configured host.

## Alternatives considered

- **Embedding an HTTP/TLS client and OS keyring crate directly in Witty:** Would add large transitive dependency trees (`reqwest`/`rustls`/keyring backends), duplicate OAuth/SSO/enterprise CA/proxy setup already configured by users in `gh` and `glab`, and make Witty a credential holder.
- **Calling `gh auth switch` when switching accounts:** Would mutate the user's global `~/.config/gh/hosts.yml` and race with other terminals running `gh`.
- **Reusing the local Git read worker pool for hosting:** Would let slow or offline network calls exhaust local Git read slots and delay local diff/status refreshes.
- **In-app code review, merge controls, and background notification polling:** Rejected to keep Git tabs focused, predictable, and offline-safe. Inline PR comments, approvals, merge/close actions, issue editing/closing, CI job logs, and GitLab Todos stay in the browser via validated host-pinned links; hosting calls run only on explicit user action.
- **Adding Bitbucket and multi-account `glab` in the first cut:** Bitbucket lacks an official CLI and splits Cloud REST 2.0 and Data Center REST 1.0 APIs (tracked in #753); `glab` stores one account per hostname by default and needs isolated `GLAB_CONFIG_DIR` profiles for multi-account support (tracked in #754). Both plug into `HostingProvider` without changing `witty-server` or `witty-ui` routing.

## Consequences

- Witty stays free of HTTP, TLS, and OS keyring dependencies and holds zero hosting secrets.
- Users get self-hosted GitHub/GitLab support, multi-account GitHub switching, and offline-safe local Git tabs immediately when `gh` or `glab` is installed.
- Hosting features depend on the installed `gh`/`glab` CLI versions and scopes (e.g. `delete_repo` and `notifications` on GitHub). Missing CLIs degrade gracefully to actionable guidance while local Git tabs remain unaffected.
- Adding future providers such as Bitbucket (#753) requires only a new `HostingProvider` adapter registered at the server composition root.
