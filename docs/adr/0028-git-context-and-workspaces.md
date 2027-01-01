# 0028. Git context from the git CLI on a context thread; free-form workspaces placed by repo

- Status: Accepted; superseded in part by 0042 (live config); superseded in part by 0044 (workspace names and repo adoption); revised 2026-12-10 (#370); revised 2026-12-14 (#281, #92); revised 2026-12-14 (#606, #610, #608); revised 2026-12-15 (#656); revised 2026-12-16 (#651, #95, #96); revised 2026-12-16 (#183, #98); revised 2026-12-31 (#686)
- Date: 2026-12-07
- Deciders: owner, Claude session

## Context
Spec §5.1 (context, workspace), §5.2 (tab tint and branch from the first pane), §7.1, §7.7 and §7.9; plan
`docs/superpowers/plans/2026-12-06-v1-git-context-and-workspaces.md`, issues #14 and #48. The owner approved D1 to D7
on 2026-12-07.

- **Every terminal needs its git context:** the repo (one per repo, shared by all its worktrees), the worktree, and
  the branch. Tabs show a branch label and a per-repo tint; workspaces can follow repos.
- **Repos come in odd shapes:** linked worktrees, submodules, bare repos, the inside of `.git`, detached and unborn
  `HEAD`s, reftable repos, `safe.directory` refusals, discovery ceilings. Git's plans make reftable the default for
  new repos in a future major release (from memory of git's BreakingChanges document; NOT CHECKED against its
  current text).
- **A terminal must never wait on git.** Nothing may block a PTY read loop, the router or the render loop
  (standards §1.4); context "runs off the hot path … reaches the server event loop as messages".
- **The client owns live-reloaded settings** and the server reads `config.toml` once at start (ADR-0016).

## Decision
- **Discovery through the installed `git`, the branch from a direct `HEAD` read (D1).** One call per lookup,
  `git -C <cwd> rev-parse --path-format=absolute --git-dir --git-common-dir --is-bare-repository
  --is-inside-work-tree --show-toplevel`, gives the git dir, the common dir and the worktree root. The repo id is the
  absolute common dir. The branch comes from `<git-dir>/HEAD` (`ref: refs/heads/X`, or a hex object id when
  detached). For reftable's placeholder `ref: refs/heads/.invalid`, the branch comes from
  `git rev-parse --abbrev-ref HEAD` (`HEAD` means detached; then `git rev-parse --short=7 HEAD`; exit 128 means an
  unborn branch, shown as unknown). Discovery is cached per folder (256 entries, cleared when full). An entry is
  used only while its `HEAD` reads and the `.git` entries in the folders from the cached folder's canonical path up to,
  but not including, the worktree root are the ones (with the same stamps) found at discovery: a `.git` created since
  (a nested repo or submodule) or any change to a stamp is a miss, while a stray `.git` that git skipped (an empty or
  broken folder) is served from the cache. A walk that cannot be trusted (an error other than not found, an unreadable
  or racy modification time, a symlink) is a miss; a folder whose canonical path is not under the worktree root is not
  walked. So a refresh in a known repo is a few small file reads and no process.
  - Evidence (git 2.56.1, 2026-12-07): 50 runs of the discovery call took 47 ms in all, about 0.94 ms each (warm
    cache, load average 1.1). In a bare repo and inside `.git`, rev-parse prints the first four lines and then exits
    128 at `--show-toplevel`, so one call covers every case. A `git init --ref-format=reftable` repo has the
    placeholder `HEAD`, and `--abbrev-ref HEAD` printed the branch on a branch, `HEAD` when detached, and exited 128
    on an unborn branch.
- **A lookup gets two paths of the folder and answers for the reported one.** The logical path is the folder the shell
  reports (OSC 7, symlinks kept), else the one the OS gives, else the last one known. The canonical path is the OS's:
  on Linux the text of `/proc/<pid>/cwd`, which the kernel writes with every symlink followed. The router sends it only
  when it is this shell's folder as the server would find it: the shell is in the server's mount namespace
  (`TerminalIo::cwd_is_canonical`) and, when the logical path was reported, the shell itself is in the foreground. The
  provider uses the two like this:
  - **The canonical folder is looked at first,** in a call of its own whose result is ignored. If the call hangs, the
    folder's whole mount is refused ("Filesystem probes have a deadline", below), the logical path, which may lead to
    the same mount, is not tried, and the context is unknown. So a dead mount behind a symlink is met under its own
    name and costs one deadline, not one per folder.
  - **Then the logical path is resolved, and the lookup runs where it leads now.** The cache, the back-off and `git -C`
    use that resolved path. A path that does not resolve is looked up as given, and nothing is cached for it.
  - **Two paths equal as text need neither call.** Paths that differ cost two calls per lookup, and a folder with no
    canonical path costs one.

  So a nested shell's tab shows the repo of the folder it reports, and a symlink pointed elsewhere under a shell that
  stays is followed. Two limits: while the canonical folder does not answer, the context is unknown even if the
  reported path leads to a healthy folder; and with no canonical path (a program is in front of a shell that reports, a
  shell in another mount namespace, a saved folder, a profile's path), a dead mount costs one deadline per folder,
  reached through a symlink or not, also for a folder already in the cache: resolving the reported path comes first, and
  when it hangs it refuses only that path and what lies under it. A folder costs no deadline only when its reported path
  is, or lies under, a path already refused, or lies on a mount already refused.
- **The defensive wrapper (binding; each rule has a test in `witty-context`).** A broken or slow `git` never affects
  a terminal:
  - **Only `git rev-parse`.** Every call is `git --no-pager -c core.fsmonitor=false -c color.ui=false -C <cwd>
    rev-parse …`: nothing that runs hooks or fsmonitor, takes locks, reads the index or touches the network.
  - **No interaction, stable output.** stdin is `/dev/null`, stderr is discarded, stdout is read up to 64 KiB. The
    environment is the server's minus every `GIT_*` variable, plus `GIT_TERMINAL_PROMPT=0`, `GIT_OPTIONAL_LOCKS=0`,
    `GIT_PAGER=cat` and `LC_ALL=C`. `HOME` and `XDG_CONFIG_HOME` are kept, so the user's git config applies.
  - **Lower priority.** The context thread sets its nice value to 10 when it starts
    (`witty_platform::lower_thread_priority`); on Linux the nice value is per thread and `git` inherits it (it is
    spawned on the provider's probe worker, which the context thread starts).
  - **Hard timeout.** After 2 s the child gets `SIGKILL`. Its reap waits up to 100 ms, then moves to a reaper thread (a
    child in `D` state on a dead mount does not die until the mount answers), so the context thread never waits on it
    longer than that (a zombie stays only if no thread can be started). At most 16 children wait on reaper threads, not
    counting the one reap thread that a spawn which outlived its probe starts when it returns a child; at 16, `git` is
    not started, and spawning is held for 5 s for every folder (no folder's back-off grows), until one exits.
  - **Filesystem probes have a deadline.** Every filesystem call the provider makes (the folder checks, the `HEAD` read,
    the `.git` walk, the reftable checks) and the host's poll of watched files run on a kept worker thread, one
    per prober (the provider's and the host's), and the caller waits at most 1 s, or 2 s when the timeout reads the
    mount table (below). A call that has not returned is abandoned: the provider's answer is `Err(retry)`, and the
    poll skips that file. Its path, and every path under it, is then refused at once until the call returns, and for
    a cool-down after: 5 s, doubling each time the path times out again and returns, up to 300 s; a call on it or
    under it that answers in time ends the cool-down. While a call on a canonical path is stuck, every call on its
    mount is refused too: a path's mount is the longest mount point it lies under, compared by equality, never by
    prefix, so a call stuck on `/` leaves a separately mounted `/home` alone. Only a canonical path (absolute, every
    symlink resolved) takes a mount, because the mount is found by comparing strings and the shell reports its folder
    logically (`$PWD`, symlinks kept): with `~/nfs` linked to `/mnt/nfs`, a call stuck on `~/nfs/proj` would refuse
    `/home` and every healthy repo on it. The canonical paths are the shell's canonical folder (the look at it); the
    path the reported one resolves to (the folder check); each folder of the `.git` walk, which names it before it looks
    in it, as the folders may lie on several mounts; and the git dir and common dir, which `git rev-parse
    --path-format=absolute` prints with every symlink resolved, with the files under them: the `HEAD` read, the reftable
    checks and the poll of watched files (`ContextProvider::watch` names canonical files). Three calls refuse only their
    paths: the one that resolves the reported path, the folder check on a path that did not resolve, and the spawn (on
    the program as configured). Every call, canonical or not, is refused when it lies on a stuck call's mount. The mount
    table is read right after a canonical path's timeout, through the prober under the key `<mount table>` with the
    same deadline (a hung `umount` stalls `/proc/self/mountinfo` too); a read that stalls costs one more deadline,
    once, and while it is stuck or cooling, or when it gives no whole table, a stuck call refuses only its path. When
    the call returns only its path cools down, not the mount. The prober and its guard live in
    `witty_platform::probe` (portable, no OS call of their own), so a window's file checks can use the same worker,
    deadline and mount rules; `witty-context` names its prober threads `witty-ctx-probe` and re-exports `ProbeGuard`.
    Both probers share one guard, built in `apps/server` over `witty_platform::mount_table()`: one stuck list, one
    cooling list and one cap, so a path or mount stuck in one prober is refused by the other, and a dead mount costs one
    deadline, not one per path or per prober. At most 16 calls may be stuck between the two; then both refuse every
    probe, which stops change detection and every resolve, so context pauses for every terminal until a call returns. In
    the provider, a timed-out or refused probe counts as a failure for the back-off, except a refusal for a full guard,
    which says nothing about the folder: it answers `Err(retry)` at the folder's current back-off (at least the start
    value) and does not grow it. The poll has no back-off. A good answer resets the back-off.
  - **The spawn is a probe.** Starting `git` (the `PATH` search and the exec, which hang if a `PATH` entry or the binary
    is on a dead mount) runs as a probe on the program's name in the provider's prober. One that gives no answer (timed
    out, refused, or the probe failed) is unknown and holds spawning for 5 s for every folder, without growing any
    folder's back-off: the stall is about the program, not the folder. An abandoned spawn counts against the guard's
    16; its child, if it arrives, is killed and reaped on a thread of its own. A spawn that stalls and then returns
    leaves its program cooling like any probe path, so spawning is held for every folder for the cool-down (5 s,
    doubling each time it stalls again, up to 300 s), not only for the 5 s hold.
  - **One child at a time.** The single context thread runs providers one after another, with no pool. Only killed
    children that have not exited outlive a run, on reaper threads.
  - **Back-off.** A timeout, a death by signal, an exit code other than 0 or 128, or unparsable output suspends
    spawning for the folder for 5 s, doubling per consecutive failure up to 300 s; the folder's own answer resets it.
    The back-off is per folder, never per repo: one folder's failure leaves the repo's other folders running `git`,
    and their answers leave its back-off running. A cached discovery is still used meanwhile. "Not a repository"
    (exit 128 with fewer than four lines) is an answer, not a failure.
  - **`git` missing.** A spawn error `NotFound` or `PermissionDenied` turns spawning off for 60 s and logs one `info`
    line per server life. There is no context and no user notice.
- **One context thread (D2).** The adapter crate `witty-context` holds `GitProvider` and the context host: one thread,
  `witty-context`, behind the message-shaped ports in `witty-core` (`ContextProvider`, `ContextService`,
  `ContextSink`, `ContextSpawner`; ADR-0004). The router sends `locate`, `refresh` and `forget` over an unbounded
  channel and never waits; answers return as `RouterMsg::Context`. The host drains its queue before resolving and
  resolves each distinct folder once per drain. A provider panic is caught on the thread and the terminal gets no
  context.
- **A request carries both paths of its folder, and its answer names that folder.** The router does not ask again about
  the folder it last asked about, and it drops an answer for any other, as the terminal has left that one. So the host
  owes an answer for the folder last asked about: it sends it even if it equals the last one (a move inside a repo, or
  away and back). With none owed, it sends only a changed context. While a lookup is unknown, a terminal never answered
  gets nothing, and its answer stays owed; one last answered for the same place keeps that context, which an owed answer
  carries; any other is sent the empty context, once. `ContextService::locate` states the rule.
- **Refresh triggers (D3).** (1) A terminal's folder changes. The router thread looks at it (`follow_folder`) when the
  terminal starts or is taken over, when its shell reports a new folder (OSC 7), and at each prompt with the shell in
  front. Only the OS knows that a shell which reports no folder has moved, so the router also looks at such a terminal
  every 500 ms while a window shows it, every 2 s while none does, and before it is closed, moved or detached. A look
  reads `/proc/<pid>/cwd` once, then two links more to compare the mount namespaces. For a reported folder with a
  program in front it reads nothing. A folder that a program reported (a nested shell) in front of a shell that
  reports none is the terminal's only while that program is in front: each report notes who is, and these looks ask
  again. A mark with the nonce from a shell that Witty loaded its script into makes the report before it the shell's
  own. With the shell back in front, the terminal is where the OS says its shell is. It asks only when the folder is
  not the one last asked about. (2) Each prompt (`CommandEvent::Prompt`) that asks about no new folder: a refresh,
  coalesced to one resolve per terminal per second, with a trailing resolve for a request inside the second. (3) Every
  2 s, while some terminal is in a repo, a `stat` of each distinct watched file: `<git-dir>/HEAD`, plus
  `<git-dir>/reftable/tables.list` and `<common-dir>/reftable/tables.list` when they exist. A changed mtime, or a file
  appearing or vanishing, re-resolves every terminal that watches it. A linked reftable worktree keeps its own `HEAD`
  in its git dir's reftable stack and its `HEAD` file never changes, so watching only the common dir's stack would
  miss a branch switch there.
- **A swap when switching to a workspace another window shows (D5).** In switcher mode this window shows the chosen
  workspace and the other window shows the one this window was showing. Nothing is created or closed.
- **Where a moved or newly placed terminal goes (D6).**

  | Destination | Window mode `window` | Window mode `switcher` |
  |---|---|---|
  | shown in this window | stays here | stays here |
  | shown in another window | goes there, and this window is told | same |
  | detached or new | the server sends `OpenWindow` | auto placement and the toast's move switch this window to it; a move picked from a menu leaves it detached, and this window is told |

  "Told" is `ServerMsg::Placed`, sent when what a window moved or opened is not in it and no window opens for it. The
  window shows it as an 8 s toast with a **Go to Workspace** button, which sends `RaiseWorkspace`: that switches this
  window, raises the other one or opens one, as each case needs. A tab that auto placement put in another window's
  workspace is said to have opened there, not to have moved. The offer (below) and this message each have a slot, so
  one never hides the other; a newer one of its kind replaces an older one. While a dialog is open neither is drawn and
  their time stands still.

- **Auto placement waits for the repo (D7).** With auto workspace per repo on, a new tab or reopened session whose
  folder's repo is not known is created when the lookup answers, or after `Intervals::placement_wait` (250 ms) in the
  current workspace. A folder taken from a terminal whose context answers the folder it is in now places at once. When
  it does not, the terminal is asked about too, so a tab opened after that answer does not wait. A fallback placement
  never pulls a window back to a workspace it has switched away from. Splits and the scratch terminal are never placed.
- **Client prefs on the wire.** The client keeps `new_terminal` and `[workspaces]` (`window_mode`, `auto_per_repo`)
  and tells the server what it needs with `ClientMsg::SetPrefs(ClientPrefs)`, sent once the handshake completes and
  again when the settings change (ADR-0016 precedent). The server applies placement, adoption, offers and D6
  delivery per window, from that window's prefs. `new_terminal` never reaches the server: the client turns New Tab
  into a new window itself.
- **Offers and adoption.** The server offers a move (`ServerMsg::RepoOffer`, shown as an 8 s toast) when a terminal's
  repo changes to a repo `R` that is not its workspace's own, and only to a client whose prefs have auto on. No offer
  for a branch change, a move between worktrees of one repo, leaving a repo, or the scratch terminal. The offer's
  button, and the Overview row menu's entry for the same move, name the workspace the terminal goes to: the one that
  has the repo, by its own name ("Move to *name* workspace"); when none has it, the new one, named after the repo
  ("Move to *repo* workspace"), or "Move to a new *repo* workspace" when another workspace has that name. Turning auto
  off in the window's settings takes the offer away. A workspace
  *adopts* its only terminal's repo (takes it as its own, replacing any repo it had, and, unless the user renamed it,
  the repo's name, `-2`, `-3`, … when taken) when no other workspace has that repo. A terminal outside every repo
  leaves the workspace's repo as it is.
  - **Lone terminal (Ruling R7, confirmed by the owner 2026-12-07):** no offer for a terminal alone in its workspace (one tab
    holding only it; the scratch terminal does not count), because the move it offers would be refused. Adoption runs
    on a lone terminal's every repo change, not only its first context, so a window opened in `~` that `cd`s into a
    project adopts it. A lone terminal adopts or gets nothing; spec §7.7 states this exception.
- **Repo names and tints.** The repo name is the common dir's parent folder name when the common dir is `.git`, else
  the common dir's name without a `.git` suffix (`proj.git` → `proj`, a submodule's `.git/modules/sub` → `sub`). The
  client picks a tab's tint by hashing the repo id (FNV-1a 32) into 12 ANSI palette slots of the colour scheme (D4),
  so worktrees of one repo share a tint in every window and across restarts.
- **One protocol bump.** `PROTO_VERSION` 7 (6 is `CursorShape::Unset`, from the polish plan): `ClientMsg` `SetPrefs` 30, `SwitchWorkspace` 31, `RenameWorkspace` 32,
  `MoveTabToWorkspace` 33, `MoveTerminalToWorkspace` 34; `ServerMsg` `Workspaces` 11, `RepoOffer` 12;
  `WorkspaceView.terminals: Vec<TerminalView { id, context }>` and `WorkspaceView.repo`, all appended (ADR-0012).
  Git-derived names are cut to the wire caps (`witty_core::MAX_WORKSPACE_NAME`, pinned at compile time to be at most
  `MAX_TITLE`); a repo id or worktree path over `MAX_ARG` gives no context rather than a cut path.

## Alternatives considered
- **Read `.git` files only (D1 a).** No process, microseconds, about 150 lines. It must re-implement discovery
  (`.git` files, `commondir`, bare detection, ceilings, `safe.directory`) and cannot read a branch from a reftable
  repo. Right instead if the performance wave shows git spawns mattering in profiles and reftable stays rare, or if
  git can be read without its placeholder `HEAD`.
- **`gix` (D1 b).** Correct and in-process, with no child process to time out. Its dependency tree is large (crate
  count NOT MEASURED; the lockfile has 515 packages and `gix` is not among them) and its reftable support is NOT
  CHECKED. Right instead if its reftable support is confirmed, its crates pass `cargo deny` at an acceptable build
  cost, and process spawning proves costly on Windows or macOS.
- **`git2` (D1 c).** Links C libgit2 (vendored or system) and has no reftable support. Right instead only if libgit2
  gains reftable support and a C dependency becomes acceptable.
- **Resolve on the router thread with a time budget (D2).** No thread, but each `cd` holds every client's commands for
  about 1 ms, and far longer on a slow or hung filesystem; it breaks standards §1.4. Right instead only if that rule
  changed to allow bounded I/O on the router.
- **inotify watches through `notify` (D3).** Instant, no polling, already a dependency. Each git dir must be watched as
  a directory (git replaces `HEAD` by rename), every `index.lock` churn wakes the thread and must be filtered, and
  watch limits apply. Right instead if the 2 s lag after an external branch switch annoys users, or the poll shows in
  the idle-CPU gate.
- **Close the other window, or refuse with a notice (D5).** Right instead if users find their other window changing
  under them more confusing than losing it, or than a refusal.
- **Never follow a moved terminal (D6).** A detached destination stays detached, with a notice. Cheaper, but in window
  mode a workspace is reachable only through a window, so the moved tab vanishes from view. Right instead if users
  find windows opening on a move intrusive.
- **Create the tab at once and move it when its context arrives (D7).** Simpler, but the tab flickers in one workspace
  and then jumps. Right instead if the wait is noticed, for example with a slow `git` making new tabs take 250 ms.
- **Run the whole lookup on a worker thread, not each filesystem call (#281).** Simpler, but while a lookup is stuck
  the provider, with its cache and back-off, is stuck with it, so every folder loses context. Right instead if the
  provider's state moved out of the lookup, so a fresh provider could serve the other folders.
- **A worker thread per folder (#281).** A thread pool, which "one child at a time" rules out. Right instead if many
  folders on one slow mount make the shared worker's 1 s deadlines a visible lag.
- **A shorter probe deadline, or no cap on stuck calls (#281).** A shorter deadline marks slow but healthy network
  folders as stuck; with no cap, the folders of one dead mount leak threads without bound. Right instead if real
  mounts show healthy calls well under 1 s, or if blocking by mount (#611, now in place) shows the cap is never reached.
- **Cool down the whole mount (#611).** After a stuck call returns, refuse its mount, not only its path, for the
  cool-down. A flaky (slow but answering) network mount would then cost one deadline per cool-down instead of one per
  path, but one slow `HEAD` read on `/` would blank the context of every repo on the root disk for 5 to 300 s. Right
  instead if slow-but-answering network mounts with many repos show up as a visible lag and local disks never stall.
- **Read the mount table on the host thread (#611).** No extra worker call, but `/proc/self/mountinfo` stalls in
  exactly the dead-mount case (a hung `umount` holds the mount namespace's lock), so the read would be unbounded and
  hold every terminal's context. Never right while the table can stall.
- **Look up the shell's canonical folder, unchecked (#651).** It saves resolving the reported path. But the two can be
  different folders: a symlink pointed elsewhere under a shell that stays, or a nested shell whose report races with the
  foreground check. The tab would then show a repo that the reported folder is not in. Right instead if a tab were to
  show the folder the OS gives, not the one the shell reports.
- **Use the canonical folder when both paths have one device and inode (#651).** Two `stat`s, and no path to resolve. But
  a bind mount shares the device and inode of the folder it shows and has other parents, and git finds a repo through
  the parents: for a bind mount of a repo's subfolder it gave that repo, where `git` run in the mount finds none. Never
  right while git looks in the parents.
- **Resolve the reported path one name at a time with `Prober::run_walk` (#651).** It finds the mount with no canonical
  path from the OS, as a window's link check does (ADR-0036). But it reads every symlink on the way on every lookup, and
  the owner chose `/proc`. Right instead if the cases with no canonical path turn out to cost visible deadlines, or on a
  platform whose OS does not give one.
- **Read `/proc` on the context thread (#651).** It takes a read off the router. But the context thread would need the
  shell's pid and to know when the shell ends, and the router reads the folder for tab titles anyway. Right instead if
  the read is seen to wait: it did not on a FUSE mount whose server had stopped answering (checked by hand); NFS is NOT
  MEASURED.
- **Clear a terminal's context when its folder changes (#95).** No stale context could place a tab. But the branch label
  would blink at every `cd`, also inside one repo. Comparing the stored context's path with the folder's as text keeps
  the label, but is wrong once a symlink is pointed elsewhere. Right instead if an answer could not name its folder.
- **A stuck call means "not a repository" (#281).** It would clear a correct context because a mount is slow. Never
  right: unknown keeps the last context.
- **Expire cached folders after a time, or always rediscover (#92).** A time limit is still stale inside its window and
  starts `git` at each expiry; always rediscovering starts `git` on every refresh. Right instead if the walk's cost
  shows in profiles (deep folders on a slow filesystem).
- **`resolve` returns the watched files with the fact (#93).** Right too, but it changes the `witty-core` port and
  every provider for no change in behaviour; `watch` now answers only for the fact the last `resolve` returned. Right
  instead if a second provider needs `watch` called out of order.
- **The server reads the workspace settings from `config.toml`.** It costs a second watcher and lets the two sides
  disagree mid-reload. Right instead if a server-side behaviour needs the prefs with no client attached, such as
  placement during a restore with no window open.
- **The server assigns tints, lowest free slot per live repo (D4).** No collision up to 12 repos, but colours change
  after a restart. Right instead if users find two repos sharing a colour (1 in 12) confusing.

## Consequences
- **Context needs `git` on the server's `PATH`.** Without it there is no context, no repo placement and no notice
  (documented in `docs/user/workspaces.md`). The cost is about 1 ms of the context thread per folder change, about
  30–60 ms at a start or restore with 30 terminals, deduplicated by folder (estimated, NOT MEASURED; a performance-wave
  issue).
- **No new crate dependency;** `cargo deny` is unaffected by this change.
- **A folder that is not a repo spawns `git` on every lookup.** A negative-result cache waits for profiles to show the
  need.
- **New context sources are `ContextProvider` impls** registered at the composition root (`apps/server`); the router
  and UI read only `TerminalContext` and `ContextView`.
- **The UI never touches git or the filesystem;** it reads context only from `WorkspaceView.terminals` and computes tab
  decorations when a view or the colour scheme arrives, never per frame.
- **The router follows a terminal's folder (`follow_folder`) once its `SpawnTerminal` or `AdoptTerminal` effect
  succeeds, and forgets it on `KillTerminal` and `TermExited`.** A new path that starts or ends a terminal outside those
  effects must do the same, or its context stays empty or its host entry leaks.

## Revisions

- 2026-12-10 (#370): a lone terminal's workspace follows it into another repo. Replaced, in Decision, in the "Offers
  and adoption" bullet, the sentence:

  > A workspace
  > without a repo *adopts* its only terminal's repo (takes it as its own and, unless the user renamed it, the repo's
  > name, `-2`, `-3`, … when taken) when no other workspace has that repo.

  Why: a workspace adopted at most once, so when its only terminal moved into another repo it kept the first repo and
  its name, and nothing told the user the workspace and its only terminal disagreed.

- 2026-12-14 (#281, #92): in Decision, "Discovery through the installed `git`", the cache sentence gains the nested
  `.git` check, the defensive wrapper gains "Filesystem probes have a deadline", and Alternatives considered gains
  the six alternatives marked #281, #92 and #93. Replaced:

  > Discovery is cached per folder (256 entries, cleared when full) and an entry is
  > revalidated by reading `HEAD`, so a refresh in a known repo is one small file read and no process.

  Why: a cached folder kept its old repo after a nested repo or submodule appeared under it (#92), and a stuck
  filesystem call (a dead mount) held the context thread, and so every terminal's context, for as long as it hung
  (#281).

- 2026-12-14 (#608): in Decision, "Discovery through the installed `git`", the nested `.git` rule is now a comparison.
  Replaced:

  > used only while its `HEAD` reads and no folder from the cached folder's canonical path up to, but not including,
  > the worktree root has a `.git` entry (a nested repo or submodule created since)

  and, in "Filesystem probes have a deadline", "the nested `.git` walk" became "the `.git` walk".

  Why: git skips an invalid `.git` (an empty folder, a folder with a bad `HEAD`), so such a folder was discovered
  again, starting `git`, on every lookup. The stamp is the type, length and modification time of each entry and of its
  `HEAD`; a change that keeps all of them is not seen until the cache is cleared (for example, a stray whose
  `objects` or `refs` symlink, or `commondir` target, changes and so becomes valid). An entry modified within 2 s of the
  walk is not trusted, so a stray touched just now costs one more `git` run.

- 2026-12-14 (#606): in Decision, the defensive wrapper: "Hard timeout" bounds the reap, "Filesystem probes have a
  deadline" loses its two unbounded waits, "The spawn is a probe" is new, and "Lower priority" and "One child at a
  time" gain a clause each (the probe worker; the reaper threads). Replaced, in "Hard timeout":

  > After 2 s the child gets `SIGKILL` and is reaped: no zombie, no thread left waiting.

  in "Filesystem probes have a deadline":

  > Two waits have no deadline: the reap of a `git` child after `SIGKILL`, and the `PATH` search while
  > spawning `git`, if a `PATH` entry is a dead mount.

  in "Lower priority":

  > (`witty_platform::lower_thread_priority`); on Linux the nice value is per thread and `git` inherits it.

  and in "One child at a time":

  > The single context thread runs providers one after another, with no pool.

  Why: a killed `git` in `D` state on a dead mount, or a `PATH` entry on one, held the context thread, and so every
  terminal's context, for as long as the mount hung.

- 2026-12-14 (#610): in Decision, "Filesystem probes have a deadline", a path whose stuck call returns cools down.
  Replaced:

  > is then refused at once until the call returns.

  Why: a path that is slow but not dead was tried again at once after each return, so it cost one 1 s deadline on
  every lookup instead of one per cool-down.

- 2026-12-15 (#611): in Decision, "Filesystem probes have a deadline", a stuck call on a canonical path refuses its
  mount while it is stuck, the caller's wait names the table read's second deadline, and the two probers share one
  guard and one cap; Alternatives considered gains the two marked #611. Replaced "and the caller waits at most 1 s",
  and:

  > At most 16
  > calls may be stuck in each prober; then it refuses every probe. A full poll prober stops change detection; a full
  > provider prober stops every resolve, so context pauses for every terminal until a call returns. In the provider, a
  > timed-out or refused probe counts as a failure for the back-off, except a refusal for a full prober, which says
  > nothing about the folder: it answers `Err(retry)` at the folder's current back-off (at least the start value) and
  > does not grow it. The poll has no back-off. A dead mount costs each prober its own deadlines: a path stuck in one
  > prober is not refused by the other.

  Why: refusal by path only meant K paths on one dead mount cost K deadlines, each in both probers, and the two
  probers' separate caps allowed 32 abandoned threads. The mount rule makes a dead mount cost one deadline; the
  shared guard makes it cost one in both probers, under one cap of 16. Only canonical paths take a mount: a path
  through a symlink names the link's mount, so a stuck call on the shell's folder (or on a configured `/usr/bin/git`)
  would refuse a healthy mount, `/` included, for as long as it stays stuck. The cost: a dead mount reached only
  through the shell's folder costs one deadline per folder until a git dir or watched file on it stalls.

- 2026-12-15 (#609): in Decision, the defensive wrapper's "Back-off" is kept per folder. Replaced:

  > suspends
  > spawning for the folder's last known common dir (else the folder) for 5 s, doubling per consecutive failure up to
  > 300 s; a success resets it.

  Why: the back-off answers "may this lookup run `git` again?", and the evidence is the folder's own. Keyed by the
  common dir, one folder's failure (its own dead mount, a folder `git` cannot enter) suspended `git` for the repo's
  other folders, and another folder's full answer cleared the failing folder's back-off, so it ran `git` again at
  once; an undiscovered folder ignored its repo's back-off anyway. The cost: a fault in `git` itself costs one run
  (at most 2 s) per folder per back-off step, bounded by the folders terminals sit in.

- 2026-12-15 (#656): in Decision, "Filesystem probes have a deadline", the prober and its guard moved from
  `witty-context` to `witty_platform::probe`. Replaced:

  > Both probers share one guard, built in `apps/server` over
  > `witty_platform::mount_table()`:

  which now follows two added sentences: where the prober and its guard live, and the prober thread's name.

  Why: the windows check files on hover, and a dead mount must not stall them either. `witty-ui` cannot depend on
  `witty-context`; both depend on `witty-platform`, which already owns the mount table. Nothing else changed: the
  rules above are the moved code's.

- 2026-12-16 (#651, #95, #96): in Decision, a lookup gets the shell's canonical folder beside the reported one, and an
  answer names its folder. Added, replacing no text: the bullets "A lookup gets two paths of the folder and answers for
  the reported one" and "A request carries both paths of its folder, and its answer names that folder", and the
  alternatives marked #651 and #95. Replaced, in "Filesystem probes have a deadline":

  > The canonical paths are the git dir and common dir, which `git rev-parse
  > --path-format=absolute` prints with every symlink resolved, and the files under them: the `HEAD` read, the
  > reftable checks and the poll of watched files (`ContextProvider::watch` names canonical files). The folder checks,
  > the `.git` walk (it climbs folders that may lie on other mounts) and the spawn (on the program as configured)
  > refuse only their paths.

  in "Refresh triggers (D3)":

  > (1) A terminal's folder changes: OSC 7, or the `/proc` observation the router already
  > makes every 500 ms for terminals shown in a window. (2) Each prompt (`CommandEvent::Prompt`), coalesced to one
  > resolve per terminal per second, with a trailing resolve for a request inside the second.

  in "Auto placement waits for the repo (D7)":

  > A folder taken from a terminal whose context is known places at once.

  where the wait is also named `Intervals::placement_wait`, as the code has it, not `PLACEMENT_WAIT`,

  and, in Consequences:

  > - **Terminals of detached workspaces without OSC 7 keep a stale context** until shown: the `/proc` observation runs
  >   only for shown terminals.

  > - **The router locates a terminal after its `SpawnTerminal` effect succeeds and forgets it on `KillTerminal` and
  >   `TermExited`.**

  Why: a dead mount that shells reached through a symlink cost one deadline per folder, the cost the #611 entry above
  names (#651). A terminal keeps its last context until its new folder is answered, so a tab opened right after a `cd`
  into another repo went to the old repo's workspace, and a late answer could make a workspace adopt a repo its terminal
  had already left (#95). The text on detached workspaces was no longer true: the router looks at the terminals no
  window shows every 2 s (#96). The cost: a known folder with no canonical path is now resolved before its `HEAD` is
  read, so on a dead mount it costs a deadline of its own, where the stuck `HEAD` read took the whole mount before.

- 2026-12-16 (#183, #98): in Decision, "Where a moved or newly placed terminal goes (D6)", the last two rows of the
  table, and the paragraph under it is new. Replaced:

  > | shown in another window | goes there; this window shows "Moved to *name*, open in another window." | same |
  > | detached or new | the server sends `OpenWindow` | auto placement and the toast's move switch this window to it; a move picked from a menu leaves it detached |

  Why: a tab moved to a workspace no window shows vanished from its window without a word, and the notice for one
  another window shows had no button to go there. A toast, not the notice line: the line takes no clicks by design, and
  keeps only its newest text.

  In "Offers and adoption", the two sentences on what the button names and on turning auto off are new. They replace no
  text: the button said "Move to *repo* workspace" for every move. Why: a workspace that has the repo may have another
  name (`witty-2`, or the user's own), and one with the repo's name may belong to a clone, so the button named a
  workspace the terminal did not go to (#98).

- 2026-12-31: in the header, "tab tint and branch from the first pane" replaced:

  > tab tint and branch from the focused terminal

  The tab's title and agent icon come from that pane too, and its branch label no longer opens Git. Why: a split moves
  the focus to the new pane, so the tab changed its name and colour under the user, and a click meant to select the tab
  opened Git. The cost: a split tab does not show which repo the focused pane is in; its tooltip lists every pane.

- 2026-12-31 (#686): in Decision, "Refresh triggers (D3)", the sentences on a folder that a program reported are new.
  They replace no text: a reported folder stood until the next report, whoever sent it. Why: after a nested shell with
  integration had ended in a shell without it, the terminal kept the nested shell's folder for good, in its title, its
  repo and the folder that a split starts in. A report doesn't say who sent it, so the router asks which process is in
  front when it handles one (one `ioctl`, no file read). The cost: a report handled after the foreground changed is
  credited to the wrong process. A nested shell's last report can then stay as before. bash and zsh run the user's
  prompt hooks right after their report, so their reports meet this often; the mark that follows corrects it where
  Witty loaded its script. It doesn't for a script loaded by hand, as a nested shell can then have the nonce, nor for
  a shell taken over in an upgrade: until one of their reports is handled with the shell in front, the folder can go
  back to the one the OS gives.
