# Agent parity 5: discovered profiles for installed agents and shells — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Witty finds the coding agents and shells installed and gives each a profile: in the
built-in list when `config.toml` has no `[[profiles]]`, appended once when it has.

**Architecture:** `witty-platform` gains a `ProgramFinder` trait (Unix impl now; Windows designed,
built with #21) that reads `/etc/shells` and the login shell's PATH. The server runs it off the
router thread and sends the client a new `ServerMsg::Installed`. The client (owner of
`config.toml` writes) builds the built-in list from it, or appends new programs once and records
them in `discovered-profiles.json`.

**Tech Stack:** Rust; existing `witty_platform::login_shell`, `bounded_stdout`,
`LOGIN_SHELL_TIMEOUT` (`crates/witty-platform/src/open/xdg.rs`), `state_dir()`
(`crates/witty-platform/src/unix/paths.rs:135`); `witty-config`'s profile writer
(`crates/witty-config/src/schema/profiles/write.rs`); `witty-protocol` messages.

**Spec:** `docs/superpowers/specs/2026-12-19-agent-parity-design.md`, section "Discovered profiles".

## Global Constraints

- Own worktree: `scripts/new-worktree.sh agent-parity-5`; land with `scripts/land.sh`. Commit as
  `Ben Page <744035+ben-page@users.noreply.github.com>`; no `Co-Authored-By`. Needs only `main`.
- Interactive shells, exactly: `bash`, `zsh`, `fish`, `nu`, `pwsh`, `elvish`, `xonsh`, `tcsh`,
  `ksh`. Display names: `Bash`, `Zsh`, `Fish`, `Nushell`, `PowerShell`, `Elvish`, `Xonsh`, `tcsh`,
  `ksh`. Icon `>_`. Order: as listed.
- Agent profile name `"<display name> here"`, `agent = "<id>"`, command from
  `launch_command()`. Agent order: Claude Code, Codex, Antigravity, then any other adapter by id.
- Login-shell query: 5-second limit, off the router thread; at server start and on
  `ClientMsg::RescanInstalled` (sent when Settings › Profiles opens). On timeout or failure, only
  `/etc/shells` is used, and a `tracing::warn!` says why.
- State file `$XDG_STATE_HOME/witty/discovered-profiles.json` (`state_dir()`), keys
  `agent:<id>` and `shell:<name>`; written atomically (temp file + rename), as the consent store does.
- No `#[cfg]` in shared logic: Windows and macOS are `ProgramFinder` impls.
- v1 is a private rc: new protocol messages need no compatibility machinery (append them).
- `scripts/check.sh` before every commit; name the counts.

## Review Focus

1. `/etc/shells` with duplicates through symlinks (`/bin/zsh`, `/usr/bin/zsh`) and junk
   (`rbash`, `git-shell`, `nologin`, `systemd-home-fallback-shell`, comments, blank lines): one
   `Zsh`, nothing else (Task 1).
2. A login shell whose startup prints to stdout or hangs (a slow `.zshrc`, `fish_greeting`): the
   PATH is still parsed from the marked output, and a hang ends at 5 s (Task 1:
   `login_path_ignores_startup_noise`, `login_path_times_out`).
3. Two windows (or two clients) receiving `Installed` at once: each program appended once
   (Task 4: `two_clients_append_each_program_once`).
4. The user deleted a discovered profile, or already had one by another name (`cc` with
   `agent = "claude-code"`, `My zsh` running `/usr/bin/zsh`): never added (Task 4).
5. A `config.toml` with a `[[profiles]]` error: nothing is appended while the file has an error
   (the writer already refuses; Task 4 asserts the notice is not shown and the state file is not
   written).

---

### Task 1: `ProgramFinder` on Unix

**Files:**
- Create: `crates/witty-platform/src/programs.rs` (trait, types), `crates/witty-platform/src/unix/programs.rs` (impl)
- Modify: `crates/witty-platform/src/lib.rs`, `crates/witty-platform/src/open/xdg.rs` (share the login-shell runner)

**Interfaces:**
- Produces:
  ```rust
  pub struct FoundShell { pub name: &'static str, pub display: &'static str, pub path: PathBuf }
  pub struct Found { pub shells: Vec<FoundShell>, pub commands: Vec<(String, PathBuf)> }
  pub trait ProgramFinder: Send + Sync {
      /// Shells installed (default shell excluded) and, of `commands`, those found on the
      /// login shell's PATH (falling back to the process PATH), by first word.
      fn find(&self, commands: &[String], deadline: Instant) -> Found;
  }
  pub struct UnixPrograms { /* etc_shells: PathBuf, extra_dirs: Vec<PathBuf> */ }
  impl UnixPrograms { pub fn system() -> Self; pub fn at(etc_shells: PathBuf, extra_dirs: Vec<PathBuf>, login_path: Option<OsString>, default_shell: Option<PathBuf>) -> Self; }
  pub fn login_shell_path_until(deadline: Instant) -> Option<OsString>
  ```
  `login_shell_path_until` runs `login_shell() -l -i -c 'printf "\n__WITTY_PATH__%s\n" "$PATH"'`
  through `bounded_stdout` with `LOGIN_SHELL_TIMEOUT.min(deadline)`, and takes the text after
  the marker on its line (fish prints `$PATH` space-separated: join list elements with `:` when
  the shell is fish; check what `editor()` does for fish and match it). `system()` adds
  `/opt/homebrew/bin` and `/usr/local/bin` to the shell search on macOS through `extra_dirs` (set
  by the caller, not `#[cfg]` here: `apps/server` passes them).

- [ ] **Step 1: Write the failing tests** in `unix/programs.rs` on a temp tree:
  `etc_shells_keeps_known_interactive_shells_once` (file lists `/bin/zsh`, `/usr/bin/zsh` (same
  inode via symlink), `/bin/rbash`, `/usr/bin/git-shell`, `/usr/bin/systemd-home-fallback-shell`,
  `/bin/sh`, `# comment`, blank, `/usr/bin/fish` → `[Fish, Zsh]` in the constraint order),
  `default_shell_is_left_out`, `missing_shell_files_are_left_out`,
  `pwsh_and_nu_are_found_on_path_too`, `commands_resolve_on_the_login_path_first`,
  `login_path_ignores_startup_noise` (stdout `hello\n\n__WITTY_PATH__/a:/b\n` → `/a:/b`),
  `login_path_times_out` (a fake shell script that sleeps; returns `None` before the deadline + 1 s).
- [ ] **Step 2: Run** `cargo test -p witty-platform programs`. Expected: unresolved items.
- [ ] **Step 3: Implement.** A command is found when a PATH entry holds a regular, executable
  file of that name (`metadata` follows the symlink: installed CLIs are usually links).
- [ ] **Step 4: Run** `cargo test -p witty-platform`. Expected: all pass.
- [ ] **Step 5: Commit** `feat(witty-platform): find installed shells and programs`.

### Task 2: Adapters name their launch command

**Files:**
- Modify: `crates/witty-core/src/agent.rs` (`AgentAdapter::launch_command`, default `None`)
- Modify: `crates/witty-agents/src/claude/mod.rs`, `crates/witty-agents/src/codex.rs` (and the
  `agy` adapter if plan 4 has landed)

**Interfaces:**
- Produces: `fn launch_command(&self) -> Option<Vec<String>> { None }`; Claude `["claude"]`,
  Codex `["codex"]`, Antigravity `["agy"]`.

- [ ] **Step 1: Write the failing tests** `launch_command_is_claude` / `…_is_codex` in each
  adapter's tests; in `witty-core` conformance: `launch_command`, when `Some`, is non-empty and its
  first word has no `/` (a name looked up on PATH).
- [ ] **Step 2: Run**; fails to compile. **Step 3: Implement.** **Step 4: Run**
  `cargo test -p witty-core -p witty-agents`: pass.
- [ ] **Step 5: Commit** `feat(witty-agents): let adapters name their launch command`.

### Task 3: The server reports what is installed

**Files:**
- Modify: `crates/witty-protocol/src/messages/server.rs` (`ServerMsg::Installed`), `…/client.rs`
  (`ClientMsg::RescanInstalled`), with samples in `crates/witty-protocol/tests/samples/mod.rs`
- Create: `crates/witty-server/src/installed.rs` (the scan worker)
- Modify: `apps/server/src/lib.rs` (composition: `UnixPrograms::system()` with the macOS
  Homebrew dirs when `cfg!(target_os = "macos")` in the composition root only)

**Interfaces:**
- Consumes: `ProgramFinder::find`, `AgentAdapter::launch_command`, `registered_adapters`.
- Produces:
  ```rust
  ServerMsg::Installed { agents: Vec<InstalledAgent>, shells: Vec<InstalledShell> }
  pub struct InstalledAgent { pub id: String, pub name: String, pub command: Vec<String> }
  pub struct InstalledShell { pub name: String, pub display: String, pub path: String }
  ClientMsg::RescanInstalled
  ```
  The server scans once at start on a worker thread, caches the result, sends it to each client
  after the handshake and to all clients after a rescan. A rescan while one runs is merged into it.

- [ ] **Step 1: Write the failing tests**: protocol round-trip samples for both messages; in
  `installed.rs` with a fake finder: `agents_in_the_fixed_order` (Claude, Codex, Antigravity, then
  `aaa-other` by id), `an_agent_not_found_is_left_out`, `rescan_requests_merge_while_scanning`,
  `a_client_attaching_gets_the_cached_result`.
- [ ] **Step 2: Run** `cargo test -p witty-protocol -p witty-server installed`: fails.
- [ ] **Step 3: Implement.** The router never blocks on the scan.
- [ ] **Step 4: Run** `cargo test --workspace`: pass.
- [ ] **Step 5: Commit** `feat(witty-server): report the installed agents and shells`.

### Task 4: The client builds and appends the profiles

**Files:**
- Modify: `crates/witty-config/src/schema/profiles.rs` (`default_profiles` →
  `builtin_profiles(installed: &Installed) -> Vec<Profile>`; keep `default_profiles()` as
  `builtin_profiles(&Installed::claude_only())` only if tests need the old list, else remove it)
- Create: `crates/witty-ui/src/discovered.rs` (state file, append decision)
- Modify: `crates/witty-ui/src/profiles.rs`, the settings state that calls the profile writer,
  the Settings › Profiles page (send `RescanInstalled` when it opens)
- Modify: `docs/user/settings.md` (`[[profiles]]`, and the Profiles page text at lines 83-91),
  `docs/user/agents.md`

**Interfaces:**
- Consumes: `ServerMsg::Installed` (Task 3).
- Produces: in `witty-config` (which must not depend on `witty-protocol`),
  `pub struct Installed { pub agents: Vec<InstalledAgent>, pub shells: Vec<InstalledShell> }` with
  its own plain `InstalledAgent { id, name, command }` / `InstalledShell { name, display, path }`;
  the client converts from the protocol types. `pub fn builtin_profiles(installed: &Installed) -> Vec<Profile>`
  (`Shell`, then agents, then shells); `pub(crate) fn to_append(installed: &Installed, profiles: &[Profile], recorded: &HashSet<String>) -> Vec<(String, Profile)>`
  (key, profile) — skips a key in `recorded`, an agent some profile already names, a shell whose
  canonical path some profile's command already runs.

- [ ] **Step 1: Write the failing tests**:
  `builtin_profiles_follow_what_is_installed` (nothing installed → `[Shell]`; Claude + Zsh →
  `[Shell, Claude Code here, Zsh]`); `to_append_skips_recorded_and_already_covered`
  (`cc` with `agent = "claude-code"` covers Claude; `My zsh` running `/usr/bin/zsh` covers Zsh);
  `appending_keeps_existing_shortcut_places`;
  `two_clients_append_each_program_once` (two state handles racing on one temp state dir: the
  record is taken with an exclusive create of `discovered-profiles.json.lock` before the
  config write, and re-read under it);
  `nothing_is_appended_while_profiles_has_an_error`;
  `a_deleted_profile_stays_deleted` (recorded key, profile absent → not appended).
- [ ] **Step 2: Run** `cargo test -p witty-config -p witty-ui discovered builtin`: fails.
- [ ] **Step 3: Implement.** After an append, show one notice: `Added profiles: Codex here, Zsh`.
- [ ] **Step 4: Update the parity row** `BuiltinProfile` in
  `crates/witty-agents/tests/parity/rows.rs` (if plan 1 has landed): it now checks
  `launch_command()` is `Some` and `builtin_profiles` with that agent installed holds
  `"<display name> here"`.
- [ ] **Step 5: Run** `scripts/check.sh`; quote the counts. Commit
  `feat(witty-ui): add profiles for the agents and shells installed`.

### Task 5: Check it in a real window, record Windows, land

- [ ] **Step 1:** In a sandboxed instance (memory: GUI checks sandboxed; private XDG dirs, never the
  owner's live server), start with no `config.toml`: the profile menu lists `Shell`, the installed
  agents, `Zsh` (default fish here). Add a `[[profiles]]` file with one profile, restart: the
  notice names what was appended; delete one, restart: it stays deleted. Screenshot each.
- [ ] **Step 2:** Comment on #21 with the Windows `ProgramFinder` design from the spec (`cmd.exe`,
  Windows PowerShell, `pwsh`, Git Bash, a profile per `wsl -l -q` distro), previewed with the
  owner first (public text).
- [ ] **Step 3:** `scripts/land.sh`; quote `land: LANDED <sha> on main`; remove the worktree and
  branch.
